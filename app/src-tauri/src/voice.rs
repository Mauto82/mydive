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
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mydive_store::{Voice, WakeWord};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

/// How long a pause settles a phrase in always mode: the command is taken once the speaker stops.
pub const SILENCE: Duration = Duration::from_millis(1400);
/// The wake word, also given to the recognizer as a name it may not know.
pub const WAKE_WORD: &str = "myDive";
/// How long a "myDive" said alone waits for the command in the next phrase.
pub const WAKE_WINDOW: Duration = Duration::from_secs(6);
/// After a spoken command has run, how long the next phrase counts as a command without the wake
/// word (always mode): a conversation, one command at a time, like talking to someone.
pub const FOLLOW_UP: Duration = Duration::from_secs(15);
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
/// With the microphone open, level lines come about 12 times a second whatever the loudness. A
/// gap this long means the input stopped (the audio setup changed and did not come back).
const MIC_GAP: Duration = Duration::from_secs(5);
/// What the user is told when the microphone stops; i18n.ts translates it.
pub const MIC_LOST: &str = "the microphone stopped sending sound";
/// How long the input may be digital silence (the helper's "silent" lines) before always mode
/// says so; the microphone test says it sooner, MUTED_TEST.
const MUTED_AFTER: Duration = Duration::from_secs(15);
const MUTED_TEST: Duration = Duration::from_secs(3);
/// Digital silence in one listening: since when without a break, and whether it was said.
#[derive(Debug, Default)]
struct Silence {
    since: Option<Instant>,
    told: bool,
}

impl Silence {
    /// A "silent" line at `now`: true once, when it has lasted `after` without a break.
    fn silent(&mut self, now: Instant, after: Duration) -> bool {
        let since = *self.since.get_or_insert(now);
        let tell = !self.told && now.duration_since(since) >= after;
        self.told |= tell;
        tell
    }

    /// A level line: the silence is broken. True if it had been said, so it is taken back.
    fn sound(&mut self) -> bool {
        self.since = None;
        std::mem::take(&mut self.told)
    }
}

/// What a listening that ended on its own says about its input, if it got only quiet: only
/// digital silence in a hold is MUTED (always mode says it with Muted while it listens); level
/// lines all at 0 are a quiet input. Needs SILENT_LEVELS of them: a quick click-click can end
/// before the first level. Nothing for an audio file, which has its own silences.
fn quiet_error(
    purpose: Purpose,
    silents: u32,
    levels: u32,
    loudest: f32,
    from_file: bool,
) -> Option<String> {
    if from_file || levels < SILENT_LEVELS {
        return None;
    }
    if silents == levels {
        return (purpose == Purpose::Hold).then(|| MUTED.to_string());
    }
    (loudest == 0.0).then(|| {
        "no sound came from the microphone: check the input in System Settings, Sound".to_string()
    })
}

/// What the user is told when the input is only digital silence; i18n.ts translates it.
pub const MUTED: &str = "the microphone sends only silence: it may be muted, or its input \
                         volume is at zero (System Settings, Sound)";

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
    /// Always mode: the input has been digital silence for MUTED_AFTER (on, with MUTED as text),
    /// or sound came back after that was said (off).
    Muted {
        on: bool,
        text: String,
    },
    /// Always mode, after a spoken command ran: the next phrase within `ms` needs no wake word
    /// (on), or that time is over, or the user said "thanks" (off).
    Follow {
        on: bool,
        ms: u64,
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
    /// The characters of a final phrase where a word starts after a pause.
    #[serde(default)]
    pauses: Vec<usize>,
}

struct Listening {
    /// Which listening this is: a reader that finds another one (or none) was cancelled.
    id: u64,
    child: Child,
    stdin: ChildStdin,
    purpose: Purpose,
    /// "stop" was sent: the input closes on purpose, a gap in the levels is not a lost microphone.
    stopping: bool,
}

