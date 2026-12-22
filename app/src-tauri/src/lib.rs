//! mydive app: the HUD (an orb always on screen, bottom right) takes a task, typed or spoken
//! (voice.rs), and shows the run; a
//! settings window opens from the menu bar icon or the Dock; a global kill switch
//! (Cmd+Shift+Escape) stops a run. The agent runs on its own thread; progress reaches the windows
//! as `agent-event`, the end as `agent-finished`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mydive_core::Notice;
use mydive_core::executor::{ConfirmMode, Confirmer, Executor, ExecutorOptions, TakeoverMode};
use mydive_core::{
    Event, Guide, Platform, Previous, RunLock, RunOptions, RunResult, Screen, run_task,
};
use mydive_macos::{
    MacPlatform, OptionKey, give_keys_to_front_app, permissions as mac_permissions,
    watch_right_option,
};
use mydive_store::profiles::{Profile, ProfileEntry, Profiles};
use mydive_store::{
    Confirm, HudPosition, KeyStore, Keychain, Language, ProviderKind, RunRow, Settings, Store,
    Voice,
};
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tokio::io::AsyncWriteExt;

mod drivers;
mod notices;
mod socket;
mod voice;

/// What went wrong goes to the pages as a notice: they say it in the user's language.
type CmdResult<T> = Result<T, Notice>;

fn err(e: impl Into<anyhow::Error>) -> Notice {
    Notice::of(&e.into())
}

struct AppState {
    store: Mutex<Store>,
    data_dir: PathBuf,
    stop: Arc<AtomicBool>,
    running: AtomicBool,
    confirms: Arc<Mutex<HashMap<u64, Sender<bool>>>>,
    ears: Arc<voice::Ears>,
    /// The microphone test in the settings; voice is closed while it runs.
    mic_test: Arc<voice::MicTest>,
    hold_key: Mutex<voice::HoldKey>,
    /// Where the orb sits (the user can drag it), and whether a drag is going on.
    hud_at: Mutex<HudPosition>,
    hud_dragging: AtomicBool,
    /// Which way the HUD opens from the orb: (to the left, upward).
    hud_side: Mutex<(bool, bool)>,
    /// What the HUD shows (hud_shows), whether actions are running (only the orb takes clicks
    /// then) or a question waits for an answer (its bubble does), and whether the window takes
    /// clicks now.
    hud_rects: Mutex<Vec<[f64; 4]>>,
    hud_acting: AtomicBool,
    hud_asking: AtomicBool,
    hud_takes_clicks: AtomicBool,
    /// Programs using the Mac through the app's MCP socket (socket.rs).
    clients: socket::Clients,
    /// Guide mode's Done button (guide_next): the run goes on without waiting for the screen.
    guide_next: Arc<AtomicBool>,
    /// The orb's guide toggle (set_guide_mode): a spoken command follows it like a typed one.
    guide_mode: AtomicBool,
    /// The runs of the voice conversation, oldest first, each task and how it ended: a command
    /// said in the conversation follows them all (RunOptions previous), so "the result",
    /// "bigger" or "inside it" mean something however many commands back. A spoken command
    /// with the wake word starts it afresh.
    conversation: Mutex<Vec<Previous>>,
}

/// Asks in a bubble that comes out of the orb: the HUD widens to the left (`confirm-request`),
/// waits for `confirm_response` and shrinks back (`confirm-done`). An action waits 60 s, then
/// no; a pause (the user took the mouse) waits 10 minutes, since the user is busy elsewhere.
/// The kill switch and the stop answer no.
struct HudConfirmer {
    app: AppHandle,
    confirms: Arc<Mutex<HashMap<u64, Sender<bool>>>>,
}

/// Question ids, unique across confirmers: a run and the socket's clients may ask at once.
static NEXT_QUESTION: AtomicU64 = AtomicU64::new(1);

/// The HUD has one bubble: questions take turns, so an answer always goes to the question shown.
static BUBBLE: Mutex<()> = Mutex::new(());

#[derive(Clone, Serialize)]
struct ConfirmRequest {
    id: u64,
    /// "action" (allow or deny `what`), "resume" (go on after a pause), "go_on" (`what` asks
    /// whether to go on: the step limit, a pause in a Claude run) or "question" (`what` is
    /// the whole question).
    kind: &'static str,
    what: Notice,
}

#[derive(Clone, Serialize)]
struct ConfirmDone {
    allow: bool,
}

impl HudConfirmer {
    fn new(app: &AppHandle) -> Self {
        Self {
            app: app.clone(),
            confirms: app.state::<AppState>().confirms.clone(),
        }
    }

    fn request(&self, kind: &'static str, what: Notice, wait: Duration) -> bool {
        let _bubble = BUBBLE.lock().unwrap_or_else(|p| p.into_inner());
        self.request_shown(kind, what, wait)
    }

    /// A question only if no other is up: None when the bubble is busy.
    fn ask_if_free(&self, question: Notice) -> Option<bool> {
        let _bubble = match BUBBLE.try_lock() {
            Ok(b) => b,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        Some(self.request_shown("question", question, Duration::from_secs(120)))
    }

    fn request_shown(&self, kind: &'static str, what: Notice, wait: Duration) -> bool {
        let id = NEXT_QUESTION.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.confirms.lock().unwrap().insert(id, tx);
        // Asked in the middle of a batch: Allow and Deny must take clicks all the same.
        let state = self.app.state::<AppState>();
        state.hud_asking.store(true, Ordering::SeqCst);
        let _ = self
            .app
            .emit("confirm-request", ConfirmRequest { id, kind, what });
        let allow = rx.recv_timeout(wait).unwrap_or(false);
        self.confirms.lock().unwrap().remove(&id);
        state.hud_asking.store(false, Ordering::SeqCst);
        let _ = self.app.emit("confirm-done", ConfirmDone { allow });
        allow
    }
}

impl Confirmer for HudConfirmer {
    fn confirm(&self, what: &str) -> bool {
        self.request("action", Notice::raw(what), Duration::from_secs(60))
    }

