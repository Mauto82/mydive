//! Key combos, held keys and typed text, as synthetic input (XTEST).
//!
//! The server only knows keys, not characters: one that no key of the layout types is first given
//! to a key that means nothing. An app finds out what a key types when it gets to it, so a key is
//! given another character only once the app has worked through what was typed before.

use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use x11rb::connection::Connection;
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, ModMask};
use x11rb::protocol::xtest::ConnectionExt as _;

use super::elements;
use super::ping::Ping;
use super::x::x;

pub const PRESS: u8 = 2;
pub const RELEASE: u8 = 3;
pub const MOTION: u8 = 6;

const NO_SYMBOL: u32 = 0;
const SHIFT: u32 = 0xffe1;
/// Asks for the server's core keyboard, whatever its number.
const CORE_KEYBOARD: u16 = 0x100;
/// Keys kept for characters the layout does not have.
const SPARE_MAX: usize = 8;

/// How long the apps have to learn what a key now means, and those that do not say when they are
/// done to read what was typed.
const LEARN: Duration = Duration::from_millis(60);
/// Between two characters.
const GAP: Duration = Duration::from_millis(4);
/// Characters sent before the app is waited for: a slow one must not still be reading them when
/// the user says stop.
const AHEAD: usize = 16;

/// One event as if from a real keyboard or mouse, carried out before it returns.
pub fn fake(kind: u8, detail: u8, px: i16, py: i16) -> Result<()> {
    let x = x()?;
    x.conn
        .xtest_fake_input(kind, detail, 0, x.root, px, py, 0)?
        .check()
        .context("the X server refused the input (it has no XTEST)")?;
    Ok(())
}

fn key(code: u8, down: bool) -> Result<()> {
    fake(if down { PRESS } else { RELEASE }, code, 0, 0)
}

/// The number a key without a character goes by.
fn named(key: &str) -> Option<u32> {
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        return (1..=24).contains(&n).then_some(0xffbd + n);
    }
    Some(match key {
        "command" => 0xffeb,
        "ctrl" => 0xffe3,
        "option" => 0xffe9,
        "shift" => SHIFT,
        "enter" => 0xff0d,
        "esc" => 0xff1b,
        "tab" => 0xff09,
        "space" => 0x20,
        "backspace" => 0xff08,
        "delete" => 0xffff,
        "up" => 0xff52,
        "down" => 0xff54,
        "left" => 0xff51,
        "right" => 0xff53,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "capslock" => 0xffe5,
        "numpad_decimal" => 0xffae,
        "numpad_add" => 0xffab,
        "numpad_subtract" => 0xffad,
        "numpad_multiply" => 0xffaa,
        "numpad_divide" => 0xffaf,
        _ => {
            let digit: u32 = key.strip_prefix("numpad")?.parse().ok()?;
            return (digit < 10).then_some(0xffb0 + digit);
        }
    })
}

/// The numeric keypad's signs and digits.
fn on_keypad(symbol: u32) -> bool {
    (0xffaa..=0xffb9).contains(&symbol)
}

/// The number of a character: itself in Latin-1, else past a million.
fn keysym_of(c: char) -> u32 {
    let u = c as u32;
    if (0x20..=0x7e).contains(&u) || (0xa0..=0xff).contains(&u) {
        u
    } else {
        0x0100_0000 | u
    }
}

/// The other number a layout can have for the same character.
fn same_char(symbol: u32, wanted: u32) -> bool {
    const EURO: u32 = 0x20ac;
    symbol == wanted || wanted == 0x0100_0000 | EURO && symbol == EURO
}

/// What each key types, as it is now.
struct Keymap {
    first: u8,
    per_key: usize,
    symbols: Vec<u32>,
    /// The layout in use, when the user has more than one: the first or the second.
    group: usize,
    caps_lock: bool,
}

impl Keymap {
    fn read() -> Result<Self> {
        let x = x()?;
        let (first, last) = (x.conn.setup().min_keycode, x.conn.setup().max_keycode);
        let map = x
            .conn
            .get_keyboard_mapping(first, last - first + 1)?
            .reply()
            .context("cannot read the keyboard layout")?;
        let state = state();
        Ok(Self {
            first,
            per_key: map.keysyms_per_keycode as usize,
            symbols: map.keysyms,
            group: state.map_or(0, |s| s.0),
            caps_lock: state.is_some_and(|s| s.1),
        })
    }

    fn keys(&self) -> impl Iterator<Item = (u8, &[u32])> {
        let keys = self.symbols.chunks(self.per_key.max(1)).enumerate();
        keys.map(|(i, s)| (self.first + i as u8, s))
    }

