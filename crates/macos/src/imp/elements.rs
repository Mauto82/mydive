//! Accessibility elements: reading one, finding the one at a point, and what it stands for.
//!
//! The app's controls as the model sees them are in ax.rs, built on these.

use std::ffi::c_void;

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::{CFURL, CFURLRef};
use mydive_core::platform::{UiTarget, WindowSig};

use super::apps::{app_path_of_pid, frontmost_application};
use super::ax;
use super::window_list::{front_window_owner, owner_at};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    fn AXUIElementCopyAttributeValue(
        element: CFTypeRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementSetMessagingTimeout(element: CFTypeRef, seconds: f32) -> i32;
    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    fn AXUIElementCopyElementAtPosition(
        element: CFTypeRef,
        x: f32,
        y: f32,
        out: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementGetPid(element: CFTypeRef, pid: *mut i32) -> i32;
    fn AXValueGetValue(value: CFTypeRef, the_type: u32, out: *mut c_void) -> bool;
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSCopyDefaultApplicationURLForURL(
        url: CFURLRef,
        roles: u32,
        err: *mut CFTypeRef,
    ) -> CFURLRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFilePathURL(alloc: CFTypeRef, url: CFURLRef, err: *mut CFTypeRef) -> CFURLRef;
}

/// How long an element may take to answer before a read gives up: an app that hangs must not stall
/// a step.
pub fn set_timeout(el: &CFType, seconds: f32) {
    unsafe { AXUIElementSetMessagingTimeout(el.as_CFTypeRef(), seconds) };
}

/// An app's element, whose reads wait at most `timeout` seconds.
pub fn of_app(pid: i32, timeout: f32) -> Option<CFType> {
    owned(unsafe { AXUIElementCreateApplication(pid) }, timeout)
}

fn system_wide(timeout: f32) -> Option<CFType> {
    owned(unsafe { AXUIElementCreateSystemWide() }, timeout)
}

fn owned(el: CFTypeRef, timeout: f32) -> Option<CFType> {
    if el.is_null() {
        return None;
    }
    let el = unsafe { CFType::wrap_under_create_rule(el) };
    set_timeout(&el, timeout);
    Some(el)
}

/// Copy one Accessibility attribute; `None` when absent or on error.
pub fn attr(element: CFTypeRef, name: &'static str) -> Option<CFType> {
    let mut value: CFTypeRef = std::ptr::null();
    let attr = CFString::from_static_string(name);
    let err =
        unsafe { AXUIElementCopyAttributeValue(element, attr.as_concrete_TypeRef(), &mut value) };
    (err == 0 && !value.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(value) })
}

pub fn role(el: CFTypeRef) -> Option<String> {
    attr(el, "AXRole")
        .and_then(|r| r.downcast::<CFString>())
        .map(|r| r.to_string())
}

/// The elements in an attribute that holds a list of them; none when it does not.
pub fn list(v: Option<CFType>) -> Vec<CFType> {
    let Some(items) = v.and_then(|v| v.downcast::<CFArray>()) else {
        return Vec::new();
    };
    let items: CFArray<*const c_void> =
        unsafe { CFArray::wrap_under_get_rule(items.as_concrete_TypeRef()) };
    items
        .iter()
        .map(|k| unsafe { CFType::wrap_under_get_rule(*k as CFTypeRef) })
        .collect()
}

pub fn children(el: CFTypeRef) -> Vec<CFType> {
    list(attr(el, "AXChildren"))
}

/// The value of an AXValue element that holds a C struct (a point, a size, a range).
pub fn struct_value<T: Default>(value: &CFType, kind: u32) -> Option<T> {
    let mut out = T::default();
    // SAFETY: the callers pair each AXValue kind with its own C struct.
    let ok = unsafe { AXValueGetValue(value.as_CFTypeRef(), kind, (&raw mut out).cast()) };
    ok.then_some(out)
}

/// The element and process that would get a click at (x, y): Accessibility's hit test, which
/// sees through the transparent full-screen windows of the Dock and Notification Center and
/// gives the frontmost app for its own menu bar.
pub fn at(x: f64, y: f64) -> Option<(CFType, i32)> {
    let sys = system_wide(0.5)?;
    let mut el: CFTypeRef = std::ptr::null();
    let err = unsafe {
        AXUIElementCopyElementAtPosition(sys.as_CFTypeRef(), x as f32, y as f32, &mut el)
    };
    if err != 0 || el.is_null() {
        return None;
    }
    let el = unsafe { CFType::wrap_under_create_rule(el) };
    let mut pid = 0;
    (unsafe { AXUIElementGetPid(el.as_CFTypeRef(), &mut pid) } == 0 && pid > 0).then_some((el, pid))
}

