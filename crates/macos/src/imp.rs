use std::collections::HashMap;
use std::ffi::c_void;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::{CFURL, CFURLRef};
use core_graphics::display::CGDisplay;
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGKeyCode, CGMouseButton, EventField,
    ScrollEventUnit,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_graphics::image::CGImage;
use core_graphics::window::{
    copy_window_info, create_image_from_array, kCGNullWindowID, kCGWindowImageDefault,
    kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly,
};
use image::RgbaImage;
use mydive_core::Notice;
use mydive_core::action::Button;
use mydive_core::executor::Confirmer;
use mydive_core::platform::{Display, Platform, UiTarget, WindowSig, bundle_name};
use mydive_core::ui::{MenuItem, UiView};
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSPasteboard, NSPasteboardTypeString, NSRunningApplication,
    NSWorkspace,
};

mod ax;
mod desktops;
mod inputs;
pub use inputs::{Input, audio_inputs};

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
    fn AXIsProcessTrusted() -> bool;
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

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// The permissions mydive needs, for the process that runs it (or the app that launched it).
#[derive(Debug, Clone, Copy)]
pub struct Permissions {
    pub accessibility: bool,
    pub screen_recording: bool,
}

pub fn permissions() -> Permissions {
    unsafe {
        Permissions {
            accessibility: AXIsProcessTrusted(),
            screen_recording: CGPreflightScreenCaptureAccess(),
        }
    }
}

/// Shows the system prompt for Screen Recording (once per app); returns whether it is granted.
pub fn request_screen_capture() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

/// Hands the keyboard to the app whose window is in front, as a click on that window would: a
/// click in myDive's floating HUD makes myDive the active app, and a run should start where the
/// user was. NSApplication deactivate left myDive active (VM, macOS 27). Main thread only.
pub fn give_keys_to_front_app() {
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return;
    };
    let Some(pid) = front_window_pid(std::process::id() as i32) else {
        return;
    };
    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
        return;
    };
    let me = objc2_app_kit::NSApplication::sharedApplication(mtm);
    // macOS 14+ activates cooperatively: the active app yields first.
    if objc2::runtime::NSObjectProtocol::respondsToSelector(
        &*me,
        objc2::sel!(yieldActivationToApplication:),
    ) {
        me.yieldActivationToApplication(&app);
    }
    app.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
}

/// What the right Option key (hold to talk) is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKey {
    Down,
    Up,
    /// Another key, modifier or click while it is down: it is being used as a modifier.
    Other,
}

/// Whether a flagsChanged event is the right Option key, and if so whether it is now down. Read
/// from the device bit for the right Option key (NX_DEVICERALTKEYMASK), not the Option flag: that
/// one stays set while the left key is held, and the right key's release was missed.
pub fn right_option(key_code: u16, raw_flags: usize) -> Option<bool> {
    const RIGHT_OPTION: u16 = 61;
    const NX_DEVICERALTKEYMASK: usize = 0x40;
    (key_code == RIGHT_OPTION).then_some(raw_flags & NX_DEVICERALTKEYMASK != 0)
}

/// Calls `on` when the right Option key goes down or up, in any app, and when another key,
/// modifier or click comes while it is down: the hold-to-talk key. Right Option only (key code
/// 61): myDive's own synthetic keys use the left one (58), so a run never presses it. Needs
/// Accessibility, like the rest of myDive. Main thread only; the watch lasts as long as the app.
pub fn watch_right_option(on: impl Fn(OptionKey) + 'static) {
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
    use std::cell::Cell;
    use std::ptr::NonNull;
    let held = Cell::new(false);
    let seen = move |e: &NSEvent| {
        if e.r#type() == NSEventType::FlagsChanged
            && let Some(down) = right_option(e.keyCode(), e.modifierFlags().0)
        {
            if down != held.get() {
                held.set(down);
                on(if down { OptionKey::Down } else { OptionKey::Up });
            }
        } else if held.get() {
            on(OptionKey::Other);
        }
    };
    let seen = std::rc::Rc::new(seen);
    let mask = NSEventMask::FlagsChanged
        | NSEventMask::KeyDown
        | NSEventMask::LeftMouseDown
        | NSEventMask::RightMouseDown
        | NSEventMask::OtherMouseDown;
    // Global: other apps are active. Local: myDive itself is (the user clicked the orb).
    let global = {
        let seen = seen.clone();
        block2::RcBlock::new(move |e: NonNull<NSEvent>| seen(unsafe { e.as_ref() }))
    };
    let local = block2::RcBlock::new(move |e: NonNull<NSEvent>| -> *mut NSEvent {
        seen(unsafe { e.as_ref() });
        e.as_ptr()
    });
    let g = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global);
    let l = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) };
    std::mem::forget((g, l, global));
}

/// Keeps a window (the orb) on every desktop (Space), over full-screen apps too, and out of
/// Mission Control and cmd-` cycling. `ns_window` is the window's NSWindow. Main thread only.
pub fn float_everywhere(ns_window: *mut c_void) {
    use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior as B};
    let Some(window) = (unsafe { (ns_window as *const NSWindow).as_ref() }) else {
        return;
    };
    window.setCollectionBehavior(
        window.collectionBehavior()
            | B::CanJoinAllSpaces
            | B::FullScreenAuxiliary
            | B::Stationary
            | B::IgnoresCycle,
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
    (right, bottom): (f64, f64),
    orb: f64,
    (w, h): (f64, f64),
) -> Option<(bool, bool)> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSScreen, NSWindow};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    let mtm = MainThreadMarker::new()?;
    let window = unsafe { (ns_window as *const NSWindow).as_ref() }?;
    let screens = NSScreen::screens(mtm);
    let display = screens
        .iter()
        .find(|s| !screen.is_empty() && s.localizedName().to_string() == screen)
        .or_else(|| screens.firstObject())?;
    // Cocoa: points, y upward from the bottom of the main display.
    let (f, v) = (display.frame(), display.visibleFrame());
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
    window.setFrame_display(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)), true);
    Some((left, up))
}

/// Centres a `size`-point square window on (x, y), in Core Graphics' global points (top-left
/// origin of the main display, y downward, the frame the model's coordinates are converted to).
/// Guide mode's mark. Main thread only.
pub fn center_window_at(ns_window: *mut c_void, (x, y): (f64, f64), size: f64) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSScreen, NSWindow};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(window) = (unsafe { (ns_window as *const NSWindow).as_ref() }) else {
        return;
    };
    // Cocoa counts y upward from the bottom of the main display (the first screen).
    let Some(main) = NSScreen::screens(mtm).firstObject() else {
        return;
    };
    let h = main.frame().size.height;
    let origin = NSPoint::new(x - size / 2.0, h - y - size / 2.0);
    window.setFrame_display(NSRect::new(origin, NSSize::new(size, size)), true);
    // Above the Dock (20) and open menus (101): the spot can be a Dock icon or a menu item.
    window.setLevel(102);
}

