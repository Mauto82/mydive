//! Drives a real Windows desktop: opens apps, types, clicks. Only for a machine nobody is using
//! (the CI's, a virtual machine), one test at a time:
//! `cargo test -p mydive-windows --test desktop -- --ignored --test-threads=1 --nocapture`
//! with MYDIVE_DESKTOP_TEST set to a folder for the pictures.
#![cfg(windows)]

use std::path::{Path, PathBuf};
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

/// What a file holds, once an app has written it.
fn written(file: &Path) -> Vec<u8> {
    for _ in 0..20 {
        match std::fs::read(file) {
            Ok(b) if !b.is_empty() => return b,
            _ => sleep(Duration::from_millis(500)),
        }
    }
    panic!("nothing in {}", file.display())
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
        // Twice the same: the app may still be working through what was typed.
        let mut last = None;
        for _ in 0..10 {
            let copied = self.key("ctrl+c");
            assert!(copied.ok, "{}", copied.text);
            sleep(Duration::from_millis(300));
            let now = self.platform.clipboard_text().unwrap_or_default();
            let now = now.replace("\r\n", "\n").replace('\r', "\n");
            if last.as_ref() == Some(&now) {
                break;
            }
            last = Some(now);
        }
        last.unwrap_or_default()
    }
}

/// Windows 11's Notepad, an app of its own: it has tabs and keeps what was not saved for the next
/// time.
fn new_notepad() -> Option<PathBuf> {
    let local = std::env::var("LOCALAPPDATA").ok()?;
    let own =
        PathBuf::from(local).join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState");
    own.is_dir().then_some(own)
}

