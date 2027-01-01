//! Key names to key codes, combos, held keys and typed text.

use std::thread::sleep;
use std::time::Duration;

use anyhow::{Result, anyhow};
use core_graphics::event::{CGEvent, CGEventFlags, CGKeyCode};

use super::events::{post, source};

const MODIFIERS: [(&str, CGKeyCode, CGEventFlags); 5] = [
    ("command", 55, CGEventFlags::CGEventFlagCommand),
    ("shift", 56, CGEventFlags::CGEventFlagShift),
    ("option", 58, CGEventFlags::CGEventFlagAlternate),
    ("ctrl", 59, CGEventFlags::CGEventFlagControl),
    ("fn", 63, CGEventFlags::CGEventFlagSecondaryFn),
];

fn modifier(name: &str) -> Option<(CGKeyCode, CGEventFlags)> {
    MODIFIERS.iter().find(|m| m.0 == name).map(|m| (m.1, m.2))
}

const KEYPAD_MINUS: CGKeyCode = 78;

/// Virtual key codes (US positions, as the spike's pyautogui used).
fn key_code(name: &str) -> Option<CGKeyCode> {
    Some(match name {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "=" | "+" => 24,
        "9" => 25,
        "7" => 26,
        "-" => 27,
        "8" => 28,
        "0" => 29,
        "]" => 30,
        "o" => 31,
        "u" => 32,
        "[" => 33,
        "i" => 34,
        "p" => 35,
        "enter" => 36,
        "l" => 37,
        "j" => 38,
        "'" => 39,
        "k" => 40,
        ";" => 41,
        "\\" => 42,
        "," => 43,
        "/" => 44,
        "n" => 45,
        "m" => 46,
        "." => 47,
        "tab" => 48,
        "space" | " " => 49,
        "`" => 50,
        "backspace" => 51,
        "esc" => 53,
        "capslock" => 57,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        "f13" => 105,
        "f14" => 107,
        "f15" => 113,
        "f16" => 106,
        "f17" => 64,
        "f18" => 79,
        "f19" => 80,
        "f20" => 90,
        "home" => 115,
        "pageup" => 116,
        "delete" => 117,
        "end" => 119,
        "pagedown" => 121,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        "numpad0" => 82,
        "numpad1" => 83,
        "numpad2" => 84,
        "numpad3" => 85,
        "numpad4" => 86,
        "numpad5" => 87,
        "numpad6" => 88,
        "numpad7" => 89,
        "numpad8" => 91,
        "numpad9" => 92,
        "numpad_decimal" => 65,
        "numpad_multiply" => 67,
        "numpad_add" => 69,
        "numpad_divide" => 75,
        "numpad_subtract" => KEYPAD_MINUS,
        _ => return None,
    })
}

/// Navigation keys carry the fn flag, arrows and the keypad the numeric-pad flag, like a real
/// keyboard: without them shift+Down did not select.
fn key_flags(name: &str) -> CGEventFlags {
    let mut f = CGEventFlags::CGEventFlagNull;
    if [
        "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "delete",
    ]
    .contains(&name)
    {
        f |= CGEventFlags::CGEventFlagSecondaryFn;
    }
    if ["up", "down", "left", "right"].contains(&name) || name.starts_with("numpad") {
        f |= CGEventFlags::CGEventFlagNumericPad;
    }
    f
}

fn hold_flags(hold: &[String]) -> CGEventFlags {
    hold.iter()
        .filter_map(|h| modifier(h))
        .fold(CGEventFlags::CGEventFlagNull, |f, m| f | m.1)
}

fn key_event(code: CGKeyCode, down: bool, flags: CGEventFlags) -> Result<()> {
    let ev = CGEvent::new_keyboard_event(source()?, code, down)
        .map_err(|_| anyhow!("keyboard event"))?;
    ev.set_flags(flags);
    post(ev);
    sleep(Duration::from_millis(10));
    Ok(())
}

pub fn mods_down(hold: &[String]) -> Result<CGEventFlags> {
    let mut flags = CGEventFlags::CGEventFlagNull;
    for h in hold {
        let (code, f) = modifier(h).ok_or_else(|| anyhow!("not a modifier: {h}"))?;
        flags |= f;
        key_event(code, true, flags)?;
    }
    Ok(flags)
}

