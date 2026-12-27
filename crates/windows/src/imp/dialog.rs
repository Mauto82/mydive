//! The yes or no question to the user, as a native dialog.

use std::sync::mpsc;
use std::time::Duration;

use mydive_core::Notice;
use mydive_core::executor::Confirmer;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, IDOK, MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL, MB_SETFOREGROUND,
    MB_TOPMOST, MessageBoxW, PostMessageW, WM_CLOSE,
};
use windows::core::{BOOL, HSTRING, w};

const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct DialogConfirmer {
    /// Waits for an answer as long as it takes, for a run that works alone.
    pub until_back: bool,
}

impl DialogConfirmer {
    fn patience(&self) -> Duration {
        if self.until_back {
            Duration::from_secs(30 * 24 * 3600)
        } else {
            PATIENCE
        }
    }
}

unsafe extern "system" fn close(hwnd: HWND, _: LPARAM) -> BOOL {
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    true.into()
}

/// Cancel is the default button, and no answer in time is a no: the dialog is then closed, which
/// for one with a Cancel button is the same as pressing it.
fn dialog(text: &str, patience: Duration) -> bool {
    let text: String = text.chars().take(1200).collect();
    let (thread_tx, thread_rx) = mpsc::channel();
    let (answer_tx, answer_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = thread_tx.send(unsafe { GetCurrentThreadId() });
        let answer = unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(text),
                w!("myDive"),
                MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND,
            )
        };
        let _ = answer_tx.send(answer == IDOK);
    });
    if let Ok(yes) = answer_rx.recv_timeout(patience) {
        return yes;
    }
    if let Ok(thread) = thread_rx.recv() {
        let _ = unsafe { EnumThreadWindows(thread, Some(close), LPARAM(0)) };
    }
    false
}

impl Confirmer for DialogConfirmer {
    fn confirm(&self, what: &str) -> bool {
        dialog(
            &format!("myDive wants to run:\n\n{what}\n\nOK lets it."),
            self.patience(),
        )
    }

    fn ask(&self, question: &Notice) -> bool {
        dialog(&question.text, self.patience())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "shows a dialog"]
    fn no_answer_is_a_no_and_closes_the_dialog() {
        let t0 = std::time::Instant::now();
        assert!(!dialog("nobody answers", Duration::from_secs(1)));
        assert!(t0.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(500));
        let open = crate::imp::window_list::titled();
        assert!(
            !open
                .into_iter()
                .any(|h| crate::imp::window_list::title(h) == "myDive")
        );
    }
}