/// Where (x, y), in Core Graphics' global points, falls in a window: points from its top-left
/// corner, or None when outside it. Main thread only.
pub fn point_in_window(ns_window: *mut c_void, (x, y): (f64, f64)) -> Option<(f64, f64)> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSScreen, NSWindow};
    let mtm = MainThreadMarker::new()?;
    let window = unsafe { (ns_window as *const NSWindow).as_ref() }?;
    let h = NSScreen::screens(mtm).firstObject()?.frame().size.height;
    let f = window.frame();
    let (lx, ly) = (x - f.origin.x, (h - y) - f.origin.y);
    (lx >= 0.0 && ly >= 0.0 && lx < f.size.width && ly < f.size.height)
        .then_some((lx, f.size.height - ly))
}

/// Where the orb is, for the store: given the window's frame and which way it opens (the orb in
/// that corner), the display that holds the orb's centre, by its localizedName (the name
/// place_window looks for), and the orb's distance from that display's right and bottom edges,
/// in points. Main thread only.
pub fn orb_place(
    ns_window: *mut c_void,
    (left, up): (bool, bool),
    orb: f64,
) -> Option<(f64, f64, String)> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSScreen, NSWindow};
    let mtm = MainThreadMarker::new()?;
    let window = unsafe { (ns_window as *const NSWindow).as_ref() }?;
    let f = window.frame();
    let orb_x = if left {
        f.origin.x + f.size.width - orb
    } else {
        f.origin.x
    };
    let orb_y = if up {
        f.origin.y
    } else {
        f.origin.y + f.size.height - orb
    };
    let (cx, cy) = (orb_x + orb / 2.0, orb_y + orb / 2.0);
    let screens = NSScreen::screens(mtm);
    let display = screens
        .iter()
        .find(|s| {
            let d = s.frame();
            cx >= d.origin.x
                && cx < d.origin.x + d.size.width
                && cy >= d.origin.y
                && cy < d.origin.y + d.size.height
        })
        .or_else(|| window.screen())
        .or_else(|| screens.firstObject())?;
    let d = display.frame();
    Some((
        (d.origin.x + d.size.width - orb_x - orb).max(0.0),
        (orb_y - d.origin.y).max(0.0),
        display.localizedName().to_string(),
    ))
}

/// An app's name in every language it ships (CFBundleDisplayName and CFBundleName), lowercase:
/// from Contents/Resources/InfoPlist.loctable (Apple's apps since macOS 14), else from the
/// InfoPlist.strings of each .lproj (Safari and older apps).
fn localized_names(app: &std::path::Path) -> Vec<String> {
    let res = app.join("Contents/Resources");
    let keys = ["CFBundleDisplayName", "CFBundleName"];
    let mut out = Vec::new();
    let mut add = |d: &plist::Dictionary| {
        for k in keys {
            if let Some(v) = d.get(k).and_then(|v| v.as_string()) {
                out.push(v.to_lowercase());
            }
        }
    };
    if let Ok(plist::Value::Dictionary(table)) =
        plist::Value::from_file(res.join("InfoPlist.loctable"))
    {
        for lang in table.values() {
            if let Some(d) = lang.as_dictionary() {
                add(d);
            }
        }
    } else if let Ok(dirs) = std::fs::read_dir(&res) {
        for e in dirs.flatten() {
            let strings = e.path().join("InfoPlist.strings");
            // Binary or XML plists only: old-style text .strings are skipped.
            if let Ok(plist::Value::Dictionary(d)) = plist::Value::from_file(&strings) {
                add(&d);
            }
        }
    }
    out
}

/// The user's first preferred language, as macOS lists them ("it-IT", "en"); empty if none.
pub fn preferred_language() -> String {
    objc2_foundation::NSLocale::preferredLanguages()
        .firstObject()
        .map(|l| l.to_string())
        .unwrap_or_default()
}

/// Whether the left mouse button is down now, anywhere: the end of a window drag.
pub fn left_mouse_down() -> bool {
    objc2_app_kit::NSEvent::pressedMouseButtons() & 1 != 0
}

/// Where the mouse is over a window, in points from its top-left corner. Main thread only.
pub fn cursor_in_window(ns_window: *mut c_void) -> Option<(f64, f64)> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSWindow};
    MainThreadMarker::new()?;
    let window = unsafe { (ns_window as *const NSWindow).as_ref() }?;
    let at = NSEvent::mouseLocation();
    let f = window.frame();
    Some((at.x - f.origin.x, f.origin.y + f.size.height - at.y))
}

/// The major macOS version (26 for macOS 26).
pub fn os_major() -> u32 {
    objc2_foundation::NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion as u32
}

/// The process that owns the frontmost normal window (layer 0: not a menu, the Dock or a floating
/// panel), leaving out `skip`'s windows.
fn front_window_pid(skip: i32) -> Option<i32> {
    let list = copy_window_info(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    )?;
    let list: CFArray<*const c_void> =
        unsafe { CFArray::wrap_under_get_rule(list.as_concrete_TypeRef()) };
    for item in list.iter() {
        let dict: CFDictionary<CFString, CFType> =
            unsafe { CFDictionary::wrap_under_get_rule(*item as _) };
        let num = |k: &'static str| {
            dict.find(CFString::from_static_string(k))
                .and_then(|v| v.downcast::<CFNumber>())
                .and_then(|n| n.to_i64())
        };
        if num("kCGWindowLayer") != Some(0) {
            continue;
        }
        let pid = num("kCGWindowOwnerPID")? as i32;
        if pid != skip {
            return Some(pid);
        }
    }
    None
}

/// The executables from `pid` up to launchd, nearest first, from the kernel: the path of each
/// process's executable image and its parent's pid. Never argv[0], which a process chooses (`ps`
/// shows it as `comm`), so a program cannot pass for Terminal or Claude.
pub fn ancestors(pid: i32) -> Vec<String> {
    let mut chain = Vec::new();
    let mut pid = pid;
    while pid > 1 && chain.len() < 64 {
        let Some(path) = exe_of(pid) else { break };
        chain.push(path);
        let Some(ppid) = parent_of(pid) else { break };
        pid = ppid;
    }
    chain
}

/// The path of a process's executable, from the kernel.
pub fn exe_of(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is as large as the size passed.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    String::from_utf8(buf).ok()
}

fn parent_of(pid: i32) -> Option<i32> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: info is a proc_bsdinfo of the size passed.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (n == size).then_some(info.pbi_ppid as i32)
}

/// The .app bundles in a chain of executables, nearest first: "/Applications/Claude.app" for
/// ".../Claude.app/Contents/Frameworks/Claude Helper.app/...".
pub fn apps_in(chain: &[String]) -> Vec<String> {
    let mut apps: Vec<String> = chain
        .iter()
        .filter_map(|c| c.find(".app/").map(|i| c[..i + 4].to_string()))
        .collect();
    apps.dedup();
    apps
}

/// The apps myDive runs inside, and its own executable when it is not in a bundle (development
/// builds).
fn own_hosts() -> Vec<String> {
    let mut apps = apps_in(&ancestors(std::process::id() as i32));
    if let Ok(exe) = std::env::current_exe() {
        let exe = exe.to_string_lossy().into_owned();
        if !exe.contains(".app/") {
            apps.push(exe);
        }
    }
    apps.dedup();
    apps
}