#[derive(Default)]
pub struct Ears {
    now: Mutex<Option<Listening>>,
    next: AtomicU64,
    /// The spoken command waiting out its countdown, by token; cancelling clears it.
    counting: Mutex<Option<u64>>,
    /// Always-mode listenings in a row that ended soon after they started.
    quick_ends: AtomicU32,
    /// A spoken command started a run: the next always-mode listening is a conversation
    /// (FOLLOW_UP). Taken by that listening once the microphone opens.
    follow: AtomicBool,
    /// The current listening took a conversation: its command follows the last run.
    conversing: AtomicBool,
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
        Some("level" | "silent") => None,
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

/// How many of the test audio files (MYDIVE_VOICE_FILE, separated by ':') have played. Each plays
/// in one listening, once: always mode listens again after a command, and would run it forever.
static FILES_PLAYED: AtomicUsize = AtomicUsize::new(0);

/// How "myDive" comes out of the recognizers, as a first and a second part: "My Dive"
/// (SpeechTranscriber), "ma Dive" (Italian dictation), "ma i dive" and "Mai dive" (Italian
/// SpeechTranscriber), "mai daiv" (said the Italian way), and from the 2026-12-20 runs on the
/// developer's Mac "Mai dai", "Mi dive" and "My dave". One word, two, or "ma i" and the second.
/// Only forms seen in the tests: each one more is a phrase more that wakes myDive ("may dive" is
/// everyday English, "ma dai" and "mi dai" everyday Italian, so "dai" follows only my and mai).
fn wake_pair(first: &str, second: &str) -> bool {
    match second {
        "dive" | "daiv" | "daive" => matches!(first, "my" | "mai" | "ma" | "mi"),
        "dai" | "dave" => matches!(first, "my" | "mai"),
        // "my dive" in an Italian voice (2026-12-20); "vive" alone is everyday Italian.
        "vive" => first == "mai",
        _ => false,
    }
}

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

/// Where the chosen wake word ends, when the phrase starts with it. Only at the start: a phrase
/// that merely mentions myDive ("I use My Dive at work") is not talking to it.
fn wake_end_for(word: WakeWord, text: &str) -> Option<usize> {
    let end = wake_word_end(word, text)?;
    // "Computer's frozen", "My Dive's price": a possessive, not a call.
    (!text[end..].starts_with(['\'', '\u{2019}'])).then_some(end)
}

fn wake_word_end(word: WakeWord, text: &str) -> Option<usize> {
    let w = words(text);
    let (first, end) = w.first()?;
    if word == WakeWord::Computer {
        return (first == "computer").then_some(*end);
    }
    let joined =
        (1..first.len()).any(|k| first.is_char_boundary(k) && wake_pair(&first[..k], &first[k..]));
    if joined {
        return Some(*end);
    }
    if w.get(1).is_some_and(|(s, _)| wake_pair(first, s)) {
        return Some(w[1].1);
    }
    if first == "ma"
        && w.get(1).is_some_and(|(s, _)| s == "i")
        && let Some((_, e)) = w.get(2).filter(|(s, _)| wake_pair("ma", s))
    {
        return Some(*e);
    }
    None
}

/// The command in a phrase that starts with "myDive" (see [`wake_pair`]): what follows it,
/// without the comma or colon after it. None when the phrase does not start with the wake word
/// or nothing follows it.
#[cfg(test)]
pub fn wake_command(text: &str) -> Option<String> {
    wake_command_for(WakeWord::MyDive, text)
}

pub fn wake_command_for(word: WakeWord, text: &str) -> Option<String> {
    let rest = text[wake_end_for(word, text)?..]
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
    /// "Thanks", "that's all" while a command was awaited: the conversation is over.
    End,
    /// Not for myDive: forgotten.
    Forget,
}

/// Phrases that end a conversation instead of being a command: said whole, nothing after.
const END_WORDS: &[&str] = &[
    "basta",
    "basta così",
    "basta cosi",
    "grazie",
    "grazie mille",
    "ok grazie",
    "fine",
    "stop",
    "niente",
    "nient altro",
    "niente altro",
    "è tutto",
    "e tutto",
    "thanks",
    "thank you",
    "ok thanks",
    "that s all",
    "that is all",
    "nothing else",
    "done",
];

fn ends_conversation(phrase: &str) -> bool {
    let w: Vec<String> = words(phrase).into_iter().map(|(w, _)| w).collect();
    END_WORDS.contains(&w.join(" ").as_str())
}

/// The wake word over settled phrases (always mode).
#[derive(Clone, Default)]
pub struct Wake {
    pub word: WakeWord,
    /// Until when the next phrase is the command: a bare "myDive" (WAKE_WINDOW) or a
    /// conversation after a spoken command ran (FOLLOW_UP).
    armed: Option<Instant>,
    /// The armed time is a conversation's, not a bare wake word's.
    following: bool,
    /// The phrase being spoken started while armed: it counts even if it settles a little after.
    spoke_armed: bool,
    /// The phrase being spoken started with the wake word and a command while it was being
    /// heard: the command's first word, and when. The Italian recognizer can drop the wake word
    /// when the phrase settles ("My Dive cerca…" settles as "Cerca…"); the phrase still counts if
    /// it starts with that same word, within WAKE_WINDOW. A partial "Mi dive un" that settles as
    /// "Mi diverto un sacco" does not: its first word is not the command's.
    in_partial: Option<(String, Instant)>,
}

impl Wake {
    /// Words of the phrase still being spoken.
    pub fn hearing(&mut self, partial: &str) {
        if self.armed(Instant::now()) && !partial.trim().is_empty() {
            self.spoke_armed = true;
        }
        let first = wake_command_for(self.word, partial)
            .and_then(|c| words(&c).into_iter().next().map(|(w, _)| w));
        if let Some(first) = first {
            self.in_partial = Some((first, Instant::now()));
        }
    }

    /// The words being spoken started with the wake word and a command.
    pub fn heard_wake(&self) -> bool {
        self.in_partial.is_some()
    }

