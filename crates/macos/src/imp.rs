//! [`MacPlatform`]: what the executor asks of the desktop, each answer from the module about it.

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::{Result, anyhow, ensure};
use image::RgbaImage;
use mydive_core::Os;
use mydive_core::action::Button;
use mydive_core::platform::{Display, Platform, TypingTarget, UiTarget, WindowSig};
use mydive_core::ui::{MenuItem, OtherWindow, UiView};
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};

mod apps;
mod ax;
mod clipboard;
mod desktops;
mod dialog;
mod elements;
mod events;
mod inputs;
mod kept_out;
mod keyboard;
mod mouse;
mod option_key;
mod overlay;
mod permissions;
mod power;
mod processes;
mod screen;
mod settings_panes;
mod system;
mod window_list;

pub use apps::{give_keys_to_front_app, run_main_loop_until};
pub use dialog::DialogConfirmer;
pub use inputs::{Input, audio_inputs};
pub use mouse::left_mouse_down;
pub use option_key::{OptionKey, right_option, watch_right_option};
pub use overlay::{
    center_window_at, cursor_in_window, drag_window, float_everywhere, orb_place, place_window,
    point_in_window,
};
pub use permissions::{Permissions, permissions, request_screen_capture};
pub use power::KeepAwake;
pub use processes::{ancestors, apps_in, exe_of};
pub use system::{os_major, preferred_language};

use kept_out::KeptOut;

#[derive(Default)]
pub struct MacPlatform {
    kept_out: KeptOut,
    /// The controls of the last ui_view, by number.
    controls: Mutex<HashMap<u32, ax::Held>>,
}

impl MacPlatform {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep these apps out of every screenshot, as well as the apps running myDive: "1Password",
    /// "Messages.app" or a path to the .app.
    pub fn hiding(mut self, apps: &[String]) -> Self {
        self.kept_out.hide(apps);
        self
    }

    /// The apps running myDive, plus `extra`: the apps behind a client of the myDive app's MCP
    /// socket (their chat or shell must stay out of the screenshots and out of reach, as when
    /// they start the server themselves).
    pub fn with_hosts(self, extra: &[String]) -> Self {
        self.kept_out.add_hosts(extra);
        self
    }

    /// The app whose controls and menus the model works with: the active app, the one whose menu
    /// bar is shown (Freeform's welcome window is not a normal window, so the front window was
    /// TextEdit's behind it); the front window's app when the active one stays out of view.
    fn ui_app(&self) -> Option<(i32, Option<String>)> {
        if let Some(app) = apps::frontmost_application() {
            let pid = app.processIdentifier();
            let path = apps::app_path_of_pid(pid);
            if !self.kept_out.covers(pid, path.as_deref()) {
                return Some((pid, path));
            }
        }
        window_list::front_window_owner()
    }

    fn ui_pid(&self) -> Result<i32> {
        let (pid, _) = self.ui_app().ok_or_else(|| anyhow!("no app is in front"))?;
        Ok(pid)
    }

    /// Runs `act` on control `id` of the last view.
    fn on_control(&self, id: u32, act: impl Fn(&ax::Held) -> Result<String>) -> Result<String> {
        let held = self.controls.lock().unwrap();
        let h = held.get(&id).ok_or_else(|| {
            anyhow!("e{id} is not in the latest controls list: take a screenshot first")
        })?;
        act(h)
    }
}

/// How long a script may keep Blender busy before pasting the next one gives up.
const BUSY_S: f32 = 30.0;

