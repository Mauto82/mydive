//! Voice: runs the `mydive-listen` helper (Apple's on-device speech recognition, a Swift-only
//! API: experiments section 33) and turns what it hears into tasks.
//!
//! - Hold: listens while the right Option key or the orb is held; on release the words run.
//! - Always: listens whenever no task runs. After each pause ([`SILENCE`]) the phrase is settled
//!   ("flush" to the helper, which keeps a phrase open across pauses); a settled phrase with
//!   "myDive" and words after it runs, anything else is forgotten. Settled, because a partial can
//!   drop the wake word that the settled phrase has ("Dive apri…" became "ma Dive apri…").
//!
//! The HUD follows along through `voice` events ([`Heard`]).

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mydive_store::Voice;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

/// How long a pause settles a phrase in always mode: the command runs once the speaker stops.
pub const SILENCE: Duration = Duration::from_millis(1400);
/// The wake word, also given to the recognizer as a name it may not know.
pub const WAKE_WORD: &str = "myDive";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Hold,
    Always,
}

/// What the HUD is told.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Heard {
    /// The microphone is open.
    Listening {
        purpose: Purpose,
    },
    /// The words so far (in always mode, only those after the wake word).
    Words {
        text: String,
    },
    /// These words run as a task now.
    Run {
        text: String,
    },
    /// Something to say meanwhile (the speech model is downloading).
    Status {
        text: String,
    },
    /// Listening ended with nothing to run.
    Off,
    Error {
        text: String,
    },
}

#[derive(Deserialize)]
struct Line {
    kind: String,
    #[serde(default)]
    text: String,
}

struct Listening {
    /// Which listening this is: a reader that finds another one (or none) was cancelled.
    id: u64,
    child: Child,
    stdin: ChildStdin,
    purpose: Purpose,
}

#[derive(Default)]
pub struct Ears {
    now: Mutex<Option<Listening>>,
    next: AtomicU64,
}

/// How "myDive" comes out of the recognizers: "My Dive" (SpeechTranscriber), "ma Dive"
/// (Italian dictation), "ma i dive" (Italian SpeechTranscriber), "mai daiv" (said the Italian
/// way). One word, two, or "ma i" and the second.
const WAKE_FIRST: [&str; 4] = ["my", "mai", "ma", "may"];
const WAKE_SECOND: [&str; 3] = ["dive", "daiv", "daive"];

/// The command in a phrase: what follows the last "myDive" (see [`WAKE_FIRST`]), without the
/// comma or colon after it. None when the wake word is not there or nothing follows it yet.
pub fn wake_command(text: &str) -> Option<String> {
    let rest = text[wake_end(text)?..]
        .trim_start_matches(|c: char| c.is_whitespace() || ",.:;!?-".contains(c))
        .trim();
    (!rest.is_empty()).then(|| rest.to_string())
}

/// Where the last "myDive" in a phrase ends.
fn wake_end(text: &str) -> Option<usize> {
    // Words with where they end; a hyphen joins ("My-Dive"), so it splits too.
    let words: Vec<(String, usize)> = text
        .char_indices()
        .filter(|&(i, c)| {
            c.is_alphanumeric()
                && text[..i]
                    .chars()
                    .next_back()
                    .is_none_or(|p| !p.is_alphanumeric())
        })
        .map(|(i, _)| {
            let len = text[i..]
                .find(|c: char| !c.is_alphanumeric())
                .unwrap_or(text.len() - i);
            (text[i..i + len].to_lowercase(), i + len)
        })
        .collect();
    let first = |w: &str| WAKE_FIRST.contains(&w);
    let second = |w: &str| WAKE_SECOND.contains(&w);
    let mut found = None;
    for (k, (w, end)) in words.iter().enumerate() {
        let joined = WAKE_FIRST
            .iter()
            .any(|f| w.strip_prefix(f).is_some_and(second));
        let two = second(w) && k > 0 && first(&words[k - 1].0);
        let ma_i = second(w) && k > 1 && words[k - 1].0 == "i" && words[k - 2].0 == "ma";
        if joined || two || ma_i {
            found = Some(*end);
        }
    }
    found
}

