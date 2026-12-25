//! The windows of this very process (the orb, guide mode's ring, the settings), left out of a
//! picture: what is behind them shows, as on the Mac.

use std::sync::{Mutex, MutexGuard};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

use super::window_list;

/// One picture at a time: the end of one would put the windows back in the other.
static TURN: Mutex<()> = Mutex::new(());

/// The windows are out of every picture until this is dropped.
pub struct LeftOut {
    windows: Vec<HWND>,
    _turn: MutexGuard<'static, ()>,
}

impl LeftOut {
    pub fn now() -> Self {
        let turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let me = std::process::id();
        let windows: Vec<HWND> = window_list::on_screen()
            .into_iter()
            .filter(|h| window_list::pid_of(*h) == me)
            // One that Windows does not let out is painted over like any other.
            .filter(|h| unsafe { SetWindowDisplayAffinity(*h, WDA_EXCLUDEFROMCAPTURE) }.is_ok())
            .collect();
        if !windows.is_empty() {
            // The screen is drawn anew without them: at the next frame, or the one after.
            for _ in 0..2 {
                let _ = unsafe { DwmFlush() };
            }
        }
        Self {
            windows,
            _turn: turn,
        }
    }

    pub fn has(&self, window: HWND) -> bool {
        self.windows.contains(&window)
    }
}

impl Drop for LeftOut {
    fn drop(&mut self) {
        for h in &self.windows {
            let _ = unsafe { SetWindowDisplayAffinity(*h, WDA_NONE) };
        }
    }
}
