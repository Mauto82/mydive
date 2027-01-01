//! Questions to the user, in a bubble that comes out of the orb: from a run (an action to allow, a
//! pause, the step limit, a choice between ways to go on) and from the socket's clients.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use mydive_core::Notice;
use mydive_core::executor::{Choice, Confirmer};
use mydive_core::notice::{SCRIPTS, SCRIPTS_CLIENT};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::system::KeepAwake;
use crate::{AppState, aloud, talk};

/// What comes back from the bubble. A choice is never a yes, nor a yes a choice.
#[derive(Debug, Clone, PartialEq)]
enum Reply {
    Allow(bool),
    Chose(Choice),
}

#[derive(Default)]
pub struct Questions {
    /// Who waits for the answer to each question, by its id.
    waiting: Mutex<HashMap<u64, Sender<Reply>>>,
    last: AtomicU64,
    /// The HUD has one bubble: questions take turns, so an answer always goes to the question
    /// shown.
    bubble: Mutex<()>,
    /// The choice that is up, and its ways: what the user says answers it.
    choice: Mutex<Option<(u64, Vec<String>)>>,
    /// A question is up: its bubble takes clicks even while actions run (hud.rs).
    up: AtomicBool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConfirmRequest {
    id: u64,
    /// "action" (allow or deny `what`), "resume" (go on after a pause), "go_on" (`what` asks
    /// whether to go on: the step limit, a pause in a Claude run), "question" (`what` is
    /// the whole question) or "choice" (`what` is the model's question, `options` the ways).
    kind: &'static str,
    what: Notice,
    options: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConfirmDone {
    allow: bool,
    /// It was a choice.
    chose: bool,
}

/// What the bubble does about a question.
#[derive(Debug, PartialEq)]
enum Bubble {
    Shows(ConfirmRequest),
    Closes(ConfirmDone),
}

impl Questions {
    pub fn up(&self) -> bool {
        self.up.load(Ordering::SeqCst)
    }

    pub fn choosing(&self) -> bool {
        self.choice.lock().unwrap().is_some()
    }

    /// Answers the choice that is up, if one is, with what `of` makes of its ways. Only a choice:
    /// a permission is never given by voice.
    pub fn answer_choice(&self, of: impl FnOnce(&[String]) -> Choice) -> bool {
        let Some((id, ways)) = self.choice.lock().unwrap().take() else {
            return false;
        };
        self.answer(id, Reply::Chose(of(&ways)));
        true
    }

    fn answer(&self, id: u64, reply: Reply) {
        if let Some(tx) = self.waiting.lock().unwrap().remove(&id) {
            let _ = tx.send(reply);
        }
    }

    /// The run stops: a question that is up (a pause asking whether to go on) is answered no.
    pub fn no_to_all(&self) {
        for (_, tx) in self.waiting.lock().unwrap().drain() {
            let _ = tx.send(Reply::Allow(false));
        }
    }

    /// Asks when the bubble is free, and waits: no answer in time is a no.
    fn ask(
        &self,
        kind: &'static str,
        what: Notice,
        wait: Duration,
        stopped: impl Fn() -> bool,
        bubble: impl Fn(Bubble),
    ) -> bool {
        let _turn = self.bubble.lock().unwrap_or_else(|p| p.into_inner());
        let reply = self.ask_now(kind, what, Vec::new(), wait, stopped, bubble);
        reply == Some(Reply::Allow(true))
    }

    /// Which of the options, when the bubble is free: no answer in time picks nothing.
    fn choose(
        &self,
        question: Notice,
        options: Vec<String>,
        wait: Duration,
        stopped: impl Fn() -> bool,
        bubble: impl Fn(Bubble),
    ) -> Choice {
        let _turn = self.bubble.lock().unwrap_or_else(|p| p.into_inner());
        match self.ask_now("choice", question, options, wait, stopped, bubble) {
            Some(Reply::Chose(choice)) => choice,
            _ => Choice::Nothing,
        }
    }

    /// A question only if no other is up: None when the bubble is busy.
    fn ask_if_free(&self, what: Notice, wait: Duration, bubble: impl Fn(Bubble)) -> Option<bool> {
        let _turn = match self.bubble.try_lock() {
            Ok(b) => b,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        let reply = self.ask_now("question", what, Vec::new(), wait, || false, bubble);
        Some(reply == Some(Reply::Allow(true)))
    }

    fn ask_now(
        &self,
        kind: &'static str,
        what: Notice,
        options: Vec<String>,
        wait: Duration,
        stopped: impl Fn() -> bool,
        bubble: impl Fn(Bubble),
    ) -> Option<Reply> {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        // A stop just before this found no question to answer, and nobody would answer this one.
        if stopped() {
            self.waiting.lock().unwrap().remove(&id);
            return None;
        }
        // Asked in the middle of a batch: Allow and Deny must take clicks all the same.
        self.up.store(true, Ordering::SeqCst);
        if kind == "choice" {
            *self.choice.lock().unwrap() = Some((id, options.clone()));
        }
        bubble(Bubble::Shows(ConfirmRequest {
            id,
            kind,
            what,
            options,
        }));
        let reply = rx.recv_timeout(wait).ok();
        self.waiting.lock().unwrap().remove(&id);
        self.choice.lock().unwrap().take();
        self.up.store(false, Ordering::SeqCst);
        let (allow, chose) = match &reply {
            Some(Reply::Allow(yes)) => (*yes, false),
            Some(Reply::Chose(choice)) => (*choice != Choice::Nothing, true),
            None => (false, kind == "choice"),
        };
        bubble(Bubble::Closes(ConfirmDone { allow, chose }));
        reply
    }
}

/// How long a choice waits: reading it and making up one's mind takes longer than an Allow.
const CHOICE_WAIT: Duration = Duration::from_secs(600);

/// A question of a run that works alone waits until the user is back.
const UNTIL_BACK: Duration = Duration::from_secs(30 * 24 * 3600);

/// Asks in the orb: the HUD widens to the left (`confirm-request`), waits for `confirm_response`
/// and shrinks back (`confirm-done`). An action waits 60 s, then no; a pause (the user took the
/// mouse) waits 10 minutes, since the user is busy elsewhere. When the run works alone every
/// question waits for as long as it takes. The kill switch and the stop answer no.
pub struct HudConfirmer {
    app: AppHandle,
    /// The stop of the run that asks.
    stop: Option<Arc<AtomicBool>>,
    /// The run works alone.
    alone: bool,
    /// The task was said: a choice is a turn of the conversation.
    spoken: bool,
    /// Questions are read aloud.
    reads: bool,
    /// Held while it works, not while it waits for an answer.
    awake: Mutex<Option<KeepAwake>>,
}

impl HudConfirmer {
    pub fn new(app: &AppHandle) -> Self {
        Self {
            app: app.clone(),
            stop: None,
            alone: false,
            spoken: false,
            reads: false,
            awake: Mutex::new(None),
        }
    }

    /// For the app's own run. When it works `alone` the display stays on while it does.
    pub fn for_run(
        app: &AppHandle,
        stop: Arc<AtomicBool>,
        alone: bool,
        spoken: bool,
        reads: bool,
    ) -> Self {
        let confirmer = Self {
            stop: Some(stop),
            alone,
            spoken,
            reads,
            ..Self::new(app)
        };
        confirmer.working(true);
        confirmer
    }

    /// Whether the run is working, or waiting for the user: the display may sleep then, since
    /// there is nothing to see.
    pub fn working(&self, yes: bool) {
        if self.alone {
            let mut awake = self.awake.lock().unwrap();
            if yes != awake.is_some() {
                *awake = yes.then(KeepAwake::new).flatten();
            }
        }
    }

    fn bubble(&self, does: Bubble) {
        let _ = match does {
            Bubble::Shows(question) => self.app.emit("confirm-request", question),
            Bubble::Closes(done) => self.app.emit("confirm-done", done),
        };
    }

    fn request(&self, kind: &'static str, what: Notice, wait: Duration) -> bool {
        let state = self.app.state::<AppState>();
        let wait = if self.alone { UNTIL_BACK } else { wait };
        let stopped = || self.stop.as_ref().is_some_and(|s| s.load(Ordering::SeqCst));
        self.working(false);
        let yes = state.questions.ask(kind, what, wait, stopped, |b| {
            let opens = matches!(b, Bubble::Shows(_));
            self.bubble(b);
            // A pause is the user's own doing: they are at the Mac.
            if self.reads && opens && kind != "resume" {
                self.say(&aloud::permission(&state.settings_or_default()));
            }
        });
        if self.reads {
            state.talk.hush();
        }
        self.working(true);
        yes
    }

    fn say(&self, words: &aloud::Words) {
        if let Some(speaking) = talk::say(&self.app, words) {
            let app = self.app.clone();
            std::thread::spawn(move || talk::hear_out(&app, speaking));
        }
    }

    /// A question only if no other is up: None when the bubble is busy.
    pub fn ask_if_free(&self, question: Notice) -> Option<bool> {
        let state = self.app.state::<AppState>();
        let wait = Duration::from_secs(120);
        state
            .questions
            .ask_if_free(question, wait, |b| self.bubble(b))
    }
}

impl Confirmer for HudConfirmer {
    fn confirm(&self, what: &str) -> bool {
        self.request("action", Notice::raw(what), Duration::from_secs(60))
    }

    fn ask(&self, question: &Notice) -> bool {
        // Scripts are allowed or not; every other ask is whether to go on: Continue and Stop.
        let kind = if question.is(&SCRIPTS) || question.is(&SCRIPTS_CLIENT) {
            "question"
        } else {
            "go_on"
        };
        self.request(kind, question.clone(), Duration::from_secs(120))
    }

    fn choose(&self, question: &str, options: &[String]) -> Choice {
        let state = self.app.state::<AppState>();
        let stopped = || self.stop.as_ref().is_some_and(|s| s.load(Ordering::SeqCst));
        let choice = state.questions.choose(
            Notice::raw(question),
            options.to_vec(),
            CHOICE_WAIT,
            stopped,
            |b| {
                let opens = matches!(b, Bubble::Shows(_));
                self.bubble(b);
                if opens {
                    let words = self
                        .reads
                        .then(|| aloud::choice(&state.settings_or_default(), question, options));
                    let speaking = words.and_then(|words| talk::say(&self.app, &words));
                    talk::choice_up(&self.app, speaking, self.spoken);
                }
            },
        );
        talk::choice_over(&self.app, self.spoken && !stopped());
        choice
    }

    fn resume(&self) -> bool {
        // The page has its own words for this one.
        self.request("resume", Notice::default(), Duration::from_secs(600))
    }
}

#[tauri::command]
pub fn confirm_response(state: State<AppState>, id: u64, allow: bool) {
    state.questions.answer(id, Reply::Allow(allow));
}

/// The answer to a choice: one of its options, other words, or neither to leave it.
#[tauri::command]
pub fn choice_response(
    state: State<AppState>,
    id: u64,
    option: Option<usize>,
    words: Option<String>,
) {
    let choice = match (option, words) {
        (Some(i), _) => Choice::Option(i),
        (None, Some(w)) if !w.trim().is_empty() => Choice::Words(w),
        _ => Choice::Nothing,
    };
    state.questions.answer(id, Reply::Chose(choice));
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    const LONG: Duration = Duration::from_secs(10);

    /// Asks on a thread of its own and tells what the bubble does.
    fn asked(
        q: &Arc<Questions>,
        what: &str,
        wait: Duration,
    ) -> (std::thread::JoinHandle<bool>, mpsc::Receiver<Bubble>) {
        let (tx, rx) = mpsc::channel();
        let (q, what) = (q.clone(), Notice::raw(what));
        let ask = move || q.ask("action", what, wait, || false, |b| tx.send(b).unwrap());
        (std::thread::spawn(ask), rx)
    }

    fn shown(rx: &mpsc::Receiver<Bubble>) -> ConfirmRequest {
        match rx.recv_timeout(LONG) {
            Ok(Bubble::Shows(r)) => r,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_run_stopped_just_before_asks_nothing() {
        let q = Questions::default();
        let shown = AtomicBool::new(false);
        let yes = q.ask(
            "action",
            Notice::raw("quit"),
            LONG,
            || true,
            |_| {
                shown.store(true, Ordering::SeqCst);
            },
        );
        assert!(!yes && !shown.load(Ordering::SeqCst));
        assert!(q.waiting.lock().unwrap().is_empty());
    }

    #[test]
    fn an_answer_goes_to_the_question_shown() {
        let q = Arc::new(Questions::default());
        let (first, saw1) = asked(&q, "cmd+q", LONG);
        let one = shown(&saw1);
        assert_eq!((one.kind, one.what.text.as_str()), ("action", "cmd+q"));
        assert!(q.up());
        // The next one waits for the bubble; one that does not wait is not asked.
        let (second, saw2) = asked(&q, "delete", LONG);
        assert!(saw2.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(q.ask_if_free(Notice::raw("who"), LONG, |_| {}), None);
        // An answer to a question that is not there changes nothing.
        q.answer(one.id + 7, Reply::Allow(true));
        q.answer(one.id, Reply::Allow(true));
        assert!(first.join().unwrap());
        assert_eq!(
            saw1.recv(),
            Ok(Bubble::Closes(ConfirmDone {
                allow: true,
                chose: false
            }))
        );
        let two = shown(&saw2);
        assert_ne!(two.id, one.id);
        // A late second click on the first question does not answer this one.
        q.answer(one.id, Reply::Allow(true));
        q.answer(two.id, Reply::Allow(false));
        assert!(!second.join().unwrap());
        assert!(!q.up());
    }

    #[test]
    fn no_answer_is_a_no_and_so_is_a_stop() {
        let q = Arc::new(Questions::default());
        let (late, _saw) = asked(&q, "cmd+q", Duration::from_millis(50));
        assert!(!late.join().unwrap());
        let (stopped, saw) = asked(&q, "go on?", LONG);
        shown(&saw);
        q.no_to_all();
        assert!(!stopped.join().unwrap());
        assert!(!q.up());
        assert!(q.waiting.lock().unwrap().is_empty());
        // The bubble is free again.
        let (yes, tx) = (q.clone(), std::sync::Mutex::new(None));
        let answer = q.ask_if_free(Notice::raw("who"), LONG, |b| {
            if let Bubble::Shows(r) = b {
                *tx.lock().unwrap() = Some(r.kind);
                yes.answer(r.id, Reply::Allow(true));
            }
        });
        assert_eq!(
            (answer, *tx.lock().unwrap()),
            (Some(true), Some("question"))
        );
    }

    /// Offers two ways and answers with `reply`; also how the bubble closed.
    fn offered(reply: Reply) -> (Choice, ConfirmDone) {
        let q = Questions::default();
        let closed = Mutex::new(None);
        let ways = vec!["With Music".to_string(), "Names only".to_string()];
        let choice = q.choose(
            Notice::raw("How?"),
            ways.clone(),
            LONG,
            || false,
            |b| match b {
                Bubble::Shows(r) => {
                    assert_eq!((r.kind, &r.options), ("choice", &ways));
                    q.answer(r.id, reply.clone());
                }
                Bubble::Closes(done) => *closed.lock().unwrap() = Some(done),
            },
        );
        (choice, closed.into_inner().unwrap().unwrap())
    }

    #[test]
    fn a_choice_and_a_yes_do_not_stand_for_each_other() {
        let (picked, done) = offered(Reply::Chose(Choice::Option(1)));
        assert_eq!(picked, Choice::Option(1));
        assert!(done.allow && done.chose);
        // An Allow, and a stop, pick nothing.
        for yes in [true, false] {
            assert_eq!(offered(Reply::Allow(yes)).0, Choice::Nothing);
        }
        // A choice sent to a question of Allow or Deny is a no.
        let q = Arc::new(Questions::default());
        let (asked, saw) = asked(&q, "cmd+q", LONG);
        q.answer(shown(&saw).id, Reply::Chose(Choice::Option(0)));
        assert!(!asked.join().unwrap());
    }

    #[test]
    fn what_is_said_answers_a_choice_and_never_a_permission() {
        let q = Arc::new(Questions::default());
        let pick = |ways: &[String]| {
            assert_eq!(ways, ["April", "March"]);
            Choice::Option(1)
        };
        // Nothing up, then an Allow up: the words are not its answer.
        assert!(!q.answer_choice(|_| Choice::Option(0)));
        let (asking, rx) = asked(&q, "Move to Trash", LONG);
        let id = shown(&rx).id;
        assert!(!q.choosing());
        assert!(!q.answer_choice(|_| Choice::Words("yes, allow it".into())));
        q.answer(id, Reply::Allow(false));
        assert!(!asking.join().unwrap());
        // A choice: once.
        let (tx, rx) = mpsc::channel();
        let asker = q.clone();
        let choosing = std::thread::spawn(move || {
            let ways = vec!["April".to_string(), "March".to_string()];
            asker.choose(
                Notice::raw("Which?"),
                ways,
                LONG,
                || false,
                |b| tx.send(b).unwrap(),
            )
        });
        shown(&rx);
        assert!(q.choosing());
        assert!(q.answer_choice(pick));
        assert_eq!(choosing.join().unwrap(), Choice::Option(1));
        assert!(!q.choosing());
        assert!(!q.answer_choice(|_| Choice::Option(0)));
    }
}
