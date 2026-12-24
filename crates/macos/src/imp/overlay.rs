//! myDive's own windows over the desktop: the orb's and guide mode's ring.
//!
//! Cocoa counts points upward from the bottom of the main display; Core Graphics, and the model's
//! coordinates, downward from its top. The geometry is in plain functions, tested without a window.

use std::ffi::c_void;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSEvent, NSScreen, NSWindow, NSWindowCollectionBehavior as Behavior};
use objc2_foundation::{NSPoint, NSRect, NSSize};

/// Above the Dock (20) and open menus (101): the spot can be a Dock icon or a menu item.
const RING_LEVEL: isize = 102;
/// Just above the menu bar (24): below that macOS moves a window down until its top is under the
/// menu bar, whoever places it, and the orb's reaches far over the orb.
const ORB_LEVEL: isize = 25;

/// Keeps a window (the orb) on every desktop (Space), over full-screen apps too, and out of
/// Mission Control and cmd-` cycling. `ns_window` is the window's NSWindow. Main thread only.
pub fn float_everywhere(ns_window: *mut c_void) {
    let Some(window) = (unsafe { (ns_window as *const NSWindow).as_ref() }) else {
        return;
    };
    window.setCollectionBehavior(
        window.collectionBehavior()
            | Behavior::CanJoinAllSpaces
            | Behavior::FullScreenAuxiliary
            | Behavior::Stationary
            | Behavior::IgnoresCycle,
    );
}

/// Puts the orb's window on the display named `screen` (the main one when none is): the orb, an
/// `orb`-point square, `right` and `bottom` points in from the display's bottom-right corner but
/// always inside its visible area, and the window, `w`×`h` points, opening from the orb toward the
/// middle of the display. Returns which way it opens: (to the left, upward). One move: setting the
/// size and the position apart shows a frame in between, the orb jumping. Main thread only;
/// elsewhere it does nothing.
pub fn place_window(
    ns_window: *mut c_void,
    screen: &str,
    from_corner: (f64, f64),
    orb: f64,
    size: (f64, f64),
) -> Option<(bool, bool)> {
    let mtm = MainThreadMarker::new()?;
    let window = unsafe { (ns_window as *const NSWindow).as_ref() }?;
    let screens = NSScreen::screens(mtm);
    let display = screens
        .iter()
        .find(|s| !screen.is_empty() && s.localizedName().to_string() == screen)
        .or_else(|| screens.firstObject())?;
    let (frame, way) = opening(
        display.frame(),
        display.visibleFrame(),
        from_corner,
        orb,
        size,
    );
    window.setLevel(ORB_LEVEL);
    window.setFrame_display(frame, true);
    Some(way)
}

/// Centres a `size`-point square window on `at`, in Core Graphics' global points (top-left origin
/// of the main display, y downward, the frame the model's coordinates are converted to). Guide
/// mode's mark. Main thread only.
pub fn center_window_at(ns_window: *mut c_void, at: (f64, f64), size: f64) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(window) = (unsafe { (ns_window as *const NSWindow).as_ref() }) else {
        return;
    };
    let Some(height) = main_height(mtm) else {
        return;
    };
    window.setFrame_display(square_around(at, size, height), true);
    window.setLevel(RING_LEVEL);
}

/// Where `at`, in Core Graphics' global points, falls in a window: points from its top-left
/// corner, or None when outside it. Main thread only.
pub fn point_in_window(ns_window: *mut c_void, at: (f64, f64)) -> Option<(f64, f64)> {
    let mtm = MainThreadMarker::new()?;
    let window = unsafe { (ns_window as *const NSWindow).as_ref() }?;
    inside(window.frame(), at, main_height(mtm)?)
}

/// Where the orb is, for the store: given which way its window opens (the orb in that corner), the
/// display that holds the orb's centre, by its localizedName (the name place_window looks for), and
/// the orb's distance from that display's right and bottom edges, in points. Main thread only.
pub fn orb_place(
    ns_window: *mut c_void,
    way: (bool, bool),
    orb: f64,
) -> Option<(f64, f64, String)> {
    let mtm = MainThreadMarker::new()?;
    let window = unsafe { (ns_window as *const NSWindow).as_ref() }?;
    let at = orb_corner(window.frame(), way, orb);
    let centre = (at.0 + orb / 2.0, at.1 + orb / 2.0);
    let screens = NSScreen::screens(mtm);
    let display = screens
        .iter()
        .find(|s| holds(s.frame(), centre))
        .or_else(|| window.screen())
        .or_else(|| screens.firstObject())?;
    let (right, bottom) = from_corner(display.frame(), at, orb);
    Some((right, bottom, display.localizedName().to_string()))
}