pub fn mods_up(hold: &[String]) -> Result<()> {
    let mut flags = hold_flags(hold);
    for h in hold.iter().rev() {
        let (code, f) = modifier(h).ok_or_else(|| anyhow!("not a modifier: {h}"))?;
        flags.remove(f);
        key_event(code, false, flags)?;
    }
    Ok(())
}

/// With cmd held, "delete" is the key a Mac calls delete, backspace to everyone else: cmd+delete
/// moves to the Trash and cmd+shift+delete empties it, while the forward delete does nothing there.
/// Without cmd it stays the forward one, as with fn, which on a Mac's keyboard makes it that.
fn as_a_mac_calls_them(keys: &[String]) -> Vec<String> {
    let held = |name| keys.iter().any(|k| k == name);
    let backwards = held("command") && !held("fn");
    keys.iter()
        .map(|k| match k.as_str() {
            "delete" if backwards => "backspace".into(),
            _ => k.clone(),
        })
        .collect()
}

/// Every modifier flag set on every event. Posting modifiers as separate key events and
/// relying on the system to merge them lost the shift in shift+Down and typed cmd+v as v.
pub fn combo(keys: &[String]) -> Result<()> {
    let keys = as_a_mac_calls_them(keys);
    let mut mods: Vec<&String> = keys.iter().filter(|k| modifier(k).is_some()).collect();
    let mut mains: Vec<&String> = keys.iter().filter(|k| modifier(k).is_none()).collect();
    if mains.is_empty() {
        // A lone modifier ("shift") is pressed as the main key.
        mains = mods.pop().into_iter().collect();
    }
    let mut flags = CGEventFlags::CGEventFlagNull;
    for m in &mods {
        let (code, f) = modifier(m).expect("filtered");
        flags |= f;
        key_event(code, true, flags)?;
    }
    let result = (|| {
        for k in &mains {
            let code = modifier(k)
                .map(|m| m.0)
                .or_else(|| key_code(k))
                .ok_or_else(|| anyhow!("unknown key: {k:?}"))?;
            let f = flags | key_flags(k);
            key_event(code, true, f)?;
            key_event(code, false, f)?;
        }
        Ok(())
    })();
    for m in mods.iter().rev() {
        let (code, f) = modifier(m).expect("filtered");
        flags.remove(f);
        key_event(code, false, flags)?;
    }
    result
}

pub fn hold(keys: &[String], secs: f64) -> Result<()> {
    let keys = as_a_mac_calls_them(keys);
    let codes: Vec<(CGKeyCode, CGEventFlags)> = keys
        .iter()
        .map(|k| {
            modifier(k)
                .or_else(|| key_code(k).map(|c| (c, key_flags(k))))
                .ok_or_else(|| anyhow!("unknown key: {k:?}"))
        })
        .collect::<Result<_>>()?;
    let flags = hold_flags(&keys);
    for (code, f) in &codes {
        key_event(*code, true, flags | *f)?;
    }
    sleep(Duration::from_secs_f64(secs));
    for (code, f) in codes.iter().rev() {
        key_event(*code, false, flags | *f)?;
    }
    Ok(())
}

