//! [`LinuxPlatform`]: what the executor asks of the desktop, each answer from the module about it.
//! The modules speak the X server's coordinates, whose origin is the corner of all the displays
//! together; the core's is the main display's.

use anyhow::{Result, anyhow, bail};
use image::RgbaImage;
use mydive_core::Os;
use mydive_core::action::{Action, Button};
use mydive_core::keys::parse_combo;
use mydive_core::platform::{
    Area, Display, Focus, Platform, Spot, TypingTarget, UiTarget, WindowSig,
};
use mydive_core::region::Rect;
use mydive_core::ui::{MenuItem, OtherWindow, UiView};

mod apps;
mod bus;
mod clipboard;
mod controls;
mod dialog;
mod elements;
mod files;
mod kept_out;
mod keyboard;
mod menus;
mod mouse;
mod permissions;
mod ping;
mod processes;
mod screen;
mod window_list;
mod x;

pub use dialog::DialogConfirmer;
pub use permissions::{Permissions, missing, permissions};

use kept_out::KeptOut;

use crate::os::TERMINAL;

pub struct LinuxPlatform {
    kept_out: KeptOut,
}

impl Default for LinuxPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxPlatform {
    pub fn new() -> Self {
        // Now, and not at the first list: an app takes a moment to put its controls on the bus.
        bus::turn_on();
        // The changes are counted from here.
        clipboard::change_count();
        Self {
            kept_out: KeptOut::default(),
        }
    }

    /// Keep these apps out of every screenshot, as well as the apps running myDive: "Slack",
    /// "slack.desktop" or a path.
    pub fn hiding(mut self, apps: &[String]) -> Self {
        self.kept_out.hide(apps);
        self
    }

    /// Also treat these apps as running myDive: those behind a client of the app.
    pub fn with_hosts(self, extra: &[String]) -> Self {
        self.kept_out.add_hosts(extra);
        self
    }
}

fn front_window() -> Result<x11rb::protocol::xproto::Window> {
    window_list::front_window().ok_or_else(|| anyhow!("no window is in front"))
}

