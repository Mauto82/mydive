//! One listening, from the microphone opening to what comes out of it: what each line of the helper
//! and each tick of the clock mean. No process, no thread and no clock of its own, so all of it is
//! tested without a microphone; ears.rs does what it says.

use std::time::{Duration, Instant};

use mydive_core::Notice;
use mydive_store::WakeWord;
use serde::Serialize;

use super::Purpose;
use super::helper::Line;
use super::silence::{MIC_GAP, MUTED_AFTER, Silence, quiet_error};
use super::wake::{FOLLOW_UP, Settled, Wake, calls_off, ends_called_off, wake_command_for};
use crate::notices;

/// How long a pause settles a phrase in always mode: the command is taken once the speaker stops.
pub const SILENCE: Duration = Duration::from_millis(1400);
/// How long a spoken command (always mode) shows before it runs: time to cancel it with a click
/// on the orb, Esc or the kill switch, and to go on speaking. Anyone near the microphone, or a
/// video or a call, can say "myDive, …".
pub const COUNTDOWN: Duration = Duration::from_secs(3);
/// How long a command whose countdown is over waits for the words of somebody who is speaking: one
/// comes out about 1.3 s after it starts (experiments section 61).
const WORD_LAG: Duration = Duration::from_millis(1600);
/// How long a command can go on growing: other talk in the room must not hold it forever.
const GROWS: Duration = Duration::from_secs(30);
/// The longest hold. A hold that goes on longer (a key up that never came) is dropped, not run.
pub const HOLD_LIMIT: Duration = Duration::from_secs(60);
/// How long the microphone may take to open, a speech model download aside.
pub const OPEN_LIMIT: Duration = Duration::from_secs(10);
/// A listening this long that then fails worked: the waits before the next ones start again.
const WORKED: Duration = Duration::from_secs(60);
/// One that ends sooner than this ended at once: the helper may be failing.
const AT_ONCE: Duration = Duration::from_secs(10);

/// What the HUD is told.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Heard {
    /// The microphone is open.
    Listening {
        purpose: Purpose,
    },
    /// The words so far (in always mode, only those after the wake word; empty after a bare
    /// "myDive", which waits for the command).
    Words {
        text: String,
    },
    /// A spoken command that runs in `ms` unless the user cancels it (always mode).
    Countdown {
        text: String,
        ms: u64,
    },
    /// These words run as a task now.
    Run {
        text: String,
    },
    /// Something to say meanwhile (the speech model is downloading).
    Status {
        notice: Notice,
    },
    /// How loud the microphone is, 0 to 1: shown so the user sees it hears them.
    Level {
        level: f32,
    },
    /// Always mode: the input has been digital silence for MUTED_AFTER (on, with what to say),
    /// or sound came back after that was said (off).
    Muted {
        on: bool,
        notice: Option<Notice>,
    },
    /// Always mode, after a spoken command ran: the next phrase within `ms` needs no wake word
    /// (on), or that time is over, or the user said "thanks" (off).
    Follow {
        on: bool,
        ms: u64,
    },
    /// An answer or a question is being read aloud, or that is over: any click or Esc ends it.
    Aloud {
        on: bool,
    },
    /// Nothing to run (listening ended, a phrase was not for myDive, a command was cancelled).
    Off,
    Error {
        notice: Notice,
    },
}

/// What a line or a tick asks of ears.rs, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Tell(Heard),
    Log(String),
    /// The phrase so far is over: the helper settles it and keeps listening.
    Flush,
    /// Stop listening; the helper still hands over what it heard.
    Stop,
    /// End the helper: it will not end by itself.
    End,
    /// Drop the listening and what it heard, and say why.
    Drop(Notice),
}

/// What comes after a listening.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// These words, once `wait` is over too: the helper ended before the countdown did.
    Run {
        text: String,
        wait: Duration,
    },
    /// Always mode: listen again, after a wait that grows with the quick ends in a row.
    Again(QuickEnds),
    Rest,
}

/// How this listening counts among those in a row that ended soon after they started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum QuickEnds {
    OneMore,
    Now(u32),
}

pub struct Ending {
    pub log: String,
    pub tell: Option<Heard>,
    pub next: Next,
}

