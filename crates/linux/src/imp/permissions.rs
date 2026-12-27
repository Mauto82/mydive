//! Whether this process can see and drive the desktop, and what else is missing on it.

use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};
use x11rb::protocol::xtest::ConnectionExt as _;

use super::x::x;
use super::{bus, dialog, processes, window_list};

/// Named as on the Mac, where the user grants them. Here they say whether the X server takes the
/// input and gives the pictures.
#[derive(Debug, Clone, Copy)]
pub struct Permissions {
    pub accessibility: bool,
    pub screen_recording: bool,
}

pub fn permissions() -> Permissions {
    let Ok(x) = x() else {
        return Permissions {
            accessibility: false,
            screen_recording: false,
        };
    };
    let input = x
        .conn
        .xtest_get_version(2, 2)
        .ok()
        .and_then(|c| c.reply().ok());
    let picture = x
        .conn
        .get_image(ImageFormat::Z_PIXMAP, x.root, 0, 0, 1, 1, u32::MAX)
        .ok()
        .and_then(|c| c.reply().ok());
    Permissions {
        accessibility: input.is_some(),
        screen_recording: picture.is_some(),
    }
}

/// What this desktop lacks, each with what it costs and what to do about it. Empty when all is
/// there.
pub fn missing() -> Vec<String> {
    let mut out = Vec::new();
    if let Err(e) = x() {
        out.push(format!("no desktop to drive: {e:#}"));
        return out;
    }
    if !window_list::has_window_manager() {
        out.push(
            "no window manager that says which windows are open (EWMH): myDive cannot tell which \
             app is in front, and refuses to type. Start one, Openbox for example"
                .into(),
        );
    }
    if !bus::is_there() {
        out.push(
            "no accessibility bus: no list of controls, and no question before a button that \
             deletes, sends or pays. Install at-spi2-core and run inside the D-Bus session"
                .into(),
        );
    }
    if !processes::in_path(dialog::PROGRAM) {
        out.push(format!(
            "no {}, which asks the user: every question gets a no. Install it, or run with \
             --confirm none in a disposable machine",
            dialog::PROGRAM
        ));
    }
    out
}
