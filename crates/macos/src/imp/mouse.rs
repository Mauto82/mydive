//! The mouse: moving, clicking, dragging and scrolling.

use std::thread::sleep;
use std::time::Duration;

use anyhow::{Result, anyhow};
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventType, CGMouseButton, EventField, ScrollEventUnit,
};
use core_graphics::geometry::CGPoint;
use mydive_core::action::Button;

use super::events::{post, source};
use super::keyboard::{mods_down, mods_up};

fn mouse_event(
    kind: CGEventType,
    at: CGPoint,
    button: CGMouseButton,
    clicks: i64,
    flags: CGEventFlags,
) -> Result<()> {
    let ev = CGEvent::new_mouse_event(source()?, kind, at, button)
        .map_err(|_| anyhow!("mouse event"))?;
    if clicks > 0 {
        ev.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, clicks);
    }
    ev.set_flags(flags);
    post(ev);
    Ok(())
}

fn cursor() -> Result<CGPoint> {
    Ok(CGEvent::new(source()?)
        .map_err(|_| anyhow!("cannot read the mouse position"))?
        .location())
}

pub fn position() -> Result<(f64, f64)> {
    let p = cursor()?;
    Ok((p.x, p.y))
}

pub fn move_to(x: f64, y: f64) -> Result<()> {
    mouse_event(
        CGEventType::MouseMoved,
        CGPoint::new(x, y),
        CGMouseButton::Left,
        0,
        CGEventFlags::CGEventFlagNull,
    )?;
    sleep(Duration::from_millis(20));
    Ok(())
}

pub fn click(button: Button, count: u8, hold: &[String]) -> Result<()> {
    let at = cursor()?;
    let (down, up, b) = match button {
        Button::Left => (
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGMouseButton::Left,
        ),
        Button::Right => (
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGMouseButton::Right,
        ),
        Button::Middle => (
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseUp,
            CGMouseButton::Center,
        ),
    };
    let flags = mods_down(hold)?;
    let result = (|| {
        for n in 1..=count.max(1) as i64 {
            mouse_event(down, at, b, n, flags)?;
            sleep(Duration::from_millis(15));
            mouse_event(up, at, b, n, flags)?;
            sleep(Duration::from_millis(50));
        }
        Ok(())
    })();
    mods_up(hold)?;
    result
}

pub fn drag(from: (f64, f64), to: (f64, f64), hold: &[String]) -> Result<()> {
    let flags = mods_down(hold)?;
    let result = (|| {
        let start = CGPoint::new(from.0, from.1);
        mouse_event(
            CGEventType::MouseMoved,
            start,
            CGMouseButton::Left,
            0,
            flags,
        )?;
        sleep(Duration::from_millis(50));
        mouse_event(
            CGEventType::LeftMouseDown,
            start,
            CGMouseButton::Left,
            1,
            flags,
        )?;
        const STEPS: i32 = 20; // ~0.3 s, slow enough for Finder to start a drag
        for i in 1..=STEPS {
            let t = i as f64 / STEPS as f64;
            let p = CGPoint::new(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            mouse_event(
                CGEventType::LeftMouseDragged,
                p,
                CGMouseButton::Left,
                0,
                flags,
            )?;
            sleep(Duration::from_millis(15));
        }
        mouse_event(
            CGEventType::LeftMouseUp,
            CGPoint::new(to.0, to.1),
            CGMouseButton::Left,
            1,
            flags,
        )
    })();
    mods_up(hold)?;
    result
}

pub fn scroll(dx: i32, dy: i32) -> Result<()> {
    // In chunks of up to 10 lines: one huge event gets accelerated unpredictably.
    let (mut x, mut y) = (dx, dy);
    while x != 0 || y != 0 {
        let (cx, cy) = (x.clamp(-10, 10), y.clamp(-10, 10));
        let ev = CGEvent::new_scroll_event(source()?, ScrollEventUnit::LINE, 2, cy, cx, 0)
            .map_err(|_| anyhow!("scroll event"))?;
        post(ev);
        x -= cx;
        y -= cy;
        sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Whether the left mouse button is down now, anywhere: the end of a window drag.
pub fn left_mouse_down() -> bool {
    objc2_app_kit::NSEvent::pressedMouseButtons() & 1 != 0
}
