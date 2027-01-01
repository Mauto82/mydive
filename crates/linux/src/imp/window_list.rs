//! The windows on the desktop, top to bottom, as the window manager lists them (EWMH) and as the
//! server stacks them: the one in front, the one at a point, whose they are. In the server's own
//! coordinates.

use mydive_core::platform::WindowSig;
use mydive_core::region::Rect;
use mydive_core::ui::Elsewhere;
use x11rb::connection::Connection;
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::shape::{ConnectionExt as _, SK};
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConnectionExt as _, EventMask, MapState, Window, WindowClass,
};

use super::apps;
use super::x::{X, x};
use crate::desktop_entry::program_name;

/// Screen lockers that cover the desktop with a window of theirs.
const LOCKERS: [&str; 8] = [
    "i3lock",
    "slock",
    "xsecurelock",
    "xtrlock",
    "xscreensaver",
    "xscreensaver-auth",
    "xfce4-screensaver-dialog",
    "mate-screensaver-dialog",
];

/// The windows the window manager looks after, topmost first.
pub fn managed() -> Vec<Window> {
    let Ok(x) = x() else {
        return Vec::new();
    };
    let mut list = x.numbers(x.root, "_NET_CLIENT_LIST_STACKING");
    if list.is_empty() {
        list = x.numbers(x.root, "_NET_CLIENT_LIST");
    }
    list.reverse();
    list
}

/// The windows on the root, topmost first: a managed one is inside its frame, a menu or a tip is
/// itself.
fn tops() -> Vec<Window> {
    let read = |x: &X| x.conn.query_tree(x.root).ok()?.reply().ok();
    let mut list = x()
        .ok()
        .and_then(read)
        .map(|r| r.children)
        .unwrap_or_default();
    list.reverse();
    list
}

/// Shown, and something to see: an input-only window has no pixels.
fn is_shown(w: Window) -> bool {
    x().ok()
        .and_then(|x| x.conn.get_window_attributes(w).ok()?.reply().ok())
        .is_some_and(|a| a.map_state == MapState::VIEWABLE && a.class == WindowClass::INPUT_OUTPUT)
}

/// The window an app made, inside the frame the window manager put around it.
fn client_in(top: Window, managed: &[Window]) -> Window {
    fn search(x: &X, w: Window, managed: &[Window], depth: usize) -> Option<Window> {
        if managed.contains(&w) || !x.numbers(w, "WM_STATE").is_empty() {
            return Some(w);
        }
        if depth == 0 {
            return None;
        }
        let kids = x.conn.query_tree(w).ok()?.reply().ok()?.children;
        kids.into_iter()
            .rev()
            .find_map(|k| search(x, k, managed, depth - 1))
    }
    x().ok()
        .and_then(|x| search(x, top, managed, 3))
        .unwrap_or(top)
}

/// The windows that can be seen, topmost first: the one on the root and the app's inside it.
pub fn on_screen() -> Vec<(Window, Window)> {
    let managed = managed();
    tops()
        .into_iter()
        .filter(|w| is_shown(*w))
        .map(|w| (w, client_in(w, &managed)))
        .collect()
}

/// The ancestor on the root: the frame, or the window itself when it has none.
fn top_of(w: Window) -> Option<Window> {
    let x = x().ok()?;
    let mut w = w;
    for _ in 0..16 {
        let tree = x.conn.query_tree(w).ok()?.reply().ok()?;
        if tree.parent == x.root || tree.parent == 0 {
            return Some(w);
        }
        w = tree.parent;
    }
    None
}

pub fn title(w: Window) -> String {
    let Ok(x) = x() else {
        return String::new();
    };
    let utf8 = x.bytes(w, "_NET_WM_NAME");
    let name = if utf8.is_empty() {
        // Latin-1, each byte its character.
        let old = x.bytes(w, "WM_NAME");
        old.iter().map(|b| *b as char).collect()
    } else {
        String::from_utf8_lossy(&utf8).into_owned()
    };
    name.trim_end_matches('\0').to_string()
}

