//! Windows itself: the user's language, one myDive at a time, starting a program, a message.

use std::os::windows::process::CommandExt;
use std::process::Stdio;

use anyhow::Result;
use windows::Win32::Foundation::{
    CloseHandle, E_ACCESSDENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE,
};
use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW,
};
use windows::core::{HSTRING, PWSTR, w};

/// The first language Windows shows itself in ("it-IT"); empty if it does not say.
pub fn preferred_language() -> String {
    let (mut count, mut len) = (0u32, 0u32);
    let ask = |count: &mut u32, buf: Option<PWSTR>, len: &mut u32| unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, count, buf, len)
    };
    if ask(&mut count, None, &mut len).is_err() {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize];
    if ask(&mut count, Some(PWSTR(buf.as_mut_ptr())), &mut len).is_err() {
        return String::new();
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(0);
    String::from_utf16_lossy(&buf[..end])
}

/// Whether this is the user's only copy of the program called `name`. The first one runs `again`
/// each time another starts; the others are told no, and have nothing left to do but end.
pub fn only_one(name: &str, again: impl Fn() + Send + 'static) -> Result<bool> {
    let name = HSTRING::from(format!("Local\\{name}"));
    let event = unsafe { CreateEventW(None, false, false, &name) };
    let there = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // The first one runs as administrator and cannot be told.
    if event.as_ref().is_err_and(|e| e.code() == E_ACCESSDENIED) {
        return Ok(false);
    }
    let event = event?;
    if there {
        // This process has the user's click: the other may come to the front in its place.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        let told = unsafe { SetEvent(event) };
        let _ = unsafe { CloseHandle(event) };
        told?;
        return Ok(false);
    }
    let event = event.0 as usize;
    std::thread::spawn(move || {
        let event = HANDLE(event as *mut _);
        while unsafe { WaitForSingleObject(event, INFINITE) }.0 == 0 {
            again();
        }
    });
    Ok(true)
}

/// Starts a program as a click in File Explorer does: a child of the desktop and not of this
/// process, which can end with everything it started.
pub fn start_with_explorer(exe: &str) -> std::io::Result<()> {
    std::process::Command::new(explorer())
        .raw_arg(format!("\"{exe}\""))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// Windows' own, wherever the environment says that programs are.
fn explorer() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemWindowsDirectoryW(Some(&mut buf)) } as usize;
    format!("{}\\explorer.exe", String::from_utf16_lossy(&buf[..n]))
}

/// Says something in a dialog and waits for its OK.
pub fn tell(text: &str) {
    let style = MB_OK | MB_ICONWARNING | MB_SETFOREGROUND;
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("myDive"), style) };
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_second_copy_wakes_the_first() {
        let name = format!("mydive-test-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        assert!(only_one(&name, move || tx.send(()).unwrap()).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        for _ in 0..2 {
            assert!(!only_one(&name, || ()).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }

    #[test]
    fn windows_says_its_language() {
        let lang = preferred_language();
        assert!(lang.len() >= 2 && lang.is_ascii(), "{lang:?}");
    }
}