    /// The part of a settled phrase to look at: from the wake word, when it was said after a pause
    /// (`pauses`, in characters) and other talk came before it in the same phrase; else all of it.
    pub fn after_pause<'a>(&self, phrase: &'a str, pauses: &[usize], now: Instant) -> &'a str {
        if self.armed(now) || self.spoke_armed || wake_end_for(self.word, phrase).is_some() {
            return phrase;
        }
        pauses
            .iter()
            .filter_map(|n| phrase.char_indices().nth(*n).map(|(i, _)| &phrase[i..]))
            .find(|rest| wake_end_for(self.word, rest).is_some())
            .unwrap_or(phrase)
    }

    pub fn settle(&mut self, phrase: &str, now: Instant) -> Settled {
        let in_partial = self.in_partial.take().is_some_and(|(first, seen)| {
            now.saturating_duration_since(seen) <= WAKE_WINDOW
                && words(phrase).first().is_some_and(|(w, _)| *w == first)
        });
        let was_armed = self.armed(now) || in_partial || self.spoke_armed;
        self.armed = None;
        self.following = false;
        self.spoke_armed = false;
        if let Some(command) = wake_command_for(self.word, phrase) {
            return Settled::Command(command);
        }
        if wake_end_for(self.word, phrase).is_some() {
            self.armed = Some(now + WAKE_WINDOW);
            return Settled::Armed;
        }
        if was_armed && ends_conversation(phrase) {
            return Settled::End;
        }
        match phrase.trim() {
            p if was_armed && !p.is_empty() => Settled::Command(p.to_string()),
            _ => Settled::Forget,
        }
    }

    /// A bare "myDive", or a conversation, is still waiting for its command.
    pub fn armed(&self, now: Instant) -> bool {
        self.armed.is_some_and(|until| now <= until)
    }

    /// A spoken command has run: the next phrase within FOLLOW_UP is the command.
    pub fn follow(&mut self, now: Instant) {
        self.armed = Some(now + FOLLOW_UP);
        self.following = true;
    }

    /// A conversation is waiting for its next command.
    pub fn following(&self, now: Instant) -> bool {
        self.following && self.armed(now)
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
    fn stopping(&self, id: u64) -> bool {
        self.now
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|l| l.id == id && l.stopping)
    }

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
        cmd.args(engine_args(purpose));
        if !locale.is_empty() {
            cmd.args(["--locale", locale]);
        }
        let (mic, gain) = mic(app);
        cmd.args(mic_args(&mic, gain));
        let word = wake_word(app);
        if word == WakeWord::Computer {
            cmd.args(["--word", "Computer"]);
        }
        // Tests in a VM without a microphone: audio files play as if spoken, one per listening,
        // each once (a conversation is "myDive, …" in the first and the next command in the
        // second), then nothing more.
        let files = std::env::var("MYDIVE_VOICE_FILE").ok();
        let file = files.as_deref().map(|f| {
            f.split(':')
                .nth(FILES_PLAYED.load(Ordering::SeqCst))
                .map(str::to_string)
        });
        let file = match file {
            Some(None) => return,
            Some(Some(f)) => Some(f),
            None => None,
        };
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
            stopping: false,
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
            // From when the microphone has OPEN_LIMIT to open: the start, then again once the
            // helper says it is allowed (a download or the permission prompt is over).
            let opening = Arc::new(Mutex::new(started));
            // The helper said the microphone is allowed: a microphone that then does not open is
            // the audio service, not the permission.
            let mut allowed = false;
            // The last level line, and whether listening was ended because none came for MIC_GAP.
            let sound = Arc::new(Mutex::new(Instant::now()));
            let lost = Arc::new(AtomicBool::new(false));
            let mut log = voice_log(&app);
            log_line(&mut log, started, &format!("listen {purpose:?}"));
            let wake = Arc::new(Mutex::new(Wake {
                word,
                ..Wake::default()
            }));
            // In always mode, when the words being spoken last changed: a pause settles them.
            let changed: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
            {
                let (ears, app, wake, changed) =
                    (ears.clone(), app.clone(), wake.clone(), changed.clone());
                let (opened, busy, opening) = (opened.clone(), busy.clone(), opening.clone());
                let (sound, lost) = (sound.clone(), lost.clone());
                std::thread::spawn(move || {
                    let mut armed = false;
                    let mut following = false;
                    while ears.current() == Some(id) {
                        std::thread::sleep(Duration::from_millis(200));
                        if !opened.load(Ordering::SeqCst)
                            && !busy.load(Ordering::SeqCst)
                            && opening.lock().unwrap().elapsed() >= OPEN_LIMIT
                        {
                            // The microphone never opened: the reader reports it.
                            ears.end(id);
                        }
                        if opened.load(Ordering::SeqCst)
                            && !from_file
                            && !ears.stopping(id)
                            && sound.lock().unwrap().elapsed() >= MIC_GAP
                        {
                            // The input went quiet: not silence (that still sends levels), no
                            // audio at all. The reader reports it.
                            lost.store(true, Ordering::SeqCst);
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
                                // A bare "myDive" or a conversation that got no command: the
                                // bubble goes.
                                let (now_armed, now_following) = {
                                    let w = wake.lock().unwrap();
                                    (w.armed(Instant::now()), w.following(Instant::now()))
                                };
                                if following && !now_following {
                                    let _ = app.emit("voice", Heard::Follow { on: false, ms: 0 });
                                }
                                if armed && !now_armed {
                                    let _ = app.emit("voice", Heard::Off);
                                }
                                armed = now_armed;
                                following = now_following;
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
            // Digital silence: how many lines of it, since when without a break, and whether
            // always mode said so.
            let mut silents = 0u32;
            let mut silence = Silence::default();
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
                        *sound.lock().unwrap() = Instant::now();
                        opened.store(true, Ordering::SeqCst);
                        let _ = app.emit("voice", Heard::Listening { purpose });
                        let follow =
                            purpose == Purpose::Always && ears.follow.swap(false, Ordering::SeqCst);
                        ears.conversing.store(follow, Ordering::SeqCst);
                        if follow {
                            wake.lock().unwrap().follow(Instant::now());
                            log_line(
                                &mut log,
                                started,
                                "conversation: next command without myDive",
                            );
                            let ms = FOLLOW_UP.as_millis() as u64;
                            let _ = app.emit("voice", Heard::Follow { on: true, ms });
                        }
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
                        let shown = {
                            let mut w = wake.lock().unwrap();
                            w.hearing(&l.text);
                            wake_command_for(w.word, &l.text).or_else(|| {
                                (w.armed(Instant::now()) || w.heard_wake()).then(|| l.text.clone())
                            })
                        };
                        if let Some(text) = shown {
                            let _ = app.emit("voice", Heard::Words { text });
                        }
                    }
                    ("final", Purpose::Always) => {
                        let settled = {
                            let mut w = wake.lock().unwrap();
                            let now = Instant::now();
                            let phrase = w.after_pause(&l.text, &l.pauses, now);
                            w.settle(phrase, now)
                        };
                        // How each phrase was taken, never its words: "heard, not for myDive" and
                        // "not heard" look alike to the user.
                        let taken = match &settled {
                            Settled::Command(_) => "command",
                            Settled::Armed => "myDive alone, waiting for the command",
                            Settled::End => "conversation ended",
                            Settled::Forget => {
                                "no wake word at the start or after a pause: ignored"
                            }
                        };
                        log_line(&mut log, started, &format!("settled: {taken}"));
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
                            Settled::End => {
                                let _ = app.emit("voice", Heard::Follow { on: false, ms: 0 });
                                let _ = app.emit("voice", Heard::Off);
                            }
                            Settled::Forget => {
                                let _ = app.emit("voice", Heard::Off);
                            }
                        }
                    }
                    ("stage", _) if l.text == "microphone allowed" => {
                        allowed = true;
                        *opening.lock().unwrap() = Instant::now();
                        busy.store(false, Ordering::SeqCst);
                    }
                    ("status", _) => {
                        busy.store(true, Ordering::SeqCst);
                        let _ = app.emit("voice", Heard::Status { text: l.text });
                    }
                    ("level", _) => {
                        if let Ok(level) = l.text.parse::<f32>() {
                            *sound.lock().unwrap() = Instant::now();
                            levels += 1;
                            loudest = loudest.max(level);
                            if silence.sound() {
                                log_line(&mut log, started, "sound again after silence");
                                let _ = app.emit(
                                    "voice",
                                    Heard::Muted {
                                        on: false,
                                        text: String::new(),
                                    },
                                );
                            }
                            let _ = app.emit("voice", Heard::Level { level });
                        }
                    }
                    ("silent", _) => {
                        *sound.lock().unwrap() = Instant::now();
                        levels += 1;
                        silents += 1;
                        let _ = app.emit("voice", Heard::Level { level: 0.0 });
                        if purpose == Purpose::Always
                            && !from_file
                            && silence.silent(Instant::now(), MUTED_AFTER)
                        {
                            log_line(&mut log, started, "only silence: told the user");
                            let _ = app.emit(
                                "voice",
                                Heard::Muted {
                                    on: true,
                                    text: MUTED.into(),
                                },
                            );
                        }
                    }
                    ("error", _) => {
                        error = Some(l.text);
                        // The helper can go on sending levels after its recognizer failed: the
                        // meter would move while nothing is understood. End it and say so.
                        if purpose == Purpose::Always {
                            ears.end(id);
                        }
                    }
                    ("done", _) => {
                        done = true;
                        break;
                    }
                    _ => {}
                }
            }
            let lost = lost.load(Ordering::SeqCst);
            if lost {
                error = Some(match purpose {
                    Purpose::Always => format!("{MIC_LOST}: myDive listens again in a moment"),
                    Purpose::Hold => format!("{MIC_LOST}: try again"),
                });
            } else if !done && error.is_none() {
                // Ended from here (STOP_GRACE, OPEN_LIMIT) or crashed.
                error = Some(if ready {
                    "the voice helper did not finish: what was heard is dropped".to_string()
                } else if allowed {
                    format!("{AUDIO_STUCK}: restart the Mac, or run sudo killall coreaudiod")
                } else {
                    "the microphone did not open: is myDive allowed in System Settings, \
                     Privacy & Security, Microphone?"
                        .to_string()
                });
            } else if ready && error.is_none() {
                error = quiet_error(purpose, silents, levels, loudest, from_file);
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
            if from_file {
                FILES_PLAYED.fetch_add(1, Ordering::SeqCst);
            }
            match (command, error) {
                (Some(text), _) => then(&app, text, purpose),
                (None, Some(text)) => {
                    let _ = app.emit("voice", Heard::Error { text });
                    // A lost microphone, or an audio service that did not answer: once the
                    // user restarts it (or the input comes back), always mode is listening again.
                    // Not when myDive may not use the microphone or this Mac cannot recognize:
                    // trying again would only repeat it.
                    let retry = lost || allowed || ready;
                    if retry && purpose == Purpose::Always {
                        // The warning stays on screen; listening comes back by itself, slower
                        // each time it fails again soon. A listening that worked for a minute
                        // starts the count again: an AirPods switch an hour later waits little.
                        let quick = if ready && started.elapsed() >= Duration::from_secs(60) {
                            ears.quick_ends.store(1, Ordering::Relaxed);
                            1
                        } else {
                            ears.quick_ends.fetch_add(1, Ordering::Relaxed) + 1
                        };
                        std::thread::sleep(relisten_delay(quick));
                        then(&app, String::new(), purpose);
                    }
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
            l.stopping |= line == "stop";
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
        self.follow(false);
        if let Some(mut l) = self.now.lock().unwrap().take() {
            let _ = l.child.kill();
            let _ = l.child.wait();
        }
    }

    /// Cancels a spoken command waiting out its countdown, and with it the conversation.
    pub fn cancel_countdown(&self) {
        self.counting.lock().unwrap().take();
        self.follow(false);
    }

    /// The command just heard was said in a conversation: it follows the last run.
    pub fn conversing(&self) -> bool {
        self.conversing.load(Ordering::SeqCst)
    }

    /// Whether the next always-mode listening is a conversation (FOLLOW_UP): set when a spoken
    /// command starts its run; anything that cancels voice clears it.
    pub fn follow(&self, on: bool) {
        self.follow.store(on, Ordering::SeqCst);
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

/// The wake word chosen in the settings.
pub fn wake_word(app: &AppHandle) -> WakeWord {
    let state = app.state::<crate::AppState>();
    state
        .store
        .lock()
        .unwrap()
        .settings()
        .unwrap_or_default()
        .wake_word
}

/// The microphone chosen in the settings (empty: the system's) and its gain in percent.
pub fn mic(app: &AppHandle) -> (String, u32) {
    let state = app.state::<crate::AppState>();
    let s = state.store.lock().unwrap().settings().unwrap_or_default();
    (s.mic, s.mic_gain)
}

/// The recognizer for each purpose. Always mode needs words while they are spoken: it settles a
/// phrase after a pause in them, and on macOS 27.4 SpeechTranscriber gave nothing until the input
/// ended (first words after 5.4–9 s against 1.0–1.4 s for dictation, experiments section 51), so
/// no phrase ever settled. Hold mode gets its words on release either way and keeps
/// SpeechTranscriber, which misheard fewer words (section 33).
fn engine_args(purpose: Purpose) -> &'static [&'static str] {
    match purpose {
        Purpose::Always => &["--engine", "dictation"],
        Purpose::Hold => &[],
    }
}

fn mic_args(mic: &str, gain: u32) -> Vec<String> {
    let mut args = Vec::new();
    if !mic.is_empty() {
        args.extend(["--device".to_string(), mic.to_string()]);
    }
    if gain != 100 {
        args.extend(["--gain".to_string(), format!("{:.2}", gain as f32 / 100.0)]);
    }
    args
}

/// An input the system has.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mic {
    pub uid: String,
    pub name: String,
    pub default: bool,
}

/// How long listing the inputs may take. CoreAudio can hang when the system's audio service
/// (coreaudiod) is stuck: it then never answers (2026-12-20, the developer's Mac). While a
/// microphone opens it answers late, up to about 5 s: with 3 s here a working one was called stuck
/// at every start (experiments section 59).
pub const LIST_LIMIT: Duration = Duration::from_secs(10);
/// What the user is told then; i18n.ts translates it.
pub const AUDIO_STUCK: &str = "the Mac's audio service (coreaudiod) does not answer";

/// The system's inputs, the one it uses now marked default. Never waits past LIST_LIMIT: a listing
/// that hangs keeps its thread, and no other starts until it is back.
pub fn list_mics(app: &AppHandle) -> Result<Vec<Mic>, String> {
    static LISTING: AtomicBool = AtomicBool::new(false);
    let started = Instant::now();
    let found = within(LIST_LIMIT, &LISTING, mydive_macos::audio_inputs);
    let took = started.elapsed().as_millis();
    let mut log = voice_log(app);
    match &found {
        Some(mics) => log_line(
            &mut log,
            started,
            &format!("microphones listed: {} in {took} ms", mics.len()),
        ),
        None => log_line(&mut log, started, "microphones not listed: no answer"),
    }
    let mics = found.ok_or(AUDIO_STUCK)?;
    Ok(mics
        .into_iter()
        .map(|m| Mic {
            uid: m.uid,
            name: m.name,
            default: m.default,
        })
        .collect())
}

/// What `work` gives, if it answers within `limit`. One at a time (`busy`): a call waits for the
/// one before it, inside the same limit.
fn within<T: Send + 'static>(
    limit: Duration,
    busy: &'static AtomicBool,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let started = Instant::now();
    while busy.swap(true, Ordering::SeqCst) {
        if started.elapsed() >= limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let done = work();
        busy.store(false, Ordering::SeqCst);
        let _ = tx.send(done);
    });
    rx.recv_timeout(limit.saturating_sub(started.elapsed()))
        .ok()
}

