//! The clipboard: what is on it, and whether it changed.

use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};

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
