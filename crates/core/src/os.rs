//! What the core must know of the system it drives, as data: its shortcuts, the apps to keep out
//! of, its settings panes and the words the model reads about it. Each platform crate fills one
//! [`Os`] in and gives it through [`crate::Platform::os`]; the rules that use it are in the core,
//! the same for every system.

use crate::scripts::ScriptApp;

/// One operating system.
pub struct Os {
    /// Its name as the model reads it: "macOS".
    pub name: &'static str,
    pub words: Words,
    pub keys: Shortcuts,
    pub apps: Apps,
    pub settings: Settings,
    /// Commands behind menu items that cannot be taken back or end something, the same in every
    /// language: the executor asks first, as for the risky shortcuts.
    pub risky_commands: &'static [&'static str],
    /// What tells the main display from the others: "the main display, with the menu bar".
    pub main_display: &'static str,
    /// Height in points of the strip at the top of every display that changes by itself (a clock,
    /// a recording indicator): guide mode does not take it for the user acting. 0 for none.
    pub top_strip: f64,
}

/// The parts of the prompts that change with the system. Measured like the rest of a prompt.
#[derive(Clone, Copy)]
pub struct Words {
    /// The first rules: which keys shortcuts use, how apps and settings are opened.
    pub basics: &'static str,
    /// The shortcut for a new document.
    pub new_document: &'static str,
    /// The rule about date and time fields.
    pub date_fields: &'static str,
    /// A shortcut inside an app worth knowing, and what it does.
    pub shortcut_example: &'static str,
    /// Values of the key action, as the JSON protocol lists them.
    pub key_examples: &'static str,
    /// What the shortcuts that go once are called when one was asked for more times.
    pub closing_keys: &'static str,
    /// Whose keyboard guide mode names the keys of, with some of them.
    pub keyboard: &'static str,
    /// Where the user clicks to open an app.
    pub launcher: &'static str,
    /// How to reach an open window that is not on screen.
    pub other_window: &'static str,
    /// The keys that stop myDive at once, as the app has them.
    pub stop_keys: &'static str,
}

/// Shortcuts, in the canonical names of [`crate::keys`]. A combo matches a set when it holds all
/// its keys, so variants with more modifiers match too.
pub struct Shortcuts {
    /// The modifier of most shortcuts: "command" on a Mac, "ctrl" elsewhere.
    pub main: &'static str,
    /// Need a human yes in `ConfirmMode::Risky`: quitting, logging out, moving to the bin.
    pub risky: &'static [&'static [&'static str]],
    /// May open or close a window, a panel or a sheet: the executor waits for it, or the next keys
    /// land in the document.
    pub opens_window: &'static [&'static [&'static str]],
    /// Can close the app or the window that has the keys: they go once whatever the repeat.
    pub closes: &'static [&'static [&'static str]],
    /// The two keys that switch to another app, with or without shift: they pass everywhere.
    pub switch_app: [&'static str; 2],
    /// Slides to another desktop: the app in front is right only when the slide is over.
    pub switches_desktop: fn(&[String]) -> bool,
}

impl Shortcuts {
    pub fn has_main(&self, keys: &[String]) -> bool {
        crate::keys::has(keys, self.main)
    }

    pub fn is_risky(&self, keys: &[String]) -> bool {
        holds_one(keys, self.risky)
    }

    pub fn opens_window(&self, keys: &[String]) -> bool {
        holds_one(keys, self.opens_window)
    }

    pub fn closes(&self, keys: &[String]) -> bool {
        holds_one(keys, self.closes)
    }

    /// Copy or cut, exactly.
    pub fn copies(&self, keys: &[String]) -> bool {
        matches!(keys, [m, k] if m == self.main && (k == "c" || k == "x"))
    }

    /// Exactly the switch: tab alone moves the focus inside the app that has the keys.
    pub fn switches_app(&self, keys: &[String]) -> bool {
        self.switch_app.iter().all(|k| crate::keys::has(keys, k))
            && keys
                .iter()
                .all(|k| k == "shift" || self.switch_app.contains(&k.as_str()))
    }
}

fn holds_one(keys: &[String], sets: &[&[&str]]) -> bool {
    sets.iter()
        .any(|set| set.iter().all(|k| crate::keys::has(keys, k)))
}

/// Apps by bundle name ([`crate::platform::bundle_name`]): the last part of the path, lowercase.
pub struct Apps {
    /// How an app's file name ends: ".app". Never empty: it is how open_app tells an app from a
    /// document, and everything ends with an empty one.
    pub extension: &'static str,
    /// Apps that run what is typed into them or what is opened with them: terminals and script
    /// runners. A deny list, so it cannot be complete.
    pub terminals: &'static [&'static str],
    /// myDive's own app, guarded from every interface: the CLI and the MCP server must not drive
    /// its HUD and settings (a model there could point the provider at another server).
    pub mydive: &'static str,
    /// Its Delete and Cancella keys clear a digit: nothing to lose, and one question per key press.
    pub calculator: &'static str,
    /// Apps where a letter outside a text field is a command (in Logic Pro R records): text goes
    /// into them only while the system says a text field has the keys.
    pub letter_commands: &'static [&'static str],
    /// Apps that run code from inside: code goes into them only after the user's yes.
    pub scripts: &'static [ScriptApp],
}

impl Apps {
    /// Whether the last part of the path is an app, and not a bare program or a file.
    pub fn is_app(&self, path: &str) -> bool {
        path.trim_end_matches(std::path::is_separator)
            .to_lowercase()
            .ends_with(self.extension)
    }

    /// The app's name as people say it: "/Applications/Safari.app" is Safari.
    pub fn name<'a>(&self, path: &'a str) -> &'a str {
        let path = path.trim_end_matches(std::path::is_separator);
        let last = path.rsplit(std::path::is_separator).next().unwrap_or(path);
        last.strip_suffix(self.extension).unwrap_or(last)
    }
}

