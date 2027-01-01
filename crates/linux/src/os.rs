//! Linux as the core sees it ([`Os`]): data only, so it builds on every system.

use mydive_core::os::{Apps, Os, Settings, Shortcuts, Words};
use mydive_core::scripts::ScriptApp;

/// The name given to a program that runs what is typed into it and is in no list here: its
/// `.desktop` file says it is a terminal, or that it runs in one.
pub const TERMINAL: &str = "terminal.desktop";
/// The name given to myDive's own question to the user.
pub const MYDIVE: &str = "mydive-app.desktop";

pub static LINUX: Os = Os {
    name: "Linux",
    words: Words {
        basics: "\
- This is Linux: shortcuts use ctrl (e.g. ctrl+c / ctrl+v, ctrl+s), alt+tab switches window.
- To open or switch to an app, use open_app with its name (Firefox, Chromium, a file manager, a \
text editor...). Do not use a run dialog or the desktop's app launcher.",
        new_document: "ctrl+n",
        date_fields: "\
- Date and time fields are often split into parts (day, month, year, hour, minute) in the order \
the field shows: click one part, type its number, then move to the next part with the right \
arrow or a click.",
        shortcut_example: "ctrl+l in a browser or a file manager to type an address",
        key_examples: r#""Return" | "ctrl+s" | "alt+tab" | "Escape" | "Tab""#,
        closing_keys: "ctrl+q, ctrl+w and alt+f4",
        keyboard: "a PC keyboard (Ctrl, Alt, Enter)",
        launcher: "panel or the desktop's menu",
        other_window: "open_app its app, then alt+tab if another window comes up",
        stop_keys: "Ctrl+C in the terminal that runs myDive",
    },
    keys: Shortcuts {
        main: "ctrl",
        risky: &[
            &["option", "f4"],
            &["ctrl", "q"],
            // Deletes for good in the file managers; plain Delete, which every text field uses, is
            // not asked about.
            &["shift", "delete"],
            // Lock, log out, end the X server.
            &["command", "l"],
            &["ctrl", "option", "l"],
            &["ctrl", "option", "delete"],
            &["ctrl", "option", "backspace"],
        ],
        opens_window: &[
            &["ctrl", "o"],
            &["ctrl", "s"],
            &["ctrl", "n"],
            &["ctrl", "w"],
            &["ctrl", "p"],
            &["ctrl", "q"],
            &["option", "f4"],
        ],
        closes: &[&["option", "f4"], &["ctrl", "q"], &["ctrl", "w"]],
        switch_app: ["option", "tab"],
        switches_desktop,
    },
    apps: Apps {
        extension: ".desktop",
        terminals: &TERMINALS,
        mydive: MYDIVE,
        calculator: "org.gnome.calculator.desktop",
        // None known here. Such an app would also have to say when a text field has the keys.
        letter_commands: &[],
        // From a distribution, a snap or its own site; from Flathub.
        scripts: &[blender("blender"), blender("org.blender.")],
    },
    settings: Settings {
        // As many as there are desktops, none of them everywhere.
        app: "Settings",
        panes: &[],
        note: |_| None,
    },
    // AT-SPI says what an item is called, not the command behind it.
    risky_commands: &[],
    main_display: "the main display",
    // A panel with a clock can be on any side.
    top_strip: 0.0,
};

/// No note, as on Windows: a script typed key by key gets Blender's own indents on top, and there is
/// no way to paste one here yet.
const fn blender(starts: &'static str) -> ScriptApp {
    ScriptApp {
        name: "Blender",
        starts,
        runs: &[&["option", "p"], &["f3"]],
        note: None,
    }
}

