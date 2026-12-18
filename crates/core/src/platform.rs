//! What the core needs from the operating system. One implementation per OS
//! (`mydive-macos`; Windows and Linux later). Coordinates here are *logical* points of the main
//! display (what the OS clicks in), never model space: [`crate::screen::Screen`] converts.

use anyhow::Result;
use image::RgbaImage;

use crate::action::Button;

/// Identifies the focused window: changes when an action opens or closes a window, a dialog or a
/// sheet such as Save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowSig {
    pub pid: i32,
    pub title: String,
    pub sheets: u32,
}

pub trait Platform: Send + Sync {
    /// Size of the main display in logical points.
    fn screen_size(&self) -> Result<(f64, f64)>;
    /// The main display at its physical resolution (Retina: twice the logical size).
    fn capture(&self) -> Result<RgbaImage>;

    fn mouse_position(&self) -> Result<(f64, f64)>;
    fn mouse_move(&self, x: f64, y: f64) -> Result<()>;
    /// Click `count` times at the current position, with `hold` modifiers (canonical key names).
    fn click(&self, button: Button, count: u8, hold: &[String]) -> Result<()>;
    fn drag(&self, from: (f64, f64), to: (f64, f64), hold: &[String]) -> Result<()>;
    /// Scroll by whole lines; positive `dy` scrolls up, positive `dx` scrolls right.
    fn scroll(&self, dx: i32, dy: i32) -> Result<()>;

    /// Press a combo of canonical key names (see [`crate::keys`]) with every modifier set on
    /// every event.
    fn key_combo(&self, keys: &[String]) -> Result<()>;
    fn key_hold(&self, keys: &[String], secs: f64) -> Result<()>;
    /// Type text independently of the keyboard layout and without using the clipboard.
    fn type_text(&self, text: &str) -> Result<()>;

    /// Launch or activate an app by name; returns at once.
    fn open_app(&self, name: &str) -> Result<()>;
    /// The bundle (or executable) path an app name resolves to, when it can be told.
    fn app_path(&self, name: &str) -> Option<String>;
    /// Path of the app owning the frontmost normal window. Panels such as Spotlight are skipped.
    fn front_app(&self) -> Option<String>;
    /// Path of the app that would get a click at this logical point: the frontmost app for its
    /// menu bar, and for a Dock (launcher) icon the app the icon opens, since a click launches it
    /// and a file dropped on it opens there. `None` when the platform cannot tell.
    fn app_at(&self, _x: f64, _y: f64) -> Option<String> {
        None
    }
    /// The focused text field's value and its selected range (start, length, in UTF-16 units),
    /// when there is one and the platform can tell.
    fn focused_text(&self) -> Option<(String, (usize, usize))> {
        None
    }
    /// The apps mydive is running inside (terminal, IDE, the mydive app): keystrokes there are
    /// refused, a stray Return would run a command or send a message.
    fn host_apps(&self) -> Vec<String>;
    fn window_signature(&self) -> Option<WindowSig>;

    /// Changes every time something is copied; `None` when the platform cannot tell.
    fn clipboard_change_count(&self) -> Option<i64>;
    /// Text on the clipboard, or `Err(kinds)` naming the non-text data it holds.
    fn clipboard_text(&self) -> std::result::Result<String, Vec<String>>;
}

/// Last path component of an app path, lowercase: "/Applications/Safari.app" -> "safari.app".
/// Safari launches from a Cryptex path but its windows report /Applications/Safari.app, so apps
/// are compared by bundle name.
pub fn bundle_name(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_lowercase()
}
