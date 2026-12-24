//! The mouse: moving, clicking, dragging and scrolling.

use std::thread::sleep;
use std::time::Duration;

use anyhow::{Result, anyhow};
use mydive_core::action::Button;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON, SetCursorPos,
};

use super::keyboard::{press, release, send};

/// One notch of the wheel, and the lines it scrolls unless the user changed it.
const NOTCH: i32 = 120;
const LINES: i32 = 3;

fn event(flags: MOUSE_EVENT_FLAGS, data: i32) -> Result<()> {
    send(&[INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: data as u32,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }])
}

pub fn position() -> Result<(f64, f64)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.map_err(|e| anyhow!("cannot read the mouse position: {e}"))?;
    Ok((p.x as f64, p.y as f64))
}

/// To the exact pixel, then an input event that moves by nothing: apps that follow the input see
/// that the mouse is there.
fn place(x: f64, y: f64) -> Result<()> {
    unsafe { SetCursorPos(x.round() as i32, y.round() as i32) }
        .map_err(|e| anyhow!("cannot move the mouse: {e}"))?;
    event(MOUSEEVENTF_MOVE, 0)
}

pub fn move_to(x: f64, y: f64) -> Result<()> {
    place(x, y)?;
    sleep(Duration::from_millis(20));
    Ok(())
}

/// The events are of the physical buttons: with the buttons swapped the main one is the right.
fn events_of(button: Button) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    match (button, swapped) {
        (Button::Left, false) | (Button::Right, true) => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        (Button::Right, false) | (Button::Left, true) => {
            (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
        }
        (Button::Middle, _) => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    }
}

pub fn click(button: Button, count: u8, hold: &[String]) -> Result<()> {
    let (down, up) = events_of(button);
    press(hold)?;
    let result = (|| {
        for _ in 0..count.max(1) {
            event(down, 0)?;
            sleep(Duration::from_millis(15));
            event(up, 0)?;
            sleep(Duration::from_millis(50));
        }
        Ok(())
    })();
    release(hold)?;
    result
}

pub fn drag(from: (f64, f64), to: (f64, f64), hold: &[String]) -> Result<()> {
    let (down, up) = events_of(Button::Left);
    press(hold)?;
    let result = (|| {
        place(from.0, from.1)?;
        sleep(Duration::from_millis(50));
        event(down, 0)?;
        const STEPS: i32 = 20; // ~0.3 s, slow enough for a file to start a drag
        let moved = (1..=STEPS).try_for_each(|i| {
            let t = i as f64 / STEPS as f64;
            place(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)?;
            sleep(Duration::from_millis(15));
            Ok(())
        });
        // Also after an error: the button must not stay down.
        event(up, 0)?;
        moved
    })();
    release(hold)?;
    result
}

/// In whole notches: some apps ignore less than one.
pub fn scroll(dx: i32, dy: i32) -> Result<()> {
    for (lines, flags) in [(dy, MOUSEEVENTF_WHEEL), (dx, MOUSEEVENTF_HWHEEL)] {
        let notches = (lines.abs() + LINES - 1) / LINES;
        for _ in 0..notches {
            event(flags, NOTCH * lines.signum())?;
            sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}