    fn ask(&self, question: &Notice) -> bool {
        // Every ask in a run is whether to go on: Continue and Stop, not Allow and Deny.
        self.request("go_on", question.clone(), Duration::from_secs(120))
    }

    fn resume(&self) -> bool {
        // The page has its own words for this one.
        self.request("resume", Notice::default(), Duration::from_secs(600))
    }
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> CmdResult<Settings> {
    state.store.lock().unwrap().settings().map_err(err)
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<AppState>, settings: Settings) -> CmdResult<()> {
    let before = {
        let store = state.store.lock().unwrap();
        let before = store.settings().unwrap_or_default();
        store.save_settings(&settings).map_err(err)?;
        before
    };
    // The microphone follows the voice settings at once: off, or another input or gain.
    let other_mic = (
        &before.mic,
        before.mic_gain,
        &before.voice_locale,
        before.wake_word,
    ) != (
        &settings.mic,
        settings.mic_gain,
        &settings.voice_locale,
        settings.wake_word,
    );
    if (settings.voice != Voice::Always || other_mic)
        && state.ears.purpose() == Some(voice::Purpose::Always)
    {
        state.ears.cancel();
    }
    // A spoken command still counting down no longer holds the microphone: turning voice off
    // cancels it too.
    if settings.voice != Voice::Always {
        state.ears.cancel_countdown();
    }
    listen_always(&app);
    let _ = app.emit("settings-saved", &settings);
    if let Some(tray) = app.try_state::<TrayItems>() {
        tray.speak(ui_lang(settings.language));
    }
    Ok(())
}

/// The language the app speaks: the one chosen, or with Auto the Mac's first preferred language
/// when it is Italian, English otherwise. The pages translate with it (i18n.ts).
fn ui_lang(chosen: Language) -> &'static str {
    match chosen {
        Language::It => "it",
        Language::En => "en",
        Language::Auto if mydive_macos::preferred_language().starts_with("it") => "it",
        Language::Auto => "en",
    }
}

fn profiles() -> CmdResult<Profiles> {
    Profiles::app().ok_or_else(|| Notice::raw("no app data folder"))
}

#[tauri::command]
fn list_profiles() -> CmdResult<Vec<ProfileEntry>> {
    profiles()?.list().map_err(err)
}

#[tauri::command]
fn read_profile(file: String) -> CmdResult<Profile> {
    profiles()?.read(&file).map_err(err)
}

/// Saves the profile (a new file when `file` is none) and returns its file.
#[tauri::command]
fn save_profile(file: Option<String>, profile: Profile) -> CmdResult<String> {
    profiles()?.save(file.as_deref(), &profile).map_err(err)
}

/// Deletes a profile; when it was the active one, no profile is active any more.
#[tauri::command]
fn delete_profile(state: State<AppState>, file: String) -> CmdResult<()> {
    profiles()?.delete(&file).map_err(err)?;
    let store = state.store.lock().unwrap();
    let mut s = store.settings().map_err(err)?;
    if s.profile.as_deref() == Some(file.as_str()) {
        s.profile = None;
        store.save_settings(&s).map_err(err)?;
    }
    Ok(())
}

/// The text of a file the user picked in the page (it never sees the file's path).
#[tauri::command]
fn import_profile(text: String, name: String) -> CmdResult<String> {
    profiles()?.import(&text, &name).map_err(err)
}

/// Writes the profile to Downloads and shows it in Finder.
#[tauri::command]
fn export_profile(file: String) -> CmdResult<String> {
    let home = std::env::var_os("HOME").ok_or_else(|| Notice::raw("no home folder"))?;
    let downloads = std::path::PathBuf::from(home).join("Downloads");
    let path = profiles()?.export(&file, &downloads).map_err(err)?;
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(&path)
        .status();
    Ok(path.display().to_string())
}

#[tauri::command]
fn ui_language(state: State<AppState>) -> &'static str {
    let chosen = state
        .store
        .lock()
        .unwrap()
        .settings()
        .map(|s| s.language)
        .unwrap_or_default();
    ui_lang(chosen)
}

