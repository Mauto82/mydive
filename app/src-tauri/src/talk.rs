//! Speaking to the app, and the app speaking: when the microphone opens and closes, and what
//! becomes of the words. The two never overlap. How they work is in voice/; this is the only side
//! of it that knows the app.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use mydive_store::{ReadAloud, Settings, Voice};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut};

use crate::system::OptionKey;
use crate::voice::{self, Host};
use crate::{AppState, CmdResult, aloud, err, notices, tasks};

#[derive(Default)]
pub struct Talk {
    ears: Arc<voice::Ears>,
    mouth: voice::Mouth,
    /// The microphone test in the settings; voice is closed while it runs.
    mic_test: Arc<voice::MicTest>,
    hold_key: Mutex<voice::HoldKey>,
}

impl Talk {
    /// The microphone closes while a task runs: an always-listening myDive must not hear the run.
    /// What was being read is over too.
    pub fn close(&self) {
        self.mouth.silence();
        self.ears.cancel();
        self.mic_test.stop();
    }

    /// Stops what is being read.
    pub fn hush(&self) {
        self.mouth.silence();
    }

    pub fn cancel_countdown(&self) {
        self.ears.cancel_countdown();
    }
}

/// How long a spoken command (always mode) shows before it runs: time to cancel it with a click
/// on the orb, Esc or the kill switch. Anyone near the microphone, or a video or a call, can say
/// "myDive, …".
const COUNTDOWN: Duration = Duration::from_secs(3);

/// Escape, registered only while a spoken command counts down or myDive speaks.
pub fn escape() -> Shortcut {
    Shortcut::new(None, Code::Escape)
}

impl voice::Host for AppHandle {
    fn tell(&self, heard: voice::Heard) {
        let _ = self.emit("voice", heard);
    }

    fn log(&self) -> voice::Log {
        voice::Log::open(self.path().app_log_dir().ok())
    }

    fn heard(&self, text: String, purpose: voice::Purpose) {
        on_heard(self, text, purpose);
    }
}

pub fn escaped(app: &AppHandle) {
    let talk = &app.state::<AppState>().talk;
    if !talk.mouth.silence() {
        talk.cancel_countdown();
    }
}

/// Starts reading `words`; give it to [`hear_out`]. While it lasts the microphone stays closed, in
/// always mode too: myDive would take its own voice for the user's.
#[must_use]
pub fn say(app: &AppHandle, words: &aloud::Words) -> Option<voice::Speaking> {
    let talk = &app.state::<AppState>().talk;
    let speaking = talk
        .mouth
        .start(&words.text, &words.language, &mut app.log())?;
    let _ = app.global_shortcut().register(escape());
    app.tell(voice::Heard::Aloud { on: true });
    Some(speaking)
}

/// Waits until it has been read or silenced.
pub fn hear_out(app: &AppHandle, speaking: voice::Speaking) {
    let talk = &app.state::<AppState>().talk;
    talk.mouth.wait(speaking, &mut app.log());
    // Another text took its place: that one ends it.
    if !talk.mouth.speaking() {
        let _ = app.global_shortcut().unregister(escape());
        app.tell(voice::Heard::Aloud { on: false });
    }
}

/// A choice is in the bubble: once it has been read, always mode listens for the answer, with no
/// wake word when the task was `spoken` (the conversation goes on). Hold mode waits for its key.
pub fn choice_up(app: &AppHandle, speaking: Option<voice::Speaking>, spoken: bool) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(speaking) = speaking {
            hear_out(&app, speaking);
        }
        let state = app.state::<AppState>();
        if state.questions.choosing() {
            state.talk.ears.follow(spoken);
            listen_always(&app);
        }
    });
}

/// The choice is made: nothing is read or heard while the task goes on. A conversation is still
/// one when it ends.
pub fn choice_over(app: &AppHandle, follows: bool) {
    let talk = &app.state::<AppState>().talk;
    talk.close();
    talk.ears.follow(follows);
}