/// The two names of a window's class: the instance and the class.
pub fn classes(w: Window) -> Vec<String> {
    let bytes = x().map(|x| x.bytes(w, "WM_CLASS")).unwrap_or_default();
    bytes
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect()
}

/// The process a window belongs to: the server knows who made it, and what the app says of itself
/// is only for when it does not (an app on another machine, or in another container).
pub fn pid_of(w: Window) -> Option<u32> {
    let x = x().ok()?;
    let spec = ClientIdSpec {
        client: w,
        mask: ClientIdMask::LOCAL_CLIENT_PID,
    };
    let known = x
        .conn
        .res_query_client_ids(&[spec])
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.ids.iter().find_map(|i| i.value.first().copied()));
    known
        .or_else(|| x.numbers(w, "_NET_WM_PID").first().copied())
        .filter(|p| *p > 0)
}

/// Where a window is, its border included.
pub fn rect_of(w: Window) -> Option<Rect> {
    let x = x().ok()?;
    let g = x.conn.get_geometry(w).ok()?.reply().ok()?;
    let at = x
        .conn
        .translate_coordinates(w, x.root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    let border = g.border_width as i32;
    let (left, top) = (at.dst_x as i32 - border, at.dst_y as i32 - border);
    let rect = Rect::new(
        left,
        top,
        left + g.width as i32 + 2 * border,
        top + g.height as i32 + 2 * border,
    );
    (!rect.is_empty()).then_some(rect)
}

/// The window with the frame the window manager drew around it.
pub fn frame_rect(w: Window) -> Option<Rect> {
    rect_of(top_of(w)?)
}

/// Whether nothing behind a window on the root shows through: one with an alpha channel, a shape
/// of its own or less than full opacity may not cover all of its rectangle.
pub fn is_opaque(top: Window) -> bool {
    let Ok(x) = x() else {
        return false;
    };
    let depth = x.conn.get_geometry(top).ok().and_then(|c| c.reply().ok());
    let shape = x
        .conn
        .shape_query_extents(top)
        .ok()
        .and_then(|c| c.reply().ok());
    depth.is_some_and(|g| g.depth != 32)
        && !shape.is_some_and(|s| s.bounding_shaped)
        && x.numbers(top, "_NET_WM_WINDOW_OPACITY").is_empty()
}

fn has_type(w: Window, names: &[&str]) -> bool {
    let Ok(x) = x() else {
        return false;
    };
    let types = x.numbers(w, "_NET_WM_WINDOW_TYPE");
    names
        .iter()
        .any(|n| types.contains(&x.atom(&format!("_NET_WM_WINDOW_TYPE_{n}"))))
}

/// The desktop with its icons, and the panels.
fn is_shell(w: Window) -> bool {
    has_type(w, &["DESKTOP", "DOCK"])
}

/// The window of the desktop itself, with its icons.
pub fn is_desktop(w: Window) -> bool {
    has_type(w, &["DESKTOP"])
}

pub fn is_dialog(w: Window) -> bool {
    has_type(w, &["DIALOG"]) || x().is_ok_and(|x| !x.numbers(w, "WM_TRANSIENT_FOR").is_empty())
}

/// Whether the app of this window has a menu open.
pub fn menu_is_open(w: Window) -> bool {
    let kinds = ["MENU", "DROPDOWN_MENU", "POPUP_MENU"];
    with_popups(w)
        .into_iter()
        .any(|p| p != w && has_type(p, &kinds))
}

/// The window that gets the keys: the one with the input focus, which can be a menu or a launcher
/// the window manager does not look after.
pub fn foreground() -> Option<Window> {
    let x = x().ok()?;
    let active = || {
        let w = x.numbers(x.root, "_NET_ACTIVE_WINDOW").first().copied()?;
        (w != 0).then_some(w)
    };
    let focus = x.conn.get_input_focus().ok()?.reply().ok()?.focus;
    // 0 is none and 1 is whatever the pointer is on.
    if focus <= 1 || focus == x.root {
        return active();
    }
    // The focus can be on a window inside the app's.
    let top = top_of(focus)?;
    let managed = managed();
    let client = client_in(top, &managed);
    if !managed.contains(&client) && !is_shown(top) {
        // Openbox gives the keys to a hidden window of its own while no window has them.
        return active();
    }
    Some(client)
}

/// The frontmost normal window: the active one, else the topmost that is not the desktop or a
/// panel.
pub fn front_window() -> Option<Window> {
    let x = x().ok()?;
    let managed = managed();
    let normal = |w: &Window| managed.contains(w) && !is_shell(*w);
    x.numbers(x.root, "_NET_ACTIVE_WINDOW")
        .first()
        .copied()
        .filter(normal)
        .or_else(|| {
            let mut shown = on_screen().into_iter().map(|(_, c)| c);
            shown.find(normal)
        })
}

/// A window the window manager does not look after that takes the keys: a launcher (rofi, dmenu)
/// grabs the keyboard, and nothing else says so.
pub fn keyboard_panel() -> Option<Window> {
    let managed = managed();
    on_screen()
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| !managed.contains(c))
        .find(|c| apps::is_terminal(*c))
}