/// Key events carrying the Unicode text: independent of the keyboard layout (US key codes
/// typed "'" for "-" on an Italian layout) and without the clipboard (paste-and-restore raced
/// with the app reading it). The minus goes on the keypad's key, the one that is a minus on every
/// layout: Blender reads the digits from the text but the sign from the key, and "-0.3" came in
/// as 0.3.
pub fn type_text(text: &str) -> Result<()> {
    for ch in text.chars() {
        let special = match ch {
            '\n' | '\r' => Some(36), // Return and Tab as real keys, so apps act on them
            '\t' => Some(48),
            _ => None,
        };
        let code = special.unwrap_or(if ch == '-' { KEYPAD_MINUS } else { 0 });
        for down in [true, false] {
            let ev = CGEvent::new_keyboard_event(source()?, code, down)
                .map_err(|_| anyhow!("keyboard event"))?;
            ev.set_flags(CGEventFlags::CGEventFlagNull); // no stray modifiers
            if special.is_none() {
                ev.set_string(&ch.to_string());
            }
            post(ev);
        }
        sleep(Duration::from_millis(4));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn names(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn every_key_a_model_can_name_has_a_code() {
        let special = "enter esc tab space backspace delete up down left right home end pageup \
                       pagedown capslock numpad_enter cmd++ minus plus equal comma period slash";
        let function = (1..=20).map(|n| format!("f{n}"));
        let plain = "abcdefghijklmnopqrstuvwxyz0123456789=-[]';\\,/.`".chars();
        for combo in special
            .split_whitespace()
            .map(String::from)
            .chain(function)
            .chain(plain.map(String::from))
            .chain(mydive_core::keys::KEYPAD.map(|k| k.0.to_string()))
        {
            for key in mydive_core::keys::parse_combo(&combo).unwrap() {
                let code = modifier(&key).map(|m| m.0).or_else(|| key_code(&key));
                assert!(code.is_some(), "{combo}: {key}");
            }
        }
        for m in mydive_core::keys::MODIFIERS {
            assert!(modifier(m).is_some(), "{m}");
            assert!(key_code(m).is_none(), "{m} is a modifier only");
        }
        assert_eq!(key_code("è"), None);
    }

    #[test]
    fn no_two_keys_share_a_code() {
        let mut seen = HashMap::new();
        let keys = "a b c d e f g h i j k l m n o p q r s t u v w x y z 0 1 2 3 4 5 6 7 8 9 = - [ ] \
                    ' ; \\ , / . ` enter esc tab space backspace delete up down left right home end \
                    pageup pagedown capslock command shift option ctrl fn";
        let keypad = mydive_core::keys::KEYPAD.map(|k| k.0);
        for k in keys.split_whitespace().chain(keypad) {
            let code = modifier(k).map(|m| m.0).or_else(|| key_code(k)).unwrap();
            assert_eq!(
                seen.insert(code, k),
                None,
                "{k} has the code of another key"
            );
        }
        // The two deletes are the ones easily swapped.
        assert_eq!(
            (key_code("backspace"), key_code("delete")),
            (Some(51), Some(117))
        );
    }

    #[test]
    fn delete_with_cmd_is_the_key_a_mac_calls_delete() {
        let sent = |combo: &str| {
            let keys = mydive_core::keys::parse_combo(combo).unwrap();
            let main = as_a_mac_calls_them(&keys).pop().unwrap();
            (key_code(&main), key_flags(&main))
        };
        let (none, f) = (
            CGEventFlags::CGEventFlagNull,
            CGEventFlags::CGEventFlagSecondaryFn,
        );
        for combo in [
            "cmd+delete",
            "cmd+Del",
            "cmd+shift+delete",
            "cmd+option+delete",
            "cmd+option+shift+delete",
            "cmd+backspace",
            "backspace",
        ] {
            assert_eq!(sent(combo), (Some(51), none), "{combo}");
        }
        for combo in ["delete", "shift+delete", "fn+delete", "cmd+fn+delete"] {
            assert_eq!(sent(combo), (Some(117), f), "{combo}");
        }
        let others = names(&["command", "shift", "s"]);
        assert_eq!(as_a_mac_calls_them(&others), others);
    }

    #[test]
    fn arrows_carry_the_flags_of_a_real_keyboard() {
        let (f, n) = (
            CGEventFlags::CGEventFlagSecondaryFn,
            CGEventFlags::CGEventFlagNumericPad,
        );
        assert_eq!(key_flags("down"), f | n);
        assert_eq!(key_flags("pagedown"), f);
        assert_eq!(key_flags("numpad1"), n);
        assert_eq!(key_flags("a"), CGEventFlags::CGEventFlagNull);
    }

    #[test]
    fn held_modifiers_add_up() {
        assert_eq!(
            hold_flags(&names(&["shift", "command"])),
            CGEventFlags::CGEventFlagShift | CGEventFlags::CGEventFlagCommand
        );
        assert_eq!(hold_flags(&[]), CGEventFlags::CGEventFlagNull);
    }
}
