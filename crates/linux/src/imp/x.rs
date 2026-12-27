//! The connection to the X server, shared by the modules that ask it something.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use anyhow::{Result, bail};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xinput::ConnectionExt as _;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

pub struct X {
    pub conn: RustConnection,
    pub root: Window,
    atoms: Mutex<HashMap<String, Atom>>,
}

const WAYLAND: &str = "this is a Wayland session, which keeps each program out of the others: \
myDive needs an X11 one. Choose the X11 (Xorg) session at login";

/// The server that `DISPLAY` names. Asked again after a failure: the session may start later.
pub fn x() -> Result<&'static X> {
    static X11: OnceLock<X> = OnceLock::new();
    static TRYING: Mutex<()> = Mutex::new(());
    if let Some(x) = X11.get() {
        return Ok(x);
    }
    let _one = TRYING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(x) = X11.get() {
        return Ok(x);
    }
    let x = connect()?;
    Ok(X11.get_or_init(|| x))
}

/// A connection of its own, for a module that waits for events.
pub fn connect() -> Result<X> {
    let (conn, screen) = match x11rb::connect(None) {
        Ok(c) => c,
        Err(_) if std::env::var_os("WAYLAND_DISPLAY").is_some() => bail!(WAYLAND),
        Err(e) => bail!(
            "cannot reach the X server of DISPLAY={}: {e}",
            std::env::var("DISPLAY").unwrap_or_default()
        ),
    };
    let root = conn.setup().roots[screen].root;
    let x = X {
        conn,
        root,
        atoms: Mutex::default(),
    };
    // Judged by the server and not by the variables: a virtual display started from a Wayland
    // session is a real X11 one.
    if x.is_xwayland() {
        bail!(WAYLAND);
    }
    Ok(x)
}

impl X {
    /// Xwayland shows a Wayland desktop's X11 windows only: a picture of its root is black, and
    /// its input reaches no other window.
    fn is_xwayland(&self) -> bool {
        // The extension says so since 2023; before, the names of the outputs, or of its mouse and
        // keyboard ("xwayland-pointer:13").
        let devices = || {
            let all = self.conn.xinput_list_input_devices().ok()?.reply().ok()?;
            let own = |n: &x11rb::protocol::xproto::Str| n.name.starts_with(b"xwayland-");
            Some(all.names.iter().any(own))
        };
        self.has("XWAYLAND")
            || devices().unwrap_or(false)
            || self
                .conn
                .randr_get_monitors(self.root, true)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|r| {
                    r.monitors
                        .iter()
                        .any(|m| self.atom_name(m.name).starts_with("XWAYLAND"))
                })
    }

    pub fn has(&self, extension: &'static str) -> bool {
        self.conn
            .extension_information(extension)
            .is_ok_and(|e| e.is_some())
    }

    pub fn atom(&self, name: &str) -> Atom {
        let mut atoms = self.atoms.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(a) = atoms.get(name) {
            return *a;
        }
        let made = self
            .conn
            .intern_atom(false, name.as_bytes())
            .ok()
            .and_then(|c| c.reply().ok());
        let Some(made) = made else {
            return 0;
        };
        atoms.insert(name.into(), made.atom);
        made.atom
    }

    pub fn atom_name(&self, atom: Atom) -> String {
        self.conn
            .get_atom_name(atom)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.name).into_owned())
            .unwrap_or_default()
    }

    /// A window's property as numbers: windows, atoms, counts.
    pub fn numbers(&self, window: Window, name: &str) -> Vec<u32> {
        self.conn
            .get_property(false, window, self.atom(name), AtomEnum::ANY, 0, 1 << 16)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    /// A window's property as bytes; empty when it has none.
    pub fn bytes(&self, window: Window, name: &str) -> Vec<u8> {
        self.conn
            .get_property(false, window, self.atom(name), AtomEnum::ANY, 0, 1 << 16)
            .ok()
            .and_then(|c| c.reply().ok())
            .filter(|r| r.format == 8)
            .map(|r| r.value)
            .unwrap_or_default()
    }
}
