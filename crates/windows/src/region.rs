//! Rectangles of the screen: which part of a window shows under the ones above it.

#![cfg_attr(not(windows), allow(dead_code))]

/// Left, top, right, bottom; right and bottom are outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    pub fn intersect(&self, o: &Rect) -> Rect {
        Rect::new(
            self.left.max(o.left),
            self.top.max(o.top),
            self.right.min(o.right),
            self.bottom.min(o.bottom),
        )
    }

    /// What is left of this rectangle without `o`: at most four pieces.
    fn minus(&self, o: &Rect) -> Vec<Rect> {
        let cut = self.intersect(o);
        if cut.is_empty() {
            return vec![*self];
        }
        [
            Rect::new(self.left, self.top, self.right, cut.top),
            Rect::new(self.left, cut.bottom, self.right, self.bottom),
            Rect::new(self.left, cut.top, cut.left, cut.bottom),
            Rect::new(cut.right, cut.top, self.right, cut.bottom),
        ]
        .into_iter()
        .filter(|r| !r.is_empty())
        .collect()
    }
}

/// A window as the screenshot needs it.
#[derive(Debug, Clone, Copy)]
pub struct Shown {
    pub rect: Rect,
    /// Must not be in the picture.
    pub kept_out: bool,
    /// Nothing behind it shows through. A see-through window hides nothing: an overlay over the
    /// whole screen would otherwise uncover a window that must stay out.
    pub opaque: bool,
}

/// The parts of the screen to paint over, from the windows top to bottom.
pub fn to_cover(windows: &[Shown]) -> Vec<Rect> {
    let mut out = Vec::new();
    for (i, w) in windows.iter().enumerate().filter(|(_, w)| w.kept_out) {
        let mut left = vec![w.rect];
        for above in windows[..i].iter().filter(|a| a.opaque && !a.kept_out) {
            left = left.iter().flat_map(|r| r.minus(&above.rect)).collect();
        }
        out.extend(left);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(r: (i32, i32, i32, i32), kept_out: bool, opaque: bool) -> Shown {
        Shown {
            rect: Rect::new(r.0, r.1, r.2, r.3),
            kept_out,
            opaque,
        }
    }

    fn covered(ws: &[Shown], x: i32, y: i32) -> bool {
        to_cover(ws)
            .iter()
            .any(|r| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y))
    }

    #[test]
    fn a_kept_out_window_is_covered_only_where_it_shows() {
        let ws = [
            shown((50, 50, 100, 100), false, true),
            shown((0, 0, 80, 80), true, true),
        ];
        assert!(covered(&ws, 10, 10) && covered(&ws, 49, 79) && covered(&ws, 79, 49));
        assert!(
            !covered(&ws, 60, 60),
            "the window above stays in the picture"
        );
        assert!(!covered(&ws, 90, 10), "outside it nothing is painted");
    }

    #[test]
    fn a_see_through_window_uncovers_nothing() {
        let ws = [
            shown((0, 0, 500, 500), false, false),
            shown((0, 0, 80, 80), true, true),
        ];
        assert!(covered(&ws, 40, 40));
    }

    #[test]
    fn a_window_hidden_behind_another_needs_no_paint() {
        let ws = [
            shown((0, 0, 100, 100), false, true),
            shown((10, 10, 80, 80), true, true),
        ];
        assert!(to_cover(&ws).is_empty());
    }
}
