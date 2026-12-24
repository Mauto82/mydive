//! The front app's controls, for mydive_core::ui: listed, pressed, set.

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use mydive_core::platform::{UiTarget, bundle_name, without_extension};
use mydive_core::ui::{Control, FIRST_ID, MAX_CONTROLS, UiView};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::*;
use windows::core::BSTR;

use super::elements::{is_address_bar, question, settle};
use super::uia::{Node, Reader, ask};
use super::{keyboard, menus, shell_items, window_list};

/// The whole list stops here: a step must not wait for an app with thousands of elements.
const READ_LIMIT: Duration = Duration::from_millis(1500);
const VISIT_MAX: usize = 4000;
const DEPTH_MAX: usize = 40;
/// Rows listed of one list or tree.
const ROWS_MAX: usize = 25;
/// An action the app is still busy with, often with the dialog it opened: it was pressed.
const STILL_BUSY: windows::core::HRESULT = windows::core::HRESULT(UIA_E_TIMEOUT as i32);

/// A listed control, kept for the actions by number.
pub struct Held {
    node: Node,
    window: isize,
    role: String,
    label: String,
}

pub fn role_of(n: &Node) -> String {
    let k = n.kind;
    #[allow(non_upper_case_globals)]
    let role = match k {
        UIA_ButtonControlTypeId if n.toggle.is_some() && !n.invokes => "switch",
        UIA_ButtonControlTypeId | UIA_SplitButtonControlTypeId => "button",
        UIA_CheckBoxControlTypeId => "checkbox",
        UIA_RadioButtonControlTypeId => "radio button",
        UIA_ComboBoxControlTypeId => "combo box",
        UIA_EditControlTypeId if n.password => "password field",
        UIA_EditControlTypeId => "text field",
        UIA_DocumentControlTypeId => "text area",
        UIA_HyperlinkControlTypeId => "link",
        UIA_ListItemControlTypeId | UIA_DataItemControlTypeId | UIA_TreeItemControlTypeId => "row",
        UIA_MenuItemControlTypeId => "menu item",
        UIA_SliderControlTypeId => "slider",
        UIA_SpinnerControlTypeId => "stepper",
        UIA_TabItemControlTypeId => "tab",
        UIA_HeaderItemControlTypeId => "column header",
        _ => "element",
    };
    role.into()
}

fn is_row(n: &Node) -> bool {
    [
        UIA_ListItemControlTypeId,
        UIA_DataItemControlTypeId,
        UIA_TreeItemControlTypeId,
    ]
    .contains(&n.kind)
}

fn is_control(n: &Node) -> bool {
    let plain = [
        UIA_WindowControlTypeId,
        UIA_PaneControlTypeId,
        UIA_ListControlTypeId,
        UIA_TreeControlTypeId,
        UIA_DataGridControlTypeId,
        UIA_TextControlTypeId,
        UIA_ImageControlTypeId,
        UIA_MenuControlTypeId,
        UIA_MenuBarControlTypeId,
        UIA_TitleBarControlTypeId,
        UIA_ScrollBarControlTypeId,
        UIA_ThumbControlTypeId,
        UIA_ToolBarControlTypeId,
        UIA_StatusBarControlTypeId,
        UIA_TabControlTypeId,
        UIA_HeaderControlTypeId,
        UIA_ToolTipControlTypeId,
    ];
    role_of(n) != "element" || n.invokes && !plain.contains(&n.kind)
}

/// Nothing inside is a control of its own.
fn is_leaf(n: &Node) -> bool {
    [
        UIA_ButtonControlTypeId,
        UIA_CheckBoxControlTypeId,
        UIA_RadioButtonControlTypeId,
        UIA_HyperlinkControlTypeId,
        UIA_TextControlTypeId,
        UIA_ImageControlTypeId,
        UIA_EditControlTypeId,
        UIA_ScrollBarControlTypeId,
        UIA_SliderControlTypeId,
        UIA_MenuItemControlTypeId,
        UIA_ProgressBarControlTypeId,
    ]
    .contains(&n.kind)
}

/// Its name, else the text inside (web pages, WinUI), else its help.
pub fn label_of(r: &Reader, n: &Node) -> String {
    if !n.name.trim().is_empty() {
        // Some classic buttons leave in the mark of their underlined letter.
        return n.name.trim().trim_start_matches('&').to_string();
    }
    let inner = is_row(n) || role_of(n) == "button" || role_of(n) == "link";
    let text = inner
        .then(|| r.inside(n, &[UIA_TextControlTypeId]))
        .into_iter()
        .flatten()
        .map(|t| t.name)
        .find(|t| !t.trim().is_empty());
    text.unwrap_or_else(|| n.help.clone()).trim().to_string()
}

