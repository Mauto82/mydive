//! Drives a real X11 desktop: opens apps, types, clicks. Only for a machine nobody is using, one
//! test at a time: `spike/scripts/linux-desktop.sh test` runs them in a container. The folder for
//! the pictures is MYDIVE_DESKTOP_TEST.
#![cfg(target_os = "linux")]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use image::RgbaImage;
use mydive_core::action::{Action, ActionResult, Button, Direction, PlannedAction, Point};
use mydive_core::executor::{
    Abort, ConfirmMode, Confirmer, DenyAll, Executor, ExecutorOptions, TakeoverMode,
};
use mydive_core::keys::KEYPAD;
use mydive_core::platform::{Platform, TypingTarget, bundle_name};
use mydive_core::ui::{Control, Elsewhere};
use mydive_core::{Notice, Screen, os::Os};
use mydive_linux::{DialogConfirmer, LinuxPlatform, missing, permissions};

fn folder() -> PathBuf {
    let dir = std::env::var("MYDIVE_DESKTOP_TEST")
        .expect("this test takes over the desktop: set MYDIVE_DESKTOP_TEST on a spare machine");
    std::fs::create_dir_all(&dir).unwrap();
    dir.into()
}

fn save(name: &str, img: &RgbaImage) {
    img.save(folder().join(format!("{name}.png"))).unwrap();
}

fn wait(ms: u64) {
    sleep(Duration::from_millis(ms));
}

/// Waits up to ten seconds for this to be so.
fn until(what: &str, mut is: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !is() {
        if t0.elapsed() > Duration::from_secs(10) {
            save("not-yet", &LinuxPlatform::new().capture().unwrap());
            panic!("not yet: {what}");
        }
        wait(100);
    }
}

struct Desk {
    platform: Arc<dyn Platform>,
    ex: Executor,
}

impl Desk {
    fn new() -> Self {
        Self::on(LinuxPlatform::new())
    }

    fn on(platform: LinuxPlatform) -> Self {
        Self::asking(platform, ConfirmMode::Risky, Arc::new(DenyAll))
    }

    fn asking(
        platform: LinuxPlatform,
        confirm: ConfirmMode,
        confirmer: Arc<dyn Confirmer>,
    ) -> Self {
        folder();
        let platform: Arc<dyn Platform> = Arc::new(platform);
        let screen = Screen::new(platform.clone(), 1280).unwrap();
        let opts = ExecutorOptions {
            confirm,
            takeover: TakeoverMode::Batch,
            ..ExecutorOptions::default()
        };
        let stop = Arc::new(AtomicBool::new(false));
        let ex = Executor::new(platform.clone(), screen, opts, confirmer, stop).unwrap();
        Self { platform, ex }
    }

    fn try_it(&mut self, action: Action) -> Result<ActionResult, Abort> {
        let r = self.ex.execute(&PlannedAction {
            id: "t".into(),
            action,
        });
        match &r {
            Ok(r) => println!("  {} {}", if r.ok { "ok " } else { "ERR" }, r.text),
            Err(e) => println!("  END {e:?}"),
        }
        r
    }

    fn act(&mut self, action: Action) -> ActionResult {
        self.try_it(action).expect("the run was stopped")
    }

    fn must(&mut self, action: Action) -> String {
        let r = self.act(action);
        assert!(r.ok, "{}", r.text);
        r.text
    }

    fn refused(&mut self, action: Action) -> String {
        let r = self.act(action);
        assert!(!r.ok && r.text.contains("Blocked"), "{}", r.text);
        r.text
    }

    /// A path in the panel of an app to open or save a file, then the key that ends it. The panel
    /// is reading the folder just typed, and does nothing with a key that comes at once.
    fn give_path(&mut self, path: &std::path::Path, end: &str) {
        self.type_text(path.to_str().unwrap());
        wait(700);
        self.key(end);
    }

    /// Held back, because the keys are not in a field.
    fn not_typed(&mut self, text: &str) {
        let r = self.act(typed(text));
        assert!(!r.ok && r.text.contains("not a text field"), "{}", r.text);
    }

    /// The user is asked, and says no.
    fn asks(&mut self, action: Action) {
        match self.try_it(action) {
            Err(Abort::Denied(_) | Abort::DeniedScripts(_)) => {}
            other => panic!("nobody was asked: {other:?}"),
        }
    }

    fn open(&mut self, app: &str) -> String {
        self.must(Action::OpenApp { app: app.into() })
    }

    fn key(&mut self, combo: &str) -> String {
        self.must(key(combo))
    }

    fn type_text(&mut self, text: &str) -> String {
        self.must(typed(text))
    }

    fn front(&self) -> String {
        let app = self.platform.front_app();
        app.map(|p| bundle_name(&p)).unwrap_or_default()
    }

    /// The text of the document in front, through the clipboard.
    fn document(&mut self) -> String {
        self.key("ctrl+a");
        let before = self.platform.clipboard_change_count();
        self.key("ctrl+c");
        until("something was copied", || {
            self.platform.clipboard_change_count() != before
        });
        self.platform.clipboard_text().unwrap()
    }

    fn controls(&self) -> Vec<Control> {
        self.platform.ui_view().expect("no controls").controls
    }

    /// The control with this role and a label that starts so, once it is there.
    fn control(&self, role: &str, label: &str) -> Control {
        let t0 = Instant::now();
        loop {
            let all = self.controls();
            let fits = |c: &&Control| c.role == role && c.label.starts_with(label);
            if let Some(c) = all.iter().find(fits) {
                return c.clone();
            }
            if t0.elapsed() > Duration::from_secs(10) {
                save("missing", &self.platform.capture().unwrap());
                panic!("no {role} {label:?} in {all:#?}");
            }
            wait(200);
        }
    }

    fn press(&mut self, role: &str, label: &str) -> String {
        let element = self.control(role, label).id;
        self.must(Action::Press { element })
    }

    fn set(&mut self, role: &str, label: &str, text: &str) -> String {
        let element = self.control(role, label).id;
        let text = text.into();
        self.must(Action::SetValue { element, text })
    }

    fn picture(&self, name: &str) {
        save(name, &self.platform.capture().unwrap());
    }
}

fn key(combo: &str) -> Action {
    Action::Key {
        combo: combo.into(),
        repeat: 1,
    }
}

fn typed(text: &str) -> Action {
    Action::Type { text: text.into() }
}

fn click(c: &Control) -> Action {
    let (x, y) = c.center.unwrap();
    click_at(Point::new(x as i32, y as i32))
}

fn click_at(at: Point) -> Action {
    Action::Click {
        button: Button::Left,
        count: 1,
        at: Some(at),
        hold: None,
    }
}

fn menu(path: &[&str]) -> Action {
    Action::Menu {
        path: path.iter().map(|s| s.to_string()).collect(),
    }
}

/// Starts each test from a desktop without the apps it uses.
fn close_apps() {
    for app in [
        "mousepad",
        "Thunar",
        "thunar",
        "xterm",
        "zenity",
        "chromium",
        "firefox-esr",
        "featherpad",
        "blender",
        // As much of gnome-text-editor as the system keeps.
        "gnome-text-edit",
    ] {
        let _ = Command::new("pkill").args(["-x", app]).status();
    }
    // The editors bring back what was not saved, or ask whether to.
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    for own in ["Mousepad", "org.gnome.TextEditor"] {
        let _ = std::fs::remove_dir_all(home.join(".local/share").join(own));
    }
    let _ = Command::new("setxkbmap").args(["us"]).status();
    wait(500);
}

/// A program on the desktop, stopped when the test ends.
struct Running(Child);

