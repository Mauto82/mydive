//! The element at a point and the focused one, and what they stand for: the button a click or a
//! key would press, the text in a field, how far a list is scrolled.

use std::time::Duration;

use mydive_core::platform::{UiTarget, bundle_name};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{GW_OWNER, GetWindow};

use super::controls::{label_of, role_of};
use super::uia::{Node, Reader, ask};
use super::{shell_items, window_list};

/// The text of a dialog passed on as its question, in characters.
const QUESTION_MAX: usize = 400;

/// What a click on it runs something with.
fn presses(n: &Node) -> bool {
    [
        UIA_ButtonControlTypeId,
        UIA_SplitButtonControlTypeId,
        UIA_MenuItemControlTypeId,
        UIA_HyperlinkControlTypeId,
    ]
    .contains(&n.kind)
}

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

/// The dialog an element is in: a window of its own, or what a new app draws inside its window
/// (WinUI), where it is an element that says it is a window. `None` in an ordinary window.
fn dialog(r: &Reader, inside: Option<&Node>, window: isize) -> Option<Node> {
    let owned = unsafe { GetWindow(hwnd(window), GW_OWNER) }.is_ok_and(|o| !o.is_invalid());
    if owned || window_list::class(hwnd(window)) == "#32770" {
        return r.window(window);
    }
    let top = r.window(window)?;
    let chain = r.around(inside?.clone(), 12);
    let end = chain
        .iter()
        .position(|n| n.rect == top.rect && n.class == top.class);
    let chain = &chain[..end.unwrap_or(chain.len())];
    // An open menu is in one of these too.
    if chain.iter().any(|n| n.kind == UIA_MenuControlTypeId) {
        return None;
    }
    let drawn = |n: &&Node| n.kind == UIA_WindowControlTypeId && n.class == "Popup";
    chain.iter().find(drawn).cloned()
}

