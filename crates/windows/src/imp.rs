//! [`WindowsPlatform`]: what the executor asks of the desktop, each answer from the module about
//! it. Coordinates are physical pixels: the process declares itself aware of every display's
//! scale, so Windows neither moves nor stretches anything for it.

use anyhow::Result;
use image::RgbaImage;
use mydive_core::Os;
use mydive_core::action::Button;
use mydive_core::platform::{Display, Platform, WindowSig};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

mod apps;
mod clipboard;
mod dialog;
mod kept_out;
mod keyboard;
mod mouse;
mod permissions;
mod processes;
mod screen;
mod window_list;

pub use dialog::DialogConfirmer;
pub use permissions::{Permissions, permissions};

use kept_out::KeptOut;

pub struct WindowsPlatform {
    kept_out: KeptOut,
}

impl Default for WindowsPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsPlatform {
    pub fn new() -> Self {
        // Fails when it was already set, by a manifest or by an earlier call: then it holds.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        Self {
            kept_out: KeptOut::default(),
        }
    }

    /// Keep these apps out of every screenshot, as well as the apps running myDive: "1Password",
    /// "Slack.exe" or a path.
    pub fn hiding(mut self, apps: &[String]) -> Self {
        self.kept_out.hide(apps);
        self
    }
}

/// Windows needs no run loop to know the active app: only waits.
pub fn run_main_loop_until(done: impl Fn() -> bool) {
    while !done() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

impl Platform for WindowsPlatform {
    fn os(&self) -> &'static Os {
        &crate::WINDOWS
    }

    fn screen_size(&self) -> Result<(f64, f64)> {
        screen::size()
    }

    fn displays(&self) -> Vec<Display> {
        screen::displays()
    }

    fn capture(&self) -> Result<RgbaImage> {
        let (width, height) = screen::size()?;
        self.capture_area(0.0, 0.0, width, height)
    }

    fn capture_area(&self, x: f64, y: f64, width: f64, height: f64) -> Result<RgbaImage> {
        screen::capture_area(&self.kept_out, x, y, width, height)
    }

    fn mouse_position(&self) -> Result<(f64, f64)> {
        mouse::position()
    }

    fn mouse_move(&self, x: f64, y: f64) -> Result<()> {
        mouse::move_to(x, y)
    }

    fn click(&self, button: Button, count: u8, hold: &[String]) -> Result<()> {
        mouse::click(button, count, hold)
    }

    fn drag(&self, from: (f64, f64), to: (f64, f64), hold: &[String]) -> Result<()> {
        mouse::drag(from, to, hold)
    }

    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        mouse::scroll(dx, dy)
    }

    fn key_combo(&self, keys: &[String]) -> Result<()> {
        keyboard::combo(keys)
    }

    fn key_hold(&self, keys: &[String], secs: f64) -> Result<()> {
        keyboard::hold(keys, secs)
    }

    fn type_text(&self, text: &str) -> Result<()> {
        keyboard::type_text(text)
    }

    fn open_app(&self, name: &str) -> Result<()> {
        apps::open(name)
    }

    fn open_settings(&self, pane: &str) -> Result<()> {
        apps::open_settings(pane)
    }

    fn app_path(&self, name: &str) -> Option<String> {
        apps::find(name).map(|a| a.exe)
    }

    fn front_app(&self) -> Option<String> {
        window_list::front_window().and_then(window_list::app_of)
    }

    fn active_app(&self) -> Option<String> {
        window_list::foreground().and_then(window_list::app_of)
    }

    fn host_apps(&self) -> Vec<String> {
        self.kept_out.hosts().to_vec()
    }

    fn app_at(&self, x: f64, y: f64) -> Option<String> {
        window_list::window_at(x, y).and_then(window_list::app_of)
    }

    fn window_signature(&self) -> Option<WindowSig> {
        window_list::signature()
    }

    fn clipboard_change_count(&self) -> Option<i64> {
        clipboard::change_count()
    }

    fn clipboard_text(&self) -> std::result::Result<String, Vec<String>> {
        clipboard::text()
    }
}
