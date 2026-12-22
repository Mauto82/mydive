//! The front app's controls through Accessibility (mydive_core::ui): reading them, pressing one,
//! setting a value, and the menu bar by path.
//!
//! One IPC call per element (AXUIElementCopyMultipleAttributeValues), a messaging timeout on every
//! element and a deadline for the whole read: an app that does not answer must not stall a step.

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFGetTypeID, CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::geometry::{CGPoint, CGSize};
use mydive_core::ui::{Control, FIRST_ID, MAX_CONTROLS, MenuItem, UiView};

use super::{AXUIElementCreateApplication, AXUIElementSetMessagingTimeout, AXValueGetValue};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCopyMultipleAttributeValues(
        element: CFTypeRef,
        attributes: CFArrayRef,
        options: u32,
        values: *mut CFArrayRef,
    ) -> i32;
    fn AXUIElementCopyActionNames(element: CFTypeRef, names: *mut CFArrayRef) -> i32;
    fn AXUIElementPerformAction(element: CFTypeRef, action: CFStringRef) -> i32;
    fn AXUIElementSetAttributeValue(element: CFTypeRef, attr: CFStringRef, value: CFTypeRef)
    -> i32;
    fn AXUIElementIsAttributeSettable(
        element: CFTypeRef,
        attr: CFStringRef,
        settable: *mut u8,
    ) -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetType(value: CFTypeRef) -> u32;
}

/// How long one element may take to answer: agent-desktop's read budget.
const ELEMENT_TIMEOUT: f32 = 0.25;
/// The whole read, all windows.
const READ_LIMIT: Duration = Duration::from_millis(1500);
/// Elements visited, controls or not.
const VISIT_MAX: usize = 4000;
const DEPTH_MAX: usize = 40;
/// Rows listed per table or outline: a mailbox has thousands.
const ROWS_MAX: usize = 25;

/// A control of the last read, kept so the model can act on it by number.
pub struct Held {
    el: Ax,
    pub pid: i32,
    pub role: String,
    pub label: String,
    pub center: Option<(f64, f64)>,
    secure: bool,
}

/// An Accessibility element. AXUIElementRefs are CF objects usable from any thread.
struct Ax(CFType);
unsafe impl Send for Ax {}

const ATTRS: [&str; 14] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXValue",
    "AXHelp",
    "AXPlaceholderValue",
    "AXEnabled",
    "AXFocused",
    "AXSelected",
    "AXPosition",
    "AXSize",
    "AXChildren",
    "AXTitleUIElement",
];

/// Roles that are controls whatever actions they list.
const CONTROL_ROLES: [&str; 16] = [
    "AXButton",
    "AXCheckBox",
    "AXRadioButton",
    "AXPopUpButton",
    "AXMenuButton",
    "AXComboBox",
    "AXTextField",
    "AXTextArea",
    "AXSearchField",
    "AXSlider",
    "AXIncrementor",
    "AXColorWell",
    "AXLink",
    "AXDisclosureTriangle",
    "AXMenuItem",
    "AXSegmentedControl",
];

/// Roles whose children are not walked: text runs, decorations, or a scroll bar's arrows.
const LEAF_ROLES: [&str; 8] = [
    "AXStaticText",
    "AXImage",
    "AXTextArea",
    "AXTextField",
    "AXScrollBar",
    "AXValueIndicator",
    "AXMenuBar",
    "AXSplitter",
];

const ACTIONABLE: [&str; 6] = [
    "AXPress",
    "AXPick",
    "AXConfirm",
    "AXIncrement",
    "AXShowMenu",
    "AXOpen",
];

/// One element's attributes, read in one call.
struct Node {
    role: String,
    subrole: String,
    title: String,
    description: String,
    value: Option<CFType>,
    help: String,
    placeholder: String,
    enabled: bool,
    focused: bool,
    selected: bool,
    frame: Option<(f64, f64, f64, f64)>,
    children: Vec<CFType>,
    title_element: Option<CFType>,
}

