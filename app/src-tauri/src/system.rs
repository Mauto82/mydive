//! The system the app runs on, under the same names on each: what comes from its platform crate,
//! and the few things that differ here. The rest of the app never asks which system it is on.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use tauri::WebviewWindow;
use tauri_plugin_global_shortcut::Modifiers;

#[cfg(target_os = "macos")]
pub use mydive_macos::{
    DialogConfirmer, MacPlatform as Desktop, OptionKey, ancestors, apps_in, audio_inputs,
    center_window_at, cursor_in_window, drag_window, exe_of, float_everywhere,
    give_keys_to_front_app, left_mouse_down, orb_place, permissions, place_window, point_in_window,
    preferred_language, request_screen_capture, watch_right_option,
};
#[cfg(windows)]
pub use mydive_windows::{
    DialogConfirmer, WindowsPlatform as Desktop, ancestors, apps_in, center_window_at,
    cursor_in_window, drag_window, exe_of, float_everywhere, give_keys_to_front_app,
    left_mouse_down, orb_place, permissions, place_window, point_in_window, preferred_language,
};
#[cfg(windows)]
pub use not_yet::*;

/// A process, as the platform crate counts them.
#[cfg(target_os = "macos")]
pub type Pid = i32;
#[cfg(windows)]
pub type Pid = u32;

/// Held with Escape, the kill switch: ⌘⇧⎋ on the Mac. On Windows Ctrl+Alt+Esc, since
/// Ctrl+Shift+Esc is the Task Manager's.
#[cfg(target_os = "macos")]
pub const KILL_KEYS: Modifiers = Modifiers::SUPER.union(Modifiers::SHIFT);
#[cfg(windows)]
pub const KILL_KEYS: Modifiers = Modifiers::CONTROL.union(Modifiers::ALT);

/// The system's own handle of a window, for the functions above.
pub fn handle(window: &WebviewWindow) -> Option<*mut c_void> {
    #[cfg(target_os = "macos")]
    return window.ns_window().ok();
    #[cfg(windows)]
    return window.hwnd().ok().map(|h| h.0);
}

/// Whether clicks go through a window to what is behind it.
pub fn let_clicks_through(window: &WebviewWindow, through: bool) {
    #[cfg(target_os = "macos")]
    let _ = window.set_ignore_cursor_events(through);
    // Tauri's call writes all of the window's styles anew, and the orb's would be on the taskbar.
    #[cfg(windows)]
    if let Some(w) = handle(window) {
        mydive_windows::let_clicks_through(w, through);
    }
}

/// Whether no other myDive runs for this user: that one shows its settings instead. The Mac opens
/// an app once by itself.
#[cfg(windows)]
pub fn only_one_app(app: &tauri::AppHandle) -> anyhow::Result<bool> {
    let app = app.clone();
    mydive_windows::only_one(&app.config().identifier.clone(), move || {
        crate::settings::open(&app)
    })
}

pub fn home() -> Option<PathBuf> {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(home).map(PathBuf::from)
}

/// Shows a file in Finder or File Explorer.
pub fn reveal(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .status();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer reads its command line itself, and wants the quotes there.
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn();
    }
}

/// What the app has on the Mac and not yet on Windows: the voice, and permissions to ask for,
/// which Windows has none of.
#[cfg(windows)]
mod not_yet {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[allow(dead_code)]
    pub enum OptionKey {
        Down,
        Up,
        Other,
    }

    pub fn watch_right_option(_: impl Fn(OptionKey) + 'static) {}

    pub struct Input {
        pub uid: String,
        pub name: String,
        pub default: bool,
    }

    pub fn audio_inputs() -> Vec<Input> {
        Vec::new()
    }

    pub fn request_screen_capture() -> bool {
        true
    }
}
