//! Key combos as models write them ("cmd+shift+s", "Return", "ctrl+a") normalized to one set of
//! names. Platforms map these names to their own key codes.

use anyhow::{Result, bail};

/// Canonical names: modifiers `command shift option ctrl fn`, special keys `enter esc tab space
/// backspace delete up down left right home end pageup pagedown capslock f1..f20`, the numeric
/// keypad's ([`KEYPAD`]), and single characters (lowercase). `delete` is the one that deletes
/// forward; a Mac calls backspace delete, and its platform takes care of that where it matters.
pub const MODIFIERS: [&str; 5] = ["command", "shift", "option", "ctrl", "fn"];

/// The numeric keypad's own keys and what each types: Blender's views are on them, not on the
/// digits above the letters. Its Enter is `enter`, so whoever looks out for Return sees it.
pub const KEYPAD: [(&str, &str); 15] = [
    ("numpad0", "0"),
    ("numpad1", "1"),
    ("numpad2", "2"),
    ("numpad3", "3"),
    ("numpad4", "4"),
    ("numpad5", "5"),
    ("numpad6", "6"),
    ("numpad7", "7"),
    ("numpad8", "8"),
    ("numpad9", "9"),
    ("numpad_decimal", "."),
    ("numpad_add", "+"),
    ("numpad_subtract", "-"),
    ("numpad_multiply", "*"),
    ("numpad_divide", "/"),
];

/// "numpad_1", "numpad1", "KP_1", "num1": models write all of them.
fn keypad(low: &str) -> Option<&'static str> {
    let key = ["numpad", "kp", "num"]
        .iter()
        .find_map(|p| low.strip_prefix(p))?;
    let types = match key.strip_prefix('_').unwrap_or(key) {
        "enter" | "return" => return Some("enter"),
        "equal" | "equals" => return Some("="),
        "decimal" | "period" | "dot" => ".",
        "add" | "plus" => "+",
        "subtract" | "minus" => "-",
        "multiply" | "asterisk" => "*",
        "divide" | "slash" => "/",
        k => k,
    };
    KEYPAD.iter().find(|(_, c)| *c == types).map(|(n, _)| *n)
}

/// The same keys with the keypad's as the characters they type: for a dialog or a menu, keypad 1
/// is 1.
pub fn as_typed(keys: &[String]) -> Vec<String> {
    keys.iter()
        .map(|k| {
            let typed = KEYPAD.iter().find(|(n, _)| n == k);
            typed.map_or_else(|| k.clone(), |(_, c)| c.to_string())
        })
        .collect()
}

fn alias(low: &str) -> Option<&'static str> {
    Some(match low {
        "return" | "enter" => "enter",
        "escape" | "esc" => "esc",
        "backspace" => "backspace",
        "delete" | "del" => "delete",
        "tab" => "tab",
        "space" | "spacebar" => "space",
        "up" => "up",
        "down" => "down",
        "left" => "left",
        "right" => "right",
        "home" => "home",
        "end" => "end",
        "page_up" | "pageup" | "prior" => "pageup",
        "page_down" | "pagedown" | "next" => "pagedown",
        "super" | "cmd" | "command" | "meta" | "win" => "command",
        "ctrl" | "control" => "ctrl",
        "alt" | "option" | "opt" => "option",
        "shift" => "shift",
        "fn" => "fn",
        "capslock" | "caps_lock" => "capslock",
        "minus" => "-",
        "plus" => "+",
        "equal" => "=",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        _ => return keypad(low),
    })
}

/// "cmd+shift+s" -> ["command", "shift", "s"]. A trailing "+" is the plus key ("cmd++").
pub fn parse_combo(text: &str) -> Result<Vec<String>> {
    let text = text.trim();
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        // Split on "+", but never on the first character: that "+" is the plus key itself.
        let first = rest.chars().next().map_or(1, char::len_utf8);
        match rest[first..].find('+').map(|i| i + first) {
            Some(i) => {
                parts.push(&rest[..i]);
                rest = &rest[i + 1..];
            }
            None => {
                parts.push(rest);
                break;
            }
        }
    }
    let mut keys = Vec::new();
    for p in parts.into_iter().filter(|p| !p.is_empty()) {
        let low = p.to_lowercase();
        if let Some(a) = alias(&low) {
            keys.push(a.to_string());
        } else if is_function_key(&low) || p.chars().count() == 1 {
            keys.push(low);
        } else {
            bail!("unknown key: {p:?}");
        }
    }
    if keys.is_empty() {
        bail!("empty key combo");
    }
    Ok(keys)
}

fn is_function_key(low: &str) -> bool {
    low.strip_prefix('f')
        .is_some_and(|n| !n.is_empty() && n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit()))
}

pub fn has(keys: &[String], name: &str) -> bool {
    keys.iter().any(|k| k == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Vec<String> {
        parse_combo(s).unwrap()
    }

    #[test]
    fn aliases_and_case() {
        assert_eq!(p("cmd+shift+S"), ["command", "shift", "s"]);
        assert_eq!(p("Return"), ["enter"]);
        assert_eq!(p("ctrl+Page_Down"), ["ctrl", "pagedown"]);
        assert_eq!(p("F12"), ["f12"]);
    }

    #[test]
    fn plus_key() {
        assert_eq!(p("cmd++"), ["command", "+"]);
        assert_eq!(p("+"), ["+"]);
    }

    #[test]
    fn the_keypad_has_its_own_keys() {
        for name in ["numpad_1", "numpad1", "KP_1", "num1", "Numpad_1"] {
            assert_eq!(p(name), ["numpad1"], "{name}");
        }
        assert_eq!(p("ctrl+numpad_3"), ["ctrl", "numpad3"]);
        assert_eq!(p("numpad_period"), ["numpad_decimal"]);
        assert_eq!(p("KP_Subtract"), ["numpad_subtract"]);
        // Seen by everything that looks out for Return.
        assert_eq!(p("numpad_enter"), ["enter"]);
        assert_eq!(p("kp_enter"), ["enter"]);
        for (name, _) in KEYPAD {
            assert_eq!(p(name), [name]);
        }
        assert_eq!(as_typed(&p("cmd+numpad_1")), ["command", "1"]);
        for wrong in ["numpad", "numpad_", "numlock", "num10", "kp_home"] {
            assert!(parse_combo(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn unknown_key_is_an_error() {
        assert!(parse_combo("cmd+banana").is_err());
        assert!(parse_combo("").is_err());
    }
}
