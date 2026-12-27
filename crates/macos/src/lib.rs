//! macOS adapter for mydive-core: screen capture (xcap), input (CGEvent), the frontmost app and
//! window (CGWindowList, Accessibility), the clipboard (NSPasteboard).
//!
//! Needs two permissions for the process that runs mydive: Screen Recording and Accessibility.

#[cfg(target_os = "macos")]
mod imp;
mod os;

pub use os::MACOS;

#[cfg(target_os = "macos")]
pub use imp::{
    DialogConfirmer, Input, KeepAwake, MacPlatform, OptionKey, Permissions, ancestors, apps_in,
    audio_inputs, center_window_at, cursor_in_window, drag_window, exe_of, float_everywhere,
    give_keys_to_front_app, left_mouse_down, orb_place, os_major, permissions, place_window,
    point_in_window, preferred_language, request_screen_capture, right_option, run_main_loop_until,
    watch_right_option,
};

/// What to do when `permissions` misses one.
pub const PERMISSIONS_HELP: &str = "grant them in System Settings > Privacy & Security to the app \
that runs myDive (your terminal), then restart it";