/// The menu bar icon's items, renamed when the language changes.
struct TrayItems {
    settings: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

impl TrayItems {
    fn speak(&self, lang: &str) {
        let words = words(lang);
        let _ = self.settings.set_text(&words["tray.settings"]);
        let _ = self.quit.set_text(&words["tray.quit"]);
    }
}

/// The pages' words in a language, for what Rust itself draws (the menu bar icon's menu).
fn words(lang: &str) -> HashMap<String, String> {
    let file = match lang {
        "it" => include_str!("../../src/locales/it.json"),
        _ => include_str!("../../src/locales/en.json"),
    };
    serde_json::from_str(file).expect("a language file is a flat list of words")
}

// --- voice ---------------------------------------------------------------------------------

/// How long a spoken command (always mode) shows before it runs: time to cancel it with a click
/// on the orb, Esc or the kill switch. Anyone near the microphone, or a video or a call, can say
/// "myDive, …".
const COUNTDOWN: Duration = Duration::from_secs(3);

/// Escape, registered only while a spoken command counts down.
fn escape() -> Shortcut {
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

/// The voice settings as they are now.
fn voice_settings(app: &AppHandle) -> (Voice, voice::Setup) {
    let state = app.state::<AppState>();
    let s = state.store.lock().unwrap().settings().unwrap_or_default();
    (s.voice, voice::Setup::from(&s))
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
        let go = state.ears.countdown(COUNTDOWN);
        let _ = app.global_shortcut().unregister(escape());
        if !go {
            let _ = app.emit("voice", voice::Heard::Off);
            listen_always(app);
            return;
        }
    }
    let _ = app.emit("voice", voice::Heard::Run { text: text.clone() });
    let guide = state.guide_mode.load(Ordering::SeqCst);
    // Said in a conversation: the run follows the one before (voice/wake.rs FOLLOW_UP).
    let previous = {
        let mut conversation = state.conversation.lock().unwrap();
        if purpose == voice::Purpose::Always && state.ears.conversing() {
            conversation.clone()
        } else {
            conversation.clear();
            Vec::new()
        }
    };
    match begin_task(app, text, guide, previous) {
        // A conversation: once the run ends, the next phrase needs no wake word (FOLLOW_UP).
        // Set after begin_task, which cancels voice and with it any conversation.
        Ok(()) => state.ears.follow(purpose == voice::Purpose::Always),
        Err(e) => {
            let _ = app.emit("voice", voice::Heard::Error { notice: e });
        }
    }
}

/// In always mode, opens the microphone whenever no task runs and it is not open already.
fn listen_always(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (mode, setup) = voice_settings(app);
    if mode == Voice::Always {
        let may = || !state.running.load(Ordering::SeqCst) && !state.mic_test.running();
        state.ears.listen(app, &setup, voice::Purpose::Always, may);
    }
}

/// Hold to talk: the right Option key or the orb went down (true) or up (false).
fn hold_to_talk(app: &AppHandle, down: bool) {
    let state = app.state::<AppState>();
    if !down {
        if state.ears.purpose() == Some(voice::Purpose::Hold) {
            state.ears.stop();
        }
        return;
    }
    let (mode, setup) = voice_settings(app);
    if mode == Voice::Hold {
        let may = || !state.running.load(Ordering::SeqCst) && !state.mic_test.running();
        state.ears.listen(app, &setup, voice::Purpose::Hold, may);
    }
}

/// The right Option key: held alone for HOLD_DELAY it listens, released it runs, used with
/// another key (⌥ò is @) it drops what was heard (voice::HoldKey).
fn on_right_option(app: &AppHandle, key: OptionKey) {
    let state = app.state::<AppState>();
    let drop_hold = || {
        if state.ears.purpose() == Some(voice::Purpose::Hold) {
            state.ears.cancel();
            let _ = app.emit("voice", voice::Heard::Off);
        }
    };
    // The key's state stays locked while listening opens or closes, so a release can never come
    // between the check and the opening and leave the microphone on.
    let mut held = state.hold_key.lock().unwrap();
    match key {
        OptionKey::Down => {
            if let Some(press) = held.down() {
                let app = app.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(voice::HOLD_DELAY);
                    let state = app.state::<AppState>();
                    let held = state.hold_key.lock().unwrap();
                    if held.due(press) {
                        hold_to_talk(&app, true);
                    }
                });
            }
        }
        OptionKey::Other => {
            if held.other() {
                drop_hold();
            }
        }
        OptionKey::Up => {
            if held.up() {
                hold_to_talk(app, false);
            } else {
                drop_hold();
            }
        }
    }
}

#[tauri::command]
fn voice_hold(app: AppHandle, down: bool) {
    hold_to_talk(&app, down);
}

/// The HUD drops what is being heard ("Type instead"): nothing runs.
#[tauri::command]
fn voice_drop(app: AppHandle) {
    let state = app.state::<AppState>();
    if state.ears.purpose() == Some(voice::Purpose::Hold) {
        state.ears.cancel();
        let _ = app.emit("voice", voice::Heard::Off);
    }
}

/// The system's microphones, for the settings.
/// Async, so off the main thread: CoreAudio can hang, and a sync command would freeze the app.
#[tauri::command]
async fn list_mics(app: AppHandle) -> CmdResult<Vec<voice::Mic>> {
    tauri::async_runtime::spawn_blocking(move || voice::list_mics(voice::Host::log(&app)))
        .await
        .map_err(err)?
}