pub struct MacPlatform {
    /// host_apps, read once: the parent processes do not change during a run.
    hosts: OnceLock<Vec<String>>,
    /// Apps the user keeps out of every screenshot (bundle names, lowercase, with .app).
    hidden: Vec<String>,
    /// The controls of the last ui_view, by number.
    controls: Mutex<HashMap<u32, ax::Held>>,
}

impl MacPlatform {
    pub fn new() -> Self {
        Self {
            hosts: OnceLock::new(),
            hidden: Vec::new(),
            controls: Mutex::new(HashMap::new()),
        }
    }

    /// Keep these apps out of every screenshot, as well as the apps running myDive: "1Password",
    /// "Messages.app" or a path to the .app.
    pub fn hiding(mut self, apps: &[String]) -> Self {
        self.hidden = apps
            .iter()
            .map(|a| {
                let name = a.trim_end_matches('/').rsplit('/').next().unwrap_or(a);
                let name = name.to_lowercase();
                if name.ends_with(".app") {
                    name
                } else {
                    format!("{name}.app")
                }
            })
            .collect();
        self
    }

    /// The apps running myDive, plus `extra`: the apps behind a client of the myDive app's MCP
    /// socket (their chat or shell must stay out of the screenshots and out of reach, as when
    /// they start the server themselves).
    pub fn with_hosts(self, extra: &[String]) -> Self {
        let mut hosts = own_hosts();
        hosts.extend(extra.iter().cloned());
        hosts.dedup();
        let _ = self.hosts.set(hosts);
        self
    }

    fn hosts(&self) -> &[String] {
        self.hosts.get_or_init(own_hosts)
    }

    /// The screen without the windows of the apps running myDive (its own window and HUD, the
    /// terminal or the Claude app that started it) and of the apps the user hid: the model does
    /// not need them, and they show the user's own chat or shell. None when none of them has a
    /// window on screen, so the plain capture runs.
    /// The windows in `bounds` (global points) without the hosts' and the hidden apps'. With
    /// `only_if_hiding`, `None` when nothing is hidden: the caller takes the faster capture.
    fn capture_windows(&self, bounds: CGRect, only_if_hiding: bool) -> Option<RgbaImage> {
        let hosts = self.hosts();
        let me = std::process::id() as i32;
        let list = copy_window_info(kCGWindowListOptionOnScreenOnly, kCGNullWindowID)?;
        let list: CFArray<*const c_void> =
            unsafe { CFArray::wrap_under_get_rule(list.as_concrete_TypeRef()) };
        let mut hidden_pid: HashMap<i32, bool> = HashMap::new();
        let mut keep: Vec<*const c_void> = Vec::new();
        let mut dropped = false;
        for item in list.iter() {
            let dict: CFDictionary<CFString, CFType> =
                unsafe { CFDictionary::wrap_under_get_rule(*item as _) };
            let num = |k: &'static str| {
                dict.find(CFString::from_static_string(k))
                    .and_then(|v| v.downcast::<CFNumber>())
                    .and_then(|n| n.to_i64())
            };
            let (Some(pid), Some(id)) = (num("kCGWindowOwnerPID"), num("kCGWindowNumber")) else {
                continue;
            };
            let pid = pid as i32;
            let hide = *hidden_pid.entry(pid).or_insert_with(|| {
                pid == me
                    || app_path_of_pid(pid).is_some_and(|p| {
                        hosts.iter().any(|h| h.trim_end_matches('/') == p)
                            || self.hidden.contains(&bundle_name(&p))
                    })
            });
            if hide {
                dropped = true;
            } else {
                // A CFArray of window ids holds the numbers themselves, not pointers.
                keep.push(id as usize as *const c_void);
            }
        }
        if only_if_hiding && !dropped {
            return None;
        }
        let image =
            create_image_from_array(bounds, CFArray::from_copyable(&keep), kCGWindowImageDefault)?;
        rgba_of(&image)
    }
}

/// A CGImage in the window server's BGRA layout as RGBA, dropping each row's padding.
fn rgba_of(image: &CGImage) -> Option<RgbaImage> {
    let (w, h, row) = (image.width(), image.height(), image.bytes_per_row());
    if image.bits_per_pixel() != 32 || row < w * 4 {
        return None;
    }
    let data = image.data();
    let bytes = data.bytes();
    let mut buf = Vec::with_capacity(w * h * 4);
    for line in bytes.chunks_exact(row).take(h) {
        for px in line[..w * 4].chunks_exact(4) {
            buf.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    RgbaImage::from_raw(w as u32, h as u32, buf)
}

impl Default for MacPlatform {
    fn default() -> Self {
        Self::new()
    }
}

fn source() -> Result<CGEventSource> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|_| anyhow!("cannot create a CGEventSource"))
}

fn post(ev: CGEvent) {
    ev.post(CGEventTapLocation::HID);
}

const MODIFIERS: [(&str, CGKeyCode, CGEventFlags); 5] = [
    ("command", 55, CGEventFlags::CGEventFlagCommand),
    ("shift", 56, CGEventFlags::CGEventFlagShift),
    ("option", 58, CGEventFlags::CGEventFlagAlternate),
    ("ctrl", 59, CGEventFlags::CGEventFlagControl),
    ("fn", 63, CGEventFlags::CGEventFlagSecondaryFn),
];

fn modifier(name: &str) -> Option<(CGKeyCode, CGEventFlags)> {
    MODIFIERS.iter().find(|m| m.0 == name).map(|m| (m.1, m.2))
}

/// Virtual key codes (US positions, as the spike's pyautogui used).
fn key_code(name: &str) -> Option<CGKeyCode> {
    Some(match name {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "=" | "+" => 24,
        "9" => 25,
        "7" => 26,
        "-" => 27,
        "8" => 28,
        "0" => 29,
        "]" => 30,
        "o" => 31,
        "u" => 32,
        "[" => 33,
        "i" => 34,
        "p" => 35,
        "enter" => 36,
        "l" => 37,
        "j" => 38,
        "'" => 39,
        "k" => 40,
        ";" => 41,
        "\\" => 42,
        "," => 43,
        "/" => 44,
        "n" => 45,
        "m" => 46,
        "." => 47,
        "tab" => 48,
        "space" | " " => 49,
        "`" => 50,
        "backspace" => 51,
        "esc" => 53,
        "capslock" => 57,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        "f13" => 105,
        "f14" => 107,
        "f15" => 113,
        "f16" => 106,
        "f17" => 64,
        "f18" => 79,
        "f19" => 80,
        "f20" => 90,
        "home" => 115,
        "pageup" => 116,
        "delete" => 117,
        "end" => 119,
        "pagedown" => 121,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        _ => return None,
    })
}

/// Navigation keys carry the fn flag, arrows also the numeric-pad flag, like a real keyboard:
/// without them shift+Down did not select.
fn key_flags(name: &str) -> CGEventFlags {
    let mut f = CGEventFlags::CGEventFlagNull;
    if [
        "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "delete",
    ]
    .contains(&name)
    {
        f |= CGEventFlags::CGEventFlagSecondaryFn;
    }
    if ["up", "down", "left", "right"].contains(&name) {
        f |= CGEventFlags::CGEventFlagNumericPad;
    }
    f
}

