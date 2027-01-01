//! The front app's controls, for mydive_core::ui: listed, pressed, set.

use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use mydive_core::action::Button;
use mydive_core::platform::UiTarget;
use mydive_core::region::Rect;
use mydive_core::ui::{Control, FIRST_ID, MAX_CONTROLS, UiView, risky_label};
use x11rb::protocol::xproto::Window;
use zbus::Variant;

use super::bus::{
    ACCESSIBLE, ACTION, COMPONENT, EDITABLE, Limits, Node, Reader, Ref, SELECTION, Shift, Tree,
    VALUE, ask, role, state,
};
use super::elements::{is_at, is_password, question, settle};
use super::{apps, keyboard, menus, mouse, window_list};

/// The whole list stops here: a step must not wait for an app with thousands of elements.
const READ_LIMIT: Duration = Duration::from_millis(1500);
/// Rows listed of one list or tree.
const ROWS_MAX: usize = 25;
/// A field's text is shown cut anyway.
const VALUE_MAX: i32 = 200;
/// AtspiRelationType: the element whose text names this one.
const LABELLED_BY: u32 = 2;

/// A listed control, kept for the actions by number.
#[derive(Debug, Clone)]
pub struct Held {
    at: Ref,
    window: Window,
    shift: Shift,
    app: Option<String>,
    role: String,
    label: String,
}

impl Held {
    fn what(&self, id: u32) -> String {
        format!("e{id} {} {:?}", self.role, self.label)
    }
}

/// A field that takes text.
fn is_field(n: &Node) -> bool {
    let kinds = [role::ENTRY, role::TEXT, role::PASSWORD];
    n.is(state::EDITABLE) && ![role::DOCUMENT_WEB, role::DOCUMENT_FRAME].contains(&n.role)
        || kinds.contains(&n.role) && n.is(state::FOCUSABLE) && !n.is(state::READ_ONLY)
}

/// A line of a list that can be selected: the cells of a table on a web page cannot.
fn is_row(n: &Node) -> bool {
    let kinds = [
        role::LIST_ITEM,
        role::TREE_ITEM,
        role::TABLE_ROW,
        role::TABLE_CELL,
        role::ICON,
    ];
    kinds.contains(&n.role) && n.is(state::SELECTABLE)
}

pub fn role_of(n: &Node) -> String {
    let role = match n.role {
        role::BUTTON => "button",
        role::PUSH_BUTTON_MENU => "menu button",
        role::TOGGLE_BUTTON => "toggle button",
        role::SWITCH => "switch",
        role::CHECK_BOX => "checkbox",
        role::RADIO_BUTTON => "radio button",
        role::COMBO_BOX => "combo box",
        role::PASSWORD => "password field",
        role::SPIN_BUTTON => "stepper",
        role::SLIDER => "slider",
        role::LINK => "link",
        role::TAB => "tab",
        role::MENU
        | role::MENU_ITEM
        | role::CHECK_MENU_ITEM
        | role::RADIO_MENU_ITEM
        | role::POPUP_MENU => "menu item",
        role::COLUMN_HEADER | role::TABLE_COLUMN_HEADER => "column header",
        _ if is_field(n) && n.is(state::MULTI_LINE) => "text area",
        _ if is_field(n) => "text field",
        _ if is_row(n) => "row",
        _ => "element",
    };
    role.into()
}

fn is_control(n: &Node) -> bool {
    role_of(n) != "element"
}

/// Nothing inside is a control of its own.
fn is_leaf(n: &Node) -> bool {
    let kinds = [
        role::BUTTON,
        role::PUSH_BUTTON_MENU,
        role::TOGGLE_BUTTON,
        role::SWITCH,
        role::CHECK_BOX,
        role::RADIO_BUTTON,
        role::PASSWORD,
        role::ENTRY,
        role::SPIN_BUTTON,
        role::SLIDER,
        role::LINK,
        role::STATIC,
        role::SCROLL_BAR,
        role::MENU_ITEM,
        role::CHECK_MENU_ITEM,
        role::RADIO_MENU_ITEM,
        role::ICON,
    ];
    kinds.contains(&n.role) || is_field(n)
}

