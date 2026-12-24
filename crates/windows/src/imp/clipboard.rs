//! The clipboard: what is on it, and whether it changed.

use std::thread::sleep;
use std::time::Duration;

use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_BITMAP, CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};

pub fn change_count() -> Option<i64> {
    // 0 when the session's clipboard cannot be read.
    match unsafe { GetClipboardSequenceNumber() } {
        0 => None,
        n => Some(n as i64),
    }
}

pub fn text() -> std::result::Result<String, Vec<String>> {
    // The app that copied may still hold it.
    let open = (0..10).any(|_| {
        let ok = unsafe { OpenClipboard(None) }.is_ok();
        if !ok {
            sleep(Duration::from_millis(20));
        }
        ok
    });
    if !open {
        return Err(vec!["something another app is holding".into()]);
    }
    let out = read();
    let _ = unsafe { CloseClipboard() };
    out
}

/// With the clipboard open.
fn read() -> std::result::Result<String, Vec<String>> {
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32) }.is_ok()
        && let Ok(data) = unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) }
    {
        let global = HGLOBAL(data.0);
        // SAFETY: the memory is the clipboard's, locked while it is read and as long as it says.
        unsafe {
            let units = GlobalSize(global) / 2;
            let start = GlobalLock(global) as *const u16;
            if !start.is_null() {
                let all = std::slice::from_raw_parts(start, units);
                let end = all.iter().position(|u| *u == 0).unwrap_or(units);
                let text = String::from_utf16_lossy(&all[..end]);
                let _ = GlobalUnlock(global);
                return Ok(text);
            }
        }
    }
    let mut kinds: Vec<String> = Vec::new();
    let mut format = unsafe { EnumClipboardFormats(0) };
    while format != 0 {
        let kind = match format as u16 {
            f if f == CF_HDROP.0 => "files",
            f if [CF_BITMAP.0, CF_DIB.0, CF_DIBV5.0].contains(&f) => "an image",
            _ => "other data",
        };
        if !kinds.iter().any(|k| k == kind) {
            kinds.push(kind.into());
        }
        format = unsafe { EnumClipboardFormats(format) };
    }
    if kinds.len() > 1 {
        kinds.retain(|k| k != "other data");
    }
    Err(kinds)
}