/// What listening ends with: words to run, or (always mode, nothing for myDive) nothing.
fn on_heard(app: &AppHandle, text: String, purpose: voice::Purpose) {
    let state = app.state::<AppState>();
    if text.is_empty() {
        listen_always(app);
        return;
    }
    if purpose == voice::Purpose::Always {
        let ms = COUNTDOWN.as_millis() as u64;
        let _ = app.emit(
            "voice",
            voice::Heard::Countdown {
                text: text.clone(),
                ms,
            },
        );
        let _ = app.global_shortcut().register(escape());
        let go = state.talk.ears.countdown(COUNTDOWN);
        let _ = app.global_shortcut().unregister(escape());
        if !go {
            let _ = app.emit("voice", voice::Heard::Off);
            listen_always(app);
            return;
        }
    }
    // A choice is waiting: these words answer it, and no task starts.
    if state
        .questions
        .answer_choice(|options| aloud::answer(&text, options))
    {
        return;
    }
    let _ = app.emit("voice", voice::Heard::Run { text: text.clone() });
    let guide = state.tasks.guide_mode();
    // Said in a conversation: the run follows the one before (voice/wake.rs FOLLOW_UP).
    let follows = purpose == voice::Purpose::Always && state.talk.ears.conversing();
    let previous = state.tasks.previous(follows);
    match tasks::begin(app, text, guide, previous, true) {
        // A conversation: once the run ends, the next phrase needs no wake word (FOLLOW_UP).
        // Set after begin, which cancels voice and with it any conversation.
        Ok(()) => state.talk.ears.follow(purpose == voice::Purpose::Always),
        Err(e) => {
            let _ = app.emit("voice", voice::Heard::Error { notice: e });
        }
    }
}

/// Opens the microphone if the settings are on this voice mode, no microphone test runs, myDive is
/// not speaking, no task runs (but one that waits for a choice) and it is not open already.
fn listen(app: &AppHandle, mode: Voice, purpose: voice::Purpose) {
    let state = app.state::<AppState>();
    let settings = state.settings_or_default();
    if settings.voice == mode {
        let may = || {
            (!state.tasks.running() || state.questions.choosing())
                && !state.talk.mic_test.running()
                && !state.talk.mouth.speaking()
        };
        let setup = voice::Setup::from(&settings);
        state.talk.ears.listen(app, &setup, purpose, may);
    }
}

/// In always mode, opens the microphone whenever nothing keeps it closed.
pub fn listen_always(app: &AppHandle) {
    listen(app, Voice::Always, voice::Purpose::Always);
}

/// Hold to talk: the right Option key or the orb went down (true) or up (false).
fn hold_to_talk(app: &AppHandle, down: bool) {
    let Talk { ears, mouth, .. } = &app.state::<AppState>().talk;
    if down {
        // The user speaks: myDive does not.
        mouth.silence();
        listen(app, Voice::Hold, voice::Purpose::Hold);
    } else if ears.purpose() == Some(voice::Purpose::Hold) {
        ears.stop();
    }
}

/// Drops what is being heard: nothing runs. What is being read stops too.
pub fn silence(app: &AppHandle) {
    let talk = &app.state::<AppState>().talk;
    talk.mouth.silence();
    talk.ears.cancel();
    let _ = app.emit("voice", voice::Heard::Off);
}

fn drop_hold(app: &AppHandle) {
    if app.state::<AppState>().talk.ears.purpose() == Some(voice::Purpose::Hold) {
        silence(app);
    }
}

/// The right Option key: held alone for HOLD_DELAY it listens, released it runs, used with
/// another key (⌥ò is @) it drops what was heard (voice::HoldKey).
pub fn on_right_option(app: &AppHandle, key: OptionKey) {
    let state = app.state::<AppState>();
    // The key's state stays locked while listening opens or closes, so a release can never come
    // between the check and the opening and leave the microphone on.
    let mut held = state.talk.hold_key.lock().unwrap();
    match key {
        OptionKey::Down => {
            if let Some(press) = held.down() {
                let app = app.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(voice::HOLD_DELAY);
                    let state = app.state::<AppState>();
                    let held = state.talk.hold_key.lock().unwrap();
                    if held.due(press) {
                        hold_to_talk(&app, true);
                    }
                });
            }
        }
        OptionKey::Other => {
            if held.other() {
                drop_hold(app);
            }
        }
        OptionKey::Up => {
            if held.up() {
                hold_to_talk(app, false);
            } else {
                drop_hold(app);
            }
        }
    }
}

