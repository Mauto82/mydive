//! Linux adapter for mydive-core, X11 only: screen capture and input through the X server, windows
//! through the window manager's hints (EWMH), controls through the accessibility bus (AT-SPI).
//!
//! No permission is needed: every program of an X session sees and drives all of it. Wayland is
//! refused with a message, since it keeps one program out of the others.

mod binding;
mod desktop_entry;
mod mime;
mod os;

#[cfg(target_os = "linux")]
mod imp;

pub use os::LINUX;

#[cfg(target_os = "linux")]
pub use imp::{
    DialogConfirmer, LinuxPlatform, Permissions, missing, permissions, run_main_loop_until,
};

/// What to do when `permissions` misses one.
pub const PERMISSIONS_HELP: &str = "run it inside an X11 session, with DISPLAY set to it: a \
Wayland session does not work, choose the X11 (Xorg) one at login";