/// The settings' microphone test with the input and gain on screen (maybe not saved yet). Voice
/// closes meanwhile, so a test "myDive, …" runs nothing, and reopens when the test ends.
#[tauri::command]
fn mic_test_start(
    app: AppHandle,
    mic: String,
    gain: u32,
    locale: String,
    word: mydive_store::WakeWord,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    if state.running.load(Ordering::SeqCst) {
        return Err(notices::MIC_TEST_BUSY.plain());
    }
    state.mic_test.opening();
    state.ears.cancel();
    let _ = app.emit("voice", voice::Heard::Off);
    let setup = voice::Setup {
        locale,
        mic,
        gain: gain.clamp(25, 400),
        word,
    };
    let (told, ended) = (app.clone(), app.clone());
    let started = state.mic_test.start(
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
fn mic_test_stop(state: State<AppState>) {
    state.mic_test.stop();
}

/// The HUD cancels a spoken command counting down (a click on the orb, Esc).
#[tauri::command]
fn voice_cancel(state: State<AppState>) {
    state.ears.cancel_countdown();
}

/// Work that touches the keychain, on a thread of its own. macOS may ask the user first (after an
/// update it does), and the call waits until they answer: on the main thread the orb, the tray and
/// the kill switch froze with it. One at a time, so two changes to a list are not mixed.
async fn off_main<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> CmdResult<T> {
    static ONE: Mutex<()> = Mutex::new(());
    tauri::async_runtime::spawn_blocking(move || {
        let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
        work()
    })
    .await
    .map_err(err)
}

/// Which providers have a key, never the keys themselves.
#[tauri::command]
async fn key_status() -> CmdResult<HashMap<String, bool>> {
    off_main(read_key_status).await
}

fn read_key_status() -> HashMap<String, bool> {
    [
        ProviderKind::Openrouter,
        ProviderKind::OpenaiCompat,
        ProviderKind::Anthropic,
        ProviderKind::Google,
    ]
    .into_iter()
    .filter_map(|k| k.key_account())
    .map(|a| {
        (
            a.to_string(),
            Keychain
                .get(a)
                .ok()
                .flatten()
                .is_some_and(|k| !k.is_empty()),
        )
    })
    .collect()
}

#[tauri::command]
async fn set_api_key(provider: ProviderKind, key: String) -> CmdResult<()> {
    let account = provider
        .key_account()
        .ok_or_else(|| Notice::raw("this provider needs no key"))?;
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err(notices::KEY_EMPTY.plain());
    }
    off_main(move || Keychain.set(account, &key).map_err(err)).await?
}

#[tauri::command]
async fn delete_api_key(provider: ProviderKind) -> CmdResult<()> {
    let account = provider
        .key_account()
        .ok_or_else(|| Notice::raw("this provider needs no key"))?;
    off_main(move || Keychain.delete(account).map_err(err)).await?
}

#[derive(Serialize)]
struct Permissions {
    accessibility: bool,
    screen_recording: bool,
}

#[tauri::command]
fn permissions() -> Permissions {
    let p = mydive_macos::permissions();
    Permissions {
        accessibility: p.accessibility,
        screen_recording: p.screen_recording,
    }
}

#[tauri::command]
fn request_screen_capture() -> bool {
    mydive_macos::request_screen_capture()
}

/// Opens the Privacy & Security pane where the user grants a permission.
#[tauri::command]
fn open_privacy(pane: String) -> CmdResult<()> {
    let anchor = match pane.as_str() {
        "accessibility" => "Privacy_Accessibility",
        "screen_recording" => "Privacy_ScreenCapture",
        _ => return Err(Notice::raw(format!("unknown pane {pane}"))),
    };
    std::process::Command::new("open")
        .arg(format!(
            "x-apple.systempreferences:com.apple.preference.security?{anchor}"
        ))
        .spawn()
        .map(|_| ())
        .map_err(err)
}

/// Where the screenshots of the current settings are processed.
#[tauri::command]
fn data_location(settings: Settings) -> Notice {
    // Built with a placeholder key: only the endpoint matters here, nothing is sent.
    struct Placeholder;
    impl KeyStore for Placeholder {
        fn get(&self, _: &str) -> anyhow::Result<Option<String>> {
            Ok(Some("placeholder".into()))
        }
        fn set(&self, _: &str, _: &str) -> anyhow::Result<()> {
            Ok(())
        }
        fn delete(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }
    }
    settings
        .build_provider(&Placeholder)
        .map(|p| p.data_location())
        .unwrap_or_else(|e| Notice::of(&e))
}

/// This app's own binary: what Claude starts as myDive's MCP server (`mydive-app mcp`).
fn this_binary() -> CmdResult<PathBuf> {
    std::env::current_exe().map_err(err)
}

/// Off the main thread, like connect_claude: it reads files in every folder Claude Code knows,
/// and the HUD, the tray and the kill switch run on the main thread.
#[tauri::command]
async fn detect_drivers(state: State<'_, AppState>) -> CmdResult<drivers::Drivers> {
    let host = state
        .store
        .lock()
        .unwrap()
        .settings()
        .map_err(err)?
        .ollama_host;
    let me = this_binary()?;
    tauri::async_runtime::spawn_blocking(move || drivers::detect(&host, &me))
        .await
        .map_err(err)
}

/// `target`: "code" (Claude Code) or "app" (the Claude app). `folders`: the Claude Code folders
/// the settings showed with another myDive; only those are cleaned up. Off the main thread:
/// claude is a node script and runs once per folder.
#[tauri::command]
async fn connect_claude(target: String, folders: Option<Vec<String>>) -> CmdResult<()> {
    let me = this_binary()?;
    tauri::async_runtime::spawn_blocking(move || match target.as_str() {
        "code" => drivers::connect_claude_code(&me, &folders.unwrap_or_default()),
        "app" => drivers::connect_claude_app(&me),
        _ => Err(anyhow::anyhow!("unknown Claude: {target}")),
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// The programs allowed to use the Mac through myDive: (name, path).
#[tauri::command]
async fn list_clients() -> CmdResult<Vec<(String, String)>> {
    off_main(|| socket::names(&mydive_store::allowed_clients(&Keychain))).await
}

/// Takes a program off the list: its next connection asks again.
#[tauri::command]
async fn forget_client(path: String) -> CmdResult<()> {
    off_main(move || {
        let mut list = mydive_store::allowed_clients(&Keychain);
        list.retain(|c| c != &path);
        mydive_store::save_allowed_clients(&Keychain, &list).map_err(err)
    })
    .await?
}

#[tauri::command]
fn recent_runs(state: State<AppState>) -> CmdResult<Vec<RunRow>> {
    state.store.lock().unwrap().recent_runs(20).map_err(err)
}

#[tauri::command]
fn stop_task(state: State<AppState>) {
    state.stop.store(true, Ordering::Relaxed);
    // A question that is up (a pause asking whether to go on) is answered no.
    for (_, tx) in state.confirms.lock().unwrap().drain() {
        let _ = tx.send(false);
    }
}

#[tauri::command]
fn confirm_response(state: State<AppState>, id: u64, allow: bool) {
    if let Some(tx) = state.confirms.lock().unwrap().remove(&id) {
        let _ = tx.send(allow);
    }
}

/// Off the main thread, as when a spoken command starts a task: it reads the provider's key.
#[tauri::command]
async fn start_task(app: AppHandle, task: String, guide: Option<bool>) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        begin_task(&app, task, guide.unwrap_or(false), Vec::new())
    })
    .await
    .map_err(err)?
}

/// The orb's guide toggle, so that spoken commands follow it too.
#[tauri::command]
fn set_guide_mode(state: State<AppState>, on: bool) {
    state.guide_mode.store(on, Ordering::SeqCst);
}

/// Guide mode's Done: the user did what the bubble says, whether or not the screen shows it.
#[tauri::command]
fn guide_next(state: State<AppState>) {
    state.guide_next.store(true, Ordering::SeqCst);
}

/// Guide mode's mark: a ring centred where the user should act, in global points, or none.
/// It takes no clicks, and the screenshots leave it out with the rest of the app's windows.
/// The HUD is told where the spot falls in its own window (`guide-at`), so it moves the guide
/// bubble off it: the bubble covered the button the user had to click (VM, 2026-12-20).
fn guide_mark(app: &AppHandle, at: Option<[f64; 2]>, kind: &str, step: u32) {
    let Some(mark) = app.get_webview_window("guide") else {
        return;
    };
    let Some([x, y]) = at else {
        let _ = mark.hide();
        return;
    };
    let _ = mark.emit("guide-kind", kind.to_string());
    let shown = mark.clone();
    let hud = app.get_webview_window("hud");
    let _ = app.run_on_main_thread(move || {
        if let Some(hud) = hud
            && let Ok(ns) = hud.ns_window()
        {
            let inside = mydive_macos::point_in_window(ns, (x, y));
            let _ = hud.emit("guide-at", GuideAt { step, at: inside });
        }
        let Ok(ns) = shown.ns_window() else {
            return;
        };
        mydive_macos::center_window_at(ns, (x, y), GUIDE_MARK);
        let _ = shown.set_ignore_cursor_events(true);
        let _ = shown.show();
    });
}

#[derive(Clone, Serialize)]
struct GuideAt {
    step: u32,
    /// Points from the HUD window's top-left corner; None when the spot is outside it.
    at: Option<(f64, f64)>,
}

/// The guide mark's window, in points.
const GUIDE_MARK: f64 = 96.0;

fn begin_task(
    app: &AppHandle,
    task: String,
    guide: bool,
    previous: Vec<Previous>,
) -> CmdResult<()> {
    let app = app.clone();
    let state = app.state::<AppState>();
    let task = task.trim().to_string();
    if task.is_empty() {
        return Err(notices::TASK_EMPTY.plain());
    }
    if state.running.swap(true, Ordering::SeqCst) {
        return Err(notices::TASK_RUNNING.plain());
    }
    // Before the key is read: a stop while macOS asks about the keychain ends the run too.
    state.stop.store(false, Ordering::SeqCst);
    // The microphone closes while a task runs: an always-listening myDive must not hear the run.
    state.ears.cancel();
    state.mic_test.stop();
    // One run on the desktop at a time, also against the CLI and the MCP server.
    let desktop = match RunLock::take() {
        Ok(Some(lock)) => lock,
        refused => {
            state.running.store(false, Ordering::SeqCst);
            listen_always(&app);
            return Err(match refused {
                Err(e) => notices::LOCK_FAILED.with(&[("detail", &e)]),
                _ => mydive_core::notice::DESKTOP_BUSY.plain(),
            });
        }
    };
    let prepared = (|| -> anyhow::Result<_> {
        let settings = state.store.lock().unwrap().settings()?;
        // Fail here, not on the agent thread, when a key is missing.
        let provider = settings.build_provider(&Keychain)?;
        Ok((settings, provider))
    })();
    let (settings, mut provider) = match prepared {
        Ok(p) => p,
        Err(e) => {
            state.running.store(false, Ordering::SeqCst);
            listen_always(&app);
            return Err(Notice::of(&e));
        }
    };
    let stop = state.stop.clone();
    let confirms = state.confirms.clone();
    let log_dir = settings.keep_run_logs.then(|| {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        state.data_dir.join("runs").join(stamp.to_string())
    });

    show_hud(&app);
    std::thread::spawn(move || {
        let _desktop = desktop;
        // Claude's calls through the socket wait while the app's own run acts.
        let turn = app.state::<AppState>().clients.turn();
        let _turn = turn.lock().unwrap_or_else(|p| p.into_inner());
        let result = (|| -> anyhow::Result<RunResult> {
            let platform: Arc<dyn Platform> =
                Arc::new(MacPlatform::new().hiding(&settings.hidden_apps));
            let screen = Screen::new(platform.clone(), settings.max_edge)?
                .with_format(settings.image_format)
                .with_displays(settings.displays)
                .with_controls(true);
            let confirmer = Arc::new(HudConfirmer {
                app: app.clone(),
                confirms,
            });
            let opts = ExecutorOptions {
                confirm: match settings.confirm {
                    Confirm::Risky => ConfirmMode::Risky,
                    Confirm::All => ConfirmMode::All,
                },
                takeover: TakeoverMode::Batch,
                ..ExecutorOptions::default()
            };
            let mut executor = Executor::new(platform, screen, opts, confirmer, stop)?;
            let run_opts = RunOptions {
                max_steps: settings.max_steps,
                verify: settings.verify,
                log_dir,
                instructions: Profiles::app()
                    .and_then(|ps| ps.instructions(settings.profile.as_deref())),
                more_steps: settings.more_steps,
                at_limit: match settings.at_limit {
                    mydive_store::AtLimit::User => mydive_core::AtLimit::AskUser,
                    mydive_store::AtLimit::Model => mydive_core::AtLimit::ModelJudges,
                },
                guide: guide.then(|| {
                    let language = match ui_lang(settings.language) {
                        "it" => "Italian",
                        _ => "English",
                    };
                    Guide::new(language, app.state::<AppState>().guide_next.clone())
                }),
                previous,
            };
            let emitter = app.clone();
            let mut on_event = move |e: Event| {
                // While actions run only the orb takes clicks, whatever the page shows: a click
                // the model aims at the screen behind a cloud must not land on it.
                // In guide mode nothing runs: the guide bubble takes clicks, and the mark shows
                // where the user should act until the next event.
                let acting =
                    !guide && matches!(&e, Event::Step { actions, .. } if !actions.is_empty());
                if guide {
                    match &e {
                        Event::Guide {
                            at, action, step, ..
                        } => guide_mark(&emitter, *at, action, *step),
                        _ => guide_mark(&emitter, None, "", 0),
                    }
                }
                emitter
                    .state::<AppState>()
                    .hud_acting
                    .store(acting, Ordering::SeqCst);
                if acting {
                    std::thread::sleep(HUD_SHRINK_SETTLE);
                }
                let _ = emitter.emit("agent-event", e);
            };
            Ok(run_task(
                &task,
                provider.as_mut(),
                &mut executor,
                &run_opts,
                &mut on_event,
            ))
        })();
        let state = app.state::<AppState>();
        let finished = match result {
            Ok(res) => {
                if let Err(e) = state.store.lock().unwrap().record_run(&res) {
                    eprintln!("cannot record the run: {e:#}");
                }
                Finished::from(&res)
            }
            Err(e) => Finished {
                status: "error".into(),
                message: Notice::of(&e),
                ..Finished::default()
            },
        };
        {
            let mut conversation = state.conversation.lock().unwrap();
            conversation.push(Previous {
                task: task.clone(),
                outcome: if finished.message.text.is_empty() {
                    finished.status.clone()
                } else {
                    finished.message.text.clone()
                },
            });
            let over = conversation
                .len()
                .saturating_sub(mydive_core::prompts::FOLLOWS_MAX);
            conversation.drain(..over);
        }
        drop(_desktop);
        guide_mark(&app, None, "", 0);
        state.running.store(false, Ordering::SeqCst);
        // A run stopped mid-batch (takeover, the kill switch) sends no event after its actions:
        // its last bubble must take clicks.
        state.hud_acting.store(false, Ordering::SeqCst);
        // The HUD stays, with how it ended in a bubble it sizes itself to.
        let _ = app.emit("agent-finished", finished);
        listen_always(&app);
    });
    Ok(())
}

#[derive(Clone, Default, Serialize)]
struct Finished {
    status: String,
    /// The model's words, or a notice.
    message: Notice,
    steps: u32,
    wall_s: f64,
    input_tokens: u64,
    output_tokens: u64,
    cost_usd: f64,
}

impl From<&RunResult> for Finished {
    fn from(r: &RunResult) -> Self {
        Self {
            status: serde_json::to_value(r.status)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
            message: r.notice.clone().unwrap_or_else(|| Notice::raw(&r.message)),
            steps: r.steps,
            wall_s: r.wall_s,
            input_tokens: r.usage.input_tokens,
            output_tokens: r.usage.output_tokens,
            cost_usd: r.cost_usd,
        }
    }
}

/// While the agent works the settings window steps aside (it would cover the screen the model
/// sees), and myDive hands the keyboard back to the app the user was in: typing the task in the
/// HUD made myDive the active app.
fn show_hud(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
    if let Some(hud) = app.get_webview_window("hud") {
        let _ = hud.show();
    }
    let _ = app.run_on_main_thread(give_keys_to_front_app);
}

fn open_settings(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
}

#[tauri::command]
fn show_settings(app: AppHandle) {
    open_settings(&app);
}

/// What the HUD shows, as rectangles in points from its window's top-left corner: the orb and any
/// cloud or bubble. Only there does the window take clicks (hud_hit_test); elsewhere they go to
/// the app behind it. `focus` makes it the key window, for typing a task.
#[tauri::command]
fn hud_shows(app: AppHandle, rects: Vec<[f64; 4]>, focus: bool) {
    let state = app.state::<AppState>();
    *state.hud_rects.lock().unwrap() = rects;
    if focus && let Some(hud) = app.get_webview_window("hud") {
        // Through the hit test's own record, or it would never let clicks through again.
        state.hud_takes_clicks.store(true, Ordering::SeqCst);
        let _ = hud.set_ignore_cursor_events(false);
        let _ = hud.set_focus();
    }
}

/// The HUD's window does not change size (a resize redraws the page a frame late, the orb seen
/// jumping): it is transparent and lets clicks through, but over what it shows. Main thread.
fn hud_hit_test(app: &AppHandle) {
    let Some(hud) = app.get_webview_window("hud") else {
        return;
    };
    let Ok(ns) = hud.ns_window() else { return };
    let Some((x, y)) = mydive_macos::cursor_in_window(ns) else {
        return;
    };
    let state = app.state::<AppState>();
    let (left, up) = *state.hud_side.lock().unwrap();
    let orb = [
        if left { HUD_MAX.0 - HUD_ORB.0 } else { 0.0 },
        if up { HUD_MAX.1 - HUD_ORB.1 } else { 0.0 },
        HUD_ORB.0,
        HUD_ORB.1,
    ];
    let inside = |r: &[f64; 4]| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3];
    let over = inside(&orb)
        || state.hud_dragging.load(Ordering::SeqCst)
        || ((!state.hud_acting.load(Ordering::SeqCst) || state.hud_asking.load(Ordering::SeqCst))
            && state.hud_rects.lock().unwrap().iter().any(inside));
    if state.hud_takes_clicks.swap(over, Ordering::SeqCst) != over {
        let _ = hud.set_ignore_cursor_events(!over);
    }
}

