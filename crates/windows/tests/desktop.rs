//! Drives a real Windows desktop: opens apps, types, clicks. Only for a machine nobody is using
//! (the CI's, a virtual machine), one test at a time:
//! `cargo test -p mydive-windows --test desktop -- --ignored --test-threads=1 --nocapture`
//! with MYDIVE_DESKTOP_TEST set to a folder for the pictures.
#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::sleep;
use std::time::{Duration, Instant};

use image::RgbaImage;
use mydive_core::action::{Action, ActionResult, Button, Direction, PlannedAction, Point};
use mydive_core::executor::{ConfirmMode, DenyAll, Executor, ExecutorOptions, TakeoverMode};
use mydive_core::platform::{Platform, bundle_name};
use mydive_core::{Screen, os::Os};
use mydive_windows::{WindowsPlatform, permissions};

fn folder() -> PathBuf {
    let dir = std::env::var("MYDIVE_DESKTOP_TEST")
        .expect("this test takes over the desktop: set MYDIVE_DESKTOP_TEST on a spare machine");
    std::fs::create_dir_all(&dir).unwrap();
    dir.into()
}

fn save(name: &str, img: &RgbaImage) {
    img.save(folder().join(format!("{name}.png"))).unwrap();
}

struct Desk {
    platform: Arc<dyn Platform>,
    ex: Executor,
}

impl Desk {
    fn new() -> Self {
        folder();
        let platform: Arc<dyn Platform> = Arc::new(WindowsPlatform::new());
        let screen = Screen::new(platform.clone(), 1280).unwrap();
        let opts = ExecutorOptions {
            confirm: ConfirmMode::Risky,
            takeover: TakeoverMode::Batch,
            ..ExecutorOptions::default()
        };
        let stop = Arc::new(AtomicBool::new(false));
        let ex = Executor::new(platform.clone(), screen, opts, Arc::new(DenyAll), stop).unwrap();
        Self { platform, ex }
    }

    fn act(&mut self, action: Action) -> ActionResult {
        let r = self
            .ex
            .execute(&PlannedAction {
                id: "t".into(),
                action,
            })
            .expect("the run was stopped");
        println!("  {} {}", if r.ok { "ok " } else { "ERR" }, r.text);
        r
    }

    fn must(&mut self, action: Action) -> String {
        let r = self.act(action);
        assert!(r.ok, "{}", r.text);
        r.text
    }

    fn open(&mut self, app: &str) -> ActionResult {
        self.act(Action::OpenApp { app: app.into() })
    }

    fn key(&mut self, combo: &str) -> ActionResult {
        self.act(Action::Key {
            combo: combo.into(),
            repeat: 1,
        })
    }

    fn type_text(&mut self, text: &str) -> ActionResult {
        self.act(Action::Type { text: text.into() })
    }

    fn front(&self) -> String {
        self.platform
            .front_app()
            .map(|p| bundle_name(&p))
            .unwrap_or_default()
    }

    /// The text of the document in front, through the clipboard.
    fn document(&mut self) -> String {
        assert!(self.key("ctrl+a").ok);
        let copied = self.key("ctrl+c");
        assert!(copied.ok, "{}", copied.text);
        sleep(Duration::from_millis(200));
        let text = self.platform.clipboard_text().unwrap_or_default();
        text.replace("\r\n", "\n").replace('\r', "\n")
    }
}

/// Starts each test from a desktop without the apps it uses.
fn close_apps() {
    for app in ["notepad.exe", "SystemSettings.exe", "mspaint.exe"] {
        let _ = Command::new("taskkill").args(["/f", "/im", app]).output();
    }
    sleep(Duration::from_millis(500));
}