fn hold_flags(hold: &[String]) -> CGEventFlags {
    hold.iter()
        .filter_map(|h| modifier(h))
        .fold(CGEventFlags::CGEventFlagNull, |f, m| f | m.1)
}

impl MacPlatform {
    fn key_event(&self, code: CGKeyCode, down: bool, flags: CGEventFlags) -> Result<()> {
        let ev = CGEvent::new_keyboard_event(source()?, code, down)
            .map_err(|_| anyhow!("keyboard event"))?;
        ev.set_flags(flags);
        post(ev);
        sleep(Duration::from_millis(10));
        Ok(())
    }

    fn mods_down(&self, hold: &[String]) -> Result<CGEventFlags> {
        let mut flags = CGEventFlags::CGEventFlagNull;
        for h in hold {
            let (code, f) = modifier(h).ok_or_else(|| anyhow!("not a modifier: {h}"))?;
            flags |= f;
            self.key_event(code, true, flags)?;
        }
        Ok(flags)
    }

    fn mods_up(&self, hold: &[String]) -> Result<()> {
        let mut flags = hold_flags(hold);
        for h in hold.iter().rev() {
            let (code, f) = modifier(h).ok_or_else(|| anyhow!("not a modifier: {h}"))?;
            flags.remove(f);
            self.key_event(code, false, flags)?;
        }
        Ok(())
    }

    fn mouse_event(
        &self,
        kind: CGEventType,
        at: CGPoint,
        button: CGMouseButton,
        clicks: i64,
        flags: CGEventFlags,
    ) -> Result<()> {
        let ev = CGEvent::new_mouse_event(source()?, kind, at, button)
            .map_err(|_| anyhow!("mouse event"))?;
        if clicks > 0 {
            ev.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, clicks);
        }
        ev.set_flags(flags);
        post(ev);
        Ok(())
    }

    fn cursor(&self) -> Result<CGPoint> {
        Ok(CGEvent::new(source()?)
            .map_err(|_| anyhow!("cannot read the mouse position"))?
            .location())
    }

    /// Owner pid and app path of the frontmost normal (layer 0) window.
    fn front_window_owner(&self) -> Option<(i32, Option<String>)> {
        let pid = front_window_pid(-1)?;
        Some((pid, app_path_of_pid(pid)))
    }

    /// The app whose controls and menus the model works with: the active app, the one whose menu
    /// bar is shown (Freeform's welcome window is not a normal window, so the front window was
    /// TextEdit's behind it); the front window's app when the active one stays out of view.
    fn ui_app(&self) -> Option<(i32, Option<String>)> {
        if let Some(app) = frontmost_application() {
            let pid = app.processIdentifier();
            let path = app_path_of_pid(pid);
            if !self.kept_out(pid, path.as_deref()) {
                return Some((pid, path));
            }
        }
        self.front_window_owner()
    }

    /// An app whose windows stay out of the screenshots: myDive, its hosts, the hidden apps.
    fn kept_out(&self, pid: i32, path: Option<&str>) -> bool {
        pid == std::process::id() as i32
            || path.is_some_and(|p| {
                self.hosts().iter().any(|h| h.trim_end_matches('/') == p)
                    || self.hidden.contains(&bundle_name(p))
            })
    }
}

impl MacPlatform {
    /// The element and process that would get a click at (x, y): Accessibility's hit test, which
    /// sees through the transparent full-screen windows of the Dock and Notification Center and
    /// gives the frontmost app for its own menu bar.
    fn element_at(&self, x: f64, y: f64) -> Option<(CFType, i32)> {
        let sys = unsafe { AXUIElementCreateSystemWide() };
        if sys.is_null() {
            return None;
        }
        let sys = unsafe { CFType::wrap_under_create_rule(sys) };
        unsafe { AXUIElementSetMessagingTimeout(sys.as_CFTypeRef(), 0.5) };
        let mut el: CFTypeRef = std::ptr::null();
        let err = unsafe {
            AXUIElementCopyElementAtPosition(sys.as_CFTypeRef(), x as f32, y as f32, &mut el)
        };
        if err != 0 || el.is_null() {
            return None;
        }
        let el = unsafe { CFType::wrap_under_create_rule(el) };
        let mut pid = 0;
        (unsafe { AXUIElementGetPid(el.as_CFTypeRef(), &mut pid) } == 0 && pid > 0)
            .then_some((el, pid))
    }

    /// Fallback when the hit test fails: the owner of the topmost normal (layer 0) window there.
    fn layer0_owner_at(&self, x: f64, y: f64) -> Option<i32> {
        let list = copy_window_info(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        )?;
        let list: CFArray<*const c_void> =
            unsafe { CFArray::wrap_under_get_rule(list.as_concrete_TypeRef()) };
        for item in list.iter() {
            let dict: CFDictionary<CFString, CFType> =
                unsafe { CFDictionary::wrap_under_get_rule(*item as _) };
            let get = |k: &'static str| dict.find(CFString::from_static_string(k));
            let num = |v: Option<_>| {
                v.and_then(|v: core_foundation::base::ItemRef<'_, CFType>| v.downcast::<CFNumber>())
                    .and_then(|n| n.to_f64())
            };
            if num(get("kCGWindowLayer")) != Some(0.0) {
                continue;
            }
            let Some(bounds) = get("kCGWindowBounds").and_then(|v| v.downcast::<CFDictionary>())
            else {
                continue;
            };
            let bounds: CFDictionary<CFString, CFType> =
                unsafe { CFDictionary::wrap_under_get_rule(bounds.as_concrete_TypeRef()) };
            let f = |k: &'static str| num(bounds.find(CFString::from_static_string(k)));
            let (Some(bx), Some(by), Some(bw), Some(bh)) =
                (f("X"), f("Y"), f("Width"), f("Height"))
            else {
                continue;
            };
            if x >= bx && y >= by && x < bx + bw && y < by + bh {
                return num(get("kCGWindowOwnerPID")).map(|p| p as i32);
            }
        }
        None
    }
}

/// NSWorkspace's active app. It learns of a change from a notification its run loop delivers: a
/// process that never runs one (the CLI) kept the app that was active at the first call, Terminal,
/// for the whole run, and every keystroke into Freeform was refused (VM, 2026-12-22). One pass of
/// the main run loop, when called there, brings it up to date. The app runs its run loop anyway.
/// Keeps the main run loop turning until `done`, for a process whose work runs on other threads
/// (the CLI's MCP server): NSWorkspace's active app is updated only through it. Main thread only.
pub fn run_main_loop_until(done: impl Fn() -> bool) {
    while !done() {
        unsafe {
            core_foundation::runloop::CFRunLoopRunInMode(
                core_foundation::runloop::kCFRunLoopDefaultMode,
                0.1,
                0,
            )
        };
        // With no source attached the call returns at once.
        sleep(Duration::from_millis(50));
    }
}

fn frontmost_application() -> Option<objc2::rc::Retained<NSRunningApplication>> {
    if objc2::MainThreadMarker::new().is_some() {
        unsafe {
            core_foundation::runloop::CFRunLoopRunInMode(
                core_foundation::runloop::kCFRunLoopDefaultMode,
                0.0,
                0,
            )
        };
    }
    NSWorkspace::sharedWorkspace().frontmostApplication()
}

fn app_path_of_pid(pid: i32) -> Option<String> {
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    let url = app.bundleURL().or_else(|| app.executableURL())?;
    url.path().map(|p| p.to_string())
}

fn bundle_is(path: &str, name: &str) -> bool {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .is_some_and(|b| b.eq_ignore_ascii_case(name))
}

fn role(el: CFTypeRef) -> Option<String> {
    ax_attr(el, "AXRole")
        .and_then(|r| r.downcast::<CFString>())
        .map(|r| r.to_string())
}

fn ax_children(el: CFTypeRef) -> Vec<CFType> {
    let Some(kids) = ax_attr(el, "AXChildren").and_then(|c| c.downcast::<CFArray>()) else {
        return Vec::new();
    };
    let kids: CFArray<*const c_void> =
        unsafe { CFArray::wrap_under_get_rule(kids.as_concrete_TypeRef()) };
    kids.iter()
        .map(|k| unsafe { CFType::wrap_under_get_rule(*k as CFTypeRef) })
        .collect()
}

/// The path of an element's AXURL when it is a file. Finder hands out file reference URLs
/// (file:///.file/id=…), so the URL is turned into a path URL first.
fn file_url_path(el: CFTypeRef) -> Option<String> {
    let url = ax_attr(el, "AXURL")?.downcast::<CFURL>()?;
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
        let kids = ax_children(el);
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
        let parent = ax_attr(cur.as_CFTypeRef(), "AXParent")?;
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

/// Copy one Accessibility attribute; `None` when absent or on error.
fn ax_attr(element: CFTypeRef, name: &'static str) -> Option<CFType> {
    let mut value: CFTypeRef = std::ptr::null();
    let attr = CFString::from_static_string(name);
    let err =
        unsafe { AXUIElementCopyAttributeValue(element, attr.as_concrete_TypeRef(), &mut value) };
    (err == 0 && !value.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(value) })
}

impl Platform for MacPlatform {
    fn ui_view(&self) -> Option<UiView> {
        let mut held = self.controls.lock().unwrap();
        held.clear();
        let (pid, path) = self.ui_app()?;
        // Its controls would show what its windows do: the screenshot leaves those out.
        if self.kept_out(pid, path.as_deref()) {
            return None;
        }
        let name = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .and_then(|a| a.localizedName())
            .map(|n| n.to_string())
            .unwrap_or_else(|| "the front app".into());
        let (view, controls) = ax::read_view(pid, &name)?;
        *held = controls;
        Some(view)
    }

