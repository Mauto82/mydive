//! [`WindowsPlatform`]: what the executor asks of the desktop, each answer from the module about
//! it. Coordinates are physical pixels: the process declares itself aware of every display's
//! scale, so Windows neither moves nor stretches anything for it.

use anyhow::{Result, anyhow};
use image::RgbaImage;
use mydive_core::Os;
use mydive_core::action::Button;
use mydive_core::platform::{Display, Platform, UiTarget, WindowSig, bundle_name};
use mydive_core::ui::{MenuItem, OtherWindow, UiView};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

mod apps;
mod clipboard;
mod controls;
mod dialog;
mod elements;
mod kept_out;
mod keyboard;
mod menus;
mod mouse;
mod overlay;
mod own_windows;
mod permissions;
mod pipe;
mod processes;
mod screen;
mod shell_items;
mod system;
mod uia;
mod window_list;

pub use dialog::DialogConfirmer;
pub use overlay::{
    center_window_at, cursor_in_window, drag_window, float_everywhere, give_keys_to_front_app,
    left_mouse_down, let_clicks_through, orb_place, place_window, point_in_window,
};
pub use permissions::{Permissions, permissions};
pub use pipe::{PipeAccess, pipe_client, pipe_is_mine, pipe_name, pipe_server};
pub use processes::{ancestors, apps_in, exe_of, shown_in};
pub use system::{only_one, preferred_language, start_with_explorer, tell};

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

    /// Also treat these programs as running myDive: those behind a client of the app.
    pub fn with_hosts(self, extra: &[String]) -> Self {
        self.kept_out.add_hosts(extra);
        self
    }
}

fn front_window() -> Result<windows::Win32::Foundation::HWND> {
    window_list::front_window().ok_or_else(|| anyhow!("no window is in front"))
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
        keyboard::combo(keys)?;
        let has = |k: &str| keys.iter().any(|x| x == k);
        if has("option") && has("tab") {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if let Some(front) = window_list::foreground() {
                elements::focus_inside(front);
            }
        }
        Ok(())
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

    fn opens_at(&self, x: f64, y: f64) -> Option<String> {
        elements::opens_at(x, y)
    }

    fn menu_item_at(&self, x: f64, y: f64) -> bool {
        elements::menu_item_at(x, y)
    }

    fn button_at(&self, x: f64, y: f64) -> Option<UiTarget> {
        elements::button_at(x, y)
    }

    fn default_button(&self) -> Option<UiTarget> {
        elements::default_button()
    }

    fn key_button(&self, keys: &[String]) -> Option<UiTarget> {
        elements::key_button(keys)
    }

    fn return_runs(&self) -> Option<String> {
        elements::return_runs()
    }

    fn selection_opens(&self) -> Vec<String> {
        shell_items::selection_opens()
    }

    fn focused_text(&self) -> Option<(String, (usize, usize))> {
        elements::focused_text()
    }

    fn names_beside(&self) -> Vec<String> {
        shell_items::names_beside().unwrap_or_default()
    }

    fn hidden_extension(&self) -> Option<String> {
        shell_items::hidden_extension()
    }

    fn scroll_position(&self, x: f64, y: f64, horizontal: bool) -> Option<f64> {
        elements::scroll_position(x, y, horizontal)
    }

    fn ui_view(&self) -> Option<UiView> {
        let front = window_list::front_window()?;
        let app = window_list::app_of(front).filter(|a| !self.kept_out.covers(a))?;
        controls::view(front, self.os().apps.name(&app).to_string())
    }

    fn windows_elsewhere(&self) -> Vec<OtherWindow> {
        let named = |(h, place)| {
            let app = window_list::app_of(h).filter(|a| !self.kept_out.covers(a))?;
            let title = window_list::title(h);
            // The frame around a packaged app keeps only its title while it is minimised.
            let framed = bundle_name(&app) == "applicationframehost.exe";
            Some(OtherWindow {
                app: if framed {
                    title.clone()
                } else {
                    self.os().apps.name(&bundle_name(&app)).to_string()
                },
                title,
                place,
            })
        };
        let all = window_list::elsewhere();
        all.into_iter().filter_map(named).collect()
    }

    fn ui_target(&self, id: u32) -> Option<UiTarget> {
        controls::target(id)
    }

    fn ui_press(&self, id: u32) -> Result<String> {
        controls::press(id)
    }

    fn ui_set_value(&self, id: u32, text: &str) -> Result<String> {
        controls::set_value(id, text)
    }

    fn ui_menu_item(&self, path: &[String]) -> Result<MenuItem> {
        menus::item(front_window()?, path)
    }

    fn ui_press_menu(&self, path: &[String]) -> Result<String> {
        menus::choose(front_window()?, path)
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
