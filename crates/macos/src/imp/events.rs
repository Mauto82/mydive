//! Synthetic events, as the keyboard and the mouse post them.

use anyhow::{Result, anyhow};
use core_graphics::event::{CGEvent, CGEventTapLocation};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

pub fn source() -> Result<CGEventSource> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|_| anyhow!("cannot create a CGEventSource"))
}

pub fn post(ev: CGEvent) {
    ev.post(CGEventTapLocation::HID);
}
