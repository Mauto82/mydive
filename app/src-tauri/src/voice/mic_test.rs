//! The microphone test in the settings: what it hears is shown, nothing runs.

use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdout};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mydive_core::Notice;
use mydive_store::WakeWord;
use serde::Serialize;

use super::helper::{self, Helper, Line};
use super::silence::{MIC_GAP, MUTED_TEST, Silence};
use super::wake::{Settled, Wake};
use super::{Purpose, Setup};
use crate::notices;

/// What the settings window's microphone test is told ("mic-test").
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tested {
    Level {
        level: f32,
    },
    /// The words heard; `wake` when they start with myDive as always mode would take it.
    Words {
        text: String,
        wake: bool,
    },
    /// What the helper said about the microphone (the one in use, a change); None takes it back.
    Note {
        notice: Option<Notice>,
    },
    Error {
        notice: Notice,
    },
    End,
}

/// How long a microphone test listens.
pub const TEST_LIMIT: Duration = Duration::from_secs(20);

/// What each line of the helper means in a test, as always mode would take it.
struct Check {
    started: Instant,
    wake: Wake,
    /// The last line about the input's sound, once the microphone is open.
    sound: Option<Instant>,
    silence: Silence,
}

impl Check {
    fn new(word: WakeWord, now: Instant) -> Self {
        Self {
            started: now,
            wake: Wake::new(word),
            sound: None,
            silence: Silence::default(),
        }
    }

    fn line(&mut self, line: Line, now: Instant) -> Vec<Tested> {
        match line.kind.as_str() {
            "ready" => {
                self.sound = Some(now);
                vec![]
            }
            "level" => {
                let Ok(level) = line.text.parse() else {
                    return vec![];
                };
                self.sound = Some(now);
                let mut told = Vec::new();
                if self.silence.sound() {
                    // The note goes: the input sends sound again.
                    told.push(Tested::Note { notice: None });
                }
                told.push(Tested::Level { level });
                told
            }
            "silent" => {
                self.sound = Some(now);
                let mut told = vec![Tested::Level { level: 0.0 }];
                if self.silence.silent(now, MUTED_TEST) {
                    told.push(Tested::Note {
                        notice: Some(notices::MIC_MUTED.plain()),
                    });
                }
                told
            }
            // As always mode decides: the wake word in the words being spoken counts.
            "partial" => {
                self.wake.hearing(&line.text, now);
                vec![Tested::Words {
                    wake: self.wake.heard_wake(),
                    text: line.text,
                }]
            }
            "final" => {
                let taken = self.wake.settle(&line.text, now);
                vec![Tested::Words {
                    wake: !matches!(taken, Settled::Forget),
                    text: line.text,
                }]
            }
            "note" | "status" => vec![Tested::Note {
                notice: Some(line.notice()),
            }],
            "error" => vec![Tested::Error {
                notice: line.notice(),
            }],
            _ => vec![],
        }
    }

    /// The clock: what to say, and whether the test is over.
    fn tick(&self, now: Instant) -> (Option<Tested>, bool) {
        if self.sound.is_some_and(|t| now.duration_since(t) >= MIC_GAP) {
            let notice = notices::MIC_LOST.plain();
            return (Some(Tested::Error { notice }), true);
        }
        (None, now.duration_since(self.started) >= TEST_LIMIT)
    }
}

/// The microphone test in the settings: the chosen input and gain, its level and the words
/// heard, nothing run. Voice is closed meanwhile, or "myDive, …" said as a test would run.
#[derive(Default)]
pub struct MicTest {
    helper: Helper,
    now: Mutex<Option<(u64, Child)>>,
    next: AtomicU64,
    /// From the click to the helper running: voice must not reopen in between (a cancelled
    /// countdown, the previous test ending, the kill switch).
    opening: AtomicBool,
}

impl MicTest {
    pub fn running(&self) -> bool {
        self.opening.load(Ordering::SeqCst) || self.now.lock().unwrap().is_some()
    }

    /// Called before closing voice for a test; `start` clears it, whatever its outcome.
    pub fn opening(&self) {
        self.opening.store(true, Ordering::SeqCst);
    }

    pub fn start(
        self: &Arc<Self>,
        setup: &Setup,
        tell: impl Fn(Tested) + Send + Sync + 'static,
        ended: impl FnOnce() + Send + 'static,
    ) -> Result<(), Notice> {
        self.opening();
        let started = self.open(setup, tell, ended);
        self.opening.store(false, Ordering::SeqCst);
        started
    }

