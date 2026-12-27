//! The element at a point and the focused one, and what they stand for: the button a click or a
//! key would press, the text in a field, how far a list is scrolled.

use std::time::Duration;

use mydive_core::platform::{UNREADABLE, UiTarget};
use x11rb::protocol::xproto::Window;

use super::bus::{
    ACTION, EDITABLE, Limits, Node, Reader, Ref, Shift, TEXT, Top, Tree, ask, role, state,
};
use super::controls::{label_of, role_of};
use super::{apps, files, window_list};
use crate::os::TERMINAL;

/// The text of a dialog passed on as its question, in characters.
const QUESTION_MAX: usize = 400;
/// For a question asked before each action: shorter than the list of controls takes.
const QUICK: Duration = Duration::from_millis(700);
/// The longest text of a field that is read whole, in characters.
const FIELD_MAX: i32 = 1000;

const MENU_ITEMS: [u32; 5] = [
    role::MENU_ITEM,
    role::CHECK_MENU_ITEM,
    role::RADIO_MENU_ITEM,
    role::MENU,
    role::POPUP_MENU,
];

/// What a click on it runs something with.
fn presses(n: &Node) -> bool {
    let buttons = [
        role::BUTTON,
        role::PUSH_BUTTON_MENU,
        role::LINK,
        role::MENU_ITEM,
        role::CHECK_MENU_ITEM,
        role::RADIO_MENU_ITEM,
    ];
    buttons.contains(&n.role)
}

/// A file or a line in a list.
fn is_item(n: &Node) -> bool {
    [
        role::ICON,
        role::TABLE_CELL,
        role::TABLE_ROW,
        role::LIST_ITEM,
        role::TREE_ITEM,
    ]
    .contains(&n.role)
}

/// The dialog an element is in: a window of its own, or what a web page draws inside itself.
/// `None` in an ordinary window.
fn dialog(chain: &[Node], w: Window) -> Option<Node> {
    let drawn = |n: &&Node| [role::DIALOG, role::ALERT].contains(&n.role);
    if let Some(d) = chain.iter().find(drawn) {
        return Some(d.clone());
    }
    chain.last().filter(|_| window_list::is_dialog(w)).cloned()
}

/// The title and the texts of the dialog an element is in.
pub fn question(r: &Reader, chain: &[Node], w: Window, shift: Shift) -> Option<String> {
    let root = dialog(chain, w)?;
    let t = r.tree(&root, shift, &Limits::of(QUICK), |n| {
        !presses(n) && ![role::MENU, role::COMBO_BOX].contains(&n.role)
    });
    let says = [
        role::LABEL,
        role::STATIC,
        role::HEADING,
        role::PARAGRAPH,
        role::TEXT,
    ];
    let texts = in_order(&t)
        .into_iter()
        .skip(1)
        .filter(|n| says.contains(&n.role) && !n.is(state::EDITABLE))
        .map(|n| n.name.clone());
    let mut parts: Vec<String> = Vec::new();
    for p in std::iter::once(root.name.clone()).chain(texts.take(12)) {
        let p = p.split_whitespace().collect::<Vec<_>>().join(" ");
        if !p.is_empty() && !parts.contains(&p) {
            parts.push(p);
        }
    }
    Some(parts.join(" | ").chars().take(QUESTION_MAX).collect())
}

/// The elements of a tree as they are read on the screen, each before those in it.
pub fn in_order(t: &Tree) -> Vec<&Node> {
    let mut out = Vec::with_capacity(t.nodes.len());
    let mut next = vec![0];
    while let Some(i) = next.pop() {
        out.push(&t.nodes[i]);
        next.extend(t.kids[i].iter().rev());
    }
    out
}

fn target(r: &Reader, chain: &[Node], w: Window, shift: Shift) -> Option<UiTarget> {
    let n = chain.first()?;
    Some(UiTarget {
        app: apps::identity(w),
        center: n.center(),
        role: role_of(n),
        label: label_of(r, n),
        question: question(r, chain, w, shift),
    })
}