/// Where the mouse is over a window, in points from its top-left corner. Main thread only.
pub fn cursor_in_window(ns_window: *mut c_void) -> Option<(f64, f64)> {
    MainThreadMarker::new()?;
    let window = unsafe { (ns_window as *const NSWindow).as_ref() }?;
    let at = NSEvent::mouseLocation();
    let f = window.frame();
    Some((at.x - f.origin.x, f.origin.y + f.size.height - at.y))
}

/// One step of a drag of the orb's window: the point `held` of it (from its top-left corner, as
/// cursor_in_window gave it when the drag began) goes under the mouse, and the orb, in the corner
/// its window opens from, stays below the menu bar. Not macOS's own drag: that keeps the whole
/// window below it, also the empty part over the orb. Main thread only.
pub fn drag_window(ns_window: *mut c_void, held: (f64, f64), way: (bool, bool), orb: f64) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(window) = (unsafe { (ns_window as *const NSWindow).as_ref() }) else {
        return;
    };
    let at = NSEvent::mouseLocation();
    let mouse = (at.x, at.y);
    let screens = NSScreen::screens(mtm);
    let Some(display) = screens
        .iter()
        .find(|s| holds(s.frame(), mouse))
        .or_else(|| window.screen())
    else {
        return;
    };
    let v = display.visibleFrame();
    let top = v.origin.y + v.size.height;
    window.setFrameOrigin(dragged(window.frame(), mouse, held, way, orb, top));
}

/// The height of the main display (the first screen), against which y is flipped.
fn main_height(mtm: MainThreadMarker) -> Option<f64> {
    Some(NSScreen::screens(mtm).firstObject()?.frame().size.height)
}

/// The window's frame on a display with frame `f` and visible area `v`, and which way it opens.
fn opening(
    f: NSRect,
    v: NSRect,
    (right, bottom): (f64, f64),
    orb: f64,
    (w, h): (f64, f64),
) -> (NSRect, (bool, bool)) {
    let inside = |at: f64, lo: f64, len: f64| at.clamp(lo, (lo + len - orb).max(lo));
    let orb_x = inside(
        f.origin.x + f.size.width - right - orb,
        v.origin.x,
        v.size.width,
    );
    let orb_y = inside(f.origin.y + bottom, v.origin.y, v.size.height);
    let left = orb_x + orb / 2.0 > v.origin.x + v.size.width / 2.0;
    let up = orb_y + orb / 2.0 < v.origin.y + v.size.height / 2.0;
    let x = if left { orb_x + orb - w } else { orb_x };
    let y = if up { orb_y } else { orb_y + orb - h };
    let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
    (frame, (left, up))
}

/// Where the bottom-left corner of a window with frame `f` goes when its point `held` (from the
/// top-left corner) is under the mouse, the orb's top edge no higher than `top`.
fn dragged(
    f: NSRect,
    mouse: (f64, f64),
    held: (f64, f64),
    way: (bool, bool),
    orb: f64,
    top: f64,
) -> NSPoint {
    let x = mouse.0 - held.0;
    let y = mouse.1 + held.1 - f.size.height;
    let over_y = orb_corner(f, way, orb).1 + orb - f.origin.y;
    NSPoint::new(x, y.min(top - over_y))
}

/// The orb's bottom-left corner in a window with frame `f` that opens this way.
fn orb_corner(f: NSRect, (left, up): (bool, bool), orb: f64) -> (f64, f64) {
    let x = if left {
        f.origin.x + f.size.width - orb
    } else {
        f.origin.x
    };
    let y = if up {
        f.origin.y
    } else {
        f.origin.y + f.size.height - orb
    };
    (x, y)
}

/// The orb's distance from the right and bottom edges of a display with frame `d`.
fn from_corner(d: NSRect, (x, y): (f64, f64), orb: f64) -> (f64, f64) {
    (
        (d.origin.x + d.size.width - x - orb).max(0.0),
        (y - d.origin.y).max(0.0),
    )
}

fn holds(d: NSRect, (x, y): (f64, f64)) -> bool {
    x >= d.origin.x
        && x < d.origin.x + d.size.width
        && y >= d.origin.y
        && y < d.origin.y + d.size.height
}

fn square_around((x, y): (f64, f64), size: f64, main_height: f64) -> NSRect {
    let origin = NSPoint::new(x - size / 2.0, main_height - y - size / 2.0);
    NSRect::new(origin, NSSize::new(size, size))
}