impl Platform for MacPlatform {
    fn os(&self) -> &'static Os {
        &crate::MACOS
    }

    fn screen_size(&self) -> Result<(f64, f64)> {
        screen::size()
    }

    fn displays(&self) -> Vec<Display> {
        screen::displays()
    }

    fn capture(&self) -> Result<RgbaImage> {
        screen::capture(&self.kept_out)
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

    fn pastes_scripts(&self) -> bool {
        true
    }

    fn paste_script(&self, text: &str) -> Result<bool> {
        // A script still running keeps Blender from taking the keys: it would read the clipboard
        // once it holds the user's own content again.
        let app = apps::frontmost_application().map(|a| a.processIdentifier());
        let ready = || app.is_some_and(|pid| elements::answers(pid, BUSY_S));
        ensure!(ready(), "the app is busy: wait, then type the script again");
        let paste = || keyboard::combo(&["command".to_string(), "v".to_string()]);
        clipboard::paste(text, paste, ready)?;
        Ok(true)
    }

    fn open_app(&self, name: &str) -> Result<()> {
        apps::open(name)
    }

    fn open_settings(&self, pane: &str) -> Result<()> {
        settings_panes::open(pane)
    }

    fn app_path(&self, name: &str) -> Option<String> {
        apps::find(name)
    }

    fn front_app(&self) -> Option<String> {
        window_list::front_window_owner().and_then(|(_, path)| path)
    }

    fn active_app(&self) -> Option<String> {
        apps::path_of(&*apps::frontmost_application()?)
    }

    fn keyboard_panel(&self) -> Option<String> {
        window_list::keyboard_panel()
    }

    fn locked(&self) -> bool {
        power::locked()
    }

    fn host_apps(&self) -> Vec<String> {
        self.kept_out.hosts().to_vec()
    }

    fn app_at(&self, x: f64, y: f64) -> Option<String> {
        elements::app_at(x, y)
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

    fn scroll_position(&self, x: f64, y: f64, horizontal: bool) -> Option<f64> {
        elements::scroll_position(x, y, horizontal)
    }

    fn default_button(&self) -> Option<UiTarget> {
        elements::default_button()
    }

    fn selection_opens(&self) -> Vec<String> {
        elements::selection_opens()
    }

    fn window_signature(&self) -> Option<WindowSig> {
        elements::window_signature()
    }

    fn typing_target(&self) -> TypingTarget {
        elements::typing_target()
    }

    fn focused_text(&self) -> Option<(String, (usize, usize))> {
        elements::focused_text()
    }

    fn names_beside(&self) -> Vec<String> {
        elements::names_beside().unwrap_or_default()
    }

    fn clipboard_change_count(&self) -> Option<i64> {
        clipboard::change_count()
    }

    fn clipboard_text(&self) -> std::result::Result<String, Vec<String>> {
        clipboard::text()
    }

    fn ui_view(&self) -> Option<UiView> {
        let mut held = self.controls.lock().unwrap();
        held.clear();
        let (pid, path) = self.ui_app()?;
        // Its controls would show what its windows do: the screenshot leaves those out.
        if self.kept_out.covers(pid, path.as_deref()) {
            return None;
        }
        let name = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .and_then(|a| apps::name_of(&a))
            .unwrap_or_else(|| "the front app".into());
        let (view, controls) = ax::read_view(pid, &name)?;
        *held = controls;
        Some(view)
    }

    fn windows_elsewhere(&self) -> Vec<OtherWindow> {
        desktops::windows_elsewhere(&|pid| {
            let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
            if app.activationPolicy() != NSApplicationActivationPolicy::Regular
                || self.kept_out.covers(pid, apps::path_of(&app).as_deref())
            {
                return None;
            }
            apps::name_of(&app)
        })
    }

    fn ui_target(&self, id: u32) -> Option<UiTarget> {
        let held = self.controls.lock().unwrap();
        let h = held.get(&id)?;
        Some(UiTarget {
            app: apps::app_path_of_pid(h.pid),
            center: h.center,
            role: h.role.clone(),
            label: h.label.clone(),
            question: None,
        })
    }

    fn ui_press(&self, id: u32) -> Result<String> {
        self.on_control(id, |h| ax::press(h, id))
    }

    fn ui_set_value(&self, id: u32, text: &str) -> Result<String> {
        self.on_control(id, |h| ax::set_value(h, id, text))
    }

    fn ui_menu_item(&self, path: &[String]) -> Result<MenuItem> {
        ax::menu_item(self.ui_pid()?, path)
    }

    fn ui_press_menu(&self, path: &[String]) -> Result<String> {
        ax::press_menu(self.ui_pid()?, path)
    }
}