/// An element and those it is in, in its window.
struct Found {
    window: Window,
    shift: Shift,
    chain: Vec<Node>,
}

/// What the app says is at a point, else the smallest element that shows there.
fn hit(r: &mut Reader, px: f64, py: f64) -> Option<Found> {
    let window = window_list::window_at(px, py)?;
    if let Some(top) = r.top(window)
        && let Some(n) = deepest(r, &top, px, py)
    {
        return Some(Found {
            window,
            shift: top.shift,
            chain: r.around(n, top.shift, 60),
        });
    }
    // An open menu is a window of its own, and its element is inside the one that opened it.
    let pid = window_list::pid_of(window)?;
    let mut all = window_list::managed();
    all.retain(|w| window_list::pid_of(*w) == Some(pid));
    for (_, top) in r.tops(&all) {
        let found = open_items(r, &top).into_iter().rev();
        if let Some(n) = found.into_iter().find(|n| n.holds(px, py)) {
            return Some(Found {
                window,
                shift: top.shift,
                chain: r.around(n, top.shift, 60),
            });
        }
    }
    None
}

/// What the app says, then what is in it: GTK 3 stops at a row of tabs.
fn deepest(r: &Reader, top: &Top, px: f64, py: f64) -> Option<Node> {
    let Some(node) = asked(r, top, px, py) else {
        return walked(r, top, px, py);
    };
    let shift = top.shift;
    let from = Top { node, shift };
    walked(r, &from, px, py).or(Some(from.node))
}

fn asked(r: &Reader, top: &Top, px: f64, py: f64) -> Option<Node> {
    let (x, y) = (
        px.round() as i32 - top.shift.dx,
        py.round() as i32 - top.shift.dy,
    );
    let mut found: Option<Node> = None;
    for _ in 0..40 {
        let at = found.as_ref().map_or(&top.node.at, |n| &n.at);
        let Some(next) = r.child_at(at, x, y).filter(|n| n != at) else {
            break;
        };
        let Some(n) = r.read(&next, top.shift) else {
            break;
        };
        found = Some(n);
    }
    // Some toolkits answer with an element elsewhere, or with the window again.
    found.filter(|n| n.holds(px, py) && n.at != top.node.at)
}

fn walked(r: &Reader, top: &Top, px: f64, py: f64) -> Option<Node> {
    let t = r.tree(&top.node, top.shift, &Limits::of(QUICK), |n| {
        n.is(state::SHOWING) && n.rect.is_none_or(|_| n.holds(px, py))
    });
    let mut all = t.nodes;
    // The deepest comes last.
    let at = all
        .iter()
        .rposition(|n| n.is(state::SHOWING) && n.holds(px, py))?;
    (at > 0).then(|| all.swap_remove(at))
}

/// Whether a click at this point lands on this element of this window, or on something inside it.
pub fn is_at(r: &mut Reader, w: Window, at: &Ref, px: f64, py: f64) -> bool {
    window_list::window_at(px, py) == Some(w)
        && hit(r, px, py).is_some_and(|f| f.chain.iter().any(|n| n.at == *at))
}

/// The items of the menus that are open in a window.
fn open_items(r: &Reader, top: &Top) -> Vec<Node> {
    let roles = &MENU_ITEMS[..];
    match r.matching(&top.node, top.shift, &[state::SHOWING], roles) {
        Some(found) => found,
        None => {
            let t = r.tree(&top.node, top.shift, &Limits::of(QUICK), |n| {
                n.is(state::SHOWING)
            });
            let mut all = t.nodes;
            all.retain(|n| n.is(state::SHOWING) && roles.contains(&n.role));
            all
        }
    }
}

