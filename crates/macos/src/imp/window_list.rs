//! The window server's list of windows, front to back, and what is read from it.

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_graphics::window::{
    CGWindowListOption, copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements,
    kCGWindowListOptionOnScreenOnly,
};
use std::ffi::c_void;

use super::apps::app_path_of_pid;

/// One window, as the window server describes it.
pub struct Window(CFDictionary<CFString, CFType>);

impl Window {
    pub fn int(&self, key: &'static str) -> Option<i64> {
        self.number(key)?.to_i64()
    }

    pub fn float(&self, key: &'static str) -> Option<f64> {
        self.number(key)?.to_f64()
    }

    pub fn text(&self, key: &'static str) -> Option<String> {
        let v = self.0.find(CFString::from_static_string(key))?;
        Some(v.downcast::<CFString>()?.to_string())
    }

    pub fn has(&self, key: &'static str) -> bool {
        self.0.contains_key(&CFString::from_static_string(key))
    }

    /// Whether a point, in global points, is in the window.
    fn contains(&self, x: f64, y: f64) -> Option<bool> {
        let bounds = self
            .0
            .find(CFString::from_static_string("kCGWindowBounds"))?
            .downcast::<CFDictionary>()?;
        // SAFETY: the window server's rectangles are dictionaries of numbers by name.
        let bounds =
            Window(unsafe { CFDictionary::wrap_under_get_rule(bounds.as_concrete_TypeRef()) });
        let (bx, by) = (bounds.float("X")?, bounds.float("Y")?);
        let (bw, bh) = (bounds.float("Width")?, bounds.float("Height")?);
        Some(x >= bx && y >= by && x < bx + bw && y < by + bh)
    }

    fn number(&self, key: &'static str) -> Option<CFNumber> {
        self.0
            .find(CFString::from_static_string(key))?
            .downcast::<CFNumber>()
    }
}

/// The windows `options` asks for, front to back; `None` when the window server gives no list.
pub fn windows(options: CGWindowListOption) -> Option<Vec<Window>> {
    let list = copy_window_info(options, kCGNullWindowID)?;
    let list: CFArray<*const c_void> =
        unsafe { CFArray::wrap_under_get_rule(list.as_concrete_TypeRef()) };
    // SAFETY: every item is a dictionary keyed by strings.
    let window =
        |item: *const c_void| Window(unsafe { CFDictionary::wrap_under_get_rule(item as _) });
    Some(list.iter().map(|item| window(*item)).collect())
}

/// The process that owns the frontmost normal window (layer 0: not a menu, the Dock or a floating
/// panel), leaving out `skip`'s windows.
pub fn front_window_pid(skip: i32) -> Option<i32> {
    for w in windows(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements)? {
        if w.int("kCGWindowLayer") != Some(0) {
            continue;
        }
        let pid = w.int("kCGWindowOwnerPID")? as i32;
        if pid != skip {
            return Some(pid);
        }
    }
    None
}

/// Owner pid and app path of the frontmost normal (layer 0) window.
pub fn front_window_owner() -> Option<(i32, Option<String>)> {
    let pid = front_window_pid(-1)?;
    Some((pid, app_path_of_pid(pid)))
}

/// The owner of the topmost normal (layer 0) window at a point.
pub fn owner_at(x: f64, y: f64) -> Option<i32> {
    windows(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements)?
        .iter()
        .find(|w| w.float("kCGWindowLayer") == Some(0.0) && w.contains(x, y) == Some(true))?
        .float("kCGWindowOwnerPID")
        .map(|p| p as i32)
}

/// Spotlight, when its panel is up: it floats above layer 0 and takes the keyboard.
pub fn keyboard_panel() -> Option<String> {
    windows(kCGWindowListOptionOnScreenOnly)?
        .iter()
        .filter(|w| {
            w.float("kCGWindowLayer").unwrap_or(0.0) > 0.0 && w.float("kCGWindowAlpha") != Some(0.0)
        })
        .filter_map(|w| app_path_of_pid(w.float("kCGWindowOwnerPID")? as i32))
        .find(|path| bundle_is(path, "Spotlight.app"))
}

fn bundle_is(path: &str, name: &str) -> bool {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .is_some_and(|b| b.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::bundle_is;

    #[test]
    fn a_bundle_is_told_by_its_name_alone() {
        let spotlight = "/System/Library/CoreServices/Spotlight.app";
        assert!(bundle_is(spotlight, "Spotlight.app"));
        assert!(bundle_is("/x/spotlight.app/", "Spotlight.app"));
        assert!(!bundle_is(
            "/x/Spotlight.app/Contents/Other.app",
            "Spotlight.app"
        ));
        assert!(!bundle_is("/x/NotSpotlight.app", "Spotlight.app"));
    }
}
