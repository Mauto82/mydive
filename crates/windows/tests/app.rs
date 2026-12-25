//! The myDive app on a real Windows desktop: its windows, where they are and where they take
//! clicks. Only for a machine nobody is using, with a built app:
//! `cargo test -p mydive-windows --test app -- --ignored --nocapture`
//! with MYDIVE_APP set to mydive-app.exe and MYDIVE_DESKTOP_TEST to a folder for the pictures.
#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

use mydive_core::action::Button;
use mydive_core::platform::Platform;
use mydive_windows::WindowsPlatform;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, RegisterHotKey, UnregisterHotKey, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GWL_EXSTYLE, GetAncestor, GetForegroundWindow, GetWindowLongW,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    SPI_GETWORKAREA, SystemParametersInfoW, WM_CLOSE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WindowFromPoint,
};
use windows::core::BOOL;

const SETTINGS: &str = "myDive settings";
const ORB: &str = "myDive";

unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
    // SAFETY: list is the Vec that window passed, alive for the whole enumeration.
    unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
    true.into()
}

/// The app, ended with the test.
struct App(Child);

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn exe() -> PathBuf {
    std::env::var("MYDIVE_APP")
        .expect("this test takes over the desktop: set MYDIVE_APP on a spare machine")
        .into()
}

fn start() -> App {
    App(Command::new(exe()).spawn().unwrap())
}

impl App {
    /// Its window with this title, shown or not.
    fn window(&self, title: &str) -> Option<HWND> {
        let mut list: Vec<HWND> = Vec::new();
        let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut list as isize)) };
        list.into_iter().find(|h| {
            let (mut pid, mut buf) = (0, [0u16; 128]);
            unsafe { GetWindowThreadProcessId(*h, Some(&mut pid)) };
            let n = unsafe { GetWindowTextW(*h, &mut buf) } as usize;
            pid == self.0.id() && String::from_utf16_lossy(&buf[..n]) == title
        })
    }

    fn shown(&self, title: &str) -> Option<HWND> {
        self.window(title)
            .filter(|h| unsafe { IsWindowVisible(*h) }.as_bool())
    }
}

fn wait<T>(what: &str, mut seen: impl FnMut() -> Option<T>) -> T {
    let from = Instant::now();
    loop {
        if let Some(t) = seen() {
            println!("  {what}: after {} ms", from.elapsed().as_millis());
            return t;
        }
        assert!(from.elapsed() < Duration::from_secs(40), "no {what}");
        sleep(Duration::from_millis(100));
    }
}

fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r) }.unwrap();
    r
}

/// The window that a click at this point reaches.
fn under(x: i32, y: i32) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
}

/// Whether the orb is drawn around this point: its dark violet, beside the drawing in its middle.
/// Clicks do not tell: the app knows the right place even when the page draws it elsewhere.
fn orb_drawn(desk: &WindowsPlatform, x: i32, y: i32) -> bool {
    let img = desk.capture().unwrap();
    let violet = |(dx, dy): &(i32, i32)| {
        let p = img.get_pixel((x + dx) as u32, (y + dy) as u32).0;
        (20..65).contains(&p[0])
            && (20..60).contains(&p[1])
            && (45..100).contains(&p[2])
            && p[2] > p[0] + 15
    };
    let around = [
        (0, -18),
        (0, 18),
        (-14, -14),
        (14, -14),
        (-14, 14),
        (14, 14),
    ];
    around.iter().filter(|d| violet(d)).count() >= 4
}