/// What shows only the part of its content that fits.
fn clips(n: &Node) -> bool {
    [role::SCROLL_PANE, role::VIEWPORT, role::DOCUMENT_WEB].contains(&n.role)
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Its name, else the text inside, else that of its label, else what describes it.
pub fn label_of(r: &Reader, n: &Node) -> String {
    let name = one_line(&n.name);
    if !name.is_empty() {
        return name;
    }
    if !is_field(n) && n.role != role::COMBO_BOX && n.children > 0 {
        let limits = Limits {
            nodes: 60,
            depth: 4,
            ..Limits::of(Duration::from_millis(300))
        };
        let t = r.tree(n, Shift::default(), &limits, |_| true);
        let text = t.nodes.iter().skip(1).map(|n| one_line(&n.name));
        if let Some(text) = text.into_iter().find(|s| !s.is_empty()) {
            return text;
        }
    }
    labelled_by(r, &n.at).unwrap_or_else(|| one_line(&n.description))
}

fn labelled_by(r: &Reader, at: &Ref) -> Option<String> {
    let label = r.related(at, LABELLED_BY)?;
    let name = one_line(&r.read(&label, Shift::default())?.name);
    let name = name.trim_end_matches(':').to_string();
    (!name.is_empty()).then_some(name)
}

/// A control of the list: its element, and what else its line says.
struct Listed {
    node: usize,
    line: Vec<String>,
}

/// The elements of one window that are controls and show, in the order they are read.
struct Walk<'a> {
    t: &'a Tree,
    found: Vec<Listed>,
    more: usize,
}

impl Walk<'_> {
    /// Its name; that of the text in it for a cell, which has a picture and a text inside.
    fn name_of(&self, i: usize) -> String {
        let own = one_line(&self.t.nodes[i].name);
        if !own.is_empty() || self.t.nodes[i].role != role::TABLE_CELL {
            return own;
        }
        let inside = self.t.kids[i]
            .iter()
            .map(|k| one_line(&self.t.nodes[*k].name));
        inside
            .into_iter()
            .find(|n| !n.is_empty())
            .unwrap_or_default()
    }

    fn walk(&mut self, i: usize, clip: Rect) {
        let mut rows = 0;
        // Where the last line of a table is in the list, and how high on the screen.
        let mut line: Option<(usize, Rect)> = None;
        for k in &self.t.kids[i] {
            let n = &self.t.nodes[*k];
            // The titles in the menu bar are listed by name.
            if !n.is(state::SHOWING) || [role::SCROLL_BAR, role::MENU_BAR].contains(&n.role) {
                continue;
            }
            // The choices of a closed list say they show: of these only the field is there.
            if self.t.nodes[i].role == role::COMBO_BOX && !is_field(n) {
                continue;
            }
            // GTK's tables have an element for each cell, and for each picture in one: a line of
            // them is one row, by the first that has a name.
            let name = self.name_of(*k);
            let middle = n.center().map(|(_, y)| y as i32);
            if n.role == role::TABLE_CELL
                && let Some((at, rect)) = &line
                && middle.is_some_and(|m| (rect.top..rect.bottom).contains(&m))
            {
                let row = &mut self.found[*at];
                if row.line.is_empty() && !name.is_empty() {
                    row.node = *k;
                }
                if !name.is_empty() && !row.line.contains(&name) {
                    row.line.push(name);
                }
                continue;
            }
            if is_row(n) {
                rows += 1;
                if rows > ROWS_MAX {
                    self.more += 1;
                    continue;
                }
            }
            let seen = n.center().is_some_and(|(x, y)| {
                (clip.left as f64..clip.right as f64).contains(&x)
                    && (clip.top as f64..clip.bottom as f64).contains(&y)
            });
            if is_control(n) && seen {
                if self.found.len() < MAX_CONTROLS {
                    if let Some(rect) = n.rect.filter(|_| n.role == role::TABLE_CELL) {
                        line = Some((self.found.len(), rect));
                    }
                    self.found.push(Listed {
                        node: *k,
                        line: (!name.is_empty()).then_some(name).into_iter().collect(),
                    });
                } else {
                    self.more += 1;
                }
            }
            if !is_leaf(n) && n.role != role::TABLE_CELL {
                let own = n.rect.filter(|_| clips(n));
                self.walk(*k, own.map_or(clip, |r| r.intersect(&clip)));
            }
        }
    }
}

