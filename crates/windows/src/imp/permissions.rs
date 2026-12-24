//! Whether this process can reach the user's desktop.

use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, OpenInputDesktop,
};

/// Named as on the Mac, where they are two. Here both are one question: is the desktop that gets
/// the input this process's own, and not the lock screen or a session without a display.
#[derive(Debug, Clone, Copy)]
pub struct Permissions {
    pub accessibility: bool,
    pub screen_recording: bool,
}

pub fn permissions() -> Permissions {
    let desktop = unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) };
    let reached = desktop.is_ok();
    if let Ok(d) = desktop {
        let _ = unsafe { CloseDesktop(d) };
    }
    Permissions {
        accessibility: reached,
        screen_recording: reached,
    }
}