    /// The key that types this, alone or with Shift (the bool), in the layout in use.
    fn find(&self, wanted: u32) -> Option<(u8, bool)> {
        // Two columns for each layout: the key alone and with Shift. What is behind AltGr comes
        // after both.
        let at = |level: usize| (self.group.min(1)) * 2 + level;
        let has = |s: &[u32], level: usize| {
            // A key with nothing in the second layout types as in the first.
            let own = s.get(at(level)).copied().filter(|v| *v != NO_SYMBOL);
            own.or_else(|| s.get(level).copied())
                .is_some_and(|v| same_char(v, wanted))
        };
        // A key given a character may be given another: only `assign` knows.
        let level = |level: usize| {
            let mut keys = self.keys().filter(|(_, s)| !given(s));
            keys.find(|(_, s)| has(s, level)).map(|(k, _)| k)
        };
        level(0)
            .map(|k| (k, false))
            .or_else(|| level(1).map(|k| (k, true)))
    }

    /// The keys that type nothing, with what they were given before: 0 for none.
    fn spare(&self) -> Vec<(u8, u32)> {
        let mut used = Vec::new();
        let mut empty = Vec::new();
        for (k, s) in self.keys() {
            if s.iter().all(|v| *v == NO_SYMBOL) {
                empty.push((k, NO_SYMBOL));
            } else if given(s) {
                used.push((k, s[0]));
            }
        }
        // The highest codes: the low ones are likelier to be keys of some keyboard.
        empty.reverse();
        used.extend(empty);
        used.truncate(SPARE_MAX);
        used
    }

    /// A spare key for each of these, as many as there are: the one that has it already, else one
    /// whose character is not needed now. The bool says whether it has to be changed.
    fn assign(&self, wanted: &[u32]) -> Vec<(u32, u8, bool)> {
        let spare = self.spare();
        let mut free: Vec<u8> = spare
            .iter()
            .filter(|(_, s)| !wanted.contains(s))
            .map(|(k, _)| *k)
            .collect();
        // The empty ones first, then those given.
        free.sort_by_key(|k| spare.iter().any(|(c, s)| c == k && *s != NO_SYMBOL));
        let mut free = free.into_iter();
        let mut out = Vec::new();
        for symbol in wanted {
            let has = spare.iter().find(|(_, s)| s == symbol).map(|(k, _)| *k);
            let Some(code) = has.or_else(|| free.next()) else {
                break;
            };
            out.push((*symbol, code, has.is_none()));
        }
        out
    }
}

/// Whether a run of myDive gave the key its character: it has it in every column.
fn given(symbols: &[u32]) -> bool {
    let first = symbols.first().copied().unwrap_or(NO_SYMBOL);
    // Not what is no character: the arrows, the modifiers, the volume keys.
    let is_char = (0x21..0xfe00).contains(&first) || first > 0x0100_0000 && first < 0x0111_0000;
    is_char && symbols.len() >= 4 && symbols[..4].iter().all(|v| *v == first)
}

/// The layout in use and whether caps lock is on.
fn state() -> Option<(usize, bool)> {
    let x = x().ok()?;
    // Has to be said once, or the server refuses the rest.
    x.conn.xkb_use_extension(1, 0).ok()?.reply().ok()?;
    let s = x.conn.xkb_get_state(CORE_KEYBOARD).ok()?.reply().ok()?;
    let caps = u16::from(s.locked_mods) & u16::from(ModMask::LOCK) != 0;
    Some((u8::from(s.group) as usize, caps))
}

/// Turns caps lock on or off without its key, which a layout can use for something else.
fn set_caps_lock(on: bool) -> Result<()> {
    let x = x()?;
    x.conn
        .xkb_latch_lock_state(
            CORE_KEYBOARD,
            ModMask::LOCK,
            if on {
                ModMask::LOCK
            } else {
                ModMask::from(0u8)
            },
            false,
            xkb::Group::M1,
            ModMask::from(0u8),
            false,
            0,
        )?
        .check()?;
    Ok(())
}

/// Gives spare keys to the characters no key types, as many as there are keys, and returns the key
/// of each. An app must have read what these keys typed before.
fn give(map: &mut Keymap, wanted: &[u32]) -> Result<Vec<(u32, u8)>> {
    let keys = map.assign(wanted);
    if keys.is_empty() {
        bail!(
            "every key of this keyboard is taken: myDive cannot type characters it does not have"
        );
    }
    let x = x()?;
    for (symbol, code, _) in keys.iter().filter(|k| k.2) {
        // In every column: neither Shift nor the second layout changes it.
        x.conn
            .change_keyboard_mapping(1, *code, 4, &[*symbol; 4])?
            .check()?;
        let at = (*code - map.first) as usize * map.per_key;
        let columns = map.per_key.min(4);
        map.symbols[at..at + columns].fill(*symbol);
    }
    if keys.iter().any(|k| k.2) {
        sleep(LEARN);
    }
    Ok(keys.into_iter().map(|(s, k, _)| (s, k)).collect())
}

