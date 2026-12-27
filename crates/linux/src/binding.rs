//! The keys of a control as AT-SPI writes them: "n;<Alt>f:n;<Control>n" is the letter in the open
//! menu, the way there from the window, the shortcut. Text only, so it builds and is tested on every
//! system.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use mydive_core::keys::parse_combo;

/// "<Control><Shift>s" as a combo of canonical key names.
fn combo(keys: &str) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut rest = keys.trim();
    while let Some(r) = rest.strip_prefix('<') {
        let (name, after) = r.split_once('>')?;
        parts.push(match name.to_lowercase().as_str() {
            "primary" | "control" | "ctrl" | "ctl" => "ctrl".into(),
            other => other.into(),
        });
        rest = after;
    }
    // Qt and Firefox write "Ctrl+S".
    parts.push(rest.trim().into());
    let keys = parse_combo(&parts.join("+")).ok()?;
    Some(keys.join("+"))
}

/// The shortcut that works from the window, without the menu.
pub fn shortcut(binding: &str) -> Option<String> {
    let last = binding.split(';').nth(2)?;
    (!last.trim().is_empty()).then(|| combo(last))?
}

/// The keys that walk to it through the menus, one combo after the other: Alt+F, then N.
pub fn way(binding: &str) -> Option<Vec<String>> {
    let steps = binding.split(';').nth(1)?;
    let keys: Option<Vec<String>> = steps.split(':').map(combo).collect();
    keys.filter(|k| k.len() > 1 && k[0].starts_with("option+"))
}

/// Whether this letter presses the control: alone, an item in its open menu, or with Alt, a button.
pub fn has_letter(binding: &str, letter: &str, alt: bool) -> bool {
    let letter = letter.to_lowercase();
    let own = binding.split(';').next().unwrap_or("").trim();
    // GTK 4 gives a button's letter without the Alt it takes.
    if own.to_lowercase() == letter {
        return true;
    }
    alt && binding
        .split([';', ':'])
        .filter_map(combo)
        .any(|c| c == format!("option+{letter}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binding_has_a_letter_and_a_shortcut() {
        let save_as = "a;<Alt>f:a;<Primary><Shift>s";
        assert_eq!(shortcut(save_as).as_deref(), Some("ctrl+shift+s"));
        assert_eq!(shortcut("q;<Alt>f:q;<Control>q").as_deref(), Some("ctrl+q"));
        assert_eq!(shortcut("f;<Alt>f:f;F11").as_deref(), Some("f11"));
        assert_eq!(shortcut("d;<Alt>f:d;"), None);
        assert_eq!(shortcut(""), None);
        let steps = way("h;<Alt>f:e:h;").unwrap();
        assert_eq!(steps, ["option+f", "e", "h"]);
        assert_eq!(way(";;F5"), None);
        assert_eq!(way("<Alt>d;;"), None);
        assert!(has_letter(save_as, "a", false) && !has_letter(save_as, "s", false));
        assert!(has_letter("<Alt>d;;", "d", true) && !has_letter("<Alt>d;;", "d", false));
        assert!(has_letter("Alt+D", "d", true) && has_letter("D;;", "d", true));
    }
}
