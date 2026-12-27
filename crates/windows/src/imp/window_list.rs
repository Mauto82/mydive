//! The windows on the desktop, top to bottom: the one in front, the one at a point, whose they
//! are.

use mydive_core::platform::{WindowSig, bundle_name};
use mydive_core::ui::Elsewhere;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::Win32::UI::WindowsAndMessaging::{
    DC_HASDEFID, DM_GETDEFID, EnumChildWindows, EnumWindows, GA_ROOT, GA_ROOTOWNER, GWL_EXSTYLE,
    GetAncestor, GetClassNameW, GetDlgCtrlID, GetDlgItem, GetForegroundWindow, GetWindowLongW,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WS_EX_LAYERED, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WindowFromPoint,
};
use windows::core::BOOL;

use super::apps::Com;
use super::processes::exe_of;
use crate::os::RUN_DIALOG;
use mydive_core::region::Rect;

/// Holds the windows of packaged apps: the app itself is a window inside.
const FRAME_HOST: &str = "applicationframehost.exe";
/// What draws a classic console window.
const CONSOLE: &str = r"C:\Windows\System32\conhost.exe";
/// The window of a menu, a list or a tip that a new app (WinUI) opens. For UI Automation it is also
/// inside the window it belongs to.
pub const POPUP_HOST: &str = "Microsoft.UI.Content.PopupWindowSiteBridge";
/// The box of the Run dialog where the command goes.
const RUN_BOX: i32 = 12298;

unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
    // SAFETY: list is the Vec that windows_of passed, alive for the whole enumeration.
    unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
    true.into()
}

fn all() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut list as isize)) };
    list
}

fn children(hwnd: HWND) -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumChildWindows(Some(hwnd), Some(collect), LPARAM(&raw mut list as isize)) };
    list
}

/// The windows that can be seen, top to bottom.
pub fn on_screen() -> Vec<HWND> {
    all()
        .into_iter()
        .filter(|h| unsafe { IsWindowVisible(*h).as_bool() && !IsIconic(*h).as_bool() })
        .filter(|h| !cloaked(*h))
        .collect()
}

/// Every window with a title: minimised ones and those on other virtual desktops too.
pub fn titled() -> Vec<HWND> {
    all()
        .into_iter()
        .filter(|h| unsafe { IsWindowVisible(*h).as_bool() } && !title(*h).is_empty())
        .filter(|h| (!cloaked(*h) || other_desktop(*h)) && !is_shell(*h))
        .collect()
}

/// On another virtual desktop, or a suspended packaged app: there, but not shown.
fn cloaked(hwnd: HWND) -> bool {
    let mut v = 0u32;
    let ok = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut v).cast(), 4) };
    ok.is_ok() && v != 0
}

pub fn class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

fn style(hwnd: HWND) -> u32 {
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 }
}

pub fn is_opaque(hwnd: HWND) -> bool {
    style(hwnd) & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) == 0
}

/// The desktop with its icons, and the taskbars.
fn is_shell(hwnd: HWND) -> bool {
    matches!(
        class(hwnd).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// The window as it is drawn, without its shadow; as large as Windows says it can be with
/// `with_shadow`.
pub fn rect_of(hwnd: HWND, with_shadow: bool) -> Option<Rect> {
    let mut r = RECT::default();
    let drawn = !with_shadow
        && unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut r).cast(),
                size_of::<RECT>() as u32,
            )
        }
        .is_ok();
    if !drawn {
        unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    }
    let rect = Rect::new(r.left, r.top, r.right, r.bottom);
    (!rect.is_empty()).then_some(rect)
}

/// The window that gets the keys.
pub fn foreground() -> Option<HWND> {
    let h = unsafe { GetForegroundWindow() };
    (!h.is_invalid()).then_some(h)
}

/// The frontmost normal window: the one with the keys, else the first that is not the desktop, a
/// taskbar, or one that floats over the others.
pub fn front_window() -> Option<HWND> {
    if let Some(h) = foreground().filter(|h| !is_shell(*h)) {
        return Some(h);
    }
    on_screen()
        .into_iter()
        .find(|h| !is_shell(*h) && style(*h) & WS_EX_TOPMOST.0 == 0 && !title(*h).is_empty())
}

/// The first normal window that is not of process `pid`.
pub fn front_app_window(pid: u32) -> Option<HWND> {
    on_screen().into_iter().find(|h| {
        pid_of(*h) != pid
            && !is_shell(*h)
            && style(*h) & WS_EX_TOPMOST.0 == 0
            && !title(*h).is_empty()
    })
}

pub fn window_at(x: f64, y: f64) -> Option<HWND> {
    let at = POINT {
        x: x.round() as i32,
        y: y.round() as i32,
    };
    let h = unsafe { WindowFromPoint(at) };
    if h.is_invalid() {
        return None;
    }
    let root = unsafe { GetAncestor(h, GA_ROOT) };
    Some(if root.is_invalid() { h } else { root })
}