/// The keysym of a key by its name, or of the character it is.
fn symbol_of(key: &str) -> Result<u32> {
    let one = key.chars().next().filter(|_| key.chars().count() == 1);
    named(key)
        .or(one.map(keysym_of))
        .ok_or_else(|| anyhow!("no such key on Linux: {key:?}"))
}

/// Whether there are such keys, without pressing any.
pub fn known(keys: &[String]) -> Result<()> {
    let mut real = keys.iter().filter(|k| *k != "fn");
    real.try_for_each(|k| symbol_of(k).map(drop))
}

/// The keys to press for a combo: a character becomes the key that types it on the layout in use,
/// with Shift where it needs it.
fn keys_of(keys: &[String]) -> Result<Vec<u8>> {
    let mut map = Keymap::read()?;
    let mut out = Vec::new();
    let mut add = |code: u8| {
        if !out.contains(&code) {
            out.push(code);
        }
    };
    // No fn key exists for programs: it changes what the keyboard itself sends.
    for key in keys.iter().filter(|k| *k != "fn") {
        let symbol = symbol_of(key)?;
        // The keypad's digits are digits only with Num Lock on, and Shift turns that around: a
        // spare key has them always.
        let found = map
            .find(symbol)
            .filter(|(_, shift)| !(*shift && on_keypad(symbol)));
        if let Some((code, shift)) = found {
            if shift && let Some((s, _)) = map.find(SHIFT) {
                add(s);
            }
            add(code);
            continue;
        }
        // Also a Latin letter while another alphabet is in use, or a sign behind AltGr.
        match give(&mut map, &[symbol])?.first() {
            Some((_, code)) => add(*code),
            None => bail!("the keyboard layout has no key for {key:?}"),
        }
    }
    Ok(out)
}

/// Presses the keys and leaves them down: what it returns goes to [`release`].
pub fn press(keys: &[String]) -> Result<Vec<u8>> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let codes = keys_of(keys)?;
    for (i, code) in codes.iter().enumerate() {
        if let Err(e) = key(*code, true) {
            let _ = release(&codes[..i]);
            return Err(e);
        }
    }
    Ok(codes)
}

pub fn release(codes: &[u8]) -> Result<()> {
    let mut done = Ok(());
    // All of them also after an error: a modifier left down would change everything that follows.
    for code in codes.iter().rev() {
        done = done.and(key(*code, false));
    }
    done
}

pub fn combo(keys: &[String]) -> Result<()> {
    hold(keys, 0.03)
}

pub fn hold(keys: &[String], secs: f64) -> Result<()> {
    let codes = press(keys)?;
    sleep(Duration::from_secs_f64(secs));
    release(&codes)?;
    sleep(Duration::from_millis(20));
    Ok(())
}

/// Types each character with its key where the layout has one, else with a spare key.
pub fn type_text(text: &str) -> Result<()> {
    let mut map = Keymap::read()?;
    if map.caps_lock {
        set_caps_lock(false)?;
    }
    let done = type_on(&mut map, text);
    if map.caps_lock {
        set_caps_lock(true)?;
    }
    done
}

/// Characters whose number GTK cuts to the one of a dead key or of Compose, which take the next
/// ones with them: the full-width ＠ and the small forms.
fn cut_by_gtk(symbol: u32) -> bool {
    symbol > 0xffff && matches!(symbol & 0xffff, 0xfe50..=0xfe93 | 0xff20)
}

fn symbol_to_type(c: char) -> u32 {
    match c {
        '\n' => 0xff0d,
        '\t' => 0xff09,
        c => keysym_of(c),
    }
}