fn states_of(n: &Node) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |on: bool, name: &str| {
        if on {
            out.push(name.to_string());
        }
    };
    let pressed = n.role == role::TOGGLE_BUTTON && n.is(state::PRESSED);
    add(n.is(state::CHECKED) || pressed, "checked");
    add(n.is(state::INDETERMINATE), "mixed");
    add(n.is(state::EXPANDED) && !is_field(n), "open");
    add(!works(n), "disabled");
    add(n.is(state::SELECTED), "selected");
    add(n.is(state::FOCUSED), "focused");
    out
}

fn works(n: &Node) -> bool {
    n.is(state::ENABLED) || n.is(state::SENSITIVE)
}

fn number(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v}")
    } else {
        format!("{v:.3}")
    }
}

/// What it holds; `None` when it has no value of its own.
fn value_of(r: &Reader, n: &Node) -> Option<String> {
    match n.role {
        role::PASSWORD => None,
        role::SLIDER | role::SPIN_BUTTON => r.number(&n.at, "CurrentValue").map(number),
        role::COMBO_BOX if !n.is(state::EDITABLE) => {
            // In the browsers it is the list inside that has a choice.
            let chosen = |at: &Ref| r.child_from(at, SELECTION, "GetSelectedChild", 0);
            let chosen = chosen(&n.at).or_else(|| chosen(&r.first_child(&n.at)?))?;
            Some(one_line(&r.read(&chosen, Shift::default())?.name))
        }
        _ if is_field(n) || n.role == role::COMBO_BOX => {
            // Marks where an element is drawn inside the text (a picture in a message).
            let text = r.beginning(&n.at, VALUE_MAX)?;
            Some(text.replace('\u{fffc}', ""))
        }
        _ => None,
    }
}

/// The controls of the window in front and of the same app's windows over it (menus, dialogs).
pub fn view(w: Window, app: String) -> Option<UiView> {
    let windows = window_list::with_popups(w);
    let title = window_list::title(w);
    ask(move |r| {
        r.held.clear();
        let mut out = UiView {
            app,
            window: if title.trim().is_empty() {
                "untitled window".into()
            } else {
                title
            },
            ..UiView::default()
        };
        let mut limits = Limits::of(READ_LIMIT);
        let tops = r.tops(&windows);
        for (window, top) in &tops {
            // Closed menus and lists have all their items on the bus.
            let mut t = r.tree(&top.node, top.shift, &limits, |n| {
                n.is(state::SHOWING) && n.role != role::MENU_BAR && !is_leaf(n)
            });
            r.place(&mut t.nodes, top.shift);
            let Some(clip) = window_list::frame_rect(*window) else {
                continue;
            };
            let mut walk = Walk {
                t: &t,
                found: Vec::new(),
                more: 0,
            };
            walk.walk(0, clip);
            out.more += walk.more;
            let app = apps::identity(*window);
            for listed in &walk.found {
                let n = &t.nodes[listed.node];
                if out.controls.len() >= MAX_CONTROLS {
                    out.more += 1;
                    continue;
                }
                let id = FIRST_ID + out.controls.len() as u32;
                let label = if listed.line.len() > 1 {
                    listed.line.join(" | ")
                } else {
                    label_of(r, n)
                };
                let value = value_of(r, n).filter(|v| !v.trim().is_empty() && *v != label);
                out.controls.push(Control {
                    id,
                    role: role_of(n),
                    label: label.clone(),
                    value,
                    states: states_of(n),
                    center: n.center(),
                });
                let held = Held {
                    at: n.at.clone(),
                    window: *window,
                    shift: top.shift,
                    app: app.clone(),
                    role: role_of(n),
                    label,
                };
                r.held.insert(id, held);
            }
            limits.nodes = limits.nodes.saturating_sub(t.nodes.len());
        }
        if let Some((_, top)) = tops.iter().find(|(w2, _)| *w2 == w) {
            out.menus = menus::titles(r, top);
        }
        // An app that shows nothing on the bus still has a window: the list says it is empty.
        Some(out)
    })?
}

