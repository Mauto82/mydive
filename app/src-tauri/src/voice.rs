//! Voice: runs the `mydive-listen` helper (Apple's on-device speech recognition, a Swift-only
//! API: experiments section 33) and turns what it hears into tasks.
//!
//! - Hold: listens while the right Option key (held alone for [`HOLD_DELAY`], see [`HoldKey`]) or
//!   the orb is held; on release the words run. Another key while it is held drops them.
//! - Always: listens whenever no task runs. After each pause ([`SILENCE`]) the phrase is settled
//!   ("flush" to the helper, which keeps a phrase open across pauses). A settled phrase that
//!   starts with "myDive" is a command ([`Wake`]); lib.rs shows it with a countdown the user can
//!   cancel before it runs. Anything else is forgotten. Settled, because a partial can drop the
//!   wake word that the settled phrase has ("Dive apri…" became "ma Dive apri…").
//!
//! The HUD follows along through `voice` events ([`Heard`]).

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mydive_store::Voice;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

/// How long a pause settles a phrase in always mode: the command is taken once the speaker stops.
pub const SILENCE: Duration = Duration::from_millis(1400);
/// The wake word, also given to the recognizer as a name it may not know.
pub const WAKE_WORD: &str = "myDive";
/// How long a "myDive" said alone waits for the command in the next phrase.
pub const WAKE_WINDOW: Duration = Duration::from_secs(6);
/// How long the right Option key must be held alone before the microphone opens: Option is also
/// how @, # and accents are typed.
pub const HOLD_DELAY: Duration = Duration::from_millis(300);
/// The longest hold. A hold that goes on longer (a key up that never came) is dropped, not run.
pub const HOLD_LIMIT: Duration = Duration::from_secs(60);
/// The oldest macOS the helper runs on (SpeechAnalyzer).
pub const MIN_MACOS: u32 = 26;
/// After "stop", how long the helper gets to hand over what it heard before it is ended.
pub const STOP_GRACE: Duration = Duration::from_secs(4);
/// How long the microphone may take to open, a speech model download aside.
pub const OPEN_LIMIT: Duration = Duration::from_secs(10);
/// Level lines (about 12 a second) a listening must have had before silence counts as "no sound".
const SILENT_LEVELS: u32 = 6;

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
        text: String,
    },
    /// How loud the microphone is, 0 to 1: shown so the user sees it hears them.
    Level {
        level: f32,
    },
    /// Nothing to run (listening ended, a phrase was not for myDive, a command was cancelled).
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
    /// The spoken command waiting out its countdown, by token; cancelling clears it.
    counting: Mutex<Option<u64>>,
    /// Always-mode listenings in a row that ended soon after they started.
    quick_ends: AtomicU32,
}