pub fn button_at(px: f64, py: f64) -> Option<UiTarget> {
    ask(move |r| {
        let f = hit(r, px, py)?;
        // The hit can be the text or the picture inside a button.
        let i = f.chain.iter().take(5).position(presses)?;
        target(r, &f.chain[i..], f.window, f.shift)
    })?
}

pub fn menu_item_at(px: f64, py: f64) -> bool {
    ask(move |r| {
        let f = hit(r, px, py)?;
        // Not the titles in the bar: a click there opens the menu.
        let near = f.chain.iter().take(3);
        let mut item = near.filter(|n| MENU_ITEMS[..3].contains(&n.role));
        Some(item.next().is_some())
    })
    .flatten()
    .unwrap_or(false)
}

/// The element with the keys, in the window that has them.
fn focused(r: &mut Reader) -> Option<Found> {
    let w = window_list::foreground()?;
    for (window, top) in r.tops(&window_list::with_popups(w)) {
        let found = r.with_states(&top.node, top.shift, &[state::FOCUSED]);
        let found = found.unwrap_or_else(|| {
            let t = r.tree(&top.node, top.shift, &Limits::of(QUICK), |n| {
                n.is(state::SHOWING)
            });
            let mut all = t.nodes;
            all.retain(|n| n.is(state::FOCUSED));
            all
        });
        // A page says it has the focus along with the field in it.
        if let Some(n) = found.into_iter().next_back() {
            return Some(Found {
                window,
                shift: top.shift,
                chain: r.around(n, top.shift, 60),
            });
        }
    }
    None
}

/// Whether the keys go into a terminal inside an app that is none: the panel of an editor, of a
/// file manager.
pub fn in_terminal() -> bool {
    ask(|r| focused(r).is_some_and(|f| f.chain[0].role == role::TERMINAL)).unwrap_or(false)
}

/// The highlighted item of an open menu, which Return chooses.
fn chosen_item(r: &mut Reader, w: Window) -> Option<Found> {
    let windows = window_list::with_popups(w);
    // A menu opens in a window of its own.
    if windows.len() < 2 {
        return None;
    }
    for (window, top) in r.tops(&windows) {
        let items = open_items(r, &top);
        let lit = |n: &&Node| n.is(state::SELECTED) || n.is(state::FOCUSED);
        if let Some(n) = items.iter().rev().filter(lit).find(|n| presses(n)) {
            return Some(Found {
                window,
                shift: top.shift,
                chain: r.around(n.clone(), top.shift, 60),
            });
        }
    }
    None
}

/// Return presses the focused button; in an open menu the lit item; in a field of a web form the
/// button that sends it; in a dialog the default one.
pub fn default_button() -> Option<UiTarget> {
    ask(|r| {
        let w = window_list::foreground()?;
        if let Some(f) = chosen_item(r, w) {
            return target(r, &f.chain, f.window, f.shift);
        }
        let Some(f) = focused(r) else {
            // Nothing says where the keys go: the window's default button may get them.
            let top = r.top(w)?;
            let chain = [marked_default(r, &top.node, top.shift)?, top.node];
            return target(r, &chain, w, top.shift);
        };
        let n = &f.chain[0];
        if presses(n) {
            return target(r, &f.chain, f.window, f.shift);
        }
        if n.is(state::MULTI_LINE) && n.is(state::EDITABLE) {
            return None;
        }
        let form = f.chain.iter().find(|n| n.role == role::FORM);
        let page = f.chain.iter().any(|n| n.role == role::DOCUMENT_WEB);
        let found = match form {
            Some(form) => sends(r, form, f.shift),
            None if page => None,
            None => marked_default(r, f.chain.last()?, f.shift),
        }?;
        let chain = r.around(found, f.shift, 60);
        target(r, &chain, f.window, f.shift)
    })?
}

