//! Somebody who does not see the screen answers the questions, minutes later: what they are told,
//! and that their yes holds only for what they were asked about.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use image::{Rgba, RgbaImage};
use mydive_core::action::{Action, ActionResult, Button, PlannedAction, Point};
use mydive_core::executor::{Abort, ConfirmMode, Confirmer, Executor, ExecutorOptions};
use mydive_core::platform::{PASSWORD_FIELD, Platform, TypingTarget, UiTarget, WindowSig};
use mydive_core::{Notice, Os, Screen};

const MAIL: &str = "/Applications/Mail.app";
const BLENDER: &str = "/Applications/Blender.app";

struct World {
    calls: Vec<String>,
    mouse: (f64, f64),
    front: String,
    window: WindowSig,
    /// The button under every click, which Return presses too.
    button: Option<UiTarget>,
    field: Option<UiTarget>,
    password: Option<bool>,
    clipboard: (&'static str, i64),
    locked: bool,
    /// Black rectangles on the screen: x, y, width, height.
    marks: Vec<[u32; 4]>,
    /// The screen never looks the same twice.
    restless: bool,
    captures: u32,
}

fn send_button() -> UiTarget {
    UiTarget {
        app: Some(MAIL.into()),
        center: Some((100.0, 100.0)),
        role: "button".into(),
        label: "Send".into(),
        question: None,
    }
}

impl Default for World {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            mouse: (0.0, 0.0),
            front: MAIL.into(),
            window: WindowSig {
                pid: 1,
                title: "To: anna@example.com".into(),
                sheets: 0,
            },
            button: Some(send_button()),
            field: None,
            password: Some(false),
            clipboard: ("", 1),
            locked: false,
            marks: Vec::new(),
            restless: false,
            captures: 0,
        }
    }
}

struct Fake(Mutex<World>);

impl Fake {
    fn world<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }
    fn log(&self, s: String) -> Result<()> {
        self.world(|w| w.calls.push(s));
        Ok(())
    }
}

impl Platform for Fake {
    fn os(&self) -> &'static Os {
        &mydive_macos::MACOS
    }
    fn screen_size(&self) -> Result<(f64, f64)> {
        Ok((800.0, 600.0))
    }
    fn capture(&self) -> Result<RgbaImage> {
        let mut img = RgbaImage::from_pixel(800, 600, Rgba([240, 240, 240, 255]));
        self.world(|w| {
            w.captures += 1;
            let mut marks = w.marks.clone();
            if w.restless {
                marks.push([w.captures * 20, 300, 10, 10]);
            }
            for [x, y, width, height] in marks {
                for (x, y) in (y..y + height).flat_map(|y| (x..x + width).map(move |x| (x, y))) {
                    img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                }
            }
        });
        Ok(img)
    }
    fn mouse_position(&self) -> Result<(f64, f64)> {
        Ok(self.world(|w| w.mouse))
    }
    fn mouse_move(&self, x: f64, y: f64) -> Result<()> {
        self.world(|w| w.mouse = (x, y));
        Ok(())
    }
    fn click(&self, _: Button, _: u8, _: &[String]) -> Result<()> {
        self.log("click".into())
    }
    fn drag(&self, _: (f64, f64), _: (f64, f64), _: &[String]) -> Result<()> {
        self.log("drag".into())
    }
    fn scroll(&self, _: i32, _: i32) -> Result<()> {
        self.log("scroll".into())
    }
    fn key_combo(&self, keys: &[String]) -> Result<()> {
        self.log(format!("key {}", keys.join("+")))
    }
    fn key_hold(&self, keys: &[String], _: f64) -> Result<()> {
        self.log(format!("hold {}", keys.join("+")))
    }
    fn type_text(&self, text: &str) -> Result<()> {
        self.log(format!("type {text}"))
    }
    fn paste_script(&self, text: &str) -> Result<bool> {
        self.log(format!("paste {text}")).map(|()| true)
    }
    fn open_app(&self, name: &str) -> Result<()> {
        self.log(format!("open {name}"))
    }
    fn app_path(&self, name: &str) -> Option<String> {
        Some(format!("/Applications/{name}.app"))
    }
    fn front_app(&self) -> Option<String> {
        Some(self.world(|w| w.front.clone()))
    }
    fn host_apps(&self) -> Vec<String> {
        vec!["/Applications/Claude.app".into()]
    }
    fn window_signature(&self) -> Option<WindowSig> {
        Some(self.world(|w| w.window.clone()))
    }
    fn button_at(&self, _: f64, _: f64) -> Option<UiTarget> {
        self.world(|w| w.button.clone())
    }
    fn default_button(&self) -> Option<UiTarget> {
        self.world(|w| w.button.clone())
    }
    fn ui_target(&self, id: u32) -> Option<UiTarget> {
        self.world(|w| if id == 1 { &w.button } else { &w.field }.clone())
    }
    fn ui_press(&self, id: u32) -> Result<String> {
        self.log(format!("press e{id}")).map(|()| "pressed".into())
    }
    fn ui_set_value(&self, id: u32, text: &str) -> Result<String> {
        self.log(format!("set e{id} {text}")).map(|()| "set".into())
    }
    fn typing_target(&self) -> TypingTarget {
        TypingTarget::Text
    }
    fn password_field(&self, element: Option<u32>) -> Option<bool> {
        match element {
            Some(id) => Some(self.ui_target(id)?.role == PASSWORD_FIELD),
            None => self.world(|w| w.password),
        }
    }
    fn locked(&self) -> bool {
        self.world(|w| w.locked)
    }
    fn clipboard_change_count(&self) -> Option<i64> {
        Some(self.world(|w| w.clipboard.1))
    }
    fn clipboard_text(&self) -> std::result::Result<String, Vec<String>> {
        Ok(self.world(|w| w.clipboard.0.into()))
    }
}