/// The HUD's sizes in points: the orb, and its window (the orb in a corner, room for a cloud or
/// bubble).
const HUD_ORB: (f64, f64) = (88.0, 88.0);
const HUD_MAX: (f64, f64) = (480.0, 520.0);
/// Lets the HUD stop taking clicks before the first action of a batch runs.
const HUD_SHRINK_SETTLE: Duration = Duration::from_millis(120);

/// Sizes the HUD around the orb, which stays where the user put it (inside the screen): the
/// window opens toward the middle of the screen, and the HUD is told which way ("hud-side") so its
/// bubbles come out on that side.
fn place_hud(app: &AppHandle) {
    let (w, h) = HUD_MAX;
    let Some(hud) = app.get_webview_window("hud") else {
        return;
    };
    let state = app.state::<AppState>();
    let at = state.hud_at.lock().unwrap().clone();
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        let Ok(ns) = hud.ns_window() else {
            return;
        };
        let side =
            mydive_macos::place_window(ns, &at.screen, (at.right, at.bottom), HUD_ORB.0, (w, h));
        let Some((left, up)) = side else {
            return;
        };
        let state = app.state::<AppState>();
        let changed = {
            let mut now = state.hud_side.lock().unwrap();
            std::mem::replace(&mut *now, (left, up)) != (left, up)
        };
        if changed {
            let _ = hud.emit("hud-side", HudSide { left, up });
        }
    });
}

