//! Key combos as models write them ("cmd+shift+s", "Return", "ctrl+a") normalized to one set of
//! names. Platforms map these names to their own key codes.

use anyhow::{Result, bail};

/// Canonical names: modifiers `command shift option ctrl fn`, special keys `enter esc tab space
/// backspace delete up down left right home end pageup pagedown capslock f1..f20`, and single
/// characters (lowercase).
pub const MODIFIERS: [&str; 5] = ["command", "shift", "option", "ctrl", "fn"];

fn alias(low: &str) -> Option<&'static str> {
    Some(match low {
        "return" | "enter" | "kp_enter" => "enter",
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
        _ => return None,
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

/// Shortcuts that may open or close a window, panel or sheet (open, save, new, close, print,
/// go to folder, quit, settings). Open and Save panels run in another process and take a moment
/// to appear: keys sent meanwhile land in the document.
pub fn opens_window(keys: &[String]) -> bool {
    has(keys, "command")
        && keys
            .iter()
            .any(|k| ["o", "s", "n", "w", "p", "g", "q", ","].contains(&k.as_str()))
}

/// Combos that need a human yes in `ConfirmMode::Risky`: quitting, logging out, force quit,
/// moving to Trash, emptying it. A combo is risky when it holds all the keys of one of these, so
/// variants with extra modifiers (cmd+option+shift+backspace empties the Trash without asking,
/// cmd+option+shift+q logs out at once) are caught too.
pub fn is_risky(keys: &[String]) -> bool {
    let mut set: Vec<&str> = keys.iter().map(String::as_str).collect();
    set.sort_unstable();
    set.dedup();
    const RISKY: [&[&str]; 9] = [
        &["command", "q"],
        &["command", "q", "shift"],
        &["command", "ctrl", "q"],
        &["command", "esc", "option"],
        &["backspace", "command"],
        &["command", "delete"],
        &["backspace", "command", "shift"],
        &["command", "delete", "shift"],
        &["backspace", "command", "option"],
    ];
    RISKY
        .iter()
        .any(|risky| risky.iter().all(|k| set.contains(k)))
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
    fn unknown_key_is_an_error() {
        assert!(parse_combo("cmd+banana").is_err());
        assert!(parse_combo("").is_err());
    }

    #[test]
    fn risky_and_window_keys() {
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
}