/// The system's settings app.
pub struct Settings {
    /// Its name, as open_app takes it.
    pub app: &'static str,
    /// The panes open_settings opens, by names that do not depend on the system's language: on an
    /// Italian Mac the model searched the settings for "schermo" and landed in Accessibility's
    /// display options instead of the displays pane (2026-12-19).
    pub panes: &'static [&'static str],
    /// What a pane shows that misleads: told with the result of open_settings, so every model gets
    /// it and only when it is there.
    pub note: fn(&str) -> Option<&'static str>,
}

/// A made-up system for the core's own tests, unlike a Mac wherever it can be.
#[cfg(test)]
pub(crate) static TEST_OS: Os = test_os();

#[cfg(test)]
pub(crate) const fn test_os() -> Os {
    Os {
        name: "TestOS",
        words: Words {
            basics: "- Shortcuts use ctrl.",
            new_document: "ctrl+n",
            date_fields: "- Type dates as they are written.",
            shortcut_example: "ctrl+l to type a folder",
            key_examples: r#""Return" | "ctrl+s""#,
            closing_keys: "ctrl+w and alt+f4",
            keyboard: "a PC keyboard (Ctrl, Alt, Enter)",
            launcher: "taskbar",
            other_window: "open_app its app",
            stop_keys: "the stop keys",
        },
        keys: Shortcuts {
            main: "ctrl",
            risky: &[&["option", "f4"]],
            opens_window: &[&["ctrl", "o"], &["ctrl", "s"]],
            closes: &[&["ctrl", "w"], &["option", "f4"]],
            switch_app: ["option", "tab"],
            switches_desktop: |_| false,
        },
        apps: Apps {
            extension: ".exe",
            terminals: &["cmd.exe"],
            mydive: "mydive.exe",
            calculator: "calc.exe",
            letter_commands: &["studio.xyz"],
            scripts: &[],
        },
        settings: Settings {
            app: "Settings",
            panes: &["display", "sound"],
            note: |_| None,
        },
        risky_commands: &[],
        main_display: "the main display, with the taskbar",
        top_strip: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::parse_combo;

    #[test]
    fn shortcuts_are_the_systems_own() {
        let k = |s: &str| parse_combo(s).unwrap();
        let keys = &TEST_OS.keys;
        assert!(keys.is_risky(&k("alt+f4")) && keys.is_risky(&k("shift+alt+f4")));
        assert!(!keys.is_risky(&k("cmd+q")));
        assert!(keys.opens_window(&k("ctrl+shift+s")) && !keys.opens_window(&k("cmd+s")));
        assert!(keys.closes(&k("ctrl+w")) && !keys.closes(&k("w")));
        assert!(keys.copies(&k("ctrl+c")) && !keys.copies(&k("ctrl+shift+c")));
        assert!(keys.switches_app(&k("alt+tab")) && keys.switches_app(&k("alt+shift+tab")));
        for s in ["alt+shift", "cmd+tab", "tab", "shift+tab", "ctrl+alt+tab"] {
            assert!(!keys.switches_app(&k(s)), "{s}");
        }
    }

    #[test]
    fn an_app_is_told_by_its_extension() {
        assert!(TEST_OS.apps.is_app("/apps/Notepad.EXE/"));
        assert!(!TEST_OS.apps.is_app("/apps/notes.txt"));
        assert_eq!(TEST_OS.apps.name("/apps/Notepad.exe/"), "Notepad");
        assert_eq!(TEST_OS.apps.name("bare"), "bare");
    }
}
