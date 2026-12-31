//! Where myDive's own windows go: the orb's and guide mode's ring. Windows counts in the pixels of
//! the whole desktop, y downward; the app in points, which a display draws as `scale` pixels each.
//! Here only the geometry, tested without a window.

#![cfg_attr(not(windows), allow(dead_code))]

use mydive_core::region::Rect;

/// Which way the orb's window opens from it: (to the left, upward).
pub type Way = (bool, bool);

#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub frame: Rect,
    /// The frame without the taskbar.
    pub work: Rect,
    pub scale: f64,
}

impl Monitor {
    fn px(&self, points: f64) -> i32 {
        (points * self.scale).round() as i32
    }

    /// The orb's window, `size` points, on this display: the orb, a square of `orb` points, that
    /// far in from the bottom-right corner but always inside the work area, and the window opening
    /// from it toward the middle.
    pub fn opening(&self, from_corner: (f64, f64), orb: f64, size: (f64, f64)) -> (Rect, Way) {
        let (f, v, orb) = (&self.frame, &self.work, self.px(orb));
        let (w, h) = (self.px(size.0), self.px(size.1));
        let inside = |at: i32, lo: i32, hi: i32| at.clamp(lo, (hi - orb).max(lo));
        let x = inside(f.right - self.px(from_corner.0) - orb, v.left, v.right);
        let y = inside(f.bottom - self.px(from_corner.1) - orb, v.top, v.bottom);
        let left = 2 * x + orb > v.left + v.right;
        let up = 2 * y + orb > v.top + v.bottom;
        let wx = if left { x + orb - w } else { x };
        let wy = if up { y + orb - h } else { y };
        (Rect::new(wx, wy, wx + w, wy + h), (left, up))
    }

    /// The orb's distance from the right and bottom edges, in points, given its top-left corner.
    pub fn to_corner(&self, (x, y): (i32, i32), orb: f64) -> (f64, f64) {
        let orb = self.px(orb);
        let points = |px: i32| (px as f64 / self.scale).max(0.0);
        (
            points(self.frame.right - x - orb),
            points(self.frame.bottom - y - orb),
        )
    }

    /// The top-left corner of the orb in its window.
    pub fn orb_corner(&self, window: &Rect, (left, up): Way, orb: f64) -> (i32, i32) {
        let orb = self.px(orb);
        (
            if left {
                window.right - orb
            } else {
                window.left
            },
            if up { window.bottom - orb } else { window.top },
        )
    }

    /// Where the window's top-left corner goes when its point `held` (in points) is under the
    /// mouse, the orb no higher than the work area.
    pub fn dragged(
        &self,
        window: &Rect,
        mouse: (i32, i32),
        held: (f64, f64),
        way: Way,
        orb: f64,
    ) -> (i32, i32) {
        let over = self.orb_corner(window, way, orb).1 - window.top;
        (
            mouse.0 - self.px(held.0),
            (mouse.1 - self.px(held.1)).max(self.work.top - over),
        )
    }

    /// A square of `size` points centred on a pixel.
    pub fn square_around(&self, at: (f64, f64), size: f64) -> Rect {
        let side = self.px(size);
        let corner = |c: f64| (c - side as f64 / 2.0).round() as i32;
        let (x, y) = (corner(at.0), corner(at.1));
        Rect::new(x, y, x + side, y + side)
    }

    /// Where a pixel falls in a window, in points from its top-left corner.
    pub fn in_window(&self, window: &Rect, at: (f64, f64)) -> (f64, f64) {
        (
            (at.0 - window.left as f64) / self.scale,
            (at.1 - window.top as f64) / self.scale,
        )
    }
}

pub fn holds(r: &Rect, (x, y): (f64, f64)) -> bool {
    x >= r.left as f64 && x < r.right as f64 && y >= r.top as f64 && y < r.bottom as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORB: f64 = 88.0;
    const SIZE: (f64, f64) = (480.0, 520.0);

    /// A display right of the main one and a little higher, drawn at 150%, its taskbar below.
    fn second() -> Monitor {
        Monitor {
            name: r"\\.\DISPLAY2".into(),
            frame: Rect::new(1920, -200, 4480, 1240),
            work: Rect::new(1920, -200, 4480, 1168),
            scale: 1.5,
        }
    }

    #[test]
    fn the_orb_goes_back_where_it_was_left() {
        let m = second();
        for at in [(16.0, 60.0), (1600.0, 800.0), (16.0, 800.0), (1600.0, 60.0)] {
            let (window, way) = m.opening(at, ORB, SIZE);
            assert_eq!(m.to_corner(m.orb_corner(&window, way, ORB), ORB), at);
        }
    }

    #[test]
    fn the_window_opens_toward_the_middle_at_the_displays_scale() {
        let m = second();
        let way = |at| m.opening(at, ORB, SIZE).1;
        assert_eq!(way((16.0, 60.0)), (true, true));
        assert_eq!(way((1600.0, 60.0)), (false, true));
        assert_eq!(way((16.0, 800.0)), (true, false));
        assert_eq!(way((1600.0, 800.0)), (false, false));
        let (r, _) = m.opening((16.0, 60.0), ORB, SIZE);
        assert_eq!((r.right - r.left, r.bottom - r.top), (720, 780));
    }

    #[test]
    fn the_orb_never_leaves_the_work_area() {
        let m = second();
        for at in [(-500.0, -500.0), (0.0, 0.0), (9000.0, 9000.0)] {
            let (window, way) = m.opening(at, ORB, SIZE);
            let (x, y) = m.orb_corner(&window, way, ORB);
            assert!(x >= m.work.left && x + 132 <= m.work.right, "{at:?}: {x}");
            assert!(y >= m.work.top && y + 132 <= m.work.bottom, "{at:?}: {y}");
        }
    }

    #[test]
    fn a_drag_keeps_the_held_point_under_the_mouse_and_the_orb_on_the_display() {
        let m = second();
        let (window, way) = m.opening((16.0, 60.0), ORB, SIZE);
        assert_eq!(way, (true, true));
        // On the orb, in the window's bottom-right corner.
        let held = (440.0, 480.0);
        let to = |mouse| m.dragged(&window, mouse, held, way, ORB);
        assert_eq!(to((3000, 900)), (3000 - 660, 900 - 720));
        // Over the top: the orb stops at the edge, its window past it.
        let (_, y) = to((3000, -5000));
        assert_eq!(y + (780 - 132), m.work.top);
    }

    #[test]
    fn a_pixel_of_the_screen_is_a_point_of_the_window() {
        let m = second();
        let ring = m.square_around((3000.0, 400.0), 96.0);
        assert_eq!(ring, Rect::new(2928, 328, 3072, 472));
        assert_eq!(m.in_window(&ring, (3000.0, 400.0)), (48.0, 48.0));
        assert!(holds(&ring, (2928.0, 328.0)) && !holds(&ring, (3072.0, 400.0)));
    }
}