/// Starts each test from a desktop without the apps it uses.
fn close_apps() {
    for app in ["notepad.exe", "SystemSettings.exe", "mspaint.exe"] {
        let _ = Command::new("taskkill").args(["/f", "/im", app]).output();
    }
    if let Some(own) = new_notepad() {
        sleep(Duration::from_millis(300));
        let _ = std::fs::remove_dir_all(own.join("TabState"));
    }
    // File Explorer's windows, not the program: it is the taskbar too.
    let close = "(New-Object -ComObject Shell.Application).Windows() | % { $_.Quit() }";
    let _ = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", close])
        .output();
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
    let mut typed = d.document();
    if typed != text {
        // The new Notepad loses a character in about 8000 (experiments section 69): not twice.
        println!("  typed again, it was {typed:?}");
        assert!(d.type_text(text).ok);
        typed = d.document();
    }
    assert_eq!(typed, text);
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
    let (w, _) = d.platform.screen_size().unwrap();
    // The picture is as large as this display, so its pixels are the screen's.
    assert!(
        w <= 1280.0,
        "a display of {w} points is scaled for the model"
    );
    // The middle of the document: a new window does not always open at the same place.
    let at = Some(d.point_of(d.number("text area", "")));
    // Where nothing scrolls, that is what is said.
    let bar = Some(d.point_of(d.number("menu item", "File")));
    println!("  document {at:?}, menu bar {bar:?}");
    let said = d.must(Action::Scroll {
        at: bar,
        direction: Direction::Up,
        amount: 30,
    });
    assert!(said.contains("nothing moved under"), "{said}");
    let below = d.platform.capture().unwrap();
    let said = d.must(Action::Scroll {
        at,
        direction: Direction::Up,
        amount: 30,
    });
    assert!(said.contains("scrolled up"), "{said}");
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

/// The same scroll again and again, right after a long text: what is said must be what happened.
#[test]
#[ignore = "takes over the desktop"]
fn c_every_scroll_is_told() {
    let mut wrong = Vec::new();
    for round in 0..3 {
        close_apps();
        let mut d = Desk::new();
        assert!(d.open("Notepad").ok);
        let lines: Vec<String> = (1..=120).map(|n| format!("line {n}")).collect();
        assert!(d.type_text(&lines.join("\n")).ok);
        let (w, h) = d.platform.screen_size().unwrap();
        let (x, y) = (w / 2.0, h / 2.0);
        let t0 = Instant::now();
        let said = d.act(Action::Scroll {
            at: Some(Point::new(x as i32, y as i32)),
            direction: Direction::Up,
            amount: 30,
        });
        println!("  round {round}: {:?} {}", t0.elapsed(), said.text);
        let then: Vec<_> = (0..8)
            .map(|_| {
                sleep(Duration::from_millis(150));
                d.platform.scroll_position(x, y, false)
            })
            .collect();
        println!("    then {then:?}");
        if !said.text.contains("scrolled up") {
            save(&format!("scroll-{round}"), &d.platform.capture().unwrap());
            println!("    over {:?}", d.platform.app_at(x, y));
            wrong.push(round);
        }
    }
    close_apps();
    assert!(wrong.is_empty(), "rounds {wrong:?}");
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

impl Desk {
    /// The controls of the window in front, as the model reads them.
    fn controls(&self) -> mydive_core::ui::UiView {
        let t0 = Instant::now();
        let v = self.platform.ui_view().expect("no controls");
        println!(
            "  {} — {}: {} controls (+{}) in {:.0} ms, menus {:?}",
            v.app,
            v.window,
            v.controls.len(),
            v.more,
            t0.elapsed().as_secs_f64() * 1000.0,
            v.menus
        );
        v
    }

    fn show(&self) {
        let screen = &self.ex.screen;
        let text = mydive_core::ui::render(&self.controls(), &|x, y| screen.to_model(x, y));
        println!("{text}");
    }

    /// The number of the control with this role whose label starts like this, once it is there: a
    /// busy machine can take seconds to open a panel.
    fn number(&self, role: &str, label: &str) -> u32 {
        let hit = |c: &&mydive_core::ui::Control| c.role == role && c.label.starts_with(label);
        for _ in 0..20 {
            if let Some(c) = self.controls().controls.iter().find(hit) {
                return c.id;
            }
            sleep(Duration::from_millis(500));
        }
        panic!("no {role} {label:?}")
    }

    fn point_of(&self, id: u32) -> Point {
        let (x, y) = self.platform.ui_target(id).unwrap().center.unwrap();
        self.ex.screen.to_model(x, y)
    }

    /// The question asked for an action: nobody says yes here, so the action does not run.
    fn asked(&mut self, action: Action) -> String {
        match self.ex.execute(&PlannedAction {
            id: "q".into(),
            action,
        }) {
            Err(mydive_core::executor::Abort::Denied(what)) => {
                println!("  asked: {what}");
                what
            }
            other => panic!("not asked: {other:?}"),
        }
    }
}

fn press_key(combo: &str) -> Action {
    Action::Key {
        combo: combo.into(),
        repeat: 1,
    }
}

fn click(at: Point) -> Action {
    Action::Click {
        button: Button::Left,
        count: 1,
        at: Some(at),
        hold: None,
    }
}

#[test]
#[ignore = "takes over the desktop"]
fn h_a_document_is_saved_by_menu_and_controls() {
    close_apps();
    let file = folder().join("saved by controls.txt");
    let _ = std::fs::remove_file(&file);
    let mut d = Desk::new();
    assert!(d.open("Notepad").ok);
    assert!(d.type_text("written, then saved").ok);
    d.show();
    let r = d.act(Action::Menu {
        path: vec!["File".into(), "Nothing like it".into()],
    });
    if new_notepad().is_some() {
        // Its menus are controls like the others.
        assert!(!r.ok && r.text.contains("use its controls"), "{}", r.text);
        let file = d.number("menu item", "File");
        d.must(Action::Press { element: file });
        sleep(Duration::from_secs(1));
        save("file-menu", &d.platform.capture().unwrap());
        d.show();
        let item = d.number("menu item", "Save as");
        d.must(Action::Press { element: item });
    } else {
        assert!(!r.ok && r.text.contains("Save As"), "{}", r.text);
        d.must(Action::Menu {
            path: vec!["file".into(), "save as".into()],
        });
    }
    sleep(Duration::from_secs(2));
    save("save-panel", &d.platform.capture().unwrap());
    d.show();
    let name = d.number("text field", "File name");
    d.must(Action::SetValue {
        element: name,
        text: file.to_string_lossy().into(),
    });
    let button = d.number("button", "Save");
    d.must(Action::Press { element: button });
    sleep(Duration::from_secs(2));
    save("after-saving", &d.platform.capture().unwrap());
    assert_eq!(written(&file), b"written, then saved");
    close_apps();
}

/// A panel can show a type that the app was not told of: the file itself says.
#[test]
#[ignore = "takes over the desktop"]
fn h_a_type_chosen_in_a_save_panel_counts() {
    close_apps();
    let file = folder().join("chosen.jpg");
    let _ = std::fs::remove_file(&file);
    let mut d = Desk::new();
    assert!(d.open("Paint").ok);
    sleep(Duration::from_secs(1));
    // Windows Server's Paint has only the second.
    for keys in ["ctrl+shift+s", "F12"] {
        let _ = d.key(keys);
        sleep(Duration::from_secs(2));
        let v = d.controls();
        if v.controls
            .iter()
            .any(|c| c.label.starts_with("Save as type"))
        {
            break;
        }
    }
    d.show();
    let kind = d.number("combo box", "Save as type");
    let r = d.act(Action::SetValue {
        element: kind,
        text: "Holiday pictures".into(),
    });
    assert!(!r.ok && r.text.contains("PNG"), "{}", r.text);
    let set = d.must(Action::SetValue {
        element: kind,
        text: "JPEG".into(),
    });
    assert!(set.contains("JPEG ("), "{set}");
    let name = d.number("text field", "File name");
    d.must(Action::SetValue {
        element: name,
        text: file.to_string_lossy().into(),
    });
    save("save-type", &d.platform.capture().unwrap());
    let button = d.number("button", "Save");
    d.must(Action::Press { element: button });
    sleep(Duration::from_secs(2));
    save("save-type-after", &d.platform.capture().unwrap());
    let bytes = written(&file);
    assert_eq!(bytes[..2], [0xff, 0xd8], "not a JPEG");
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn i_losing_unsaved_work_needs_a_yes() {
    close_apps();
    let mut d = Desk::new();
    assert!(d.open("Notepad").ok);
    assert!(d.type_text("not saved").ok);
    // The new one keeps the text when its window closes, and asks when a tab does.
    let (close, no) = match new_notepad() {
        Some(_) => (["ctrl", "w"], "Don't save"),
        None => (["option", "f4"], "Don't Save"),
    };
    d.platform.key_combo(&close.map(String::from)).unwrap();
    sleep(Duration::from_secs(2));
    save("unsaved", &d.platform.capture().unwrap());
    d.show();
    let button = d.number("button", no);
    let at = d.point_of(button);
    let mut actions = vec![
        Action::Press { element: button },
        click(at),
        press_key("alt+n"),
        press_key("n"),
        Action::Type { text: "no".into() },
    ];
    if new_notepad().is_some() {
        // The keys go to the button with the focus.
        d.must(press_key("Tab"));
        actions.extend([press_key("Return"), press_key("space")]);
    }
    for action in actions {
        let what = d.asked(action);
        assert!(what.contains(no), "{what}");
    }
    assert!(d.key("Escape").ok);
    if new_notepad().is_some() {
        // The new one does not give the text its focus back.
        sleep(Duration::from_millis(500));
        d.must(click(d.point_of(d.number("text area", ""))));
    }
    assert_eq!(d.document(), "not saved");
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn j_an_address_bar_and_files_that_run() {
    close_apps();
    let dir = folder().join("files");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("run me.bat"), "echo ran > ran.txt").unwrap();
    let link = format!(
        "$l = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); \
         $l.TargetPath = 'C:\\Windows\\System32\\cmd.exe'; $l.Save()",
        dir.join("shell.lnk").display()
    );
    let made = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &link])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let mut d = Desk::new();
    assert!(d.open("File Explorer").ok);
    // The address bar opens a folder and runs nothing.
    assert!(d.key("ctrl+l").ok);
    let r = d.type_text("cmd /c echo ran > ran.txt\n");
    save("address-bar", &d.platform.capture().unwrap());
    assert!(!r.ok && r.text.contains("Blocked"), "{}", r.text);
    assert!(!d.key("Return").ok);
    assert!(d.key("ctrl+a").ok);
    let r = d.type_text(&format!("{}\n", dir.display()));
    assert!(r.ok, "{}", r.text);
    sleep(Duration::from_secs(3));
    save("folder", &d.platform.capture().unwrap());
    d.show();
    for name in ["run me", "shell"] {
        let row = d.number("row", name);
        let at = d.point_of(row);
        for action in [Action::Press { element: row }, click(at)] {
            let r = d.act(action);
            assert!(!r.ok && r.text.contains("Blocked"), "{name}: {}", r.text);
        }
        // Selected all the same, by the user: nothing opens it.
        d.platform.ui_press(row).unwrap();
        sleep(Duration::from_millis(500));
        println!("  selected {name}: {:?}", d.platform.selection_opens());
        assert!(!d.key("Return").ok, "{name}");
    }
    assert!(!dir.join("ran.txt").exists());
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn j_a_renamed_file_keeps_one_extension() {
    close_apps();
    let dir = folder().join("renaming");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("old-name.txt"), "x").unwrap();
    let mut d = Desk::new();
    assert!(d.open("File Explorer").ok);
    d.show();
    let bar = d.number("text field", "Address");
    let set = d.must(Action::SetValue {
        element: bar,
        text: dir.to_string_lossy().into(),
    });
    assert!(set.contains("renaming"), "{set}");
    assert!(d.key("Return").ok);
    sleep(Duration::from_secs(2));
    d.show();
    let row = d.number("row", "old-name");
    d.must(Action::Press { element: row });
    assert!(d.key("F2").ok);
    sleep(Duration::from_secs(1));
    save("renaming", &d.platform.capture().unwrap());
    println!("  hidden: {:?}", d.platform.hidden_extension());
    assert!(d.key("ctrl+a").ok);
    assert!(d.type_text("new-name.txt\n").ok);
    sleep(Duration::from_secs(2));
    save("renamed", &d.platform.capture().unwrap());
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|f| f.unwrap().file_name().to_string_lossy().into())
        .collect();
    assert_eq!(names, ["new-name.txt"]);
    // The same, by the field's number. File Explorer may have read the folder again, with nothing
    // selected.
    let row = d.number("row", "new-name");
    d.must(Action::Press { element: row });
    assert!(d.key("F2").ok);
    sleep(Duration::from_secs(1));
    d.show();
    let field = d.number("text field", "new-name");
    let set = d.must(Action::SetValue {
        element: field,
        text: "third-name.txt".into(),
    });
    assert!(set.contains("hidden"), "{set}");
    assert!(d.key("Return").ok);
    sleep(Duration::from_secs(1));
    written(&dir.join("third-name.txt"));
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn j_deleting_a_file_needs_a_yes() {
    close_apps();
    let dir = folder().join("deleting");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("notes.txt"), "notes").unwrap();
    let mut d = Desk::new();
    assert!(d.open("File Explorer").ok);
    // By the platform: the address bar has a test of its own.
    let keys = |d: &Desk, k: &[&str]| {
        let k: Vec<String> = k.iter().map(|k| k.to_string()).collect();
        d.platform.key_combo(&k).unwrap();
        sleep(Duration::from_secs(1));
    };
    keys(&d, &["ctrl", "l"]);
    d.platform.type_text(&dir.to_string_lossy()).unwrap();
    keys(&d, &["enter"]);
    sleep(Duration::from_secs(2));
    save("deleting-folder", &d.platform.capture().unwrap());
    d.show();
    let row = d.number("row", "notes");
    let at = d.point_of(row);
    d.must(click(at));
    sleep(Duration::from_millis(500));
    println!("  selected notes: {:?}", d.platform.selection_opens());
    let what = d.asked(press_key("Delete"));
    assert!(what.contains("Delete"), "{what}");
    d.platform
        .key_combo(&["shift".into(), "delete".into()])
        .unwrap();
    sleep(Duration::from_secs(2));
    save("deleting", &d.platform.capture().unwrap());
    d.show();
    let yes = d.number("button", "Yes");
    for action in [
        Action::Press { element: yes },
        press_key("Return"),
        press_key("space"),
        press_key("y"),
        press_key("alt+y"),
    ] {
        let what = d.asked(action);
        assert!(what.contains("permanently delete"), "{what}");
    }
    assert!(d.key("Escape").ok);
    assert!(dir.join("notes.txt").exists());
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn k_settings_by_controls_and_a_terminal_on_the_taskbar() {
    close_apps();
    let mut d = Desk::new();
    d.must(Action::OpenSettings {
        pane: "mouse".into(),
    });
    sleep(Duration::from_secs(3));
    d.show();
    let mydive_core::ui::Control { id, .. } = d
        .controls()
        .controls
        .into_iter()
        .find(|c| c.role == "switch" && c.label.contains("inactive windows"))
        .expect("no switch");
    println!("  {}", d.must(Action::Press { element: id }));
    let id = d.number("row", "Personalization");
    d.must(Action::Press { element: id });
    sleep(Duration::from_secs(2));
    save("settings-by-controls", &d.platform.capture().unwrap());
    // The taskbar: a Terminal button is in the way of nobody.
    let (w, h) = d.platform.screen_size().unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..(w as i32 / 16) {
        let x = i as f64 * 16.0;
        if let Some(app) = d.platform.opens_at(x, h - 20.0) {
            seen.insert(bundle_name(&app));
        }
    }
    println!("  the taskbar opens {seen:?}");
    assert!(seen.contains("msedge.exe"), "{seen:?}");
    // What is minimised is told.
    d.platform
        .key_combo(&["command".into(), "down".into()])
        .unwrap();
    sleep(Duration::from_secs(1));
    d.platform
        .key_combo(&["command".into(), "down".into()])
        .unwrap();
    sleep(Duration::from_secs(1));
    println!("  elsewhere {:?}", d.platform.windows_elsewhere());
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn l_back_with_alt_tab_the_address_bar_takes_the_keys() {
    close_apps();
    let mut d = Desk::new();
    assert!(d.open("File Explorer").ok);
    assert!(d.open("Notepad").ok);
    assert!(d.key("alt+tab").ok);
    assert!(d.front().ends_with("explorer.exe"), "{}", d.front());
    assert!(d.key("ctrl+l").ok);
    let r = d.type_text("cmd /c echo ran > ran.txt\n");
    assert!(!r.ok && r.text.contains("Blocked"), "{}", r.text);
    assert!(d.key("Escape").ok);
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn m_an_app_opens_over_the_start_menu() {
    close_apps();
    let mut d = Desk::new();
    assert!(d.key("ctrl+escape").ok);
    sleep(Duration::from_secs(1));
    println!("in front: {}", d.front());
    save("start-menu", &d.platform.capture().unwrap());
    let r = d.open("Notepad");
    save("over-start-menu", &d.platform.capture().unwrap());
    assert!(r.ok, "{}", r.text);
    assert_eq!(d.front(), "notepad.exe");
    d.type_text("over the menu");
    assert_eq!(d.document(), "over the menu");
    close_apps();
}
