//! The menu bar icon and its menu.

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{App, Manager, Wry};

use crate::language::{ui_lang, words};
use crate::{AppState, settings};

/// The menu's items, renamed when the language changes.
pub struct Tray {
    settings: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

impl Tray {
    pub fn speak(&self, lang: &str) {
        let words = words(lang);
        let _ = self.settings.set_text(&words["tray.settings"]);
        let _ = self.quit.set_text(&words["tray.quit"]);
    }
}

pub fn show(app: &App) -> tauri::Result<()> {
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
    let quit = MenuItem::with_id(app, "quit", "Quit myDive", true, Some("CmdOrCtrl+Q"))?;
    let menu = Menu::with_items(
        app,
        &[&settings, &PredefinedMenuItem::separator(app)?, &quit],
    )?;
    let tray = Tray { settings, quit };
    tray.speak(ui_lang(
        app.state::<AppState>().settings_or_default().language,
    ));
    app.manage(tray);
    TrayIconBuilder::with_id("mydive")
        .icon_templated(tauri::image::Image::from_bytes(include_bytes!(
            "../icons/tray@2x.png"
        ))?)
        .tooltip("myDive")
        .menu(&menu)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "settings" => settings::open(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}