    fn open(
        self: &Arc<Self>,
        setup: &Setup,
        tell: impl Fn(Tested) + Send + Sync + 'static,
        ended: impl FnOnce() + Send + 'static,
    ) -> Result<(), Notice> {
        self.stop();
        // The test checks what always mode hears, with always mode's engine.
        let args = helper::args(setup, Purpose::Always);
        let (child, out) = self.helper.start(&args)?;
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        *self.now.lock().unwrap() = Some((id, child));
        let check = Arc::new(Mutex::new(Check::new(setup.word, Instant::now())));
        let tell = Arc::new(tell);
        {
            let (test, check, tell) = (self.clone(), check.clone(), tell.clone());
            std::thread::spawn(move || {
                while test.is(id) {
                    std::thread::sleep(Duration::from_millis(200));
                    let (say, over) = check.lock().unwrap().tick(Instant::now());
                    if let Some(said) = say {
                        tell(said);
                    }
                    if over {
                        test.end(id);
                    }
                }
            });
        }
        let test = self.clone();
        std::thread::spawn(move || {
            read(out, &check, &*tell);
            test.end(id);
            tell(Tested::End);
            ended();
        });
        Ok(())
    }

    fn is(&self, id: u64) -> bool {
        self.now
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(i, _)| *i == id)
    }

    fn end(&self, id: u64) {
        let mut now = self.now.lock().unwrap();
        if now.as_ref().is_some_and(|(i, _)| *i == id)
            && let Some((_, mut child)) = now.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn stop(&self) {
        if let Some((_, mut child)) = self.now.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn read(out: ChildStdout, check: &Mutex<Check>, tell: &impl Fn(Tested)) {
    for line in BufReader::new(out).lines() {
        let Ok(line) = line else { break };
        let Ok(line) = serde_json::from_str::<Line>(&line) else {
            continue;
        };
        if line.kind == "done" {
            break;
        }
        let told = check.lock().unwrap().line(line, Instant::now());
        told.into_iter().for_each(tell);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::voice::helper::stand_in;

    fn say(check: &mut Check, now: Instant, kind: &str, text: &str) -> Vec<Tested> {
        let json = format!(r#"{{"kind":"{kind}","text":"{text}"}}"#);
        check.line(serde_json::from_str(&json).unwrap(), now)
    }

    #[test]
    fn a_test_marks_the_words_that_would_wake_mydive() {
        let now = Instant::now();
        let mut check = Check::new(WakeWord::MyDive, now);
        let words = |text: &str, wake| {
            [Tested::Words {
                text: text.into(),
                wake,
            }]
        };
        assert_eq!(say(&mut check, now, "partial", "che"), words("che", false));
        let other = "che bella giornata";
        assert_eq!(say(&mut check, now, "final", other), words(other, false));
        let command = "myDive apri le note";
        assert_eq!(
            say(&mut check, now, "partial", command),
            words(command, true)
        );
        assert_eq!(say(&mut check, now, "final", command), words(command, true));
        assert_eq!(
            say(&mut check, now, "final", "myDive"),
            words("myDive", true)
        );
    }

    #[test]
    fn a_test_says_silence_soon_and_takes_it_back() {
        let t = Instant::now();
        let mut check = Check::new(WakeWord::MyDive, t);
        let quiet = Tested::Level { level: 0.0 };
        assert_eq!(say(&mut check, t, "silent", "").len(), 1, "only the level");
        let muted = Tested::Note {
            notice: Some(notices::MIC_MUTED.plain()),
        };
        let later = t + MUTED_TEST;
        assert_eq!(say(&mut check, later, "silent", ""), [quiet, muted]);
        assert_eq!(
            say(&mut check, later, "level", "0.5"),
            [Tested::Note { notice: None }, Tested::Level { level: 0.5 }]
        );
    }

    #[test]
    fn a_test_ends_at_its_time_or_when_the_input_stops() {
        let t = Instant::now();
        let mut check = Check::new(WakeWord::MyDive, t);
        // Not open yet: no sound is expected.
        assert_eq!(check.tick(t + MIC_GAP), (None, false));
        say(&mut check, t, "ready", "");
        let lost = Tested::Error {
            notice: notices::MIC_LOST.plain(),
        };
        assert_eq!(check.tick(t + MIC_GAP), (Some(lost), true));
        let end = t + TEST_LIMIT;
        say(&mut check, end, "level", "0.5");
        assert_eq!(check.tick(end), (None, true));
    }

    #[test]
    fn voice_waits_for_the_test_and_hears_when_it_ends() {
        let script = r#"echo '{"kind":"ready"}'
            echo '{"kind":"level","text":"0.5"}'
            read order"#;
        let test = Arc::new(MicTest {
            helper: stand_in("test", script),
            ..MicTest::default()
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let (told, over) = (tx.clone(), tx);
        test.start(
            &Setup::default(),
            move |t| told.send(Some(t)).unwrap(),
            move || over.send(None).unwrap(),
        )
        .unwrap();
        assert!(test.running());
        let next = || rx.recv_timeout(Duration::from_secs(8)).unwrap();
        assert_eq!(next(), Some(Tested::Level { level: 0.5 }));
        test.stop();
        assert_eq!(next(), Some(Tested::End));
        assert_eq!(next(), None, "voice may listen again");
        assert!(!test.running());
        // A test that cannot start leaves voice free.
        let gone = Arc::new(MicTest::default());
        let failed = gone.start(&Setup::default(), |_| {}, || {});
        assert!(failed.unwrap_err().is(&notices::VOICE_HELPER_MISSING));
        assert!(!gone.running());
    }
}