pub struct Session {
    purpose: Purpose,
    /// An audio file plays instead of the microphone: it has its own silences, and ends.
    from_file: bool,
    started: Instant,
    /// The microphone is open.
    open: bool,
    /// The helper said it is busy (the speech model downloading): OPEN_LIMIT does not run.
    busy: bool,
    /// From when the microphone has OPEN_LIMIT to open: the start, then again once the helper
    /// says it is allowed (a download or the permission prompt is over).
    opening: Instant,
    /// The helper said the microphone is allowed: a microphone that then does not open is the
    /// audio service, not the permission.
    allowed: bool,
    wake: Wake,
    /// Always mode: when the words being spoken last changed. A pause settles them.
    changed: Option<Instant>,
    /// Whether a bare "myDive", or a conversation, was waiting for its command at the last tick.
    armed: bool,
    following: bool,
    finals: Vec<String>,
    partial: String,
    /// The command of an always-mode listening: it runs when `due` comes, and until then what is
    /// said goes on with it. No `due`: the user is speaking again.
    command: Option<String>,
    due: Option<Instant>,
    /// When the command's first phrase was taken.
    taken: Instant,
    /// The countdown is over: the command is as it is.
    over: bool,
    /// Since when somebody is speaking, whether or not words came out of it yet.
    talking: Option<Instant>,
    /// The last line about the input's sound, and whether none came for MIC_GAP.
    sound: Instant,
    lost: bool,
    levels: u32,
    /// How many of them were digital silence.
    silents: u32,
    loudest: f32,
    silence: Silence,
    error: Option<Notice>,
    done: bool,
}

impl Session {
    pub fn new(purpose: Purpose, word: WakeWord, from_file: bool, now: Instant) -> Self {
        Self {
            purpose,
            from_file,
            started: now,
            open: false,
            busy: false,
            opening: now,
            allowed: false,
            wake: Wake::new(word),
            changed: None,
            armed: false,
            following: false,
            finals: Vec::new(),
            partial: String::new(),
            command: None,
            due: None,
            taken: now,
            over: false,
            talking: None,
            sound: now,
            lost: false,
            levels: 0,
            silents: 0,
            loudest: 0.0,
            silence: Silence::default(),
            error: None,
            done: false,
        }
    }

    /// The helper has sent its last line.
    pub fn done(&self) -> bool {
        self.done
    }

    /// "ready": the microphone is open. `follow`: a spoken command has just run, so the next
    /// phrase needs no wake word.
    pub fn opened(&mut self, follow: bool, now: Instant) -> Vec<Do> {
        self.open = true;
        self.sound = now;
        let mut todo = vec![Do::Tell(Heard::Listening {
            purpose: self.purpose,
        })];
        if follow {
            self.wake.follow(now);
            todo.push(Do::Log("conversation: next command without myDive".into()));
            todo.push(Do::Tell(Heard::Follow {
                on: true,
                ms: FOLLOW_UP.as_millis() as u64,
            }));
        }
        todo
    }

    /// Any other line.
    pub fn line(&mut self, line: Line, now: Instant) -> Vec<Do> {
        match (line.kind.as_str(), self.purpose) {
            ("partial", Purpose::Hold) => {
                self.partial = line.text;
                vec![self.words_so_far()]
            }
            ("final", Purpose::Hold) => {
                self.finals.push(line.text);
                self.partial.clear();
                vec![self.words_so_far()]
            }
            // The command is taken; what comes while the helper stops does not count.
            ("partial" | "final", Purpose::Always) if self.over => vec![],
            ("partial", Purpose::Always) if self.command.is_some() => {
                self.going_on(&line.text, now)
            }
            ("final", Purpose::Always) if self.command.is_some() => self.grown(&line, now),
            ("partial", Purpose::Always) => self.speaking(line.text, now),
            ("final", Purpose::Always) => self.settled(&line, now),
            ("note", _) if line.code == notices::helper::MIC_ALLOWED.code => {
                self.allowed = true;
                self.opening = now;
                self.busy = false;
                vec![]
            }
            ("status", _) => {
                self.busy = true;
                vec![Do::Tell(Heard::Status {
                    notice: line.notice(),
                })]
            }
            ("level", _) => match line.text.parse() {
                Ok(level) => self.level(level, now),
                Err(_) => vec![],
            },
            ("silent", _) => self.silent(now),
            ("talking", _) => {
                self.talking = Some(now);
                match self.counting() {
                    true => vec![Do::Log("somebody speaks while the command waits".into())],
                    false => vec![],
                }
            }
            ("quiet", _) => {
                self.talking = None;
                vec![]
            }
            ("error", _) => {
                self.error = Some(line.notice());
                // The helper can go on sending levels after its recognizer failed: the meter
                // would move while nothing is understood. End it and say so.
                match self.purpose {
                    Purpose::Always => vec![Do::End],
                    Purpose::Hold => vec![],
                }
            }
            ("done", _) => {
                self.done = true;
                vec![]
            }
            _ => vec![],
        }
    }

    fn words_so_far(&self) -> Do {
        Do::Tell(Heard::Words {
            text: all_words(&self.finals, &self.partial),
        })
    }