pub fn target(id: u32) -> Option<UiTarget> {
    ask(move |r| {
        let h = r.held.get(&id)?;
        let now = r.read(&h.at, h.shift);
        let chain = now.clone().map(|n| r.around(n, h.shift, 60));
        Some(UiTarget {
            app: h.app.clone(),
            center: now.as_ref().and_then(|n| n.center()),
            role: h.role.clone(),
            label: label_now(r, h, now.as_ref()),
            question: question(r, &chain.unwrap_or_default(), h.window, h.shift),
        })
    })?
}

/// Whether the control with this number is a password field: [`is_password`].
pub fn password_field(id: u32) -> Option<bool> {
    ask(move |r| {
        let h = r.held.get(&id)?;
        let n = r.read(&h.at, h.shift)?;
        // A value chosen from a list is no password.
        is_password(r, &n).or_else(|| (!is_field(&n)).then_some(false))
    })?
}

pub fn window_of(id: u32) -> Option<Window> {
    ask(move |r| r.held.get(&id).map(|h| h.window))?
}

/// What a button says now: a page can keep it and turn "Continue" into "Place order", and the
/// question before it goes by the label.
fn label_now(r: &Reader, h: &Held, now: Option<&Node>) -> String {
    let words = now.filter(|n| n.role != role::COMBO_BOX && !is_row(n) && !is_field(n));
    let label = words.map(|n| label_of(r, n)).unwrap_or_default();
    if label.is_empty() {
        h.label.clone()
    } else {
        label
    }
}

fn on_control(
    id: u32,
    act: impl FnOnce(&mut Reader, &Held, &Node) -> Result<String> + Send + 'static,
) -> Result<String> {
    ask(move |r| {
        let h = r.held.get(&id).cloned().ok_or_else(|| {
            anyhow!(
                "e{id} is not in the latest controls list: take a screenshot and use a number from \
                 the new list"
            )
        })?;
        let Some(now) = r.read(&h.at, h.shift).filter(|n| n.is(state::SHOWING)) else {
            bail!("e{id} is gone: take a screenshot and use a number from the new list");
        };
        if !works(&now) {
            bail!("e{id} ({} {:?}) is disabled", h.role, h.label);
        }
        act(r, &h, &now)
    })
    .unwrap_or_else(|| {
        Err(anyhow!(
            "the app took too long to answer: take a screenshot to see what happened"
        ))
    })
}

/// What its app calls the ways to press something, the best first. Chromium has "showContextMenu"
/// on everything, and "doDefault" where a click does nothing of its own.
const WAYS: [&str; 13] = [
    "click",
    "press",
    "activate",
    "toggle",
    "jump",
    "open",
    "check",
    "uncheck",
    "select",
    "switch",
    "expand",
    "collapse",
    "dodefault",
];

