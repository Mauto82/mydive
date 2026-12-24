//! The two permissions myDive needs, for the process that runs it.

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// The permissions mydive needs, for the process that runs it (or the app that launched it).
#[derive(Debug, Clone, Copy)]
pub struct Permissions {
    pub accessibility: bool,
    pub screen_recording: bool,
}

pub fn permissions() -> Permissions {
    unsafe {
        Permissions {
            accessibility: AXIsProcessTrusted(),
            screen_recording: CGPreflightScreenCaptureAccess(),
        }
    }
}

/// Shows the system prompt for Screen Recording (once per app); returns whether it is granted.
pub fn request_screen_capture() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}
