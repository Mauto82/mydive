//! Questions to the user, in a bubble that comes out of the orb: from a run (an action to allow, a
//! pause, the step limit) and from the socket's clients.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use mydive_core::Notice;
use mydive_core::executor::Confirmer;
use mydive_core::notice::{SCRIPTS, SCRIPTS_CLIENT};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::AppState;
use crate::system::KeepAwake;

#[derive(Default)]
pub struct Questions {
    /// Who waits for the answer to each question, by its id.
    waiting: Mutex<HashMap<u64, Sender<bool>>>,
    last: AtomicU64,
    /// The HUD has one bubble: questions take turns, so an answer always goes to the question
    /// shown.
    bubble: Mutex<()>,
    /// A question is up: its bubble takes clicks even while actions run (hud.rs).
    up: AtomicBool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConfirmRequest {
    id: u64,
    /// "action" (allow or deny `what`), "resume" (go on after a pause), "go_on" (`what` asks
    /// whether to go on: the step limit, a pause in a Claude run) or "question" (`what` is
    /// the whole question).
    kind: &'static str,
    what: Notice,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConfirmDone {
    allow: bool,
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

    fn answer(&self, id: u64, allow: bool) {
        if let Some(tx) = self.waiting.lock().unwrap().remove(&id) {
            let _ = tx.send(allow);
        }
    }

    /// The run stops: a question that is up (a pause asking whether to go on) is answered no.
    pub fn no_to_all(&self) {
        for (_, tx) in self.waiting.lock().unwrap().drain() {
            let _ = tx.send(false);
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
        self.ask_now(kind, what, wait, stopped, bubble)
    }

    /// A question only if no other is up: None when the bubble is busy.
    fn ask_if_free(&self, what: Notice, wait: Duration, bubble: impl Fn(Bubble)) -> Option<bool> {
        let _turn = match self.bubble.try_lock() {
            Ok(b) => b,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        Some(self.ask_now("question", what, wait, || false, bubble))
    }

    fn ask_now(
        &self,
        kind: &'static str,
        what: Notice,
        wait: Duration,
        stopped: impl Fn() -> bool,
        bubble: impl Fn(Bubble),
    ) -> bool {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        // A stop just before this found no question to answer, and nobody would answer this one.
        if stopped() {
            self.waiting.lock().unwrap().remove(&id);
            return false;
        }
        // Asked in the middle of a batch: Allow and Deny must take clicks all the same.
        self.up.store(true, Ordering::SeqCst);
        bubble(Bubble::Shows(ConfirmRequest { id, kind, what }));
        let allow = rx.recv_timeout(wait).unwrap_or(false);
        self.waiting.lock().unwrap().remove(&id);
        self.up.store(false, Ordering::SeqCst);
        bubble(Bubble::Closes(ConfirmDone { allow }));
        allow
    }
}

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
    /// Held while it works, not while it waits for an answer.
    awake: Mutex<Option<KeepAwake>>,
}

impl HudConfirmer {
    pub fn new(app: &AppHandle) -> Self {
        Self {
            app: app.clone(),
            stop: None,
            alone: false,
            awake: Mutex::new(None),
        }
    }

    /// For the app's own run. When it works `alone` the display stays on while it does.
    pub fn for_run(app: &AppHandle, stop: Arc<AtomicBool>, alone: bool) -> Self {
        let confirmer = Self {
            stop: Some(stop),
            alone,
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
        let yes = state
            .questions
            .ask(kind, what, wait, stopped, |b| self.bubble(b));
        self.working(true);
        yes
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

    fn resume(&self) -> bool {
        // The page has its own words for this one.
        self.request("resume", Notice::default(), Duration::from_secs(600))
    }
}

#[tauri::command]
pub fn confirm_response(state: State<AppState>, id: u64, allow: bool) {
    state.questions.answer(id, allow);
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
        q.answer(one.id + 7, true);
        q.answer(one.id, true);
        assert!(first.join().unwrap());
        assert_eq!(saw1.recv(), Ok(Bubble::Closes(ConfirmDone { allow: true })));
        let two = shown(&saw2);
        assert_ne!(two.id, one.id);
        // A late second click on the first question does not answer this one.
        q.answer(one.id, true);
        q.answer(two.id, false);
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
                yes.answer(r.id, true);
            }
        });
        assert_eq!(
            (answer, *tx.lock().unwrap()),
            (Some(true), Some("question"))
        );
    }
}