    /// Always mode, words still being spoken: shown live, but only a settled phrase decides.
    fn speaking(&mut self, text: String, now: Instant) -> Vec<Do> {
        self.changed = Some(now);
        self.wake.hearing(&text, now);
        let shown = wake_command_for(self.wake.word, &text)
            .or_else(|| (self.wake.armed(now) || self.wake.heard_wake()).then_some(text));
        shown
            .map(|text| Do::Tell(Heard::Words { text }))
            .into_iter()
            .collect()
    }

    /// Always mode, a phrase that is over.
    fn settled(&mut self, line: &Line, now: Instant) -> Vec<Do> {
        let phrase = self.wake.after_pause(&line.text, &line.pauses, now);
        // How each phrase was taken goes to the log, never its words: "heard, not for myDive" and
        // "not heard" look alike to the user.
        let taken = |how: &str| Do::Log(format!("settled: {how}"));
        match self.wake.settle(phrase, now) {
            Settled::Command(text) => {
                // It came: the clock has nothing to say about the wait for it.
                (self.armed, self.following) = (false, false);
                if ends_called_off(&text, &line.text, &line.pauses) {
                    return self.called_off();
                }
                self.command = Some(text);
                self.taken = now;
                vec![taken("command"), self.count(now)]
            }
            Settled::Armed => vec![
                taken("myDive alone, waiting for the command"),
                Do::Tell(Heard::Words {
                    text: String::new(),
                }),
            ],
            Settled::End => vec![
                taken("conversation ended"),
                Do::Tell(Heard::Follow { on: false, ms: 0 }),
                Do::Tell(Heard::Off),
            ],
            Settled::Forget => vec![
                taken("no wake word at the start or after a pause: ignored"),
                Do::Tell(Heard::Off),
            ],
        }
    }

    /// The command shows, and runs in COUNTDOWN. The microphone stays open: a pause between two
    /// sentences is as long as the one that settles a phrase, and the second one was lost.
    fn count(&mut self, now: Instant) -> Do {
        self.changed = None;
        self.due = Some(now + COUNTDOWN);
        Do::Tell(Heard::Countdown {
            text: self.command.clone().unwrap_or_default(),
            ms: COUNTDOWN.as_millis() as u64,
        })
    }

    /// More words while the command counts down: it waits for them.
    fn going_on(&mut self, more: &str, now: Instant) -> Vec<Do> {
        if more.trim().is_empty() || now.duration_since(self.taken) >= GROWS {
            return vec![];
        }
        self.due = None;
        self.changed = Some(now);
        vec![Do::Tell(Heard::Words {
            text: self.with(more),
        })]
    }

    /// They are over: part of the command, or the end of it ("annulla").
    fn grown(&mut self, line: &Line, now: Instant) -> Vec<Do> {
        let more = &line.text;
        if calls_off(more) || ends_called_off(more, more, &line.pauses) {
            return self.called_off();
        }
        // Words that came too late to hold it back are not added either.
        if self.due.is_some() && now.duration_since(self.taken) >= GROWS {
            return vec![];
        }
        self.command = Some(self.with(more));
        vec![
            Do::Log("settled: the command goes on".into()),
            self.count(now),
        ]
    }

    /// The command with the words said after it, without a wake word said again.
    fn with(&self, more: &str) -> String {
        let more = wake_command_for(self.wake.word, more).unwrap_or_else(|| more.trim().into());
        format!("{} {more}", self.command.as_deref().unwrap_or_default())
            .trim()
            .to_string()
    }

    /// A command is waiting to run, or for the rest of its words: it can still be called off.
    pub fn counting(&self) -> bool {
        self.command.is_some() && !self.over
    }

    /// The user said so.
    fn called_off(&mut self) -> Vec<Do> {
        let mut todo = vec![Do::Log("settled: called off".into())];
        todo.extend(self.call_off());
        todo
    }

    /// The command does not run; the microphone goes on listening for another.
    pub fn call_off(&mut self) -> Vec<Do> {
        (self.command, self.due, self.changed) = (None, None, None);
        vec![Do::Tell(Heard::Off)]
    }

    fn level(&mut self, level: f32, now: Instant) -> Vec<Do> {
        self.sound = now;
        self.levels += 1;
        self.loudest = self.loudest.max(level);
        let mut todo = Vec::new();
        if self.silence.sound() {
            todo.push(Do::Log("sound again after silence".into()));
            todo.push(Do::Tell(Heard::Muted {
                on: false,
                notice: None,
            }));
        }
        todo.push(Do::Tell(Heard::Level { level }));
        todo
    }

