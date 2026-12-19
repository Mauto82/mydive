//! mydive app: a window to type a task and change settings, a HUD while the agent works, and a
//! global kill switch (Cmd+Shift+Escape). The agent runs on its own thread; progress reaches the
//! windows as `agent-event`, the end as `agent-finished`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mydive_core::executor::{ConfirmMode, Confirmer, Executor, ExecutorOptions, TakeoverMode};
use mydive_core::{Event, Platform, RunOptions, RunResult, Screen, run_task};
use mydive_macos::MacPlatform;
use mydive_store::{Confirm, KeyStore, Keychain, ProviderKind, RunRow, Settings, Store};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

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
}

/// Asks in the HUD: emits `confirm-request` and waits for `confirm_response` (60 s, then no).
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
        let answer = rx.recv_timeout(Duration::from_secs(60)).unwrap_or(false);
        self.confirms.lock().unwrap().remove(&id);
        answer
    }
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> CmdResult<Settings> {
    state.store.lock().unwrap().settings().map_err(err)
}

#[tauri::command]
fn save_settings(state: State<AppState>, settings: Settings) -> CmdResult<()> {
    state
        .store
        .lock()
        .unwrap()
        .save_settings(&settings)
        .map_err(err)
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
fn start_task(app: AppHandle, state: State<AppState>, task: String) -> CmdResult<()> {
    let task = task.trim().to_string();
    if task.is_empty() {
        return Err("type a task first".into());
    }
    if state.running.swap(true, Ordering::SeqCst) {
        return Err("a task is already running".into());
    }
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
        state.running.store(false, Ordering::SeqCst);
        let _ = app.emit("agent-finished", finished);
        hide_hud(&app);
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

/// While the agent works the main window steps aside (it would cover the screen the model
/// sees) and a small HUD stays on top in the bottom-right corner.
fn show_hud(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
    if let Some(hud) = app.get_webview_window("hud") {
        if let (Ok(Some(monitor)), Ok(size)) = (hud.primary_monitor(), hud.outer_size()) {
            let m = monitor.size();
            let margin = (24.0 * monitor.scale_factor()) as i32;
            let x = m.width as i32 - size.width as i32 - margin;
            let y = m.height as i32 - size.height as i32 - margin * 3;
            let _ = hud.set_position(PhysicalPosition::new(x.max(0), y.max(0)));
        }
        let _ = hud.show();
    }
}

fn hide_hud(app: &AppHandle) {
    if let Some(hud) = app.get_webview_window("hud") {
        let _ = hud.hide();
    }
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let kill = Shortcut::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::Escape);
    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if shortcut == &kill && event.state() == ShortcutState::Pressed {
                        app.state::<AppState>().stop.store(true, Ordering::Relaxed);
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
            });
            app.global_shortcut().register(kill)?;
            Ok(())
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running myDive");
}
