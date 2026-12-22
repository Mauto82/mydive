//! The open windows that are not on screen: on another desktop (Space), or minimised.
//!
//! The window list alone cannot tell them from the windows apps keep after closing them. The
//! window server can: a closed window is on no desktop. That question has no public API, so the
//! two functions are looked up at run time, and without them there is simply no list.

use std::collections::HashSet;
use std::ffi::c_void;

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_graphics::window::{
    copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements, kCGWindowListOptionAll,
};
use mydive_core::ui::{Elsewhere, OtherWindow};

type MainConnection = unsafe extern "C" fn() -> i32;
type ActiveSpace = unsafe extern "C" fn(i32) -> u64;
type SpacesForWindows = unsafe extern "C" fn(i32, i32, CFArrayRef) -> CFArrayRef;

/// Current, other and full-screen desktops.
const ALL_SPACES: i32 = 7;

struct WindowServer {
    connection: i32,
    active: ActiveSpace,
    spaces: SpacesForWindows,
}

impl WindowServer {
    fn get() -> Option<Self> {
        let find = |name: &std::ffi::CStr| {
            let f = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
            (!f.is_null()).then_some(f)
        };
        let main = find(c"CGSMainConnectionID")?;
        let active = find(c"CGSGetActiveSpace")?;
        let spaces = find(c"CGSCopySpacesForWindows")?;
        // SAFETY: the signatures every window manager uses for these (yabai, AltTab), unchanged
        // since macOS 10.
        unsafe {
            Some(Self {
                connection: std::mem::transmute::<*mut c_void, MainConnection>(main)(),
                active: std::mem::transmute::<*mut c_void, ActiveSpace>(active),
                spaces: std::mem::transmute::<*mut c_void, SpacesForWindows>(spaces),
            })
        }
    }

    fn active(&self) -> i64 {
        unsafe { (self.active)(self.connection) as i64 }
    }

    /// The desktops a window is on; none when it was closed.
    fn spaces_of(&self, window: i64) -> Vec<i64> {
        let ids = CFArray::from_CFTypes(&[CFNumber::from(window)]);
        let list = unsafe { (self.spaces)(self.connection, ALL_SPACES, ids.as_concrete_TypeRef()) };
        if list.is_null() {
            return Vec::new();
        }
        let list: CFArray<CFNumber> = unsafe { CFArray::wrap_under_create_rule(list) };
        list.iter().filter_map(|n| n.to_i64()).collect()
    }
}

/// The titled windows of ordinary apps that are not on screen. `app_name` gives an app's name, or
/// `None` for one to leave out (not an ordinary app, or kept out of the screenshots).
pub fn windows_elsewhere(app_name: &dyn Fn(i32) -> Option<String>) -> Vec<OtherWindow> {
    let Some(server) = WindowServer::get() else {
        return Vec::new();
    };
    let Some(list) = copy_window_info(
        kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    ) else {
        return Vec::new();
    };
    let list: CFArray<*const c_void> =
        unsafe { CFArray::wrap_under_get_rule(list.as_concrete_TypeRef()) };
    // The desktops in view: the active one, and with several displays those of the windows on
    // screen (each display has its own).
    let mut in_view = HashSet::from([server.active()]);
    let mut off = Vec::new();
    for item in list.iter() {
        let dict: CFDictionary<CFString, CFType> =
            unsafe { CFDictionary::wrap_under_get_rule(*item as _) };
        let get = |k: &'static str| dict.find(CFString::from_static_string(k));
        let num = |k: &'static str| {
            get(k)
                .and_then(|v| v.downcast::<CFNumber>())
                .and_then(|n| n.to_i64())
        };
        if num("kCGWindowLayer") != Some(0) {
            continue;
        }
        let (Some(pid), Some(id)) = (num("kCGWindowOwnerPID"), num("kCGWindowNumber")) else {
            continue;
        };
        if get("kCGWindowIsOnscreen").is_some() {
            // One on every desktop at once says nothing about which are in view.
            if let [space] = server.spaces_of(id)[..] {
                in_view.insert(space);
            }
            continue;
        }
        // Helper windows (tooltips, a tab strip) have no title.
        let title = get("kCGWindowName")
            .and_then(|v| v.downcast::<CFString>())
            .map(|t| t.to_string())
            .filter(|t| !t.trim().is_empty());
        let (Some(title), Some(app)) = (title, app_name(pid as i32)) else {
            continue;
        };
        if let [space] = server.spaces_of(id)[..] {
            off.push((space, app, title));
        }
    }
    off.into_iter()
        .map(|(space, app, title)| OtherWindow {
            app,
            title,
            place: if in_view.contains(&space) {
                Elsewhere::Minimised
            } else {
                Elsewhere::OtherDesktop
            },
        })
        .collect()
}
