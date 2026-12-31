//! The mouse: moving, clicking, dragging and scrolling.

use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context, Result};
use mydive_core::action::Button;
use x11rb::protocol::xproto::ConnectionExt as _;

use super::keyboard::{MOTION, PRESS, RELEASE, fake, press, release};
use super::x::x;

/// The lines one notch of the wheel scrolls in most toolkits.
const LINES: i32 = 3;
const BUTTON: u8 = 2;

fn button_event(button: u8, down: bool) -> Result<()> {
    fake(if down { PRESS } else { RELEASE } + BUTTON, button, 0, 0)
}

pub fn position() -> Result<(f64, f64)> {
    let x = x()?;
    let at = x
        .conn
        .query_pointer(x.root)?
        .reply()
        .context("cannot read the mouse position")?;
    Ok((at.root_x as f64, at.root_y as f64))
}

fn place(px: f64, py: f64) -> Result<()> {
    fake(MOTION, 0, px.round() as i16, py.round() as i16)
}

pub fn move_to(px: f64, py: f64) -> Result<()> {
    place(px, py)?;
    sleep(Duration::from_millis(20));
    Ok(())
}

/// The physical button that does what is asked: with the buttons swapped for a left hand, the main
/// one is the third.
fn physical(button: Button) -> Result<u8> {
    let wanted = match button {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
    };
    let map = x()?.conn.get_pointer_mapping()?.reply()?.map;
    let at = map.iter().position(|m| *m == wanted);
    Ok(at.map_or(wanted, |i| i as u8 + 1))
}

pub fn click(button: Button, count: u8, hold: &[String]) -> Result<()> {
    let button = physical(button)?;
    let held = press(hold)?;
    let result = (|| {
        for _ in 0..count.max(1) {
            button_event(button, true)?;
            sleep(Duration::from_millis(15));
            button_event(button, false)?;
            sleep(Duration::from_millis(50));
        }
        Ok(())
    })();
    release(&held)?;
    result
}

pub fn drag(from: (f64, f64), to: (f64, f64), hold: &[String]) -> Result<()> {
    let button = physical(Button::Left)?;
    let held = press(hold)?;
    let result = (|| {
        place(from.0, from.1)?;
        sleep(Duration::from_millis(50));
        button_event(button, true)?;
        const STEPS: i32 = 20; // ~0.3 s, slow enough for a file to start a drag
        let moved = (1..=STEPS).try_for_each(|i| {
            sleep(Duration::from_millis(15));
            let t = i as f64 / STEPS as f64;
            place(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
        });
        // Where it is dropped has to see it first.
        sleep(Duration::from_millis(60));
        // Also after an error: the button must not stay down.
        button_event(button, false)?;
        moved
    })();
    release(&held)?;
    result
}

/// In whole notches, which are clicks of buttons 4 to 7: up, down, left, right.
pub fn scroll(dx: i32, dy: i32) -> Result<()> {
    for (lines, forward, back) in [(dy, 4, 5), (dx, 7, 6)] {
        let notches = (lines.abs() + LINES - 1) / LINES;
        let button = if lines > 0 { forward } else { back };
        for _ in 0..notches {
            button_event(button, true)?;
            button_event(button, false)?;
            sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}
