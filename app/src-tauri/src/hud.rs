//! The orb's window: where it is, which way it opens, and where it takes clicks. It never changes
//! size (a resize redraws the page a frame late, the orb seen jumping): it is transparent and lets
//! clicks through, but over what it shows.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mydive_store::HudPosition;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{AppState, system};

/// The orb, and its window (the orb in a corner, room for a cloud or bubble), in points.
const HUD_ORB: (f64, f64) = (88.0, 88.0);
const HUD_MAX: (f64, f64) = (480.0, 520.0);
/// Lets the HUD stop taking clicks before the first action of a batch runs.
const HUD_SHRINK_SETTLE: Duration = Duration::from_millis(120);
/// How often the orb follows the mouse in a drag: a frame of a 120 Hz display.
const DRAG_TICK: Duration = Duration::from_millis(8);

pub struct Hud {
    /// Where the orb sits (the user can drag it), and whether a drag is going on.
    at: Mutex<HudPosition>,
    dragging: AtomicBool,
    /// None until the orb is first placed.
    side: Mutex<Option<HudSide>>,
    /// What the page shows (hud_shows), and whether actions are running (only the orb takes
    /// clicks then).
    rects: Mutex<Vec<[f64; 4]>>,
    acting: AtomicBool,
    /// Whether the window takes clicks now.
    takes_clicks: AtomicBool,
}

/// Which way the HUD opens from the orb.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct HudSide {
    left: bool,
    up: bool,
}

impl Hud {
    pub fn new(at: HudPosition) -> Self {
        Self {
            at: Mutex::new(at),
            dragging: AtomicBool::new(false),
            side: Mutex::new(None),
            rects: Mutex::new(Vec::new()),
            acting: AtomicBool::new(false),
            takes_clicks: AtomicBool::new(true),
        }
    }

    /// (left, up); before the orb is placed, as the page is drawn at first.
    fn way(&self) -> (bool, bool) {
        let side = *self.side.lock().unwrap();
        side.map_or((true, true), |s| (s.left, s.up))
    }

    /// While actions run only the orb takes clicks, whatever the page shows: a click the model
    /// aims at the screen behind a cloud must not land on it. Returns once that is so.
    pub fn acting(&self, on: bool) {
        self.acting.store(on, Ordering::SeqCst);
        if on {
            std::thread::sleep(HUD_SHRINK_SETTLE);
        }
    }

    /// Whether the window takes a click at a point from its top-left corner. `asking`: a question
    /// waits for an answer, so its bubble takes clicks even while actions run.
    fn takes_click_at(&self, (x, y): (f64, f64), asking: bool) -> bool {
        let (left, up) = self.way();
        let orb = [
            if left { HUD_MAX.0 - HUD_ORB.0 } else { 0.0 },
            if up { HUD_MAX.1 - HUD_ORB.1 } else { 0.0 },
            HUD_ORB.0,
            HUD_ORB.1,
        ];
        let inside = |r: &[f64; 4]| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3];
        inside(&orb)
            || self.dragging.load(Ordering::SeqCst)
            || ((!self.acting.load(Ordering::SeqCst) || asking)
                && self.rects.lock().unwrap().iter().any(inside))
    }
}

/// Shows the orb on every desktop and over full-screen apps, like a menu bar item, and keeps it
/// right: clicks go through the HUD but over what it shows, checked as the mouse moves; and a
/// display unplugged or its resolution changed brings the orb back inside the screen
/// (place_window keeps it there), but not while the user drags it.
pub fn open(app: &AppHandle) -> tauri::Result<()> {
    place(app);
    if let Some(hud) = app.get_webview_window("hud") {
        if let Some(w) = system::handle(&hud) {
            system::float_everywhere(w);
        }
        hud.show()?;
    }
    let again = app.clone();
    std::thread::spawn(move || {
        for tick in 0u64.. {
            std::thread::sleep(Duration::from_millis(40));
            let app = again.clone();
            let _ = again.run_on_main_thread(move || hit_test(&app));
            let state = again.state::<AppState>();
            if tick % 50 == 0 && !state.hud.dragging.load(Ordering::SeqCst) {
                place(&again);
            }
        }
    });
    Ok(())
}

