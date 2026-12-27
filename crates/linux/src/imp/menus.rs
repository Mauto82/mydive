//! The menus of the bar at the top of a window (GTK 3, Qt, LibreOffice), read and chosen without
//! opening them. The menus behind a button are controls like the others.

use anyhow::{Result, anyhow, bail};
use mydive_core::keys::parse_combo;
use mydive_core::ui::MenuItem;
use x11rb::protocol::xproto::Window;

use super::bus::{ACTION, Limits, Node, Reader, Shift, Top, ask, role, state};
use super::elements::settle;
use super::{keyboard, window_list};
use crate::binding::{shortcut, way};

pub use crate::binding::has_letter;

const ITEMS: [u32; 4] = [
    role::MENU,
    role::MENU_ITEM,
    role::CHECK_MENU_ITEM,
    role::RADIO_MENU_ITEM,
];

fn quick() -> Limits {
    Limits::of(std::time::Duration::from_millis(700))
}

fn bar(r: &Reader, top: &Top) -> Option<Node> {
    let t = r.tree(
        &top.node,
        top.shift,
        &Limits {
            depth: 8,
            ..quick()
        },
        |n| {
            let inside = [
                role::DOCUMENT_WEB,
                role::TABLE,
                role::TREE,
                role::TREE_TABLE,
                role::LIST,
            ];
            n.is(state::SHOWING) && n.role != role::MENU_BAR && !inside.contains(&n.role)
        },
    );
    let shown = |n: &Node| n.role == role::MENU_BAR && n.is(state::SHOWING);
    t.nodes.into_iter().find(shown)
}

/// The items right under a bar, a menu or an item with a submenu.
fn entries(r: &Reader, of: &Node) -> Vec<Node> {
    // Some toolkits put an open submenu in a frame of its own.
    let t = r.tree(
        of,
        Shift::default(),
        &Limits {
            depth: 2,
            ..quick()
        },
        |n| n.at == of.at || !ITEMS.contains(&n.role),
    );
    let mut all = t.nodes;
    all.retain(|n| ITEMS.contains(&n.role) && n.at != of.at && !n.name.trim().is_empty());
    all
}

pub fn titles(r: &Reader, top: &Top) -> Vec<String> {
    let bar = bar(r, top);
    let items = bar.map(|b| entries(r, &b)).unwrap_or_default();
    items.into_iter().map(|n| n.name.trim().into()).collect()
}

/// Lowercase, without the dots of "Save As...".
fn plain(s: &str) -> String {
    let s = s.trim().trim_end_matches('…').trim_end_matches("...");
    s.trim().to_lowercase()
}

/// The exact title, else the only one that starts with it, else the only one that contains it.
fn pick<'a>(entries: &'a [Node], wanted: &str) -> Option<&'a Node> {
    let w = plain(wanted);
    let only = |test: &dyn Fn(&str) -> bool| {
        let mut hits = entries.iter().filter(|e| test(&plain(&e.name)));
        hits.next().filter(|_| hits.next().is_none())
    };
    entries
        .iter()
        .find(|e| plain(&e.name) == w)
        .or_else(|| only(&|t| t.starts_with(&w)))
        .or_else(|| only(&|t| t.contains(&w)))
}

/// The items of a menu, which some apps (Thunar) only make when it opens: then it is left open.
fn items(r: &Reader, menu: &Node) -> Vec<Node> {
    let here = entries(r, menu);
    if !here.is_empty() || menu.role != role::MENU {
        return here;
    }
    let _ = r.call::<bool>(&menu.at, ACTION, "DoAction", &0i32);
    // Not found is not asked about: an item that comes late must not look like none.
    for _ in 0..8 {
        settle();
        let here = entries(r, menu);
        if !here.is_empty() {
            return here;
        }
    }
    Vec::new()
}

/// Closes the menus that were opened to read them.
fn close_menus(w: Window) {
    for _ in 0..4 {
        if !window_list::menu_is_open(w) {
            return;
        }
        let _ = keyboard::combo(&["esc".into()]);
        settle();
    }
}

