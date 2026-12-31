//! myDive's own windows over the desktop: the orb's and guide mode's ring. The same calls as the
//! Mac's (crates/macos overlay.rs), in points; where things go is in orb.rs.

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MONITORINFOEXW, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, HWND_TOPMOST, SM_SWAPBUTTON,
    SWP_NOACTIVATE, SWP_NOOWNERZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use super::{mouse, screen, window_list};
use crate::orb::{Monitor, Way, holds};
use mydive_core::region::Rect;

/// What a display is drawn at when its scale is 100%.
const DPI: f64 = 96.0;

fn style(window: HWND, add: u32, remove: u32) {
    let now = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
    let new = now & !(remove as isize) | add as isize;
    if new != now {
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, new) };
    }
}

/// A tool window: not on the taskbar nor in alt+tab, and shown on every virtual desktop.
pub fn float_everywhere(window: *mut c_void) {
    style(HWND(window), WS_EX_TOOLWINDOW.0, WS_EX_APPWINDOW.0);
}

/// Whether clicks go through the window to what is behind it.
pub fn let_clicks_through(window: *mut c_void, through: bool) {
    let bits = WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0;
    let (add, remove) = if through { (bits, 0) } else { (0, bits) };
    style(HWND(window), add, remove);
}

fn describe(m: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: cbSize says that the larger structure is there.
    if !unsafe { GetMonitorInfoW(m, (&raw mut info).cast::<MONITORINFO>()) }.as_bool() {
        return None;
    }
    let (mut x, mut y) = (0, 0);
    let dpi = unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    let rect = |r: RECT| Rect::new(r.left, r.top, r.right, r.bottom);
    let end = info.szDevice.iter().position(|c| *c == 0).unwrap_or(0);
    Some(Monitor {
        name: String::from_utf16_lossy(&info.szDevice[..end]),
        frame: rect(info.monitorInfo.rcMonitor),
        work: rect(info.monitorInfo.rcWork),
        scale: if dpi.is_ok() && x > 0 {
            x as f64 / DPI
        } else {
            1.0
        },
    })
}

/// The display that holds a pixel, or the nearest.
fn monitor_at((x, y): (i32, i32)) -> Option<Monitor> {
    describe(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) })
}

fn main_monitor() -> Option<Monitor> {
    describe(unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) })
}

fn frame_of(window: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(window, &mut r) }.ok()?;
    Some(Rect::new(r.left, r.top, r.right, r.bottom))
}

/// The display whose scale the window is drawn at: the one that holds its middle.
fn monitor_of(r: &Rect) -> Option<Monitor> {
    monitor_at(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
}

/// Over the other windows, the taskbar too, without taking the keys.
fn put(window: HWND, r: &Rect) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    let _ = unsafe { SetWindowPos(window, Some(HWND_TOPMOST), r.left, r.top, w, h, flags) };
}

/// Puts the orb's window on the display named `screen` (the main one when none is), as the Mac's
/// place_window does. Returns which way it opens: (to the left, upward).
pub fn place_window(
    window: *mut c_void,
    screen: &str,
    from_corner: (f64, f64),
    orb: f64,
    size: (f64, f64),
) -> Option<Way> {
    let display = screen::monitors()
        .into_iter()
        .filter_map(describe)
        .find(|m| m.name == screen)
        .or_else(main_monitor)?;
    let (frame, way) = display.opening(from_corner, orb, size);
    let window = HWND(window);
    // Showing it wrote its styles anew.
    float_everywhere(window.0);
    if frame_of(window) != Some(frame) {
        // Twice: moving to a display of another scale resizes the window as it lands.
        put(window, &frame);
    }
    put(window, &frame);
    Some(way)
}

/// Centres a square window of `size` points on a pixel of the desktop: guide mode's ring.
pub fn center_window_at(window: *mut c_void, at: (f64, f64), size: f64) {
    let Some(m) = monitor_at((at.0 as i32, at.1 as i32)) else {
        return;
    };
    let frame = m.square_around(at, size);
    let window = HWND(window);
    if frame_of(window) != Some(frame) {
        put(window, &frame);
    }
    put(window, &frame);
}

/// Where a pixel of the desktop falls in a window, in points from its top-left corner; None
/// outside it.
pub fn point_in_window(window: *mut c_void, at: (f64, f64)) -> Option<(f64, f64)> {
    let frame = frame_of(HWND(window))?;
    holds(&frame, at).then(|| Some(monitor_of(&frame)?.in_window(&frame, at)))?
}

/// Where the mouse is over a window, in points from its top-left corner, also outside it.
pub fn cursor_in_window(window: *mut c_void) -> Option<(f64, f64)> {
    let frame = frame_of(HWND(window))?;
    Some(monitor_of(&frame)?.in_window(&frame, mouse::position().ok()?))
}

/// Where the orb is, for the store: its distance from the right and bottom edges of the display
/// that holds its centre, and that display's name.
pub fn orb_place(window: *mut c_void, way: Way, orb: f64) -> Option<(f64, f64, String)> {
    let frame = frame_of(HWND(window))?;
    let (x, y) = monitor_of(&frame)?.orb_corner(&frame, way, orb);
    let half = (orb / 2.0) as i32;
    let display = monitor_at((x + half, y + half))?;
    let (right, bottom) = display.to_corner((x, y), orb);
    Some((right, bottom, display.name))
}

/// One step of a drag: the point `held` of the window (points from its top-left corner) goes under
/// the mouse, the orb never over the top of the display.
pub fn drag_window(window: *mut c_void, held: (f64, f64), way: Way, orb: f64) {
    let window = HWND(window);
    let (Some(frame), Ok((x, y))) = (frame_of(window), mouse::position()) else {
        return;
    };
    let at = (x as i32, y as i32);
    let Some(m) = monitor_at(at) else { return };
    let (x, y) = m.dragged(&frame, at, held, way, orb);
    let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
    put(window, &Rect::new(x, y, x + w, y + h));
}

/// The button is read as the hardware has it: with the buttons swapped the main one is the right.
pub fn left_mouse_down() -> bool {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let key = if swapped { VK_RBUTTON } else { VK_LBUTTON };
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

/// Gives the keys back to the app the user was in, when one of myDive's windows has them.
pub fn give_keys_to_front_app() {
    let mine = std::process::id();
    if window_list::foreground().is_none_or(|h| window_list::pid_of(h) != mine) {
        return;
    }
    if let Some(next) = window_list::front_app_window(mine) {
        let _ = unsafe { SetForegroundWindow(next) };
    }
}
