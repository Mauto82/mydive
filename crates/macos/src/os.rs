//! macOS as the core sees it ([`Os`]): data only, so it builds on every system and the core's tests
//! run on it everywhere.

use mydive_core::os::{Apps, Os, Settings, Shortcuts, Words};

pub static MACOS: Os = Os {
    name: "macOS",
    words: Words {
        basics: "\
- This is a Mac: shortcuts use cmd (e.g. cmd+space for Spotlight, cmd+c / cmd+v, cmd+s), not ctrl.
- To open or switch to an app, use open_app with its name (Calculator, Finder, Safari, TextEdit, \
System Settings...). Do not use Spotlight.
- To reach a System Settings pane, use open_settings, not the settings' search field: pane names \
on screen follow the Mac's language.",
        new_document: "cmd+n",
        date_fields: "\
- Date and time fields on a Mac are split into parts (month, day, year, hour, minute) in the \
order the field shows: click one part, type its number, then move to the next part with Tab or \
a click. Typing a whole date into one part does not work.",
        shortcut_example: "cmd+shift+g in Finder to go to a folder",
        key_examples: r#""Return" | "cmd+space" | "cmd+s" | "Escape" | "Tab""#,
        closing_keys: "cmd+q and cmd+w",
        keyboard: "a Mac keyboard (Command, Option, Return)",
        launcher: "Dock",
        other_window: "open_app its app, then menu Window > its title if another window comes up",
        stop_keys: "⌘⇧⎋",
    },
    keys: Shortcuts {
        main: "command",
        // Variants with more modifiers match too: cmd+option+shift+backspace empties the Trash
        // without asking, cmd+option+shift+q logs out at once.
        risky: &[
            &["command", "q"],
            &["command", "esc", "option"],
            &["command", "backspace"],
            &["command", "delete"],
        ],
        // Open and Save panels run in another process and take a moment to appear.
        opens_window: &[
            &["command", "o"],
            &["command", "s"],
            &["command", "n"],
            &["command", "w"],
            &["command", "p"],
            &["command", "g"],
            &["command", "q"],
            &["command", ","],
        ],
        closes: &[&["command", "q"], &["command", "w"]],
        switch_app: ["command", "tab"],
        switches_desktop,
    },
    apps: Apps {
        extension: ".app",
        // Script Editor runs `do shell script` on cmd+r; Spotlight has a Run Shell Script action
        // on macOS 27; Python Launcher runs the .py files it opens. No GUI task needs them; in the
        // spike the model escalated to `mv` in Terminal when Finder got hard. An AppleScript
        // applet or an Automator app runs code under any name.
        terminals: &[
            "spotlight.app",
            "python launcher.app",
            "script editor.app",
            "automator.app",
            "shortcuts.app",
            "terminal.app",
            "iterm.app",
            "iterm2.app",
            "warp.app",
            "ghostty.app",
            "kitty.app",
            "alacritty.app",
            "wezterm.app",
            "hyper.app",
            "tabby.app",
            "rio.app",
        ],
        mydive: "mydive.app",
        calculator: "calculator.app",
    },
    settings: Settings {
        app: "System Settings",
        panes: &[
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
        ],
        note: settings_note,
    },
    // Cocoa action selectors.
    risky_commands: &[
        "terminate:",
        "performClose:",
        "closeAll:",
        "delete:",
        "moveToTrash:",
        "emptyTrash:",
        "logout:",
        "restart:",
        "shutDown:",
        "revertDocumentToSaved:",
    ],
    main_display: "the main display, with the menu bar",
    // The menu bar: macOS shows its purple screen-recording indicator there when the capture
    // starts, and the clock turns over.
    top_strip: 30.0,
};

/// The shortcuts for desktops and Mission Control: ctrl+arrow, ctrl+1…9.
fn switches_desktop(keys: &[String]) -> bool {
    matches!(keys, [c, k] if c == "ctrl"
        && (matches!(k.as_str(), "left" | "right" | "up" | "down")
            || (k.len() == 1 && k.as_bytes()[0].is_ascii_digit())))
}

fn settings_note(pane: &str) -> Option<&'static str> {
    match pane {
        // Asked to put an iPad below the Mac, the model clicked the pictures of the displays at
        // the top of the pane again and again, until the user stopped it (2026-12-19, twice).
        "displays" => Some(
            "\nNote: the pictures of the displays at the top of Displays are a list, not the \
             arrangement: their order says nothing about where a display sits, and clicking one \
             only chooses which display the settings below apply to. Never judge the arrangement \
             from them. To place a display above, \
             below or beside another, click the Arrange… button in this pane (Disponi… on an \
             Italian Mac; it shows only with two or more displays), drag the display's rectangle \
             there in the sheet that opens, and close the sheet. Then check the arrangement in the \
             display list that comes with the next screenshot.",
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mydive_core::keys::parse_combo;

    fn p(s: &str) -> Vec<String> {
        parse_combo(s).unwrap()
    }

    #[test]
    fn risky_and_window_keys() {
        let is_risky = |k: &[String]| MACOS.keys.is_risky(k);
        let opens_window = |k: &[String]| MACOS.keys.opens_window(k);
        assert!(is_risky(&p("cmd+q")));
        assert!(is_risky(&p("shift+cmd+q")));
        assert!(is_risky(&p("cmd+backspace")));
        // Variants with more modifiers: empty the Trash without asking, log out at once.
        assert!(is_risky(&p("cmd+option+shift+backspace")));
        assert!(is_risky(&p("cmd+option+shift+q")));
        assert!(!is_risky(&p("cmd+s")));
        assert!(!is_risky(&p("cmd+option+s")));
        assert!(opens_window(&p("cmd+s")));
        assert!(opens_window(&p("cmd+shift+g")));
        assert!(!opens_window(&p("cmd+c")));
        assert!(!opens_window(&p("s")));
    }

    #[test]
    fn only_the_desktop_shortcuts_wait_for_the_slide() {
        for s in ["ctrl+right", "ctrl+left", "ctrl+up", "ctrl+2"] {
            assert!(switches_desktop(&p(s)), "{s}");
        }
        for s in ["cmd+right", "ctrl+a", "right", "ctrl+shift+right"] {
            assert!(!switches_desktop(&p(s)), "{s}");
        }
    }

    #[test]
    fn the_prompt_names_the_mac_and_lists_its_panes() {
        let prompt = mydive_core::provider::json_protocol::system_prompt(&MACOS, 1280, 800, true);
        assert!(prompt.contains("the user's real macOS desktop"));
        assert!(prompt.contains("displays, sound, bluetooth"));
        assert!(prompt.contains("not the settings' search field"));
    }
}