/// The number of the action that presses it.
fn way_to_press(r: &Reader, at: &Ref) -> Option<i32> {
    let all: Vec<(String, String, String)> = r.call(at, ACTION, "GetActions", &())?;
    let names: Vec<String> = all.into_iter().map(|a| a.0.to_lowercase()).collect();
    let known = WAYS.iter().find_map(|w| names.iter().position(|n| n == w));
    // One action with another name, or none (GTK 4): the first does what a click does.
    let other = || names.iter().position(|n| n != "showcontextmenu");
    known.or_else(other).map(|i| i as i32)
}

/// An action whose app answers late is often one that opened a dialog: it was done.
fn act_on(r: &Reader, at: &Ref) -> Option<bool> {
    // Firefox can say for a moment that there are none, after a list closes above.
    let way = (0..5).find_map(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(80));
        }
        way_to_press(r, at)
    })?;
    Some(r.call::<bool>(at, ACTION, "DoAction", &way).unwrap_or(true))
}

/// Gives it the keys, and waits until it has them: a page answers before it does.
fn focus(r: &Reader, at: &Ref) -> bool {
    r.call::<bool>(at, COMPONENT, "GrabFocus", &());
    (0..8).any(|_| {
        settle();
        r.read(at, Shift::default())
            .is_some_and(|n| n.is(state::FOCUSED))
    })
}

/// Selects it in the list or the row of tabs it is in.
fn select(r: &Reader, n: &Node) -> bool {
    let place = r.call::<i32>(&n.at, ACCESSIBLE, "GetIndexInParent", &());
    let done = |r: &Reader| {
        r.read(&n.at, Shift::default())
            .is_some_and(|n| n.is(state::SELECTED))
    };
    if let (Some(up), Some(i)) = (r.parent(&n.at), place)
        && r.call::<bool>(&up, SELECTION, "SelectChild", &i) == Some(true)
    {
        settle();
        if done(r) {
            return true;
        }
    }
    // GTK's tables select the line that gets the focus.
    focus(r, &n.at);
    done(r)
}

/// A click at the middle of a control, as a person does it. The pointer goes back where it was: a
/// move that is not myDive's own would look like the user taking over.
fn click((px, py): (f64, f64)) -> Result<()> {
    let before = mouse::position()?;
    mouse::move_to(px, py)?;
    let clicked = mouse::click(Button::Left, 1, &[]);
    // Unless the user has moved it meanwhile: that is a stop, and must be seen.
    let (x, y) = mouse::position()?;
    if (x - px).abs() <= 1.0 && (y - py).abs() <= 1.0 {
        mouse::move_to(before.0, before.1)?;
    }
    clicked?;
    settle();
    Ok(())
}

/// A button whose own action could open a dialog nobody can read, and that is covered or scrolled out
/// of view.
fn out_of_reach(r: &mut Reader, h: &Held, now: &Node) -> bool {
    now.role == role::BUTTON
        && menus::is_deaf_in_dialogs(r, now)
        && !now
            .center()
            .is_some_and(|(px, py)| is_at(r, h.window, &now.at, px, py))
}

/// What a button says now, when that is not what the list said and must not be pressed unseen.
fn turned_risky(r: &Reader, h: &Held, now: &Node, id: u32) -> Result<()> {
    let label = label_now(r, h, Some(now));
    if label != h.label && risky_label(&label) {
        bail!(
            "{} now says {label:?}: take a screenshot and use a number from the new list",
            h.what(id)
        );
    }
    Ok(())
}

/// Whether pressing it would fail, as far as can be told without doing it.
pub fn can_press(id: u32) -> Result<()> {
    on_control(id, move |r, h, now| {
        turned_risky(r, h, now, id)?;
        if out_of_reach(r, h, now) {
            return Err(not_reached(&h.what(id)));
        }
        Ok(String::new())
    })
    .map(drop)
}

/// The same for a value given to it.
pub fn can_set(id: u32) -> Result<()> {
    on_control(id, move |_, h, now| {
        let by_value = [role::COMBO_BOX, role::SLIDER, role::SPIN_BUTTON].contains(&now.role);
        match no_value(h, now, id).filter(|_| !by_value) {
            Some(why) => Err(why),
            None => Ok(String::new()),
        }
    })
    .map(drop)
}