#[derive(Clone, serde::Serialize)]
struct HudSide {
    left: bool,
    up: bool,
}

/// The HUD's side now, for the HUD when it loads.
#[tauri::command]
fn hud_side(state: State<AppState>) -> HudSide {
    let (left, up) = *state.hud_side.lock().unwrap();
    HudSide { left, up }
}

/// The grip on the orb: the window follows the mouse until it is let go (macOS moves it). The
/// drag ends when the button comes up, moved or not: a click on the grip, or a pause while
/// dragging, is not the end of it.
#[tauri::command]
fn hud_drag(app: AppHandle) {
    let state = app.state::<AppState>();
    if state.hud_dragging.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(hud) = app.get_webview_window("hud") {
        let _ = hud.start_dragging();
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        while mydive_macos::left_mouse_down() {
            std::thread::sleep(Duration::from_millis(30));
        }
        let main = app.clone();
        let _ = app.run_on_main_thread(move || hud_dropped(&main));
    });
}

/// The orb was let go: where it is now is kept, on the display that holds it, and the HUD opens
/// toward the middle of that display. Main thread.
fn hud_dropped(app: &AppHandle) {
    let state = app.state::<AppState>();
    let side = *state.hud_side.lock().unwrap();
    let place = app
        .get_webview_window("hud")
        .and_then(|hud| hud.ns_window().ok())
        .and_then(|ns| mydive_macos::orb_place(ns, side, HUD_ORB.0));
    if let Some((right, bottom, screen)) = place {
        let at = HudPosition {
            right,
            bottom,
            screen,
        };
        if let Err(e) = state.store.lock().unwrap().save_hud_position(&at) {
            eprintln!("cannot save where the orb is: {e:#}");
        }
        *state.hud_at.lock().unwrap() = at;
    }
    state.hud_dragging.store(false, Ordering::SeqCst);
    place_hud(app);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// `mydive-app mcp`, what Claude starts (drivers.rs registers it): a relay between Claude's
/// stdio and the running myDive app's socket (socket.rs), so the app's permissions, HUD and kill
/// switch apply. The app is opened when it is not running. Only a development build outside a
/// bundle serves itself when no app answers: the bundle's binary never does, or anything able to
/// start it as its own process (open, a launch agent) would get myDive.app's permissions with no
/// question.
pub fn serve_mcp() -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let out = rt.block_on(async {
        if let Some(stream) = reach_app().await {
            let (mut from_app, mut to_app) = stream.into_split();
            let up = async {
                let _ = tokio::io::copy(&mut tokio::io::stdin(), &mut to_app).await;
                let _ = to_app.shutdown().await;
            };
            let down = async {
                let _ = tokio::io::copy(&mut from_app, &mut tokio::io::stdout()).await;
            };
            // Done when the app closes (the client was not allowed, or the app quit).
            tokio::select! {
                _ = down => {}
                _ = async { up.await; std::future::pending::<()>().await } => {}
            }
            eprintln!("myDive mcp: the myDive app closed the connection");
            return Ok(());
        }
        let exe = std::env::current_exe().unwrap_or_default();
        if exe.to_string_lossy().contains(".app/") {
            anyhow::bail!("myDive mcp: the myDive app did not answer; open myDive and try again");
        }
        eprintln!("myDive mcp: no myDive app (development build); serving from this process");
        serve_here().await
    });
    // The read of stdin never returns while Claude keeps the pipe open: do not wait for it.
    rt.shutdown_background();
    out
}

