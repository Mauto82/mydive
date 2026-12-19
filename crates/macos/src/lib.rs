//! macOS adapter for mydive-core: screen capture (xcap), input (CGEvent), the frontmost app and
//! window (CGWindowList, Accessibility), the clipboard (NSPasteboard).
//!
//! Needs two permissions for the process that runs mydive: Screen Recording and Accessibility.

#[cfg(target_os = "macos")]
mod imp;

#[cfg(target_os = "macos")]
pub use imp::{
    DialogConfirmer, MacPlatform, OptionKey, Permissions, cursor_in_window, float_everywhere,
    give_keys_to_front_app, left_mouse_down, orb_place, os_major, permissions, place_window,
    preferred_language, request_screen_capture, right_option, watch_right_option,
};
