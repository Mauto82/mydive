//! What the core needs from the operating system. One implementation per OS
//! (`mydive-macos`; Windows and Linux later). Coordinates here are *logical* points of the main
//! display (what the OS clicks in), never model space: [`crate::screen::Screen`] converts.

use anyhow::{Result, bail};
use image::RgbaImage;

use crate::action::{Action, Button};
use crate::os::Os;
use crate::ui::{MenuItem, OtherWindow, UiView};

/// What has the keys, as far as the system tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypingTarget {
    /// A text field or a document.
    Text,
    /// Something else: a list, a button, a drawing area. There a letter may be a command.
    Other,
    /// The app does not say: Blender, some web pages.
    Unknown,
}

/// Identifies the focused window: changes when an action opens or closes a window, a dialog or a
/// sheet such as Save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowSig {
    pub pid: i32,
    pub title: String,
    pub sheets: u32,
}

/// What [`Platform::opens_at`] gives for a file shown without telling its name: it may be a program.
pub const UNREADABLE: &str = "/unreadable";

/// The role of a password field, as every platform names it in the controls list.
pub const PASSWORD_FIELD: &str = "password field";

pub trait Platform: Send + Sync {
    /// The system's shortcuts, apps, settings panes and words.
    fn os(&self) -> &'static Os;

    /// Size of the main display in logical points.
    fn screen_size(&self) -> Result<(f64, f64)>;
    /// The main display at its physical resolution (Retina: twice the logical size).
    fn capture(&self) -> Result<RgbaImage>;

    fn mouse_position(&self) -> Result<(f64, f64)>;
    fn mouse_move(&self, x: f64, y: f64) -> Result<()>;
    /// Click `count` times at the current position, with `hold` modifiers (canonical key names).
    fn click(&self, button: Button, count: u8, hold: &[String]) -> Result<()>;
    fn drag(&self, from: (f64, f64), to: (f64, f64), hold: &[String]) -> Result<()>;
    /// Scroll by whole lines; positive `dy` scrolls up, positive `dx` scrolls right.
    fn scroll(&self, dx: i32, dy: i32) -> Result<()>;

    /// Press a combo of canonical key names (see [`crate::keys`]) with every modifier set on
    /// every event.
    fn key_combo(&self, keys: &[String]) -> Result<()>;
    fn key_hold(&self, keys: &[String], secs: f64) -> Result<()>;
    /// Type text independently of the keyboard layout and without using the clipboard.
    fn type_text(&self, text: &str) -> Result<()>;
    /// Puts a script in at one go through the clipboard, which then gets back what it held; false
    /// where there is no way to. Code editors indent each new line themselves, so a script typed
    /// key by key comes out with twice the spaces and does not run.
    fn paste_script(&self, _text: &str) -> Result<bool> {
        Ok(false)
    }

    /// Whether there is a way to, for [`Platform::paste_script`].
    fn pastes_scripts(&self) -> bool {
        false
    }

    /// The displays, in global logical points (origin at the main display's top-left corner, y
    /// down). The default is the main display alone.
    fn displays(&self) -> Vec<Display> {
        match self.screen_size() {
            Ok((width, height)) => vec![Display {
                name: "display".into(),
                x: 0.0,
                y: 0.0,
                width,
                height,
                main: true,
            }],
            Err(_) => Vec::new(),
        }
    }
    /// A capture of this rectangle of the desktop (global logical points), every display in it
    /// as arranged and black where there is none. Only the main display by default.
    fn capture_area(&self, x: f64, y: f64, width: f64, height: f64) -> Result<RgbaImage> {
        let (w, h) = self.screen_size()?;
        if (x, y, width, height) != (0.0, 0.0, w, h) {
            anyhow::bail!("capturing more than the main display is not supported on this platform");
        }
        self.capture()
    }
    /// Why this action would fail whatever the user says, told without doing any of it: somebody
    /// far away is not asked about it then. `None` too when the platform cannot tell beforehand.
    fn refuses(&self, _a: &Action) -> Option<String> {
        None
    }

