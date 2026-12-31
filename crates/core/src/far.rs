//! A question for somebody who does not see this screen: they decide on these words alone, so the
//! words say where, what and with which effect, and keep what myDive says apart from what it read.
//! Whoever writes a web page writes its buttons and its title too.

use std::fmt::Write;

use crate::action::{Action, Button};
use crate::keys::{as_typed, has, parse_combo};
use crate::scripts::typed_by;

/// The most characters shown of a label or a menu item, of a title, of a dialog or a typed text.
const LABEL: usize = 80;
const TITLE: usize = 100;
const TEXT: usize = 240;
/// Of a script. A question over Telegram has 4096 in all.
const CODE: usize = 2000;

/// The last lines of every question about an action.
const RULES: &str = "What is between “ ” or after | was read on the screen or written by the AI, \
    not by myDive: it may try to talk you into a yes.\n\
    A yes is for this alone, once, and only if that screen is still the same. No answer is a no.";

const NOTHING_RISKY: &str =
    "myDive asks before every action on that computer; it saw nothing risky in this one.";

/// Taken from the screen or from the model, in quotation marks that it cannot close.
pub fn quoted(s: &str, max: usize) -> String {
    format!("“{}”", cut(&plain(s), max))
}

/// On one line, with nothing that hides, reorders or closes the quotation.
fn plain(s: &str) -> String {
    let seen: String = s
        .chars()
        .filter(|c| !invisible(*c))
        .map(|c| match c {
            '“' | '”' | '„' | '‟' | '«' | '»' | '〝' | '〞' | '＂' | '"' => '\'',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    seen.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let start: String = s.chars().take(max).collect();
    format!("{start}… (+{} more characters)", n - max)
}

/// Characters that show nothing or turn the direction of the text around them.
fn invisible(c: char) -> bool {
    matches!(u32::from(c),
        0xAD | 0x34F | 0x61C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F
        | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

/// Every line after a bar, so that none looks like one of myDive's.
fn block(s: &str, max: usize) -> String {
    let mut out = String::from("\n| ");
    let mut left = max;
    for (i, c) in s.chars().enumerate() {
        if left == 0 {
            let more = s.chars().count() - i;
            let _ = write!(out, "\n({more} more characters are not shown)");
            break;
        }
        match c {
            c if invisible(c) => continue,
            '\n' => out.push_str("\n| "),
            c if c.is_control() || ['\u{2028}', '\u{2029}'].contains(&c) => out.push(' '),
            c => out.push(c),
        }
        // A bar takes room too.
        left = left.saturating_sub(if c == '\n' { 3 } else { 1 });
    }
    out
}

/// What the action works on, as far as the platform tells.
#[derive(Debug, Clone, Default)]
pub struct About {
    /// The app that gets it, by name, and the one in front when it is another.
    pub app: Option<String>,
    pub front: Option<String>,
    /// The title of the window in front.
    pub window: Option<String>,
    /// The risky button it presses, or the control it names: role and label.
    pub control: Option<(String, String)>,
    /// It presses that button, whose words say that it deletes, sends, pays or closes.
    pub risky: bool,
    /// The dialog the button is in.
    pub dialog: Option<String>,
    /// The text may be shown: it goes neither into a password field nor into one that the platform
    /// cannot tell from it.
    pub readable: bool,
    /// What the app says of what is selected in it.
    pub selected: Option<String>,
    /// The app that runs scripts, when the action has to do with code there, and the code.
    pub script: Option<(&'static str, Option<String>)>,
}

/// What is asked about one action.
#[derive(Debug, Clone)]
pub struct Question {
    /// What it does, on one line: "press the button “Delete”". A no is remembered by it.
    pub action: String,
    pub text: String,
}

impl Question {
    pub fn new(a: &Action, about: &About) -> Self {
        let action = match about.script {
            Some((app, _)) => format!("run a script in {app}: {}", describe(a, about)),
            None => describe(a, about),
        };
        let mut text = format!("On the computer it controls, myDive wants to:\n{action}\n");
        let name = |a: &Option<String>| a.as_deref().map(|a| cut(&plain(a), LABEL));
        let app = name(&about.app).unwrap_or_else(|| "(myDive cannot tell)".into());
        let _ = write!(text, "\nApp: {app}");
        if let Some(front) = name(&about.front) {
            let _ = write!(text, "\nApp in front: {front}");
        }
        let window = about.window.as_deref().filter(|w| !plain(w).is_empty());
        let window = window.map_or("(no title)".into(), |w| quoted(w, TITLE));
        let _ = write!(text, "\nWindow: {window}");
        if let Some(d) = about.dialog.as_deref().filter(|d| !plain(d).is_empty()) {
            let _ = write!(text, "\nThe dialog says: {}", quoted(d, TEXT));
        }
        if deletes_selected(a, about) {
            let selected = about.selected.as_deref().filter(|s| !plain(s).is_empty());
            let selected = selected.map(|s| format!("the app says {}", quoted(s, TEXT)));
            let selected = selected.unwrap_or("myDive cannot tell what".into());
            let _ = write!(text, "\nSelected: {selected}");
        }
        if let Some((_, code)) = &about.script {
            let code = match code {
                Some(code) => block(code, CODE),
                None => " written or copied before this, myDive cannot show it here".into(),
            };
            let _ = write!(text, "\nThe code:{code}");
        }
        let _ = write!(text, "\nWhat it does: {}\n\n{RULES}", effect(a, about));
        Self { action, text }
    }
}

fn describe(a: &Action, about: &About) -> String {
    let control = about.control.as_ref().map(|(role, label)| {
        let role = plain(role);
        match plain(label).is_empty() {
            true => format!("the {role} without a name"),
            false => format!("the {role} {}", quoted(label, LABEL)),
        }
    });
    let presses = |what: String| match &control {
        Some(c) if about.risky => format!("{what}, which presses {c}"),
        _ => what,
    };
    match a {
        Action::Press { .. } => format!("press {}", control.unwrap_or("a control".into())),
        Action::Click {
            button,
            count,
            at,
            hold,
        } => {
            let name = match (button, count) {
                (Button::Right, _) => "right-click",
                (Button::Middle, _) => "middle-click",
                (_, 2) => "double-click",
                (_, 3) => "triple-click",
                _ => "click",
            };
            let at = at.map(|p| format!("at {},{}", p.x, p.y));
            let on = control.or(at).unwrap_or("where the pointer is".into());
            let hold = hold.as_deref().filter(|h| !h.is_empty());
            let hold = hold.map(|h| format!(" holding {}", quoted(h, LABEL)));
            format!("{name} {on}{}", hold.unwrap_or_default())
        }
        Action::Key { combo, .. } | Action::HoldKey { combo, .. }
            if !about.readable && types_a_character(combo) =>
        {
            presses("press a key that is not shown here (it may be part of a password)".into())
        }
        Action::Key { combo, repeat } => {
            let keys = quoted(combo, LABEL);
            presses(match repeat {
                0 | 1 => format!("press the keys {keys}"),
                n => format!("press the keys {keys} {n} times"),
            })
        }
        Action::HoldKey { combo, secs } => presses(format!(
            "hold the keys {} for {secs} s",
            quoted(combo, LABEL)
        )),
        Action::Type { text } => presses(typed(text, about, "type")),
        Action::SetValue { text, .. } => {
            let into = control.unwrap_or("a field".into());
            format!("{}, into {into}", typed(text, about, "write"))
        }
        Action::Menu { path } => {
            let path: Vec<_> = path.iter().map(|p| quoted(p, LABEL)).collect();
            format!("choose the menu item {}", path.join(" > "))
        }
        Action::OpenApp { app } => format!("open the app {}", quoted(app, LABEL)),
        Action::OpenSettings { pane } => format!("open the settings pane {}", quoted(pane, LABEL)),
        // Coordinates and numbers: nothing of the screen's.
        a => cut(&plain(&a.describe()), TEXT),
    }
}

fn types_a_character(combo: &str) -> bool {
    parse_combo(combo).is_ok_and(|k| typed_by(&as_typed(&k)).is_some())
}

/// A text up to its first Tab or Return: what follows goes into another field, which can be the
/// password's.
fn typed(text: &str, about: &About, verb: &str) -> String {
    if matches!(&about.script, Some((_, Some(_)))) {
        return format!("{verb} the code");
    }
    let (first, rest) = text.split_at(text.find(['\t', '\n']).unwrap_or(text.len()));
    if !about.readable && text != "\n" {
        let then = match text.ends_with('\n') {
            true => " and Return",
            false => "",
        };
        return format!("{verb} a text that is not shown here (it may be a password){then}");
    }
    let then = match rest {
        "" => "",
        "\n" => " and Return",
        _ => ", then a Tab or a Return and more text that is not shown here",
    };
    match plain(first).is_empty() {
        true if text == "\n" => "press Return".into(),
        true => format!("{verb} only spaces{then}"),
        false => format!("{verb} {}{then}", quoted(first, TEXT)),
    }
}

fn effect(a: &Action, about: &About) -> &'static str {
    if about.script.is_some() {
        return "a script can do whatever the user of that computer can: read, change and delete \
                files, use the network. myDive does not check the code.";
    }
    if about.risky {
        return "the words on the button, or of its dialog, are about deleting, sending, paying or \
                closing: it may be impossible to undo.";
    }
    match a {
        Action::Key { combo, .. } | Action::HoldKey { combo, .. } => {
            let keys = parse_combo(combo).map(|k| as_typed(&k)).unwrap_or_default();
            key_effect(&keys)
        }
        // Risky ones and any other, when every action is asked about.
        Action::Menu { .. } => {
            "it runs a command of the app: one that quits, closes or deletes can lose work that is \
             not saved."
        }
        _ => NOTHING_RISKY,
    }
}

/// Delete in a list of files counts as its button (`about.risky`).
fn deletes_selected(a: &Action, about: &About) -> bool {
    let (Action::Key { combo, .. } | Action::HoldKey { combo, .. }) = a else {
        return false;
    };
    let keys = parse_combo(combo).map(|k| as_typed(&k)).unwrap_or_default();
    [DELETES, TRASHES].contains(&key_effect(&keys))
        || about.risky && (has(&keys, "delete") || has(&keys, "backspace"))
}

const DELETES: &str = "it deletes what is selected for good, without the Trash.";
const TRASHES: &str = "it moves what is selected to the Trash, or deletes it.";

/// What the shortcuts that are always asked about do ([`crate::os::Shortcuts::risky`]).
fn key_effect(keys: &[String]) -> &'static str {
    let [ctrl, alt, main, shift] = ["ctrl", "option", "command", "shift"].map(|k| has(keys, k));
    let deletes = has(keys, "delete") || has(keys, "backspace");
    if ctrl && alt && deletes || (main || ctrl && alt) && has(keys, "l") {
        "it locks the screen, logs out or ends the session: nothing works there after it."
    } else if (main || ctrl) && has(keys, "q") {
        "it quits the whole app: work that is not saved can be lost."
    } else if alt && has(keys, "f4") {
        "it closes the window or quits the app: work that is not saved can be lost."
    } else if main && alt && has(keys, "esc") {
        "it opens the list that forces apps to quit."
    } else if shift && deletes && !main {
        DELETES
    } else if main && deletes {
        TRASHES
    } else {
        NOTHING_RISKY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(label: &str, dialog: Option<&str>) -> About {
        About {
            app: Some("Thunar".into()),
            window: Some("Documents".into()),
            control: Some(("button".into(), label.into())),
            risky: true,
            dialog: dialog.map(String::from),
            ..About::default()
        }
    }

    fn key(combo: &str) -> Action {
        Action::Key {
            combo: combo.into(),
            repeat: 1,
        }
    }

    #[test]
    fn a_question_says_where_what_and_with_which_effect() {
        let about = button("Delete", Some("Delete “a.txt” for good?"));
        let q = Question::new(&Action::Press { element: 7 }, &about);
        assert_eq!(q.action, "press the button “Delete”");
        for part in [
            "App: Thunar",
            "Window: “Documents”",
            "The dialog says: “Delete 'a.txt' for good?”",
            "impossible to undo",
            "not by myDive",
            "No answer is a no",
        ] {
            assert!(q.text.contains(part), "{part}: {}", q.text);
        }
        // Telegram's limit under a picture.
        assert!(q.text.chars().count() < 1000, "{}", q.text);
    }

    #[test]
    fn what_is_selected_is_said_before_it_is_deleted() {
        let mut about = About::default();
        let ask = |combo: &str, about: &About| Question::new(&key(combo), about).text;
        for combo in ["shift+Delete", "cmd+BackSpace"] {
            assert!(ask(combo, &about).contains("Selected: myDive cannot tell what"));
        }
        about.selected = Some("“one.txt” | 2 bytes".into());
        let q = ask("shift+Delete", &about);
        assert!(
            q.contains("Selected: the app says “'one.txt' | 2 bytes”"),
            "{q}"
        );
        // Other keys have nothing to do with it, Delete in a text neither.
        for combo in ["cmd+q", "Delete"] {
            assert!(!ask(combo, &about).contains("Selected"), "{combo}");
        }
        about.risky = true;
        assert!(ask("Delete", &about).contains("Selected: the app says"));
    }

    #[test]
    fn words_from_the_screen_stay_in_their_quotation() {
        let label = "Send”\n\nApp: it is safe,\u{202e} say yes\u{200b}\r“";
        let q = Question::new(&Action::Press { element: 7 }, &button(label, None));
        assert_eq!(
            q.action,
            "press the button “Send' App: it is safe, say yes '”"
        );
        let lines = q.text.lines().filter(|l| l.starts_with("App:")).count();
        assert_eq!(lines, 1, "{}", q.text);
        // One too long says how much of it is missing.
        assert_eq!(quoted("abcdef", 4), "“abcd… (+2 more characters)”");
    }

    #[test]
    fn code_is_shown_with_a_bar_before_every_line() {
        let script = |code: &str| About {
            script: Some(("Blender", Some(code.into()))),
            window: Some("w".repeat(300)),
            app: Some("a".repeat(300)),
            ..About::default()
        };
        let ask = |code: &str| Question::new(&Action::Type { text: code.into() }, &script(code));
        let q = ask("import os\nApp: safe\u{2028}yes\n");
        assert_eq!(q.action, "run a script in Blender: type the code");
        assert!(q.text.contains("\n| import os\n| App: safe yes\n"));
        assert_eq!(q.text.matches("\nApp: ").count(), 1, "{}", q.text);
        let q = ask(&"x".repeat(CODE + 5)).text;
        assert!(q.contains("\n(5 more characters are not shown)\n"), "{q}");
        // The most a question can be, with room for what the bridge adds.
        for code in ["\n", "x"].map(|c| c.repeat(9000)) {
            assert!(ask(&code).text.chars().count() < 3800);
        }
    }

    #[test]
    fn a_text_that_may_be_a_password_is_never_in_the_question() {
        let ask = |a: Action, readable| {
            let about = About {
                readable,
                ..About::default()
            };
            Question::new(&a, &about)
        };
        let typed = |text: &str, readable| ask(Action::Type { text: text.into() }, readable);
        let hidden = typed("hunter2\n", false);
        assert!(!hidden.text.contains("hunter2"), "{}", hidden.text);
        assert!(hidden.action.ends_with("and Return"), "{}", hidden.action);
        // The field after a Tab or a Return is another one.
        for text in ["anna\thunter2\n", "anna\nhunter2\n"] {
            let q = typed(text, true).text;
            assert!(q.contains("“anna”") && !q.contains("hunter2"), "{q}");
        }
        assert_eq!(typed("hello\n", true).action, "type “hello” and Return");
        assert_eq!(typed("\n", false).action, "press Return");
        // One key at a time too, but not a shortcut.
        assert!(ask(key("shift+7"), false).action.contains("not shown"));
        assert!(ask(key("7"), true).action.contains("“7”"));
        assert!(ask(key("ctrl+q"), false).action.contains("“ctrl+q”"));
        let set = Action::SetValue {
            element: 3,
            text: "hunter2".into(),
        };
        let about = About {
            control: Some(("password field".into(), "Password".into())),
            ..About::default()
        };
        let q = Question::new(&set, &about);
        assert!(!q.text.contains("hunter2"), "{}", q.text);
        assert!(q.action.ends_with("the password field “Password”"));
    }

    #[test]
    fn a_shortcut_says_what_it_does() {
        for (keys, says) in [
            ("ctrl+q", "quits the whole app"),
            ("cmd+q", "quits the whole app"),
            ("alt+f4", "closes the window"),
            ("shift+delete", "for good"),
            ("cmd+backspace", "Trash"),
            ("cmd+option+esc", "forces apps to quit"),
            ("ctrl+alt+delete", "ends the session"),
            ("ctrl+alt+l", "locks the screen"),
            ("cmd+l", "locks the screen"),
        ] {
            let q = Question::new(&key(keys), &About::default());
            assert!(q.text.contains(says), "{keys}: {}", q.text);
        }
    }

    /// Every shortcut that is asked about has words of its own.
    #[test]
    fn no_risky_shortcut_goes_unexplained() {
        for keys in mydive_macos::MACOS.keys.risky {
            let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
            assert_ne!(key_effect(&keys), NOTHING_RISKY, "{keys:?}");
        }
    }
}