/// Everything heard: the settled phrases and the one still being spoken.
fn all_words(finals: &[String], partial: &str) -> String {
    let mut parts: Vec<&str> = finals.iter().map(String::as_str).collect();
    if !partial.is_empty() {
        parts.push(partial);
    }
    parts.join(" ")
}

fn helper_path() -> Option<std::path::PathBuf> {
    // Tauri puts the sidecar next to the app's executable, without its target suffix.
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("mydive-listen");
    p.exists().then_some(p)
}

impl Ears {
    fn current(&self) -> Option<u64> {
        self.now.lock().unwrap().as_ref().map(|l| l.id)
    }

    /// Opens the microphone. `then` gets the words to run when listening ends with some.
    pub fn listen(
        self: &Arc<Self>,
        app: &AppHandle,
        purpose: Purpose,
        locale: &str,
        then: impl Fn(&AppHandle, String) + Send + 'static,
    ) {
        let mut now = self.now.lock().unwrap();
        if now.is_some() {
            return;
        }
        let Some(path) = helper_path() else {
            let _ = app.emit(
                "voice",
                Heard::Error {
                    text: "voice needs macOS 26 or later".into(),
                },
            );
            return;
        };
        let mut cmd = Command::new(path);
        cmd.args(["--word", WAKE_WORD]);
        if !locale.is_empty() {
            cmd.args(["--locale", locale]);
        }
        // Tests in a VM without a microphone: an audio file plays as if spoken.
        if let Ok(file) = std::env::var("MYDIVE_VOICE_FILE") {
            cmd.args(["--file", &file]);
        }
        let spawned = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                let _ = app.emit(
                    "voice",
                    Heard::Error {
                        text: format!("could not listen: {e}"),
                    },
                );
                return;
            }
        };
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return;
        };
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        *now = Some(Listening {
            id,
            child,
            stdin,
            purpose,
        });
        drop(now);

        let ears = self.clone();
        let app = app.clone();
        std::thread::spawn(move || {
            let mut finals: Vec<String> = Vec::new();
            let mut partial = String::new();
            let mut error = None;
            // In always mode, when the words being spoken last changed: a pause settles them.
            let changed: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
            if purpose == Purpose::Always {
                let (ears, changed) = (ears.clone(), changed.clone());
                std::thread::spawn(move || {
                    while ears.current() == Some(id) {
                        std::thread::sleep(Duration::from_millis(200));
                        let mut c = changed.lock().unwrap();
                        if c.is_some_and(|t| t.elapsed() >= SILENCE) {
                            *c = None;
                            ears.send(id, "flush");
                        }
                    }
                });
            }
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Ok(l) = serde_json::from_str::<Line>(&line) else {
                    continue;
                };
                match l.kind.as_str() {
                    "ready" => {
                        let _ = app.emit("voice", Heard::Listening { purpose });
                    }
                    "partial" | "final" => {
                        let settled = l.kind == "final";
                        if settled {
                            finals.push(l.text);
                            partial.clear();
                        } else {
                            partial = l.text;
                            *changed.lock().unwrap() = Some(Instant::now());
                        }
                        let all = all_words(&finals, &partial);
                        if purpose == Purpose::Hold {
                            let _ = app.emit("voice", Heard::Words { text: all });
                            continue;
                        }
                        let command = wake_command(&all);
                        if let Some(text) = &command {
                            let _ = app.emit("voice", Heard::Words { text: text.clone() });
                        }
                        if settled {
                            if command.is_some() {
                                // "myDive, …" and a pause: that is the command.
                                ears.send(id, "stop");
                            } else if wake_end(&all).is_none() {
                                // Not for myDive. A bare "myDive" stays, for the words after it.
                                finals.clear();
                            }
                        }
                    }
                    "status" => {
                        let _ = app.emit("voice", Heard::Status { text: l.text });
                    }
                    "error" => error = Some(l.text),
                    "done" => break,
                    _ => {}
                }
            }
            let mut now = ears.now.lock().unwrap();
            if now.as_ref().map(|l| l.id) != Some(id) {
                // Cancelled: what was heard goes nowhere.
                return;
            }
            if let Some(mut l) = now.take() {
                drop(now);
                let _ = l.child.wait();
            }
            let all = all_words(&finals, &partial);
            let command = match purpose {
                Purpose::Hold => Some(all.trim().to_string()).filter(|t| !t.is_empty()),
                Purpose::Always => wake_command(&all),
            };
            match (command, error) {
                (Some(text), _) => {
                    let _ = app.emit("voice", Heard::Run { text: text.clone() });
                    then(&app, text);
                }
                (None, Some(text)) => {
                    let _ = app.emit("voice", Heard::Error { text });
                }
                (None, None) => {
                    let _ = app.emit("voice", Heard::Off);
                    // Always mode with nothing for myDive (the helper ended): listen again, not
                    // in a tight loop if it keeps ending.
                    if purpose == Purpose::Always {
                        std::thread::sleep(Duration::from_secs(1));
                        then(&app, String::new());
                    }
                }
            }
        });
    }

    /// Ends listening; what was said so far still comes out.
    pub fn stop(&self) {
        if let Some(id) = self.current() {
            self.send(id, "stop");
        }
    }

    /// A command for the helper ("stop", "flush"), if listening `id` is still the one running.
    fn send(&self, id: u64, line: &str) {
        if let Some(l) = self.now.lock().unwrap().as_mut().filter(|l| l.id == id) {
            let _ = writeln!(l.stdin, "{line}");
            let _ = l.stdin.flush();
        }
    }

    /// Ends listening and drops what was heard (a task started another way, voice turned off).
    pub fn cancel(&self) {
        if let Some(mut l) = self.now.lock().unwrap().take() {
            let _ = l.child.kill();
            let _ = l.child.wait();
        }
    }

    pub fn purpose(&self) -> Option<Purpose> {
        self.now.lock().unwrap().as_ref().map(|l| l.purpose)
    }
}

