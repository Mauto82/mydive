//! Key combos, held keys and typed text, as synthetic input.

use std::thread::sleep;
use std::time::Duration;

use anyhow::{Result, bail};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use super::window_list::foreground;

pub fn send(events: &[INPUT]) -> Result<()> {
    let n = unsafe { SendInput(events, size_of::<INPUT>() as i32) };
    if n as usize != events.len() {
        bail!(
            "Windows refused the input: the session is locked, or an administrator's window is up"
        );
    }
    Ok(())
}

fn key_event(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

/// The keys of the block between the letters and the numbers: without this mark the arrows are
/// the number pad's, and shift+arrow types nothing or a digit.
fn extended(vk: VIRTUAL_KEY) -> bool {
    [
        VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_DELETE, VK_LWIN,
    ]
    .contains(&vk)
}

fn event(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    key_event(vk, scan, flags)
}

fn named(key: &str) -> Option<VIRTUAL_KEY> {
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then(|| VIRTUAL_KEY(VK_F1.0 + n - 1));
    }
    Some(match key {
        "command" => VK_LWIN,
        "ctrl" => VK_LCONTROL,
        "option" => VK_LMENU,
        "shift" => VK_LSHIFT,
        "enter" => VK_RETURN,
        "esc" => VK_ESCAPE,
        "tab" => VK_TAB,
        "space" => VK_SPACE,
        "backspace" => VK_BACK,
        "delete" => VK_DELETE,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" => VK_PRIOR,
        "pagedown" => VK_NEXT,
        "capslock" => VK_CAPITAL,
        _ => return None,
    })
}

/// The keys to press for a combo: a character becomes the key that types it on the layout of the
/// app in front, with the modifiers it needs there.
fn keys_of(keys: &[String]) -> Result<Vec<VIRTUAL_KEY>> {
    let mut out = Vec::new();
    let mut add = |vk: VIRTUAL_KEY| {
        if !out.contains(&vk) {
            out.push(vk);
        }
    };
    // No fn key exists for programs: it changes what the keyboard itself sends.
    for key in keys.iter().filter(|k| *k != "fn") {
        if let Some(vk) = named(key) {
            add(vk);
            continue;
        }
        let Some(c) = key.chars().next().filter(|_| key.chars().count() == 1) else {
            bail!("no such key on Windows: {key:?}");
        };
        if c.is_ascii_alphanumeric() {
            // Shortcuts go by the letter, wherever the layout has it.
            add(VIRTUAL_KEY(c.to_ascii_uppercase() as u16));
            continue;
        }
        let layout = foreground()
            .map(|h| unsafe { GetKeyboardLayout(GetWindowThreadProcessId(h, None)) })
            .unwrap_or_default();
        let mut units = [0u16; 2];
        let unit = c.encode_utf16(&mut units)[0];
        let found = unsafe { VkKeyScanExW(unit, layout) };
        if found == -1 {
            bail!("the keyboard layout has no key for {key:?}: type it as text");
        }
        let [vk, held] = found.to_le_bytes();
        for (bit, modifier) in [(1, VK_LSHIFT), (2, VK_LCONTROL), (4, VK_LMENU)] {
            if held & bit != 0 {
                add(modifier);
            }
        }
        add(VIRTUAL_KEY(vk as u16));
    }
    Ok(out)
}

pub fn press(keys: &[String]) -> Result<()> {
    for vk in keys_of(keys)? {
        send(&[event(vk, false)])?;
    }
    Ok(())
}

pub fn release(keys: &[String]) -> Result<()> {
    for vk in keys_of(keys)?.into_iter().rev() {
        send(&[event(vk, true)])?;
    }
    Ok(())
}

pub fn combo(keys: &[String]) -> Result<()> {
    hold(keys, 0.03)
}

pub fn hold(keys: &[String], secs: f64) -> Result<()> {
    let vks = keys_of(keys)?;
    let down: Vec<INPUT> = vks.iter().map(|vk| event(*vk, false)).collect();
    let up: Vec<INPUT> = vks.iter().rev().map(|vk| event(*vk, true)).collect();
    let pressed = send(&down);
    sleep(Duration::from_secs_f64(secs));
    // Also after an error: a modifier left down would change everything that follows.
    send(&up)?;
    sleep(Duration::from_millis(20));
    pressed
}

/// Each character as itself, whatever the layout. A line break and a tab are keys.
pub fn type_text(text: &str) -> Result<()> {
    for c in text.chars().filter(|c| *c != '\r') {
        match c {
            '\n' => send(&[event(VK_RETURN, false), event(VK_RETURN, true)])?,
            '\t' => send(&[event(VK_TAB, false), event(VK_TAB, true)])?,
            c => {
                let mut units = [0u16; 2];
                let events: Vec<INPUT> = c
                    .encode_utf16(&mut units)
                    .iter()
                    .flat_map(|u| {
                        [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP]
                            .map(|f| key_event(VIRTUAL_KEY(0), *u, f))
                    })
                    .collect();
                send(&events)?;
            }
        }
        sleep(Duration::from_millis(5));
    }
    Ok(())
}