/// The voice log (Logs/org.mydive.desktop/voice.log): what the helper did, so "it does not hear
/// me" can be told apart from "it hears and does not understand". Not the words: in always mode
/// the microphone hears every conversation in the room. Past VOICE_LOG_MAX it starts over, the
/// previous one kept as voice.old.log.
fn voice_log(app: &AppHandle) -> Option<std::fs::File> {
    let dir = app.path().app_log_dir().ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("voice.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > VOICE_LOG_MAX) {
        let _ = std::fs::rename(&path, dir.join("voice.old.log"));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

const VOICE_LOG_MAX: u64 = 512 * 1024;

/// A helper line as the voice log keeps it: the levels left out (about 12 a second), and of what
/// was heard only how long it was.
fn loggable(line: &str, parsed: Option<&Line>) -> Option<String> {
    match parsed.map(|l| l.kind.as_str()) {
        Some("level") => None,
        Some(kind @ ("partial" | "final")) => Some(format!(
            "{kind}: {} characters",
            parsed.map_or(0, |l| l.text.chars().count())
        )),
        _ => Some(line.to_string()),
    }
}

fn log_line(log: &mut Option<std::fs::File>, started: Instant, line: &str) {
    if let Some(f) = log {
        let _ = writeln!(f, "{:>6} ms  {line}", started.elapsed().as_millis());
    }
}

/// A test audio file (MYDIVE_VOICE_FILE) already gave a command: it does not play again, or
/// always mode would run that command forever.
static FILE_SPENT: AtomicBool = AtomicBool::new(false);

/// How "myDive" comes out of the recognizers: "My Dive" (SpeechTranscriber), "ma Dive"
/// (Italian dictation), "ma i dive" (Italian SpeechTranscriber), "mai daiv" (said the Italian
/// way). One word, two, or "ma i" and the second. Only forms seen in the tests: each one more is
/// a phrase more that wakes myDive ("may dive" is everyday English).
const WAKE_FIRST: [&str; 3] = ["my", "mai", "ma"];
const WAKE_SECOND: [&str; 3] = ["dive", "daiv", "daive"];

/// The words of a phrase, lowercase, with where each ends; a hyphen splits ("My-Dive").
fn words(text: &str) -> Vec<(String, usize)> {
    text.char_indices()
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
        .collect()
}

/// Where "myDive" ends, when the phrase starts with it. Only at the start: a phrase that merely
/// mentions myDive ("I use My Dive at work") is not talking to it.
fn wake_end(text: &str) -> Option<usize> {
    let w = words(text);
    let second = |k: usize| {
        w.get(k)
            .is_some_and(|(s, _)| WAKE_SECOND.contains(&s.as_str()))
    };
    let (first, end) = w.first()?;
    if WAKE_FIRST.iter().any(|f| {
        first
            .strip_prefix(f)
            .is_some_and(|r| WAKE_SECOND.contains(&r))
    }) {
        return Some(*end);
    }
    if WAKE_FIRST.contains(&first.as_str()) && second(1) {
        return Some(w[1].1);
    }
    if first == "ma" && w.get(1).is_some_and(|(s, _)| s == "i") && second(2) {
        return Some(w[2].1);
    }
    None
}

/// The command in a phrase that starts with "myDive" (see [`WAKE_FIRST`]): what follows it,
/// without the comma or colon after it. None when the phrase does not start with the wake word
/// or nothing follows it.
pub fn wake_command(text: &str) -> Option<String> {
    let rest = text[wake_end(text)?..]
        .trim_start_matches(|c: char| c.is_whitespace() || ",.:;!?-".contains(c))
        .trim();
    (!rest.is_empty()).then(|| rest.to_string())
}

/// What always mode does with a settled phrase.
#[derive(Debug, PartialEq)]
pub enum Settled {
    /// "myDive, …": these words are the command.
    Command(String),
    /// "myDive" alone: the next phrase, if it comes within [`WAKE_WINDOW`], is the command.
    Armed,
    /// Not for myDive: forgotten.
    Forget,
}

/// The wake word over settled phrases (always mode).
#[derive(Default)]
pub struct Wake {
    /// When a bare "myDive" was heard.
    armed: Option<Instant>,
}

impl Wake {
    pub fn settle(&mut self, phrase: &str, now: Instant) -> Settled {
        let was_armed = self.armed(now);
        self.armed = None;
        if let Some(command) = wake_command(phrase) {
            return Settled::Command(command);
        }
        if wake_end(phrase).is_some() {
            self.armed = Some(now);
            return Settled::Armed;
        }
        match phrase.trim() {
            p if was_armed && !p.is_empty() => Settled::Command(p.to_string()),
            _ => Settled::Forget,
        }
    }

    /// A bare "myDive" is still waiting for its command.
    pub fn armed(&self, now: Instant) -> bool {
        self.armed
            .is_some_and(|t| now.saturating_duration_since(t) <= WAKE_WINDOW)
    }
}

/// The right Option key as hold to talk. The microphone opens once the key has been held alone
/// for [`HOLD_DELAY`]; another key or a click while it is down means it was a modifier, and what
/// was heard is dropped.
#[derive(Default)]
pub struct HoldKey {
    /// The press going on, by number: a timer for an older press does nothing.
    down: Option<u64>,
    spoiled: bool,
    presses: u64,
}

impl HoldKey {
    /// The key went down: the press to wait [`HOLD_DELAY`] for, if it is a new one.
    pub fn down(&mut self) -> Option<u64> {
        if self.down.is_some() {
            return None;
        }
        self.presses += 1;
        self.down = Some(self.presses);
        self.spoiled = false;
        Some(self.presses)
    }

    /// Another key or a click while the Option key is down. True the first time: drop the words.
    pub fn other(&mut self) -> bool {
        let first = self.down.is_some() && !self.spoiled;
        self.spoiled |= first;
        first
    }

    /// The key came up. True when what was heard runs; false when it is dropped.
    pub fn up(&mut self) -> bool {
        self.down.take().is_some() && !self.spoiled
    }

    /// Press `press` has waited [`HOLD_DELAY`]: open the microphone if it is still held alone.
    pub fn due(&self, press: u64) -> bool {
        self.down == Some(press) && !self.spoiled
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

/// How long always mode waits before listening again after a listening that ended by itself:
/// a second, doubling while listenings keep ending within seconds (the helper failing), up to a
/// minute.
fn relisten_delay(quick_ends: u32) -> Duration {
    Duration::from_secs(1 << quick_ends.min(6)).min(Duration::from_secs(60))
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

    /// Opens the microphone, if nothing is listening and `may` (checked while no one else can
    /// open or close it: a task starting at the same moment wins). `then` gets the words to run
    /// when listening ends with some, or (always mode) an empty string to listen again.
    pub fn listen(
        self: &Arc<Self>,
        app: &AppHandle,
        purpose: Purpose,
        locale: &str,
        may: impl FnOnce() -> bool,
        then: impl Fn(&AppHandle, String, Purpose) + Send + 'static,
    ) {
        let mut now = self.now.lock().unwrap();
        if now.is_some() || !may() {
            return;
        }
        let error = |text: String| {
            let _ = app.emit("voice", Heard::Error { text });
        };
        if mydive_macos::os_major() < MIN_MACOS {
            return error(format!("voice needs macOS {MIN_MACOS} or later"));
        }
        let Some(path) = helper_path() else {
            return error("the voice helper (mydive-listen) is missing from the app".into());
        };
        let mut cmd = Command::new(path);
        cmd.args(["--word", WAKE_WORD]);
        if !locale.is_empty() {
            cmd.args(["--locale", locale]);
        }
        // Tests in a VM without a microphone: an audio file plays as if spoken, until it has
        // given a command once.
        let file = std::env::var("MYDIVE_VOICE_FILE").ok();
        if file.is_some() && FILE_SPENT.load(Ordering::SeqCst) {
            return;
        }
        if let Some(file) = &file {
            cmd.args(["--file", file]);
        }
        let spawned = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => return error(format!("could not listen: {e}")),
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
        let from_file = file.is_some();
        std::thread::spawn(move || {
            let started = Instant::now();
            // Whether the microphone is open, and whether the helper said it is busy first (the
            // speech model downloading): until one of them, OPEN_LIMIT runs.
            let opened = Arc::new(AtomicBool::new(false));
            let busy = Arc::new(AtomicBool::new(false));
            let mut log = voice_log(&app);
            log_line(&mut log, started, &format!("listen {purpose:?}"));
            let wake = Arc::new(Mutex::new(Wake::default()));
            // In always mode, when the words being spoken last changed: a pause settles them.
            let changed: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
            {
                let (ears, app, wake, changed) =
                    (ears.clone(), app.clone(), wake.clone(), changed.clone());
                let (opened, busy) = (opened.clone(), busy.clone());
                std::thread::spawn(move || {
                    let mut armed = false;
                    while ears.current() == Some(id) {
                        std::thread::sleep(Duration::from_millis(200));
                        if !opened.load(Ordering::SeqCst)
                            && !busy.load(Ordering::SeqCst)
                            && started.elapsed() >= OPEN_LIMIT
                        {
                            // The microphone never opened: the reader reports it.
                            ears.end(id);
                        }
                        match purpose {
                            Purpose::Hold if started.elapsed() >= HOLD_LIMIT => {
                                if ears.cancel_listening(id) {
                                    let _ = app.emit(
                                        "voice",
                                        Heard::Error {
                                            text: "held for a minute: what was heard is dropped"
                                                .into(),
                                        },
                                    );
                                }
                            }
                            Purpose::Hold => {}
                            Purpose::Always => {
                                let mut c = changed.lock().unwrap();
                                if c.is_some_and(|t| t.elapsed() >= SILENCE) {
                                    *c = None;
                                    ears.send(id, "flush");
                                }
                                drop(c);
                                // A bare "myDive" that got no command: the bubble goes.
                                let now_armed = wake.lock().unwrap().armed(Instant::now());
                                if armed && !now_armed {
                                    let _ = app.emit("voice", Heard::Off);
                                }
                                armed = now_armed;
                            }
                        }
                    }
                });
            }
            let mut finals: Vec<String> = Vec::new();
            let mut partial = String::new();
            let mut command: Option<String> = None;
            let mut error = None;
            let mut ready = false;
            let mut done = false;
            let mut loudest: f32 = 0.0;
            let mut levels = 0u32;
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let parsed = serde_json::from_str::<Line>(&line).ok();
                if let Some(kept) = loggable(&line, parsed.as_ref()) {
                    log_line(&mut log, started, &kept);
                }
                let Some(l) = parsed else {
                    continue;
                };
                match (l.kind.as_str(), purpose) {
                    ("ready", _) => {
                        ready = true;
                        opened.store(true, Ordering::SeqCst);
                        let _ = app.emit("voice", Heard::Listening { purpose });
                    }
                    ("partial", Purpose::Hold) => {
                        partial = l.text;
                        let text = all_words(&finals, &partial);
                        let _ = app.emit("voice", Heard::Words { text });
                    }
                    ("final", Purpose::Hold) => {
                        finals.push(l.text);
                        partial.clear();
                        let text = all_words(&finals, &partial);
                        let _ = app.emit("voice", Heard::Words { text });
                    }
                    // The command is taken; what comes while the helper stops does not count.
                    ("partial" | "final", Purpose::Always) if command.is_some() => {}
                    ("partial", Purpose::Always) => {
                        *changed.lock().unwrap() = Some(Instant::now());
                        // Shown live, but only a settled phrase decides.
                        let shown = wake_command(&l.text).or_else(|| {
                            wake.lock()
                                .unwrap()
                                .armed(Instant::now())
                                .then(|| l.text.clone())
                        });
                        if let Some(text) = shown {
                            let _ = app.emit("voice", Heard::Words { text });
                        }
                    }
                    ("final", Purpose::Always) => {
                        let settled = wake.lock().unwrap().settle(&l.text, Instant::now());
                        match settled {
                            Settled::Command(text) => {
                                let _ = app.emit("voice", Heard::Words { text: text.clone() });
                                command = Some(text);
                                ears.send(id, "stop");
                            }
                            Settled::Armed => {
                                let _ = app.emit(
                                    "voice",
                                    Heard::Words {
                                        text: String::new(),
                                    },
                                );
                            }
                            Settled::Forget => {
                                let _ = app.emit("voice", Heard::Off);
                            }
                        }
                    }
                    ("status", _) => {
                        busy.store(true, Ordering::SeqCst);
                        let _ = app.emit("voice", Heard::Status { text: l.text });
                    }
                    ("level", _) => {
                        if let Ok(level) = l.text.parse::<f32>() {
                            levels += 1;
                            loudest = loudest.max(level);
                            let _ = app.emit("voice", Heard::Level { level });
                        }
                    }
                    ("error", _) => error = Some(l.text),
                    ("done", _) => {
                        done = true;
                        break;
                    }
                    _ => {}
                }
            }
            if !done && error.is_none() {
                // Ended from here (STOP_GRACE, OPEN_LIMIT) or crashed.
                error = Some(if ready {
                    "the voice helper did not finish: what was heard is dropped".to_string()
                } else {
                    "the microphone did not open: is myDive allowed in System Settings, \
                     Privacy & Security, Microphone?"
                        .to_string()
                });
            } else if ready
                && levels >= SILENT_LEVELS
                && loudest == 0.0
                && error.is_none()
                && !from_file
            {
                // Only after enough of it: a quick click-click can end before the first level.
                error = Some(
                    "no sound came from the microphone: check the input in System \
                              Settings, Sound"
                        .to_string(),
                );
            }
            log_line(
                &mut log,
                started,
                &format!(
                    "end: done {done}, {levels} levels, loudest {loudest:.2}, error {error:?}"
                ),
            );
            let mut now = ears.now.lock().unwrap();
            if now.as_ref().map(|l| l.id) != Some(id) {
                // Cancelled: what was heard goes nowhere.
                return;
            }
            if let Some(mut l) = now.take() {
                drop(now);
                let _ = l.child.wait();
            }
            let command = match purpose {
                // The helper settles the last phrase on stop; after an error nothing runs, not
                // even the words already shown.
                Purpose::Hold => Some(all_words(&finals, &partial).trim().to_string())
                    .filter(|t| !t.is_empty() && error.is_none()),
                Purpose::Always => command,
            };
            if command.is_some() && from_file {
                FILE_SPENT.store(true, Ordering::SeqCst);
            }
            match (command, error) {
                (Some(text), _) => then(&app, text, purpose),
                (None, Some(text)) => {
                    let _ = app.emit("voice", Heard::Error { text });
                }
                (None, None) if purpose == Purpose::Always && !ready => {
                    let _ = app.emit(
                        "voice",
                        Heard::Error {
                            text: "the voice helper stopped before listening".into(),
                        },
                    );
                }
                (None, None) => {
                    let _ = app.emit("voice", Heard::Off);
                    if purpose == Purpose::Always {
                        // Listen again, slower and slower if listening keeps ending at once.
                        let quick = if started.elapsed() < Duration::from_secs(10) {
                            ears.quick_ends.fetch_add(1, Ordering::Relaxed) + 1
                        } else {
                            ears.quick_ends.store(0, Ordering::Relaxed);
                            0
                        };
                        std::thread::sleep(relisten_delay(quick));
                        then(&app, String::new(), purpose);
                    }
                }
            }
        });
    }

    /// Ends listening; what was said so far still comes out, if the helper hands it over within
    /// STOP_GRACE. Past it the helper is ended: the orb must not stay listening.
    pub fn stop(self: &Arc<Self>) {
        if let Some(id) = self.current() {
            self.send(id, "stop");
            let ears = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(STOP_GRACE);
                ears.end(id);
            });
        }
    }

    /// Ends the helper of listening `id`, if it is still the one running, and lets its reader
    /// finish (it reports what went wrong).
    fn end(&self, id: u64) {
        if let Some(l) = self.now.lock().unwrap().as_mut().filter(|l| l.id == id) {
            let _ = l.child.kill();
        }
    }

    /// A command for the helper ("stop", "flush"), if listening `id` is still the one running.
    fn send(&self, id: u64, line: &str) {
        if let Some(l) = self.now.lock().unwrap().as_mut().filter(|l| l.id == id) {
            let _ = writeln!(l.stdin, "{line}");
            let _ = l.stdin.flush();
        }
    }

    /// Ends listening `id`, if it is still the one running, and drops what it heard.
    fn cancel_listening(&self, id: u64) -> bool {
        let mut now = self.now.lock().unwrap();
        if now.as_ref().is_none_or(|l| l.id != id) {
            return false;
        }
        if let Some(mut l) = now.take() {
            let _ = l.child.kill();
            let _ = l.child.wait();
        }
        true
    }

    /// Ends listening and drops what was heard, and cancels a spoken command waiting out its
    /// countdown (a task started another way, voice turned off, the kill switch).
    pub fn cancel(&self) {
        self.cancel_countdown();
        if let Some(mut l) = self.now.lock().unwrap().take() {
            let _ = l.child.kill();
            let _ = l.child.wait();
        }
    }

    /// Cancels a spoken command waiting out its countdown.
    pub fn cancel_countdown(&self) {
        self.counting.lock().unwrap().take();
    }

    /// Waits `d` for a spoken command to be cancelled. True when it was not: the command runs.
    pub fn countdown(&self, d: Duration) -> bool {
        let token = self.next.fetch_add(1, Ordering::Relaxed);
        *self.counting.lock().unwrap() = Some(token);
        let end = Instant::now() + d;
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
            if *self.counting.lock().unwrap() != Some(token) {
                return false;
            }
        }
        self.counting.lock().unwrap().take() == Some(token)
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
            wake_command("My Dive, apri la calcolatrice").as_deref(),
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
            wake_command("ma Dive apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
        assert_eq!(
            wake_command("Mai daiv, apri Safari").as_deref(),
            Some("apri Safari")
        );
        assert_eq!(
            wake_command("ma i dive apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
        assert_eq!(
            wake_command("Mydive open Notes").as_deref(),
            Some("open Notes")
        );
    }

    #[test]
    fn no_wake_word_at_the_start_no_command() {
        assert_eq!(wake_command("apri la calcolatrice"), None);
        assert_eq!(wake_command("my diver is late"), None);
        assert_eq!(wake_command("amy dive"), None);
        assert_eq!(wake_command("ma dove vai"), None);
        assert_eq!(wake_command("ma i dati"), None);
        assert_eq!(wake_command("le dive del cinema"), None);
        assert_eq!(wake_command("così è, mà dive"), None);
        assert_eq!(wake_command("My Dive,"), None);
        // Said in passing, not to myDive (the review's examples).
        assert_eq!(wake_command("Stocks may dive after the report"), None);
        assert_eq!(wake_command("may dive after the report"), None);
        assert_eq!(
            wake_command("Che bella giornata oggi, ma Dive apri la calcolatrice"),
            None
        );
        assert_eq!(wake_command("I think myDive is an open source agent"), None);
    }

    #[test]
    fn always_mode_forgets_other_talk_and_takes_a_settled_command() {
        let t = Instant::now();
        let mut wake = Wake::default();
        assert_eq!(wake.settle("Che bella giornata oggi.", t), Settled::Forget);
        assert_eq!(
            wake.settle("ma Dive apri la calcolatrice e calcola 12 × 7.", t),
            Settled::Command("apri la calcolatrice e calcola 12 × 7.".into())
        );
        // Chatter before the command does not arm anything.
        assert_eq!(wake.settle("apri Mail", t), Settled::Forget);
    }

    #[test]
    fn a_bare_wake_word_waits_a_few_seconds_for_the_command() {
        let t = Instant::now();
        let mut wake = Wake::default();
        assert_eq!(wake.settle("My Dive.", t), Settled::Armed);
        assert!(wake.armed(t + Duration::from_secs(1)));
        assert_eq!(
            wake.settle("apri le note", t + Duration::from_secs(2)),
            Settled::Command("apri le note".into())
        );
        // Used once: the phrase after it is chatter again.
        assert_eq!(
            wake.settle("apri Mail", t + Duration::from_secs(3)),
            Settled::Forget
        );

        // Too late: the bare wake word is forgotten.
        assert_eq!(wake.settle("myDive", t), Settled::Armed);
        let late = t + WAKE_WINDOW + Duration::from_secs(1);
        assert!(!wake.armed(late));
        assert_eq!(wake.settle("apri Mail", late), Settled::Forget);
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

    #[test]
    fn the_option_key_held_alone_listens() {
        let mut key = HoldKey::default();
        let press = key.down().unwrap();
        // The key repeats its down while held: still the same press.
        assert_eq!(key.down(), None);
        assert!(key.due(press));
        assert!(key.up(), "released: the words run");
        assert!(!key.due(press), "a timer after the release does nothing");
    }

    #[test]
    fn the_option_key_used_for_typing_drops_the_words() {
        // ⌥ò is @ on an Italian keyboard: the microphone never opens.
        let mut key = HoldKey::default();
        let press = key.down().unwrap();
        assert!(key.other());
        assert!(!key.due(press));
        assert!(!key.other(), "dropped once");
        assert!(!key.up());

        // Another key after the microphone opened: the words are dropped, not run.
        let press = key.down().unwrap();
        assert!(key.due(press));
        assert!(key.other());
        assert!(!key.up());

        // A key with no Option held is nothing.
        assert!(!key.other());
    }

    #[test]
    fn always_mode_backs_off_when_the_helper_keeps_ending() {
        assert_eq!(relisten_delay(0), Duration::from_secs(1));
        assert_eq!(relisten_delay(1), Duration::from_secs(2));
        assert_eq!(relisten_delay(3), Duration::from_secs(8));
        assert_eq!(relisten_delay(40), Duration::from_secs(60));
    }

    #[test]
    fn a_cancelled_command_does_not_run() {
        let ears = Arc::new(Ears::default());
        assert!(
            ears.countdown(Duration::from_millis(100)),
            "not cancelled: runs"
        );
        let e = ears.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            e.cancel();
        });
        assert!(!ears.countdown(Duration::from_secs(5)));
        canceller.join().unwrap();
    }

    #[test]
    fn cancelling_ends_listening_and_only_the_current_one() {
        let ears = Ears::default();
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        *ears.now.lock().unwrap() = Some(Listening {
            id: 7,
            child,
            stdin,
            purpose: Purpose::Hold,
        });
        assert!(
            !ears.cancel_listening(6),
            "an older listening is gone already"
        );
        assert_eq!(ears.purpose(), Some(Purpose::Hold));
        assert!(ears.cancel_listening(7));
        assert_eq!(ears.current(), None);
    }
}