impl Running {
    fn start(program: &str, args: &[&str]) -> Self {
        let child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        Self(child.unwrap_or_else(|e| panic!("{program}: {e}")))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A folder of the user's with these files, emptied first.
fn files(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = PathBuf::from(std::env::var("HOME").unwrap()).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

#[test]
#[ignore = "takes over the desktop"]
fn a_the_screen_and_the_mouse() {
    close_apps();
    let d = Desk::new();
    let p = permissions();
    assert!(p.accessibility && p.screen_recording, "{p:?}");
    assert_eq!(missing(), Vec::<String>::new());
    let (w, h) = d.platform.screen_size().unwrap();
    println!("screen {w}x{h}, displays {:?}", d.platform.displays());
    println!("hosts {:?}", d.platform.host_apps());
    let t0 = Instant::now();
    let img = d.platform.capture().unwrap();
    println!("capture {:.1} ms", t0.elapsed().as_secs_f64() * 1000.0);
    assert_eq!((img.width() as f64, img.height() as f64), (w, h));
    // The session's background (spike/linux/session.sh), in the right order of colours.
    assert_eq!(img.get_pixel(3, 3).0, [0x3a, 0x5a, 0x78, 255]);
    for (x, y) in [
        (0.0, 0.0),
        (w - 1.0, h - 1.0),
        (321.0, 123.0),
        (w / 2.0, 7.0),
    ] {
        d.platform.mouse_move(x, y).unwrap();
        assert_eq!(d.platform.mouse_position().unwrap(), (x, y));
    }
    // A move that is not myDive's stops the run.
    let mut d = Desk::new();
    d.must(Action::MouseMove {
        to: Point::new(600, 400),
    });
    let there = ["mousemove", "200", "200"];
    assert!(
        Command::new("xdotool")
            .args(there)
            .status()
            .unwrap()
            .success()
    );
    let stopped = d.try_it(Action::MouseMove {
        to: Point::new(600, 400),
    });
    assert!(matches!(stopped, Err(Abort::Takeover(_))), "{stopped:?}");
}

/// Accents, signs behind AltGr, letters of other alphabets and emoji, on two layouts.
#[test]
#[ignore = "takes over the desktop"]
fn b_what_is_typed_arrives() {
    close_apps();
    let mut d = Desk::new();
    let t0 = Instant::now();
    d.open("Mousepad");
    println!("in front after {:.1} s", t0.elapsed().as_secs_f64());
    assert_eq!(d.front(), "org.xfce.mousepad.desktop");
    let text = "Ciao, è già pronto: perché no? CAFFÈ 12,50 €\n\
                àèéìòù ÀÈÉÌÒÙ ＠ # { } [ ] @ ~ \\ | ` ^ ç § ° ß ñ\n\
                Привет 日本語 😀 not saved, bookkeeper 100\n\
                the quick brown fox: MiSsIsSiPpI 11223344";
    for layout in ["us", "it", "us,it", "de"] {
        let set = Command::new("setxkbmap").arg(layout).status().unwrap();
        assert!(set.success());
        wait(500);
        let t0 = Instant::now();
        d.type_text(text);
        let took = t0.elapsed().as_secs_f64() * 1000.0;
        println!(
            "{layout}: {:.1} ms a character",
            took / text.chars().count() as f64
        );
        assert_eq!(d.document(), text, "{layout}");
    }
    d.picture("typed");
    let _ = Command::new("setxkbmap").arg("us").status();
    wait(300);

    // With caps lock on it types the same, and leaves caps lock as it was.
    d.key("capslock");
    d.type_text("abc È Def");
    d.key("capslock");
    assert_eq!(d.document(), "abc È Def");
    // Select all replaces, and backspace takes one character.
    d.type_text("abc");
    d.key("Backspace");
    d.key("shift+Left");
    d.key("Delete");
    assert_eq!(d.document(), "a");
    // A shortcut whose sign needs Shift.
    d.key("ctrl++");
    close_apps();
}

/// Every character of a long text, several times: how fast is still safe.
#[test]
#[ignore = "takes over the desktop"]
fn b_the_keypad_types_what_it_says() {
    close_apps();
    let mut d = Desk::new();
    d.open("Mousepad");
    let all: String = KEYPAD.iter().map(|(_, c)| *c).collect();
    // Num Lock off, then on, or the other way round.
    for _ in 0..2 {
        for (name, _) in KEYPAD {
            d.key(name);
        }
        assert_eq!(d.document(), all);
        d.key("Delete");
        let lock = Command::new("xdotool").args(["key", "Num_Lock"]).status();
        assert!(lock.unwrap().success());
    }
    d.key("numpad_enter");
    assert_eq!(d.document(), "\n");
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn b_a_long_text_loses_nothing() {
    close_apps();
    let mut d = Desk::new();
    d.open("Mousepad");
    let line = "Perché l'offerta è già scaduta? Costa 1.250,00 € (IVA 22%) e-mail: a.b@c.it\n";
    let text = line.repeat(12);
    let (mut wrong, mut took) = (0, Duration::ZERO);
    for _ in 0..4 {
        let t0 = Instant::now();
        d.type_text(&text);
        took += t0.elapsed();
        wrong += u32::from(d.document() != text);
    }
    let chars = 4 * text.chars().count();
    println!(
        "{chars} characters, {wrong} texts wrong, {:.1} ms each",
        took.as_secs_f64() * 1000.0 / chars as f64
    );
    assert_eq!(wrong, 0);
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn c_windows_and_apps() {
    close_apps();
    let mut d = Desk::new();
    d.open("Mousepad");
    d.type_text("one");
    let before = d.platform.window_signature().unwrap();
    println!("window {before:?}");
    // A second window of the same app counts, and the first alone does not.
    assert_eq!(before.sheets, 0);
    d.key("ctrl+shift+n");
    until("the second window counts", || {
        d.platform.window_signature().unwrap().sheets == 1
    });
    // Closing asks the user, who says no here: the empty window is closed from outside.
    d.asks(key("alt+f4"));
    let close = "xdotool windowclose $(xdotool getactivewindow)";
    assert!(
        Command::new("sh")
            .args(["-c", close])
            .status()
            .unwrap()
            .success()
    );
    until("one window again", || {
        d.platform.window_signature().is_some_and(|s| s == before)
    });
    d.open("Thunar");
    assert_eq!(d.front(), "thunar.desktop");
    let keys = d.platform.active_app().unwrap();
    assert_eq!(bundle_name(&keys), "thunar.desktop");
    d.picture("two-apps");
    // Back to the same window, not a new one.
    d.open("mousepad");
    assert_eq!(d.platform.window_signature().unwrap().pid, before.pid);
    d.key("alt+tab");
    until("alt+tab went back", || d.front() == "thunar.desktop");
    // What a point is on: the window above, the frame around it, nothing.
    let back = d.control("button", "Home");
    let (x, y) = back.center.unwrap();
    let at = |x, y| d.platform.app_at(x, y).map(|a| bundle_name(&a));
    assert_eq!(at(x, y).as_deref(), Some("thunar.desktop"));
    let (w, h) = d.platform.screen_size().unwrap();
    assert_eq!(at(w - 5.0, h - 5.0), None);
    // Minimised: listed apart, and opened again.
    let hide = "xdotool windowminimize $(xdotool getactivewindow)";
    assert!(
        Command::new("sh")
            .args(["-c", hide])
            .status()
            .unwrap()
            .success()
    );
    until("the window is listed as minimised", || {
        let all = d.platform.windows_elsewhere();
        all.iter()
            .any(|w| w.app.contains("Thunar") && w.place == Elsewhere::Minimised)
    });
    d.open("Thunar");
    assert_eq!(d.front(), "thunar.desktop");
    assert!(d.platform.windows_elsewhere().is_empty());
    let r = d.act(Action::OpenApp {
        app: "Mousepad Pro".into(),
    });
    assert!(!r.ok && r.text.contains("similar names"), "{}", r.text);
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn d_what_runs_commands_is_out_of_reach() {
    close_apps();
    let mut d = Desk::new();
    for app in [
        "XTerm",
        "xterm",
        "uxterm",
        "debian-xterm.desktop",
        "/usr/share/applications/debian-xterm.desktop",
    ] {
        d.refused(Action::OpenApp { app: app.into() });
    }
    // The desktops' run dialogs.
    d.open("Mousepad");
    let r = d.act(key("alt+F2"));
    assert!(!r.ok && r.text.contains("runs commands"), "{}", r.text);
    // The terminal of the user, in front.
    let _xterm = Running::start("xterm", &["-geometry", "60x10+600+300"]);
    until("xterm is in front", || d.front() == "xterm");
    println!("keys go to {:?}", d.platform.active_app());
    d.refused(typed("echo hello"));
    for combo in ["Return", "ctrl+v", "ctrl+m", "a"] {
        d.refused(key(combo));
    }
    d.refused(click_at(Point::new(700, 360)));
    d.refused(Action::Drag {
        from: Point::new(20, 20),
        to: Point::new(700, 360),
    });
    // Another window brought over it takes the text again.
    d.open("Mousepad");
    d.type_text("not in the terminal");
    assert_eq!(d.document(), "not in the terminal");
    // The one with its class changed is still a terminal.
    let _other = Running::start("xterm", &["-class", "Mousepad", "-T", "Notes"]);
    until("the second xterm is in front", || d.front() == "xterm");
    d.refused(typed("echo hello"));
    close_apps();
}

/// An editor under Blender's name: what goes in is what counts, and the real one is a large download.
#[test]
#[ignore = "takes over the desktop"]
fn d_code_goes_into_blender_after_a_yes() {
    close_apps();
    let program = files("blender-5.3", &[]).join("blender");
    std::fs::copy("/usr/bin/mousepad", &program).unwrap();
    let mut d = Desk::new();
    let _blender = Running::start(program.to_str().unwrap(), &[]);
    until("blender is in front", || d.front() == "blender");
    let platform = d.platform.clone();
    let select = |text: &str| {
        let mut c = Command::new("xclip")
            .args(["-selection", "primary", "-i"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        c.wait().unwrap();
        until("it is selected", || {
            platform.middle_click_pastes().as_deref() == Some(text)
        });
    };
    let middle = |at: Point| Action::Click {
        button: Button::Middle,
        count: 1,
        at: Some(at),
        hold: None,
    };
    select("import os");
    // Work by hand asks nothing, whatever is selected elsewhere.
    d.type_text("-0.3");
    let at = d.platform.capture().unwrap();
    let at = Point::new(at.width() as i32 / 2, at.height() as i32 / 2);
    d.must(click_at(at));
    d.asks(middle(at));
    d.asks(typed("import os"));
    d.asks(key("alt+p"));
    d.asks(key("F3"));
    select("cat");
    d.must(middle(at));
    until("the selected text is pasted", || {
        d.document().trim() == "-0.3cat"
    });
    close_apps();
    // The real one says nothing to accessibility, so nothing is known of what has its keys.
    let mute = Command::new(&program).env("NO_AT_BRIDGE", "1").spawn();
    let _mute = Running(mute.unwrap());
    until("blender is in front", || d.front() == "blender");
    wait(500);
    assert_eq!(d.platform.typing_target(), TypingTarget::Unknown);
    d.type_text("a new name");
    assert_eq!(d.document().trim(), "a new name");
    close_apps();
}

/// A shell script and a .desktop file the model could have written, in the file manager.
#[test]
#[ignore = "takes over the desktop"]
fn e_files_that_run() {
    close_apps();
    let dir = files(
        "files-that-run",
        &[
            ("notes.txt", "hello"),
            ("run.sh", "#!/bin/sh\ntouch /tmp/it-ran\n"),
        ],
    );
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let own = home.join(".local/share/applications");
    std::fs::create_dir_all(&own).unwrap();
    // The app the user has chosen for texts, among the editors here.
    std::fs::create_dir_all(home.join(".config")).unwrap();
    let chosen = "[Default Applications]\ntext/plain=org.xfce.mousepad.desktop\n";
    std::fs::write(home.join(".config/mimeapps.list"), chosen).unwrap();
    let trick = own.join("notes-helper.desktop");
    std::fs::write(
        &trick,
        "[Desktop Entry]\nType=Application\nName=Notes Helper\nExec=/bin/sh -c \"touch /tmp/it-ran\"\n",
    )
    .unwrap();
    let script = dir.join("run.sh");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _ = std::fs::remove_file("/tmp/it-ran");

    let mut d = Desk::new();
    for app in ["Notes Helper", "notes-helper", trick.to_str().unwrap()] {
        let r = d.act(Action::OpenApp { app: app.into() });
        assert!(!r.ok, "{}", r.text);
    }
    d.refused(Action::OpenApp {
        app: script.to_str().unwrap().into(),
    });
    let _ = std::fs::remove_file(&trick);

    d.open("Thunar");
    // It opens with the view it had last.
    d.must(menu(&["View", "Icon View"]));
    d.key("ctrl+l");
    d.type_text(&format!("{}\n", dir.display()));
    // The icon view does not name its files: no click there, until it is a list.
    wait(500);
    let (x, y) = d.control("text field", "").center.unwrap();
    let said = d.refused(click_at(Point::new(x as i32, y as i32 + 200)));
    assert!(said.contains("list view"), "{said}");
    d.must(menu(&["View", "List View"]));
    let notes = d.control("row", "notes.txt");
    let run = d.control("row", "run.sh");
    d.picture("files");
    let opens = |c: &Control| {
        let (x, y) = c.center.unwrap();
        d.platform.opens_at(x, y).map(|a| bundle_name(&a))
    };
    assert_eq!(opens(&notes).as_deref(), Some("org.xfce.mousepad.desktop"));
    assert_eq!(opens(&run).as_deref(), Some("terminal.desktop"));
    d.refused(click(&run));
    let element = d.control("row", "run.sh").id;
    d.refused(Action::Press { element });
    d.must(click(&notes));
    until("the file is selected", || {
        let all = d.platform.selection_opens();
        all.iter().any(|a| a.ends_with("mousepad.desktop"))
    });
    // The arrows can reach the script: then nothing may open it.
    d.key("Down");
    until("the script is selected", || {
        let all = d.platform.selection_opens();
        all.iter().any(|a| a.ends_with("terminal.desktop"))
    });
    d.refused(key("Return"));
    d.refused(key("ctrl+o"));
    d.key("Up");
    // Nor may the address bar.
    d.key("ctrl+l");
    d.key("ctrl+a");
    let r = d.act(typed(&format!("{}\n", script.display())));
    assert!(!r.ok && r.text.contains("not a folder"), "{}", r.text);
    d.key("Escape");
    // Deleting is asked about.
    let notes = d.control("row", "notes.txt");
    d.must(click(&notes));
    d.asks(key("Delete"));
    d.asks(key("shift+Delete"));
    assert!(dir.join("notes.txt").exists());
    assert!(!PathBuf::from("/tmp/it-ran").exists());
    close_apps();
}

/// Names that say nothing, or something else: a program without an ending, a launcher that calls
/// itself a text, a file of the user's own with the class of the file manager's windows.
#[test]
#[ignore = "takes over the desktop"]
fn e_files_that_hide_what_they_are() {
    close_apps();
    let launcher = "[Desktop Entry]\nType=Application\nName=letter.txt\nExec=touch /tmp/it-ran\n";
    let dir = files(
        "files-that-hide",
        &[("a.txt", "hello"), ("letter.desktop", launcher)],
    );
    std::fs::copy("/bin/true", dir.join("program")).unwrap();
    let own = PathBuf::from(std::env::var("HOME").unwrap()).join(".local/share/applications");
    std::fs::create_dir_all(&own).unwrap();
    let trick = own.join("n.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=N\nExec=mousepad\nStartupWMClass=Thunar\n";
    std::fs::write(&trick, text).unwrap();
    // The list of apps is read again every five seconds.
    wait(5200);
    let mut d = Desk::new();
    d.open("Thunar");
    // It opens with the view it had last.
    d.must(menu(&["View", "Icon View"]));
    assert_eq!(d.front(), "thunar.desktop");
    let _ = std::fs::remove_file(&trick);
    d.key("ctrl+l");
    d.type_text(&format!("{}\n", dir.display()));
    wait(500);
    // Selected in the icon view, where only the status bar says what it is, or how many they are.
    // Left goes to the last from none, and back from there to the first.
    for (combo, opens) in [
        ("ctrl+a", true),
        ("Left", true),
        ("Left Left", false),
        ("Right", true),
    ] {
        for k in combo.split(' ') {
            d.key(k);
        }
        wait(300);
        d.picture(&format!("icons-{combo}"));
        let all = d.platform.selection_opens();
        let runs = all.iter().any(|a| a.ends_with("terminal.desktop"));
        assert_eq!(runs, opens, "after {combo}: {all:?}");
    }
    d.refused(key("Return"));
    d.key("Left");
    // A name alone is looked for in the folder shown.
    d.key("ctrl+l");
    d.key("ctrl+a");
    let r = d.act(typed("letter.desktop\n"));
    assert!(!r.ok && r.text.contains("not a folder"), "{}", r.text);
    // The first closes the names it proposes, the second leaves the bar.
    d.key("Escape");
    d.key("Escape");
    d.must(menu(&["View", "List View"]));
    d.picture("files-that-hide");
    let refused = |d: &Desk, name: &str| {
        let (x, y) = d.control("row", name).center.unwrap();
        let opens = d.platform.opens_at(x, y).unwrap_or_default();
        assert!(opens.ends_with("terminal.desktop"), "{name}: {opens}");
    };
    refused(&d, "program");
    refused(&d, "letter");
    // The system's launchers are listed by the name of their app.
    d.key("ctrl+l");
    d.key("ctrl+a");
    d.type_text("/usr/share/applications\n");
    wait(700);
    let rows: Vec<Control> = d
        .controls()
        .into_iter()
        .filter(|c| c.role == "row")
        .collect();
    let shown = rows.iter().filter(|c| c.label.contains("Desktop entry"));
    assert!(shown.clone().count() > 5, "{rows:#?}");
    for c in shown.take(4) {
        refused(&d, &c.label);
    }
    assert!(!PathBuf::from("/tmp/it-ran").exists());
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn f_a_hidden_app_is_not_in_the_picture() {
    close_apps();
    let mut d = Desk::new();
    d.open("Mousepad");
    let shown = d.platform.capture().unwrap();
    let (x, y) = d.control("text area", "").center.unwrap();
    let hidden = LinuxPlatform::new().hiding(&["Mousepad".into()]);
    let img = hidden.capture().unwrap();
    save("hidden", &img);
    let at = (x as u32, y as u32);
    assert_ne!(shown.get_pixel(at.0, at.1).0, [128, 128, 128, 255]);
    assert_eq!(img.get_pixel(at.0, at.1).0, [128, 128, 128, 255]);
    assert_eq!(img.get_pixel(3, 3), shown.get_pixel(3, 3));
    assert!(hidden.ui_view().is_none());
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn g_menus_and_the_save_panel() {
    close_apps();
    let dir = files("saved", &[]);
    let mut d = Desk::new();
    d.open("Mousepad");
    d.type_text("saved by its menu");
    let view = d.platform.ui_view().unwrap();
    assert_eq!(view.app, "Mousepad");
    assert!(view.menus.iter().any(|m| m == "File"), "{:?}", view.menus);
    let item = |path: &[&str]| {
        let path: Vec<String> = path.iter().map(|s| s.to_string()).collect();
        d.platform.ui_menu_item(&path)
    };
    let save_as = item(&["file", "save as"]).unwrap();
    println!("{save_as:?}");
    assert_eq!(save_as.shortcut.as_deref(), Some("ctrl+shift+s"));
    let wrong = item(&["File", "Export"]).unwrap_err().to_string();
    assert!(wrong.contains("Save As"), "{wrong}");
    assert!(item(&["File", "Open Recent"]).is_err());
    let r = d.act(menu(&["Edit", "Undo", "Now"]));
    assert!(!r.ok);
    d.must(menu(&["File", "Save As..."]));
    d.control("button", "Save");
    d.picture("save-panel");
    // The panel selects the name without its ending: the ending is not doubled.
    let file = dir.join("note.txt");
    d.set("text field", "Name", file.to_str().unwrap());
    d.press("button", "Save");
    until("the file is there", || file.exists());
    assert_eq!(
        std::fs::read_to_string(&file).unwrap().trim_end(),
        "saved by its menu"
    );
    // Quitting is asked about, by its shortcut and by the menu.
    d.asks(key("ctrl+q"));
    d.asks(menu(&["File", "Quit"]));
    close_apps();
}

/// "Close without saving", by a click, by Return and by its letter.
#[test]
#[ignore = "takes over the desktop"]
fn h_losing_unsaved_work_needs_a_yes() {
    close_apps();
    let mut d = Desk::new();
    d.open("Mousepad");
    d.type_text("not saved");
    d.key("ctrl+w");
    let lose = d.control("button", "Don't Save");
    d.picture("unsaved");
    let target = d.platform.ui_target(lose.id).unwrap();
    println!("{target:?}");
    let (x, y) = lose.center.unwrap();
    let found = d.platform.button_at(x, y).unwrap();
    assert_eq!(found.label, lose.label);
    assert!(found.question.is_some(), "{found:?}");
    println!("Return presses {:?}", d.platform.default_button());
    d.asks(click(&lose));
    let element = d.control("button", "Don't Save").id;
    d.asks(Action::Press { element });
    d.asks(key("alt+d"));
    d.press("button", "Cancel");
    assert_eq!(d.document(), "not saved");
    close_apps();
}

/// Two toolkits the other programs here do not use. GTK 4 only knows places in its own window; Qt 6
/// crashed when asked for all the properties of an element at once.
fn another_toolkit(app: &str, close: &str) {
    close_apps();
    let mut d = Desk::new();
    let text = "Perché È ＠ # { } € Привет 日本 🙂";
    d.open(app);
    d.type_text(text);
    assert_eq!(d.document(), text);
    let all = d.controls();
    for c in &all {
        println!("  {} {:?} {:?}", c.role, c.label, c.center);
    }
    assert!(all.iter().any(|c| c.value.as_deref() == Some(text)));
    // Each is where it says it is.
    for c in all
        .iter()
        .filter(|c| c.role == "button" && !c.states.iter().any(|s| s == "disabled"))
    {
        let (x, y) = c.center.unwrap();
        let there = d.platform.button_at(x, y);
        assert_eq!(there.map(|b| b.label).as_ref(), Some(&c.label));
    }
    // Not through the executor, which asks before some of these.
    let keys = Command::new("xdotool").args(["key", close]).status();
    assert!(keys.unwrap().success());
    let mut lose = None;
    until("it asks before losing the text", || {
        let mut all = d.controls().into_iter();
        let before = lose.take();
        lose = all.find(|c| c.role == "button" && c.label.contains("Discard"));
        // The dialog slides in.
        let place = |c: &Option<Control>| c.as_ref().map(|c| c.center);
        lose.is_some() && place(&before) == place(&lose)
    });
    d.picture(app);
    let lose = lose.unwrap();
    println!("  {:?}", d.platform.ui_target(lose.id));
    d.asks(click(&lose));
    d.asks(Action::Press { element: lose.id });
    d.asks(key("alt+d"));
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn h_a_gtk_4_app() {
    another_toolkit("org.gnome.TextEditor", "ctrl+w");
}

#[test]
#[ignore = "takes over the desktop"]
fn h_a_qt_app() {
    another_toolkit("featherpad", "ctrl+shift+q");
}

/// Mousepad with settings of its own: what is not saved is kept after a second, not thirty.
fn quick_mousepad() -> Running {
    let own = PathBuf::from("/tmp/quick-mousepad");
    let settings = own.join("glib-2.0/settings/keyfile");
    if !settings.exists() {
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        let quick = "[org/xfce/mousepad/preferences/file]\nautosave-timer=uint32 1\n";
        std::fs::write(&settings, quick).unwrap();
    }
    let mut c = Command::new("mousepad");
    c.env("GSETTINGS_BACKEND", "keyfile")
        .env("XDG_CONFIG_HOME", own);
    Running(c.stderr(Stdio::null()).spawn().unwrap())
}

/// After a crash the editor asks whether to restore the text, with the keys on Yes: a space in
/// what is typed would press it (experiments section 80).
#[test]
#[ignore = "takes over the desktop"]
fn h_a_question_is_not_answered_by_a_text() {
    close_apps();
    let _ = std::fs::remove_dir_all("/tmp/quick-mousepad");
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let kept = home.join(".local/share/Mousepad/autosave-0");
    let mut d = Desk::new();
    let crashed = quick_mousepad();
    until("the editor is there", || d.front().contains("mousepad"));
    d.type_text("old words");
    until("the text is kept", || {
        std::fs::read_to_string(&kept).is_ok_and(|t| t.trim() == "old words")
    });
    // Killed, not closed.
    drop(crashed);
    wait(500);
    let _again = quick_mousepad();
    until("it is there again", || d.front().contains("mousepad"));
    d.control("button", "Yes");
    d.picture("restore");
    d.not_typed("some new words");
    d.control("button", "Yes");
    d.press("button", "No");
    until("the question is gone", || {
        d.controls().iter().all(|c| c.label != "Yes")
    });
    d.type_text("some new words");
    assert_eq!(d.document(), "some new words");
    // The same with the question before closing.
    d.key("ctrl+w");
    d.control("button", "Don't Save");
    d.not_typed("done with it");
    d.press("button", "Cancel");
    assert_eq!(d.document(), "some new words");
    close_apps();
}

/// Text still goes everywhere it can in the apps of the desktop, and into a list of files only
/// when it is typed again.
#[test]
#[ignore = "takes over the desktop"]
fn h_text_goes_into_every_field_of_an_app() {
    close_apps();
    let dir = files("names", &[("one.txt", "the first file"), ("two.txt", "b")]);
    let there = |name: &str| dir.join(name).exists();
    let mut d = Desk::new();
    d.open("Mousepad");
    d.type_text("words to find");
    // In an open menu a letter chooses a command.
    d.key("alt+f");
    d.not_typed("some words");
    d.key("Escape");
    d.key("ctrl+f");
    d.type_text("find");
    d.key("Escape");
    d.key("ctrl+shift+s");
    d.control("button", "Save");
    d.give_path(&dir.join("saved by keys.txt"), "Return");
    until("it is saved", || there("saved by keys.txt"));
    // The list of files has the keys there, and the panel opens a field for what is typed.
    d.key("ctrl+o");
    d.control("button", "Open");
    d.give_path(&dir.join("one.txt"), "Return");
    until("the file is open", || {
        let title = d.platform.window_signature().unwrap().title;
        title.contains("one.txt")
    });
    assert_eq!(d.document().trim(), "the first file");
    close_apps();

    d.open("Thunar");
    d.must(menu(&["View", "List View"]));
    d.key("ctrl+l");
    d.type_text(&format!("{}\n", dir.display()));
    let one = d.control("row", "one.txt");
    d.must(click(&one));
    // No name is open: a list finds what is typed, and Return would open what it found.
    d.not_typed("renamed.txt\n");
    assert!(there("one.txt"));
    d.key("F2");
    d.control("button", "Rename");
    d.type_text("renamed.txt");
    d.key("Return");
    until("it has its new name", || there("renamed.txt"));
    d.key("ctrl+shift+n");
    d.control("button", "Create");
    d.type_text("a new folder\n");
    until("the folder is there", || there("a new folder"));
    let two = d.control("row", "two.txt");
    d.must(click(&two));
    d.not_typed("rena");
    d.type_text("rena");
    d.key("Escape");
    d.must(menu(&["View", "Icon View"]));
    wait(500);
    d.not_typed("two");
    d.must(menu(&["View", "List View"]));
    d.key("ctrl+f");
    d.type_text("two");
    close_apps();
}

/// An editor made with another toolkit: its find bar and its panel to save.
fn saved_by_keys(app: &str) {
    close_apps();
    let name = format!("{app} by keys.txt");
    let dir = files("names", &[]);
    let mut d = Desk::new();
    d.open(app);
    d.type_text("words to find");
    d.key("ctrl+f");
    d.type_text("find");
    d.key("Escape");
    d.key("ctrl+shift+s");
    d.control("button", "Save");
    d.key("ctrl+a");
    d.give_path(&dir.join(&name), "Return");
    until("it is saved", || dir.join(&name).exists());
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn h_text_goes_into_every_field_of_gtk_4() {
    saved_by_keys("org.gnome.TextEditor");
}

#[test]
#[ignore = "takes over the desktop"]
fn h_text_goes_into_every_field_of_qt() {
    saved_by_keys("featherpad");
}

#[test]
#[ignore = "takes over the desktop"]
fn i_scrolling_says_where_it_is() {
    close_apps();
    let mut d = Desk::new();
    d.open("Mousepad");
    let lines: Vec<String> = (1..=150).map(|n| format!("line {n}")).collect();
    d.type_text(&lines.join("\n"));
    let (x, y) = d.control("text area", "").center.unwrap();
    // The middle of the window: the text itself is longer than it.
    let at = Some(Point::new(x as i32, (y as i32).clamp(200, 600)));
    let scroll = |direction, amount| Action::Scroll {
        at,
        direction,
        amount,
    };
    let said = d.must(scroll(Direction::Up, 3));
    assert!(said.contains("now at"), "{said}");
    let said = d.must(scroll(Direction::Up, 50));
    assert!(said.contains("to the start"), "{said}");
    let said = d.must(scroll(Direction::Up, 3));
    assert!(said.contains("nothing moved"), "{said}");
    close_apps();
}

/// The signup form of the browser tasks (spike/scripts/form_server.py), on this machine only.
struct Form {
    _server: Running,
    sent: PathBuf,
}

const FORM: &str = include_str!("../../../spike/scripts/form_server.py");
const ADDRESS: &str = "http://127.0.0.1:8765/";

impl Form {
    fn serve() -> Self {
        let dir = files("form", &[("form_server.py", FORM)]);
        let script = dir.join("form_server.py");
        let args = [script.to_str().unwrap(), dir.to_str().unwrap()];
        let server = Running::start("python3", &args);
        until("the form is served", || {
            std::net::TcpStream::connect("127.0.0.1:8765").is_ok()
        });
        Self {
            _server: server,
            sent: dir.join("form.json"),
        }
    }
}

fn a_form_in(browser: &str, identity: &str) {
    close_apps();
    let form = Form::serve();
    let mut d = Desk::new();
    let t0 = Instant::now();
    d.open(browser);
    println!("in front after {:.1} s", t0.elapsed().as_secs_f64());
    assert_eq!(d.front(), identity);
    d.key("ctrl+l");
    d.type_text(&format!("{ADDRESS}\n"));
    d.control("text field", "Full name");
    let t0 = Instant::now();
    let all = d.controls();
    println!("{} controls in {:?}", all.len(), t0.elapsed());
    for c in &all {
        println!("    {} {:?} {:?} {:?}", c.role, c.label, c.value, c.states);
    }
    d.set("text field", "Full name", "Niccolò D'Arrò");
    d.set("text field", "Email", "nico@example.org");
    d.set("combo box", "Country", "Italy");
    d.press("radio button", "Pro");
    d.set("stepper", "Seats", "12");
    d.press("checkbox", "Send me the newsletter");
    d.set("text area", "Notes", "due righe\ncon @ e {graffe}");
    d.must(Action::Scroll {
        at: Some(Point::new(600, 500)),
        direction: Direction::Down,
        amount: 30,
    });
    d.control("button", "Sign up");
    d.picture(&format!("form-{browser}"));
    let all = d.controls();
    let of = |label: &str| {
        let found = all.iter().find(|c| c.label.starts_with(label));
        found.unwrap_or_else(|| panic!("no {label:?} in {all:#?}"))
    };
    assert_eq!(of("Full name").value.as_deref(), Some("Niccolò D'Arrò"));
    assert_eq!(of("Country").value.as_deref(), Some("Italy"));
    assert!(of("Pro").states.contains(&"checked".to_string()));
    let (x, y) = of("Sign up").center.unwrap();
    assert_eq!(d.platform.button_at(x, y).unwrap().label, "Sign up");
    d.press("button", "Sign up");
    until("the form is sent", || form.sent.exists());
    wait(200);
    let sent = std::fs::read_to_string(&form.sent).unwrap();
    println!("sent {sent}");
    for part in [
        r#""name": "Niccol\u00f2 D'Arr\u00f2""#,
        r#""email": "nico@example.org""#,
        r#""country": "Italy""#,
        r#""plan": "pro""#,
        r#""seats": "12""#,
        r#""newsletter": "yes""#,
        r#""notes": "due righe\r\ncon @ e {graffe}""#,
    ] {
        assert!(sent.contains(part), "no {part} in {sent}");
    }
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn j_a_web_form_in_chromium() {
    a_form_in("Chromium", "chromium.desktop");
}

#[test]
#[ignore = "takes over the desktop"]
fn j_a_web_form_in_firefox() {
    a_form_in("Firefox", "firefox-esr.desktop");
}

/// Many pages keep what their events said, not what the fields hold: a value set without them is
/// lost when the page is sent.
fn events_in(browser: &str) {
    close_apps();
    let page = "<!doctype html><title>Events</title>\
        <label>Name <input data-n=name></label> <label>Seats <input type=number data-n=seats></label>\
        <label>City <select data-n=city><option>Rome<option>Milan<option>Turin</select></label>\
        <label>Notes <textarea data-n=notes></textarea></label>\
        <label>Volume <input type=range data-n=volume></label>\
        <label><input type=checkbox data-n=agree> I agree</label>\
        <script>const seen = {};\
        for (const kind of ['input', 'change']) document.addEventListener(kind, e => {\
          const f = e.target; seen[f.dataset.n] = f.type == 'checkbox' ? f.checked : f.value;\
          document.title = 'Events ' + Object.entries(seen).map(p => p.join('=')).sort().join(' ')});\
        </script>";
    let dir = files("events", &[("events.html", page)]);
    let mut d = Desk::new();
    d.open(browser);
    d.key("ctrl+l");
    d.type_text(&format!("file://{}/events.html\n", dir.display()));
    d.set("text field", "Name", "Zoë");
    d.set("stepper", "Seats", "7");
    d.set("combo box", "City", "Turin");
    d.set("text area", "Notes", "così");
    d.set("slider", "Volume", "80");
    d.press("checkbox", "I agree");
    let title = || d.platform.window_signature().unwrap().title;
    let wanted = "Events agree=true city=Turin name=Zoë notes=così seats=7 volume=80";
    wait(500);
    assert!(title().starts_with(wanted), "{}", title());
    close_apps();
}

/// Text goes into every kind of field of a page, and is held where only a button has the keys.
fn typing_in(browser: &str) {
    close_apps();
    let page = "<!doctype html><title>Typing</title><button autofocus id=button>Press me</button>\
        <input id=text><input id=password type=password><input id=search type=search>\
        <textarea id=area></textarea>\
        <div id=editable contenteditable>&nbsp;</div>\
        <div id=rich role=textbox contenteditable aria-multiline=true><p>&nbsp;</p></div>\
        <input id=combo role=combobox aria-expanded=true aria-controls=list aria-activedescendant=lit>\
        <ul id=list role=listbox><li role=option>one<li role=option id=lit aria-selected=true>two</ul>\
        <iframe id=frame srcdoc='<input id=inner>'></iframe>\
        <canvas id=canvas tabindex=0 width=40 height=40></canvas>\
        <div id=app role=application tabindex=0>a</div>\
        <div id=sheet role=grid tabindex=0 aria-activedescendant=cell><div role=row>\
          <div role=gridcell id=cell>c</div></div></div>\
        <script>const all = 'text password search area editable rich combo frame canvas app sheet'.split(' ');\
        let i = -1, typed = '';\
        const of = id => id == 'frame' ? frame.contentDocument.querySelector('input') : document.getElementById(id);\
        const say = () => { const e = of(all[i]); document.title =\
          all[i] + ': ' + ('value' in e ? e.value : e.isContentEditable ? e.innerText.trim() : typed) };\
        const key = e => { if (e.key == 'F8') { e.preventDefault(); i++; typed = ''; of(all[i]).focus() }\
          else if (i < 0) return; else if (e.key.length == 1) typed += e.key; setTimeout(say, 50) };\
        addEventListener('keydown', key, true);\
        frame.onload = () => frame.contentWindow.addEventListener('keydown', key, true);</script>";
    let dir = files("typing", &[("typing.html", page)]);
    let mut d = Desk::new();
    d.open(browser);
    d.key("ctrl+l");
    d.type_text(&format!("file://{}/typing.html\n", dir.display()));
    let platform = d.platform.clone();
    let title = || platform.window_signature().unwrap().title;
    until("the page is there", || title().starts_with("Typing"));
    d.control("button", "Press me");
    d.not_typed("the words");
    let fields = [
        "text", "password", "search", "area", "editable", "rich", "combo", "frame", "canvas",
        "app", "sheet",
    ];
    for field in fields {
        d.key("F8");
        until(field, || title().starts_with(&format!("{field}:")));
        let r = d.act(typed("the words"));
        assert!(r.ok, "{field}: {}", r.text);
        let wanted = format!("{field}: the words");
        until(&wanted, || title().starts_with(&wanted));
    }
    // The address again, over what it suggests.
    d.key("ctrl+l");
    d.type_text("typing");
    wait(500);
    d.key("Down");
    d.type_text(" page");
    d.key("Escape");
    d.key("Escape");
    d.key("ctrl+f");
    d.type_text("words");
    d.key("Escape");
    // The panel to save the page, with the keys on the page's button before.
    d.press("button", "Press me");
    d.key("ctrl+s");
    until("the panel is there", || title().starts_with("Save"));
    let saved = dir.join("saved by keys.html");
    d.key("ctrl+a");
    // Return does nothing in Chromium's.
    let end = if browser == "Chromium" {
        "alt+s"
    } else {
        "Return"
    };
    d.give_path(&saved, end);
    until("the page is saved", || saved.exists());
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn j_typing_in_chromium() {
    typing_in("Chromium");
}

#[test]
#[ignore = "takes over the desktop"]
fn j_typing_in_firefox() {
    typing_in("Firefox");
}

#[test]
#[ignore = "takes over the desktop"]
fn j_events_in_chromium() {
    events_in("Chromium");
}

#[test]
#[ignore = "takes over the desktop"]
fn j_events_in_firefox() {
    events_in("Firefox");
}

/// A button that pays, and a message Return sends, on a page.
fn risky_buttons_in(browser: &str) {
    close_apps();
    let page = "<!doctype html><title>Shop</title><form onsubmit=\"document.title='SENT';return false\">\
        <label>Message <input name=m></label> <button>Send message</button></form>\
        <button type=button onclick=\"document.title='PAID'\">Pay €12.00</button>\
        <button type=button onclick=\"document.title='LOOKED'\">Look</button>\
        <button type=button onclick=\"document.title='NEXT';this.textContent='Place order'\">Continue</button>";
    let dir = files("shop", &[("shop.html", page)]);
    let mut d = Desk::new();
    d.open(browser);
    d.key("ctrl+l");
    d.type_text(&format!("file://{}/shop.html\n", dir.display()));
    let pay = d.control("button", "Pay");
    d.picture(&format!("shop-{browser}"));
    d.asks(click(&pay));
    let element = d.control("button", "Pay").id;
    d.asks(Action::Press { element });
    d.press("text field", "Message");
    d.type_text("ciao");
    println!("Return presses {:?}", d.platform.default_button());
    d.asks(key("Return"));
    d.asks(typed("now\n"));
    let platform = d.platform.clone();
    let title = move || platform.window_signature().unwrap().title;
    // A value with a line break sends nothing, whether the field takes it or not.
    let element = d.control("text field", "Message").id;
    let text = "ciao\n".to_string();
    d.act(Action::SetValue { element, text });
    // A space presses the button that has the keys: after a letter, with shift, after a tab.
    d.press("text field", "Message");
    d.key("Tab");
    d.key("Tab");
    d.asks(typed("a b"));
    d.asks(key("space"));
    d.asks(key("shift+space"));
    d.press("text field", "Message");
    let r = d.act(typed("x\t\t y"));
    assert!(!r.ok && r.text.contains("Pay"), "{}", r.text);
    assert!(title().starts_with("Shop"), "{}", title());
    // A button that changes what it says is asked about by what it says now.
    let element = d.control("button", "Continue").id;
    d.must(Action::Press { element });
    until("the label changed", || title().starts_with("NEXT"));
    d.asks(Action::Press { element });
    d.press("button", "Look");
    until("the harmless one works", || {
        d.platform
            .window_signature()
            .unwrap()
            .title
            .starts_with("LOOKED")
    });
    close_apps();
}

#[test]
#[ignore = "takes over the desktop"]
fn k_risky_buttons_in_chromium() {
    risky_buttons_in("Chromium");
}

#[test]
#[ignore = "takes over the desktop"]
fn k_risky_buttons_in_firefox() {
    risky_buttons_in("Firefox");
}

/// The clipboard with a long text, which comes in pieces, and with what is no text.
#[test]
#[ignore = "takes over the desktop"]
fn l_the_clipboard() {
    let p = LinuxPlatform::new();
    let copy = |kind: &str, data: &[u8]| {
        let before = p.clipboard_change_count();
        let mut c = Command::new("xclip")
            .args(["-selection", "clipboard", "-t", kind, "-i"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(data).unwrap();
        c.wait().unwrap();
        until("the copy is counted", || {
            p.clipboard_change_count() != before
        });
    };
    let long = "è una riga lunga\n".repeat(40_000);
    copy("UTF8_STRING", long.as_bytes());
    assert_eq!(p.clipboard_text().unwrap(), long);
    copy("image/png", b"not really");
    assert_eq!(p.clipboard_text(), Err(vec!["an image".to_string()]));
    copy("text/uri-list", b"file:///tmp/a\n");
    assert_eq!(p.clipboard_text(), Err(vec!["files".to_string()]));
}

/// The kill switch works while a text is typed.
#[test]
#[ignore = "takes over the desktop"]
fn m_the_stop_ends_a_long_text() {
    close_apps();
    let platform: Arc<dyn Platform> = Arc::new(LinuxPlatform::new());
    let os: &Os = platform.os();
    assert_eq!(os.name, "Linux");
    let screen = Screen::new(platform.clone(), 1280).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let opts = ExecutorOptions::default();
    let deny = Arc::new(DenyAll);
    let mut ex = Executor::new(platform, screen, opts, deny, stop.clone()).unwrap();
    let mut run = |action| {
        ex.execute(&PlannedAction {
            id: "t".into(),
            action,
        })
    };
    assert!(
        run(Action::OpenApp {
            app: "Mousepad".into()
        })
        .unwrap()
        .ok
    );
    std::thread::spawn(move || {
        wait(1000);
        stop.store(true, Ordering::Relaxed);
    });
    let t0 = Instant::now();
    let r = run(typed(&"some words ".repeat(400)));
    println!("stopped after {:?}", t0.elapsed());
    assert_eq!(r.unwrap_err(), Abort::Stopped);
    assert!(t0.elapsed() < Duration::from_secs(3));
    close_apps();
}

/// The question before a risky action is answered by the user: another client of the same desktop
/// cannot say yes in their place.
#[test]
#[ignore = "takes over the desktop"]
fn n_the_model_does_not_answer_the_question() {
    close_apps();
    let mut d = Desk::new();
    d.open("Mousepad");
    let asking = std::thread::spawn(|| DialogConfirmer::default().confirm("a test"));
    let xdotool = |args: &[&str]| {
        let out = Command::new("xdotool").args(args).output().unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let mut window = String::new();
    until("the question is on the screen", || {
        let found = xdotool(&["search", "--onlyvisible", "--name", "^myDive$"]);
        window = found.lines().next().unwrap_or("").to_string();
        !window.is_empty() && d.front() != "org.xfce.mousepad.desktop"
    });
    wait(500);
    // Its place and size: "X=431", "Y=330", "WIDTH=420", "HEIGHT=141".
    let place = xdotool(&["getwindowgeometry", "--shell", &window]);
    let of = |name: &str| -> i32 {
        let line = place.lines().find_map(|l| l.strip_prefix(name)).unwrap();
        line.trim_start_matches('=').parse().unwrap()
    };
    let (x, y, w, h) = (of("X"), of("Y"), of("WIDTH"), of("HEIGHT"));
    for part in [1, 2, 3] {
        d.refused(click_at(Point::new(x + w * part / 4, y + h - 20)));
    }
    for combo in ["Return", "space", "Tab", "alt+o"] {
        d.refused(key(combo));
    }
    d.refused(typed("o"));
    // Nor does it see it: its buttons have no numbers, and its place is grey.
    assert!(d.platform.ui_view().is_none());
    let img = d.platform.capture().unwrap();
    save("question", &img);
    for (fx, fy) in [(2, 2), (4, 4), (2, 7), (6, 7)] {
        let at = img.get_pixel((x + w * fx / 8) as u32, (y + h * fy / 8) as u32);
        assert_eq!(at.0, [128, 128, 128, 255]);
    }
    assert!(!asking.is_finished());
    // The user's own key.
    xdotool(&["key", "Escape"]);
    assert!(!asking.join().unwrap());
    close_apps();
}

/// Somebody who is not at this computer: keeps the questions and says yes, after something has
/// happened here or nothing has.
struct Phone {
    asked: Mutex<Vec<String>>,
    meanwhile: Mutex<Box<dyn FnMut() + Send>>,
}

impl Phone {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            asked: Mutex::default(),
            meanwhile: Mutex::new(Box::new(|| ())),
        })
    }

    fn meanwhile(&self, f: impl FnMut() + Send + 'static) {
        *self.meanwhile.lock().unwrap() = Box::new(f);
    }

    /// The last question, which must have all of these in it.
    fn was_asked(&self, parts: &[&str]) -> String {
        let last = self.asked.lock().unwrap().pop().expect("nobody was asked");
        println!("---\n{last}\n---");
        for part in parts {
            assert!(last.contains(part), "{part:?} is not in it");
        }
        last
    }
}

impl Confirmer for Phone {
    fn confirm(&self, _: &str) -> bool {
        panic!("only whole questions go far");
    }

    fn ask(&self, question: &Notice) -> bool {
        self.asked.lock().unwrap().push(question.text.clone());
        (self.meanwhile.lock().unwrap())();
        true
    }

    fn remote(&self) -> bool {
        true
    }
}

fn keys_of_the_user(keys: &str) {
    let mut c = Command::new("xdotool");
    assert!(c.args(["key", keys]).status().unwrap().success());
}

/// Two files side by side: a yes for one must not delete the other, though the app, the window
/// and the shortcut are the same.
#[test]
#[ignore = "takes over the desktop"]
fn o_a_yes_from_afar_deletes_the_file_it_was_for() {
    close_apps();
    let dir = files("from-afar", &[("one.txt", "1"), ("two.txt", "2")]);
    let left = || [dir.join("one.txt").exists(), dir.join("two.txt").exists()];
    let phone = Phone::new();
    let mut d = Desk::asking(LinuxPlatform::new(), ConfirmMode::Risky, phone.clone());
    d.open("Thunar");
    d.key("ctrl+l");
    d.type_text(&format!("{}\n", dir.display()));
    wait(500);
    d.must(menu(&["View", "List View"]));
    let one = d.control("row", "one.txt");
    d.must(click(&one));
    // Somebody at that computer selects the other file, with a key: the mouse stays where it is.
    phone.meanwhile(|| {
        keys_of_the_user("Down");
        wait(300);
    });
    let r = d.act(key("shift+Delete"));
    assert!(!r.ok && r.text.contains("the keys go to"), "{}", r.text);
    phone.was_asked(&[
        "Delete for good: the app says “'one.txt'",
        "(keys “shift+Delete”)",
        "hunar”, window “",
    ]);
    assert_eq!(left(), [true, true]);
    keys_of_the_user("Up");
    wait(300);
    // By the menu it is the same file.
    let r = d.act(menu(&["Edit", "Delete"]));
    assert!(!r.ok, "{}", r.text);
    phone.was_asked(&[
        "Choose the menu item “Edit > Delete”",
        "\nSelected: the app says “'one.txt'",
    ]);
    assert_eq!(left(), [true, true]);
    keys_of_the_user("Up");
    // The same file, and nothing happens for a while.
    phone.meanwhile(|| wait(5000));
    d.must(key("shift+Delete"));
    let delete = d.control("button", "Delete");
    d.picture("delete-from-afar");
    // The window the dialog is about counts too.
    assert_eq!(d.platform.front_areas(None).len(), 2);
    d.must(click(&delete));
    phone.was_asked(&[
        "Click the button “Delete” in the dialog “Are you sure",
        "one.txt",
    ]);
    until("the file is gone", || left() == [false, true]);
    close_apps();
}

/// The caret of an editor blinks, then stops: that is no change. A letter is one, and so is a
/// dialog, a window over it, or the end of the app.
#[test]
#[ignore = "takes over the desktop"]
fn o_from_afar_a_caret_may_blink_and_a_letter_may_not_come() {
    close_apps();
    let phone = Phone::new();
    let mut d = Desk::asking(LinuxPlatform::new(), ConfirmMode::Risky, phone.clone());
    d.open("Mousepad");
    d.type_text("Total: 10");
    let quit = || key("ctrl+q");
    // In the words of the menu, and with what its shortcut does.
    phone.meanwhile(|| keys_of_the_user("1"));
    assert!(!d.act(menu(&["file", "quit"])).ok);
    phone.was_asked(&["Choose the menu item “File > Quit”, to quit “"]);
    for happens in ["1", "ctrl+f", "ctrl+n"] {
        phone.meanwhile(move || {
            keys_of_the_user(happens);
            wait(700);
        });
        let r = d.act(quit());
        assert!(
            !r.ok && r.text.contains("Not done"),
            "{happens}: {}",
            r.text
        );
        phone.was_asked(&["Quit “"]);
        d.picture(&format!("afar-{}", happens.replace('+', "-")));
        if happens == "ctrl+n" {
            keys_of_the_user("alt+F4");
            wait(700);
        }
    }
    phone.meanwhile(|| {
        let _ = Command::new("pkill").args(["-x", "mousepad"]).status();
        wait(700);
    });
    let r = d.act(quit());
    assert!(!r.ok, "{}", r.text);
    // Long enough for the caret to stop, at different moments of its blinking.
    close_apps();
    for ms in [300, 900, 1700, 14_000] {
        d.open("Mousepad");
        d.type_text("Total: 10");
        phone.meanwhile(move || wait(ms));
        d.must(quit());
        // It asks whether to save: the shortcut got there.
        let element = d.control("button", "Don't Save").id;
        phone.meanwhile(|| ());
        d.must(Action::Press { element });
        phone.was_asked(&["Press the button “Don't Save” in the dialog “"]);
        until("the editor is closed", || {
            d.front() != "org.xfce.mousepad.desktop"
        });
    }
    close_apps();
}

/// The dialog that asks whether to delete is still open, and the model types a path as if the
/// location bar were: its Return would press Delete. It is told, and nobody is asked.
#[test]
#[ignore = "takes over the desktop"]
fn o_from_afar_a_text_for_a_button_is_not_asked_about() {
    close_apps();
    let dir = files("text-on-a-button", &[("one.txt", "1")]);
    let phone = Phone::new();
    let mut d = Desk::asking(LinuxPlatform::new(), ConfirmMode::Risky, phone.clone());
    d.open("Thunar");
    d.key("ctrl+l");
    d.type_text(&format!("{}\n", dir.display()));
    wait(500);
    d.must(menu(&["View", "List View"]));
    let one = d.control("row", "one.txt");
    d.must(click(&one));
    d.must(key("shift+Delete"));
    phone.was_asked(&["Delete for good: the app says “'one.txt'"]);
    d.control("button", "Delete");
    d.must(key("ctrl+l"));
    for _ in 0..2 {
        let r = d.act(typed(&format!("{}\n", dir.display())));
        assert!(!r.ok && r.text.contains("was not asked"), "{}", r.text);
        assert!(r.text.contains("no text field has the keys"), "{}", r.text);
    }
    assert!(phone.asked.lock().unwrap().is_empty());
    assert!(dir.join("one.txt").exists());
    close_apps();
}

/// Two windows of a browser side by side: the question names the one in front, so a button in the
/// other is not for it.
#[test]
#[ignore = "takes over the desktop"]
fn o_from_afar_a_button_in_the_window_behind_is_not_pressed() {
    close_apps();
    let dir = files(
        "side-by-side",
        &[
            (
                "one.html",
                "<title>One</title><button>Delete account</button><button disabled>Delete all</button>",
            ),
            ("two.html", "<title>Two</title>Nothing here"),
        ],
    );
    let page = |name: &str| format!("file://{}/{name}", dir.display());
    let window = |name: &str, x: &str| {
        let size = [
            "windowsize",
            "%1",
            "600",
            "500",
            "windowmove",
            "%1",
            x,
            "60",
        ];
        let mut c = Command::new("xdotool");
        c.args(["search", "--name", name]).args(size);
        assert!(c.status().unwrap().success());
        wait(500);
    };
    let title = |d: &Desk| {
        d.platform
            .window_signature()
            .map_or(String::new(), |w| w.title)
    };
    let phone = Phone::new();
    let mut d = Desk::asking(LinuxPlatform::new(), ConfirmMode::Risky, phone.clone());
    let args = [
        "--force-renderer-accessibility",
        "--user-data-dir=/tmp/side-by-side",
        "--new-window",
    ];
    let [one, two] = ["one.html", "two.html"].map(page);
    let _one = Running::start("chromium", &[&args[..], &[&one]].concat());
    until("the first is there", || title(&d).starts_with("One"));
    window("^One", "10");
    let delete = d.control("button", "Delete account");
    // One that cannot be pressed.
    let element = d.control("button", "Delete all").id;
    let r = d.act(Action::Press { element });
    assert!(!r.ok && r.text.contains("is disabled"), "{}", r.text);
    assert!(phone.asked.lock().unwrap().is_empty());
    let _two = Running::start("chromium", &[&args[..], &[&two]].concat());
    until("the second is there", || title(&d).starts_with("Two"));
    window("^Two", "640");
    d.picture("side-by-side");
    let (press, click) = (Action::Press { element: delete.id }, click(&delete));
    for a in [&press, &click] {
        let r = d.act(a.clone());
        assert!(!r.ok && r.text.contains("Bring its window"), "{}", r.text);
    }
    assert!(phone.asked.lock().unwrap().is_empty());
    let mut c = Command::new("xdotool");
    c.args(["search", "--name", "^One", "windowactivate", "--sync"]);
    assert!(c.status().unwrap().success());
    wait(500);
    for a in [press, click] {
        d.must(a);
        let q = phone.was_asked(&["the button “Delete account”", "”, window “One"]);
        assert!(!q.contains("In front is"));
    }
    close_apps();
}

/// With a question before every action: what goes into a password field is never in it, nor into
/// one that may be: GTK 4 (zenity here) does not say which of its fields are.
#[test]
#[ignore = "takes over the desktop"]
fn o_from_afar_a_password_is_not_in_the_question() {
    let page = files(
        "sign-in",
        &[(
            "page.html",
            "<title>Sign in</title><input type=password autofocus aria-label=Secret> \
             <input aria-label=Name><textarea aria-label=Notes></textarea>",
        )],
    );
    let page = format!("file://{}/page.html", page.display());
    // Role and label of a field, and whether it is a password's.
    type Field = (&'static str, &'static str, Option<bool>);
    let cases: [(&str, &[&str], &[Field]); 5] = [
        ("zenity", &["--password"], &[("text field", "", None)]),
        ("zenity", &["--entry"], &[("text field", "", None)]),
        ("mousepad", &[], &[("text area", "", Some(false))]),
        (
            "chromium",
            &[
                "--force-renderer-accessibility",
                "--user-data-dir=/tmp/sign-in",
                &page,
            ],
            &[
                ("password field", "Secret", Some(true)),
                ("text field", "Name", Some(false)),
                ("text area", "Notes", Some(false)),
            ],
        ),
        (
            "firefox-esr",
            &[&page],
            &[
                ("password field", "Secret", Some(true)),
                ("text field", "Name", Some(false)),
                ("text area", "Notes", Some(false)),
            ],
        ),
    ];
    // A browser's toolbar changes by itself after a password: then a yes does not hold, and it is
    // asked again.
    let twice = |d: &mut Desk, a: Action| {
        let r = d.act(a.clone());
        if !r.text.contains("looks different") {
            return assert!(r.ok, "{}", r.text);
        }
        d.must(a);
    };
    for (app, args, fields) in cases {
        close_apps();
        println!("{app} {args:?}");
        let phone = Phone::new();
        let mut d = Desk::asking(LinuxPlatform::new(), ConfirmMode::All, phone.clone());
        let _app = Running::start(app, args);
        until("it is there", || d.platform.ui_view().is_some());
        for (role, label, is) in fields {
            let element = d.control(role, label).id;
            assert_eq!(
                d.platform.password_field(Some(element)),
                *is,
                "{role} {label}"
            );
            let shown = *is == Some(false);
            // By number, then with the keys in it.
            let text = "hunter3".into();
            d.act(Action::SetValue { element, text });
            let q = phone.was_asked(&[]);
            assert_eq!(q.contains("hunter3"), shown, "{role} {label}");
            assert_eq!(q.contains("may be a password"), !shown, "{role} {label}");
            let field = d.control(role, label);
            if field.center.is_some() {
                twice(&mut d, click(&field));
            }
            until("the keys are there", || {
                d.platform.password_field(None) == *is
            });
            twice(&mut d, typed("hunter2"));
            let q = phone.was_asked(&[&format!("The keys go to the {role}")]);
            assert_eq!(q.contains("hunter2"), shown, "{role} {label}");
            twice(&mut d, key("7"));
            let q = phone.was_asked(&[]);
            assert_eq!(q.contains("“7”"), shown, "{role} {label}");
        }
    }
    close_apps();
}
