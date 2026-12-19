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

use mydive_core::executor::{ConfirmMode, Confirmer, Executor, ExecutorOptions, TakeoverMode};
use mydive_core::{Event, Platform, RunLock, RunOptions, RunResult, Screen, run_task};
use mydive_macos::{
    MacPlatform, OptionKey, give_keys_to_front_app, permissions as mac_permissions,
    watch_right_option,
};
use mydive_store::{Confirm, KeyStore, Keychain, ProviderKind, RunRow, Settings, Store, Voice};
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, RunEvent, State, WindowEvent,
};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

mod voice;

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

struct AppState {
    store: Mutex<Store>,
    data_dir: PathBuf,
    stop: Arc<AtomicBool>,
    running: AtomicBool,
    confirms: Arc<Mutex<HashMap<u64, Sender<bool>>>>,
    ears: Arc<voice::Ears>,
    hold_key: Mutex<voice::HoldKey>,
}

/// Asks in a bubble that comes out of the orb: the HUD widens to the left (`confirm-request`),
/// waits for `confirm_response` (60 s, then no) and shrinks back (`confirm-done`).
struct HudConfirmer {
    app: AppHandle,
    confirms: Arc<Mutex<HashMap<u64, Sender<bool>>>>,
    next: AtomicU64,
}

#[derive(Clone, Serialize)]
struct ConfirmRequest {
    id: u64,
    what: String,
}

#[derive(Clone, Serialize)]
struct ConfirmDone {
    allow: bool,
}