/// The app that gets a click at (x, y); the window list when the hit test fails.
pub fn app_at(x: f64, y: f64) -> Option<String> {
    let pid = match at(x, y) {
        Some((_, pid)) => pid,
        None => owner_at(x, y)?,
    };
    app_path_of_pid(pid)
}

pub fn opens_at(x: f64, y: f64) -> Option<String> {
    let (el, _) = at(x, y)?;
    opener_of(&item_path(&el)?)
}

pub fn menu_item_at(x: f64, y: f64) -> bool {
    at(x, y).is_some_and(|(el, _)| role(el.as_CFTypeRef()).as_deref() == Some("AXMenuItem"))
}

pub fn scroll_position(x: f64, y: f64, horizontal: bool) -> Option<f64> {
    let bar = if horizontal {
        "AXHorizontalScrollBar"
    } else {
        "AXVerticalScrollBar"
    };
    let (mut el, _) = at(x, y)?;
    for _ in 0..30 {
        if let Some(b) = attr(el.as_CFTypeRef(), bar) {
            return attr(b.as_CFTypeRef(), "AXValue")?
                .downcast::<CFNumber>()?
                .to_f64();
        }
        el = attr(el.as_CFTypeRef(), "AXParent")?;
    }
    None
}

pub fn button_at(x: f64, y: f64) -> Option<UiTarget> {
    let (mut el, pid) = at(x, y)?;
    // The hit test can give the text or the image inside a button (web pages, SwiftUI).
    for _ in 0..4 {
        if let Some((role, label, center)) = ax::button(&el) {
            return Some(UiTarget {
                app: app_path_of_pid(pid),
                center,
                role,
                label,
                question: None,
            });
        }
        el = attr(el.as_CFTypeRef(), "AXParent")?;
    }
    None
}

pub fn default_button() -> Option<UiTarget> {
    // The app that gets the keys, not ui_app: that one skips the hosts.
    let pid = frontmost_application()?.processIdentifier();
    let (role, label, center) = ax::default_button(pid)?;
    Some(UiTarget {
        app: app_path_of_pid(pid),
        center,
        role,
        label,
        question: None,
    })
}

pub fn selection_opens() -> Vec<String> {
    let Some((pid, _)) = front_window_owner() else {
        return Vec::new();
    };
    let Some(app) = of_app(pid, 0.3) else {
        return Vec::new();
    };
    // The focused element holds the selection, except while a menu is open (File > Open):
    // then the lists of the main window are searched (no window has the focus then).
    let mut holders: Vec<CFType> = attr(app.as_CFTypeRef(), "AXFocusedUIElement")
        .into_iter()
        .collect();
    if let Some(win) = attr(app.as_CFTypeRef(), "AXFocusedWindow")
        .or_else(|| attr(app.as_CFTypeRef(), "AXMainWindow"))
    {
        let mut queue = vec![win];
        let mut seen = 0;
        while let Some(el) = queue.pop() {
            seen += 1;
            if seen > 80 {
                break;
            }
            match role(el.as_CFTypeRef()).as_deref() {
                // Their children are the items, not more lists.
                Some("AXList" | "AXOutline" | "AXTable") => {
                    holders.push(el);
                    continue;
                }
                // Column view: each column is a list of its own.
                Some("AXBrowser") => holders.push(el.clone()),
                Some("AXWindow" | "AXSplitGroup" | "AXScrollArea" | "AXGroup" | "AXSheet") => {}
                _ => continue,
            }
            queue.extend(children(el.as_CFTypeRef()));
        }
    }
    let mut apps = Vec::new();
    for holder in holders {
        let selected = ["AXSelectedChildren", "AXSelectedRows"]
            .iter()
            .find_map(|a| attr(holder.as_CFTypeRef(), a));
        for e in list(selected).iter().take(64) {
            if let Some(app) = item_path(e).and_then(|p| opener_of(&p)) {
                apps.push(app);
            }
        }
    }
    apps
}