/// Nothing here needs a run loop: only waits.
pub fn run_main_loop_until(done: impl Fn() -> bool) {
    while !done() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A point of the core's as the server has it.
fn there(px: f64, py: f64) -> (f64, f64) {
    let (ox, oy) = screen::origin();
    (px + ox, py + oy)
}

/// A point of the server's as the core has it.
fn here((px, py): (f64, f64)) -> (f64, f64) {
    let (ox, oy) = screen::origin();
    (px - ox, py - oy)
}

fn window_of(what: Spot) -> Option<u32> {
    match what {
        Spot::Keys => window_list::foreground(),
        Spot::Control(id) => controls::window_of(id),
        Spot::Point(x, y) => {
            let (x, y) = there(x, y);
            window_list::window_at(x, y)
        }
    }
}

fn area_here(r: Rect) -> Area {
    let (left, top) = here((r.left.into(), r.top.into()));
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    (left, top, w.into(), h.into())
}

fn target_here(mut t: UiTarget) -> UiTarget {
    t.center = t.center.map(here);
    t
}

/// alt+f2 opens the desktop's run dialog. That of GNOME and Cinnamon is no window: once it is open
/// nothing says that the keys go there.
fn no_run_dialog(keys: &[String]) -> Result<()> {
    if keys.iter().any(|k| k == "option") && keys.iter().any(|k| k == "f2") {
        bail!("Blocked: alt+f2 opens a dialog that runs commands. Use open_app to open an app");
    }
    Ok(())
}

impl Platform for LinuxPlatform {
    fn os(&self) -> &'static Os {
        &crate::LINUX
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
        let ((left, top), (right, bottom)) = (there(x, y), there(x + width, y + height));
        let area = Rect::new(
            left.round() as i32,
            top.round() as i32,
            right.round() as i32,
            bottom.round() as i32,
        );
        screen::capture_area(&self.kept_out, area)
    }

    fn mouse_position(&self) -> Result<(f64, f64)> {
        mouse::position().map(here)
    }

    fn mouse_move(&self, x: f64, y: f64) -> Result<()> {
        let (x, y) = there(x, y);
        mouse::move_to(x, y)
    }

    fn click(&self, button: Button, count: u8, hold: &[String]) -> Result<()> {
        mouse::click(button, count, hold)
    }

    fn drag(&self, from: (f64, f64), to: (f64, f64), hold: &[String]) -> Result<()> {
        mouse::drag(there(from.0, from.1), there(to.0, to.1), hold)
    }

    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        mouse::scroll(dx, dy)
    }

    fn key_combo(&self, keys: &[String]) -> Result<()> {
        no_run_dialog(keys)?;
        keyboard::combo(keys)
    }

    fn key_hold(&self, keys: &[String], secs: f64) -> Result<()> {
        no_run_dialog(keys)?;
        keyboard::hold(keys, secs)
    }

    fn type_text(&self, text: &str) -> Result<()> {
        keyboard::type_text(text)
    }

    fn refuses(&self, a: &Action) -> Option<String> {
        let checked = match a {
            Action::Key { combo, .. } | Action::HoldKey { combo, .. } => parse_combo(combo)
                .and_then(|keys| {
                    no_run_dialog(&keys)?;
                    keyboard::known(&keys)
                }),
            Action::Press { element } => controls::can_press(*element),
            Action::SetValue { element, .. } => controls::can_set(*element),
            Action::OpenApp { app } => apps::wanted(app).map(drop),
            _ => Ok(()),
        };
        checked.err().map(|e| format!("{e:#}"))
    }

    fn open_app(&self, name: &str) -> Result<()> {
        apps::open(name)
    }

    fn open_settings(&self, _pane: &str) -> Result<()> {
        bail!("every Linux desktop has its own settings: open the settings app with open_app")
    }

    fn app_path(&self, name: &str) -> Option<String> {
        apps::find(name).map(|a| a.identity())
    }

    fn front_app(&self) -> Option<String> {
        window_list::front_window().and_then(apps::identity)
    }

    fn active_app(&self) -> Option<String> {
        let app = window_list::foreground().and_then(apps::identity)?;
        // A terminal can be a part of another app: an editor's panel. A window of the desktop's own
        // panel that takes keys is its run dialog, or a launcher that runs commands too.
        if processes::is_panel(&app) || elements::in_terminal() {
            return Some(format!("/{TERMINAL}"));
        }
        Some(app)
    }

    fn keyboard_panel(&self) -> Option<String> {
        window_list::keyboard_panel().and_then(apps::identity)
    }

    fn host_apps(&self) -> Vec<String> {
        self.kept_out.hosts().to_vec()
    }

    fn app_at(&self, x: f64, y: f64) -> Option<String> {
        let (x, y) = there(x, y);
        let app = window_list::window_at(x, y).and_then(apps::identity)?;
        if elements::terminal_at(x, y) {
            return Some(format!("/{TERMINAL}"));
        }
        Some(app)
    }

    fn opens_at(&self, x: f64, y: f64) -> Option<String> {
        let (x, y) = there(x, y);
        elements::opens_at(x, y)
    }

    fn menu_item_at(&self, x: f64, y: f64) -> bool {
        let (x, y) = there(x, y);
        elements::menu_item_at(x, y)
    }

    fn button_at(&self, x: f64, y: f64) -> Option<UiTarget> {
        let (x, y) = there(x, y);
        elements::button_at(x, y).map(target_here)
    }

    fn default_button(&self) -> Option<UiTarget> {
        elements::default_button().map(target_here)
    }

    fn key_button(&self, keys: &[String]) -> Option<UiTarget> {
        elements::key_button(keys).map(target_here)
    }

    fn return_runs(&self) -> Option<String> {
        elements::return_runs()
    }

    fn selection_opens(&self) -> Vec<String> {
        elements::selection_opens()
    }

    fn selection_words(&self) -> Option<String> {
        elements::selection_words()
    }

    fn focused_text(&self) -> Option<(String, (usize, usize))> {
        elements::focused_text()
    }

    fn typing_target(&self) -> TypingTarget {
        elements::typing_target()
    }

    fn password_field(&self, element: Option<u32>) -> Option<bool> {
        match element {
            Some(id) => controls::password_field(id),
            None => elements::password_field(),
        }
    }

    fn focus(&self) -> Option<Focus> {
        let mut focus = elements::focus()?;
        focus.area = focus.area.map(|(left, top, w, h)| {
            let (left, top) = here((left, top));
            (left, top, w, h)
        });
        Some(focus)
    }

    fn in_front_window(&self, what: Spot) -> Option<bool> {
        let there = window_list::is_in_front(window_of(what)?);
        match what {
            // On the desktop or a panel while a window is in front.
            Spot::Keys if window_list::front_window().is_some() => Some(there == Some(true)),
            _ => there,
        }
    }

    fn front_areas(&self, target: Option<Spot>) -> Vec<Area> {
        let frames = window_list::front_frames(target.and_then(window_of)).unwrap_or_default();
        frames.into_iter().map(area_here).collect()
    }

    fn scroll_position(&self, x: f64, y: f64, horizontal: bool) -> Option<f64> {
        let (x, y) = there(x, y);
        elements::scroll_position(x, y, horizontal)
    }

    fn ui_view(&self) -> Option<UiView> {
        let front = window_list::front_window()?;
        let app = apps::identity(front).filter(|a| !self.kept_out.covers(a))?;
        let mut view = controls::view(front, apps::shown_name(&app))?;
        for c in &mut view.controls {
            c.center = c.center.map(here);
        }
        Some(view)
    }

    fn windows_elsewhere(&self) -> Vec<OtherWindow> {
        let named = |(w, place)| {
            let app = apps::identity(w).filter(|a| !self.kept_out.covers(a))?;
            Some(OtherWindow {
                app: apps::shown_name(&app),
                title: window_list::title(w),
                place,
            })
        };
        let all = window_list::elsewhere();
        all.into_iter().filter_map(named).collect()
    }

    fn ui_target(&self, id: u32) -> Option<UiTarget> {
        controls::target(id).map(target_here)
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

    fn locked(&self) -> bool {
        window_list::locker_is_up() || bus::session_is_locked()
    }

    fn clipboard_change_count(&self) -> Option<i64> {
        clipboard::change_count()
    }

    fn clipboard_text(&self) -> std::result::Result<String, Vec<String>> {
        clipboard::text()
    }

    fn middle_click_pastes(&self) -> Option<String> {
        clipboard::selected()
    }
}