    /// Digital silence instead of a level.
    fn silent(&mut self, now: Instant) -> Vec<Do> {
        self.sound = now;
        self.levels += 1;
        self.silents += 1;
        let mut todo = vec![Do::Tell(Heard::Level { level: 0.0 })];
        if self.purpose == Purpose::Always
            && !self.from_file
            && self.silence.silent(now, MUTED_AFTER)
        {
            todo.push(Do::Log("only silence: told the user".into()));
            todo.push(Do::Tell(Heard::Muted {
                on: true,
                notice: Some(notices::MIC_MUTED.plain()),
            }));
        }
        todo
    }

    /// The clock, a few times a second. `stopping`: "stop" was sent, so the input closes on
    /// purpose and a gap in the levels is not a lost microphone.
    pub fn tick(&mut self, stopping: bool, now: Instant) -> Vec<Do> {
        let since = |t: Instant| now.duration_since(t);
        let mut todo = Vec::new();
        if !self.open && !self.busy && since(self.opening) >= OPEN_LIMIT {
            // The microphone never opened: `end` says why.
            todo.push(Do::End);
        }
        if self.open && !self.from_file && !stopping && since(self.sound) >= MIC_GAP {
            // Not silence (that still sends levels): no audio at all.
            self.lost = true;
            todo.push(Do::End);
        }
        match self.purpose {
            Purpose::Hold => {
                if since(self.started) >= HOLD_LIMIT {
                    todo.push(Do::Drop(notices::VOICE_HELD.plain()));
                }
            }
            Purpose::Always => {
                if self.changed.is_some_and(|t| since(t) >= SILENCE) {
                    self.changed = None;
                    todo.push(Do::Flush);
                }
                // Somebody began to speak just before the end: their first word is on its way. Only
                // that long: in a noisy room somebody always is.
                let speaking = |due: Instant| {
                    let from = self.talking.filter(|t| *t <= due);
                    from.is_some_and(|t| now < t.max(due - WORD_LAG) + WORD_LAG)
                };
                if self.due.is_some_and(|t| now >= t && !speaking(t)) {
                    self.due = None;
                    self.over = true;
                    todo.push(Do::Stop);
                }
                // A bare "myDive" or a conversation that got no command: the bubble goes.
                let (armed, following) = (self.wake.armed(now), self.wake.following(now));
                if self.following && !following {
                    todo.push(Do::Tell(Heard::Follow { on: false, ms: 0 }));
                }
                if self.armed && !armed {
                    todo.push(Do::Tell(Heard::Off));
                }
                (self.armed, self.following) = (armed, following);
            }
        }
        todo
    }

    /// The helper has ended, by itself or not: what to say and do now.
    pub fn end(&self, now: Instant) -> Ending {
        let error = self.failure();
        let log = format!(
            "end: done {}, {} levels, loudest {:.2}, error {:?}",
            self.done,
            self.levels,
            self.loudest,
            error.as_ref().map(|e| &e.text)
        );
        let lasted = now.duration_since(self.started);
        let always = self.purpose == Purpose::Always;
        let command = match self.purpose {
            // The helper settles the last phrase on stop; after an error nothing runs, not even
            // the words already shown.
            Purpose::Hold => Some(all_words(&self.finals, &self.partial).trim().to_string())
                .filter(|t| !t.is_empty() && error.is_none()),
            // Cut off while the user was still adding to it: not the command they meant.
            Purpose::Always => self
                .command
                .clone()
                .filter(|_| self.over || self.due.is_some()),
        };
        let wait = self
            .due
            .map_or(Duration::ZERO, |t| t.saturating_duration_since(now));
        let (tell, next) = match (command, error) {
            (Some(text), _) => (None, Next::Run { text, wait }),
            (None, Some(notice)) => {
                // A lost microphone, or an audio service that did not answer: once the user
                // restarts it (or the input comes back), always mode is listening again, slower
                // each time it fails again soon, with the warning still on screen. A listening
                // that worked starts the count again: an AirPods switch an hour later waits
                // little. Not when myDive may not use the microphone or this Mac cannot
                // recognize: trying again would only repeat it.
                let next = if !always || !(self.lost || self.allowed || self.open) {
                    Next::Rest
                } else if self.open && lasted >= WORKED {
                    Next::Again(QuickEnds::Now(1))
                } else {
                    Next::Again(QuickEnds::OneMore)
                };
                (Some(Heard::Error { notice }), next)
            }
            (None, None) if always && !self.open => {
                let notice = notices::VOICE_ENDED.plain();
                (Some(Heard::Error { notice }), Next::Rest)
            }
            (None, None) if always => {
                // Listen again, slower and slower if listening keeps ending at once.
                let quick = if lasted < AT_ONCE {
                    QuickEnds::OneMore
                } else {
                    QuickEnds::Now(0)
                };
                (Some(Heard::Off), Next::Again(quick))
            }
            (None, None) => (Some(Heard::Off), Next::Rest),
        };
        Ending { log, tell, next }
    }