    fn windows_elsewhere(&self) -> Vec<mydive_core::ui::OtherWindow> {
        desktops::windows_elsewhere(&|pid| {
            let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
            if app.activationPolicy() != NSApplicationActivationPolicy::Regular
                || self.kept_out(pid, app_path_of_pid(pid).as_deref())
            {
                return None;
            }
            app.localizedName().map(|n| n.to_string())
        })
    }

    fn scroll_position(&self, x: f64, y: f64, horizontal: bool) -> Option<f64> {
        let bar = if horizontal {
            "AXHorizontalScrollBar"
        } else {
            "AXVerticalScrollBar"
        };
        let (mut el, _) = self.element_at(x, y)?;
        for _ in 0..30 {
            if let Some(b) = ax_attr(el.as_CFTypeRef(), bar) {
                return ax_attr(b.as_CFTypeRef(), "AXValue")?
                    .downcast::<CFNumber>()?
                    .to_f64();
            }
            el = ax_attr(el.as_CFTypeRef(), "AXParent")?;
        }
        None
    }

    fn ui_target(&self, id: u32) -> Option<UiTarget> {
        let held = self.controls.lock().unwrap();
        let h = held.get(&id)?;
        Some(UiTarget {
            app: app_path_of_pid(h.pid),
            center: h.center,
            role: h.role.clone(),
            label: h.label.clone(),
        })
    }

    fn ui_press(&self, id: u32) -> Result<String> {
        let held = self.controls.lock().unwrap();
        let Some(h) = held.get(&id) else {
            bail!("e{id} is not in the latest controls list: take a screenshot first");
        };
        ax::press(h, id)
    }

    fn ui_set_value(&self, id: u32, text: &str) -> Result<String> {
        let held = self.controls.lock().unwrap();
        let Some(h) = held.get(&id) else {
            bail!("e{id} is not in the latest controls list: take a screenshot first");
        };
        ax::set_value(h, id, text)
    }

    fn ui_menu_item(&self, path: &[String]) -> Result<MenuItem> {
        let (pid, _) = self.ui_app().ok_or_else(|| anyhow!("no app is in front"))?;
        ax::menu_item(pid, path)
    }

    fn ui_press_menu(&self, path: &[String]) -> Result<String> {
        let (pid, _) = self.ui_app().ok_or_else(|| anyhow!("no app is in front"))?;
        ax::press_menu(pid, path)
    }

    fn screen_size(&self) -> Result<(f64, f64)> {
        let b = CGDisplay::main().bounds();
        Ok((b.size.width, b.size.height))
    }

    fn displays(&self) -> Vec<Display> {
        let Ok(ids) = CGDisplay::active_displays() else {
            return Vec::new();
        };
        let mut external = 0;
        ids.into_iter()
            .map(|id| {
                let d = CGDisplay::new(id);
                let b = d.bounds();
                // Core Graphics has no display names off the main thread: built-in, or a number.
                let name = if d.is_builtin() {
                    "built-in display".to_string()
                } else {
                    external += 1;
                    format!("external display {external}")
                };
                Display {
                    name,
                    x: b.origin.x,
                    y: b.origin.y,
                    width: b.size.width,
                    height: b.size.height,
                    main: d.is_main(),
                }
            })
            .collect()
    }

    fn capture_area(&self, x: f64, y: f64, width: f64, height: f64) -> Result<RgbaImage> {
        let bounds = CGRect::new(&CGPoint::new(x, y), &CGSize::new(width, height));
        self.capture_windows(bounds, false)
            .ok_or_else(|| anyhow!("screen capture failed (Screen Recording permission?)"))
    }

    fn capture(&self) -> Result<RgbaImage> {
        if let Some(image) = self.capture_windows(CGDisplay::main().bounds(), true) {
            return Ok(image);
        }
        let monitors =
            xcap::Monitor::all().context("cannot list displays (Screen Recording permission?)")?;
        let main = monitors
            .iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .or_else(|| monitors.first())
            .ok_or_else(|| anyhow!("no display found"))?;
        main.capture_image()
            .context("screen capture failed (Screen Recording permission?)")
    }

    fn mouse_position(&self) -> Result<(f64, f64)> {
        let p = self.cursor()?;
        Ok((p.x, p.y))
    }

    fn mouse_move(&self, x: f64, y: f64) -> Result<()> {
        self.mouse_event(
            CGEventType::MouseMoved,
            CGPoint::new(x, y),
            CGMouseButton::Left,
            0,
            CGEventFlags::CGEventFlagNull,
        )?;
        sleep(Duration::from_millis(20));
        Ok(())
    }