pub fn window_at(px: f64, py: f64) -> Option<Window> {
    let x = x().ok()?;
    let (px, py) = (px.round() as i32, py.round() as i32);
    let takes_it = |top: Window| {
        let Some(r) = rect_of(top) else {
            return false;
        };
        if !(r.left..r.right).contains(&px) || !(r.top..r.bottom).contains(&py) {
            return false;
        }
        // A click goes through where the window's input shape has no part: an overlay.
        let shape = x
            .conn
            .shape_get_rectangles(top, SK::INPUT)
            .ok()
            .and_then(|c| c.reply().ok());
        shape.is_none_or(|s| {
            s.rectangles.iter().any(|q| {
                let (dx, dy) = (px - r.left - q.x as i32, py - r.top - q.y as i32);
                (0..q.width as i32).contains(&dx) && (0..q.height as i32).contains(&dy)
            })
        })
    };
    let managed = managed();
    tops()
        .into_iter()
        .filter(|w| is_shown(*w))
        .find(|w| takes_it(*w))
        .map(|w| client_in(w, &managed))
}

/// Brings a window to the front, as a taskbar does.
pub fn activate(w: Window) -> anyhow::Result<()> {
    let x = x()?;
    // 2: asked by the user, through a pager or a taskbar. An app's own request may only blink.
    let data = [2, 0, 0, 0, 0];
    let event = ClientMessageEvent::new(32, w, x.atom("_NET_ACTIVE_WINDOW"), data);
    let mask = EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT;
    x.conn.send_event(false, x.root, mask, event)?;
    x.conn.flush()?;
    Ok(())
}

/// The window with the keys, and how many others its app shows: a dialog, a menu or a second
/// window, also when it has the title of the first.
pub fn signature() -> Option<WindowSig> {
    let w = front_window()?;
    let pid = pid_of(w)?;
    let windows = on_screen()
        .into_iter()
        .filter(|(_, c)| pid_of(*c) == Some(pid));
    Some(WindowSig {
        pid: pid as i32,
        title: title(w),
        sheets: windows.count().saturating_sub(1) as u32,
    })
}

/// The other windows of the same app, shown or not.
pub fn beside(w: Window) -> Vec<Window> {
    let pid = pid_of(w);
    let same = |c: &Window| *c != w && pid.is_some() && pid_of(*c) == pid;
    managed().into_iter().filter(same).collect()
}