/// The settings were saved: the microphone and the voice follow them at once.
pub fn settings_changed(app: &AppHandle, before: &Settings, after: &Settings) {
    let Talk { ears, mouth, .. } = &app.state::<AppState>().talk;
    if after.read_aloud == ReadAloud::Never {
        mouth.silence();
    }
    if closes_always(before, after) && ears.purpose() == Some(voice::Purpose::Always) {
        ears.cancel();
    }
    // A spoken command still counting down no longer holds the microphone: turning voice off
    // cancels it too.
    if after.voice != Voice::Always {
        ears.cancel_countdown();
    }
    listen_always(app);
}

/// An open always mode ends with these settings: off, or another input, gain, language or word.
fn closes_always(before: &Settings, after: &Settings) -> bool {
    after.voice != Voice::Always || voice::Setup::from(before) != voice::Setup::from(after)
}

#[tauri::command]
pub fn voice_hold(app: AppHandle, down: bool) {
    hold_to_talk(&app, down);
}

/// The HUD drops what is being heard ("Type instead"): nothing runs.
#[tauri::command]
pub fn voice_drop(app: AppHandle) {
    drop_hold(&app);
}

/// The HUD cancels a spoken command counting down (a click on the orb, Esc).
#[tauri::command]
pub fn voice_cancel(state: State<AppState>) {
    state.talk.cancel_countdown();
}

/// A click in the HUD while myDive speaks: it stops.
#[tauri::command]
pub fn voice_hush(state: State<AppState>) {
    state.talk.hush();
}

/// The system's microphones, for the settings.
/// Async, so off the main thread: CoreAudio can hang, and a sync command would freeze the app.
#[tauri::command]
pub async fn list_mics(app: AppHandle) -> CmdResult<Vec<voice::Mic>> {
    tauri::async_runtime::spawn_blocking(move || voice::list_mics(app.log()))
        .await
        .map_err(err)?
}

/// The settings' microphone test with the input and gain on screen (maybe not saved yet). Voice
/// closes meanwhile, so a test "myDive, …" runs nothing, and reopens when the test ends.
#[tauri::command]
pub fn mic_test_start(
    app: AppHandle,
    mic: String,
    gain: u32,
    locale: String,
    word: mydive_store::WakeWord,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    if state.tasks.running() {
        return Err(notices::MIC_TEST_BUSY.plain());
    }
    state.talk.mic_test.opening();
    silence(&app);
    let setup = voice::Setup {
        locale,
        mic,
        gain: gain.clamp(25, 400),
        word,
    };
    let (told, ended) = (app.clone(), app.clone());
    let started = state.talk.mic_test.start(
        &setup,
        move |t: voice::Tested| {
            let _ = told.emit("mic-test", t);
        },
        move || listen_always(&ended),
    );
    if started.is_err() {
        listen_always(&app);
    }
    started
}

#[tauri::command]
pub fn mic_test_stop(state: State<AppState>) {
    state.talk.mic_test.stop();
}

#[cfg(test)]
mod tests {
    use mydive_store::WakeWord;

    use super::*;

    #[test]
    fn listening_ends_only_for_what_it_depends_on() {
        let always = Settings {
            voice: Voice::Always,
            ..Settings::default()
        };
        let closes = |change: fn(&mut Settings)| {
            let mut after = always.clone();
            change(&mut after);
            closes_always(&always, &after)
        };
        assert!(!closes(|_| {}));
        assert!(!closes(|s| s.max_steps += 1));
        assert!(closes(|s| s.voice = Voice::Off));
        assert!(closes(|s| s.voice = Voice::Hold));
        assert!(closes(|s| s.mic = "airpods".into()));
        assert!(closes(|s| s.mic_gain += 10));
        assert!(closes(|s| s.voice_locale = "it_IT".into()));
        assert!(closes(|s| s.wake_word = WakeWord::Computer));
    }
}