/// The path of the program a window belongs to: for a packaged app the app's own, not that of the
/// frame around it; for a console the console's, since Windows names the program running in it,
/// whichever that is; for the Run dialog a name of its own, since Explorer runs what is typed
/// there.
pub fn app_of(hwnd: HWND) -> Option<String> {
    if class(hwnd) == "ConsoleWindowClass" {
        return Some(CONSOLE.into());
    }
    let pid = pid_of(hwnd);
    let exe = exe_of(pid)?;
    match bundle_name(&exe).as_str() {
        FRAME_HOST => children(hwnd)
            .into_iter()
            .map(pid_of)
            .find(|p| *p != pid && *p != 0)
            .and_then(exe_of)
            .or(Some(exe)),
        "explorer.exe" if is_run_dialog(hwnd) => Some(format!("C:\\{RUN_DIALOG}")),
        _ => Some(exe),
    }
}

/// A window a process is shown in.
pub struct Screen {
    pub window: HWND,
    /// It is a terminal's, which Windows handed the console of the process to.
    pub terminal: bool,
}

/// The terminal that a console was handed to: the console's window never shows, and the terminal's
/// owns it.
pub fn terminal_of(console: HWND) -> Option<Screen> {
    if console.is_invalid() || class(console) != "PseudoConsoleWindow" {
        return None;
    }
    let owner = unsafe { GetAncestor(console, GA_ROOTOWNER) };
    (!owner.is_invalid() && owner != console).then_some(Screen {
        window: owner,
        terminal: true,
    })
}

/// The windows with a title that are process `pid`'s, minimised ones too. A console counts as the
/// first program's in it.
pub fn screens_of(pid: u32) -> Vec<Screen> {
    let screen = |h: HWND| {
        if class(h) == "PseudoConsoleWindow" {
            return terminal_of(h);
        }
        let shows = unsafe { IsWindowVisible(h) }.as_bool() && !title(h).is_empty();
        shows.then_some(Screen {
            window: h,
            terminal: false,
        })
    };
    let own = all().into_iter().filter(|h| pid_of(*h) == pid);
    own.filter_map(screen).collect()
}

/// For a test that fails on a machine nobody can look at.
#[cfg(test)]
pub fn print_all() {
    for h in all() {
        let owner = unsafe { GetAncestor(h, GA_ROOTOWNER) };
        let exe = super::processes::exe_of(pid_of(h)).unwrap_or_default();
        println!(
            "  {h:?} of {} {exe}: {} shown {} owner {owner:?}",
            pid_of(h),
            class(h),
            unsafe { IsWindowVisible(h) }.as_bool()
        );
    }
}

fn is_run_dialog(hwnd: HWND) -> bool {
    class(hwnd) == "#32770"
        && children(hwnd)
            .into_iter()
            .any(|c| unsafe { GetDlgCtrlID(c) } == RUN_BOX)
}

/// The window with the keys, and how many windows its app shows: a dialog is one more, also when
/// it has the title of the window under it.
pub fn signature() -> Option<WindowSig> {
    let hwnd = front_window()?;
    let pid = pid_of(hwnd);
    let windows = on_screen().into_iter().filter(|h| pid_of(*h) == pid);
    Some(WindowSig {
        pid: pid as i32,
        title: title(hwnd),
        sheets: windows.count() as u32,
    })
}

/// The button Return presses in a classic dialog when the focus is not on another one.
pub fn default_control(dialog: HWND) -> Option<HWND> {
    if class(dialog) != "#32770" {
        return None;
    }
    let mut answer = 0;
    unsafe {
        SendMessageTimeoutW(
            dialog,
            DM_GETDEFID,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut answer),
        )
    };
    if (answer >> 16) as u32 & 0xffff != DC_HASDEFID {
        return None;
    }
    unsafe { GetDlgItem(Some(dialog), (answer & 0xffff) as i32) }.ok()
}

/// A window and those of the same app over it, topmost first: an open menu, a list that dropped
/// down, a panel.
pub fn with_popups(hwnd: HWND) -> Vec<HWND> {
    let pid = pid_of(hwnd);
    let mut out: Vec<HWND> = on_screen()
        .into_iter()
        .take_while(|h| *h != hwnd)
        .filter(|h| pid_of(*h) == pid && !is_shell(*h) && rect_of(*h, false).is_some())
        // Alt shows a letter on each item of a new app's menu: every one is a window over it.
        .take(24)
        .collect();
    out.push(hwnd);
    out
}

/// The titled windows that do not show: minimised, or on another virtual desktop.
pub fn elsewhere() -> Vec<(HWND, Elsewhere)> {
    all()
        .into_iter()
        .filter(|h| unsafe { IsWindowVisible(*h).as_bool() } && !title(*h).is_empty())
        .filter_map(|h| {
            if other_desktop(h) {
                Some((h, Elsewhere::OtherDesktop))
            } else {
                let down = unsafe { IsIconic(h).as_bool() } && !cloaked(h);
                down.then_some((h, Elsewhere::Minimised))
            }
        })
        .collect()
}

/// A suspended packaged app is cloaked too, on this desktop.
fn other_desktop(hwnd: HWND) -> bool {
    if !cloaked(hwnd) {
        return false;
    }
    let _com = Com::start();
    let desktops: windows::core::Result<IVirtualDesktopManager> =
        unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) };
    desktops
        .and_then(|d| unsafe { d.IsWindowOnCurrentVirtualDesktop(hwnd) })
        .is_ok_and(|here| !here.as_bool())
}