/// A window and those of the same app over it, topmost first: an open menu, a list that dropped
/// down, a dialog.
pub fn with_popups(w: Window) -> Vec<Window> {
    let pid = pid_of(w);
    let mut out: Vec<Window> = on_screen()
        .into_iter()
        .map(|(_, c)| c)
        .take_while(|c| *c != w)
        .filter(|c| pid.is_some() && pid_of(*c) == pid && !is_shell(*c))
        .take(24)
        .collect();
    out.push(w);
    out
}

/// Whether a window is the front one, or a menu of it. `None` for what is never in front: the
/// desktop, a panel, a notification.
pub fn is_in_front(w: Window) -> Option<bool> {
    let front = front_window()?;
    if w == front {
        Some(true)
    } else if is_shell(w) {
        None
    } else if managed().contains(&w) {
        Some(false)
    } else {
        let pid = pid_of(front);
        (pid.is_some() && pid_of(w) == pid).then_some(true)
    }
}

/// Where what a question names is: the front window, its open menus, for a dialog the window it is
/// about (all of its app's when it does not say which), and the one its action goes to.
pub fn front_frames(target: Option<Window>) -> Option<Vec<Rect>> {
    let front = front_window()?;
    let mut out = vec![frame_rect(front)?];
    let managed = managed();
    let mut others = with_popups(front);
    others.retain(|w| !managed.contains(w));
    others.extend(target.filter(|w| !is_desktop(*w)));
    if is_dialog(front) {
        let parent = x().ok()?.numbers(front, "WM_TRANSIENT_FOR");
        match parent.first().filter(|w| managed.contains(w)) {
            Some(w) => others.push(*w),
            None => others.extend(beside(front)),
        }
    }
    let shown: Vec<Window> = on_screen().into_iter().map(|(_, w)| w).collect();
    others.retain(|w| *w != front && shown.contains(w));
    out.extend(others.into_iter().filter_map(frame_rect));
    Some(out)
}

fn has_state(w: Window, name: &str) -> bool {
    x().is_ok_and(|x| x.numbers(w, "_NET_WM_STATE").contains(&x.atom(name)))
}

/// The windows that do not show: minimised, or on another desktop.
pub fn elsewhere() -> Vec<(Window, Elsewhere)> {
    let Ok(x) = x() else {
        return Vec::new();
    };
    let here = x.numbers(x.root, "_NET_CURRENT_DESKTOP").first().copied();
    let place = |w: Window| {
        // All ones is every desktop.
        let on = x.numbers(w, "_NET_WM_DESKTOP").first().copied();
        if on.is_some_and(|d| d != u32::MAX && here.is_some_and(|h| h != d)) {
            return Some((w, Elsewhere::OtherDesktop));
        }
        has_state(w, "_NET_WM_STATE_HIDDEN").then_some((w, Elsewhere::Minimised))
    };
    managed()
        .into_iter()
        .filter(|w| !is_shell(*w) && !title(*w).is_empty())
        .filter_map(place)
        .collect()
}

/// Whether a screen locker's window is up. GNOME's and KDE's lock screens are not windows of
/// theirs: the session manager says it (bus.rs).
pub fn locker_is_up() -> bool {
    tops().into_iter().filter(|w| is_shown(*w)).any(|w| {
        let of = |s: &str| LOCKERS.contains(&program_name(s).as_str());
        classes(w).iter().any(|c| of(c))
            || pid_of(w)
                .and_then(super::processes::exe_of)
                .is_some_and(|e| of(&e))
    })
}

/// Whether a window manager says what it does with the windows.
pub fn has_window_manager() -> bool {
    x().is_ok_and(|x| {
        let says = x.numbers(x.root, "_NET_SUPPORTING_WM_CHECK");
        // The hint outlives a window manager that died: its window does not.
        says.first()
            .is_some_and(|w| x.numbers(*w, "_NET_SUPPORTING_WM_CHECK").first() == Some(w))
    })
}
