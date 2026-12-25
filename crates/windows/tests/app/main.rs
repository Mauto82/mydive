//! The myDive app on a real Windows desktop. Only for a machine nobody is using, with a built app:
//! `cargo test -p mydive-windows --test app -- --ignored --nocapture --test-threads=1 open::`
//! and then `tasks::` and `claude::`, with MYDIVE_APP set to mydive-app.exe and
//! MYDIVE_DESKTOP_TEST to a folder for the pictures.
#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

use image::RgbaImage;
use mydive_core::platform::Platform;
use mydive_windows::WindowsPlatform;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GetAncestor, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, PostMessageW, WM_CLOSE, WindowFromPoint,
};
use windows::core::BOOL;

mod claude;
mod model;
mod open;
mod orb;
mod tasks;

use orb::Orb;

const SETTINGS: &str = "myDive settings";
const ORB: &str = "myDive";

unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
    // SAFETY: list is the Vec that window passed, alive for the whole enumeration.
    unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
    true.into()
}

/// The app, ended with the test.
struct App(Child);

/// An app that something else started: the relay.
struct Found(u32);

impl Drop for Found {
    fn drop(&mut self) {
        let pid = self.0.to_string();
        let _ = Command::new("taskkill").args(["/f", "/pid", &pid]).status();
    }
}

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

/// The window with this title, shown or not, of a process this accepts.
fn window(title: &str, of: impl Fn(u32) -> bool) -> Option<(HWND, u32)> {
    let mut list: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut list as isize)) };
    list.into_iter().find_map(|h| {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        (of(pid) && title_of(h) == title).then_some((h, pid))
    })
}

fn title_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Whether Notepad is open: its window has its name, whatever the note.
fn notepad_open() -> bool {
    let mut list: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut list as isize)) };
    list.into_iter()
        .any(|h| visible(h) && title_of(h).ends_with("- Notepad"))
}

fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h) }.as_bool()
}

impl App {
    fn shown(&self, title: &str) -> Option<HWND> {
        window(title, |pid| pid == self.0.id())
            .map(|(h, _)| h)
            .filter(|h| visible(*h))
    }

    /// Its orb, ready for a click, and nothing else of the app's on the screen.
    fn ready(&self) -> Orb {
        let orb = wait("orb", || self.shown(ORB));
        sleep(Duration::from_secs(3));
        if let Some(settings) = self.shown(SETTINGS) {
            let _ = unsafe { PostMessageW(Some(settings), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        Orb::new(orb)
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
        // Its window can reach out of the screen.
        let (Ok(x), Ok(y)) = (u32::try_from(x + dx), u32::try_from(y + dy)) else {
            return false;
        };
        let Some(p) = img.get_pixel_checked(x, y).map(|p| p.0) else {
            return false;
        };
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

/// The average colour of the orb's middle in a picture of the desktop, whatever its size.
fn colour_at(img: &RgbaImage, desk: &WindowsPlatform, at: (i32, i32)) -> [i32; 3] {
    let scale = img.width() as f64 / desk.screen_size().unwrap().0;
    let (mut sum, mut n) = ([0i64; 3], 0);
    for dx in -20..20 {
        for dy in -20..20 {
            let to = |v: i32| (v as f64 * scale) as u32;
            let p = img.get_pixel(to(at.0 + dx), to(at.1 + dy)).0;
            (0..3).for_each(|c| sum[c] += p[c] as i64);
            n += 1;
        }
    }
    sum.map(|s| (s / n) as i32)
}

/// A model's picture has something else where the user's screen has the orb: what is behind it, not
/// the grey a window that is kept out is painted with.
fn orb_only_on_screen(
    seen: &RgbaImage,
    screen: &RgbaImage,
    desk: &WindowsPlatform,
    orb: (i32, i32),
) {
    let (model, user) = (colour_at(seen, desk, orb), colour_at(screen, desk, orb));
    println!("  at the orb's place {model:?}, on the screen {user:?}");
    let apart: i32 = (0..3).map(|c| (model[c] - user[c]).abs()).sum();
    assert!(apart > 60, "the orb is in the picture");
    let grey = model.iter().all(|c| (c - 128).abs() <= 4);
    assert!(!grey, "a grey window is in the picture");
}

fn picture(desk: &WindowsPlatform, name: &str) {
    sleep(Duration::from_millis(700));
    let dir = PathBuf::from(std::env::var("MYDIVE_DESKTOP_TEST").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let img = desk.capture().unwrap();
    img.save(dir.join(format!("app-{name}.png"))).unwrap();
}
