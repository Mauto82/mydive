//! mydive app: the HUD (an orb always on screen, bottom right) takes a task, typed or spoken, and
//! shows the run; a settings window opens from the menu bar icon or the Dock; a global kill switch
//! (Cmd+Shift+Escape, on Windows Ctrl+Alt+Escape) stops a run.
//!
//! One file per area, each with its own part of the state (AppState): tasks.rs a run, talk.rs the
//! voice (how listening and speaking work is in voice/), aloud.rs what is read aloud, questions.rs what the orb asks, hud.rs the orb's
//! window, guide.rs guide mode's ring, settings.rs, keys.rs, profiles.rs and drivers.rs the
//! settings window, tray.rs the menu bar, socket.rs, relay.rs and wire.rs Claude, system.rs what
//! macOS and Windows do each in its way. This file puts them together.

use std::path::PathBuf;
use std::sync::Mutex;

use mydive_core::Notice;
use mydive_store::{Settings, Store};
use tauri::{App, AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};

mod aloud;
mod drivers;
mod guide;
mod hud;
mod keys;
mod language;
mod notices;
#[cfg(test)]
mod pages;
mod profiles;
mod questions;
mod relay;
mod settings;
mod socket;
mod system;
mod talk;
mod tasks;
mod tray;
mod voice;
mod wire;

pub use relay::serve_mcp;

/// What went wrong goes to the pages as a notice: they say it in the user's language.
type CmdResult<T> = Result<T, Notice>;

fn err(e: impl Into<anyhow::Error>) -> Notice {
    Notice::of(&e.into())
}

/// Each area keeps its own state, with private fields: the others go through its functions.
struct AppState {
    store: Mutex<Store>,
    data_dir: PathBuf,
    /// myDive had never been opened by this user.
    first_time: bool,
    tasks: tasks::Tasks,
    talk: talk::Talk,
    questions: questions::Questions,
    hud: hud::Hud,
    /// Programs using the Mac through the app's MCP socket (socket.rs).
    clients: socket::Clients,
}

impl AppState {
    fn settings(&self) -> anyhow::Result<Settings> {
        self.store.lock().unwrap().settings()
    }

    fn settings_or_default(&self) -> Settings {
        self.settings().unwrap_or_default()
    }
}

fn kill_switch() -> Shortcut {
    Shortcut::new(Some(system::KILL_KEYS), Code::Escape)
}

/// Stops everything, whoever acts: the run, Claude's actions through the socket (which then wait
/// for the user) and the voice.
fn kill(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.tasks.stop();
    state.clients.interrupt();
    // What is being heard, and a spoken command not started yet (tasks::begin would clear the
    // stop).
    talk::silence(app);
    // Always mode listens again, from scratch (not while a run goes on).
    talk::listen_always(app);
    // A question that is up is answered no: the run stops either way.
    state.questions.no_to_all();
    let _ = app.emit("kill-switch", ());
}

/// Before any window is made (a plugin's setup runs then, the app's own after them): on Windows
/// a page is already asking for the settings while the next window is being made.
fn prepare(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    if !system::only_one_app(app)? {
        std::process::exit(0);
    }
    let data_dir = app.path().app_data_dir()?;
    let db = data_dir.join("mydive.db");
    let first_time = !db.exists();
    let store = Store::open(&db)?;
    let hud_at = store.hud_position().ok().flatten().unwrap_or_default();
    app.manage(AppState {
        store: Mutex::new(store),
        data_dir,
        first_time,
        tasks: tasks::Tasks::default(),
        talk: talk::Talk::default(),
        questions: questions::Questions::default(),
        hud: hud::Hud::new(hud_at),
        clients: socket::Clients::default(),
    });
    Ok(())
}

fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let registered = app.global_shortcut().register(kill_switch());
    // Without its emergency stop myDive does not run: on Windows any program can hold the keys.
    #[cfg(windows)]
    if registered.is_err() {
        let language = app.state::<AppState>().settings_or_default().language;
        system::tell(&language::say(&notices::KEYS_TAKEN, language));
        std::process::exit(1);
    }
    registered?;
    let handle = app.handle();
    socket::listen(handle.clone());
    tray::show(app)?;
    guide::prepare(handle);
    hud::open(handle)?;
    // Settings show up by themselves only while a permission is missing, or the first time on
    // Windows, which has no permission to ask for.
    let p = system::permissions();
    let first_time = cfg!(windows) && app.state::<AppState>().first_time;
    if first_time || !(p.screen_recording && p.accessibility) {
        settings::open(handle);
    }
    let keys = handle.clone();
    system::watch_right_option(move |key| talk::on_right_option(&keys, key));
    talk::listen_always(handle);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(
            tauri::plugin::Builder::<_, ()>::new("prepare")
                .setup(|app, _| prepare(app))
                .build(),
        )
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    if shortcut == &talk::escape() {
                        talk::escaped(app);
                    }
                    if shortcut == &kill_switch() {
                        kill(app);
                    }
                })
                .build(),
        )
        .setup(setup)
        // Closing the settings window hides it: myDive lives on in the HUD and the menu bar.
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                api.prevent_close();
                let _ = window.hide();
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            settings::get_settings,
            settings::save_settings,
            settings::permissions,
            settings::request_screen_capture,
            settings::open_privacy,
            settings::data_location,
            settings::recent_runs,
            settings::show_settings,
            keys::key_status,
            keys::set_api_key,
            keys::delete_api_key,
            keys::list_clients,
            keys::forget_client,
            tasks::start_task,
            tasks::stop_task,
            tasks::set_guide_mode,
            tasks::guide_next,
            questions::confirm_response,
            questions::choice_response,
            hud::hud_shows,
            hud::hud_drag,
            hud::hud_side,
            talk::voice_hold,
            talk::voice_cancel,
            talk::voice_drop,
            talk::voice_hush,
            talk::list_mics,
            talk::mic_test_start,
            talk::mic_test_stop,
            language::ui_language,
            profiles::list_profiles,
            profiles::read_profile,
            profiles::save_profile,
            profiles::delete_profile,
            profiles::import_profile,
            profiles::export_profile,
            drivers::detect_drivers,
            drivers::connect_claude,
        ])
        .build(tauri::generate_context!())
        .expect("error while building myDive")
        .run(|_app, _event| {
            // A click on the Dock icon opens the settings.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                settings::open(_app);
            }
        });
}