    /// What went wrong, if anything did.
    fn failure(&self) -> Option<Notice> {
        if self.lost {
            return Some(match self.purpose {
                Purpose::Always => notices::MIC_LOST_ALWAYS.plain(),
                Purpose::Hold => notices::MIC_LOST_HOLD.plain(),
            });
        }
        if self.error.is_some() {
            return self.error.clone();
        }
        if !self.done {
            // Ended from here (STOP_GRACE, OPEN_LIMIT) or crashed.
            return Some(if self.open {
                notices::VOICE_UNFINISHED.plain()
            } else if self.allowed {
                notices::AUDIO_STUCK_RESTART.plain()
            } else {
                notices::MIC_NOT_OPEN.plain()
            });
        }
        if !self.open {
            return None;
        }
        quiet_error(
            self.purpose,
            self.silents,
            self.levels,
            self.loudest,
            self.from_file,
        )
    }
}

/// Everything heard: the settled phrases and the one still being spoken.
fn all_words(finals: &[String], partial: &str) -> String {
    let mut parts: Vec<&str> = finals.iter().map(String::as_str).collect();
    if !partial.is_empty() {
        parts.push(partial);
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A listening on a clock of its own.
    struct Run {
        session: Session,
        now: Instant,
        stopping: bool,
    }

    impl Run {
        fn new(purpose: Purpose) -> Self {
            let now = Instant::now();
            Self {
                session: Session::new(purpose, WakeWord::MyDive, false, now),
                now,
                stopping: false,
            }
        }

        fn open(purpose: Purpose) -> Self {
            let mut run = Self::new(purpose);
            run.line(r#"{"kind":"note","code":"mic_allowed"}"#);
            run.session.opened(false, run.now);
            run
        }

        fn line(&mut self, json: &str) -> Vec<Do> {
            self.session
                .line(serde_json::from_str(json).unwrap(), self.now)
        }

        fn says(&mut self, kind: &str, text: &str) -> Vec<Do> {
            self.line(&format!(r#"{{"kind":"{kind}","text":"{text}"}}"#))
        }

        /// The clock ticks `after` later, and nothing was heard meanwhile.
        fn tick(&mut self, after: Duration) -> Vec<Do> {
            self.now += after;
            self.session.tick(self.stopping, self.now)
        }

        /// The same, with the input sending its level all along.
        fn tick_with_sound(&mut self, after: Duration) -> Vec<Do> {
            self.now += after;
            self.says("level", "0.3");
            self.session.tick(self.stopping, self.now)
        }

        fn end(&mut self) -> (Option<Heard>, Next) {
            let ending = self.session.end(self.now);
            (ending.tell, ending.next)
        }
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn words(text: &str) -> Do {
        Do::Tell(Heard::Words { text: text.into() })
    }

    fn countdown(text: &str) -> Do {
        let text = text.into();
        Do::Tell(Heard::Countdown { text, ms: 3000 })
    }

    fn run_now(text: &str) -> Next {
        Next::Run {
            text: text.into(),
            wait: Duration::ZERO,
        }
    }

    fn error(kind: &mydive_core::notice::Kind) -> Option<Heard> {
        Some(Heard::Error {
            notice: kind.plain(),
        })
    }

    #[test]
    fn a_hold_shows_the_words_and_runs_them_at_the_end() {
        let mut run = Run::open(Purpose::Hold);
        assert_eq!(run.says("partial", "apri"), [words("apri")]);
        assert_eq!(run.says("final", "apri le note"), [words("apri le note")]);
        assert_eq!(run.says("partial", "e"), [words("apri le note e")]);
        run.says("final", "e scrivi ciao");
        run.says("done", "");
        assert!(run.session.done());
        let all = "apri le note e scrivi ciao".to_string();
        assert_eq!(run.end(), (None, run_now(&all)));
    }

    #[test]
    fn after_an_error_a_hold_runs_nothing_it_showed() {
        let mut run = Run::open(Purpose::Hold);
        run.says("final", "elimina tutto");
        assert_eq!(run.says("error", "it broke"), [], "it ends by itself");
        run.says("done", "");
        let notice = Notice::raw("it broke");
        assert_eq!(run.end(), (Some(Heard::Error { notice }), Next::Rest));
    }

    #[test]
    fn a_hold_too_long_is_dropped() {
        let mut run = Run::open(Purpose::Hold);
        run.says("final", "elimina tutto");
        assert_eq!(run.tick_with_sound(HOLD_LIMIT - secs(1)), []);
        assert_eq!(
            run.tick_with_sound(secs(1)),
            [Do::Drop(notices::VOICE_HELD.plain())]
        );
    }

    #[test]
    fn always_mode_takes_one_command_and_nothing_after_its_countdown() {
        let mut run = Run::open(Purpose::Always);
        assert_eq!(run.says("partial", "che bella"), [], "not for myDive");
        assert_eq!(
            run.says("partial", "myDive apri"),
            [words("apri")],
            "shown while spoken, without the wake word"
        );
        assert_eq!(
            run.says("final", "myDive, apri le note"),
            [
                Do::Log("settled: command".into()),
                countdown("apri le note")
            ]
        );
        assert_eq!(run.tick_with_sound(secs(2)), []);
        assert_eq!(run.tick_with_sound(secs(1)), [Do::Stop]);
        assert_eq!(run.says("partial", "elimina"), []);
        assert_eq!(run.says("final", "myDive, elimina tutto"), []);
        run.says("done", "");
        assert_eq!(run.end(), (None, run_now("apri le note")));
    }

    #[test]
    fn a_second_sentence_goes_on_with_the_command() {
        let mut run = Run::open(Purpose::Always);
        run.says("final", "myDive, quanto fa 12 × 7?");
        run.tick_with_sound(secs(2));
        assert_eq!(
            run.says("partial", "Spiegami"),
            [words("quanto fa 12 × 7? Spiegami")]
        );
        // The countdown waits for the sentence, as long as it takes.
        assert_eq!(run.tick_with_sound(secs(1)), []);
        run.says("partial", "Spiegami come");
        assert_eq!(run.tick_with_sound(SILENCE), [Do::Flush]);
        let all = "quanto fa 12 × 7? Spiegami come si calcola";
        assert_eq!(
            run.says("final", "Spiegami come si calcola")[1],
            countdown(all)
        );
        assert_eq!(run.tick_with_sound(secs(2)), []);
        // The wake word said again is not part of it.
        assert_eq!(
            run.says("final", "myDive, a mente")[1],
            countdown(&format!("{all} a mente"))
        );
        assert_eq!(run.tick_with_sound(COUNTDOWN), [Do::Stop]);
        run.says("done", "");
        assert_eq!(run.end(), (None, run_now(&format!("{all} a mente"))));
    }

    #[test]
    fn a_command_with_no_wake_word_is_not_taken_back_by_the_clock() {
        // In a conversation, and after a bare "myDive": the wait for the command is over, and the
        // tick that noticed it said so, which hid the command and called it off.
        let mut talk = Run::new(Purpose::Always);
        talk.session.opened(true, talk.now);
        let mut bare = Run::open(Purpose::Always);
        bare.says("final", "myDive");
        for mut run in [talk, bare] {
            assert_eq!(run.tick_with_sound(secs(1)), []);
            run.says("partial", "Spiegami");
            assert_eq!(
                run.says("final", "Spiegami come si calcola")[1],
                countdown("Spiegami come si calcola")
            );
            assert_eq!(run.tick_with_sound(Duration::from_millis(200)), []);
            assert_eq!(run.tick_with_sound(COUNTDOWN), [Do::Stop]);
            run.says("done", "");
            assert_eq!(run.end(), (None, run_now("Spiegami come si calcola")));
        }
    }

    #[test]
    fn a_command_called_off_in_the_same_phrase_never_counts_down() {
        // "Annulla" said less than SILENCE after the command settles together with it.
        let off = [Do::Log("settled: called off".into()), Do::Tell(Heard::Off)];
        let mut run = Run::new(Purpose::Always);
        run.session.opened(true, run.now);
        assert_eq!(run.says("final", "Apri le note, annulla"), off);
        assert_eq!(run.tick_with_sound(COUNTDOWN), []);
        // The same listening takes the next one, whose second sentence is called off with it.
        assert_eq!(
            run.says("final", "myDive, apri le note")[1],
            countdown("apri le note")
        );
        assert_eq!(run.says("final", "Scrivi il latte, no, annulla"), off);
        assert_eq!(run.tick_with_sound(COUNTDOWN), []);
        assert!(!run.session.counting());
    }

    #[test]
    fn a_command_waits_for_the_words_of_somebody_who_is_speaking() {
        let mut run = Run::open(Purpose::Always);
        run.says("final", "myDive, quanto fa 12 × 7?");
        run.tick_with_sound(secs(2));
        run.says("talking", "");
        // The countdown is over, and the first word has not come out yet.
        assert_eq!(run.tick_with_sound(secs(1)), []);
        run.now += Duration::from_millis(300);
        assert_eq!(
            run.says("partial", "Spiegami"),
            [words("quanto fa 12 × 7? Spiegami")]
        );
        // Noise that never becomes words holds it no longer than a word takes.
        let mut noisy = Run::open(Purpose::Always);
        noisy.says("talking", "");
        noisy.says("final", "myDive, apri le note");
        assert_eq!(noisy.tick_with_sound(COUNTDOWN), [Do::Stop]);
        let mut late = Run::open(Purpose::Always);
        late.says("final", "myDive, apri le note");
        late.now += COUNTDOWN - Duration::from_millis(100);
        late.says("talking", "");
        assert_eq!(late.tick_with_sound(secs(1)), []);
        assert_eq!(late.tick_with_sound(secs(1)), [Do::Stop]);
    }

    #[test]
    fn talk_in_the_room_does_not_hold_a_command_forever() {
        let mut run = Run::open(Purpose::Always);
        run.says("final", "myDive, apri le note");
        for _ in 0..15 {
            run.tick_with_sound(secs(2));
            run.says("partial", "e poi");
            run.says("final", "e poi");
        }
        assert_eq!(run.says("partial", "ancora"), []);
        assert_eq!(run.tick_with_sound(COUNTDOWN), [Do::Stop]);
    }

    #[test]
    fn a_command_is_called_off_by_voice_and_listening_goes_on() {
        let mut run = Run::open(Purpose::Always);
        run.says("final", "myDive, apri le note");
        run.says("partial", "annulla");
        assert_eq!(run.says("final", "Annulla.")[1], Do::Tell(Heard::Off));
        assert!(!run.session.counting());
        assert_eq!(run.tick_with_sound(secs(5)), []);
        assert_eq!(
            run.says("final", "myDive, apri il calendario")[1],
            countdown("apri il calendario")
        );
    }

    #[test]
    fn a_listening_that_ends_early_leaves_the_rest_of_the_countdown() {
        let mut run = Run::open(Purpose::Always);
        run.says("final", "myDive, apri le note");
        run.tick_with_sound(secs(1));
        run.says("done", "");
        let text = "apri le note".to_string();
        assert_eq!(
            run.end(),
            (
                None,
                Next::Run {
                    text,
                    wait: secs(2)
                }
            )
        );
        // In the middle of a second sentence: half a command does not run.
        let mut cut = Run::open(Purpose::Always);
        cut.says("final", "myDive, elimina i file");
        cut.says("partial", "ma non");
        cut.says("error", "it broke");
        let notice = Notice::raw("it broke");
        assert_eq!(cut.end().0, Some(Heard::Error { notice }));
    }

    #[test]
    fn a_pause_in_the_words_settles_the_phrase_once() {
        let mut run = Run::open(Purpose::Always);
        run.says("partial", "che bella");
        assert_eq!(run.tick_with_sound(secs(1)), []);
        run.says("partial", "che bella giornata");
        assert_eq!(run.tick_with_sound(secs(1)), [], "still speaking");
        assert_eq!(run.tick_with_sound(secs(1)), [Do::Flush]);
        assert_eq!(run.tick_with_sound(secs(1)), [], "once");
        // Hold mode settles on release, not on a pause.
        let mut hold = Run::open(Purpose::Hold);
        hold.says("partial", "apri");
        assert_eq!(hold.tick_with_sound(secs(3)), []);
    }

    #[test]
    fn the_bubble_goes_when_no_command_follows() {
        let mut run = Run::open(Purpose::Always);
        run.says("final", "myDive");
        assert_eq!(run.tick_with_sound(secs(1)), []);
        assert_eq!(run.tick_with_sound(secs(6)), [Do::Tell(Heard::Off)]);
        assert_eq!(run.tick_with_sound(secs(1)), []);

        // A conversation: its own end first.
        let mut talk = Run::new(Purpose::Always);
        let opened = talk.session.opened(true, talk.now);
        assert!(opened.contains(&Do::Tell(Heard::Follow {
            on: true,
            ms: 15_000
        })));
        assert_eq!(talk.tick_with_sound(secs(14)), []);
        assert_eq!(
            talk.tick_with_sound(secs(2)),
            [
                Do::Tell(Heard::Follow { on: false, ms: 0 }),
                Do::Tell(Heard::Off)
            ]
        );
    }

    #[test]
    fn a_microphone_that_never_opens_is_said_with_its_reason() {
        // Nothing from the helper: the permission. Trying again would only repeat it.
        let mut run = Run::new(Purpose::Always);
        assert_eq!(run.tick(secs(9)), []);
        assert_eq!(run.tick(secs(1)), [Do::End]);
        assert_eq!(run.end(), (error(&notices::MIC_NOT_OPEN), Next::Rest));

        // The user is being asked, or the speech model downloads: as long as it takes. Then the
        // time to open starts again, and a microphone that is allowed and does not open is the
        // audio service's: always mode tries again.
        let mut run = Run::new(Purpose::Always);
        run.line(r#"{"kind":"status","code":"mic_ask"}"#);
        assert_eq!(run.tick(secs(300)), []);
        run.line(r#"{"kind":"note","code":"mic_allowed"}"#);
        assert_eq!(run.tick(secs(9)), []);
        assert_eq!(run.tick(secs(1)), [Do::End]);
        assert_eq!(
            run.end(),
            (
                error(&notices::AUDIO_STUCK_RESTART),
                Next::Again(QuickEnds::OneMore)
            )
        );
    }

    #[test]
    fn an_input_that_stops_is_a_lost_microphone() {
        let mut run = Run::open(Purpose::Always);
        run.tick(secs(4));
        run.says("silent", "");
        assert_eq!(run.tick(secs(4)), [], "silence is not a lost input");
        assert_eq!(run.tick(secs(1)), [Do::End]);
        assert_eq!(
            run.end(),
            (
                error(&notices::MIC_LOST_ALWAYS),
                Next::Again(QuickEnds::OneMore)
            )
        );
        let mut hold = Run::open(Purpose::Hold);
        hold.says("final", "apri le note");
        assert_eq!(hold.tick(MIC_GAP), [Do::End]);
        assert_eq!(hold.end(), (error(&notices::MIC_LOST_HOLD), Next::Rest));

        // After "stop" the input closes on purpose.
        let mut stopped = Run::open(Purpose::Hold);
        stopped.stopping = true;
        assert_eq!(stopped.tick(MIC_GAP), []);
        // An audio file sends no level while the recognizer finishes.
        let mut file = Run::open(Purpose::Always);
        file.session.from_file = true;
        assert_eq!(file.tick(MIC_GAP), []);
    }

    #[test]
    fn a_muted_input_is_said_and_taken_back() {
        let muted = |todo: &[Do]| {
            todo.iter().find_map(|d| match d {
                Do::Tell(Heard::Muted { on, .. }) => Some(*on),
                _ => None,
            })
        };
        let mut run = Run::open(Purpose::Always);
        assert_eq!(muted(&run.says("silent", "")), None);
        run.now += MUTED_AFTER;
        assert_eq!(muted(&run.says("silent", "")), Some(true));
        assert_eq!(muted(&run.says("silent", "")), None, "said once");
        assert_eq!(muted(&run.says("level", "0.2")), Some(false));
        assert_eq!(muted(&run.says("level", "0.2")), None);
        // A hold says it when it ends.
        let mut hold = Run::open(Purpose::Hold);
        for _ in 0..6 {
            assert_eq!(muted(&hold.says("silent", "")), None);
            hold.now += secs(3);
        }
        hold.says("done", "");
        assert_eq!(hold.end(), (error(&notices::MIC_MUTED), Next::Rest));
    }

    #[test]
    fn a_failed_recognizer_ends_always_mode_and_it_tries_again() {
        let mut run = Run::open(Purpose::Always);
        assert_eq!(run.says("error", "it broke"), [Do::End]);
        let (tell, next) = run.end();
        let notice = Notice::raw("it broke");
        assert_eq!(tell, Some(Heard::Error { notice }));
        assert_eq!(next, Next::Again(QuickEnds::OneMore));
        // A minute of work: the waits start again, from the first.
        run.now += secs(60);
        assert_eq!(run.end().1, Next::Again(QuickEnds::Now(1)));
        // Failed before the microphone was even allowed: this Mac cannot listen.
        let mut never = Run::new(Purpose::Always);
        never.says("error", "no such language");
        never.says("done", "");
        assert_eq!(never.end().1, Next::Rest);
    }

    #[test]
    fn always_mode_listens_again_after_a_listening_with_nothing_for_it() {
        let mut run = Run::open(Purpose::Always);
        run.says("final", "che bella giornata");
        run.says("done", "");
        let off = Some(Heard::Off);
        let at_once = Next::Again(QuickEnds::OneMore);
        assert_eq!(run.end(), (off.clone(), at_once));
        run.now += secs(10);
        assert_eq!(run.end(), (off.clone(), Next::Again(QuickEnds::Now(0))));
        // A hold with nothing said rests; a helper that ended before listening says so.
        let mut hold = Run::open(Purpose::Hold);
        hold.says("done", "");
        assert_eq!(hold.end(), (off, Next::Rest));
        let mut never = Run::new(Purpose::Always);
        never.says("done", "");
        assert_eq!(never.end(), (error(&notices::VOICE_ENDED), Next::Rest));
    }

    #[test]
    fn hold_mode_runs_every_word_heard() {
        let finals = ["Apri la calcolatrice".to_string()];
        assert_eq!(
            all_words(&finals, "e calcola 1234 × 56"),
            "Apri la calcolatrice e calcola 1234 × 56"
        );
        assert_eq!(all_words(&[], ""), "");
    }
}