/// The voice setting as it is now.
pub fn mode(app: &AppHandle) -> (Voice, String) {
    let state = app.state::<crate::AppState>();
    let s = state.store.lock().unwrap().settings().unwrap_or_default();
    (s.voice, s.voice_locale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_what_follows_the_wake_word() {
        assert_eq!(
            wake_command("Che ore sono? My Dive, apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
        assert_eq!(
            wake_command("myDive: open Calculator.").as_deref(),
            Some("open Calculator.")
        );
        assert_eq!(
            wake_command("my-dive apri le note").as_deref(),
            Some("apri le note")
        );
        // Italian dictation and the Italian way of saying it.
        assert_eq!(
            wake_command("Che bella giornata oggi, ma Dive apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
        assert_eq!(
            wake_command("Mai daiv, apri Safari").as_deref(),
            Some("apri Safari")
        );
        assert_eq!(
            wake_command("oggi, ma i dive apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
        assert_eq!(
            wake_command("Mydive open Notes").as_deref(),
            Some("open Notes")
        );
        // The last one counts: a correction repeats it.
        assert_eq!(
            wake_command("my dive apri mail, no, my dive apri note").as_deref(),
            Some("apri note")
        );
    }

    #[test]
    fn no_wake_word_no_command() {
        assert_eq!(wake_command("apri la calcolatrice"), None);
        assert_eq!(wake_command("my diver is late"), None);
        assert_eq!(wake_command("amy dive"), None);
        assert_eq!(wake_command("ma dove vai"), None);
        assert_eq!(wake_command("ma i dati"), None);
        assert_eq!(wake_command("le dive del cinema"), None);
        assert_eq!(wake_command("così è, mà dive"), None);
        assert_eq!(wake_command("My Dive,"), None);
    }
}
