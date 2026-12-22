//! The action vocabulary. Names follow the members of Claude's computer-use toolset, so a
//! provider with a native computer-use tool and one answering in JSON share one executor; press,
//! set_value and menu act on the controls the accessibility list shows ([`crate::ui`]).
//! Every coordinate here is in *model space*: pixels of the screenshot the model saw.

use serde::Serialize;

use crate::screen::Shot;

/// The System Settings panes open_settings opens, by a name that does not depend on the Mac's
/// language: on an Italian Mac the model searched the settings for "schermo" and landed in
/// Accessibility's display options instead of the displays pane (2026-12-19). Each platform maps
/// the names to its own panes.
pub const SETTINGS_PANES: [&str; 29] = [
    "displays",
    "sound",
    "bluetooth",
    "wifi",
    "network",
    "appearance",
    "desktop_dock",
    "wallpaper",
    "keyboard",
    "mouse",
    "trackpad",
    "battery",
    "notifications",
    "focus",
    "about",
    "software_update",
    "date_time",
    "language_region",
    "accessibility",
    "privacy_security",
    "users_groups",
    "lock_screen",
    "screen_time",
    "sharing",
    "printers",
    "menu_bar",
    "siri",
    "storage",
    "login_items",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "name", rename_all = "snake_case")]
pub enum Action {
    Screenshot,
    /// A close-up of `[x0, y0, x1, y1]`, returned as an image.
    Zoom {
        region: [i32; 4],
    },
    /// `count` 1, 2 or 3 (double and triple click). `hold` = modifiers held during the click.
    Click {
        button: Button,
        count: u8,
        at: Option<Point>,
        hold: Option<String>,
    },
    Drag {
        from: Point,
        to: Point,
    },
    MouseMove {
        to: Point,
    },
    Scroll {
        at: Option<Point>,
        direction: Direction,
        amount: u32,
    },
    Type {
        text: String,
    },
    Key {
        combo: String,
        repeat: u32,
    },
    HoldKey {
        combo: String,
        secs: f64,
    },
    Wait {
        secs: f64,
    },
    OpenApp {
        app: String,
    },
    /// Open a System Settings pane by its name in [`SETTINGS_PANES`].
    OpenSettings {
        pane: String,
    },
    /// Press control `element` of the latest controls list (its number, 101 for e101).
    Press {
        element: u32,
    },
    /// Set control `element`'s value and confirm it.
    SetValue {
        element: u32,
        text: String,
    },
    /// Choose the front app's menu item at `path`, menu bar title first.
    Menu {
        path: Vec<String>,
    },
    /// The model asked for something malformed; running it reports `reason` back.
    Invalid {
        reason: String,
    },
}

impl Action {
    /// Actions that do not change the desktop.
    pub fn is_passive(&self) -> bool {
        matches!(
            self,
            Action::Screenshot
                | Action::Zoom { .. }
                | Action::Wait { .. }
                | Action::MouseMove { .. }
        )
    }

    /// Short form for logs and the progress line, e.g. `left_click(640,400)`.
    pub fn describe(&self) -> String {
        let at = |p: &Option<Point>| p.map(|p| format!("({},{})", p.x, p.y)).unwrap_or_default();
        match self {
            Action::Screenshot => "screenshot".into(),
            Action::Zoom { region: r } => format!("zoom[{},{},{},{}]", r[0], r[1], r[2], r[3]),
            Action::Click {
                button,
                count,
                at: p,
                hold,
            } => {
                let name = match (button, count) {
                    (Button::Right, _) => "right_click",
                    (Button::Middle, _) => "middle_click",
                    (_, 2) => "double_click",
                    (_, 3) => "triple_click",
                    _ => "left_click",
                };
                let hold = hold.as_ref().map(|h| format!("+{h}")).unwrap_or_default();
                format!("{name}{}{hold}", at(p))
            }
            Action::Drag { from, to } => {
                format!("drag({},{})->({},{})", from.x, from.y, to.x, to.y)
            }
            Action::MouseMove { to } => format!("mouse_move({},{})", to.x, to.y),
            Action::Scroll {
                at: p,
                direction,
                amount,
            } => format!("scroll{} {direction:?} {amount}", at(p)).to_lowercase(),
            Action::Type { text } => describe_text(text),
            Action::Key { combo, repeat } if *repeat > 1 => format!("key {combo} x{repeat}"),
            Action::Key { combo, .. } => format!("key {combo}"),
            Action::HoldKey { combo, secs } => format!("hold_key {combo} {secs}s"),
            Action::Wait { secs } => format!("wait {secs}s"),
            Action::OpenApp { app } => format!("open_app {app}"),
            Action::OpenSettings { pane } => format!("open_settings {pane}"),
            Action::Press { element } => format!("press e{element}"),
            Action::SetValue { element, text } => {
                format!("set_value e{element} {}", &describe_text(text)[5..])
            }
            Action::Menu { path } => format!("menu {}", path.join(" > ")),
            Action::Invalid { reason } => format!("invalid ({})", truncate(reason, 60)),
        }
    }
}

/// Typed text as the confirmation dialog shows it: the first 200 characters, and when there is
/// more, how much more, so the user knows they are not seeing all they approve (up to 5000).
const TYPE_SHOWN: usize = 200;

fn describe_text(text: &str) -> String {
    let n = text.chars().count();
    if n <= TYPE_SHOWN {
        return format!("type {text:?}");
    }
    let shown: String = text.chars().take(TYPE_SHOWN).collect();
    format!("type {shown:?} (+{} more characters)", n - TYPE_SHOWN)
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max.saturating_sub(3)).collect::<String>() + "..."
    }
}

/// An action as the model planned it, with the id it is reported back under.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlannedAction {
    pub id: String,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, Clone)]
pub struct ActionResult {
    pub id: String,
    pub ok: bool,
    /// Not run because an earlier action in the batch failed or changed the window.
    pub skipped: bool,
    pub text: String,
    pub image: Option<Shot>,
}

impl ActionResult {
    pub fn ok(id: &str) -> Self {
        Self::text(id, "OK")
    }

    pub fn text(id: &str, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ok: true,
            skipped: false,
            text: text.into(),
            image: None,
        }
    }

    pub fn error(id: &str, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ok: false,
            skipped: false,
            text: text.into(),
            image: None,
        }
    }

    pub fn skipped(id: &str, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ok: false,
            skipped: true,
            text: text.into(),
            image: None,
        }
    }

    pub fn image(id: &str, shot: Shot) -> Self {
        Self {
            id: id.into(),
            ok: true,
            skipped: false,
            text: "image attached".into(),
            image: Some(shot),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_typed_text_says_how_much_is_hidden() {
        let short = Action::Type {
            text: "hello".into(),
        };
        assert_eq!(short.describe(), "type \"hello\"");
        let exact = Action::Type {
            text: "a".repeat(200),
        };
        assert!(!exact.describe().contains("more characters"));
        let long = Action::Type {
            text: "a".repeat(5000),
        };
        let d = long.describe();
        assert!(d.ends_with("(+4800 more characters)"), "{d}");
        assert!(
            d.contains(&"a".repeat(200)) && !d.contains(&"a".repeat(201)),
            "{d}"
        );
    }
}