impl Confirmer for HudConfirmer {
    fn confirm(&self, what: &str) -> bool {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.confirms.lock().unwrap().insert(id, tx);
        let _ = self.app.emit(
            "confirm-request",
            ConfirmRequest {
                id,
                what: what.to_string(),
            },
        );
        let allow = rx.recv_timeout(Duration::from_secs(60)).unwrap_or(false);
        self.confirms.lock().unwrap().remove(&id);
        let _ = self.app.emit("confirm-done", ConfirmDone { allow });
        place_hud(&self.app, HUD_ORB);
        allow
    }
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> CmdResult<Settings> {
    state.store.lock().unwrap().settings().map_err(err)
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<AppState>, settings: Settings) -> CmdResult<()> {
    state
        .store
        .lock()
        .unwrap()
        .save_settings(&settings)
        .map_err(err)?;
    // The microphone follows the voice setting at once.
    if settings.voice != Voice::Always && state.ears.purpose() == Some(voice::Purpose::Always) {
        state.ears.cancel();
    }
    listen_always(&app);
    let _ = app.emit("settings-saved", &settings);
    Ok(())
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
    if let Err(e) = begin_task(app, text) {
        let _ = app.emit("voice", voice::Heard::Error { text: e });
    }
}

/// In always mode, opens the microphone whenever no task runs and it is not open already.
fn listen_always(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (mode, locale) = voice::mode(app);
    if mode == Voice::Always {
        let may = || !state.running.load(Ordering::SeqCst);
        state
            .ears
            .listen(app, voice::Purpose::Always, &locale, may, on_heard);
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
    let (mode, locale) = voice::mode(app);
    if mode == Voice::Hold {
        let may = || !state.running.load(Ordering::SeqCst);
        state
            .ears
            .listen(app, voice::Purpose::Hold, &locale, may, on_heard);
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

/// The HUD cancels a spoken command counting down (a click on the orb, Esc).
#[tauri::command]
fn voice_cancel(state: State<AppState>) {
    state.ears.cancel_countdown();
}

/// Which providers have a key, never the keys themselves.
#[tauri::command]
fn key_status() -> HashMap<String, bool> {
    [ProviderKind::Openrouter, ProviderKind::OpenaiCompat]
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
fn set_api_key(provider: ProviderKind, key: String) -> CmdResult<()> {
    let account = provider.key_account().ok_or("this provider needs no key")?;
    let key = key.trim();
    if key.is_empty() {
        return Err("the key is empty".into());
    }
    Keychain.set(account, key).map_err(err)
}

#[tauri::command]
fn delete_api_key(provider: ProviderKind) -> CmdResult<()> {
    let account = provider.key_account().ok_or("this provider needs no key")?;
    Keychain.delete(account).map_err(err)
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
        _ => return Err(format!("unknown pane {pane}")),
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
fn data_location(settings: Settings) -> String {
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
        .unwrap_or_else(|e| e.to_string())
}

#[tauri::command]
fn recent_runs(state: State<AppState>) -> CmdResult<Vec<RunRow>> {
    state.store.lock().unwrap().recent_runs(20).map_err(err)
}

#[tauri::command]
fn stop_task(state: State<AppState>) {
    state.stop.store(true, Ordering::Relaxed);
}

#[tauri::command]
fn confirm_response(state: State<AppState>, id: u64, allow: bool) {
    if let Some(tx) = state.confirms.lock().unwrap().remove(&id) {
        let _ = tx.send(allow);
    }
}

#[tauri::command]
fn start_task(app: AppHandle, task: String) -> CmdResult<()> {
    begin_task(&app, task)
}

fn begin_task(app: &AppHandle, task: String) -> CmdResult<()> {
    let app = app.clone();
    let state = app.state::<AppState>();
    let task = task.trim().to_string();
    if task.is_empty() {
        return Err("type a task first".into());
    }
    if state.running.swap(true, Ordering::SeqCst) {
        return Err("a task is already running".into());
    }
    // The microphone closes while a task runs: an always-listening myDive must not hear the run.
    state.ears.cancel();
    // One run on the desktop at a time, also against the CLI and the MCP server.
    let desktop = match RunLock::take() {
        Ok(Some(lock)) => lock,
        refused => {
            state.running.store(false, Ordering::SeqCst);
            listen_always(&app);
            return Err(match refused {
                Err(e) => format!("cannot check for other myDive runs: {e}"),
                _ => mydive_core::run_lock::BUSY.into(),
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
            return Err(e.to_string());
        }
    };
    state.stop.store(false, Ordering::SeqCst);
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
        let result = (|| -> anyhow::Result<RunResult> {
            let platform: Arc<dyn Platform> =
                Arc::new(MacPlatform::new().hiding(&settings.hidden_apps));
            let screen = Screen::new(platform.clone(), settings.max_edge)?
                .with_format(settings.image_format);
            let confirmer = Arc::new(HudConfirmer {
                app: app.clone(),
                confirms,
                next: AtomicU64::new(1),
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
            };
            let emitter = app.clone();
            let mut on_event = move |e: Event| {
                // Before actions run the HUD is only the orb, whatever the page asked for; the
                // page sizes it to its cloud or bubble otherwise (hud_size).
                if let Event::Step { actions, .. } = &e
                    && !actions.is_empty()
                {
                    place_hud(&emitter, HUD_ORB);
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
                message: format!("{e:#}"),
                ..Finished::default()
            },
        };
        drop(_desktop);
        state.running.store(false, Ordering::SeqCst);
        // The HUD stays, with how it ended in a bubble it sizes itself to.
        let _ = app.emit("agent-finished", finished);
        listen_always(&app);
    });
    Ok(())
}

#[derive(Clone, Default, Serialize)]
struct Finished {
    status: String,
    message: String,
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
            message: r.message.clone(),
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

/// The HUD sizes its window to what it shows (the orb, plus a cloud or bubble to its left): the
/// window is transparent but still takes the clicks over its whole area, so it must not be any
/// bigger. `focus` makes it the key window, for typing a task.
#[tauri::command]
fn hud_size(app: AppHandle, width: f64, height: f64, focus: bool) {
    let clamp = |v: f64, max: f64| {
        if v.is_finite() {
            v.clamp(HUD_ORB.0, max)
        } else {
            HUD_ORB.0
        }
    };
    place_hud(&app, (clamp(width, HUD_MAX.0), clamp(height, HUD_MAX.1)));
    if focus && let Some(hud) = app.get_webview_window("hud") {
        let _ = hud.set_focus();
    }
}

/// The HUD's sizes in points: the orb alone, and the most a cloud or bubble may take. Only the
/// orb while actions run: a click the model aims at the screen behind a wide HUD would land on it.
const HUD_ORB: (f64, f64) = (88.0, 88.0);
const HUD_MAX: (f64, f64) = (480.0, 520.0);
/// Lets the window shrink before the first action of a batch runs.
const HUD_SHRINK_SETTLE: Duration = Duration::from_millis(120);

/// Sizes the HUD and keeps its bottom-right corner (where the orb sits) in place.
fn place_hud(app: &AppHandle, (w, h): (f64, f64)) {
    let Some(hud) = app.get_webview_window("hud") else {
        return;
    };
    let Ok(Some(monitor)) = hud.primary_monitor() else {
        return;
    };
    let scale = monitor.scale_factor();
    let m = monitor.size();
    let (pw, ph) = ((w * scale) as i32, (h * scale) as i32);
    let margin = (24.0 * scale) as i32;
    let x = m.width as i32 - pw - margin;
    let y = m.height as i32 - ph - margin * 3;
    let _ = hud.set_size(LogicalSize::new(w, h));
    let _ = hud.set_position(PhysicalPosition::new(x.max(0), y.max(0)));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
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
                        let _ = app.emit(
                            "agent-event",
                            Event::Note {
                                text: "kill switch: stopping".into(),
                            },
                        );
                    }
                })
                .build(),
        )
        .setup(move |app| {
            let data_dir = app.path().app_data_dir()?;
            let store = Store::open(&data_dir.join("mydive.db"))?;
            app.manage(AppState {
                store: Mutex::new(store),
                data_dir,
                stop: Arc::new(AtomicBool::new(false)),
                running: AtomicBool::new(false),
                confirms: Arc::new(Mutex::new(HashMap::new())),
                ears: Arc::new(voice::Ears::default()),
                hold_key: Mutex::new(voice::HoldKey::default()),
            });
            app.global_shortcut().register(kill)?;

            let handle = app.handle();
            let settings =
                MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
            let quit = MenuItem::with_id(app, "quit", "Quit myDive", true, Some("CmdOrCtrl+Q"))?;
            let menu = Menu::with_items(
                app,
                &[&settings, &PredefinedMenuItem::separator(app)?, &quit],
            )?;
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

            place_hud(handle, HUD_ORB);
            if let Some(hud) = app.get_webview_window("hud") {
                hud.show()?;
            }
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
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
            {
                api.prevent_close();
                let _ = window.hide();
            }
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
            stop_task,
            confirm_response,
            show_settings,
            hud_size,
            voice_hold,
            voice_cancel,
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