struct Walk<'a> {
    r: &'a Reader,
    started: Instant,
    visited: usize,
    window: isize,
    found: Vec<(Control, Held)>,
    more: usize,
}

impl Walk<'_> {
    fn over(&self) -> bool {
        self.visited >= VISIT_MAX || self.started.elapsed() >= READ_LIMIT
    }

    fn walk(&mut self, n: &Node, depth: usize, clip: (i32, i32, i32, i32)) {
        if self.over() || depth > DEPTH_MAX {
            return;
        }
        let mut rows = 0;
        for k in self.r.children(n) {
            if self.over() {
                return;
            }
            self.visited += 1;
            // The new apps hold an open menu in a frame of no size, which counts as off the screen.
            let (left, top, right, bottom) = k.rect;
            let frame = right <= left && bottom <= top && k.kind == UIA_WindowControlTypeId;
            // The scroll bars' own arrows are for the wheel; an open menu's window is read by
            // itself.
            if k.offscreen && !frame
                || k.kind == UIA_ScrollBarControlTypeId
                || k.class == window_list::POPUP_HOST
            {
                continue;
            }
            let row = is_row(&k);
            if row {
                rows += 1;
                if rows > ROWS_MAX {
                    self.more += 1;
                    continue;
                }
            }
            let inside = |(x, y): &(f64, f64)| {
                *x >= clip.0 as f64
                    && *x <= clip.2 as f64
                    && *y >= clip.1 as f64
                    && *y <= clip.3 as f64
            };
            if is_control(&k)
                && let Some(center) = k.center().filter(inside)
            {
                self.keep(&k, center);
            }
            // A branch of a tree holds the others.
            if !is_leaf(&k) && (!row || k.kind == UIA_TreeItemControlTypeId) {
                self.walk(&k, depth + 1, clip);
            }
        }
    }

    fn keep(&mut self, n: &Node, center: (f64, f64)) {
        if self.found.len() >= MAX_CONTROLS {
            self.more += 1;
            return;
        }
        let label = label_of(self.r, n);
        let mut states = Vec::new();
        let mut state = |on: bool, name: &str| {
            if on {
                states.push(name.to_string());
            }
        };
        state(n.toggle == Some(ToggleState_On.0), "checked");
        state(n.toggle == Some(ToggleState_Indeterminate.0), "mixed");
        state(n.expanded == Some(ExpandCollapseState_Expanded.0), "open");
        state(!n.enabled, "disabled");
        state(n.selected == Some(true), "selected");
        state(n.focused, "focused");
        let number = |v: f64| {
            if v.fract() == 0.0 {
                format!("{v}")
            } else {
                format!("{v:.3}")
            }
        };
        let value = n
            .value
            .clone()
            .or_else(|| n.range.map(number))
            .filter(|v| !v.trim().is_empty() && *v != label);
        let id = FIRST_ID + self.found.len() as u32;
        let role = role_of(n);
        self.found.push((
            Control {
                id,
                role: role.clone(),
                label: label.clone(),
                value,
                states,
                center: Some(center),
            },
            Held {
                node: n.clone(),
                window: self.window,
                role,
                label,
            },
        ));
    }
}

/// The controls of the window in front and of the same app's windows over it (menus, dialogs).
pub fn view(hwnd: HWND, app: String) -> Option<UiView> {
    let windows: Vec<isize> = window_list::with_popups(hwnd)
        .into_iter()
        .map(|h| h.0 as isize)
        .collect();
    let menus = menus::titles(hwnd);
    let title = window_list::title(hwnd);
    ask(move |r| {
        let mut walk = Walk {
            r,
            started: Instant::now(),
            visited: 0,
            window: 0,
            found: Vec::new(),
            more: 0,
        };
        for w in windows {
            walk.window = w;
            if let Some(root) = walk.r.window(w) {
                let clip = root.rect;
                walk.walk(&root, 0, clip);
            }
        }
        let more = walk.more;
        let (controls, held): (Vec<Control>, Vec<Held>) = walk.found.into_iter().unzip();
        r.held = controls.iter().map(|c| c.id).zip(held).collect();
        Some(UiView {
            app,
            window: if title.trim().is_empty() {
                "untitled window".into()
            } else {
                title
            },
            controls,
            menus,
            more,
        })
    })?
}

pub fn target(id: u32) -> Option<UiTarget> {
    ask(move |r| {
        let h = r.held.get(&id)?;
        Some(UiTarget {
            app: window_list::app_of(HWND(h.window as *mut _)),
            center: h.node.center(),
            role: h.role.clone(),
            label: h.label.clone(),
            question: question(r, Some(&h.node), h.window),
        })
    })?
}

