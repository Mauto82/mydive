//! The element at a point and the focused one, and what they stand for: the button a click or a
//! key would press, the text in a field, how far a list is scrolled.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

use mydive_core::platform::{Focus, TypingTarget, UNREADABLE, UiTarget};
use mydive_core::ui::risky_label;
use x11rb::protocol::xproto::Window;

use super::bus::{
    ACTION, EDITABLE, Limits, Node, Reader, Ref, Shift, TEXT, Top, Tree, ask, role, state,
};
use super::controls::{label_of, role_of};
use super::{apps, files, window_list};
use crate::mime;
use crate::os::TERMINAL;

/// The text of a dialog passed on as its question, in characters.
const QUESTION_MAX: usize = 400;
const TEXTS_MAX: usize = 12;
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

const ITEMS: [u32; 5] = [
    role::ICON,
    role::TABLE_CELL,
    role::TABLE_ROW,
    role::LIST_ITEM,
    role::TREE_ITEM,
];

/// A file or a line in a list.
fn is_item(n: &Node) -> bool {
    ITEMS.contains(&n.role)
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

/// The texts of the dialog an element is in, and its title last: GTK gives most the name
/// "Question", and whoever is asked on a phone sees the first words.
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
    Some(joined(&root.name, texts))
}

/// The texts up to [`QUESTION_MAX`] with room left for the title, which can be the only place that says
/// "delete", and a sign where something was left out.
fn joined(title: &str, texts: impl Iterator<Item = String>) -> String {
    let one_line = |p: &str| p.split_whitespace().collect::<Vec<_>>().join(" ");
    let title: String = one_line(title).chars().take(QUESTION_MAX / 4).collect();
    let mut parts: Vec<String> = Vec::new();
    for p in texts.take(TEXTS_MAX).map(|p| one_line(&p)) {
        if !p.is_empty() && p != title && !parts.contains(&p) {
            parts.push(p);
        }
    }
    let said = parts.join(" | ");
    let room = QUESTION_MAX - title.chars().count() - 5;
    let cut: String = said.chars().take(room).collect();
    let mut out = match cut.len() == said.len() && parts.len() < TEXTS_MAX {
        true => said,
        false => format!("{cut} …"),
    };
    if !title.is_empty() {
        out.push_str(if out.is_empty() { "" } else { " | " });
        out.push_str(&title);
    }
    out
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
    let (x, y) = (px.round() as i32, py.round() as i32);
    let mut found: Option<Node> = None;
    for _ in 0..40 {
        let at = found.as_ref().map_or(&top.node.at, |n| &n.at);
        let Some(next) = r.child_at(at, x, y, top.shift).filter(|n| n != at) else {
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
    r.find(&top.node, top.shift, &[state::SHOWING], &MENU_ITEMS)
}

pub fn button_at(px: f64, py: f64) -> Option<UiTarget> {
    ask(move |r| {
        let f = hit(r, px, py)?;
        // The hit can be the text or the picture inside a button, in GTK 4 seven levels inside.
        let i = f.chain.iter().position(presses)?;
        target(r, &f.chain[i..], f.window, f.shift)
    })?
}

pub fn menu_item_at(px: f64, py: f64) -> bool {
    ask(move |r| {
        let f = hit(r, px, py)?;
        // Not the titles in the bar: a click there opens the menu.
        Some(f.chain.iter().any(|n| MENU_ITEMS[..3].contains(&n.role)))
    })
    .flatten()
    .unwrap_or(false)
}

/// The element with the keys, in the window that has them.
fn focused(r: &mut Reader) -> Option<Found> {
    let w = window_list::foreground()?;
    for (window, top) in r.tops(&window_list::with_popups(w)) {
        let found = r.find(&top.node, top.shift, &[state::FOCUSED], &[]);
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

/// What has the keys, for a text about to be typed: an open menu, else the focused element.
pub fn typing_target() -> TypingTarget {
    let said = ask(|r| {
        if chosen_item(r, window_list::foreground()?).is_some() {
            return Some(TypingTarget::Other);
        }
        let chain = focused(r)?.chain;
        let around: Vec<u32> = chain[1..].iter().map(|n| n.role).collect();
        Some(takes_text(
            chain[0].role,
            chain[0].is(state::EDITABLE),
            &around,
        ))
    });
    said.flatten().unwrap_or(TypingTarget::Unknown)
}

/// What gives a password field a role of its own. GTK 4 does not: there it is a field like any
/// other, also with its dots.
const NAMES_PASSWORDS: [&str; 4] = ["gtk", "Qt", "Chromium", "Gecko"];

/// Whether what has the keys is a password field: [`is_password`]. Suggestions under a field can
/// have the focus while the keys go to the field, so what no text goes into says nothing.
pub fn password_field() -> Option<bool> {
    ask(|r| {
        let n = focused(r)?.chain.into_iter().next()?;
        let field = n.role == role::PASSWORD || n.is(state::EDITABLE);
        is_password(r, &n).filter(|_| field)
    })?
}

/// Read whole up to this many characters, to tell that it changed.
const COMPARED_MAX: i32 = 200_000;

/// What has the keys, its place in the server's coordinates. No place in GTK 4, which can leave the margins of
/// its boxes out of it: in zenity's password dialog the caret is 32 points below its field.
pub fn focus() -> Option<Focus> {
    ask(|r| {
        let f = focused(r)?;
        let n = f.chain.first()?;
        let area = n.rect.filter(|_| !f.shift.in_window).map(|r| {
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            (r.left.into(), r.top.into(), w.into(), h.into())
        });
        let text = n.is(state::EDITABLE).then(|| {
            let mut sum = DefaultHasher::new();
            (r.length(&n.at), r.beginning(&n.at, COMPARED_MAX)).hash(&mut sum);
            sum.finish()
        });
        Some(Focus {
            role: role_of(n),
            label: label_of(r, n),
            area,
            text,
        })
    })?
}

/// `None` when it does not say it is one and what its app is made with would not say so.
pub fn is_password(r: &Reader, n: &Node) -> Option<bool> {
    if n.role == role::PASSWORD {
        return Some(true);
    }
    let told = n.is(state::MULTI_LINE)
        || NAMES_PASSWORDS.contains(&r.toolkit(&n.at).as_deref().unwrap_or_default());
    told.then_some(false)
}

/// Controls that no text goes into, though a list that drops down finds what is typed.
const NO_TEXT: [u32; 10] = [
    role::BUTTON,
    role::PUSH_BUTTON_MENU,
    role::TOGGLE_BUTTON,
    role::SWITCH,
    role::CHECK_BOX,
    role::RADIO_BUTTON,
    role::COMBO_BOX,
    role::SLIDER,
    role::LINK,
    role::TAB,
];

/// Where the keys can go to a field, or to a cell, while a line is said to have them: the
/// suggestions of an address bar or of a field in a page, a sheet, GTK 3's panel to open a file.
const TYPES_ELSEWHERE: [u32; 8] = [
    role::LIST_BOX,
    role::FILE_CHOOSER,
    role::DOCUMENT_FRAME,
    role::DOCUMENT_SPREADSHEET,
    role::DOCUMENT_PRESENTATION,
    role::DOCUMENT_TEXT,
    role::DOCUMENT_WEB,
    role::DOCUMENT_EMAIL,
];

/// Whether text goes into an element with this role, inside these from the nearest. Something else
/// only where the app names it: a window, a page, a panel or a drawing may take the keys itself.
fn takes_text(what: u32, editable: bool, around: &[u32]) -> TypingTarget {
    let files = around.first() == Some(&role::DIRECTORY_PANE);
    let line = ITEMS.contains(&what) && !around.iter().any(|r| TYPES_ELSEWHERE.contains(r));
    if editable {
        TypingTarget::Text
    } else if NO_TEXT.contains(&what) || files || line {
        TypingTarget::Other
    } else {
        TypingTarget::Unknown
    }
}

/// Whether the keys go into a terminal inside an app that is none: the panel of an editor, of a
/// file manager.
pub fn in_terminal() -> bool {
    ask(|r| focused(r).is_some_and(|f| f.chain[0].role == role::TERMINAL)).unwrap_or(false)
}

/// Whether a click at this point lands in one of those: the middle button pastes there.
pub fn terminal_at(px: f64, py: f64) -> bool {
    let found = ask(move |r| {
        Some(
            hit(r, px, py)?
                .chain
                .iter()
                .any(|n| n.role == role::TERMINAL),
        )
    });
    found.flatten().unwrap_or(false)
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

/// The button its toolkit marks as the one Return presses. GTK 4 marks none: there a button that
/// deletes, sends or pays may be it.
fn marked_default(r: &Reader, top: &Node, shift: Shift) -> Option<Node> {
    let states = [state::IS_DEFAULT, state::SHOWING];
    let mut found = r.find(top, shift, &states, &[]).into_iter();
    found.find(presses).or_else(|| {
        let all = if shift.in_window {
            buttons(r, top, shift)
        } else {
            Vec::new()
        };
        all.into_iter().find(|n| risky_label(&label_of(r, n)))
    })
}

fn buttons(r: &Reader, top: &Node, shift: Shift) -> Vec<Node> {
    let kinds = [role::BUTTON, role::PUSH_BUTTON_MENU];
    r.find(top, shift, &[state::SHOWING], &kinds)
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
    if keys.iter().any(|k| k == "enter") {
        return default_button();
    }
    // Qt and the browsers press the focused button also with shift or ctrl held, and take
    // alt+shift+letter as the letter of a button.
    let held = |k: &&String| ["option", "shift", "ctrl"].contains(&k.as_str());
    let alt = keys.iter().any(|k| k == "option");
    let mut plain = keys.iter().filter(|k| !held(k));
    let key = plain.next().filter(|_| plain.next().is_none())?.clone();
    if !alt && keys.len() > 1 && key != "space" {
        return None;
    }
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
            let mut all = if alt {
                buttons(r, &top.node, top.shift)
            } else {
                open_items(r, &top)
            };
            all.retain(presses);
            let refs: Vec<Ref> = all.iter().map(|n| n.at.clone()).collect();
            let bindings: Vec<Option<String>> = r.call_each(&refs, ACTION, "GetKeyBinding", &0i32);
            let hit = all.iter().zip(&bindings).find(|(_, b)| {
                b.as_deref()
                    .is_some_and(|b| super::menus::has_letter(b, &key, alt))
            });
            // Some say no letters: a button that deletes, sends or pays and has this one in its
            // label may be it.
            let untold = |(n, b): &(&Node, &Option<String>)| {
                let label = label_of(r, n);
                b.as_deref().unwrap_or("").is_empty()
                    && risky_label(&label)
                    && label.to_lowercase().contains(&key)
            };
            let hit = hit.or_else(|| all.iter().zip(&bindings).find(untold));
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
        if !n.is(state::EDITABLE) || !r.toolkit(&n.at)?.eq_ignore_ascii_case("gtk") {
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
            // The field of a new name, or of a search, has no path. A program's name alone starts
            // it as well, from the folder shown.
            field.filter(|t| t.contains('/') || t.starts_with('~') || mime::is_program(t))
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
    let on_desktop = window_list::is_desktop(w);
    // The window manager's frame is not the file manager's.
    let inside = window_list::rect_of(w).is_none_or(|r| {
        let (x, y) = (px as i32, py as i32);
        (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
    });
    let texts = ask(move |r| {
        let f = hit(r, px, py)?;
        if let Some(item) = f.chain.iter().find(|n| is_item(n)) {
            return Some(Some(line_of(r, item, f.shift)));
        }
        let blind = on_desktop || is_mute(f.chain.first()?, f.chain.get(1));
        (!blind).then_some(Some(Vec::new()))
    });
    match texts.flatten() {
        Some(Some(texts)) => files::opener_of_any(&texts),
        // A menu of its own, or its frame.
        _ if !inside || !window_list::managed().contains(&w) => None,
        _ => Some(UNREADABLE.into()),
    }
}

/// Files drawn without an element for each: the icon views of Thunar and PCManFM.
fn is_mute(n: &Node, up: Option<&Node>) -> bool {
    let blank = [role::PANEL, role::DRAWING_AREA, role::CANVAS, role::UNKNOWN];
    let list = [role::SCROLL_PANE, role::DIRECTORY_PANE, role::VIEWPORT];
    n.children == 0 && blank.contains(&n.role) && up.is_some_and(|u| list.contains(&u.role))
}

/// The texts of a file's line, wherever in it the point is: in a list with columns each cell is an
/// element of its own, and one of them says what kind of file it is.
fn line_of(r: &Reader, item: &Node, shift: Shift) -> Vec<String> {
    let mut texts = vec![item.name.clone()];
    if item.role != role::TABLE_CELL {
        return texts;
    }
    // A cell can be in the one of its column.
    let up = r.around(item.clone(), shift, 4);
    let table = up.iter().find(|n| n.role != role::TABLE_CELL);
    if let (Some(table), Some(rect)) = (table, item.rect) {
        let same = |n: &&Node| {
            let middle = n.rect.map(|r| (r.top + r.bottom) / 2);
            is_item(n) && middle.is_some_and(|m| (rect.top..rect.bottom).contains(&m))
        };
        let all = r.find(table, shift, &[state::SHOWING], &[]);
        texts.extend(all.iter().filter(same).map(|n| n.name.clone()));
    }
    texts
}

/// What a file manager says is selected in it.
enum Selected {
    /// The texts of the lines selected, or of the one file its status bar names.
    Files(Vec<String>),
    Nothing,
    /// There are files, and it does not say which are selected.
    Untold,
}

fn selected(r: &mut Reader, w: Window, on_thunar: bool) -> Option<Selected> {
    let top = r.top(w)?;
    let (node, shift) = (&top.node, top.shift);
    let showing = [state::SHOWING];
    // Not the folders in the side pane, one of which is always selected.
    let panes = r.find(node, shift, &showing, &[role::DIRECTORY_PANE]);
    let files = panes.first().unwrap_or(node);
    let all = r.find(files, shift, &[state::SELECTED, state::SHOWING], &[]);
    let texts = all.into_iter().filter(is_item).map(|n| n.name);
    let texts: Vec<String> = texts.filter(|n| !n.trim().is_empty()).collect();
    if !texts.is_empty() {
        return Some(Selected::Files(texts));
    }
    // An icon view says nothing, but the bar under it names the one file selected.
    let bar = r.find(node, shift, &showing, &[role::STATUS_BAR]);
    let says = bar.first().map(|n| n.name.clone()).unwrap_or_default();
    if let Some(told) = files::told_by(&says) {
        return Some(Selected::Files(told));
    }
    let t = r.tree(files, shift, &Limits::of(QUICK), |n| {
        n.is(state::SHOWING) && !is_item(n)
    });
    let mute = (0..t.nodes.len()).any(|i| {
        let mut kids = t.kids[i].iter();
        kids.any(|k| is_mute(&t.nodes[*k], Some(&t.nodes[i])))
    });
    // "2 files: 15 bytes | Free space: 117 GiB" with none selected, "Selection: 2 files: 15 bytes"
    // with two.
    let told_none = on_thunar && says.contains('|');
    Some(if (mute || t.cut) && !told_none {
        Selected::Untold
    } else {
        Selected::Nothing
    })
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
    match ask(move |r| selected(r, w, on_thunar)).flatten() {
        Some(Selected::Files(texts)) => files::opener_of_any(&texts).into_iter().collect(),
        Some(Selected::Nothing) => Vec::new(),
        // One of them may run.
        Some(Selected::Untold) | None => vec![format!("/{TERMINAL}")],
    }
}

/// What the file manager in front says in its status bar, which counts what is selected also where
/// it is scrolled out of sight.
pub fn selection_words() -> Option<String> {
    let w = window_list::front_window()?;
    apps::identity(w).filter(|a| files::is_file_manager(a))?;
    ask(move |r| {
        let top = r.top(w)?;
        let bars = r.find(&top.node, top.shift, &[state::SHOWING], &[role::STATUS_BAR]);
        Some(bars.first()?.name.clone())
    })?
}

/// Waits for what an action changed to be readable.
pub fn settle() {
    std::thread::sleep(Duration::from_millis(150));
}

#[cfg(test)]
mod tests {
    use mydive_core::platform::TypingTarget::{Other, Text, Unknown};

    use super::role::*;
    use super::takes_text;

    /// A dialog can say "delete" in its title alone, after more words than are passed on.
    #[test]
    fn a_long_dialog_keeps_its_title() {
        let texts = |t: &str| vec![t.to_string()].into_iter();
        let long = super::joined("Delete account", texts(&"some words ".repeat(90)));
        assert!(long.ends_with("… | Delete account"), "{long}");
        assert!(long.chars().count() <= super::QUESTION_MAX, "{long}");
        assert!(mydive_core::ui::risky_answer("OK", &long));
        assert_eq!(
            super::joined("Question", texts("Sure?")),
            "Sure? | Question"
        );
        let many = (0..40).map(|i| format!("text {i}"));
        assert!(super::joined("", many).ends_with("text 11 …"));
        assert!(super::joined(&"t".repeat(900), texts("x")).chars().count() < 200);
    }

    /// As the apps said it on a real desktop (experiments section 81).
    #[test]
    fn only_what_is_named_as_no_text_is_something_else() {
        let said = |what, around: &[u32]| takes_text(what, false, around);
        // A question, a file, the icons of a folder, a choice, a button of a page.
        assert_eq!(said(BUTTON, &[PANEL, ALERT]), Other);
        assert_eq!(
            said(TABLE_CELL, &[TABLE_CELL, TREE_TABLE, DIRECTORY_PANE]),
            Other
        );
        assert_eq!(said(PANEL, &[DIRECTORY_PANE, TAB, FRAME]), Other);
        assert_eq!(said(COMBO_BOX, &[DOCUMENT_WEB]), Other);
        assert_eq!(said(LINK, &[DOCUMENT_WEB]), Other);
        // Editable in any role: an address bar is a combo box, a rich text a section.
        for what in [TEXT, ENTRY, PASSWORD, COMBO_BOX, SPIN_BUTTON, TABLE_CELL] {
            assert_eq!(takes_text(what, true, &[DOCUMENT_WEB]), Text);
        }
        // The suggestion lit under Firefox's address, and under a field of a page.
        assert_eq!(said(LIST_ITEM, &[LIST_BOX, PANEL, FRAME]), Unknown);
        assert_eq!(said(LIST_ITEM, &[LIST_BOX, DOCUMENT_WEB]), Unknown);
        // A sheet's cell is written into; GTK 3's panel opens a field for what is typed.
        assert_eq!(said(TABLE_CELL, &[TABLE, DOCUMENT_SPREADSHEET]), Unknown);
        assert_eq!(said(TABLE, &[SCROLL_PANE, FILE_CHOOSER]), Unknown);
        assert_eq!(said(TABLE_CELL, &[TREE_TABLE, FILE_CHOOSER]), Unknown);
        // A page, a drawing, a part of the window: Qt's document is one.
        for what in [DOCUMENT_WEB, CANVAS, DRAWING_AREA, PANEL, FRAME, UNKNOWN] {
            assert_eq!(said(what, &[PANEL, FRAME]), Unknown);
        }
    }
}
