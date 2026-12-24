//! The menus of classic windows, read and chosen without opening them. Newer apps draw their own:
//! those are controls like the others.

use anyhow::{Result, anyhow, bail};
use mydive_core::keys::parse_combo;
use mydive_core::ui::MenuItem;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMenu, GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW, GetSubMenu, HMENU,
    MF_BYPOSITION, MF_DISABLED, MF_GRAYED, PostMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    WM_COMMAND, WM_INITMENU, WM_INITMENUPOPUP,
};

struct Entry {
    title: String,
    shortcut: Option<String>,
    enabled: bool,
    menu: Option<HMENU>,
    command: u32,
}

/// "Save &As...\tCtrl+Shift+S" is Save As... and ctrl+shift+s.
fn split(raw: &str) -> (String, Option<String>) {
    let (title, keys) = match raw.split_once('\t') {
        Some((t, k)) => (t, Some(k)),
        None => (raw, None),
    };
    // Two of them are one that shows.
    let title = title
        .replace("&&", "\0")
        .replace('&', "")
        .replace('\0', "&");
    let combo = keys
        .and_then(|k| parse_combo(&k.trim().to_lowercase()).ok())
        .map(|k| k.join("+"));
    (title.trim().to_string(), combo)
}

fn entries(menu: HMENU) -> Vec<Entry> {
    let count = unsafe { GetMenuItemCount(Some(menu)) }.max(0);
    let mut out = Vec::new();
    for i in 0..count {
        let mut buf = [0u16; 256];
        let n = unsafe { GetMenuStringW(menu, i as u32, Some(&mut buf), MF_BYPOSITION) };
        let (title, shortcut) = split(&String::from_utf16_lossy(&buf[..n.max(0) as usize]));
        if title.is_empty() {
            continue;
        }
        let state = unsafe { GetMenuState(menu, i as u32, MF_BYPOSITION) };
        let sub = unsafe { GetSubMenu(menu, i) };
        out.push(Entry {
            title,
            shortcut,
            // With a submenu the high bytes are its length: the low one is the state.
            enabled: state & (MF_GRAYED.0 | MF_DISABLED.0) == 0,
            menu: (!sub.is_invalid()).then_some(sub),
            command: unsafe { GetMenuItemID(menu, i) },
        });
    }
    out
}

fn bar(hwnd: HWND) -> Option<HMENU> {
    let m = unsafe { GetMenu(hwnd) };
    (!m.is_invalid()).then_some(m)
}

pub fn titles(hwnd: HWND) -> Vec<String> {
    let entries = bar(hwnd).map(entries).unwrap_or_default();
    entries.into_iter().map(|e| e.title).collect()
}

/// Lowercase, without the dots of "Save As...".
fn plain(s: &str) -> String {
    let s = s.trim().trim_end_matches('…').trim_end_matches("...");
    s.trim().to_lowercase()
}

/// The exact title, else the only one that starts with it, else the only one that contains it.
fn pick<'a>(entries: &'a [Entry], wanted: &str) -> Option<&'a Entry> {
    let w = plain(wanted);
    let only = |test: &dyn Fn(&str) -> bool| {
        let mut hits = entries.iter().filter(|e| test(&plain(&e.title)));
        hits.next().filter(|_| hits.next().is_none())
    };
    entries
        .iter()
        .find(|e| plain(&e.title) == w)
        .or_else(|| only(&|t| t.starts_with(&w)))
        .or_else(|| only(&|t| t.contains(&w)))
}

/// Asks the window to bring a menu up to date, as opening it does: what is greyed out, the recent
/// files.
fn refresh(hwnd: HWND, message: u32, menu: HMENU, position: usize) {
    unsafe {
        SendMessageTimeoutW(
            hwnd,
            message,
            WPARAM(menu.0 as usize),
            LPARAM(position as isize),
            SMTO_ABORTIFHUNG,
            500,
            None,
        )
    };
}

fn find(hwnd: HWND, path: &[String]) -> Result<(MenuItem, u32)> {
    let Some(mut menu) = bar(hwnd) else {
        bail!("this app has no menu bar that can be read: use its controls, or click the menu");
    };
    refresh(hwnd, WM_INITMENU, menu, 0);
    let mut titles = Vec::new();
    for (level, wanted) in path.iter().enumerate() {
        let here = entries(menu);
        let list = |entries: &[Entry]| {
            let titles: Vec<&str> = entries.iter().take(30).map(|e| e.title.as_str()).collect();
            titles.join(", ")
        };
        let position = |e: &Entry| here.iter().position(|o| std::ptr::eq(o, e)).unwrap_or(0);
        let Some(e) = pick(&here, wanted) else {
            bail!("no menu item {wanted:?} here; there are: {}", list(&here));
        };
        titles.push(e.title.clone());
        let last = level + 1 == path.len();
        match (e.menu, last) {
            (Some(sub), false) => {
                refresh(hwnd, WM_INITMENUPOPUP, sub, position(e));
                menu = sub;
            }
            (Some(sub), true) => {
                refresh(hwnd, WM_INITMENUPOPUP, sub, position(e));
                bail!(
                    "{} is a submenu; its items: {}",
                    titles.join(" > "),
                    list(&entries(sub))
                );
            }
            (None, true) => {
                let item = MenuItem {
                    path: titles,
                    command: None,
                    shortcut: e.shortcut.clone(),
                    enabled: e.enabled,
                };
                return Ok((item, e.command));
            }
            (None, false) => bail!("{} has no submenu", titles.join(" > ")),
        }
    }
    bail!("an empty menu path")
}

pub fn item(hwnd: HWND, path: &[String]) -> Result<MenuItem> {
    find(hwnd, path).map(|(item, _)| item)
}

pub fn choose(hwnd: HWND, path: &[String]) -> Result<String> {
    let (item, command) = find(hwnd, path)?;
    // Posted: a command that opens a dialog would hold a sent message until it closes.
    unsafe {
        PostMessageW(
            Some(hwnd),
            WM_COMMAND,
            WPARAM(command as usize & 0xffff),
            LPARAM(0),
        )
    }
    .map_err(|e| anyhow!("choosing {} failed: {e}", item.path.join(" > ")))?;
    Ok(format!("chose {}", item.path.join(" > ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_loses_its_marks_and_its_shortcut() {
        assert_eq!(split("&New\tCtrl+N"), ("New".into(), Some("ctrl+n".into())));
        assert_eq!(
            split("Find && Replace..."),
            ("Find & Replace...".into(), None)
        );
        assert_eq!(split("E&xit\tAlt+F4").1.as_deref(), Some("option+f4"));
    }
}