    fn click(&self, button: Button, count: u8, hold: &[String]) -> Result<()> {
        let at = self.cursor()?;
        let (down, up, b) = match button {
            Button::Left => (
                CGEventType::LeftMouseDown,
                CGEventType::LeftMouseUp,
                CGMouseButton::Left,
            ),
            Button::Right => (
                CGEventType::RightMouseDown,
                CGEventType::RightMouseUp,
                CGMouseButton::Right,
            ),
            Button::Middle => (
                CGEventType::OtherMouseDown,
                CGEventType::OtherMouseUp,
                CGMouseButton::Center,
            ),
        };
        let flags = self.mods_down(hold)?;
        let result = (|| {
            for n in 1..=count.max(1) as i64 {
                self.mouse_event(down, at, b, n, flags)?;
                sleep(Duration::from_millis(15));
                self.mouse_event(up, at, b, n, flags)?;
                sleep(Duration::from_millis(50));
            }
            Ok(())
        })();
        self.mods_up(hold)?;
        result
    }

    fn drag(&self, from: (f64, f64), to: (f64, f64), hold: &[String]) -> Result<()> {
        let flags = self.mods_down(hold)?;
        let result = (|| {
            let start = CGPoint::new(from.0, from.1);
            self.mouse_event(
                CGEventType::MouseMoved,
                start,
                CGMouseButton::Left,
                0,
                flags,
            )?;
            sleep(Duration::from_millis(50));
            self.mouse_event(
                CGEventType::LeftMouseDown,
                start,
                CGMouseButton::Left,
                1,
                flags,
            )?;
            const STEPS: i32 = 20; // ~0.3 s, slow enough for Finder to start a drag
            for i in 1..=STEPS {
                let t = i as f64 / STEPS as f64;
                let p = CGPoint::new(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                self.mouse_event(
                    CGEventType::LeftMouseDragged,
                    p,
                    CGMouseButton::Left,
                    0,
                    flags,
                )?;
                sleep(Duration::from_millis(15));
            }
            self.mouse_event(
                CGEventType::LeftMouseUp,
                CGPoint::new(to.0, to.1),
                CGMouseButton::Left,
                1,
                flags,
            )
        })();
        self.mods_up(hold)?;
        result
    }

    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        // In chunks of up to 10 lines: one huge event gets accelerated unpredictably.
        let (mut x, mut y) = (dx, dy);
        while x != 0 || y != 0 {
            let (cx, cy) = (x.clamp(-10, 10), y.clamp(-10, 10));
            let ev = CGEvent::new_scroll_event(source()?, ScrollEventUnit::LINE, 2, cy, cx, 0)
                .map_err(|_| anyhow!("scroll event"))?;
            post(ev);
            x -= cx;
            y -= cy;
            sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    /// Every modifier flag set on every event. Posting modifiers as separate key events and
    /// relying on the system to merge them lost the shift in shift+Down and typed cmd+v as v.
    fn key_combo(&self, keys: &[String]) -> Result<()> {
        let mut mods: Vec<&String> = keys.iter().filter(|k| modifier(k).is_some()).collect();
        let mut mains: Vec<&String> = keys.iter().filter(|k| modifier(k).is_none()).collect();
        if mains.is_empty() {
            // A lone modifier ("shift") is pressed as the main key.
            mains = mods.pop().into_iter().collect();
        }
        let mut flags = CGEventFlags::CGEventFlagNull;
        for m in &mods {
            let (code, f) = modifier(m).expect("filtered");
            flags |= f;
            self.key_event(code, true, flags)?;
        }
        let result = (|| {
            for k in &mains {
                let code = modifier(k)
                    .map(|m| m.0)
                    .or_else(|| key_code(k))
                    .ok_or_else(|| anyhow!("unknown key: {k:?}"))?;
                let f = flags | key_flags(k);
                self.key_event(code, true, f)?;
                self.key_event(code, false, f)?;
            }
            Ok(())
        })();
        for m in mods.iter().rev() {
            let (code, f) = modifier(m).expect("filtered");
            flags.remove(f);
            self.key_event(code, false, flags)?;
        }
        result
    }

    fn key_hold(&self, keys: &[String], secs: f64) -> Result<()> {
        let codes: Vec<(CGKeyCode, CGEventFlags)> = keys
            .iter()
            .map(|k| {
                modifier(k)
                    .or_else(|| key_code(k).map(|c| (c, key_flags(k))))
                    .ok_or_else(|| anyhow!("unknown key: {k:?}"))
            })
            .collect::<Result<_>>()?;
        let flags = hold_flags(keys);
        for (code, f) in &codes {
            self.key_event(*code, true, flags | *f)?;
        }
        sleep(Duration::from_secs_f64(secs));
        for (code, f) in codes.iter().rev() {
            self.key_event(*code, false, flags | *f)?;
        }
        Ok(())
    }

    /// Key events carrying the Unicode text: independent of the keyboard layout (US key codes
    /// typed "'" for "-" on an Italian layout) and without the clipboard (paste-and-restore raced
    /// with the app reading it).
    fn type_text(&self, text: &str) -> Result<()> {
        for ch in text.chars() {
            let special = match ch {
                '\n' | '\r' => Some(36), // Return and Tab as real keys, so apps act on them
                '\t' => Some(48),
                _ => None,
            };
            for down in [true, false] {
                let ev = CGEvent::new_keyboard_event(source()?, special.unwrap_or(0), down)
                    .map_err(|_| anyhow!("keyboard event"))?;
                ev.set_flags(CGEventFlags::CGEventFlagNull); // no stray modifiers
                if special.is_none() {
                    ev.set_string(&ch.to_string());
                }
                post(ev);
            }
            sleep(Duration::from_millis(4));
        }
        Ok(())
    }

    fn open_app(&self, name: &str) -> Result<()> {
        let out = Command::new("open").arg("-a").arg(name).output()?;
        if out.status.success() {
            return Ok(());
        }
        // `open -a` knows apps by their file name only: on an Italian Mac the model asked for
        // Promemoria (Reminders), got an error and did the task in Notes (2026-12-19).
        if let Some(path) = self.app_path(name) {
            let again = Command::new("open").arg(&path).output()?;
            if again.status.success() {
                return Ok(());
            }
        }
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim())
    }

    fn open_settings(&self, pane: &str) -> Result<()> {
        let id = settings_pane_id(pane).ok_or_else(|| anyhow!("no settings pane {pane:?}"))?;
        let out = Command::new("open")
            .arg(format!("x-apple.systempreferences:{id}"))
            .output()?;
        if !out.status.success() {
            bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    fn app_path(&self, name: &str) -> Option<String> {
        let want = format!("{}.app", name.trim_end_matches(".app")).to_lowercase();
        let shown = name.trim_end_matches(".app").to_lowercase();
        let home = std::env::var("HOME").unwrap_or_default();
        let dirs = [
            "/Applications".to_string(),
            "/Applications/Utilities".into(),
            "/System/Applications".into(),
            "/System/Applications/Utilities".into(),
            "/System/Library/CoreServices".into(),
            format!("{home}/Applications"),
        ];
        let by_file = dirs.iter().find_map(|d| {
            std::fs::read_dir(d).ok()?.flatten().find_map(|e| {
                let n = e.file_name().to_string_lossy().to_lowercase();
                (n == want).then(|| e.path().to_string_lossy().into_owned())
            })
        });
        // Then by a translated name (Promemoria, Anteprima, Terminale), read from the app's own
        // localization files: NSFileManager's display name follows the languages of the asking
        // process, and myDive has none but English, so it said Reminders on an Italian Mac.
        by_file.or_else(|| {
            dirs.iter().find_map(|d| {
                std::fs::read_dir(d).ok()?.flatten().find_map(|e| {
                    let path = e.path();
                    (path.extension()? == "app" && localized_names(&path).contains(&shown))
                        .then(|| path.to_string_lossy().into_owned())
                })
            })
        })
    }

    fn front_app(&self) -> Option<String> {
        self.front_window_owner().and_then(|(_, path)| path)
    }

    fn app_at(&self, x: f64, y: f64) -> Option<String> {
        let pid = match self.element_at(x, y) {
            Some((_, pid)) => pid,
            None => self.layer0_owner_at(x, y)?,
        };
        app_path_of_pid(pid)
    }

    fn opens_at(&self, x: f64, y: f64) -> Option<String> {
        let (el, _) = self.element_at(x, y)?;
        opener_of(&item_path(&el)?)
    }

    fn menu_item_at(&self, x: f64, y: f64) -> bool {
        self.element_at(x, y)
            .is_some_and(|(el, _)| role(el.as_CFTypeRef()).as_deref() == Some("AXMenuItem"))
    }

    fn button_at(&self, x: f64, y: f64) -> Option<UiTarget> {
        let (mut el, pid) = self.element_at(x, y)?;
        // The hit test can give the text or the image inside a button (web pages, SwiftUI).
        for _ in 0..4 {
            if let Some((role, label, center)) = ax::button(&el) {
                return Some(UiTarget {
                    app: app_path_of_pid(pid),
                    center,
                    role,
                    label,
                });
            }
            el = ax_attr(el.as_CFTypeRef(), "AXParent")?;
        }
        None
    }

    fn default_button(&self) -> Option<UiTarget> {
        // The app that gets the keys, not ui_app: that one skips the hosts.
        let pid = frontmost_application()?.processIdentifier();
        let (role, label, center) = ax::default_button(pid)?;
        Some(UiTarget {
            app: app_path_of_pid(pid),
            center,
            role,
            label,
        })
    }

    fn selection_opens(&self) -> Vec<String> {
        let Some((pid, _)) = self.front_window_owner() else {
            return Vec::new();
        };
        let app = unsafe { AXUIElementCreateApplication(pid) };
        if app.is_null() {
            return Vec::new();
        }
        let app = unsafe { CFType::wrap_under_create_rule(app) };
        unsafe { AXUIElementSetMessagingTimeout(app.as_CFTypeRef(), 0.3) };
        // The focused element holds the selection, except while a menu is open (File > Open):
        // then the lists of the main window are searched (no window has the focus then).
        let mut holders: Vec<CFType> = ax_attr(app.as_CFTypeRef(), "AXFocusedUIElement")
            .into_iter()
            .collect();
        if let Some(win) = ax_attr(app.as_CFTypeRef(), "AXFocusedWindow")
            .or_else(|| ax_attr(app.as_CFTypeRef(), "AXMainWindow"))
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
                queue.extend(ax_children(el.as_CFTypeRef()));
            }
        }
        let mut apps = Vec::new();
        for holder in holders {
            let Some(selected) = ["AXSelectedChildren", "AXSelectedRows"]
                .iter()
                .find_map(|a| ax_attr(holder.as_CFTypeRef(), a))
                .and_then(|v| v.downcast::<CFArray>())
            else {
                continue;
            };
            let selected: CFArray<*const c_void> =
                unsafe { CFArray::wrap_under_get_rule(selected.as_concrete_TypeRef()) };
            for e in selected.iter().take(64) {
                let e = unsafe { CFType::wrap_under_get_rule(*e as CFTypeRef) };
                if let Some(app) = item_path(&e).and_then(|p| opener_of(&p)) {
                    apps.push(app);
                }
            }
        }
        apps
    }

    fn active_app(&self) -> Option<String> {
        let app = frontmost_application()?;
        let url = app.bundleURL().or_else(|| app.executableURL())?;
        url.path().map(|p| p.to_string())
    }

    fn keyboard_panel(&self) -> Option<String> {
        let list = copy_window_info(kCGWindowListOptionOnScreenOnly, kCGNullWindowID)?;
        let list: CFArray<*const c_void> =
            unsafe { CFArray::wrap_under_get_rule(list.as_concrete_TypeRef()) };
        for item in list.iter() {
            let dict: CFDictionary<CFString, CFType> =
                unsafe { CFDictionary::wrap_under_get_rule(*item as _) };
            let num = |k: &'static str| {
                dict.find(CFString::from_static_string(k))
                    .and_then(|v| v.downcast::<CFNumber>())
                    .and_then(|n| n.to_f64())
            };
            if num("kCGWindowLayer").unwrap_or(0.0) <= 0.0 || num("kCGWindowAlpha") == Some(0.0) {
                continue;
            }
            let Some(path) = num("kCGWindowOwnerPID").and_then(|p| app_path_of_pid(p as i32))
            else {
                continue;
            };
            if bundle_is(&path, "Spotlight.app") {
                return Some(path);
            }
        }
        None
    }

