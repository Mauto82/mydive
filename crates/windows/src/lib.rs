//! Windows adapter for mydive-core: screen capture (GDI), input (SendInput), the frontmost app and
//! window, the clipboard, apps by the names the Start menu shows.
//!
//! No permission is needed, but the process must be on the user's desktop (not a service, not a
//! locked session), and windows that run as administrator ignore its input unless it does too.

mod manifest;
mod orb;
mod os;
mod panes;
mod region;

#[cfg(windows)]
mod imp;

pub use os::WINDOWS;

#[cfg(windows)]
pub use imp::{
    DialogConfirmer, Permissions, WindowsPlatform, ancestors, apps_in, center_window_at,
    cursor_in_window, drag_window, exe_of, float_everywhere, give_keys_to_front_app,
    left_mouse_down, let_clicks_through, only_one, orb_place, permissions, place_window,
    point_in_window, preferred_language, run_main_loop_until,
};

/// What to do when [`permissions`] misses one.
pub const PERMISSIONS_HELP: &str = "run it in the session whose desktop you see, unlocked: not as \
a service, not over SSH";