/// Programs that run what is typed into them or what is opened with them: terminals, shells,
/// script hosts, and the launchers that take a command line. A deny list, so it cannot be
/// complete: an app whose `.desktop` file has the category TerminalEmulator, or runs in a
/// terminal, counts as one too ([`TERMINAL`]).
pub const TERMINALS: [&str; 65] = [
    TERMINAL,
    "x-terminal-emulator",
    "xterm",
    "uxterm",
    "lxterm",
    "gnome-terminal",
    "gnome-terminal-server",
    "kgx",
    "ptyxis",
    "konsole",
    "yakuake",
    "xfce4-terminal",
    "mate-terminal",
    "lxterminal",
    "qterminal",
    "deepin-terminal",
    "terminator",
    "tilix",
    "guake",
    "tilda",
    "terminology",
    "sakura",
    "roxterm",
    "alacritty",
    "kitty",
    "ghostty",
    "wezterm",
    "wezterm-gui",
    "foot",
    "st",
    "stterm",
    "urxvt",
    "rxvt",
    "mlterm",
    "cool-retro-term",
    "contour",
    "rio",
    "hyper",
    "tabby",
    "warp",
    "warp-terminal",
    // Launchers that run a command line.
    "rofi",
    "dmenu",
    "gmrun",
    "xfce4-appfinder",
    "xfrun4",
    "lxqt-runner",
    "krunner",
    "ulauncher",
    "albert",
    "kupfer",
    "synapse",
    // Shells and script hosts.
    "sh",
    "dash",
    "bash",
    "zsh",
    "fish",
    "ksh",
    "python",
    "python3",
    "perl",
    "ruby",
    "node",
    "idle",
    "tmux",
];

/// Between virtual desktops: ctrl+alt+arrow, super+page up and down.
fn switches_desktop(keys: &[String]) -> bool {
    let has = |k: &str| keys.iter().any(|x| x == k);
    let arrow = ["left", "right", "up", "down"].iter().any(|k| has(k));
    has("ctrl") && has("option") && arrow || has("command") && (has("pageup") || has("pagedown"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mydive_core::action::Action;
    use mydive_core::far::{About, Question};
    use mydive_core::keys::parse_combo;
    use mydive_core::provider::json_protocol::system_prompt;
    use mydive_core::scripts::script_app;

    fn p(s: &str) -> Vec<String> {
        parse_combo(s).unwrap()
    }

    #[test]
    fn the_shortcuts_are_those_of_linux() {
        let keys = &LINUX.keys;
        for s in [
            "alt+f4",
            "ctrl+q",
            "ctrl+shift+q",
            "shift+delete",
            "super+l",
        ] {
            assert!(keys.is_risky(&p(s)), "{s}");
        }
        for s in ["delete", "ctrl+l", "ctrl+s", "alt+l", "shift+left", "cmd+q"] {
            assert!(!keys.is_risky(&p(s)), "{s}");
        }
        assert!(keys.closes(&p("ctrl+w")) && !keys.closes(&p("ctrl+c")));
        assert!(keys.opens_window(&p("ctrl+shift+s")));
        assert!(keys.switches_app(&p("alt+shift+tab")));
        assert!(switches_desktop(&p("ctrl+alt+right")) && switches_desktop(&p("super+Page_Down")));
        assert!(!switches_desktop(&p("ctrl+right")) && !switches_desktop(&p("alt+left")));
    }

    #[test]
    fn the_prompt_speaks_of_linux() {
        let prompt = system_prompt(&LINUX, 1280, 800, true);
        for word in [
            "Mac",
            "cmd",
            "Finder",
            "Dock",
            "Spotlight",
            "open_settings",
            "Windows",
        ] {
            assert!(!prompt.contains(word), "{word}");
        }
        assert!(prompt.contains("the user's real Linux desktop"));
    }

    #[test]
    fn blender_is_known_wherever_it_comes_from() {
        let known = |app: &str| script_app(LINUX.apps.scripts, app).map(|a| a.name);
        for app in [
            "/usr/share/applications/blender.desktop",
            "/var/lib/snapd/desktop/applications/blender_blender.desktop",
            "/var/lib/flatpak/exports/share/applications/org.blender.Blender.desktop",
            "/opt/blender-5.3.0-linux-x64/blender",
        ] {
            assert_eq!(known(app), Some("Blender"), "{app}");
        }
        assert_eq!(
            known("/usr/share/applications/org.xfce.mousepad.desktop"),
            None
        );
    }

    #[test]
    fn a_question_from_afar_says_what_each_risky_shortcut_does() {
        for keys in LINUX.keys.risky {
            let combo = keys.join("+");
            let a = Action::Key { combo, repeat: 1 };
            let q = Question::new(&a, &About::default()).text;
            assert!(
                !q.contains("nothing risky") && !q.starts_with("Press"),
                "{q}"
            );
        }
    }

    #[test]
    fn program_names_are_lowercase_and_have_no_folder() {
        for app in LINUX.apps.terminals {
            assert!(!app.contains('/') && *app == app.to_lowercase(), "{app}");
        }
    }
}