/// The button its toolkit marks as the one Return presses.
fn marked_default(r: &Reader, top: &Node, shift: Shift) -> Option<Node> {
    let states = [state::IS_DEFAULT, state::SHOWING];
    let found = r.with_states(top, shift, &states)?;
    found.into_iter().find(presses)
}

/// The button that sends a web form: marked, else the first.
fn sends(r: &Reader, form: &Node, shift: Shift) -> Option<Node> {
    let t = r.tree(form, shift, &Limits::of(QUICK), |n| !presses(n));
    let buttons = || {
        let all = in_order(&t).into_iter();
        all.filter(|n| n.role == role::BUTTON && n.is(state::SHOWING))
    };
    let marked = buttons().find(|n| n.is(state::IS_DEFAULT));
    marked.or_else(|| buttons().next()).cloned()
}

pub fn key_button(keys: &[String]) -> Option<UiTarget> {
    let (alt, key) = match keys {
        k if k.iter().any(|k| k == "enter") => return default_button(),
        [k] => (false, k.clone()),
        [m, k] if m == "option" => (true, k.clone()),
        _ => return None,
    };
    let one = key.chars().count() == 1;
    let w = window_list::foreground()?;
    if key == "space" && !alt {
        return ask(|r| {
            let f = focused(r)?;
            let n = &f.chain[0];
            // A link takes Return alone.
            let pressed = presses(n) && n.role != role::LINK;
            pressed.then(|| target(r, &f.chain, f.window, f.shift))?
        })?;
    }
    if key == "delete" && !alt {
        // A file manager's own Delete, on what is selected: a text field, a rename too, has the
        // focus itself.
        let app = apps::identity(w).filter(|a| files::is_file_manager(a))?;
        let on_files = ask(|r| Some(!focused(r)?.chain[0].is(state::EDITABLE))).flatten();
        return (on_files != Some(false)).then(|| UiTarget {
            app: Some(app),
            center: None,
            role: "button".into(),
            label: "Delete".into(),
            question: None,
        });
    }
    // The letter of an item in an open menu; with Alt, that of a button in the window.
    let windows = window_list::with_popups(w);
    if !one || !alt && windows.len() < 2 {
        return None;
    }
    ask(move |r| {
        for (window, top) in r.tops(&windows) {
            let mut all = open_items(r, &top);
            if alt {
                let buttons = [role::BUTTON, role::PUSH_BUTTON_MENU];
                all = r
                    .matching(&top.node, top.shift, &[state::SHOWING], &buttons)
                    .unwrap_or_default();
            }
            all.retain(presses);
            let refs: Vec<Ref> = all.iter().map(|n| n.at.clone()).collect();
            let bindings: Vec<Option<String>> = r.call_each(&refs, ACTION, "GetKeyBinding", &0i32);
            let hit = all.iter().zip(bindings).find(|(_, b)| {
                b.as_deref()
                    .is_some_and(|b| super::menus::has_letter(b, &key, alt))
            });
            if let Some((n, _)) = hit {
                let chain = r.around(n.clone(), top.shift, 60);
                return target(r, &chain, window, top.shift);
            }
        }
        None
    })?
}

pub fn focused_text() -> Option<(String, (usize, usize))> {
    ask(|r| {
        let f = focused(r)?;
        let n = &f.chain[0];
        if !n.is(state::EDITABLE) {
            return None;
        }
        let value = r.text(&n.at, FIELD_MAX)?;
        let selected = r.call::<(i32, i32)>(&n.at, TEXT, "GetSelection", &0i32);
        let (start, end) = selected.unwrap_or_default();
        // Counted in characters, and wanted in UTF-16 units.
        let units = |n: i32| -> usize {
            let before = value.chars().take(n.max(0) as usize);
            before.map(char::len_utf16).sum()
        };
        let (start, end) = (units(start), units(end));
        Some((value, (start, end.saturating_sub(start))))
    })?
}