/// What the settings window's microphone test is told ("mic-test").
#[derive(Debug, Clone, Serialize)]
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
    /// What the helper said about the microphone (the one in use, a change).
    Note {
        text: String,
    },
    Error {
        text: String,
    },
    End,
}

/// How long a microphone test listens.
pub const TEST_LIMIT: Duration = Duration::from_secs(20);

/// The microphone test in the settings: the chosen input and gain, its level and the words
/// heard, nothing run. Voice is closed meanwhile, or "myDive, …" said as a test would run.
#[derive(Default)]
pub struct MicTest {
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
        app: &AppHandle,
        mic: &str,
        gain: u32,
        locale: &str,
        word: WakeWord,
        ended: impl Fn(&AppHandle) + Send + 'static,
    ) -> Result<(), String> {
        self.opening();
        let started = self.spawn(app, mic, gain, locale, word, ended);
        self.opening.store(false, Ordering::SeqCst);
        started
    }

    fn spawn(
        self: &Arc<Self>,
        app: &AppHandle,
        mic: &str,
        gain: u32,
        locale: &str,
        word: WakeWord,
        ended: impl Fn(&AppHandle) + Send + 'static,
    ) -> Result<(), String> {
        self.stop();
        let path =
            helper_path().ok_or("the voice helper (mydive-listen) is missing from the app")?;
        let mut cmd = Command::new(path);
        cmd.args(["--word", WAKE_WORD]);
        // The test checks what always mode hears, with always mode's engine.
        cmd.args(engine_args(Purpose::Always));
        if !locale.is_empty() {
            cmd.args(["--locale", locale]);
        }
        if word == WakeWord::Computer {
            cmd.args(["--word", "Computer"]);
        }
        let mut child = cmd
            .args(mic_args(mic, gain))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not listen: {e}"))?;
        let stdout = child.stdout.take().ok_or("could not listen")?;
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        *self.now.lock().unwrap() = Some((id, child));
        let test = self.clone();
        let app = app.clone();
        let sound = Arc::new(Mutex::new(None::<Instant>));
        {
            let (test, app, sound) = (test.clone(), app.clone(), sound.clone());
            std::thread::spawn(move || {
                let started = Instant::now();
                while test.is(id) {
                    std::thread::sleep(Duration::from_millis(200));
                    let quiet = sound
                        .lock()
                        .unwrap()
                        .is_some_and(|t| t.elapsed() >= MIC_GAP);
                    if quiet {
                        let _ = app.emit(
                            "mic-test",
                            Tested::Error {
                                text: MIC_LOST.into(),
                            },
                        );
                    }
                    if quiet || started.elapsed() >= TEST_LIMIT {
                        test.end(id);
                    }
                }
            });
        }
        std::thread::spawn(move || {
            let emit = |t: Tested| {
                let _ = app.emit("mic-test", t);
            };
            // As always mode decides: the wake word in the words being spoken counts.
            let mut wake = Wake {
                word,
                ..Wake::default()
            };
            // Digital silence since when, and whether the test said so (once).
            let mut silence = Silence::default();
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Ok(l) = serde_json::from_str::<Line>(&line) else {
                    continue;
                };
                match l.kind.as_str() {
                    "ready" => *sound.lock().unwrap() = Some(Instant::now()),
                    "level" => {
                        if let Ok(level) = l.text.parse::<f32>() {
                            *sound.lock().unwrap() = Some(Instant::now());
                            if silence.sound() {
                                // The note goes: the input sends sound again.
                                emit(Tested::Note {
                                    text: String::new(),
                                });
                            }
                            emit(Tested::Level { level });
                        }
                    }
                    "silent" => {
                        *sound.lock().unwrap() = Some(Instant::now());
                        emit(Tested::Level { level: 0.0 });
                        if silence.silent(Instant::now(), MUTED_TEST) {
                            emit(Tested::Note { text: MUTED.into() });
                        }
                    }
                    "partial" => {
                        wake.hearing(&l.text);
                        emit(Tested::Words {
                            wake: wake.heard_wake(),
                            text: l.text,
                        })
                    }
                    "final" => {
                        let taken = wake.settle(&l.text, Instant::now());
                        emit(Tested::Words {
                            wake: !matches!(taken, Settled::Forget),
                            text: l.text,
                        })
                    }
                    "stage"
                        if l.text.starts_with("microphone")
                            || l.text.starts_with("the microphone")
                            || l.text.starts_with("no microphone")
                            || l.text.starts_with("the chosen")
                            || l.text.starts_with("the audio setup") =>
                    {
                        emit(Tested::Note { text: l.text })
                    }
                    "status" => emit(Tested::Note { text: l.text }),
                    "error" => emit(Tested::Error { text: l.text }),
                    "done" => break,
                    _ => {}
                }
            }
            test.end(id);
            emit(Tested::End);
            ended(&app);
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
    fn a_hung_listing_ends_at_the_limit_and_does_not_pile_up() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let limit = Duration::from_millis(150);
        assert_eq!(within(limit, &BUSY, || 7), Some(7));
        let hang = || std::thread::sleep(Duration::from_millis(600));
        let t = Instant::now();
        assert_eq!(within(limit, &BUSY, hang), None);
        // The next one does not start while the first hangs.
        assert_eq!(within(limit, &BUSY, || ()), None);
        assert!(
            t.elapsed() < Duration::from_millis(550),
            "{:?}",
            t.elapsed()
        );
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(within(limit, &BUSY, || 8), Some(8));
    }

    #[test]
    fn the_wake_word_counts_after_a_pause_inside_a_phrase() {
        let now = Instant::now();
        let computer = Wake {
            word: WakeWord::Computer,
            ..Wake::default()
        };
        // Characters, not bytes: "è" is two bytes.
        let talk = "la pizza è buona computer apri le note";
        let at = "la pizza è buona ".chars().count();
        let settle = |w: &Wake, text: &str, pauses: &[usize]| {
            let mut w = w.clone();
            let part = w.after_pause(text, pauses, now).to_string();
            w.settle(&part, now)
        };
        assert_eq!(
            settle(&computer, talk, &[3, at]),
            Settled::Command("apri le note".into())
        );
        // No pause before it: someone talking about a computer.
        assert_eq!(settle(&computer, talk, &[]), Settled::Forget);
        assert_eq!(settle(&computer, talk, &[3, 999]), Settled::Forget);
        // Alone after the pause: the next phrase is the command.
        assert_eq!(
            settle(&computer, "la pizza è buona computer", &[at]),
            Settled::Armed
        );
        // Said at the start, a later pause changes nothing.
        let two = "computer scrivi una nota computer nuovo";
        assert_eq!(
            settle(&computer, two, &["computer scrivi una nota ".len()]),
            Settled::Command("scrivi una nota computer nuovo".into())
        );
        // In a conversation the whole phrase is the command.
        let mut following = computer.clone();
        following.follow(now);
        assert_eq!(
            settle(&following, talk, &[at]),
            Settled::Command(talk.into())
        );
        // The default wake word, as the recognizers write it.
        let mine = Wake::default();
        assert_eq!(
            settle(&mine, "che bella giornata ma dive apri le note", &[19]),
            Settled::Command("apri le note".into())
        );
    }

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
        // How the developer's Mac heard it on 2026-12-20.
        assert_eq!(
            wake_command("Mai dai, che tempo fa a Milano").as_deref(),
            Some("che tempo fa a Milano")
        );
        assert_eq!(
            wake_command("Mi dive, scrivi una nota").as_deref(),
            Some("scrivi una nota")
        );
        assert_eq!(
            wake_command("Mai dive apri le note").as_deref(),
            Some("apri le note")
        );
        assert_eq!(
            wake_command("my dave, apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
    }

    #[test]
    fn the_voice_log_never_holds_the_words() {
        let line = r#"{"kind":"final","text":"myDive apri le note"}"#;
        let parsed: Line = serde_json::from_str(line).unwrap();
        let kept = loggable(line, Some(&parsed)).unwrap();
        assert_eq!(kept, "final: 19 characters");
        assert!(!kept.contains("note"));
        let line = r#"{"kind":"partial","text":"apri"}"#;
        let parsed: Line = serde_json::from_str(line).unwrap();
        assert_eq!(
            loggable(line, Some(&parsed)).unwrap(),
            "partial: 4 characters"
        );
        let line = r#"{"kind":"level","text":"0.3"}"#;
        let parsed: Line = serde_json::from_str(line).unwrap();
        assert_eq!(loggable(line, Some(&parsed)), None);
        let line = r#"{"kind":"silent"}"#;
        let parsed: Line = serde_json::from_str(line).unwrap();
        assert_eq!(loggable(line, Some(&parsed)), None);
    }

    #[test]
    fn silence_is_said_once_after_its_time_and_taken_back_by_sound() {
        let t0 = Instant::now();
        let s = |secs| t0 + Duration::from_secs(secs);
        let mut quiet = Silence::default();
        assert!(!quiet.silent(s(0), MUTED_AFTER));
        assert!(!quiet.silent(s(14), MUTED_AFTER));
        assert!(quiet.silent(s(15), MUTED_AFTER), "said at MUTED_AFTER");
        assert!(!quiet.silent(s(16), MUTED_AFTER), "said once");
        assert!(quiet.sound(), "sound takes it back");
        assert!(!quiet.sound(), "only once");
        // A break starts the clock again: 10 s and 20 s after it are not yet 15 s of silence.
        let mut broken = Silence::default();
        broken.silent(s(0), MUTED_AFTER);
        assert!(!broken.sound(), "nothing to take back");
        assert!(!broken.silent(s(10), MUTED_AFTER));
        assert!(!broken.silent(s(20), MUTED_AFTER));
        assert!(broken.silent(s(25), MUTED_AFTER));
    }

    #[test]
    fn a_hold_of_only_digital_silence_is_a_muted_microphone() {
        let (hold, always) = (Purpose::Hold, Purpose::Always);
        assert_eq!(quiet_error(hold, 6, 6, 0.0, false).as_deref(), Some(MUTED));
        // Always mode said it while listening: no second message when it ends.
        assert_eq!(quiet_error(always, 6, 6, 0.0, false), None);
        // Levels all at 0: a quiet input, not a muted one.
        let quiet = quiet_error(hold, 0, 6, 0.0, false).unwrap();
        assert!(quiet.starts_with("no sound came"), "{quiet}");
        // Some sound, too few lines, or an audio file: nothing to say.
        assert_eq!(quiet_error(hold, 3, 6, 0.2, false), None);
        assert_eq!(quiet_error(hold, 5, 5, 0.0, false), None);
        assert_eq!(quiet_error(hold, 6, 6, 0.0, true), None);
    }

    #[test]
    fn the_system_microphone_and_full_gain_send_no_argument() {
        assert!(mic_args("", 100).is_empty());
        assert_eq!(
            mic_args("BuiltInMicrophoneDevice", 255),
            ["--device", "BuiltInMicrophoneDevice", "--gain", "2.55"]
        );
        assert_eq!(mic_args("", 50), ["--gain", "0.50"]);
    }

    #[test]
    fn always_mode_listens_with_dictation_and_hold_mode_with_speech() {
        assert_eq!(engine_args(Purpose::Always), ["--engine", "dictation"]);
        assert!(engine_args(Purpose::Hold).is_empty());
    }

    #[test]
    fn a_wake_set_to_computer_takes_only_computer() {
        let t = Instant::now();
        let mut wake = Wake {
            word: WakeWord::Computer,
            ..Wake::default()
        };
        assert_eq!(wake.settle("myDive apri le note", t), Settled::Forget);
        wake.hearing("myDive apri");
        assert_eq!(wake.settle("apri le note", t), Settled::Forget);
        wake.hearing("Computer apri");
        assert_eq!(
            wake.settle("apri le note", t),
            Settled::Command("apri le note".into())
        );
        assert_eq!(wake.settle("Computer.", t), Settled::Armed);
        // Under myDive, "computer" is just a word.
        assert_eq!(
            Wake::default().settle("Computer, apri le note", t),
            Settled::Forget
        );
    }

    #[test]
    fn a_partial_wake_word_counts_only_for_the_same_command() {
        let t = Instant::now();
        let mut wake = Wake::default();
        // "Mi diverto un sacco" guessed as "Mi dive un" while it was being said.
        wake.hearing("Mi dive un");
        assert!(wake.heard_wake());
        assert_eq!(
            wake.settle("Mi diverto un sacco con questo gioco", t),
            Settled::Forget
        );
        // A guess thrown away (no settled phrase) is not carried to a phrase much later.
        wake.hearing("Mai dive cerca");
        let later = Instant::now() + WAKE_WINDOW + Duration::from_secs(1);
        assert_eq!(wake.settle("cerca casa al mare", later), Settled::Forget);
    }

    #[test]
    fn a_wake_word_mid_phrase_while_speaking_does_not_count() {
        let t = Instant::now();
        let mut wake = Wake::default();
        wake.hearing("ieri my dive");
        assert_eq!(wake.settle("ieri my dive era lento", t), Settled::Forget);
    }

    #[test]
    fn a_wake_word_heard_while_armed_does_not_leak_into_the_next_phrase() {
        let t = Instant::now();
        let mut wake = Wake::default();
        assert_eq!(wake.settle("myDive", t), Settled::Armed);
        wake.hearing("myDive apri");
        assert_eq!(
            wake.settle("myDive apri le note", t),
            Settled::Command("apri le note".into())
        );
        assert_eq!(wake.settle("che bella giornata", t), Settled::Forget);
    }

    #[test]
    fn wake_forms_that_only_my_and_mai_take() {
        assert_eq!(wake_command("ma dave apri"), None);
        assert_eq!(wake_command("mi vive bene"), None);
        assert_eq!(wake_command("Daiv apri Safari"), None);
        assert_eq!(wake_command("my vive"), None);
        assert_eq!(wake_command("My Dive's price went up"), None);
        assert_eq!(
            wake_command_for(WakeWord::Computer, "Computer's frozen again"),
            None
        );
    }

    #[test]
    fn the_italian_recognizer_s_halves_and_computer() {
        // "myDive" kept only as its second half, or as "Mai vive" (2026-12-20).
        // "Dive" alone is not it: "Dive computers are on sale" is talk.
        assert_eq!(
            wake_command("Dive cerca informazioni sulla Salernitana"),
            None
        );
        assert_eq!(wake_command("Dive computers are on sale this week"), None);
        assert_eq!(
            wake_command("Mai vive cerca il meteo").as_deref(),
            Some("cerca il meteo")
        );
        let c = WakeWord::Computer;
        assert_eq!(
            wake_command_for(c, "Computer, cerca il meteo di Roma").as_deref(),
            Some("cerca il meteo di Roma")
        );
        assert_eq!(wake_command_for(c, "My Dive, cerca il meteo"), None);
        assert_eq!(wake_command_for(c, "il computer si è bloccato"), None);
        assert_eq!(wake_command_for(c, "computer"), None);
    }

    #[test]
    fn a_wake_word_heard_while_speaking_counts_when_the_phrase_drops_it() {
        let t = Instant::now();
        let mut wake = Wake::default();
        wake.hearing("My");
        wake.hearing("My Dive cerca");
        assert_eq!(
            wake.settle("Cerca informazioni sulla Salernitana su Internet.", t),
            Settled::Command("Cerca informazioni sulla Salernitana su Internet.".into())
        );
        // The next phrase starts afresh.
        assert_eq!(wake.settle("che bella giornata", t), Settled::Forget);
        wake.hearing("che bella");
        assert_eq!(wake.settle("che bella giornata", t), Settled::Forget);
    }

    #[test]
    fn no_wake_word_at_the_start_no_command() {
        assert_eq!(wake_command("apri la calcolatrice"), None);
        assert_eq!(wake_command("my diver is late"), None);
        assert_eq!(wake_command("amy dive"), None);
        assert_eq!(wake_command("ma dove vai"), None);
        assert_eq!(wake_command("ma i dati"), None);
        // Everyday Italian that is close to the new forms.
        assert_eq!(wake_command("ma dai, non ci credo"), None);
        assert_eq!(wake_command("mi dai una mano"), None);
        assert_eq!(wake_command("ma i dai"), None);
        assert_eq!(wake_command("my day was long"), None);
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
    fn a_conversation_takes_the_next_command_without_the_wake_word() {
        let t = Instant::now();
        let mut wake = Wake::default();
        wake.follow(t);
        assert!(wake.following(t + Duration::from_secs(5)));
        assert_eq!(
            wake.settle("Lo voglio più grande.", t + Duration::from_secs(5)),
            Settled::Command("Lo voglio più grande.".into())
        );
        // One command per listening: the run that follows opens the next conversation.
        assert_eq!(
            wake.settle("che bella giornata", t + Duration::from_secs(6)),
            Settled::Forget
        );

        // The wake word still works inside a conversation, and is not part of the command.
        wake.follow(t);
        assert_eq!(
            wake.settle("myDive, chiudi tutto", t + Duration::from_secs(2)),
            Settled::Command("chiudi tutto".into())
        );
    }

    #[test]
    fn a_conversation_ends_with_thanks_or_after_its_time() {
        let t = Instant::now();
        let mut wake = Wake::default();
        for done in ["Grazie!", "basta così", "OK, thanks.", "That's all"] {
            wake.follow(t);
            assert_eq!(
                wake.settle(done, t + Duration::from_secs(3)),
                Settled::End,
                "{done}"
            );
            assert!(!wake.following(t + Duration::from_secs(3)));
        }
        // "Thanks" heard with no conversation going on is just talk.
        assert_eq!(wake.settle("grazie", t), Settled::Forget);
        // A thank-you with a command is a command.
        wake.follow(t);
        assert_eq!(
            wake.settle("grazie, adesso apri le note", t + Duration::from_secs(3)),
            Settled::Command("grazie, adesso apri le note".into())
        );

        // Silence past FOLLOW_UP: the next phrase needs the wake word again.
        wake.follow(t);
        let late = t + FOLLOW_UP + Duration::from_secs(1);
        assert!(!wake.following(late));
        assert_eq!(wake.settle("apri Mail", late), Settled::Forget);
    }

    #[test]
    fn a_command_begun_in_the_conversation_counts_when_it_settles_after() {
        let mut wake = Wake::default();
        // Started speaking inside the window (hearing uses the clock: follow from now).
        wake.follow(Instant::now());
        wake.hearing("ordina due");
        let after = Instant::now() + FOLLOW_UP + Duration::from_secs(2);
        assert_eq!(
            wake.settle("ordina due poke", after),
            Settled::Command("ordina due poke".into())
        );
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
            stopping: false,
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