/// Why no text can be put into it.
fn no_value(h: &Held, now: &Node, id: u32) -> Option<anyhow::Error> {
    let what = h.what(id);
    if !is_field(now) && !now.is(state::EDITABLE) {
        return Some(anyhow!(
            "{what} takes no value through accessibility: click it and type instead"
        ));
    }
    let fixed = now.is(state::READ_ONLY);
    fixed.then(|| anyhow!("{what} cannot be edited"))
}

fn not_reached(what: &str) -> anyhow::Error {
    anyhow!(
        "{what} cannot be pressed by number, or is covered or out of view: bring it into view, \
         take a screenshot and click it"
    )
}

/// Presses it by its action, or by a click where the action would leave the app deaf.
fn act_or_click(r: &mut Reader, h: &Held, now: &Node) -> Option<bool> {
    if menus::is_deaf_in_dialogs(r, now) {
        if let Some((px, py)) = now.center()
            && is_at(r, h.window, &now.at, px, py)
        {
            return Some(click((px, py)).is_ok());
        }
        // Covered, or scrolled out of view: its action could open a dialog nobody can read.
        if now.role == role::BUTTON {
            return None;
        }
    }
    act_on(r, &now.at)
}

pub fn press(id: u32) -> Result<String> {
    on_control(id, move |r, h, now| {
        let what = h.what(id);
        turned_risky(r, h, now, id)?;
        // A row is selected, not opened: its own action would open the file.
        if is_row(now) || now.role == role::TAB {
            if select(r, now) {
                return Ok(format!("selected {what}"));
            }
            if is_row(now) {
                bail!("e{id} cannot be selected through accessibility: click it instead");
            }
        }
        if is_field(now) {
            if focus(r, &now.at) {
                return Ok(format!("the keys now go to {what}"));
            }
            bail!("{what} did not take the focus: click it instead");
        }
        let toggles = [
            role::CHECK_BOX,
            role::RADIO_BUTTON,
            role::TOGGLE_BUTTON,
            role::SWITCH,
        ];
        let on = |n: &Node| n.is(state::CHECKED) || n.is(state::PRESSED);
        match act_or_click(r, h, now) {
            Some(true) if toggles.contains(&now.role) => {
                settle();
                Ok(match r.read(&now.at, h.shift).map(|n| on(&n)) {
                    Some(after) if after == on(now) => {
                        format!("pressed {what}, but it did not change: take a screenshot")
                    }
                    Some(true) => format!("pressed {what}: now checked"),
                    Some(false) => format!("pressed {what}: now unchecked"),
                    None => format!("pressed {what}"),
                })
            }
            Some(true) => Ok(format!("pressed {what}")),
            _ => Err(not_reached(&what)),
        }
    })
}

/// Whether it is in a web page. Some values set through the bus change what a page shows and send
/// it no event: a number in Chromium, a choice in Firefox. The page then works with the old one.
fn on_page(r: &Reader, n: &Node) -> bool {
    let up = r.around(n.clone(), Shift::default(), 60);
    up.iter().any(|n| n.role == role::DOCUMENT_WEB)
}

/// The place of the choice a text means: the whole name, then its beginning, then a part of it.
fn choice(names: &[String], text: &str) -> Option<usize> {
    let names: Vec<String> = names.iter().map(|n| n.trim().to_lowercase()).collect();
    let text = text.trim().to_lowercase();
    if text.is_empty() {
        return None;
    }
    let first = |is: &dyn Fn(&String) -> bool| names.iter().position(is);
    first(&|n| *n == text)
        .or_else(|| first(&|n| n.starts_with(&text)))
        .or_else(|| first(&|n| n.contains(&text)))
}

