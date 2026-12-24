//! Key combos, held keys and typed text, as synthetic input.

use std::thread::sleep;
use std::time::Duration;

use anyhow::{Result, bail};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NULL,
};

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

/// Types each character with its key where the layout in front has one, else as itself.
pub fn type_text(text: &str) -> Result<()> {
    type_with(text, &PACE)
}

/// How long to wait, in milliseconds, for the app to take each character.
struct Pace {
    /// With the characters' own keys where they have one.
    keys: bool,
    gap: u64,
    /// While Shift is still down.
    shifted: u64,
    /// Also until the window answers.
    answer: bool,
}

const PACE: Pace = Pace {
    keys: true,
    gap: 10,
    shifted: 10,
    answer: false,
};

fn type_with(text: &str, pace: &Pace) -> Result<()> {
    let front = foreground();
    let layout = front
        .map(|h| unsafe { GetKeyboardLayout(GetWindowThreadProcessId(h, None)) })
        .unwrap_or_default();
    let wait = |ms: u64| {
        sleep(Duration::from_millis(ms));
        if let Some(h) = front.filter(|_| pace.answer) {
            let _ = unsafe {
                SendMessageTimeoutW(
                    h,
                    WM_NULL,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    200,
                    None,
                )
            };
        }
    };
    for c in text.chars().filter(|c| *c != '\r') {
        let tap = |vk| send(&[event(vk, false), event(vk, true)]);
        match c {
            '\n' => tap(VK_RETURN)?,
            '\t' => tap(VK_TAB)?,
            c => match key_of(c, layout).filter(|_| pace.keys) {
                Some((vk, true)) => {
                    send(&[event(VK_LSHIFT, false)])?;
                    let tapped = tap(vk);
                    wait(pace.shifted);
                    // Also after an error: Shift left down would change everything that follows.
                    send(&[event(VK_LSHIFT, true)])?;
                    tapped?;
                }
                Some((vk, false)) => tap(vk)?,
                None => send(&as_itself(c))?,
            },
        }
        wait(pace.gap);
    }
    Ok(())
}

/// A character without a key: what is sent is the character.
fn as_itself(c: char) -> Vec<INPUT> {
    let mut units = [0u16; 2];
    c.encode_utf16(&mut units)
        .iter()
        .flat_map(|u| {
            [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP]
                .map(|f| key_event(VIRTUAL_KEY(0), *u, f))
        })
        .collect()
}

/// The key that types exactly this character now, alone or with Shift (the bool). None for the
/// ones behind AltGr, which is ctrl+alt and could be a shortcut, for accents that wait for the next
/// letter, and for languages whose letters go through a composition window.
fn key_of(c: char, layout: HKL) -> Option<(VIRTUAL_KEY, bool)> {
    const COMPOSED: [usize; 4] = [0x04, 0x11, 0x12, 0x2a]; // Chinese, Japanese, Korean, Vietnamese
    if COMPOSED.contains(&(layout.0 as usize & 0x3ff)) {
        return None;
    }
    let unit = u16::try_from(c as u32).ok()?;
    let found = unsafe { VkKeyScanExW(unit, layout) };
    let [vk, held] = found.to_le_bytes();
    if found == -1 || held > 1 {
        return None;
    }
    let mut state = [0u8; 256];
    if held == 1 {
        state[VK_SHIFT.0 as usize] = 0x80;
    }
    state[VK_CAPITAL.0 as usize] = (unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1) as u8;
    let mut typed = [0u16; 8];
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) };
    // Bit 2: only asks, without leaving an accent waiting.
    let n = unsafe { ToUnicodeEx(vk as u32, scan, &state, &mut typed, 4, Some(layout)) };
    (n == 1 && typed[0] == unit).then_some((VIRTUAL_KEY(vk as u16), held == 1))
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::time::Instant;

    use super::*;
    use crate::imp::{apps, clipboard, window_list};

    fn keys(k: &[&str]) {
        let k: Vec<String> = k.iter().map(|s| s.to_string()).collect();
        combo(&k).unwrap();
    }

    /// What the document holds, once the app has caught up with the keys.
    fn document() -> String {
        let mut last = None;
        for _ in 0..20 {
            keys(&["ctrl", "a"]);
            keys(&["ctrl", "c"]);
            sleep(Duration::from_millis(400));
            let now = clipboard::text().unwrap_or_default().replace("\r\n", "\n");
            let now = now.replace('\r', "\n");
            if last.as_ref() == Some(&now) {
                return now;
            }
            last = Some(now);
        }
        last.unwrap_or_default()
    }

    /// Which way of typing an app gets right: only measured.
    #[test]
    #[ignore = "takes over the desktop"]
    fn ways_to_type() {
        let text = "not saved, bookkeeper; line 100\nTHE Quick (brown) fox: 12,50 è già [x] {y} @ # ~ \\ €\nMississippi 11223344";
        apps::open("Notepad").unwrap();
        sleep(Duration::from_secs(3));
        let ways = [
            ("itself 5", false, 5, 0, false, false, 4),
            ("keys 10, shift 10", true, 10, 10, false, false, 20),
            ("keys 15, shift 15", true, 15, 15, false, false, 12),
            (
                "keys 10, shift 10, caps lock on",
                true,
                10,
                10,
                false,
                true,
                6,
            ),
        ];
        for (what, own, gap, shifted, answer, caps, times) in ways {
            let pace = Pace {
                keys: own,
                gap,
                shifted,
                answer,
            };
            let (mut wrong, mut late, mut interrupted) = (0, 0, 0);
            let mut example = String::new();
            let mut took = Duration::ZERO;
            for _ in 0..times {
                keys(&["ctrl", "a"]);
                keys(&["delete"]);
                sleep(Duration::from_millis(300));
                if caps {
                    keys(&["capslock"]);
                }
                // Another window that comes to the front takes the keys: not the pace's fault.
                let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let stop = done.clone();
                let watch = std::thread::spawn(move || {
                    let front = foreground().map(|h| h.0 as isize);
                    let mut others = Vec::new();
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        let now = foreground();
                        if now.map(|h| h.0 as isize) != front {
                            others.push(now.and_then(window_list::app_of));
                        }
                        sleep(Duration::from_millis(2));
                    }
                    others.dedup();
                    others
                });
                let t0 = Instant::now();
                type_with(text, &pace).unwrap();
                took += t0.elapsed();
                sleep(Duration::from_millis(100));
                done.store(true, std::sync::atomic::Ordering::Relaxed);
                let others = watch.join().unwrap();
                if caps {
                    keys(&["capslock"]);
                }
                if document() != text {
                    // Behind, or really wrong?
                    sleep(Duration::from_secs(3));
                    let got = document();
                    if !others.is_empty() {
                        interrupted += 1;
                        println!("  interrupted by {others:?}");
                        apps::open("Notepad").unwrap();
                    } else if got == text {
                        late += 1;
                    } else {
                        wrong += 1;
                        example = got;
                    }
                }
            }
            println!(
                "TYPED {what}: wrong {wrong}, late {late}, interrupted {interrupted} of {times}, {:?} each {example:?}",
                took / times
            );
        }
        let _ = Command::new("taskkill")
            .args(["/f", "/im", "notepad.exe"])
            .output();
    }
}