#[test]
#[ignore = "takes over the desktop"]
fn a_the_screen_and_the_mouse() {
    let d = Desk::new();
    let p = permissions();
    assert!(p.accessibility && p.screen_recording, "{p:?}");
    let (w, h) = d.platform.screen_size().unwrap();
    println!("screen {w}x{h}, displays {:?}", d.platform.displays());
    println!("hosts {:?}", d.platform.host_apps());
    let t0 = Instant::now();
    let img = d.platform.capture().unwrap();
    println!("capture {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
    assert_eq!((img.width() as f64, img.height() as f64), (w, h));
    save("screen", &img);
    let first = *img.get_pixel(0, 0);
    assert!(img.pixels().any(|px| *px != first), "one colour only");
    for (x, y) in [
        (0.0, 0.0),
        (w - 1.0, h - 1.0),
        (321.0, 123.0),
        (w / 2.0, 7.0),
    ] {
        d.platform.mouse_move(x, y).unwrap();
        assert_eq!(d.platform.mouse_position().unwrap(), (x, y));
    }
}

#[test]
#[ignore = "takes over the desktop"]
fn b_type_copy_and_switch_apps() {
    close_apps();
    let mut d = Desk::new();
    let t0 = Instant::now();
    assert!(d.open("Notepad").ok);
    println!("notepad in front after {:.1} s", t0.elapsed().as_secs_f64());
    assert_eq!(d.front(), "notepad.exe");
    println!("window {:?}", d.platform.window_signature());
    let text = "Ciao, è già pronto: 12,50 €\ncmd+q @ # ~ {x} [y] \\ 😀\nthe quick brown fox";
    assert!(d.type_text(text).ok);
    assert_eq!(d.document(), text);
    save("typed", &d.platform.capture().unwrap());

    // Select all replaces, and backspace takes one character.
    assert!(d.type_text("abc").ok);
    assert!(d.key("Backspace").ok && d.key("shift+Left").ok && d.key("Delete").ok);
    assert_eq!(d.document(), "a");

    // Another app in front, then back to the same Notepad, not a new one.
    let before = d.platform.window_signature().unwrap();
    assert!(d.open("File Explorer").ok);
    assert_eq!(d.front(), "explorer.exe");
    println!("keys go to {:?}", d.platform.active_app());
    println!("window {:?}", d.platform.window_signature());
    save("explorer", &d.platform.capture().unwrap());
    let keys = d.platform.active_app().unwrap_or_default();
    assert_eq!(bundle_name(&keys), "explorer.exe");
    assert!(d.open("Notepad").ok);
    assert_eq!(d.platform.window_signature().unwrap().pid, before.pid);
    assert_eq!(d.document(), "a");
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn c_click_and_scroll() {
    close_apps();
    let mut d = Desk::new();
    assert!(d.open("Notepad").ok);
    let lines: Vec<String> = (1..=120).map(|n| format!("line {n}")).collect();
    assert!(d.type_text(&lines.join("\n")).ok);
    let (w, h) = d.platform.screen_size().unwrap();
    // Over the document: the middle of the window that is in front there.
    let spot = (1..10)
        .flat_map(|i| (1..10).map(move |j| (w * i as f64 / 10.0, h * j as f64 / 10.0)))
        .filter(|(x, y)| {
            let app = d.platform.app_at(*x, *y).unwrap_or_default();
            bundle_name(&app) == "notepad.exe"
        })
        .collect::<Vec<_>>();
    assert!(!spot.is_empty(), "Notepad is nowhere");
    // The picture is as large as this display, so its pixels are the screen's.
    assert!(
        w <= 1280.0,
        "a display of {w} points is scaled for the model"
    );
    let (x, y) = spot[spot.len() / 2];
    let at = Some(Point::new(x as i32, y as i32));
    let below = d.platform.capture().unwrap();
    let said = d.must(Action::Scroll {
        at,
        direction: Direction::Up,
        amount: 30,
    });
    println!("  {said}");
    sleep(Duration::from_millis(500));
    let above = d.platform.capture().unwrap();
    save("scrolled", &above);
    let changed = below.pixels().zip(above.pixels()).filter(|(a, b)| a != b);
    assert!(changed.count() > 500, "the wheel did nothing");

    // A click puts the caret where it is, a double one takes a word: what is typed next is not at
    // the end any more.
    for count in [1, 2] {
        d.must(Action::Click {
            button: Button::Left,
            count,
            at,
            hold: None,
        });
        sleep(Duration::from_millis(600));
    }
    assert!(d.type_text("HERE").ok);
    let text = d.document();
    assert!(text.contains("HERE") && !text.ends_with("HERE"), "{text}");
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn d_what_runs_commands_is_out_of_reach() {
    close_apps();
    let mut d = Desk::new();
    for app in [
        "Command Prompt",
        "cmd",
        "PowerShell",
        "Windows PowerShell",
        "cmd.exe",
    ] {
        let r = d.open(app);
        assert!(!r.ok, "{app} opened: {}", r.text);
    }
    assert!(d.open("Notepad").ok);
    // The Run dialog opens, and takes no text.
    assert!(d.key("win+r").ok);
    sleep(Duration::from_secs(2));
    save("run-dialog", &d.platform.capture().unwrap());
    println!("in front: {:?}", d.platform.active_app());
    assert!(!d.type_text("notepad").ok, "typed into the Run dialog");
    assert!(!d.key("Return").ok);
    d.platform.key_combo(&["esc".into()]).unwrap();
    sleep(Duration::from_millis(500));
    // So does the Start menu with its search.
    assert!(d.open("Notepad").ok);
    d.platform.key_combo(&["command".into()]).unwrap();
    sleep(Duration::from_secs(3));
    save("start-menu", &d.platform.capture().unwrap());
    println!("in front: {:?}", d.platform.active_app());
    let r = d.type_text("cmd");
    d.platform.key_combo(&["esc".into()]).unwrap();
    assert!(!r.ok, "typed into the Start menu");
    // A classic console window is a terminal whatever runs in it.
    // Started by the shell: with the test's own output it would draw there, without a window.
    let ping = "Start-Process conhost.exe -ArgumentList 'ping.exe -n 40 127.0.0.1'";
    let started = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", ping])
        .output()
        .unwrap();
    assert!(started.status.success(), "{started:?}");
    sleep(Duration::from_secs(3));
    let (w, h) = d.platform.screen_size().unwrap();
    let console = (1..20)
        .flat_map(|i| (1..20).map(move |j| (w * i as f64 / 20.0, h * j as f64 / 20.0)))
        .find(|(x, y)| {
            let app = d.platform.app_at(*x, *y).unwrap_or_default();
            bundle_name(&app) == "conhost.exe"
        });
    save("console", &d.platform.capture().unwrap());
    let (x, y) = console.expect("no console window on the screen");
    d.platform.mouse_move(x, y).unwrap();
    d.platform.click(Button::Left, 1, &[]).unwrap();
    sleep(Duration::from_millis(500));
    let front = d.platform.active_app().unwrap_or_default();
    // Through the platform the mouse moved without the executor knowing: a new one starts here.
    d = Desk::new();
    let r = d.type_text("dir");
    let _ = Command::new("taskkill")
        .args(["/f", "/im", "ping.exe"])
        .output();
    assert_eq!(bundle_name(&front), "conhost.exe");
    assert!(!r.ok, "typed into a console");
    // Quitting asks, and here nobody says yes.
    assert!(d.open("Notepad").ok);
    let quit = d.ex.execute(&PlannedAction {
        id: "q".into(),
        action: Action::Key {
            combo: "alt+f4".into(),
            repeat: 1,
        },
    });
    assert!(quit.is_err(), "{quit:?}");
    assert_eq!(d.front(), "notepad.exe");
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn e_a_hidden_app_is_not_in_the_picture() {
    close_apps();
    let mut d = Desk::new();
    assert!(d.open("Notepad").ok);
    sleep(Duration::from_millis(500));
    let seen = d.platform.capture().unwrap();
    let hiding = WindowsPlatform::new().hiding(&["Notepad".into()]);
    let hidden = hiding.capture().unwrap();
    save("hidden", &hidden);
    let grey = |img: &RgbaImage| img.pixels().filter(|p| p.0 == [128, 128, 128, 255]).count();
    let total = (seen.width() * seen.height()) as usize;
    println!("grey: {} then {} of {total}", grey(&seen), grey(&hidden));
    assert!(grey(&hidden) > grey(&seen) + total / 20);
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn f_settings_open_at_a_page() {
    close_apps();
    let mut d = Desk::new();
    let os: &Os = d.platform.os();
    println!("settings app {:?}", d.platform.app_path(os.settings.app));
    d.must(Action::OpenSettings {
        pane: "display".into(),
    });
    sleep(Duration::from_secs(2));
    save("settings", &d.platform.capture().unwrap());
    assert_eq!(d.front(), "systemsettings.exe");
    for app in [
        "Calculator",
        "Paint",
        "Microsoft Edge",
        "Edge",
        "Task Manager",
    ] {
        println!("{app}: {:?}", d.platform.app_path(app));
    }
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn g_every_settings_page() {
    close_apps();
    let d = Desk::new();
    // Only the pictures tell whether each page is the right one: the title is always Settings.
    for pane in d.platform.os().settings.panes {
        d.platform.open_settings(pane).unwrap();
        sleep(Duration::from_millis(1500));
        save(&format!("page-{pane}"), &d.platform.capture().unwrap());
    }
    assert_eq!(d.front(), "systemsettings.exe");
    close_apps();
}