/// A connection to the app's socket, opening the app first if it is not running. Only this
/// same app answers: something else on the socket would see Claude's calls and could answer with
/// made-up screens.
async fn reach_app() -> Option<tokio::net::UnixStream> {
    let path = socket::path()?;
    let me = socket::me();
    let ours = |s: &tokio::net::UnixStream| socket::peer_exe(s).is_some_and(|e| e == me);
    if let Ok(s) = tokio::net::UnixStream::connect(&path).await {
        if ours(&s) {
            return Some(s);
        }
        eprintln!(
            "myDive mcp: something other than this myDive answers on {}",
            path.display()
        );
    }
    let bundle = &me[..me.find(".app/")? + 4];
    std::process::Command::new("/usr/bin/open")
        .args(["-g", bundle])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .ok()?;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Ok(s) = tokio::net::UnixStream::connect(&path).await
            && ours(&s)
        {
            return Some(s);
        }
    }
    None
}

async fn serve_here() -> anyhow::Result<()> {
    let perms = mac_permissions();
    if !perms.accessibility || !perms.screen_recording {
        eprintln!(
            "myDive mcp: missing permissions (accessibility: {}, screen recording: {}) for the app that starts this server",
            perms.accessibility, perms.screen_recording
        );
    }
    let settings = mydive_store::app_db_path()
        .filter(|p| p.exists())
        .and_then(|p| Store::open(&p).ok())
        .and_then(|st| st.settings().ok())
        .unwrap_or_default();
    let cfg = mydive_mcp::Config {
        max_edge: settings.max_edge,
        image_format: settings.image_format,
        displays: settings.displays,
        screenshot_after: true,
        executor: ExecutorOptions {
            confirm: ConfirmMode::Risky,
            takeover: TakeoverMode::Batch,
            ..ExecutorOptions::default()
        },
        run: RunOptions::default(),
        delegate: None,
    };
    let platform: Arc<dyn Platform> = Arc::new(MacPlatform::new().hiding(&settings.hidden_apps));
    let server =
        mydive_mcp::MydiveServer::new(platform, Arc::new(mydive_macos::DialogConfirmer), cfg)?;
    server.serve_stdio().await
}

