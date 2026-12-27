//! The system the app runs on, under the same names on each: what comes from its platform crate,
//! and the few things that differ here. The rest of the app never asks which system it is on.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use tauri::WebviewWindow;
use tauri_plugin_global_shortcut::Modifiers;

#[cfg(target_os = "macos")]
pub use mydive_macos::{
    DialogConfirmer, KeepAwake, MacPlatform as Desktop, OptionKey, ancestors, apps_in,
    audio_inputs, center_window_at, cursor_in_window, drag_window, exe_of, float_everywhere,
    give_keys_to_front_app, left_mouse_down, orb_place, permissions, place_window, point_in_window,
    preferred_language, request_screen_capture, watch_right_option,
};
#[cfg(windows)]
pub use mydive_windows::{
    DialogConfirmer, WindowsPlatform as Desktop, ancestors, apps_in, center_window_at,
    cursor_in_window, drag_window, exe_of, float_everywhere, give_keys_to_front_app,
    left_mouse_down, orb_place, permissions, place_window, point_in_window, preferred_language,
    shown_in, tell,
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

/// How the path of any copy of the app ends: Claude's relay is the app's own program.
#[cfg(target_os = "macos")]
pub const APP_EXE: &str = "/myDive.app/Contents/MacOS/mydive-app";
#[cfg(windows)]
pub const APP_EXE: &str = "\\mydive-app.exe";

/// The programs whose windows a process is shown in, when its parents do not tell: on the Mac
/// they always do.
#[cfg(target_os = "macos")]
pub fn shown_in(_: Pid) -> Vec<String> {
    Vec::new()
}

/// Whether two paths, as the kernel gives them, are the same program.
pub fn same_program(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// What a program is allowed by: its path, or on Windows the part of it that its updates keep.
pub fn allowed_as(path: &str) -> String {
    #[cfg(target_os = "macos")]
    return path.to_string();
    #[cfg(windows)]
    {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        mydive_windows::lasting_path(path, &drive)
    }
}

/// Where Claude's relay finds the app: a socket next to the settings database on the Mac, a named
/// pipe on Windows.
pub fn socket_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    return mydive_store::app_db_path().map(|db| db.with_file_name("mcp.sock"));
    #[cfg(windows)]
    return mydive_windows::pipe_name().ok().map(PathBuf::from);
}

/// Whether this program is the installed app, and not a build of a developer that runs outside a
/// bundle. Windows has no bundles: it always is.
pub fn is_the_app(me: &str) -> bool {
    cfg!(windows) || me.contains(".app/")
}

/// Opens the app that `me` is a program of, behind the others.
pub fn open_app(me: &str) -> Option<()> {
    #[cfg(target_os = "macos")]
    {
        let bundle = &me[..me.find(".app/")? + 4];
        std::process::Command::new("/usr/bin/open")
            .args(["-g", bundle])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .status()
            .ok()?;
        Some(())
    }
    #[cfg(windows)]
    return mydive_windows::start_with_explorer(me).ok();
}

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

    pub struct KeepAwake;

    impl KeepAwake {
        pub fn new() -> Option<Self> {
            None
        }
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