/// While the agent works the settings window steps aside (it would cover the screen the model
/// sees), and myDive hands the keyboard back to the app the user was in: typing the task in the
/// HUD made myDive the active app.
pub fn run_starts(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
    if let Some(hud) = app.get_webview_window("hud") {
        let _ = hud.show();
    }
    let _ = app.run_on_main_thread(system::give_keys_to_front_app);
}

/// What the HUD shows, as rectangles in points from its window's top-left corner: the orb and any
/// cloud or bubble. Only there does the window take clicks (hit_test); elsewhere they go to
/// the app behind it. `focus` makes it the key window, for typing a task.
#[tauri::command]
pub fn hud_shows(app: AppHandle, rects: Vec<[f64; 4]>, focus: bool) {
    let state = app.state::<AppState>();
    *state.hud.rects.lock().unwrap() = rects;
    if focus && let Some(hud) = app.get_webview_window("hud") {
        // Through the hit test's own record, or it would never let clicks through again.
        state.hud.takes_clicks.store(true, Ordering::SeqCst);
        system::let_clicks_through(&hud, false);
        let _ = hud.set_focus();
    }
}

/// Main thread.
fn hit_test(app: &AppHandle) {
    let Some(hud) = app.get_webview_window("hud") else {
        return;
    };
    let Some(cursor) = system::handle(&hud).and_then(system::cursor_in_window) else {
        return;
    };
    let state = app.state::<AppState>();
    let over = state.hud.takes_click_at(cursor, state.questions.up());
    if state.hud.takes_clicks.swap(over, Ordering::SeqCst) != over {
        system::let_clicks_through(&hud, !over);
    }
}

/// Sizes the HUD around the orb, which stays where the user put it (inside the screen): the
/// window opens toward the middle of the screen, and the HUD is told which way ("hud-side") so its
/// bubbles come out on that side.
fn place(app: &AppHandle) {
    let (w, h) = HUD_MAX;
    let Some(hud) = app.get_webview_window("hud") else {
        return;
    };
    let state = app.state::<AppState>();
    let at = state.hud.at.lock().unwrap().clone();
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        let Some(window) = system::handle(&hud) else {
            return;
        };
        let side =
            system::place_window(window, &at.screen, (at.right, at.bottom), HUD_ORB.0, (w, h));
        let Some((left, up)) = side else {
            return;
        };
        let state = app.state::<AppState>();
        let now = Some(HudSide { left, up });
        if std::mem::replace(&mut *state.hud.side.lock().unwrap(), now) != now {
            let _ = hud.emit("hud-side", now);
        }
    });
}

/// The HUD's side now, for the HUD when it loads; none before the orb is placed, which tells it
/// ("hud-side"). A side given then would be a guess, and its answer can arrive after the right one.
#[tauri::command]
pub fn hud_side(state: State<AppState>) -> Option<HudSide> {
    *state.hud.side.lock().unwrap()
}

/// The grip on the orb: the window follows the mouse until it is let go. The drag ends when the button comes up, moved or not: a click on the grip, or a pause while
/// dragging, is not the end of it.
#[tauri::command]
pub fn hud_drag(app: AppHandle) {
    let state = app.state::<AppState>();
    if state.hud.dragging.swap(true, Ordering::SeqCst) {
        return;
    }
    // The page's commands run on the main thread, where the window can be read.
    let held = app
        .get_webview_window("hud")
        .and_then(|hud| system::handle(&hud))
        .and_then(system::cursor_in_window);
    std::thread::spawn(move || {
        while let Some(held) = held
            && system::left_mouse_down()
        {
            let main = app.clone();
            let _ = app.run_on_main_thread(move || follow(&main, held));
            std::thread::sleep(DRAG_TICK);
        }
        let main = app.clone();
        let _ = app.run_on_main_thread(move || dropped(&main));
    });
}