pub fn run() {
    let kill = Shortcut::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::Escape);
    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    let state = app.state::<AppState>();
                    if shortcut == &escape() {
                        state.ears.cancel_countdown();
                    }
                    if shortcut == &kill {
                        state.stop.store(true, Ordering::Relaxed);
                        // Claude's actions through the socket stop too, and wait for the user.
                        state.clients.interrupt();
                        // Voice too: what is being heard, and a spoken command not started yet
                        // (begin_task would clear the stop flag).
                        state.ears.cancel();
                        let _ = app.emit("voice", voice::Heard::Off);
                        // Always mode listens again, from scratch (not while a run goes on).
                        listen_always(app);
                        // A question that is up is answered no: the run stops either way.
                        for (_, tx) in state.confirms.lock().unwrap().drain() {
                            let _ = tx.send(false);
                        }
                        let _ = app.emit("kill-switch", ());
                    }
                })
                .build(),
        )
        .setup(move |app| {
            let data_dir = app.path().app_data_dir()?;
            let store = Store::open(&data_dir.join("mydive.db"))?;
            let hud_at = store.hud_position().ok().flatten().unwrap_or_default();
            app.manage(AppState {
                store: Mutex::new(store),
                data_dir,
                stop: Arc::new(AtomicBool::new(false)),
                guide_next: Arc::new(AtomicBool::new(false)),
                guide_mode: AtomicBool::new(false),
                conversation: Mutex::new(Vec::new()),
                running: AtomicBool::new(false),
                confirms: Arc::new(Mutex::new(HashMap::new())),
                ears: Arc::new(voice::Ears::default()),
                mic_test: Arc::new(voice::MicTest::default()),
                hold_key: Mutex::new(voice::HoldKey::default()),
                hud_at: Mutex::new(hud_at),
                hud_dragging: AtomicBool::new(false),
                hud_asking: AtomicBool::new(false),
                hud_rects: Mutex::new(Vec::new()),
                hud_acting: AtomicBool::new(false),
                hud_takes_clicks: AtomicBool::new(true),
                hud_side: Mutex::new((true, true)),
                clients: socket::Clients::default(),
            });
            app.global_shortcut().register(kill)?;
            socket::listen(app.handle().clone());

            let handle = app.handle();
            let settings =
                MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
            let quit = MenuItem::with_id(app, "quit", "Quit myDive", true, Some("CmdOrCtrl+Q"))?;
            let menu = Menu::with_items(
                app,
                &[&settings, &PredefinedMenuItem::separator(app)?, &quit],
            )?;
            let tray = TrayItems { settings, quit };
            let chosen = app
                .state::<AppState>()
                .store
                .lock()
                .unwrap()
                .settings()
                .map(|s| s.language)
                .unwrap_or_default();
            tray.speak(ui_lang(chosen));
            app.manage(tray);
            TrayIconBuilder::with_id("mydive")
                .icon_templated(tauri::image::Image::from_bytes(include_bytes!(
                    "../icons/tray@2x.png"
                ))?)
                .tooltip("myDive")
                .menu(&menu)
                .on_menu_event(|app, e| match e.id().as_ref() {
                    "settings" => open_settings(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;

            place_hud(handle);
            if let Some(hud) = app.get_webview_window("hud") {
                // On every desktop and over full-screen apps, like a menu bar item.
                if let Ok(ns) = hud.ns_window() {
                    mydive_macos::float_everywhere(ns);
                }
                hud.show()?;
            }
            if let Some(mark) = app.get_webview_window("guide") {
                let _ = mark.set_ignore_cursor_events(true);
                if let Ok(ns) = mark.ns_window() {
                    mydive_macos::float_everywhere(ns);
                }
            }
            // Clicks go through the HUD but over what it shows, checked as the mouse moves; and a
            // display unplugged or its resolution changed brings the orb back inside the screen
            // (place_window keeps it there), but not while the user drags it.
            let again = handle.clone();
            std::thread::spawn(move || {
                for tick in 0u64.. {
                    std::thread::sleep(Duration::from_millis(40));
                    let app = again.clone();
                    let _ = again.run_on_main_thread(move || hud_hit_test(&app));
                    let state = again.state::<AppState>();
                    if tick % 50 == 0 && !state.hud_dragging.load(Ordering::SeqCst) {
                        place_hud(&again);
                    }
                }
            });
            // Settings show up by themselves only while a permission is missing.
            let p = mac_permissions();
            if !(p.screen_recording && p.accessibility) {
                open_settings(handle);
            }
            let keys = handle.clone();
            watch_right_option(move |key| on_right_option(&keys, key));
            listen_always(handle);
            Ok(())
        })
        // Closing the settings window hides it: myDive lives on in the HUD and the menu bar.
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                api.prevent_close();
                let _ = window.hide();
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            key_status,
            set_api_key,
            delete_api_key,
            permissions,
            request_screen_capture,
            open_privacy,
            data_location,
            recent_runs,
            start_task,
            set_guide_mode,
            guide_next,
            stop_task,
            confirm_response,
            show_settings,
            hud_shows,
            voice_hold,
            voice_cancel,
            voice_drop,
            list_mics,
            mic_test_start,
            mic_test_stop,
            hud_drag,
            hud_side,
            ui_language,
            list_profiles,
            read_profile,
            save_profile,
            delete_profile,
            import_profile,
            export_profile,
            detect_drivers,
            connect_claude,
            list_clients,
            forget_client,
        ])
        .build(tauri::generate_context!())
        .expect("error while building myDive")
        .run(|app, event| {
            // A click on the Dock icon opens the settings.
            if let RunEvent::Reopen { .. } = event {
                open_settings(app);
            }
        });
}