/// Puts a character at the caret of a GTK field without a key, in place of what is selected.
/// `false` when that cannot be done.
pub fn insert(c: char) -> bool {
    ask(move |r| {
        let f = focused(r)?;
        let n = &f.chain[0];
        if !n.is(state::EDITABLE) || r.toolkit(&n.at)? != "gtk" {
            return None;
        }
        let selected = r.call::<(i32, i32)>(&n.at, TEXT, "GetSelection", &0i32);
        if let Some((start, end)) = selected
            && end > start
        {
            r.call::<bool>(&n.at, EDITABLE, "DeleteText", &(start, end))?;
        }
        let at = r.integer(&n.at, TEXT, "CaretOffset")?;
        let text = c.to_string();
        let body = (at, &text, text.len() as i32);
        let done = r.call::<bool>(&n.at, EDITABLE, "InsertText", &body)?;
        // A field of one line leaves the caret before it.
        r.call::<bool>(&n.at, TEXT, "SetCaretOffset", &(at + 1));
        Some(done)
    })
    .flatten()
    .unwrap_or(false)
}

/// What the address bar of a file manager would open on Return: a program starts from there.
pub fn return_runs() -> Option<String> {
    let app = apps::identity(window_list::foreground()?)?;
    if !files::is_file_manager(&app) {
        return None;
    }
    let read = || {
        ask(|r| {
            let f = focused(r)?;
            let n = &f.chain[0];
            let field = n.is(state::EDITABLE).then(|| r.text(&n.at, FIELD_MAX))?;
            // The field of a new name, or of a search, has no path.
            field.filter(|t| t.contains('/') || t.starts_with('~'))
        })?
    };
    let text = settled(read)?;
    (!files::is_folder(&text)).then_some(text)
}

/// What a field holds once it stops changing. The keys just typed arrive one by one: read too
/// soon, the path of a program is still that of its folder.
fn settled(read: impl Fn() -> Option<String>) -> Option<String> {
    let mut last = read()?;
    let mut still = 0;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(60));
        let now = read()?;
        still = if now == last { still + 1 } else { 0 };
        last = now;
        if still == 3 {
            return Some(last);
        }
    }
    // Never still: not a folder to vouch for.
    Some(format!("{last}…"))
}

pub fn scroll_position(px: f64, py: f64, horizontal: bool) -> Option<f64> {
    let way = if horizontal {
        state::HORIZONTAL
    } else {
        state::VERTICAL
    };
    ask(move |r| {
        let f = hit(r, px, py)?;
        let panes = f.chain.iter().filter(|n| n.role == role::SCROLL_PANE);
        for pane in panes {
            let kids = r.tree(
                pane,
                f.shift,
                &Limits {
                    depth: 1,
                    ..Limits::of(QUICK)
                },
                |_| true,
            );
            // GTK hides its bars until the pointer moves.
            let bar = |n: &&Node| n.role == role::SCROLL_BAR && n.is(way);
            let Some(bar) = kids.nodes.iter().find(bar) else {
                continue;
            };
            let read = |name| r.number(&bar.at, name);
            let (min, max) = (read("MinimumValue")?, read("MaximumValue")?);
            let now = read("CurrentValue")?;
            if max > min {
                return Some(((now - min) / (max - min)).clamp(0.0, 1.0));
            }
        }
        None
    })?
}

/// The app a click at this point starts: that of a file shown in a file manager, or that the file
/// cannot be told. Panels and docks do not say which app their buttons start.
pub fn opens_at(px: f64, py: f64) -> Option<String> {
    let w = window_list::window_at(px, py)?;
    apps::identity(w).filter(|a| files::is_file_manager(a))?;
    let names = ask(move |r| {
        let f = hit(r, px, py)?;
        if is_mute(&f.chain) {
            return Some(None);
        }
        let item = f.chain.iter().take(4).find(|n| is_item(n))?;
        Some(Some(row_names(r, item, f.shift)))
    })??;
    match names {
        Some(names) => first_opener(&names),
        None => Some(UNREADABLE.into()),
    }
}