/// Chooses in a drop-down list. `None` when its choices cannot be read.
fn choose(r: &Reader, h: &Held, now: &Node, id: u32, text: &str) -> Option<Set> {
    let options = [role::MENU_ITEM, role::LIST_ITEM, role::CHECK_MENU_ITEM];
    let t = r.tree(now, h.shift, &Limits::of(READ_LIMIT), |n| {
        !options.contains(&n.role)
    });
    let items: Vec<&Node> = super::elements::in_order(&t)
        .into_iter()
        .filter(|n| options.contains(&n.role))
        .collect();
    let names: Vec<String> = items.iter().map(|n| one_line(&n.name)).collect();
    if names.is_empty() {
        return None;
    }
    let what = h.what(id);
    let Some(i) = choice(&names, text) else {
        let shown: Vec<_> = names.iter().take(30).map(|n| format!("{n:?}")).collect();
        let shown = shown.join(", ");
        return Some(Set::Done(Err(anyhow!(
            "{what} has no choice {text:?}: it has {shown}"
        ))));
    };
    let is_set = || value_of(r, now).or_else(|| r.read(&now.at, h.shift).map(|n| n.name));
    let done = || {
        settle();
        is_set().is_some_and(|v| one_line(&v) == names[i])
    };
    let said = || Some(Set::Done(Ok(format!("set {what} to {:?}", names[i]))));
    if !on_page(r, now) {
        let by_place = r.call::<bool>(&now.at, SELECTION, "SelectChild", &(i as i32));
        if by_place == Some(true) && done() {
            return said();
        }
    }
    // As a person does: open it, and press the choice. Firefox opens a list that is not this one.
    if r.toolkit(&now.at).as_deref() != Some("Gecko") {
        act_on(r, &now.at);
        settle();
        act_on(r, &items[i].at);
        let set = done();
        // Chromium's list stays open.
        let open = r.read(&now.at, h.shift);
        if open.is_some_and(|n| n.is(state::EXPANDED)) {
            act_on(r, &now.at);
            settle();
        }
        if set {
            return said();
        }
    }
    // Every list goes to the choice whose name is typed.
    focus(r, &now.at);
    Some(Set::Type(names[i].clone()))
}

/// What a control says after a value was given to it.
fn value_now(r: &Reader, n: &Node, what: &str, text: &str) -> String {
    let plain = |s: &str| s.replace("\r\n", "\n").trim_end().to_string();
    match value_of(r, n) {
        Some(v) if plain(&v) == plain(text) => format!("set {what} to {text:?}"),
        Some(v) => format!("set {what}: it now says {v:?}"),
        None => format!("set {what}"),
    }
}

/// Whether the field holds this text now.
fn holds(r: &Reader, n: &Node, text: &str) -> bool {
    let now = r.text(&n.at, text.chars().count() as i32 + 10);
    now.is_some_and(|v| v.trim_end_matches('\n') == text.trim_end_matches('\n'))
}

/// What is left to do for a value that was not taken: the keys.
enum Set {
    Done(Result<String>),
    /// This text, in place of what the field holds.
    Replace,
    /// The name of a choice, in a closed list.
    Type(String),
}

fn give_value(r: &Reader, h: &Held, now: &Node, id: u32, text: &str) -> Set {
    let what = h.what(id);
    if now.role == role::COMBO_BOX
        && !now.is(state::EDITABLE)
        && let Some(done) = choose(r, h, now, id, text)
    {
        return done;
    }
    let numeric = [role::SLIDER, role::SPIN_BUTTON].contains(&now.role);
    if now.role == role::SPIN_BUTTON && on_page(r, now) {
        focus(r, &now.at);
        return Set::Replace;
    }
    if numeric && let Ok(n) = text.trim().replace(',', ".").parse::<f64>() {
        r.set_property(&now.at, VALUE, "CurrentValue", Variant::from(n));
        settle();
        return Set::Done(Ok(value_now(r, now, &what, text)));
    }
    if let Some(why) = no_value(h, now, id) {
        return Set::Done(Err(why));
    }
    focus(r, &now.at);
    if r.call::<bool>(&now.at, EDITABLE, "SetTextContents", &text) != Some(true) {
        return Set::Replace;
    }
    settle();
    if now.role == role::PASSWORD {
        return Set::Done(Ok(format!("set {what}")));
    }
    if holds(r, now, text) {
        return Set::Done(Ok(value_now(r, now, &what, text)));
    }
    Set::Replace
}