type Meanwhile = Box<dyn Fn(&mut World) + Send + Sync>;

/// Keeps what it was asked; while it is asked, something happens on that computer.
struct Phone {
    yes: bool,
    asked: Mutex<Vec<String>>,
    meanwhile: Meanwhile,
    fake: Arc<Fake>,
    stop: Option<Arc<AtomicBool>>,
}

impl Confirmer for Phone {
    fn confirm(&self, _: &str) -> bool {
        panic!("only whole questions go far")
    }
    fn ask(&self, question: &Notice) -> bool {
        self.asked.lock().unwrap().push(question.text.clone());
        self.fake.world(|w| (self.meanwhile)(w));
        if let Some(stop) = &self.stop {
            stop.store(true, Ordering::Relaxed);
        }
        self.yes
    }
    fn remote(&self) -> bool {
        true
    }
}

struct Setup {
    fake: Arc<Fake>,
    phone: Arc<Phone>,
    ex: Executor,
}

fn setup(world: World, confirm: ConfirmMode, yes: bool, meanwhile: Meanwhile) -> Setup {
    setup_stop(world, confirm, yes, meanwhile, false)
}

fn setup_stop(
    world: World,
    confirm: ConfirmMode,
    yes: bool,
    meanwhile: Meanwhile,
    stops: bool,
) -> Setup {
    let fake = Arc::new(Fake(Mutex::new(world)));
    let stop = Arc::new(AtomicBool::new(false));
    let phone = Arc::new(Phone {
        yes,
        asked: Mutex::default(),
        meanwhile,
        fake: fake.clone(),
        stop: stops.then(|| stop.clone()),
    });
    let platform: Arc<dyn Platform> = fake.clone();
    let opts = ExecutorOptions {
        confirm,
        settle: Duration::ZERO,
        rest: Duration::from_millis(1),
        ..ExecutorOptions::default()
    };
    let screen = Screen::new(platform.clone(), 1280).unwrap();
    let ex = Executor::new(platform, screen, opts, phone.clone(), stop).unwrap();
    Setup { fake, phone, ex }
}

impl Setup {
    fn act(&mut self, action: Action) -> std::result::Result<ActionResult, Abort> {
        let id = "a".into();
        self.ex.execute(&PlannedAction { id, action })
    }
    fn asked(&self) -> Vec<String> {
        self.phone.asked.lock().unwrap().clone()
    }
    fn calls(&self) -> Vec<String> {
        self.fake.world(|w| w.calls.clone())
    }
}

