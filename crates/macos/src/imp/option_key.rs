//! The hold-to-talk key: the right Option key, watched in every app.

/// What the right Option key (hold to talk) is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKey {
    Down,
    Up,
    /// Another key, modifier or click while it is down: it is being used as a modifier.
    Other,
}

/// Whether a flagsChanged event is the right Option key, and if so whether it is now down. Read
/// from the device bit for the right Option key (NX_DEVICERALTKEYMASK), not the Option flag: that
/// one stays set while the left key is held, and the right key's release was missed.
pub fn right_option(key_code: u16, raw_flags: usize) -> Option<bool> {
    const RIGHT_OPTION: u16 = 61;
    const NX_DEVICERALTKEYMASK: usize = 0x40;
    (key_code == RIGHT_OPTION).then_some(raw_flags & NX_DEVICERALTKEYMASK != 0)
}

/// Calls `on` when the right Option key goes down or up, in any app, and when another key,
/// modifier or click comes while it is down: the hold-to-talk key. Right Option only (key code
/// 61): myDive's own synthetic keys use the left one (58), so a run never presses it. Needs
/// Accessibility, like the rest of myDive. Main thread only; the watch lasts as long as the app.
pub fn watch_right_option(on: impl Fn(OptionKey) + 'static) {
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
    use std::cell::Cell;
    use std::ptr::NonNull;
    let held = Cell::new(false);
    let seen = move |e: &NSEvent| {
        if e.r#type() == NSEventType::FlagsChanged
            && let Some(down) = right_option(e.keyCode(), e.modifierFlags().0)
        {
            if down != held.get() {
                held.set(down);
                on(if down { OptionKey::Down } else { OptionKey::Up });
            }
        } else if held.get() {
            on(OptionKey::Other);
        }
    };
    let seen = std::rc::Rc::new(seen);
    let mask = NSEventMask::FlagsChanged
        | NSEventMask::KeyDown
        | NSEventMask::LeftMouseDown
        | NSEventMask::RightMouseDown
        | NSEventMask::OtherMouseDown;
    // Global: other apps are active. Local: myDive itself is (the user clicked the orb).
    let global = {
        let seen = seen.clone();
        block2::RcBlock::new(move |e: NonNull<NSEvent>| seen(unsafe { e.as_ref() }))
    };
    let local = block2::RcBlock::new(move |e: NonNull<NSEvent>| -> *mut NSEvent {
        seen(unsafe { e.as_ref() });
        e.as_ptr()
    });
    let g = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global);
    let l = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) };
    std::mem::forget((g, l, global));
}

#[cfg(test)]
mod tests {
    use super::right_option;

    #[test]
    fn the_right_option_key_is_read_from_its_own_device_bit() {
        // Right Option down: the Option flag (0x80000) and its device bit (0x40).
        assert_eq!(right_option(61, 0x80040), Some(true));
        // Released while the left one (device bit 0x20) is still held: Option stays set.
        assert_eq!(right_option(61, 0x80020), Some(false));
        assert_eq!(right_option(61, 0x100), Some(false));
        // The left key is not the hold-to-talk key.
        assert_eq!(right_option(58, 0x80020), None);
    }
}
