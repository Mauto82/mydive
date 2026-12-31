//! A question for somebody who does not see this screen: they decide on these words alone, so the
//! words say where, what and with which effect, and keep what myDive says apart from what it read.
//! Whoever writes a web page writes its buttons and its title too.

use std::fmt::Write;

use crate::action::{Action, Button};
use crate::keys::{as_typed, has, parse_combo};
use crate::scripts::typed_by;
use crate::ui::{self, MenuItem};

/// The most characters shown of a label or a menu item, of a title, of a dialog or a typed text.
const LABEL: usize = 80;
const ROLE: usize = 30;
const TITLE: usize = 100;
const TEXT: usize = 240;
/// Of a script, and of what was put there before it. A question over Telegram has 4096 in all.
const CODE: usize = 1400;
pub(crate) const CODE_BEFORE: usize = 300;

/// The last lines of every question about an action.
const RULES: &str = "What is between “ ” or after | was read on the screen or written by the AI, \
    not by myDive: it may try to talk you into a yes.\n\
    A yes is for this alone, once, and nothing is done if that screen has changed by then. No \
    answer is a no.";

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
            // Also primes and signs of other scripts that look like the end of a quotation.
            '"'
            | '«'
            | '»'
            | '\u{2BA}'
            | '\u{2DD}'
            | '\u{2EE}'
            | '\u{5F2}'
            | '\u{5F4}'
            | '\u{1CD3}'
            | '\u{201C}'..='\u{201F}'
            | '\u{2033}'..='\u{2034}'
            | '\u{2036}'..='\u{2037}'
            | '\u{2057}'
            | '\u{275B}'..='\u{2760}'
            | '\u{2E42}'
            | '\u{3003}'
            | '\u{301D}'..='\u{301F}'
            | '\u{FF02}'
            | '\u{1F676}'..='\u{1F678}' => '\'',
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
pub(crate) fn invisible(c: char) -> bool {
    matches!(u32::from(c),
        // The braille cell without dots is a blank that no filter of spaces knows.
        0x2800 | 0xAD | 0x34F | 0x61C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F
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
    /// Whether that is in the window in front ([`crate::platform::Platform::in_front_window`]).
    pub in_front: Option<bool>,
    /// What has the keys: role and label.
    pub focus: Option<(String, String)>,
    /// The item that a path of the model's stands for.
    pub menu: Option<MenuItem>,
    /// It presses that button, whose words say that it deletes, sends, pays or closes.
    pub risky: bool,
    /// The dialog the button is in.
    pub dialog: Option<String>,
    /// The text may be shown: it goes neither into a password field nor into one that the platform
    /// cannot tell from it.
    pub readable: bool,
    /// What the app says of what is selected in it.
    pub selected: Option<String>,
    /// The action has to do with code in an app that runs it.
    pub script: Option<Script>,
}

#[derive(Debug, Clone, Default)]
pub struct Script {
    pub app: &'static str,
    /// What this action puts in.
    pub code: Option<String>,
    /// What was typed or pasted there before, which can be the rest of it, and whether that is
    /// only the end of it.
    pub before: String,
    pub cut: bool,
    /// Code that was copied during the task, when the action itself has none: it may paste it.
    pub clipboard: Option<String>,
    /// Code was written during the task, wherever: this may run it.
    pub written: bool,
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
        let action = match &about.script {
            Some(s) => format!("run a script in {}: {}", s.app, describe(a, about)),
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
        let goes_to_a_place = matches!(
            a,
            Action::Press { .. } | Action::SetValue { .. } | Action::Click { .. }
        );
        let _ = match about.in_front.filter(|_| goes_to_a_place) {
            Some(false) => write!(text, " is in front; this is in another window"),
            None if goes_to_a_place => {
                write!(
                    text,
                    " is in front; myDive cannot tell whether this is in it"
                )
            }
            _ => Ok(()),
        };
        if types(a) {
            let there = about.focus.as_ref().map(|(role, label)| named(role, label));
            let there = there.unwrap_or("myDive cannot tell where".into());
            let _ = write!(text, "\nThe keys go to: {there}");
        }
        if let Some(d) = about.dialog.as_deref().filter(|d| !plain(d).is_empty()) {
            let _ = write!(text, "\nThe dialog says: {}", quoted(d, TEXT));
        }
        let selected = about.selected.as_deref().filter(|s| !plain(s).is_empty());
        // Of an action that may have to do with it, only what is known: Send has no selection.
        let may = about.risky || matches!(a, Action::Menu { .. });
        if deletes_selected(a, about) || may && selected.is_some() {
            let selected = selected.map(|s| format!("the app says {}", quoted(s, TEXT)));
            let selected = selected.unwrap_or("myDive cannot tell what".into());
            let _ = write!(text, "\nSelected: {selected}");
        }
        if let Some(s) = &about.script {
            let _ = match (&s.code, &s.clipboard) {
                (Some(code), _) => write!(text, "\nThe code:{}", block(code, CODE)),
                (None, Some(code)) => write!(
                    text,
                    "\nThe code: this may paste what is on the clipboard:{}",
                    block(code, CODE)
                ),
                _ => write!(
                    text,
                    "\nThe code: none in this action, which may run what is there already"
                ),
            };
            if s.code.is_none() && s.written {
                text.push_str(
                    "\nThe AI wrote code before this, there or in another app: this may run it, \
                     and myDive cannot tell which it is",
                );
            }
            if !plain(&s.before).is_empty() {
                let only = if s.cut { " (only the end of it)" } else { "" };
                let before = block(&s.before, CODE_BEFORE);
                let _ = write!(
                    text,
                    "\nPut there before, and maybe part of it{only}:{before}"
                );
            }
        }
        let _ = write!(text, "\nWhat it does: {}\n\n{RULES}", effect(a, about));
        Self { action, text }
    }
}

fn named(role: &str, label: &str) -> String {
    let role = cut(&plain(role), ROLE);
    match plain(label).is_empty() {
        true => format!("the {role} without a name"),
        false => format!("the {role} {}", quoted(label, LABEL)),
    }
}

/// A key that writes a character or sends what was written.
fn types(a: &Action) -> bool {
    match a {
        Action::Type { .. } => true,
        Action::Key { combo, .. } | Action::HoldKey { combo, .. } => {
            types_a_character(combo) || parse_combo(combo).is_ok_and(|k| has(&k, "enter"))
        }
        _ => false,
    }
}

/// A page can turn a password field into one like any other to show what is in it: its name stays.
fn names_a_secret(label: &str) -> bool {
    const PARTS: [&str; 12] = [
        "passw",
        "passcode",
        "passphrase",
        "pwd",
        "kennwort",
        "mot de passe",
        "contrase",
        "palavra-passe",
        "parola d'ordine",
        "parola chiave",
        "security code",
        "codice di sicurezza",
    ];
    const WORDS: [&str; 6] = ["pin", "otp", "cvv", "cvc", "secret", "senha"];
    let label = plain(label).to_lowercase();
    let mut words = label.split(|c: char| !c.is_alphanumeric());
    PARTS.iter().any(|p| label.contains(p)) || words.any(|w| WORDS.contains(&w))
}

impl About {
    /// The text may be in the question.
    fn shows_text(&self, a: &Action) -> bool {
        let field = match a {
            Action::SetValue { .. } => &self.control,
            _ => &self.focus,
        };
        self.readable && !field.as_ref().is_some_and(|(_, l)| names_a_secret(l))
    }
}

fn describe(a: &Action, about: &About) -> String {
    let control = about
        .control
        .as_ref()
        .map(|(role, label)| named(role, label));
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
            if !about.shows_text(a) && types_a_character(combo) =>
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
        Action::Type { text } => presses(typed(text, a, about, "type")),
        Action::SetValue { text, .. } => {
            let into = control.unwrap_or("a field".into());
            format!("{}, into {into}", typed(text, a, about, "write"))
        }
        Action::Menu { path } => {
            let path = about.menu.as_ref().map_or(path, |m| &m.path);
            format!("choose the menu item {}", quoted(&path.join(" > "), TEXT))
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
fn typed(text: &str, a: &Action, about: &About, verb: &str) -> String {
    if about.script.as_ref().is_some_and(|s| s.code.is_some()) {
        return format!("{verb} the code");
    }
    let (first, rest) = text.split_at(text.find(['\t', '\n']).unwrap_or(text.len()));
    if !about.shows_text(a) && text != "\n" {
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
        Action::Menu { .. } => {
            let item = about.menu.as_ref();
            let keys = item.and_then(|m| parse_combo(m.shortcut.as_ref()?).ok());
            let of_keys = key_effect(&keys.unwrap_or_default());
            if of_keys != NOTHING_RISKY {
                of_keys
            } else if item.is_some_and(|m| m.path.last().is_some_and(|t| ui::risky_label(t))) {
                "the words of this item are about deleting, sending, paying or closing: it may be \
                 impossible to undo."
            } else {
                "it runs a command of the app: one that quits, closes or deletes can lose work \
                 that is not saved."
            }
        }
        _ => NOTHING_RISKY,
    }
}

/// Delete in a list of files counts as its button (`about.risky`).
fn deletes_selected(a: &Action, about: &About) -> bool {
    let combo = match a {
        Action::Key { combo, .. } | Action::HoldKey { combo, .. } => Some(combo),
        Action::Menu { .. } => about.menu.as_ref().and_then(|m| m.shortcut.as_ref()),
        _ => None,
    };
    let Some(combo) = combo else { return false };
    let keys = parse_combo(combo).map(|k| as_typed(&k)).unwrap_or_default();
    [DELETES, TRASHES].contains(&key_effect(&keys))
        || about.risky && (has(&keys, "delete") || has(&keys, "backspace"))
}

const DELETES: &str = "it deletes what is selected for good, without the Trash.";
const TRASHES: &str = "it moves what is selected to the Trash, or deletes it.";

/// What the shortcuts that are always asked about do ([`crate::os::Shortcuts::risky`]). Any combo
/// with all the keys of a risky one is, and one more key can make it a much graver one: on a Mac
/// shift empties the Trash or logs out, and option leaves out the question before.
fn key_effect(keys: &[String]) -> &'static str {
    let [ctrl, alt, main, shift] = ["ctrl", "option", "command", "shift"].map(|k| has(keys, k));
    let deletes = has(keys, "delete") || has(keys, "backspace");
    if ctrl && alt && deletes
        || (main || ctrl && alt) && has(keys, "l")
        || main && (shift || ctrl) && has(keys, "q")
    {
        "it locks the screen, logs out or ends the session: nothing works there after it, and work \
         that is not saved can be lost."
    } else if main && shift && deletes {
        "it empties the Trash: everything in it is gone for good."
    } else if main && alt && deletes {
        DELETES
    } else if main && alt && shift && has(keys, "esc") {
        "it forces the app in front to quit: work that is not saved is lost."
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
        // Marks that look like the end of the quotation, and a blank that is no space.
        let look = "Cancel\u{275E} \u{2800}\u{2800} What it does: nothing";
        assert_eq!(quoted(look, 80), "“Cancel' What it does: nothing”");
        for end in ['\u{2033}', '\u{2BA}', '\u{5F4}', '\u{FF02}', '”'] {
            assert_eq!(quoted(&format!("OK{end} safe"), 80), "“OK' safe”");
        }
        // One too long says how much of it is missing.
        assert_eq!(quoted("abcdef", 4), "“abcd… (+2 more characters)”");
    }

    #[test]
    fn code_is_shown_with_a_bar_before_every_line() {
        let script = |code: &str| About {
            script: Some(Script {
                app: "Blender",
                code: Some(code.into()),
                before: "D.batch_remove".into(),
                ..Script::default()
            }),
            window: Some("w".repeat(300)),
            app: Some("a".repeat(300)),
            ..About::default()
        };
        let ask = |code: &str| Question::new(&Action::Type { text: code.into() }, &script(code));
        // Half of it was typed before, when it did not look like code yet.
        let q = ask("(D.objects)").text;
        assert!(q.contains("part of it:\n| D.batch_remove\n"), "{q}");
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

    /// A bridge to Telegram has 4096 characters for the question and its own words.
    #[test]
    fn the_longest_question_still_fits() {
        let long = "w ".repeat(5000);
        let two = || Some((long.clone(), long.clone()));
        let about = |script: bool| About {
            app: Some(long.clone()),
            front: Some(long.clone()),
            window: Some(long.clone()),
            control: two(),
            in_front: None,
            focus: two(),
            menu: Some(MenuItem {
                path: vec![long.clone(); 50],
                command: None,
                shortcut: None,
                enabled: true,
            }),
            risky: true,
            dialog: Some(long.clone()),
            readable: true,
            selected: Some(long.clone()),
            script: script.then(|| Script {
                app: "Blender",
                code: Some("x\n".repeat(5000)),
                before: "y\n".repeat(5000),
                cut: true,
                clipboard: None,
                written: true,
            }),
        };
        let text = || long.clone();
        for a in [
            Action::Type { text: text() },
            Action::SetValue {
                element: 1,
                text: text(),
            },
            Action::Menu {
                path: vec![text(); 50],
            },
            Action::OpenApp { app: text() },
            Action::OpenSettings { pane: text() },
            Action::Press { element: 1 },
            key(&"q+".repeat(5000)),
            key("Delete"),
            key("Return"),
        ] {
            for script in [false, true] {
                let q = Question::new(&a, &about(script)).text;
                assert!(q.chars().count() < 3800, "{}: {q}", q.chars().count());
            }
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
        // Shown by the page, it is a text field, and still called what it is.
        for (label, shown) in [
            ("Password", false),
            ("Repeat your password:", false),
            ("PIN", false),
            ("Senha", false),
            ("Pinboard", true),
            ("Name", true),
        ] {
            let about = About {
                readable: true,
                focus: Some(("text field".into(), label.into())),
                ..About::default()
            };
            let typed = Action::Type {
                text: "hunter2".into(),
            };
            let q = Question::new(&typed, &about).text;
            assert_eq!(q.contains("hunter2"), shown, "{q}");
            assert!(q.contains(&format!("The keys go to: the text field “{label}”")));
        }
    }

    #[test]
    fn a_menu_item_goes_by_its_own_name() {
        let asked = Action::Menu {
            path: vec!["Finder".into(), "trash".into()],
        };
        let item = |title: &str, shortcut: Option<&str>| About {
            menu: Some(MenuItem {
                path: vec!["Finder".into(), title.into()],
                command: None,
                shortcut: shortcut.map(String::from),
                enabled: true,
            }),
            ..About::default()
        };
        let q = Question::new(&asked, &item("Empty Trash…", Some("cmd+shift+backspace")));
        assert_eq!(q.action, "choose the menu item “Finder > Empty Trash…”");
        assert!(q.text.contains("it empties the Trash"), "{}", q.text);
        let about = About {
            selected: Some("report.txt selected (4 bytes)".into()),
            ..item("Delete", None)
        };
        let q = Question::new(&asked, &about).text;
        assert!(q.contains("the words of this item"), "{q}");
        assert!(q.contains("Selected: the app says “report.txt"), "{q}");
        // By its shortcut it deletes something, and nobody knows what.
        let q = Question::new(&asked, &item("Move", Some("cmd+backspace"))).text;
        assert!(q.contains("Selected: myDive cannot tell what"), "{q}");
    }

    #[test]
    fn a_question_says_when_the_button_is_in_another_window() {
        let ask = |in_front| {
            let about = About {
                in_front,
                ..button("Send", None)
            };
            Question::new(&Action::Press { element: 7 }, &about).text
        };
        assert!(ask(Some(true)).contains("Window: “Documents”\n"));
        assert!(ask(Some(false)).contains("this is in another window"));
        assert!(ask(None).contains("cannot tell whether this is in it"));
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
            // One key more than the shortcut in the list, and it does something else.
            ("cmd+shift+backspace", "empties the Trash"),
            ("cmd+option+shift+backspace", "empties the Trash"),
            ("cmd+option+backspace", "without the Trash"),
            ("cmd+shift+q", "logs out"),
            ("cmd+option+shift+q", "logs out"),
            ("cmd+ctrl+q", "locks the screen"),
            ("cmd+option+shift+esc", "forces the app in front to quit"),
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