/// The title and the texts of the dialog a button is in; `None` in an ordinary window.
pub fn question(r: &Reader, inside: Option<&Node>, window: isize) -> Option<String> {
    let root = dialog(r, inside, window)?;
    let mut parts = vec![root.name.clone()];
    let texts = r.inside(&root, &[UIA_TextControlTypeId]);
    parts.extend(texts.into_iter().take(12).map(|t| t.name));
    // On one line, without the marks that say which way dates are written.
    let plain = |p: &String| {
        let p = p.replace(['\u{200e}', '\u{200f}'], "");
        p.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let parts: Vec<String> = parts.iter().map(plain).filter(|p| !p.is_empty()).collect();
    Some(parts.join(" | ").chars().take(QUESTION_MAX).collect())
}

fn target(r: &Reader, n: &Node, window: isize) -> UiTarget {
    UiTarget {
        app: window_list::app_of(hwnd(window)),
        center: n.center(),
        role: role_of(n),
        label: label_of(r, n),
        question: question(r, Some(n), window),
    }
}

pub fn button_at(x: f64, y: f64) -> Option<UiTarget> {
    let window = window_list::window_at(x, y)?.0 as isize;
    ask(move |r| {
        // The hit test can give the text or the picture inside a button.
        let chain = r.around(r.at(x, y)?, 4);
        let b = chain.iter().find(|n| presses(n))?;
        Some(target(r, b, window))
    })?
}

pub fn menu_item_at(x: f64, y: f64) -> bool {
    ask(move |r| {
        let n = r.at(x, y)?;
        let chain = r.around(n, 2);
        Some(chain.iter().any(|n| n.kind == UIA_MenuItemControlTypeId))
    })
    .flatten()
    .unwrap_or(false)
}

/// The window with the keys, as the thread can take it.
fn keys_window() -> Option<isize> {
    window_list::foreground().map(|h| h.0 as isize)
}

/// Return presses the focused button, or in a dialog the default one when the focus is elsewhere.
pub fn default_button() -> Option<UiTarget> {
    let window = keys_window()?;
    let default = window_list::default_control(hwnd(window)).map(|h| h.0 as isize);
    ask(move |r| {
        if let Some(n) = r.focused().filter(presses) {
            return Some(target(r, &n, window));
        }
        let n = r.window(default?).filter(presses)?;
        Some(target(r, &n, window))
    })?
}

pub fn key_button(keys: &[String]) -> Option<UiTarget> {
    let key = match keys {
        k if k.iter().any(|k| k == "enter") => return default_button(),
        [k] => k.clone(),
        [m, k] if m == "option" || m == "ctrl" => format!("{m}+{k}"),
        _ => return None,
    };
    let window = keys_window()?;
    let app = window_list::app_of(hwnd(window));
    let explorer = app
        .as_deref()
        .is_some_and(|a| bundle_name(a) == "explorer.exe");
    ask(move |r| {
        if key == "space" {
            return Some(target(r, &r.focused().filter(presses)?, window));
        }
        // File Explorer's own Delete, on what is selected: a text field, a rename too, has the
        // focus itself.
        if explorer && (key == "delete" || key == "ctrl+d") {
            let n = r.focused()?;
            let on_items = [
                UIA_ListItemControlTypeId,
                UIA_ListControlTypeId,
                UIA_DataItemControlTypeId,
                UIA_DataGridControlTypeId,
                UIA_TreeItemControlTypeId,
            ];
            return on_items.contains(&n.kind).then(|| UiTarget {
                app,
                center: None,
                role: "button".into(),
                label: "Delete".into(),
                question: None,
            });
        }
        // The letter of a dialog's button, or of an item of the open menu, works alone too, unless
        // a field takes it.
        let letter = key.strip_prefix("option+").unwrap_or(&key);
        let mut chars = letter.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return None;
        };
        let focused = r.focused();
        let menu = focused
            .clone()
            .map(|n| r.around(n, 3))
            .and_then(|c| c.into_iter().find(|n| n.kind == UIA_MenuControlTypeId));
        let (place, kind) = match menu {
            Some(m) => (m, UIA_MenuItemControlTypeId),
            None => (
                dialog(r, focused.as_ref(), window)?,
                UIA_ButtonControlTypeId,
            ),
        };
        let in_field = focused
            .is_some_and(|n| [UIA_EditControlTypeId, UIA_DocumentControlTypeId].contains(&n.kind));
        if in_field && !key.starts_with("option+") {
            return None;
        }
        let buttons = r.inside(&place, &[kind]);
        let b = buttons.iter().find(|b| {
            // "Alt+n", and "Alt, N" in the new apps.
            let last = b.access_key.rsplit(['+', ',']).next().unwrap_or("").trim();
            last.to_lowercase() == c.to_string()
        })?;
        Some(UiTarget {
            app,
            center: b.center(),
            role: role_of(b),
            label: label_of(r, b),
            question: question(r, Some(b), window),
        })
    })?
}

/// Whether a field is an address bar of the shell: File Explorer's, or that of an Open or Save
/// panel. What is typed there and is no folder is run.
pub fn is_address_bar(r: &Reader, n: &Node, app: &str) -> bool {
    if ![UIA_EditControlTypeId, UIA_ComboBoxControlTypeId].contains(&n.kind) {
        return false;
    }
    let says = |s: &str| s.to_lowercase().replace(' ', "").contains("address");
    let around = r.around(n.clone(), 6);
    // The panels name it by class, whatever the language. File Explorer's new bar has only the
    // name of its text box's frame, which it does not share with the search field.
    around.iter().any(|a| says(&a.class) || says(&a.id))
        || app == "explorer.exe" && around.iter().any(|a| a.id == "PART_AutoSuggestBox")
}

/// A folder by its full path on a drive. Not a network one: looking would send the user's name
/// and a proof of the password to that computer.
fn is_folder(text: &str) -> bool {
    let t = text.trim().trim_matches('"');
    let b = t.as_bytes();
    let on_drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    on_drive && std::path::Path::new(&format!("{t}\\")).is_dir()
}

pub fn return_runs() -> Option<String> {
    let app = bundle_name(&window_list::app_of(window_list::foreground()?)?);
    let text = settled(|| {
        let app = app.clone();
        ask(move |r| {
            let n = r.focused()?;
            is_address_bar(r, &n, &app).then(|| n.value.unwrap_or(n.name))
        })?
    })?;
    (!text.trim().is_empty() && !is_folder(&text)).then_some(text)
}