fn on_control(
    id: u32,
    act: impl FnOnce(&Reader, &Held, &Node) -> Result<String> + Send + 'static,
) -> Result<String> {
    ask(move |r| {
        let h = r.held.get(&id).ok_or_else(|| {
            anyhow!(
                "e{id} is not in the latest controls list: take a screenshot and use a number from \
                 the new list"
            )
        })?;
        // A closed window's elements still answer some calls: its control type does not.
        let Some(now) = r.read(&h.node.el) else {
            bail!("e{id} is gone: take a screenshot and use a number from the new list");
        };
        if !now.enabled {
            bail!("e{id} ({} {:?}) is disabled", h.role, h.label);
        }
        act(r, h, &now)
    })
    .unwrap_or_else(|| {
        Err(anyhow!(
            "the app took too long to answer: take a screenshot to see what happened"
        ))
    })
}

pub fn press(id: u32) -> Result<String> {
    on_control(id, move |r, h, now| {
        let el = &now.el;
        let tried = |res: windows::core::Result<()>| match res {
            Err(e) if e.code() != STILL_BUSY => Err(anyhow!("pressing e{id} failed: {e}")),
            _ => Ok(()),
        };
        let what = format!("e{id} {} {:?}", h.role, h.label);
        unsafe {
            // A row is selected, not opened: Invoke on a file would start it.
            if is_row(now) || now.selected.is_some() {
                if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                ) {
                    tried(p.Select())?;
                    return Ok(format!("selected {what}"));
                }
                if is_row(now) {
                    bail!("e{id} cannot be selected through accessibility: click it instead");
                }
            }
            if let Some(before) = now.toggle
                && let Ok(p) =
                    el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            {
                tried(p.Toggle())?;
                settle();
                let after = r.read(el).and_then(|n| n.toggle);
                return Ok(match after {
                    Some(a) if a == before => {
                        format!("pressed {what}, but it did not change: take a screenshot")
                    }
                    Some(a) if a == ToggleState_On.0 => format!("pressed {what}: now checked"),
                    Some(_) => format!("pressed {what}: now unchecked"),
                    None => format!("pressed {what}"),
                });
            }
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            {
                tried(p.Invoke())?;
                return Ok(format!("pressed {what}"));
            }
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            ) {
                let open = now.expanded == Some(ExpandCollapseState_Expanded.0);
                tried(if open { p.Collapse() } else { p.Expand() })?;
                let did = if open { "closed" } else { "opened" };
                return Ok(format!("{did} {what}"));
            }
        }
        bail!(
            "e{id} ({} {:?}) cannot be pressed through accessibility: click it instead",
            h.role,
            h.label
        )
    })
}

/// Gives the focus to a field that only believes the keyboard, and says whether it is one and the
/// keys go there: the name in an Open or Save panel (a name set in any other way shows in the
/// field, and Windows 11's Notepad saves with the one that was there before), and an address bar
/// (File Explorer's stays as it was).
fn focus_typed_field(id: u32) -> bool {
    ask(move |r| {
        let h = r.held.get(&id)?;
        let window = HWND(h.window as *mut _);
        let combo = |n: &Node| n.kind == UIA_ComboBoxControlTypeId;
        let name = || {
            window_list::class(window) == "#32770" && r.around(h.node.clone(), 2).iter().any(combo)
        };
        let address = || {
            window_list::app_of(window)
                .is_some_and(|a| is_address_bar(r, &h.node, &bundle_name(&a)))
        };
        if h.node.password || !(name() || address()) {
            return None;
        }
        unsafe { h.node.el.SetFocus() }.ok()?;
        Some(has_keys(r, h, UIA_EditControlTypeId))
    })
    .flatten()
    .unwrap_or(false)
}

