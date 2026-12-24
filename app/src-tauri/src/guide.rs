//! Guide mode's ring on the screen, in a window of its own ("guide").

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// The ring's window, in points.
const GUIDE_MARK: f64 = 96.0;

/// Keeps the window ready: over everything, never taking a click.
pub fn prepare(app: &AppHandle) {
    if let Some(mark) = app.get_webview_window("guide") {
        let _ = mark.set_ignore_cursor_events(true);
        if let Ok(ns) = mark.ns_window() {
            mydive_macos::float_everywhere(ns);
        }
    }
}

/// Guide mode's mark: a ring centred where the user should act, in global points, or none.
/// It takes no clicks, and the screenshots leave it out with the rest of the app's windows.
/// The HUD is told where the spot falls in its own window (`guide-at`), so it moves the guide
/// bubble off it: the bubble covered the button the user had to click (VM, 2026-12-20).
pub fn mark(app: &AppHandle, at: Option<[f64; 2]>, kind: &str, step: u32) {
    let Some(mark) = app.get_webview_window("guide") else {
        return;
    };
    let Some([x, y]) = at else {
        let _ = mark.hide();
        return;
    };
    let _ = mark.emit("guide-kind", kind.to_string());
    let shown = mark.clone();
    let hud = app.get_webview_window("hud");
    let _ = app.run_on_main_thread(move || {
        if let Some(hud) = hud
            && let Ok(ns) = hud.ns_window()
        {
            let inside = mydive_macos::point_in_window(ns, (x, y));
            let _ = hud.emit("guide-at", GuideAt { step, at: inside });
        }
        let Ok(ns) = shown.ns_window() else {
            return;
        };
        mydive_macos::center_window_at(ns, (x, y), GUIDE_MARK);
        let _ = shown.set_ignore_cursor_events(true);
        let _ = shown.show();
    });
}

#[derive(Clone, Serialize)]
struct GuideAt {
    step: u32,
    /// Points from the HUD window's top-left corner; None when the spot is outside it.
    at: Option<(f64, f64)>,
}
