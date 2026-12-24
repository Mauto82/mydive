//! The settings window: what it reads and saves, the permissions it asks for, the last runs.

use mydive_core::Notice;
use mydive_store::{KeyStore, RunRow, Settings};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::language::ui_lang;
use crate::tray::Tray;
use crate::{AppState, CmdResult, err, talk};

#[tauri::command]
pub fn get_settings(state: State<AppState>) -> CmdResult<Settings> {
    state.settings().map_err(err)
}

#[tauri::command]
pub fn save_settings(app: AppHandle, state: State<AppState>, settings: Settings) -> CmdResult<()> {
    let before = {
        let store = state.store.lock().unwrap();
        let before = store.settings().unwrap_or_default();
        store.save_settings(&settings).map_err(err)?;
        before
    };
    talk::settings_changed(&app, &before, &settings);
    let _ = app.emit("settings-saved", &settings);
    if let Some(tray) = app.try_state::<Tray>() {
        tray.speak(ui_lang(settings.language));
    }
    Ok(())
}

#[derive(Serialize)]
pub struct Permissions {
    accessibility: bool,
    screen_recording: bool,
}

#[tauri::command]
pub fn permissions() -> Permissions {
    let p = mydive_macos::permissions();
    Permissions {
        accessibility: p.accessibility,
        screen_recording: p.screen_recording,
    }
}

#[tauri::command]
pub fn request_screen_capture() -> bool {
    mydive_macos::request_screen_capture()
}

/// Opens the Privacy & Security pane where the user grants a permission.
#[tauri::command]
pub fn open_privacy(pane: String) -> CmdResult<()> {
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
pub fn data_location(settings: Settings) -> Notice {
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

#[tauri::command]
pub fn recent_runs(state: State<AppState>) -> CmdResult<Vec<RunRow>> {
    state.store.lock().unwrap().recent_runs(20).map_err(err)
}

/// Brings the window up. Closing it only hides it (lib.rs).
pub fn open(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
}

#[tauri::command]
pub fn show_settings(app: AppHandle) {
    open(&app);
}

#[cfg(test)]
mod tests {
    use mydive_store::ProviderKind;

    use super::*;

    #[test]
    fn where_screenshots_go_is_said_before_there_is_a_key() {
        let code = |s: Settings| data_location(s).code;
        let router = Settings {
            provider: ProviderKind::Openrouter,
            openrouter_eu: true,
            ..Settings::default()
        };
        assert_eq!(code(router), Some("at_openrouter_eu"));
        assert_eq!(code(Settings::default()), Some("at_ollama_cloud"));
    }

    #[test]
    fn only_known_panes_open() {
        let refused = open_privacy("x?Privacy_AllFiles".into());
        assert!(refused.is_err());
    }
}