    /// Launch or activate an app by name; returns at once.
    fn open_app(&self, name: &str) -> Result<()>;
    /// Open a System Settings pane by its name in [`crate::os::Settings::panes`]; returns at
    /// once.
    fn open_settings(&self, pane: &str) -> Result<()> {
        anyhow::bail!("opening the settings pane {pane:?} is not supported on this platform")
    }
    /// The bundle (or executable) path an app name resolves to, when it can be told.
    fn app_path(&self, name: &str) -> Option<String>;
    /// Path of the app owning the frontmost normal window. Panels such as Spotlight are skipped.
    fn front_app(&self) -> Option<String>;
    /// Path of the app that would get a click at this logical point (the Dock for its icons, the
    /// frontmost app for its menu bar). `None` when the platform cannot tell.
    fn app_at(&self, _x: f64, _y: f64) -> Option<String> {
        None
    }
    /// The app that opening the item at this point launches: a Dock icon's app, or for a file or
    /// app shown in a window (Finder) the app itself or the file's default app. A click there
    /// opens it (Dock) or selects it for cmd+o, and a file dropped on it opens in it.
    fn opens_at(&self, _x: f64, _y: f64) -> Option<String> {
        None
    }
    /// Whether the point is on a menu item, whose click runs a command on the selection.
    fn menu_item_at(&self, _x: f64, _y: f64) -> bool {
        false
    }
    /// The button, link or menu item a click at this point would press, with its label: the
    /// executor asks before one that deletes, sends or pays. `None` for anything else, or when
    /// the platform cannot tell (a web page whose browser shows nothing to accessibility).
    fn button_at(&self, _x: f64, _y: f64) -> Option<UiTarget> {
        None
    }
    /// The button Return would press in the window that has the keys (a dialog's blue one).
    fn default_button(&self) -> Option<UiTarget> {
        None
    }
    /// The button these keys (canonical names) would press in the window that has them. Return its
    /// default one; elsewhere than on a Mac also space the focused one, and a letter the one with
    /// that letter underlined.
    fn key_button(&self, keys: &[String]) -> Option<UiTarget> {
        crate::keys::has(keys, "enter")
            .then(|| self.default_button())
            .flatten()
    }
    /// What Return would run as a command from the focused field (File Explorer's address bar
    /// starts programs). `None` for any other field, or when it only opens a folder.
    fn return_runs(&self) -> Option<String> {
        None
    }
    /// The apps the frontmost app's selected items open in (a .command selected in Finder opens
    /// in Terminal on cmd+o).
    fn selection_opens(&self) -> Vec<String> {
        Vec::new()
    }
    /// What the app in front says of what is selected in it, in its own words ("Selection: 2
    /// files: 15 bytes"), for whoever is asked about deleting it without seeing the screen.
    fn selection_words(&self) -> Option<String> {
        None
    }
    /// The active app, which gets the keystrokes: usually front_app, but an app can take the
    /// keyboard with a floating window (a terminal's hotkey window) while another app's window is
    /// in front. `None` when the platform cannot tell.
    fn active_app(&self) -> Option<String> {
        None
    }
    /// The app of a panel that floats above the front window and takes the keyboard while it is
    /// up without becoming the active app (Spotlight), since front_app skips panels.
    fn keyboard_panel(&self) -> Option<String> {
        None
    }
    /// Where typed text would go: [`TypingTarget`].
    fn typing_target(&self) -> TypingTarget {
        TypingTarget::Unknown
    }
    /// Whether the control with this number, or without one what has the keys, is a password field.
    /// `None` when the platform cannot tell: then a text that goes there is not shown in a question
    /// that leaves this computer.
    fn password_field(&self, element: Option<u32>) -> Option<bool> {
        Some(self.ui_target(element?)?.role == PASSWORD_FIELD)
    }
    /// What has the keys, when the platform can name it.
    fn focus(&self) -> Option<Focus> {
        None
    }
    /// Whether this is in the window in front or in a menu of it. `None` when the platform cannot
    /// tell, or for a click on a panel, which is never in front.
    fn in_front_window(&self, _what: Spot) -> Option<bool> {
        None
    }
    /// Where the front window is, its frame included, its menus, for a dialog the window it is
    /// about, and the window the action goes to, which can be a notification. Empty when the
    /// platform cannot tell, and then the whole screen counts.
    fn front_areas(&self, _target: Option<Spot>) -> Vec<Area> {
        Vec::new()
    }
    /// The focused text field's value and its selected range (start, length, in UTF-16 units),
    /// when there is one and the platform can tell.
    fn focused_text(&self) -> Option<(String, (usize, usize))> {
        None
    }
    /// The other files in the same list, when the focused field is a file's name being changed
    /// (Finder, File Explorer); empty anywhere else.
    fn names_beside(&self) -> Vec<String> {
        Vec::new()
    }
    /// The extension left out of the file name in the focused field: what is typed there gets it
    /// added (File Explorer, when it hides the extensions).
    fn hidden_extension(&self) -> Option<String> {
        None
    }
    /// The apps mydive is running inside (terminal, IDE, the mydive app): keystrokes there are
    /// refused, a stray Return would run a command or send a message.
    fn host_apps(&self) -> Vec<String>;
    fn window_signature(&self) -> Option<WindowSig>;