fn find(r: &mut Reader, w: Window, path: &[String]) -> Result<(MenuItem, Node)> {
    let bar = r.top(w).and_then(|t| bar(r, &t));
    let Some(mut menu) = bar else {
        bail!("this app has no menu bar that can be read: use its controls, or click the menu");
    };
    let mut titles = Vec::new();
    for (level, wanted) in path.iter().enumerate() {
        let here = items(r, &menu);
        let list = |entries: &[Node]| {
            let titles: Vec<&str> = entries.iter().take(30).map(|e| e.name.trim()).collect();
            titles.join(", ")
        };
        let Some(e) = pick(&here, wanted) else {
            bail!("no menu item {wanted:?} here; there are: {}", list(&here));
        };
        titles.push(e.name.trim().to_string());
        let last = level + 1 == path.len();
        match (e.role == role::MENU, last) {
            (true, false) => menu = e.clone(),
            (true, true) => bail!(
                "{} is a submenu; its items: {}",
                titles.join(" > "),
                list(&items(r, e))
            ),
            (false, true) => {
                let binding = r.call::<String>(&e.at, ACTION, "GetKeyBinding", &0i32);
                let item = MenuItem {
                    path: titles,
                    command: None,
                    shortcut: binding.as_deref().and_then(shortcut),
                    enabled: e.is(state::ENABLED) || e.is(state::SENSITIVE),
                };
                return Ok((item, e.clone()));
            }
            (false, false) => bail!("{} has no submenu", titles.join(" > ")),
        }
    }
    bail!("an empty menu path")
}

fn late() -> anyhow::Error {
    anyhow!("the app took too long to answer: take a screenshot to see what happened")
}

pub fn item(w: Window, path: &[String]) -> Result<MenuItem> {
    let path = path.to_vec();
    let found = ask(move |r| find(r, w, &path).map(|(item, _)| item));
    close_menus(w);
    found.unwrap_or_else(|| Err(late()))
}

/// How an item is chosen.
enum Way {
    Done(String),
    /// These combos, one after the other.
    Keys(String, Vec<String>),
}

pub fn choose(w: Window, path: &[String]) -> Result<String> {
    let path = path.to_vec();
    let way = ask(move |r| {
        let (item, node) = find(r, w, &path).inspect_err(|_| close_menus(w))?;
        let title = item.path.join(" > ");
        if is_deaf_in_dialogs(r, &node) && window_list::foreground() == Some(w) {
            let binding = r.call::<String>(&node.at, ACTION, "GetKeyBinding", &0i32);
            let keys = item.shortcut.map(|s| vec![s]);
            let Some(keys) = keys.or_else(|| way(&binding?)) else {
                bail!("{title} has no key of its own: click it in its menu instead");
            };
            return Ok(Way::Keys(title, keys));
        }
        // One that opens a dialog can answer late: no answer is not a no.
        match r.call::<bool>(&node.at, ACTION, "DoAction", &0i32) {
            Some(false) => bail!("{title} cannot be chosen by name: click it in its menu instead"),
            _ => Ok(Way::Done(format!("chose {title}"))),
        }
    })
    .unwrap_or_else(|| Err(late()))?;
    let (title, keys) = match way {
        Way::Done(said) => return Ok(said),
        Way::Keys(title, keys) => (title, keys),
    };
    close_menus(w);
    for combo in &keys {
        keyboard::combo(&parse_combo(combo)?)?;
        settle();
    }
    if window_list::menu_is_open(w) {
        // Two items with the same letter: it only went from one to the other.
        close_menus(w);
        bail!("{title} has no key of its own: click it in its menu instead");
    }
    Ok(format!("chose {title}"))
}

/// GTK 3 does what is asked of a control before it answers: when that opens a dialog, the app
/// answers nothing more until the dialog is closed, and the dialog cannot be read. Its keys and
/// clicks have no such trouble.
pub fn is_deaf_in_dialogs(r: &Reader, n: &Node) -> bool {
    r.toolkit(&n.at).as_deref() == Some("gtk")
}