    fn host_apps(&self) -> Vec<String> {
        self.hosts().to_vec()
    }

    fn window_signature(&self) -> Option<WindowSig> {
        let (pid, _) = self.front_window_owner()?;
        let app = unsafe { AXUIElementCreateApplication(pid) };
        if app.is_null() {
            return None;
        }
        let app = unsafe { CFType::wrap_under_create_rule(app) };
        unsafe { AXUIElementSetMessagingTimeout(app.as_CFTypeRef(), 0.2) };
        let Some(win) = ax_attr(app.as_CFTypeRef(), "AXFocusedWindow") else {
            return Some(WindowSig {
                pid,
                title: String::new(),
                sheets: 0,
            });
        };
        let title = ax_attr(win.as_CFTypeRef(), "AXTitle")
            .and_then(|t| t.downcast::<CFString>())
            .map(|s| s.to_string())
            .unwrap_or_default();
        let sheets = ax_attr(win.as_CFTypeRef(), "AXChildren")
            .and_then(|c| c.downcast::<CFArray>())
            .map(|children| {
                children
                    .iter()
                    .filter(|c| {
                        ax_attr(**c, "AXRole")
                            .and_then(|r| r.downcast::<CFString>())
                            .is_some_and(|r| r == "AXSheet")
                    })
                    .count() as u32
            })
            .unwrap_or(0);
        Some(WindowSig { pid, title, sheets })
    }

