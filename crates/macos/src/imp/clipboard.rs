//! The clipboard: what is on it, whether it changed, and pasting a text through it.

use std::time::Duration;

use anyhow::{Result, ensure};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSData, NSString};

/// How long the app has to read the clipboard after the paste keys: nothing says when it did.
const READ: Duration = Duration::from_secs(1);

/// Marks clipboard managers go by (nspasteboard.org): do not keep this.
const PASSING: [&str; 2] = [
    "org.nspasteboard.TransientType",
    "org.nspasteboard.ConcealedType",
];
/// What password managers mark a password with, and what a copy made on another device has.
const NOT_KEPT: [&str; 2] = [
    "org.nspasteboard.ConcealedType",
    "com.apple.is-remote-clipboard",
];

pub fn change_count() -> Option<i64> {
    Some(NSPasteboard::generalPasteboard().changeCount() as i64)
}

pub fn text() -> std::result::Result<String, Vec<String>> {
    let pb = NSPasteboard::generalPasteboard();
    if let Some(s) = pb.stringForType(unsafe { NSPasteboardTypeString }) {
        return Ok(s.to_string());
    }
    let kinds = pb
        .types()
        .map(|t| {
            t.iter()
                .take(3)
                .map(|k| k.to_string().rsplit('.').next().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default();
    Err(kinds)
}

/// Pastes `text` with `press` (the paste keys), then puts back what the clipboard held, once the
/// app is `ready` for more: a busy one has not read it yet.
pub fn paste(
    text: &str,
    press: impl FnOnce() -> Result<()>,
    ready: impl FnOnce() -> bool,
) -> Result<()> {
    paste_on(&NSPasteboard::generalPasteboard(), text, || {
        press()?;
        std::thread::sleep(READ);
        Ok(ready())
    })
}

fn paste_on(pb: &NSPasteboard, text: &str, press: impl FnOnce() -> Result<bool>) -> Result<()> {
    let held = Held::of(pb);
    pb.clearContents();
    let text = NSString::from_str(text);
    let ok = pb.setString_forType(&text, unsafe { NSPasteboardTypeString });
    for mark in PASSING {
        pb.setString_forType(&NSString::from_str(""), &NSString::from_str(mark));
    }
    let ours = pb.changeCount();
    let pressed = if ok { press() } else { Ok(true) };
    // Something copied meanwhile is newer than what was held.
    if pb.changeCount() == ours {
        if matches!(pressed, Ok(false)) {
            // Whatever it reads now, it must not be the user's.
            pb.clearContents();
        } else {
            held.put_back(pb);
        }
    }
    ensure!(ok, "the clipboard refused the text");
    ensure!(
        pressed?,
        "the app is busy and may not have taken the script: look at it before going on"
    );
    Ok(())
}

type Kind = (Retained<NSString>, Retained<NSData>);

/// Every item on the clipboard in every form it has: text, pictures, files.
struct Held(Vec<Vec<Kind>>);

impl Held {
    /// Nothing for a password, whose manager clears it only while it is the last thing copied: put
    /// back it would stay. Nothing for a copy from another device, which could take long to come.
    fn of(pb: &NSPasteboard) -> Self {
        let kept = !pb.types().is_some_and(|types| {
            types
                .iter()
                .any(|t| NOT_KEPT.contains(&t.to_string().as_str()))
        });
        let items = pb.pasteboardItems().filter(|_| kept);
        Self(items.map_or(Vec::new(), |items| {
            items
                .iter()
                .map(|item| {
                    let types = item.types();
                    types
                        .iter()
                        .filter_map(|t| Some((t.clone(), item.dataForType(&t)?)))
                        .collect()
                })
                .collect()
        }))
    }

    fn put_back(self, pb: &NSPasteboard) {
        pb.clearContents();
        let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = self
            .0
            .into_iter()
            .map(|kinds| {
                let item = NSPasteboardItem::new();
                for (kind, data) in kinds {
                    item.setData_forType(&data, &kind);
                }
                ProtocolObject::from_retained(item)
            })
            .collect();
        if !items.is_empty() {
            pb.writeObjects(&NSArray::from_retained_slice(&items));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str = "public.png";
    const FILE: &str = "public.file-url";

    fn put(pb: &NSPasteboard, items: &[&[(&str, &[u8])]]) {
        let data = |d: &[u8]| NSData::with_bytes(d);
        Held(
            items
                .iter()
                .map(|kinds| {
                    kinds
                        .iter()
                        .map(|(k, d)| (NSString::from_str(k), data(d)))
                        .collect()
                })
                .collect(),
        )
        .put_back(pb);
    }

    fn holds(pb: &NSPasteboard) -> Vec<Vec<(String, Vec<u8>)>> {
        let held = Held::of(pb).0;
        held.iter()
            .map(|kinds| {
                kinds
                    .iter()
                    .map(|(k, d)| (k.to_string(), d.to_vec()))
                    .collect()
            })
            .collect()
    }

    /// On a clipboard of its own, never the user's.
    #[test]
    fn what_was_there_comes_back_whatever_it_is() {
        let pb = NSPasteboard::pasteboardWithUniqueName();
        put(
            &pb,
            &[
                &[(PNG, b"picture"), ("public.utf8-plain-text", b"its name")],
                &[(FILE, b"file:///tmp/a.txt")],
            ],
        );
        let before = holds(&pb);
        assert_eq!(before.len(), 2);
        let mut seen = None;
        paste_on(&pb, "import bpy\n", || {
            seen = pb.stringForType(unsafe { NSPasteboardTypeString });
            Ok(true)
        })
        .unwrap();
        assert_eq!(seen.unwrap().to_string(), "import bpy\n");
        assert_eq!(holds(&pb), before);

        // The keys failed: it comes back all the same.
        assert!(paste_on(&pb, "x", || anyhow::bail!("no keys")).is_err());
        assert_eq!(holds(&pb), before);

        // The user copied something in between: that stays.
        paste_on(&pb, "x", || {
            put(&pb, &[&[("public.utf8-plain-text", b"newer")]]);
            Ok(true)
        })
        .unwrap();
        assert_eq!(holds(&pb)[0][0].1, b"newer");
        pb.clearContents();
    }

    #[test]
    fn an_app_too_busy_to_read_gets_nothing_of_the_users() {
        let pb = NSPasteboard::pasteboardWithUniqueName();
        put(&pb, &[&[("public.utf8-plain-text", b"private")]]);
        assert!(paste_on(&pb, "x", || Ok(false)).is_err());
        assert!(
            pb.stringForType(unsafe { NSPasteboardTypeString })
                .is_none()
        );
    }

    #[test]
    fn a_password_is_not_put_back() {
        let pb = NSPasteboard::pasteboardWithUniqueName();
        put(
            &pb,
            &[&[
                ("public.utf8-plain-text", b"secret"),
                ("org.nspasteboard.ConcealedType", b""),
            ]],
        );
        paste_on(&pb, "x", || Ok(true)).unwrap();
        assert!(
            pb.stringForType(unsafe { NSPasteboardTypeString })
                .is_none()
        );
        pb.clearContents();
    }
}
