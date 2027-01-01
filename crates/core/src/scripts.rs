//! Apps that run code from inside (Blender), and what counts as putting code into one: the
//! executor asks the user once per task before that (see [`crate::Executor`]).

use crate::keys::has;
use crate::platform::bundle_name;

/// Longest script one type action may carry: those that drew a cat in Blender had 5,650 to 7,592
/// characters (experiments section 77).
pub const MAX_SCRIPT_CHARS: usize = 20_000;

/// An app that runs code from inside.
#[derive(Debug, PartialEq)]
pub struct ScriptApp {
    /// Its name, as the user reads it.
    pub name: &'static str,
    /// How its bundle name starts, lowercase: Blender is also "Blender 5.3.app".
    pub starts: &'static str,
    /// Shortcuts that run the script in front.
    pub runs: &'static [&'static [&'static str]],
    /// How to work with scripts there: told once per run, with the first action that ends with
    /// the app in front, so that every other task keeps the prompt it was measured with.
    pub note: Option<&'static str>,
}

/// The app at this path, if it is one of these.
pub fn script_app(apps: &'static [ScriptApp], path: &str) -> Option<&'static ScriptApp> {
    let name = bundle_name(path);
    apps.iter().find(|a| name.starts_with(a.starts))
}

/// Words that make code out of a line with no signs in it. "for a.b in c,:pass" and a plus sign can
/// call a function in Python, so brackets and quotes alone do not tell.
const CODE_WORDS: [&str; 24] = [
    "import", "from", "exec", "eval", "open", "compile", "getattr", "setattr", "globals", "lambda",
    "def", "class", "for", "while", "with", "del", "try", "raise", "return", "global", "bpy", "os",
    "sys", "script",
];

/// Whether a text looks like code: a sign that names, numbers and paths do not have, or one of
/// CODE_WORDS. It recognises code, it does not prove that a text is harmless.
pub fn is_code(text: &str) -> bool {
    let text = text.trim().to_lowercase();
    text.contains("__")
        || text.chars().any(|c| !is_plain(c))
        || text
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| CODE_WORDS.contains(&w))
}

fn is_plain(c: char) -> bool {
    c.is_alphanumeric() || " .,-_+*/:~%\\".contains(c)
}

/// What the keys of a combo type, as far as it can be told: one letter, digit or sign.
pub fn typed_by(keys: &[String]) -> Option<&str> {
    match keys {
        [k] => match k.as_str() {
            "space" => Some(" "),
            k if k.chars().count() == 1 => Some(k),
            _ => None,
        },
        [m, k] if m == "shift" && k.chars().count() == 1 => Some(k),
        _ => None,
    }
}

/// Keys that put the clipboard in.
pub fn pastes(keys: &[String]) -> bool {
    has(keys, "v") && (has(keys, "command") || has(keys, "ctrl"))
}

/// A key that types a character found in code and not in names or numbers. With shift, digits and
/// signs type one on some layout: a bracket is shift+9 or shift+8.
pub fn types_code(keys: &[String]) -> bool {
    if has(keys, "command") || has(keys, "ctrl") {
        return false;
    }
    let shifted = has(keys, "shift") || has(keys, "option");
    keys.iter().any(|k| {
        let mut chars = k.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => !is_plain(c) || shifted && !c.is_alphabetic(),
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::parse_combo;

    #[test]
    fn code_is_told_from_names_numbers_and_paths() {
        for s in [
            "import bpy",
            "from os import path",
            "exec",
            "bpy.ops.mesh.primitive_cube_add()",
            "x = 1",
            "for i in range(3):\n    pass",
            "a\nb",
            "@x",
            "'a'",
            // Runs code with no bracket, quote or equals sign.
            "for exit.a in exec,:pass",
            "exit.__class__",
        ] {
            assert!(is_code(s), "{s}");
        }
        for s in [
            "",
            "-0.3",
            "1/2*3.5",
            "Orange cat",
            "gatto-2.blend",
            "/Users/a/Desktop/cat_1.blend",
            "C:\\Users\\a\\cat.blend",
            "0.5\n",
            "important",
        ] {
            assert!(!is_code(s), "{s}");
        }
    }

    #[test]
    fn keys_that_paste_or_type_code() {
        let k = |s: &str| parse_combo(s).unwrap();
        for s in ["cmd+v", "ctrl+v", "cmd+shift+v"] {
            assert!(pastes(&k(s)), "{s}");
        }
        for s in ["v", "shift+v", "cmd+c"] {
            assert!(!pastes(&k(s)), "{s}");
        }
        for s in ["shift+9", "shift+8", "=", "[", "'"] {
            assert!(types_code(&k(s)), "{s}");
        }
        for s in [
            "g", "x", "shift+a", "9", "numpad_1", "return", "cmd+=", "tab", "-",
        ] {
            assert!(!types_code(&k(s)), "{s}");
        }
    }

    #[test]
    fn an_app_is_known_whatever_its_version() {
        static APPS: &[ScriptApp] = &[ScriptApp {
            name: "Blender",
            starts: "blender",
            runs: &[],
            note: None,
        }];
        for p in [
            "/Applications/Blender.app",
            "/Applications/Blender 5.3.app/",
            "blender.exe",
        ] {
            assert!(script_app(APPS, p).is_some(), "{p}");
        }
        assert!(script_app(APPS, "/Applications/TextEdit.app").is_none());
    }
}