    fn focused_text(&self) -> Option<(String, (usize, usize))> {
        let sys = unsafe { AXUIElementCreateSystemWide() };
        if sys.is_null() {
            return None;
        }
        let sys = unsafe { CFType::wrap_under_create_rule(sys) };
        unsafe { AXUIElementSetMessagingTimeout(sys.as_CFTypeRef(), 0.3) };
        let el = ax_attr(sys.as_CFTypeRef(), "AXFocusedUIElement")?;
        let value = ax_attr(el.as_CFTypeRef(), "AXValue")?
            .downcast::<CFString>()?
            .to_string();
        let range = ax_attr(el.as_CFTypeRef(), "AXSelectedTextRange")?;
        #[repr(C)]
        struct CFRange {
            location: isize,
            length: isize,
        }
        let mut r = CFRange {
            location: 0,
            length: 0,
        };
        const K_AX_VALUE_CFRANGE_TYPE: u32 = 4;
        let ok = unsafe {
            AXValueGetValue(
                range.as_CFTypeRef(),
                K_AX_VALUE_CFRANGE_TYPE,
                &mut r as *mut CFRange as *mut c_void,
            )
        };
        (ok && r.location >= 0 && r.length >= 0)
            .then_some((value, (r.location as usize, r.length as usize)))
    }

    fn clipboard_change_count(&self) -> Option<i64> {
        Some(NSPasteboard::generalPasteboard().changeCount() as i64)
    }

    fn clipboard_text(&self) -> std::result::Result<String, Vec<String>> {
        let pb = NSPasteboard::generalPasteboard();
        if let Some(s) = pb.stringForType(unsafe { NSPasteboardTypeString }) {
            return Ok(s.to_string());
        }
        let kinds = pb
            .types()
            .map(|t| {
                t.iter()
                    .take(3)
                    .map(|k| k.to_string().rsplit('.').next().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        Err(kinds)
    }
}

/// Native dialog through osascript: works whatever app has focus.
pub struct DialogConfirmer;

impl DialogConfirmer {
    /// Deny is the default button, and no answer in 60 s is a no.
    fn dialog(text: &str) -> bool {
        // Long enough for 200 typed characters with their escapes and the "(+N more characters)"
        // note: a cut here would hide that the user is not seeing everything.
        let text: String = text.replace(['"', '\\'], "'").chars().take(1200).collect();
        let text = text.replace('\n', "\\n");
        let script = format!(
            "display dialog \"{text}\" with title \"myDive\" \
             buttons {{\"Deny\", \"Allow\"}} default button \"Deny\" giving up after 60"
        );
        Command::new("osascript")
            .args(["-e", &script])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("button returned:Allow"))
            .unwrap_or(false)
    }
}

impl Confirmer for DialogConfirmer {
    fn confirm(&self, what: &str) -> bool {
        Self::dialog(&format!("myDive wants to run:\n\n{what}"))
    }

    fn ask(&self, question: &Notice) -> bool {
        Self::dialog(&question.text)
    }
}

#[cfg(test)]
mod hiding_tests {
    use super::MacPlatform;

    #[test]
    fn hidden_apps_are_matched_by_bundle_name() {
        let p = MacPlatform::new().hiding(&[
            "1Password".into(),
            "Messages.app".into(),
            "/Applications/Foo Bar.app/".into(),
        ]);
        assert_eq!(p.hidden, ["1password.app", "messages.app", "foo bar.app"]);
    }
}

#[cfg(test)]
mod option_key_tests {
    use super::right_option;

    #[test]
    fn the_right_option_key_is_read_from_its_own_device_bit() {
        // Right Option down: the Option flag (0x80000) and its device bit (0x40).
        assert_eq!(right_option(61, 0x80040), Some(true));
        // Released while the left one (device bit 0x20) is still held: Option stays set.
        assert_eq!(right_option(61, 0x80020), Some(false));
        assert_eq!(right_option(61, 0x100), Some(false));
        // The left key is not the hold-to-talk key.
        assert_eq!(right_option(58, 0x80020), None);
    }
}

/// The System Settings extension behind each name of [`mydive_core::action::SETTINGS_PANES`],
/// checked one by one in the VM (macOS 26) and on macOS 27: the window title shows the pane.
fn settings_pane_id(pane: &str) -> Option<&'static str> {
    Some(match pane {
        "displays" => "com.apple.Displays-Settings.extension",
        "sound" => "com.apple.Sound-Settings.extension",
        "bluetooth" => "com.apple.BluetoothSettings",
        "wifi" => "com.apple.wifi-settings-extension",
        "network" => "com.apple.Network-Settings.extension",
        "appearance" => "com.apple.Appearance-Settings.extension",
        "desktop_dock" => "com.apple.Desktop-Settings.extension",
        "wallpaper" => "com.apple.Wallpaper-Settings.extension",
        "keyboard" => "com.apple.Keyboard-Settings.extension",
        "mouse" => "com.apple.Mouse-Settings.extension",
        "trackpad" => "com.apple.Trackpad-Settings.extension",
        "battery" => "com.apple.Battery-Settings.extension",
        "notifications" => "com.apple.Notifications-Settings.extension",
        "focus" => "com.apple.Focus-Settings.extension",
        "about" => "com.apple.SystemProfiler.AboutExtension",
        "software_update" => "com.apple.Software-Update-Settings.extension",
        "date_time" => "com.apple.Date-Time-Settings.extension",
        "language_region" => "com.apple.Localization-Settings.extension",
        "accessibility" => "com.apple.Accessibility-Settings.extension",
        "privacy_security" => "com.apple.settings.PrivacySecurity.extension",
        "users_groups" => "com.apple.Users-Groups-Settings.extension",
        "lock_screen" => "com.apple.Lock-Screen-Settings.extension",
        "screen_time" => "com.apple.Screen-Time-Settings.extension",
        "sharing" => "com.apple.Sharing-Settings.extension",
        "printers" => "com.apple.Print-Scan-Settings.extension",
        "menu_bar" => "com.apple.ControlCenter-Settings.extension",
        "siri" => "com.apple.Siri-Settings.extension",
        "storage" => "com.apple.settings.Storage",
        "login_items" => "com.apple.LoginItems-Settings.extension",
        _ => return None,
    })
}

#[cfg(test)]
mod settings_tests {
    #[test]
    fn apps_are_found_by_their_translated_name() {
        use mydive_core::platform::Platform;
        let p = super::MacPlatform::new();
        for (asked, app) in [
            ("Promemoria", "Reminders.app"),
            ("anteprima", "Preview.app"),
            ("Terminale", "Terminal.app"),
            ("Reminders", "Reminders.app"),
        ] {
            let found = p.app_path(asked).unwrap_or_default();
            assert!(found.ends_with(app), "{asked}: {found:?}");
        }
        assert_eq!(p.app_path("Nessuna app così"), None);
    }

    #[test]
    fn every_pane_has_an_id() {
        for pane in mydive_core::action::SETTINGS_PANES {
            assert!(super::settings_pane_id(pane).is_some(), "{pane}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chain_comes_from_the_kernel_not_argv0() {
        // A child that names itself Terminal: its chain shows the real executable.
        let mut child = Command::new("/bin/bash")
            .args([
                "-c",
                "exec -a /System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal /bin/sleep 5",
            ])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let chain = ancestors(child.id() as i32);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(chain.first().map(String::as_str), Some("/bin/sleep"));
        let me = std::env::current_exe().unwrap();
        assert_eq!(chain.get(1), Some(&me.to_string_lossy().into_owned()));
        assert!(apps_in(&chain[..2]).is_empty());
    }
}
