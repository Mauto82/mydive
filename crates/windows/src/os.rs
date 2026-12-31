//! Windows as the core sees it ([`Os`]): data only, so it builds on every system.

use mydive_core::os::{Apps, Os, Settings, Shortcuts, Words};
use mydive_core::scripts::ScriptApp;

use crate::panes;

/// The name given to the Run dialog, which belongs to Explorer: see [`Apps::terminals`] below.
pub const RUN_DIALOG: &str = "run dialog.exe";

pub static WINDOWS: Os = Os {
    name: "Windows",
    words: Words {
        basics: "\
- This is Windows: shortcuts use ctrl (e.g. ctrl+c / ctrl+v, ctrl+s), alt+tab switches window, \
alt opens an app's menus.
- To open or switch to an app, use open_app with its name (Calculator, File Explorer, Microsoft \
Edge, Notepad, Settings...). Do not use the Start menu, its search or the Run dialog.
- To reach a Settings page, use open_settings, not the settings' search field: page names on \
screen follow the computer's language.",
        new_document: "ctrl+n",
        date_fields: "\
- Date and time fields are split into parts (day, month, year, hour, minute) in the order the \
field shows: click one part, type its number, then move to the next part with the right arrow or \
a click. Typing a whole date into one part does not work.",
        shortcut_example: "ctrl+l in File Explorer to type a folder's path",
        key_examples: r#""Return" | "ctrl+s" | "alt+tab" | "Escape" | "Tab""#,
        closing_keys: "alt+f4, ctrl+w and ctrl+f4",
        keyboard: "a PC keyboard (Ctrl, Alt, Enter)",
        launcher: "taskbar",
        other_window: "open_app its app, then alt+tab if another window comes up",
        stop_keys: "Ctrl+Alt+Esc",
    },
    keys: Shortcuts {
        main: "ctrl",
        risky: &[
            &["option", "f4"],
            // Deletes for good in File Explorer; plain Delete, which every text field uses, is
            // not asked about.
            &["shift", "delete"],
            // Locks the session: nothing works after it.
            &["command", "l"],
        ],
        opens_window: &[
            &["ctrl", "o"],
            &["ctrl", "s"],
            &["ctrl", "n"],
            &["ctrl", "w"],
            &["ctrl", "p"],
            &["ctrl", "f4"],
            &["option", "f4"],
            &["f12"],
        ],
        closes: &[&["option", "f4"], &["ctrl", "f4"], &["ctrl", "w"]],
        switch_app: ["option", "tab"],
        switches_desktop,
    },
    apps: Apps {
        extension: ".exe",
        // Terminals, script hosts, and what runs a command typed into it: the Start menu with its
        // search, the Run dialog, the registry editor's and the task manager's own Run.
        terminals: &[
            "cmd.exe",
            "powershell.exe",
            "powershell_ise.exe",
            "pwsh.exe",
            "windowsterminal.exe",
            "wt.exe",
            "openconsole.exe",
            "conhost.exe",
            "wsl.exe",
            "bash.exe",
            "mintty.exe",
            "git-bash.exe",
            "git-cmd.exe",
            "putty.exe",
            "alacritty.exe",
            "wezterm-gui.exe",
            "kitty.exe",
            "hyper.exe",
            "tabby.exe",
            "warp.exe",
            "rio.exe",
            "conemu.exe",
            "conemu64.exe",
            "mshta.exe",
            "wscript.exe",
            "cscript.exe",
            "python.exe",
            "pythonw.exe",
            "py.exe",
            "searchhost.exe",
            "searchapp.exe",
            "searchui.exe",
            "startmenuexperiencehost.exe",
            "taskmgr.exe",
            "regedit.exe",
            "mmc.exe",
            RUN_DIALOG,
        ],
        mydive: "mydive-app.exe",
        calculator: "calculatorapp.exe",
        // No note: a script typed key by key gets Blender's own indents on top, and there is no
        // way to paste here yet.
        // None yet: Windows does not tell the core what has the keys.
        letter_commands: &[],
        scripts: &[ScriptApp {
            name: "Blender",
            starts: "blender",
            runs: &[&["option", "p"], &["f3"]],
            note: None,
        }],
    },
    settings: Settings {
        app: "Settings",
        panes: &panes::NAMES,
        note: |_| None,
    },
    // A menu item's command is a number of the app's own: its title and shortcut decide.
    risky_commands: &[],
    main_display: "the main display, with the taskbar",
    // The clock is in the taskbar, at the bottom.
    top_strip: 0.0,
};

/// Between virtual desktops: win+ctrl+arrow, and the overview win+tab.
fn switches_desktop(keys: &[String]) -> bool {
    let has = |k: &str| keys.iter().any(|x| x == k);
    has("command") && (has("tab") || (has("ctrl") && (has("left") || has("right"))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mydive_core::action::Action;
    use mydive_core::far::{About, Question};
    use mydive_core::keys::parse_combo;
    use mydive_core::provider::json_protocol::system_prompt;

    fn p(s: &str) -> Vec<String> {
        parse_combo(s).unwrap()
    }

    #[test]
    fn a_question_from_afar_says_what_each_risky_shortcut_does() {
        for keys in WINDOWS.keys.risky {
            let combo = keys.join("+");
            let a = Action::Key { combo, repeat: 1 };
            let q = Question::new(&a, &About::default()).text;
            assert!(!q.contains("nothing risky"), "{q}");
        }
    }

    #[test]
    fn the_shortcuts_are_those_of_windows() {
        let keys = &WINDOWS.keys;
        for s in ["alt+f4", "shift+delete", "win+l"] {
            assert!(keys.is_risky(&p(s)), "{s}");
        }
        for s in ["delete", "ctrl+l", "ctrl+s", "shift+left", "cmd+q"] {
            assert!(!keys.is_risky(&p(s)), "{s}");
        }
        assert!(keys.closes(&p("ctrl+w")) && !keys.closes(&p("ctrl+c")));
        assert!(keys.opens_window(&p("ctrl+shift+s")) && keys.opens_window(&p("F12")));
        assert!(keys.switches_app(&p("alt+shift+tab")));
        assert!(switches_desktop(&p("win+ctrl+right")) && switches_desktop(&p("win+tab")));
        assert!(!switches_desktop(&p("ctrl+right")) && !switches_desktop(&p("win+left")));
    }

    #[test]
    fn the_prompt_speaks_of_windows() {
        let prompt = system_prompt(&WINDOWS, 1280, 800, true);
        for word in [
            "Mac",
            "cmd",
            "Finder",
            "Dock",
            "System Settings",
            "Spotlight",
        ] {
            assert!(!prompt.contains(word), "{word}");
        }
        assert!(prompt.contains("the user's real Windows desktop"));
        assert!(prompt.contains("panes: display, night_light, sound"));
    }

    #[test]
    fn app_names_are_lowercase_programs() {
        for app in WINDOWS.apps.terminals {
            assert!(app.ends_with(".exe") && *app == app.to_lowercase(), "{app}");
        }
    }
}