pub fn window_signature() -> Option<WindowSig> {
    let (pid, _) = front_window_owner()?;
    let app = of_app(pid, 0.2)?;
    let Some(win) = attr(app.as_CFTypeRef(), "AXFocusedWindow") else {
        return Some(WindowSig {
            pid,
            title: String::new(),
            sheets: 0,
        });
    };
    let title = attr(win.as_CFTypeRef(), "AXTitle")
        .and_then(|t| t.downcast::<CFString>())
        .map(|s| s.to_string())
        .unwrap_or_default();
    let sheets = children(win.as_CFTypeRef())
        .iter()
        .filter(|c| role(c.as_CFTypeRef()).as_deref() == Some("AXSheet"))
        .count() as u32;
    Some(WindowSig { pid, title, sheets })
}

pub fn focused_text() -> Option<(String, (usize, usize))> {
    let sys = system_wide(0.3)?;
    let el = attr(sys.as_CFTypeRef(), "AXFocusedUIElement")?;
    let value = attr(el.as_CFTypeRef(), "AXValue")?
        .downcast::<CFString>()?
        .to_string();
    let range = attr(el.as_CFTypeRef(), "AXSelectedTextRange")?;
    #[repr(C)]
    #[derive(Default)]
    struct CFRange {
        location: isize,
        length: isize,
    }
    const K_AX_VALUE_CFRANGE_TYPE: u32 = 4;
    let r: CFRange = struct_value(&range, K_AX_VALUE_CFRANGE_TYPE)?;
    (r.location >= 0 && r.length >= 0).then_some((value, (r.location as usize, r.length as usize)))
}

/// The path of an element's AXURL when it is a file. Finder hands out file reference URLs
/// (file:///.file/id=…), so the URL is turned into a path URL first.
fn file_url_path(el: CFTypeRef) -> Option<String> {
    let url = attr(el, "AXURL")?.downcast::<CFURL>()?;
    if !url.get_string().to_string().starts_with("file:") {
        return None;
    }
    let path_url = unsafe {
        CFURLCreateFilePathURL(
            std::ptr::null(),
            url.as_concrete_TypeRef(),
            std::ptr::null_mut(),
        )
    };
    if path_url.is_null() {
        return None;
    }
    let path_url = unsafe { CFURL::wrap_under_create_rule(path_url) };
    path_url
        .to_path()
        .map(|p| p.to_string_lossy().trim_end_matches('/').to_string())
}

/// Roles of the parts an item is made of in Finder (icon view: a group holding the image and the
/// name; list view: a row of cells) and in the Dock.
const ITEM_ROLES: [&str; 4] = ["AXGroup", "AXCell", "AXRow", "AXDockItem"];

/// The file or app an element stands for: its own AXURL, or that of the item it is part of (the
/// name under an icon, a cell of a list row). Only small item containers are searched, so a
/// click on an empty spot of a folder does not name a file in it.
fn item_path(el: &CFType) -> Option<String> {
    fn down(el: CFTypeRef, depth: u8) -> Option<String> {
        if let Some(p) = file_url_path(el) {
            return Some(p);
        }
        if depth == 0 || !role(el).is_some_and(|r| ITEM_ROLES.contains(&r.as_str())) {
            return None;
        }
        let kids = children(el);
        if kids.len() > 8 {
            return None;
        }
        kids.iter().find_map(|k| down(k.as_CFTypeRef(), depth - 1))
    }
    let mut cur = el.clone();
    for _ in 0..3 {
        if let Some(p) = down(cur.as_CFTypeRef(), 2) {
            return Some(p);
        }
        let parent = attr(cur.as_CFTypeRef(), "AXParent")?;
        if !role(parent.as_CFTypeRef()).is_some_and(|r| ITEM_ROLES.contains(&r.as_str())) {
            return None;
        }
        cur = parent;
    }
    None
}

/// The app that opening this file launches: an app bundle is its own, anything else opens in its
/// default app (an executable .command in Terminal).
fn opener_of(path: &str) -> Option<String> {
    if path.to_lowercase().ends_with(".app") {
        return Some(path.to_string());
    }
    let url = CFURL::from_path(path, false)?;
    let app = unsafe {
        LSCopyDefaultApplicationURLForURL(
            url.as_concrete_TypeRef(),
            0xFFFF_FFFF,
            std::ptr::null_mut(),
        )
    };
    if app.is_null() {
        return None;
    }
    let app = unsafe { CFURL::wrap_under_create_rule(app) };
    app.to_path()
        .map(|p| p.to_string_lossy().trim_end_matches('/').to_string())
}