fn picture(desk: &WindowsPlatform, name: &str) {
    sleep(Duration::from_millis(700));
    let dir = PathBuf::from(std::env::var("MYDIVE_DESKTOP_TEST").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let img = desk.capture().unwrap();
    img.save(dir.join(format!("app-{name}.png"))).unwrap();
}

#[test]
#[ignore = "takes over the desktop"]
fn the_app_opens_and_its_orb_works() {
    let desk = WindowsPlatform::new();
    let app = start();

    // The first time the settings open by themselves; the orb is there, and no taskbar button.
    let settings = wait("settings", || app.shown(SETTINGS));
    let orb = wait("orb", || app.shown(ORB));
    sleep(Duration::from_secs(4));
    picture(&desk, "first-time");
    let style = unsafe { GetWindowLongW(orb, GWL_EXSTYLE) } as u32;
    assert!(style & WS_EX_TOPMOST.0 != 0, "{style:x}");
    assert!(style & WS_EX_TOOLWINDOW.0 != 0, "{style:x}");
    assert!(style & WS_EX_APPWINDOW.0 == 0, "{style:x}");

    // Closing the settings leaves myDive running.
    unsafe { PostMessageW(Some(settings), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    wait("settings closed", || {
        app.shown(SETTINGS).is_none().then_some(())
    });
    assert!(app.shown(ORB).is_some());

    // The orb is in the work area, in the corner its window opens from.
    let mut work = RECT::default();
    let to = Some((&raw mut work).cast());
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, to, Default::default()) }.unwrap();
    let r = rect(orb);
    println!("  work area {work:?}, orb's window {r:?}");
    assert!(r.right <= work.right && r.bottom <= work.bottom);
    let at = (r.right - 44, r.bottom - 44);
    let empty = (r.left + 40, r.top + 40);

    // Clicks go through the empty part of its window, and reach the orb.
    desk.mouse_move(empty.0 as f64, empty.1 as f64).unwrap();
    wait("clicks through", || {
        (under(empty.0, empty.1) != orb).then_some(())
    });
    desk.mouse_move(at.0 as f64, at.1 as f64).unwrap();
    wait("clicks on the orb", || {
        (under(at.0, at.1) == orb).then_some(())
    });
    picture(&desk, "orb");

    // A click opens the field, with the keys.
    desk.click(Button::Left, 1, &[]).unwrap();
    wait("keys in the orb", || {
        (unsafe { GetForegroundWindow() } == orb).then_some(())
    });
    sleep(Duration::from_secs(1));
    desk.type_text("open the calculator @ 5%").unwrap();
    picture(&desk, "field");
    let view = desk.ui_view().unwrap();
    println!(
        "{}",
        view.controls
            .iter()
            .map(|c| format!("    {c:?}\n"))
            .collect::<String>()
    );
    let typed =
        |c: &mydive_core::ui::Control| format!("{c:?}").contains("open the calculator @ 5%");
    assert!(view.controls.iter().any(typed), "the text is not there");
    desk.key_combo(&["esc".into()]).unwrap();

    // The kill switch is taken, by the app.
    let keys = MOD_CONTROL | MOD_ALT;
    let free = unsafe { RegisterHotKey(None, 1, keys, VK_ESCAPE.0 as u32) };
    if free.is_ok() {
        let _ = unsafe { UnregisterHotKey(None, 1) };
        panic!("Ctrl+Alt+Esc is nobody's");
    }

    // Dragged by the disc on its rim, it goes where it is let go.
    let grip = view
        .controls
        .iter()
        .find(|c| c.label.contains("Move myDive"))
        .expect("no grip");
    let from = grip.center.expect("the grip has no place");
    desk.drag(from, (from.0 - 500.0, from.1 - 300.0), &[])
        .unwrap();
    sleep(Duration::from_secs(1));
    picture(&desk, "dragged");
    let left_at = rect(orb);
    println!("  from {r:?} to {left_at:?}");
    assert_ne!(r, left_at);

    // Started again, the first copy shows its settings and the second ends.
    let mut second = start();
    let ended = wait("the second copy's end", || second.0.try_wait().unwrap());
    assert!(ended.success());
    wait("settings again", || app.shown(SETTINGS));
    picture(&desk, "second-start");
    let at = (left_at.left + 44, left_at.bottom - 44);
    assert!(
        orb_drawn(&desk, at.0, at.1),
        "not drawn where it was let go"
    );
    drop(app);
    sleep(Duration::from_secs(1));

    // After a restart the orb is drawn where it was left, at the left end of its window (it opens
    // toward the middle of the display), and the settings stay closed.
    assert!(
        !orb_drawn(&desk, at.0, at.1),
        "the orb's colours without the orb"
    );
    desk.mouse_move(empty.0 as f64, empty.1 as f64).unwrap();
    for n in 1..=3 {
        let app = start();
        let orb = wait("orb after a restart", || app.shown(ORB));
        wait("the same place", || (rect(orb) == left_at).then_some(()));
        sleep(Duration::from_secs(3));
        assert!(app.shown(SETTINGS).is_none());
        picture(&desk, &format!("restarted-{n}"));
        assert!(orb_drawn(&desk, at.0, at.1), "drawn elsewhere, restart {n}");
        desk.mouse_move(at.0 as f64, at.1 as f64).unwrap();
        wait("clicks on the orb, there", || {
            (under(at.0, at.1) == orb).then_some(())
        });
        desk.mouse_move(empty.0 as f64, empty.1 as f64).unwrap();
    }
}
