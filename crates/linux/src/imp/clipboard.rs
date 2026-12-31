//! The clipboard: what is on it, and whether it changed. In X11 the text stays with the app that
//! copied it, which is asked for it each time.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, Once};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, Property, Window, WindowClass,
};
use x11rb::{COPY_DEPTH_FROM_PARENT, NONE};

use super::x::{X, connect};

/// How long the app that copied has to answer.
const PATIENCE: Duration = Duration::from_secs(1);
const TEXT_MAX: usize = 4 << 20;

/// -1 while nobody counts.
static CHANGES: AtomicI64 = AtomicI64::new(-1);

fn count_changes() -> Result<()> {
    let x = connect()?;
    x.conn.xfixes_query_version(5, 0)?.reply()?;
    let selection = x.atom("CLIPBOARD");
    let mask = SelectionEventMask::SET_SELECTION_OWNER
        | SelectionEventMask::SELECTION_WINDOW_DESTROY
        | SelectionEventMask::SELECTION_CLIENT_CLOSE;
    x.conn
        .xfixes_select_selection_input(x.root, selection, mask)?
        .check()?;
    CHANGES.store(0, Ordering::Relaxed);
    std::thread::spawn(move || {
        while let Ok(event) = x.conn.wait_for_event() {
            if matches!(event, Event::XfixesSelectionNotify(_)) {
                CHANGES.fetch_add(1, Ordering::Relaxed);
            }
        }
        CHANGES.store(-1, Ordering::Relaxed);
    });
    Ok(())
}

pub fn change_count() -> Option<i64> {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = count_changes();
    });
    match CHANGES.load(Ordering::Relaxed) {
        -1 => None,
        n => Some(n),
    }
}

/// A window to receive what is asked for: it has to be somebody's.
struct Asking {
    x: X,
    window: Window,
    /// "CLIPBOARD", or "PRIMARY".
    selection: &'static str,
}

impl Asking {
    fn new(selection: &'static str) -> Result<Self> {
        let x = connect()?;
        let window = x.conn.generate_id()?;
        let events = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        x.conn
            .create_window(
                COPY_DEPTH_FROM_PARENT,
                window,
                x.root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &events,
            )?
            .check()?;
        Ok(Self {
            x,
            window,
            selection,
        })
    }

    /// The next event of this kind, or an error when the app does not answer.
    fn wait<T>(&self, wanted: impl Fn(&Event) -> Option<T>) -> Result<T> {
        let t0 = Instant::now();
        while t0.elapsed() < PATIENCE {
            match self.x.conn.poll_for_event()? {
                Some(e) => {
                    if let Some(found) = wanted(&e) {
                        return Ok(found);
                    }
                }
                None => sleep(Duration::from_millis(3)),
            }
        }
        bail!("the app that copied does not answer")
    }

    /// The selection as this kind of data; `None` when it has no such kind, or is empty.
    fn get(&self, kind: &str) -> Result<Option<Vec<u8>>> {
        let (x, w) = (&self.x, self.window);
        let place = x.atom("MYDIVE_CLIPBOARD");
        x.conn.delete_property(w, place)?;
        x.conn
            .convert_selection(w, x.atom(self.selection), x.atom(kind), place, 0u32)?;
        x.conn.flush()?;
        let answer = self.wait(|e| match e {
            Event::SelectionNotify(n) if n.requestor == w => Some(n.property),
            _ => None,
        })?;
        if answer == NONE {
            return Ok(None);
        }
        let read = || -> Result<_> {
            Ok(x.conn
                .get_property(true, w, place, AtomEnum::ANY, 0, u32::MAX / 4)?
                .reply()?)
        };
        // Anything still here is from before: a long text comes in pieces, each a new property.
        let first = read()?;
        if first.type_ != x.atom("INCR") {
            return Ok(Some(first.value));
        }
        x.conn.flush()?;
        let mut all = Vec::new();
        while all.len() < TEXT_MAX {
            self.wait(|e| match e {
                Event::PropertyNotify(p) if p.atom == place && p.state == Property::NEW_VALUE => {
                    Some(())
                }
                _ => None,
            })?;
            let piece = read()?;
            x.conn.flush()?;
            if piece.value.is_empty() {
                break;
            }
            all.extend(piece.value);
        }
        Ok(Some(all))
    }
}

pub fn text() -> std::result::Result<String, Vec<String>> {
    read("CLIPBOARD")
}

/// The text selected last, in any window: a click with the middle button pastes it.
pub fn selected() -> Option<String> {
    read("PRIMARY").ok()
}

fn read(selection: &'static str) -> std::result::Result<String, Vec<String>> {
    // One question at a time.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let silent = |_| vec!["something its app does not hand over".to_string()];
    let asking = Asking::new(selection).map_err(silent)?;
    let kinds = asking.get("TARGETS").map_err(silent)?.unwrap_or_default();
    let names: Vec<String> = kinds
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_ne_bytes(*b))
        .map(|a| asking.x.atom_name(a))
        .collect();
    let has = |start: &str| names.iter().any(|n| n.starts_with(start));
    // An app that does not say what it has is asked for text; one that does is believed, since
    // some hand over a picture's bytes as text.
    let text = ["UTF8_STRING", "STRING", "TEXT", "text/plain"];
    if (names.is_empty() || text.iter().any(|t| has(t)))
        && let Some(text) = asking.get("UTF8_STRING").map_err(silent)?
    {
        return Ok(String::from_utf8_lossy(&text).into_owned());
    }
    let mut out = Vec::new();
    if has("text/uri-list") || has("x-special/") {
        out.push("files".to_string());
    }
    if has("image/") {
        out.push("an image".to_string());
    }
    if out.is_empty() && !names.is_empty() {
        out.push("other data".to_string());
    }
    Err(out)
}