/// The longest text typed for a value, in characters: about three seconds, in which a stop is not
/// seen.
const TYPED_MAX: usize = 400;

/// Types into a window as long as it has the keys and the user leaves the mouse alone, as the
/// executor does with a text of its own.
fn type_into(w: Window, text: &str) -> Result<()> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > TYPED_MAX {
        bail!(
            "this field takes keys only: click it and type a text of {} characters",
            chars.len()
        );
    }
    let at = mouse::position()?;
    for (i, some) in chars.chunks(48).enumerate() {
        if i > 0 && (window_list::foreground() != Some(w) || mouse::position()? != at) {
            bail!(
                "stopped after {} characters: another window has the keys, or the mouse moved",
                i * 48
            );
        }
        keyboard::type_text(&some.iter().collect::<String>())?;
    }
    Ok(())
}

pub fn set_value(id: u32, text: &str) -> Result<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let wanted = text.to_string();
    let said = on_control(id, move |r, h, now| {
        let keys = match give_value(r, h, now, id, &wanted) {
            Set::Done(done) => return done,
            keys => keys,
        };
        let has = r
            .read(&now.at, h.shift)
            .is_some_and(|n| n.is(state::FOCUSED));
        if !has || window_list::foreground() != Some(h.window) {
            bail!(
                "{} took no value and did not take the focus: click it and type instead",
                h.what(id)
            );
        }
        let _ = tx.send((keys, h.window, now.is(state::MULTI_LINE)));
        Ok(String::new())
    })?;
    // Some fields only believe the keyboard.
    match rx.try_recv() {
        Ok((Set::Type(choice), w, _)) => {
            type_into(w, &choice)?;
            on_control(id, move |r, h, now| {
                settle();
                let what = h.what(id);
                let is = value_of(r, now).unwrap_or_default();
                if one_line(&is) != choice {
                    bail!(
                        "{what} did not take {choice:?}, it now says {is:?}: take a screenshot, \
                         open it and click the choice"
                    );
                }
                Ok(format!("set {what} to {choice:?}"))
            })
        }
        Ok((_, w, lines)) => {
            // A tab leaves the field, and Return sends the form of a field of one line.
            if text.contains(|c: char| c.is_control() && !(lines && c == '\n')) {
                bail!(
                    "this field takes keys only: set it without tabs and line breaks, or click it \
                     and type"
                );
            }
            keyboard::combo(&["ctrl".into(), "a".into()])?;
            if text.is_empty() {
                keyboard::combo(&["delete".into()])?;
            }
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    // Return alone sends the message in many a chat.
                    keyboard::combo(&["shift".into(), "enter".into()])?;
                }
                type_into(w, line)?;
            }
            let wanted = text.to_string();
            on_control(id, move |r, h, now| {
                settle();
                Ok(value_now(r, now, &h.what(id), &wanted))
            })
        }
        Err(_) => Ok(said),
    }
}

#[cfg(test)]
mod tests {
    use super::choice;

    #[test]
    fn a_choice_by_its_name_or_a_part_of_it() {
        let names = ["Italy", "United Kingdom", "Northern Ireland", "Ireland"].map(String::from);
        for (text, at) in [
            ("ireland", Some(3)),
            ("United", Some(1)),
            ("kingdom", Some(1)),
            ("France", None),
            (" ", None),
        ] {
            assert_eq!(choice(&names, text), at, "{text}");
        }
    }
}