/// Files drawn without an element for each: the icon views of Thunar and PCManFM.
fn is_mute(chain: &[Node]) -> bool {
    let blank = [role::PANEL, role::DRAWING_AREA, role::CANVAS, role::UNKNOWN];
    let list = [role::SCROLL_PANE, role::DIRECTORY_PANE, role::VIEWPORT];
    matches!(chain, [n, up, ..]
        if n.children == 0 && blank.contains(&n.role) && list.contains(&up.role))
}

/// A file's name, wherever in its line the point is: in a list with columns each cell is an
/// element of its own.
fn row_names(r: &Reader, item: &Node, shift: Shift) -> Vec<String> {
    let mut names = vec![item.name.clone()];
    if item.role == role::TABLE_CELL
        && let Some(table) = r.parent(&item.at)
        && let Some(rect) = item.rect
        && let Some(table) = r.read(&table, shift)
        && let Some(all) = r.with_states(&table, shift, &[state::SHOWING])
    {
        let same = |n: &&Node| {
            let middle = n.rect.map(|r| (r.top + r.bottom) / 2);
            is_item(n) && middle.is_some_and(|m| (rect.top..rect.bottom).contains(&m))
        };
        names.extend(all.iter().filter(same).map(|n| n.name.clone()));
    }
    names
}

fn first_opener(names: &[String]) -> Option<String> {
    let mut openers: Vec<String> = names
        .iter()
        .filter(|n| !n.trim().is_empty())
        .filter_map(|n| files::opener_of(n))
        .collect();
    // One that runs commands counts whichever column says it.
    let runs = |a: &String| a.ends_with(TERMINAL);
    match openers.iter().position(runs) {
        Some(i) => Some(openers.swap_remove(i)),
        None => openers.into_iter().next(),
    }
}

/// The apps the files selected in the file manager in front open in.
pub fn selection_opens() -> Vec<String> {
    let Some(w) = window_list::front_window() else {
        return Vec::new();
    };
    let Some(app) = apps::identity(w).filter(|a| files::is_file_manager(a)) else {
        return Vec::new();
    };
    let on_thunar = app.contains("thunar");
    let names = ask(move |r| {
        let top = r.top(w)?;
        let states = [state::SELECTED, state::SHOWING];
        let all = match r.with_states(&top.node, top.shift, &states) {
            Some(found) => found,
            None => {
                let t = r.tree(&top.node, top.shift, &Limits::of(QUICK), |n| {
                    n.is(state::SHOWING)
                });
                let mut all = t.nodes;
                all.retain(|n| n.is(state::SELECTED));
                all
            }
        };
        let names = all.into_iter().filter(is_item).map(|n| n.name);
        let names: Vec<String> = names.filter(|n| !n.trim().is_empty()).collect();
        if !names.is_empty() {
            return Some((names, false));
        }
        // An icon view says nothing, but the bar under it names the one file selected.
        let bar = r.matching(&top.node, top.shift, &[state::SHOWING], &[role::STATUS_BAR])?;
        let says = bar.first().map(|n| n.name.clone()).unwrap_or_default();
        let named: Vec<String> = files::named_in(&says).into_iter().collect();
        // "Selection: 2 files: 15 bytes": with none selected it also says the space left.
        let several = named.is_empty() && on_thunar && !says.is_empty() && !says.contains('|');
        Some((named, several))
    });
    let (names, several) = names.flatten().unwrap_or_default();
    if several {
        // Which ones cannot be told: one of them may run.
        return vec![format!("/{TERMINAL}")];
    }
    let mut out: Vec<String> = names.iter().filter_map(|n| files::opener_of(n)).collect();
    out.sort();
    out.dedup();
    out
}

/// Waits for what an action changed to be readable.
pub fn settle() {
    std::thread::sleep(Duration::from_millis(150));
}