/// What a field holds once it stops changing. The keys just typed arrive one by one: read too
/// soon, a command that begins with a folder's path is still that folder.
fn settled(read: impl Fn() -> Option<String>) -> Option<String> {
    let mut last = read()?;
    let mut still = 0;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(60));
        let now = read()?;
        still = if now == last { still + 1 } else { 0 };
        last = now;
        if still == 4 {
            return Some(last);
        }
    }
    // Never still: not a folder to vouch for.
    Some(format!("{last}…"))
}

pub fn focused_text() -> Option<(String, (usize, usize))> {
    ask(|r| {
        let n = r.focused()?;
        let value = n.value.filter(|v| v.chars().count() <= 1000)?;
        let pattern: IUIAutomationTextPattern =
            unsafe { n.el.GetCurrentPatternAs(UIA_TextPatternId) }.ok()?;
        unsafe {
            let selected = pattern.GetSelection().ok()?.GetElement(0).ok()?;
            let before = pattern.DocumentRange().ok()?.Clone().ok()?;
            before
                .MoveEndpointByRange(
                    TextPatternRangeEndpoint_End,
                    &selected,
                    TextPatternRangeEndpoint_Start,
                )
                .ok()?;
            let start = before.GetText(-1).ok()?.len();
            let len = selected.GetText(-1).ok()?.len();
            Some((value, (start, len)))
        }
    })?
}

pub fn scroll_position(x: f64, y: f64, horizontal: bool) -> Option<f64> {
    ask(move |r| {
        for n in r.around(r.at(x, y)?, 20) {
            let Ok(s) = (unsafe {
                n.el.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
            }) else {
                continue;
            };
            let (can, at) = unsafe {
                if horizontal {
                    (
                        s.CurrentHorizontallyScrollable(),
                        s.CurrentHorizontalScrollPercent(),
                    )
                } else {
                    (
                        s.CurrentVerticallyScrollable(),
                        s.CurrentVerticalScrollPercent(),
                    )
                }
            };
            if can.is_ok_and(|c| c.as_bool())
                && let Ok(at) = at
                && at >= 0.0
            {
                return Some(at / 100.0);
            }
        }
        None
    })?
}

/// The app a click at this point starts: a taskbar button's, or that of a file or program shown
/// in File Explorer or on the desktop.
pub fn opens_at(x: f64, y: f64) -> Option<String> {
    let window = window_list::window_at(x, y)?;
    let shell = window_list::app_of(window).is_some_and(|a| bundle_name(&a) == "explorer.exe");
    if !shell {
        return None;
    }
    let (names, ids) = ask(move |r| {
        let chain = r.around(r.at(x, y)?, 3);
        let ids: Vec<String> = chain.iter().map(|n| n.id.clone()).collect();
        let item = chain
            .into_iter()
            .find(|n| [UIA_ListItemControlTypeId, UIA_DataItemControlTypeId].contains(&n.kind));
        Some((item.map(|n| n.name), ids))
    })??;
    // "Appid: Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"
    let pinned = ids
        .iter()
        .find_map(|id| id.strip_prefix("Appid: ").map(str::to_string));
    if let Some(app) = pinned {
        return super::apps::by_id(&app).map(|a| a.exe);
    }
    shell_items::opener_of_shown(window, &names?)
}

/// Whether a control has the focus, and not the window as a whole.
pub fn has_focus() -> bool {
    ask(on_a_control).unwrap_or(false)
}

fn on_a_control(r: &mut Reader) -> bool {
    let frame = [UIA_WindowControlTypeId, UIA_PaneControlTypeId];
    r.focused().is_some_and(|n| !frame.contains(&n.kind))
}

/// Gives the focus to the window's list or text when its frame has it: File Explorer brought back
/// to the front can stay so, and then takes no shortcut.
pub fn focus_inside(window: HWND) {
    let window = window.0 as isize;
    ask(move |r| {
        if on_a_control(r) {
            return;
        }
        let Some(root) = r.window(window) else {
            return;
        };
        let inside = r.inside(
            &root,
            &[
                UIA_ListControlTypeId,
                UIA_DataGridControlTypeId,
                UIA_DocumentControlTypeId,
                UIA_EditControlTypeId,
            ],
        );
        for n in inside.iter().filter(|n| n.enabled && !n.offscreen) {
            if unsafe { n.el.SetFocus() }.is_ok() && on_a_control(r) {
                return;
            }
        }
    });
}

/// Waits for what an action changed to be readable.
pub fn settle() {
    std::thread::sleep(Duration::from_millis(150));
}