    /// Whether the screen is locked: a screenshot shows the lock screen, and keys would go into
    /// its password field.
    fn locked(&self) -> bool {
        false
    }

    /// Changes every time something is copied; `None` when the platform cannot tell.
    fn clipboard_change_count(&self) -> Option<i64>;
    /// Text on the clipboard, or `Err(kinds)` naming the non-text data it holds.
    fn clipboard_text(&self) -> std::result::Result<String, Vec<String>>;
    /// What a click with the middle button pastes: on X11 the text selected last, in any window,
    /// without a copy.
    fn middle_click_pastes(&self) -> Option<String> {
        None
    }

    /// The front app's controls through the accessibility API, numbered from
    /// [`crate::ui::FIRST_ID`]; the numbers hold until the next call. `None` when the platform
    /// cannot read them, or the front app is one that stays out of screenshots (a host app, a
    /// hidden app): its controls would show what its windows do.
    fn ui_view(&self) -> Option<UiView> {
        None
    }
    /// The open windows the screenshot does not show: on another desktop or minimised, without
    /// those of the apps that stay out of screenshots. Empty when the platform cannot tell.
    fn windows_elsewhere(&self) -> Vec<OtherWindow> {
        Vec::new()
    }
    /// How far the scrollable area under this point is scrolled, 0 at the start and 1 at the end,
    /// from its scroll bar. `None` when it has none that can be read (most web pages).
    fn scroll_position(&self, _x: f64, _y: f64, _horizontal: bool) -> Option<f64> {
        None
    }
    /// Control `id` of the last view: the app it belongs to and its centre, for the executor's
    /// checks before it is pressed or set.
    fn ui_target(&self, _id: u32) -> Option<UiTarget> {
        None
    }
    /// Presses control `id` (a button, a checkbox, a tab, a row) without the mouse.
    fn ui_press(&self, _id: u32) -> Result<String> {
        bail!("pressing controls is not supported on this platform: click instead")
    }
    /// Sets control `id`'s value (a text field, a slider) and confirms it, as Return would.
    fn ui_set_value(&self, _id: u32, _text: &str) -> Result<String> {
        bail!("setting values is not supported on this platform: click and type instead")
    }
    /// The front app's menu item at `path` ("Insert", "Shape", "Oval"), without choosing it.
    fn ui_menu_item(&self, _path: &[String]) -> Result<MenuItem> {
        bail!("menus by path are not supported on this platform: click the menu instead")
    }
    /// Chooses the front app's menu item at `path`.
    fn ui_press_menu(&self, _path: &[String]) -> Result<String> {
        bail!("menus by path are not supported on this platform: click the menu instead")
    }
}

/// Left, top, width and height in global logical points.
pub type Area = (f64, f64, f64, f64);

/// What an action goes to: whatever has the keys, a control by its number, or a point in global
/// logical points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spot {
    Keys,
    Control(u32),
    Point(f64, f64),
}

/// The element that has the keys.
#[derive(Debug, Clone, PartialEq)]
pub struct Focus {
    pub role: String,
    pub label: String,
    pub area: Option<Area>,
    /// Another number for another text, also where [`Platform::focused_text`] has too much to give.
    pub text: Option<u64>,
}

/// A control the model named by number, as the executor checks it.
#[derive(Debug, Clone, PartialEq)]
pub struct UiTarget {
    /// The path of the app it belongs to.
    pub app: Option<String>,
    pub center: Option<(f64, f64)>,
    pub role: String,
    pub label: String,
    /// The text of the dialog it is in, when the platform reads it: where a dialog asks "Delete
    /// this file?" and its buttons say Yes and No, the label alone says nothing.
    pub question: Option<String>,
}

/// One display, in global logical points.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The main display: it has the menu bar, and the origin of the coordinates.
    pub main: bool,
}

/// A file name without this extension, when it has it and something before it.
pub fn without_extension<'a>(name: &'a str, ext: &str) -> Option<&'a str> {
    let (stem, own) = name.rsplit_once('.')?;
    (!stem.is_empty() && own.to_lowercase() == ext.to_lowercase()).then_some(stem)
}

/// Last path component of an app path, lowercase: "/Applications/Safari.app" -> "safari.app".
/// Safari launches from a Cryptex path but its windows report /Applications/Safari.app, so apps
/// are compared by bundle name.
pub fn bundle_name(path: &str) -> String {
    path.trim_end_matches(std::path::is_separator)
        .rsplit(std::path::is_separator)
        .next()
        .unwrap_or(path)
        .to_lowercase()
}