/// Whether the keys go to a control of this kind, where the listed one is.
fn has_keys(r: &Reader, h: &Held, kind: UIA_CONTROLTYPE_ID) -> bool {
    let Some(has) = r.focused().filter(|n| n.kind == kind) else {
        return false;
    };
    let (left, top, right, bottom) = h.node.rect;
    has.center().is_some_and(|(x, y)| {
        (left as f64..=right as f64).contains(&x) && (top as f64..=bottom as f64).contains(&y)
    }) && window_list::foreground() == Some(HWND(h.window as *mut _))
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

/// Chooses in a drop-down list by opening it and selecting, as a person does. Set as a value it
/// shows the choice and the app is not told: Paint wrote another format in a file called .jpg.
/// `None` when its choices cannot be read, or when it takes any text.
fn choose(id: u32, text: &str) -> Option<Result<String>> {
    let text = text.to_string();
    ask(move |r| {
        let h = r.held.get(&id)?;
        let now = r.read(&h.node.el)?;
        if now.kind != UIA_ComboBoxControlTypeId
            || !now.enabled
            || !r.inside(&now, &[UIA_EditControlTypeId]).is_empty()
        {
            return None;
        }
        let list: IUIAutomationExpandCollapsePattern =
            unsafe { now.el.GetCurrentPatternAs(UIA_ExpandCollapsePatternId) }.ok()?;
        // Some lists have their choices only while open.
        let _ = unsafe { list.Expand() };
        settle();
        let items = r.inside(&now, &[UIA_ListItemControlTypeId]);
        let names: Vec<String> = items.iter().map(|n| n.name.clone()).collect();
        let what = format!("e{id} {} {:?}", h.role, h.label);
        let chosen = choice(&names, &text).map(|i| {
            unsafe {
                items[i]
                    .el
                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                        UIA_SelectionItemPatternId,
                    )
                    .and_then(|p| p.Select())
            }
            .map_err(|e| anyhow!("choosing in {what} failed: {e}: open it and click the choice"))
        });
        settle();
        let _ = unsafe { list.Collapse() };
        settle();
        match chosen {
            _ if names.is_empty() => None,
            Some(done) => Some(done.map(|()| value_now(r, &now.el, &what, &text))),
            None => {
                let shown: Vec<_> = names.iter().take(30).map(|n| format!("{n:?}")).collect();
                let shown = shown.join(", ");
                Some(Err(anyhow!(
                    "{what} has no choice {text:?}: it has {shown}"
                )))
            }
        }
    })?
}

/// What a control says after a value was given to it.
fn value_now(r: &Reader, el: &IUIAutomationElement, what: &str, text: &str) -> String {
    let plain = |s: &str| s.replace("\r\n", "\n").trim_end().to_string();
    let now = r.read(el);
    match now.and_then(|n| n.value.or(n.range.map(|v| v.to_string()))) {
        Some(v) if plain(&v) == plain(text) => format!("set {what} to {text:?}"),
        Some(v) => format!("set {what}: it now says {v:?}"),
        None => format!("set {what}"),
    }
}

pub fn set_value(id: u32, text: &str) -> Result<String> {
    // The name of a file being renamed, where its extension is hidden and added again.
    if text.contains('.')
        && let Some(ext) = shell_items::hidden_extension()
        && let Some(stem) = without_extension(text, &ext)
        && ask(move |r| has_keys(r, r.held.get(&id)?, UIA_EditControlTypeId).then_some(()))
            .flatten()
            .is_some()
    {
        return Ok(format!(
            "{} (extensions are hidden here and the file's own is added: myDive left it out, so \
             it is not doubled)",
            set_value(id, stem)?
        ));
    }
    let text = text.to_string();
    if let Some(chosen) = choose(id, &text) {
        return chosen;
    }
    // A line break would press the panel's button.
    if !text.contains(char::is_control) && focus_typed_field(id) {
        keyboard::combo(&["home".into()])?;
        keyboard::combo(&["shift".into(), "end".into()])?;
        if text.is_empty() {
            keyboard::combo(&["delete".into()])?;
        }
        keyboard::type_text(&text)?;
        return on_control(id, move |r, h, now| {
            settle();
            let what = format!("e{id} {} {:?}", h.role, h.label);
            Ok(value_now(r, &now.el, &what, &text))
        });
    }
    on_control(id, move |r, h, now| {
        let el = &now.el;
        let _ = unsafe { el.SetFocus() };
        let what = format!("e{id} {} {:?}", h.role, h.label);
        if let Ok(p) = unsafe {
            el.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
        } && let Ok(number) = text.trim().replace(',', ".").parse::<f64>()
        {
            unsafe { p.SetValue(number) }.map_err(|e| anyhow!("setting e{id} failed: {e}"))?;
        } else if let Ok(p) =
            unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
        {
            if now.read_only {
                bail!("e{id} ({} {:?}) cannot be edited", h.role, h.label);
            }
            unsafe { p.SetValue(&BSTR::from(&text)) }
                .map_err(|e| anyhow!("setting e{id} failed: {e}: click it and type instead"))?;
        } else {
            bail!(
                "e{id} ({} {:?}) takes no value through accessibility: click it and type instead",
                h.role,
                h.label
            );
        }
        settle();
        if now.password {
            return Ok(format!("set {what}"));
        }
        Ok(value_now(r, el, &what, &text))
    })
}

#[cfg(test)]
mod tests {
    use super::choice;

    #[test]
    fn a_choice_by_its_name_or_a_part_of_it() {
        let names = [
            "Paint Project File",
            "PNG (*.png)",
            "JPEG (*.jpg;*.jpeg)",
            "All",
        ];
        let names = names.map(String::from);
        for (text, at) in [
            ("JPEG", Some(2)),
            ("png (*.png)", Some(1)),
            ("*.jpg", Some(2)),
            ("al", Some(3)),
            ("GIF", None),
            (" ", None),
        ] {
            assert_eq!(choice(&names, text), at, "{text}");
        }
    }
}