/// The orb's window goes where the mouse holds it. Main thread.
fn follow(app: &AppHandle, held: (f64, f64)) {
    let state = app.state::<AppState>();
    let way = state.hud.way();
    if let Some(hud) = app.get_webview_window("hud")
        && let Some(w) = system::handle(&hud)
    {
        system::drag_window(w, held, way, HUD_ORB.0);
    }
}

/// The orb was let go: where it is now is kept, on the display that holds it, and the HUD opens
/// toward the middle of that display. Main thread.
fn dropped(app: &AppHandle) {
    let state = app.state::<AppState>();
    let way = state.hud.way();
    let dropped_at = app
        .get_webview_window("hud")
        .and_then(|hud| system::handle(&hud))
        .and_then(|w| system::orb_place(w, way, HUD_ORB.0));
    if let Some((right, bottom, screen)) = dropped_at {
        let at = HudPosition {
            right,
            bottom,
            screen,
        };
        if let Err(e) = state.store.lock().unwrap().save_hud_position(&at) {
            eprintln!("cannot save where the orb is: {e:#}");
        }
        *state.hud.at.lock().unwrap() = at;
    }
    state.hud.dragging.store(false, Ordering::SeqCst);
    place(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bubble beside the orb, which is in the bottom right corner of the window.
    const BUBBLE: [f64; 4] = [100.0, 300.0, 280.0, 120.0];
    const ON_ORB: (f64, f64) = (436.0, 476.0);
    const ON_BUBBLE: (f64, f64) = (200.0, 350.0);
    const ON_NOTHING: (f64, f64) = (20.0, 20.0);

    fn hud() -> Hud {
        let hud = Hud::new(HudPosition::default());
        *hud.rects.lock().unwrap() = vec![BUBBLE];
        hud
    }

    #[test]
    fn clicks_land_only_on_what_shows() {
        let hud = hud();
        assert!(hud.takes_click_at(ON_ORB, false));
        assert!(hud.takes_click_at(ON_BUBBLE, false));
        assert!(!hud.takes_click_at(ON_NOTHING, false));
        // The edges: the first point is in, the one past the end is out.
        assert!(hud.takes_click_at((100.0, 300.0), false));
        assert!(!hud.takes_click_at((380.0, 350.0), false));
    }

    #[test]
    fn while_actions_run_only_the_orb_and_a_question_take_clicks() {
        let hud = hud();
        hud.acting(true);
        assert!(hud.takes_click_at(ON_ORB, false));
        assert!(!hud.takes_click_at(ON_BUBBLE, false));
        assert!(hud.takes_click_at(ON_BUBBLE, true));
        assert!(!hud.takes_click_at(ON_NOTHING, true));
        hud.acting(false);
        assert!(hud.takes_click_at(ON_BUBBLE, false));
    }

    #[test]
    fn the_orb_is_in_the_corner_it_opens_from() {
        let hud = hud();
        let at = |x, y| hud.takes_click_at((x, y), false);
        for (left, up, on) in [
            (true, true, ON_ORB),
            (false, true, (44.0, 476.0)),
            (true, false, (436.0, 44.0)),
            (false, false, (44.0, 44.0)),
        ] {
            *hud.side.lock().unwrap() = Some(HudSide { left, up });
            assert!(at(on.0, on.1), "{left} {up}");
            assert!(!at(480.0 - on.0, 520.0 - on.1), "{left} {up}");
        }
    }

    #[test]
    fn a_drag_keeps_the_window_under_the_mouse() {
        let hud = hud();
        hud.dragging.store(true, Ordering::SeqCst);
        assert!(hud.takes_click_at(ON_NOTHING, false));
    }
}