fn type_on(map: &mut Keymap, text: &str) -> Result<()> {
    let shift = map.find(SHIFT).map(|(k, _)| k);
    let chars: Vec<char> = text.chars().filter(|c| *c != '\r').collect();
    let mut spare: Vec<(u32, u8)> = Vec::new();
    let mut front = Ping::to_front();
    // Until the app in front has read what was typed so far.
    let mut read = || {
        if !front.as_mut().is_some_and(Ping::wait) {
            sleep(LEARN);
        }
    };
    for (i, c) in chars.iter().enumerate() {
        let symbol = symbol_to_type(*c);
        if cut_by_gtk(symbol) {
            read();
            if elements::insert(*c) {
                continue;
            }
        }
        let own = map.find(symbol).filter(|(_, s)| !s || shift.is_some());
        let (code, shifted) = if let Some(k) = own {
            k
        } else if let Some((_, k)) = spare.iter().find(|(s, _)| *s == symbol) {
            (*k, false)
        } else {
            // This one and those that come next, together: each change makes every app read the
            // whole layout again.
            let mut next: Vec<u32> = Vec::new();
            for c in &chars[i..] {
                let s = symbol_to_type(*c);
                if !next.contains(&s) && map.find(s).is_none() {
                    next.push(s);
                }
                if next.len() == SPARE_MAX {
                    break;
                }
            }
            if i > 0 {
                read();
            }
            spare = give(map, &next)?;
            match spare.iter().find(|(s, _)| *s == symbol) {
                Some((_, k)) => (*k, false),
                None => bail!("no key to type {c:?} with"),
            }
        };
        let held = shift.filter(|_| shifted);
        if let Some(s) = held {
            key(s, true)?;
        }
        let tapped = key(code, true).and_then(|()| key(code, false));
        // Also after an error: Shift left down would change everything that follows.
        if let Some(s) = held {
            key(s, false)?;
        }
        tapped?;
        sleep(GAP);
        if (i + 1) % AHEAD == 0 {
            read();
        }
    }
    // The next text may give the same keys other characters.
    read();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn italian(group: usize) -> Keymap {
        // Per key: alone, with Shift, then the second layout, then behind AltGr.
        let keys: [[u32; 6]; 7] = [
            [0x61, 0x41, 0x61, 0x41, 0, 0],
            [0xe8, 0xe9, 0x5b, 0x7b, 0x5b, 0x7b], // è é, [ {
            [0xf2, 0xe7, 0x3b, 0x3a, 0x40, 0],    // ò ç, ; :, @
            [0x65, 0x45, 0x65, 0x45, 0x20ac, 0],  // e E, €
            [0xffe1, 0, 0, 0, 0, 0],
            [0, 0, 0, 0, 0, 0],
            [0x0100_0415, 0x0100_0415, 0x0100_0415, 0x0100_0415, 0, 0],
        ];
        Keymap {
            first: 38,
            per_key: 6,
            symbols: keys.concat(),
            group,
            caps_lock: false,
        }
    }

    #[test]
    fn a_character_is_found_where_the_layout_in_use_has_it() {
        let it = italian(0);
        assert_eq!(it.find(keysym_of('a')), Some((38, false)));
        assert_eq!(it.find(keysym_of('A')), Some((38, true)));
        assert_eq!(it.find(keysym_of('é')), Some((39, true)));
        // Behind AltGr, which could be a shortcut: a spare key types it.
        for c in ['@', '[', '€', 'ß', '😀'] {
            assert_eq!(it.find(keysym_of(c)), None, "{c}");
        }
        let us = italian(1);
        assert_eq!(us.find(keysym_of('[')), Some((39, false)));
        assert_eq!(us.find(keysym_of('è')), None);
        // The second layout has nothing on it.
        assert_eq!(us.find(SHIFT), Some((42, false)));
    }

    #[test]
    fn spare_keys_are_the_empty_ones_and_those_given_before() {
        let it = italian(0);
        assert_eq!(it.spare(), [(44, 0x0100_0415), (43, 0)]);
        // One given before is not a key of the layout: it may be about to change.
        assert_eq!(it.find(0x0100_0415), None);
        // Kept for its character, the other one for the first that has none.
        let wanted = [0x40, 0x0100_0415, 0x5b];
        assert_eq!(
            it.assign(&wanted),
            [(0x40, 43, true), (0x0100_0415, 44, false)]
        );
        // Two new ones take both.
        assert_eq!(
            it.assign(&[0x40, 0x5b]),
            [(0x40, 43, true), (0x5b, 44, true)]
        );
    }

    #[test]
    fn the_keypad_has_its_keys() {
        for (key, _) in mydive_core::keys::KEYPAD {
            assert!(named(key).is_some_and(on_keypad), "{key}");
        }
        assert_eq!(named("numpad7"), Some(0xffb7));
        for wrong in ["numpad", "numpad10", "numpad_"] {
            assert_eq!(named(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn keys_have_their_numbers() {
        assert_eq!(named("f1"), Some(0xffbe));
        assert_eq!(named("f12"), Some(0xffc9));
        assert_eq!(named("f99"), None);
        assert_eq!(keysym_of('è'), 0xe8);
        assert_eq!(keysym_of('＠'), 0x0100_ff20);
        assert!(same_char(0x20ac, keysym_of('€')));
        assert!(cut_by_gtk(keysym_of('＠')) && cut_by_gtk(keysym_of('﹫')));
        assert!(!cut_by_gtk(keysym_of('＃')) && !cut_by_gtk(keysym_of('@')));
    }
}