fn nothing() -> Meanwhile {
    Box::new(|_| ())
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

fn click() -> Action {
    Action::Click {
        button: Button::Left,
        count: 1,
        at: Some(Point::new(100, 100)),
        hold: None,
    }
}

#[test]
fn a_yes_does_one_action_and_the_next_one_is_asked_about() {
    let mut s = setup(World::default(), ConfirmMode::Risky, true, nothing());
    for n in 1..=2 {
        let res = s.act(Action::Press { element: 1 }).unwrap();
        assert!(res.ok, "{}", res.text);
        assert_eq!((s.asked().len(), s.calls().len()), (n, n));
    }
    let asked = &s.asked()[0];
    for part in [
        "press the button “Send”",
        "App: Mail",
        "Window: “To: anna@example.com”",
    ] {
        assert!(asked.contains(part), "{part}: {asked}");
    }
    // Nothing risky: nobody is asked.
    s.act(key("cmd+s")).unwrap();
    assert_eq!(s.asked().len(), 2);
}

#[test]
fn a_no_does_nothing() {
    let mut s = setup(World::default(), ConfirmMode::Risky, false, nothing());
    let no = s.act(click()).unwrap_err();
    assert_eq!(no, Abort::Denied("click the button “Send”".into()));
    assert!(s.calls().is_empty(), "{:?}", s.calls());
}

/// The answer comes after minutes, and whatever is different by then may be what the action would
/// hit. Each of these changes one thing alone.
#[test]
fn a_yes_holds_only_for_what_was_asked_about() {
    let cases: Vec<(&str, Meanwhile)> = vec![
        ("another app", Box::new(|w| w.front = BLENDER.into())),
        (
            "another window",
            Box::new(|w| w.window.title = "To: everybody@example.com".into()),
        ),
        ("another window", Box::new(|w| w.window.sheets = 1)),
        ("target", Box::new(|w| w.button = None)),
        (
            "target",
            Box::new(|w| w.button.as_mut().unwrap().label = "Send to all".into()),
        ),
        (
            "target",
            Box::new(|w| w.button.as_mut().unwrap().center = Some((300.0, 100.0))),
        ),
        (
            "target",
            Box::new(|w| w.button.as_mut().unwrap().question = Some("Send to all?".into())),
        ),
        ("copied", Box::new(|w| w.clipboard.1 += 1)),
        // One digit of an amount, and a message over the window.
        (
            "looks different",
            Box::new(|w| w.marks.push([300, 300, 6, 9])),
        ),
        (
            "looks different",
            Box::new(|w| w.marks.push([300, 300, 200, 80])),
        ),
        ("locked", Box::new(|w| w.locked = true)),
    ];
    for (i, (why, meanwhile)) in cases.into_iter().enumerate() {
        let mut s = setup(World::default(), ConfirmMode::Risky, true, meanwhile);
        let res = s.act(click()).unwrap();
        assert_eq!(s.asked().len(), 1, "{i}");
        assert!(!res.ok && res.text.contains(why), "{i} {why}: {}", res.text);
        assert!(s.calls().is_empty(), "{i} {why}: {:?}", s.calls());
    }
    // A blinking caret is no change.
    let caret: Meanwhile = Box::new(|w| w.marks.push([300, 300, 1, 17]));
    let mut s = setup(World::default(), ConfirmMode::Risky, true, caret);
    assert!(s.act(click()).unwrap().ok);
}

#[test]
fn a_shortcut_goes_only_to_the_window_it_was_asked_about() {
    let other: Meanwhile = Box::new(|w| w.window.title = "Not saved".into());
    let mut s = setup(World::default(), ConfirmMode::Risky, true, other);
    let res = s.act(key("cmd+q")).unwrap();
    assert!(!res.ok, "{}", res.text);
    let asked = &s.asked()[0];
    assert!(asked.contains("quits the whole app") && asked.contains("App: Mail"));
    // The app that had the keys is not brought back either: somebody put another one there.
    assert!(s.calls().is_empty(), "{:?}", s.calls());
    let other: Meanwhile = Box::new(|w| w.front = BLENDER.into());
    let mut s = setup(World::default(), ConfirmMode::Risky, true, other);
    assert!(!s.act(key("cmd+q")).unwrap().ok);
    assert!(s.calls().is_empty(), "{:?}", s.calls());
}

#[test]
fn whoever_moves_the_mouse_meanwhile_has_taken_over() {
    let hand: Meanwhile = Box::new(|w| w.mouse = (500.0, 400.0));
    let mut s = setup(World::default(), ConfirmMode::Risky, true, hand);
    let stopped = s.act(click()).unwrap_err();
    assert!(matches!(stopped, Abort::Takeover(_)), "{stopped:?}");
    assert!(s.calls().is_empty());
    // They let it go on, and it gives no time to a hand that goes back from an answer here.
    assert!(s.ex.resume_after_takeover());
    s.fake.world(|w| w.mouse = (50.0, 50.0));
    let stopped = s.act(key("Down")).unwrap_err();
    assert!(matches!(stopped, Abort::Takeover(_)), "{stopped:?}");
}

#[test]
fn a_run_stopped_while_the_question_waits_does_nothing_whatever_the_answer() {
    for yes in [true, false] {
        let mut s = setup_stop(World::default(), ConfirmMode::Risky, yes, nothing(), true);
        assert_eq!(s.act(click()).unwrap_err(), Abort::Stopped, "{yes}");
        assert!(s.calls().is_empty());
    }
}

#[test]
fn nobody_is_asked_about_a_screen_that_never_stays_still() {
    let world = World {
        restless: true,
        ..World::default()
    };
    let mut s = setup(world, ConfirmMode::Risky, true, nothing());
    let res = s.act(Action::Press { element: 1 }).unwrap();
    assert!(
        !res.ok && res.text.contains("keeps changing"),
        "{}",
        res.text
    );
    assert!(s.asked().is_empty() && s.calls().is_empty());
}

#[test]
fn a_password_stays_here() {
    for password in [Some(true), None] {
        let world = World {
            password,
            ..World::default()
        };
        let mut s = setup(world, ConfirmMode::All, false, nothing());
        for a in [typed("hunter2\n"), typed("hunter2"), key("7")] {
            let Err(Abort::Denied(what)) = s.act(a) else {
                panic!("a no ends the run")
            };
            // What a no is remembered by goes into the next question.
            assert!(!what.contains("hunter2") && !what.contains('7'), "{what}");
        }
        for q in s.asked() {
            assert!(q.contains("not shown") && !q.contains("hunter2"), "{q}");
        }
    }
    let field = |role: &str| UiTarget {
        role: role.into(),
        label: "Password".into(),
        ..send_button()
    };
    for (role, shown) in [("password field", false), ("text field", true)] {
        let world = World {
            field: Some(field(role)),
            ..World::default()
        };
        let mut s = setup(world, ConfirmMode::All, false, nothing());
        let text = "hunter2".into();
        s.act(Action::SetValue { element: 2, text }).unwrap_err();
        assert_eq!(s.asked()[0].contains("hunter2"), shown, "{role}");
    }
}

#[test]
fn every_script_is_asked_about_with_its_code() {
    let world = || World {
        front: BLENDER.into(),
        button: None,
        password: None,
        ..World::default()
    };
    let mut s = setup(world(), ConfirmMode::Risky, true, nothing());
    let code = "import bpy\nbpy.ops.wm.quit_blender()\n";
    for n in 1..=2 {
        assert!(s.act(typed(code)).unwrap().ok);
        assert_eq!(s.asked().len(), n);
    }
    let asked = &s.asked()[0];
    assert!(asked.contains("| import bpy\n| bpy.ops.wm.quit_blender()"));
    assert!(asked.contains("run a script in Blender"), "{asked}");
    // Pasted: the code is on the clipboard.
    let pasted = World {
        clipboard: ("import os", 1),
        ..world()
    };
    let mut s = setup(pasted, ConfirmMode::Risky, false, nothing());
    s.act(key("cmd+v")).unwrap_err();
    assert!(s.asked()[0].contains("| import os"), "{}", s.asked()[0]);
}