fn timeout(el: &CFType) {
    unsafe { AXUIElementSetMessagingTimeout(el.as_CFTypeRef(), ELEMENT_TIMEOUT) };
}

/// A value from AXUIElementCopyMultipleAttributeValues: absent attributes come back as an AXValue
/// holding an error.
fn present(v: CFType) -> Option<CFType> {
    let is_ax_value = unsafe { CFGetTypeID(v.as_CFTypeRef()) == AXValueGetTypeID() };
    const K_AX_VALUE_AX_ERROR_TYPE: u32 = 5;
    if is_ax_value && unsafe { AXValueGetType(v.as_CFTypeRef()) } == K_AX_VALUE_AX_ERROR_TYPE {
        return None;
    }
    Some(v)
}

fn string(v: &Option<CFType>) -> String {
    v.as_ref()
        .and_then(|v| v.downcast::<CFString>())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn boolean(v: &Option<CFType>) -> Option<bool> {
    let v = v.as_ref()?;
    if let Some(b) = v.downcast::<CFBoolean>() {
        return Some(b.into());
    }
    v.downcast::<CFNumber>()
        .and_then(|n| n.to_i64())
        .map(|n| n != 0)
}

fn point(v: &Option<CFType>) -> Option<(f64, f64)> {
    let mut p = CGPoint::new(0.0, 0.0);
    const K_AX_VALUE_CGPOINT_TYPE: u32 = 1;
    let ok = unsafe {
        AXValueGetValue(
            v.as_ref()?.as_CFTypeRef(),
            K_AX_VALUE_CGPOINT_TYPE,
            &mut p as *mut CGPoint as *mut c_void,
        )
    };
    ok.then_some((p.x, p.y))
}

fn size(v: &Option<CFType>) -> Option<(f64, f64)> {
    let mut s = CGSize::new(0.0, 0.0);
    const K_AX_VALUE_CGSIZE_TYPE: u32 = 2;
    let ok = unsafe {
        AXValueGetValue(
            v.as_ref()?.as_CFTypeRef(),
            K_AX_VALUE_CGSIZE_TYPE,
            &mut s as *mut CGSize as *mut c_void,
        )
    };
    ok.then_some((s.width, s.height))
}

fn children_of(v: &Option<CFType>) -> Vec<CFType> {
    let Some(arr) = v.as_ref().and_then(|v| v.downcast::<CFArray>()) else {
        return Vec::new();
    };
    let arr: CFArray<*const c_void> =
        unsafe { CFArray::wrap_under_get_rule(arr.as_concrete_TypeRef()) };
    arr.iter()
        .map(|k| unsafe { CFType::wrap_under_get_rule(*k as CFTypeRef) })
        .collect()
}

fn read(el: &CFType) -> Option<Node> {
    timeout(el);
    let names: Vec<CFString> = ATTRS
        .iter()
        .map(|a| CFString::from_static_string(a))
        .collect();
    let names = CFArray::from_CFTypes(&names);
    let mut out: CFArrayRef = std::ptr::null();
    let err = unsafe {
        AXUIElementCopyMultipleAttributeValues(
            el.as_CFTypeRef(),
            names.as_concrete_TypeRef(),
            0,
            &mut out,
        )
    };
    if err != 0 || out.is_null() {
        return None;
    }
    let values: CFArray<*const c_void> = unsafe { CFArray::wrap_under_create_rule(out) };
    let v: Vec<Option<CFType>> = values
        .iter()
        .map(|p| present(unsafe { CFType::wrap_under_get_rule(*p as CFTypeRef) }))
        .collect();
    if v.len() != ATTRS.len() {
        return None;
    }
    let frame = match (point(&v[10]), size(&v[11])) {
        (Some((x, y)), Some((w, h))) => Some((x, y, w, h)),
        _ => None,
    };
    Some(Node {
        role: string(&v[0]),
        subrole: string(&v[1]),
        title: string(&v[2]),
        description: string(&v[3]),
        value: v[4].clone(),
        help: string(&v[5]),
        placeholder: string(&v[6]),
        enabled: boolean(&v[7]).unwrap_or(true),
        focused: boolean(&v[8]).unwrap_or(false),
        selected: boolean(&v[9]).unwrap_or(false),
        frame,
        children: children_of(&v[12]),
        title_element: v[13].clone(),
    })
}

fn actions(el: &CFType) -> Vec<String> {
    let mut out: CFArrayRef = std::ptr::null();
    if unsafe { AXUIElementCopyActionNames(el.as_CFTypeRef(), &mut out) } != 0 || out.is_null() {
        return Vec::new();
    }
    let names: CFArray<*const c_void> = unsafe { CFArray::wrap_under_create_rule(out) };
    names
        .iter()
        .filter_map(|n| {
            unsafe { CFType::wrap_under_get_rule(*n as CFTypeRef) }
                .downcast::<CFString>()
                .map(|s| s.to_string())
        })
        .collect()
}

fn settable(el: &CFType, attr: &'static str) -> bool {
    let mut ok: u8 = 0;
    let name = CFString::from_static_string(attr);
    unsafe {
        AXUIElementIsAttributeSettable(el.as_CFTypeRef(), name.as_concrete_TypeRef(), &mut ok) == 0
            && ok != 0
    }
}

/// "AXPopUpButton" -> "pop up button"; a few subroles say more than the role.
fn short_role(role: &str, subrole: &str) -> String {
    match subrole {
        "AXCloseButton" => return "close window button".into(),
        "AXMinimizeButton" => return "minimize button".into(),
        "AXZoomButton" | "AXFullScreenButton" => return "full screen button".into(),
        "AXTabButton" => return "tab".into(),
        "AXSearchField" => return "search field".into(),
        "AXSecureTextField" => return "password field".into(),
        "AXToggle" | "AXSwitch" => return "switch".into(),
        _ => {}
    }
    match role {
        "AXCheckBox" => "checkbox".into(),
        "AXPopUpButton" => "pop-up button".into(),
        "AXComboBox" => "combo box".into(),
        "AXRow" | "AXOutlineRow" => "row".into(),
        other => {
            let name = other.strip_prefix("AX").unwrap_or(other);
            let mut out = String::new();
            for (i, ch) in name.chars().enumerate() {
                if ch.is_uppercase() && i > 0 {
                    out.push(' ');
                }
                out.extend(ch.to_lowercase());
            }
            out
        }
    }
}

/// A value as text: strings and numbers as they are, anything else (a colour well's colour) as
/// Core Foundation describes it.
fn value_text(v: &CFType) -> Option<String> {
    if let Some(s) = v.downcast::<CFString>() {
        return Some(s.to_string());
    }
    if let Some(n) = v.downcast::<CFNumber>() {
        return n
            .to_f64()
            .map(|f| {
                if f.fract() == 0.0 {
                    format!("{}", f as i64)
                } else {
                    format!("{f:.3}")
                }
            })
            .or_else(|| n.to_i64().map(|i| i.to_string()));
    }
    if v.downcast::<CFBoolean>().is_some() || v.downcast::<CFArray>().is_some() {
        return None;
    }
    let d = format!("{v:?}");
    (!d.is_empty() && d.len() < 200).then_some(d)
}

/// The text inside an item that has no label of its own (a sidebar row, a list cell).
fn inner_text(children: &[CFType], depth: u8) -> String {
    for k in children.iter().take(8) {
        let Some(n) = read(k) else { continue };
        if n.role == "AXStaticText" || n.role == "AXTextField" {
            let t = n.value.as_ref().and_then(value_text).unwrap_or_default();
            if !t.trim().is_empty() {
                return t;
            }
        }
        if depth > 0 {
            let t = inner_text(&n.children, depth - 1);
            if !t.is_empty() {
                return t;
            }
        }
    }
    String::new()
}

/// What a control is called: its title, description, title element, placeholder, the text inside a
/// row, cell, button or link, else its help.
fn label_of(n: &Node, row: bool) -> String {
    let titled_by = n
        .title_element
        .as_ref()
        .and_then(read)
        .and_then(|t| t.value.as_ref().and_then(value_text))
        .unwrap_or_default();
    let mut label = [&n.title, &n.description, &titled_by, &n.placeholder]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_default();
    if label.is_empty() && (row || matches!(n.role.as_str(), "AXCell" | "AXButton" | "AXLink")) {
        label = inner_text(&n.children, 3);
    }
    if label.is_empty() {
        label = n.help.clone();
    }
    label
}

/// Role, label and centre.
pub type Button = (String, String, Option<(f64, f64)>);

/// The element as a button, when it is a button, a link or a menu item.
pub fn button(el: &CFType) -> Option<Button> {
    let n = read(el)?;
    if !matches!(
        n.role.as_str(),
        "AXButton" | "AXMenuButton" | "AXLink" | "AXMenuItem"
    ) {
        return None;
    }
    let center = n.frame.map(|(x, y, w, h)| (x + w / 2.0, y + h / 2.0));
    Some((short_role(&n.role, &n.subrole), label_of(&n, false), center))
}

/// The button Return presses in the app's focused window, or in the sheet or alert over it.
pub fn default_button(pid: i32) -> Option<Button> {
    let app = app_element(pid)?;
    let win = super::ax_attr(app.as_CFTypeRef(), "AXFocusedWindow")?;
    timeout(&win);
    let of = |w: &CFType| super::ax_attr(w.as_CFTypeRef(), "AXDefaultButton");
    // A sheet is a child of its window, and the keys go to it.
    let sheet = children_of(&super::ax_attr(win.as_CFTypeRef(), "AXChildren"))
        .into_iter()
        .find(|k| super::role(k.as_CFTypeRef()).as_deref() == Some("AXSheet"));
    let el = match &sheet {
        Some(s) => of(s),
        None => of(&win),
    }?;
    button(&el)
}

struct Walk {
    started: Instant,
    visited: usize,
    found: Vec<(Control, Held)>,
    more: usize,
    pid: i32,
}

impl Walk {
    fn over(&self) -> bool {
        self.visited >= VISIT_MAX || self.started.elapsed() >= READ_LIMIT
    }

    fn walk(&mut self, el: &CFType, depth: usize, clip: (f64, f64, f64, f64)) {
        if self.over() || depth > DEPTH_MAX {
            return;
        }
        self.visited += 1;
        let Some(n) = read(el) else { return };
        let center = n.frame.and_then(|(x, y, w, h)| {
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let inside =
                cx >= clip.0 && cx <= clip.0 + clip.2 && cy >= clip.1 && cy <= clip.1 + clip.3;
            (w > 1.0 && h > 1.0 && inside).then_some((cx, cy))
        });
        let row = n.role == "AXRow" || n.subrole == "AXOutlineRow";
        let is_control = CONTROL_ROLES.contains(&n.role.as_str())
            || row
            || (!LEAF_ROLES.contains(&n.role.as_str())
                && n.role != "AXGroup"
                && n.role != "AXScrollArea"
                && n.role != "AXSplitGroup"
                && actions(el).iter().any(|a| ACTIONABLE.contains(&a.as_str())));
        if is_control && center.is_some() {
            self.keep(el, &n, center, row);
        }
        if LEAF_ROLES.contains(&n.role.as_str()) || row {
            return;
        }
        let mut rows = 0;
        for k in &n.children {
            if self.over() {
                break;
            }
            // A long table: its first rows only.
            if let Some(r) = read(k).map(|c| c.role)
                && (r == "AXRow" || r == "AXOutlineRow")
            {
                rows += 1;
                if rows > ROWS_MAX {
                    self.more += 1;
                    continue;
                }
            }
            self.walk(k, depth + 1, clip);
        }
    }

    fn keep(&mut self, el: &CFType, n: &Node, center: Option<(f64, f64)>, row: bool) {
        if self.found.len() >= MAX_CONTROLS {
            self.more += 1;
            return;
        }
        let secure = n.subrole == "AXSecureTextField";
        let label = label_of(n, row);
        let mut states = Vec::new();
        let toggle = matches!(n.role.as_str(), "AXCheckBox" | "AXRadioButton");
        let mut value = if secure {
            None
        } else {
            n.value.as_ref().and_then(value_text)
        };
        if toggle {
            match value.as_deref() {
                Some("1") => states.push("checked".to_string()),
                Some("2") => states.push("mixed".to_string()),
                _ => {}
            }
            value = None;
        }
        // A button's value is rarely more than its label again.
        if value
            .as_deref()
            .is_some_and(|v| v.trim().is_empty() || *v == label)
        {
            value = None;
        }
        if !n.enabled {
            states.push("disabled".into());
        }
        if n.selected {
            states.push("selected".into());
        }
        if n.focused {
            states.push("focused".into());
        }
        let id = FIRST_ID + self.found.len() as u32;
        let role = short_role(&n.role, &n.subrole);
        self.found.push((
            Control {
                id,
                role: role.clone(),
                label: label.clone(),
                value,
                states,
                center,
            },
            Held {
                el: Ax(el.clone()),
                pid: self.pid,
                role,
                label,
                center,
                secure,
            },
        ));
    }
}

fn app_element(pid: i32) -> Option<CFType> {
    let app = unsafe { AXUIElementCreateApplication(pid) };
    if app.is_null() {
        return None;
    }
    let app = unsafe { CFType::wrap_under_create_rule(app) };
    timeout(&app);
    Some(app)
}

/// The focused window and the panels floating over it (a colour panel, an inspector), the
/// focused one first, at most 4.
fn windows(app: &CFType) -> Vec<CFType> {
    let focused = super::ax_attr(app.as_CFTypeRef(), "AXFocusedWindow");
    let mut out: Vec<CFType> = focused.iter().cloned().collect();
    for w in children_of(&super::ax_attr(app.as_CFTypeRef(), "AXWindows")) {
        if out.len() >= 4 {
            break;
        }
        // Two references to one window differ as pointers: CFEqual tells.
        if out.iter().any(|o| o == &w) {
            continue;
        }
        let sub = super::ax_attr(w.as_CFTypeRef(), "AXSubrole")
            .and_then(|s| s.downcast::<CFString>())
            .map(|s| s.to_string())
            .unwrap_or_default();
        if matches!(
            sub.as_str(),
            "AXFloatingWindow" | "AXSystemFloatingWindow" | "AXDialog"
        ) {
            out.push(w);
        }
    }
    out
}

/// The menu bar's items: the app's menus, the Apple menu left out (restart, shut down, log out
/// are not for myDive).
fn menu_bar_items(app: &CFType) -> Vec<CFType> {
    let Some(bar) = super::ax_attr(app.as_CFTypeRef(), "AXMenuBar") else {
        return Vec::new();
    };
    let mut items = children_of(&super::ax_attr(bar.as_CFTypeRef(), "AXChildren")).into_iter();
    items.next();
    items.collect()
}

fn title(el: &CFType) -> String {
    super::ax_attr(el.as_CFTypeRef(), "AXTitle")
        .and_then(|t| t.downcast::<CFString>())
        .map(|t| t.to_string())
        .unwrap_or_default()
}

/// Reads the front app's controls; `app` is the name shown to the model.
pub fn read_view(pid: i32, app: &str) -> Option<(UiView, HashMap<u32, Held>)> {
    let app_el = app_element(pid)?;
    let wins = windows(&app_el);
    let mut walk = Walk {
        started: Instant::now(),
        visited: 0,
        found: Vec::new(),
        more: 0,
        pid,
    };
    let mut window = String::new();
    for (i, w) in wins.iter().enumerate() {
        let Some(n) = read(w) else { continue };
        if i == 0 {
            window = if n.title.trim().is_empty() {
                "untitled window".into()
            } else {
                n.title.clone()
            };
        }
        let clip = n.frame.unwrap_or((-1e6, -1e6, 2e6, 2e6));
        walk.walk(w, 0, clip);
    }
    let menus = menu_bar_items(&app_el)
        .iter()
        .map(title)
        .filter(|t| !t.is_empty())
        .collect();
    let (controls, held): (Vec<Control>, Vec<Held>) = walk.found.into_iter().unzip();
    let held = controls.iter().map(|c| c.id).zip(held).collect();
    Some((
        UiView {
            app: app.to_string(),
            window,
            controls,
            menus,
            more: walk.more,
        },
        held,
    ))
}

fn perform(el: &CFType, action: &str) -> i32 {
    let name = CFString::new(action);
    unsafe { AXUIElementPerformAction(el.as_CFTypeRef(), name.as_concrete_TypeRef()) }
}

/// kAXErrorCannotComplete: the app is busy, often because the press opened a modal alert that
/// holds the reply. The press got there: sending it again would press twice (axline).
const CANNOT_COMPLETE: i32 = -25204;

pub fn press(h: &Held, id: u32) -> Result<String> {
    let el = &h.el.0;
    timeout(el);
    let Some(n) = read(el) else {
        bail!("e{id} is gone: take a screenshot and use a number from the new list");
    };
    if !n.enabled {
        bail!("e{id} ({} {:?}) is disabled", h.role, h.label);
    }
    let names = actions(el);
    let pick = ["AXPress", "AXPick", "AXConfirm", "AXOpen"]
        .into_iter()
        .find(|a| names.iter().any(|n| n == a));
    let checked_before = (n.role == "AXCheckBox").then(|| boolean(&n.value));
    match pick {
        Some(action) => {
            let err = perform(el, action);
            if err != 0 && err != CANNOT_COMPLETE {
                bail!("pressing e{id} failed (Accessibility error {err})");
            }
        }
        // A row selects: set it selected, as a click would.
        None if n.role == "AXRow" || n.subrole == "AXOutlineRow" => {
            let attr = CFString::from_static_string("AXSelected");
            let err = unsafe {
                AXUIElementSetAttributeValue(
                    el.as_CFTypeRef(),
                    attr.as_concrete_TypeRef(),
                    CFBoolean::true_value().as_CFTypeRef(),
                )
            };
            if err != 0 {
                bail!("selecting e{id} failed (Accessibility error {err}): click it instead");
            }
            return Ok(format!("selected e{id} {} {:?}", h.role, h.label));
        }
        None => bail!(
            "e{id} ({} {:?}) cannot be pressed through accessibility: click it instead",
            h.role,
            h.label
        ),
    }
    let mut out = format!("pressed e{id} {} {:?}", h.role, h.label);
    if let Some(before) = checked_before {
        std::thread::sleep(Duration::from_millis(150));
        let after = read(el).and_then(|n| boolean(&n.value));
        match (before, after) {
            (Some(b), Some(a)) if a == b => out += "; it did not change",
            (_, Some(true)) => out += "; now checked",
            (_, Some(false)) => out += "; now unchecked",
            _ => {}
        }
    }
    Ok(out)
}

pub fn set_value(h: &Held, id: u32, text: &str) -> Result<String> {
    let el = &h.el.0;
    timeout(el);
    let Some(n) = read(el) else {
        bail!("e{id} is gone: take a screenshot and use a number from the new list");
    };
    if !n.enabled {
        bail!("e{id} ({} {:?}) is disabled", h.role, h.label);
    }
    if !settable(el, "AXValue") {
        bail!(
            "e{id} ({} {:?}) takes no value through accessibility: click it and type instead",
            h.role,
            h.label
        );
    }
    // Some fields keep a value only once they have the focus.
    let focus = CFString::from_static_string("AXFocused");
    unsafe {
        AXUIElementSetAttributeValue(
            el.as_CFTypeRef(),
            focus.as_concrete_TypeRef(),
            CFBoolean::true_value().as_CFTypeRef(),
        )
    };
    let numeric = matches!(n.role.as_str(), "AXSlider" | "AXIncrementor")
        || n.value
            .as_ref()
            .is_some_and(|v| v.downcast::<CFNumber>().is_some());
    let attr = CFString::from_static_string("AXValue");
    let err = match (numeric, text.trim().parse::<f64>()) {
        (true, Ok(f)) => unsafe {
            AXUIElementSetAttributeValue(
                el.as_CFTypeRef(),
                attr.as_concrete_TypeRef(),
                CFNumber::from(f).as_CFTypeRef(),
            )
        },
        (true, Err(_)) => bail!("e{id} ({}) takes a number", h.role),
        _ => unsafe {
            AXUIElementSetAttributeValue(
                el.as_CFTypeRef(),
                attr.as_concrete_TypeRef(),
                CFString::new(text).as_CFTypeRef(),
            )
        },
    };
    if err != 0 {
        bail!("setting e{id} failed (Accessibility error {err}): click it and type instead");
    }
    // A text field applies its value on confirm, as on Return.
    if actions(el).iter().any(|a| a == "AXConfirm") {
        perform(el, "AXConfirm");
    }
    std::thread::sleep(Duration::from_millis(150));
    if h.secure {
        return Ok(format!("set e{id} {}", h.role));
    }
    let now = read(el)
        .and_then(|n| n.value.as_ref().and_then(value_text))
        .unwrap_or_default();
    let asked = text.trim();
    if now.trim() == asked || (numeric && now.parse::<f64>().ok() == asked.parse::<f64>().ok()) {
        Ok(format!("set e{id} {} {:?} to {:?}", h.role, h.label, asked))
    } else {
        Ok(format!(
            "set e{id} {} {:?}; it now reads {:?}, not {:?}: check the screenshot",
            h.role,
            h.label,
            mydive_core::action::truncate(&now, 80),
            asked
        ))
    }
}

/// Titles compared without case, spaces at the ends and a trailing ellipsis ("Save…").
fn norm(s: &str) -> String {
    s.trim()
        .trim_end_matches('…')
        .trim_end_matches("...")
        .trim()
        .to_lowercase()
}

/// The item a path names, level by level: the exact title, else the one title starting with it,
/// else the one containing it. A miss lists what that level has.
fn find_item(app: &CFType, path: &[String]) -> Result<(CFType, Vec<String>)> {
    if path.is_empty() {
        bail!("menu needs a path, like [\"File\", \"Save\"]");
    }
    let mut level = menu_bar_items(app);
    let mut resolved = Vec::new();
    let mut item: Option<CFType> = None;
    for (i, want) in path.iter().enumerate() {
        if i > 0 {
            let parent = item.take().expect("set at the previous level");
            let Some(menu) = children_of(&super::ax_attr(parent.as_CFTypeRef(), "AXChildren"))
                .into_iter()
                .next()
            else {
                bail!(
                    "{:?} has no submenu: the path ends at {:?}",
                    resolved.last().cloned().unwrap_or_default(),
                    resolved.join(" > ")
                );
            };
            level = children_of(&super::ax_attr(menu.as_CFTypeRef(), "AXChildren"));
        }
        let titles: Vec<String> = level.iter().map(title).collect();
        let w = norm(want);
        let pick = titles.iter().position(|t| norm(t) == w).or_else(|| {
            let starts: Vec<usize> = (0..titles.len())
                .filter(|&k| !w.is_empty() && norm(&titles[k]).starts_with(&w))
                .collect();
            let contains: Vec<usize> = (0..titles.len())
                .filter(|&k| !w.is_empty() && norm(&titles[k]).contains(&w))
                .collect();
            match (starts.as_slice(), contains.as_slice()) {
                ([one], _) => Some(*one),
                (_, [one]) => Some(*one),
                _ => None,
            }
        });
        let Some(k) = pick else {
            let options: Vec<&String> = titles.iter().filter(|t| !t.is_empty()).take(30).collect();
            let place = if resolved.is_empty() {
                "the menu bar".to_string()
            } else {
                resolved.join(" > ")
            };
            bail!("no item {want:?} in {place}; it has: {options:?}");
        };
        resolved.push(titles[k].clone());
        item = Some(level[k].clone());
    }
    Ok((item.expect("the path is not empty"), resolved))
}

/// Cocoa's menu shortcut modifiers (kAXMenuItemModifier*): command unless NoCommand.
fn shortcut(item: &CFType) -> Option<String> {
    let key = super::ax_attr(item.as_CFTypeRef(), "AXMenuItemCmdChar")
        .and_then(|c| c.downcast::<CFString>())
        .map(|c| c.to_string().to_lowercase())
        .filter(|c| !c.trim().is_empty())?;
    let mods = super::ax_attr(item.as_CFTypeRef(), "AXMenuItemCmdModifiers")
        .and_then(|m| m.downcast::<CFNumber>())
        .and_then(|m| m.to_i64())
        .unwrap_or(0);
    let mut parts = Vec::new();
    if mods & 8 == 0 {
        parts.push("cmd");
    }
    if mods & 1 != 0 {
        parts.push("shift");
    }
    if mods & 2 != 0 {
        parts.push("option");
    }
    if mods & 4 != 0 {
        parts.push("ctrl");
    }
    let key = match key.as_str() {
        "\u{8}" | "\u{7f}" => "backspace".to_string(),
        "\r" => "enter".to_string(),
        k => k.to_string(),
    };
    Some(format!("{}+{key}", parts.join("+")))
}

pub fn menu_item(pid: i32, path: &[String]) -> Result<MenuItem> {
    let Some(app) = app_element(pid) else {
        bail!("cannot read the front app's menus");
    };
    let (item, resolved) = find_item(&app, path)?;
    let kids = children_of(&super::ax_attr(item.as_CFTypeRef(), "AXChildren"));
    if let Some(menu) = kids.first() {
        let options: Vec<String> = children_of(&super::ax_attr(menu.as_CFTypeRef(), "AXChildren"))
            .iter()
            .map(title)
            .filter(|t| !t.is_empty())
            .take(30)
            .collect();
        bail!(
            "{} is a submenu: add one of its items to the path: {options:?}",
            resolved.join(" > ")
        );
    }
    let command = super::ax_attr(item.as_CFTypeRef(), "AXIdentifier")
        .and_then(|i| i.downcast::<CFString>())
        .map(|i| i.to_string())
        .filter(|i| i.ends_with(':'));
    let enabled = super::ax_attr(item.as_CFTypeRef(), "AXEnabled")
        .map(|e| boolean(&Some(e)).unwrap_or(true))
        .unwrap_or(true);
    Ok(MenuItem {
        path: resolved,
        command,
        shortcut: shortcut(&item),
        enabled,
    })
}

pub fn press_menu(pid: i32, path: &[String]) -> Result<String> {
    let Some(app) = app_element(pid) else {
        bail!("cannot read the front app's menus");
    };
    let (item, resolved) = find_item(&app, path)?;
    let err = perform(&item, "AXPress");
    if err != 0 && err != CANNOT_COMPLETE {
        bail!(
            "{} could not be chosen (Accessibility error {err})",
            resolved.join(" > ")
        );
    }
    Ok(format!("chose {}", resolved.join(" > ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_read_as_words() {
        assert_eq!(short_role("AXPopUpButton", ""), "pop-up button");
        assert_eq!(short_role("AXColorWell", ""), "color well");
        assert_eq!(
            short_role("AXTextField", "AXSecureTextField"),
            "password field"
        );
        assert_eq!(
            short_role("AXButton", "AXCloseButton"),
            "close window button"
        );
        assert_eq!(short_role("AXRadioButton", "AXTabButton"), "tab");
        assert_eq!(short_role("AXOutlineRow", ""), "row");
    }

    #[test]
    fn menu_titles_match_without_case_or_ellipsis() {
        assert_eq!(norm(" Save As… "), "save as");
        assert_eq!(norm("Show Colors..."), "show colors");
    }
}