fn inside(f: NSRect, (x, y): (f64, f64), main_height: f64) -> Option<(f64, f64)> {
    let (lx, ly) = (x - f.origin.x, (main_height - y) - f.origin.y);
    (lx >= 0.0 && ly >= 0.0 && lx < f.size.width && ly < f.size.height)
        .then_some((lx, f.size.height - ly))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORB: f64 = 56.0;
    const SIZE: (f64, f64) = (360.0, 420.0);

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    /// A display right of the main one and a little lower, its menu bar and Dock left out of the
    /// visible area.
    fn second() -> (NSRect, NSRect) {
        (
            rect(1440.0, -200.0, 1920.0, 1080.0),
            rect(1440.0, -120.0, 1920.0, 970.0),
        )
    }

    #[test]
    fn the_orb_goes_back_where_it_was_left() {
        let (f, v) = second();
        for at in [(16.0, 90.0), (1800.0, 900.0), (16.0, 900.0), (1800.0, 90.0)] {
            let (frame, way) = opening(f, v, at, ORB, SIZE);
            let corner = orb_corner(frame, way, ORB);
            assert_eq!(from_corner(f, corner, ORB), at);
        }
    }

    #[test]
    fn the_window_opens_toward_the_middle() {
        let (f, v) = second();
        let way = |at| opening(f, v, at, ORB, SIZE).1;
        assert_eq!(way((16.0, 90.0)), (true, true));
        assert_eq!(way((1800.0, 90.0)), (false, true));
        assert_eq!(way((16.0, 900.0)), (true, false));
        assert_eq!(way((1800.0, 900.0)), (false, false));
    }

    #[test]
    fn the_orb_never_leaves_the_visible_area() {
        let (f, v) = second();
        for at in [(-500.0, -500.0), (0.0, 0.0), (9000.0, 9000.0)] {
            let (frame, way) = opening(f, v, at, ORB, SIZE);
            let (x, y) = orb_corner(frame, way, ORB);
            assert!(x >= v.origin.x && x + ORB <= v.origin.x + v.size.width);
            assert!(y >= v.origin.y && y + ORB <= v.origin.y + v.size.height);
        }
    }

    #[test]
    fn a_drag_takes_the_orb_up_to_the_menu_bar() {
        // A display 768 points high, 30 of them the menu bar; the window reaches 420 up from the
        // orb's bottom edge while it opens upward.
        let f = rect(600.0, 100.0, SIZE.0, SIZE.1);
        let (top, up, down) = (738.0, (true, true), (true, false));
        // Held 10 points in from the left and 400 down: on the orb.
        let held = (330.0, 400.0);
        let to = |mouse, way| {
            let p = dragged(f, mouse, held, way, ORB, top);
            let moved = rect(p.x, p.y, SIZE.0, SIZE.1);
            (p, orb_corner(moved, way, ORB).1 + ORB)
        };
        // The point held stays under the mouse.
        let (p, _) = to((500.0, 300.0), up);
        assert_eq!((p.x + held.0, p.y + SIZE.1 - held.1), (500.0, 300.0));
        // High up: the orb follows, its window past the top of the display.
        let (p, orb_top) = to((500.0, 690.0), up);
        assert_eq!(orb_top, 726.0);
        assert!(p.y + SIZE.1 > 768.0);
        // Over the menu bar: the orb stops below it, whichever way its window opens.
        assert_eq!(to((500.0, 760.0), up).1, top);
        assert_eq!(to((500.0, 9000.0), down).1, top);
        // Down and sideways nothing stops it; place_window brings it back inside when dropped.
        assert_eq!(to((-50.0, -20.0), up).0, NSPoint::new(-380.0, -40.0));
    }

    #[test]
    fn the_ring_and_the_bubble_count_y_from_the_top() {
        // 100 points down on a 900-point main display: 800 up.
        let ring = square_around((300.0, 100.0), 80.0, 900.0);
        assert_eq!(ring, rect(260.0, 760.0, 80.0, 80.0));
        assert_eq!(inside(ring, (300.0, 100.0), 900.0), Some((40.0, 40.0)));
        assert_eq!(inside(ring, (262.0, 65.0), 900.0), Some((2.0, 5.0)));
        assert_eq!(inside(ring, (300.0, 700.0), 900.0), None);
    }

    #[test]
    fn a_display_holds_its_left_edge_and_not_its_right_one() {
        let (f, _) = second();
        assert!(holds(f, (1440.0, 0.0)));
        assert!(!holds(f, (3360.0, 0.0)));
        assert!(!holds(f, (1439.0, 0.0)));
        assert!(!holds(f, (1500.0, -201.0)));
    }
}
