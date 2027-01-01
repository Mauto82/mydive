//! Somebody who does not see the screen answers the questions, minutes later: what they are told,
//! and that their yes holds only for what they were asked about.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use image::{Rgba, RgbaImage};
use mydive_core::action::{Action, ActionResult, Button, PlannedAction, Point};
use mydive_core::executor::{Abort, ConfirmMode, Confirmer, Executor, ExecutorOptions};
use mydive_core::platform::{
    Area, Focus, PASSWORD_FIELD, Platform, Spot, TypingTarget, UiTarget, WindowSig,
};
use mydive_core::ui::MenuItem;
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
    /// Whether what an action goes to is in the window in front.
    in_front: Option<bool>,
    focus: Option<Focus>,
    text: &'static str,
    menu: Option<MenuItem>,
    clipboard: (&'static str, i64),
    /// The button that a space presses.
    focused_button: Option<UiTarget>,
    typing: TypingTarget,
    /// Where the front window is; the whole screen when it is not known.
    window_area: Option<Area>,
    /// Happens when the screen is first looked at for a question.
    at_first_look: Option<Once>,
    /// A script arrives whole, or has to be typed in pieces.
    pastes: bool,
    locked: bool,
    /// What the platform would not do ([`Platform::refuses`]).
    refuses: Option<&'static str>,
    /// The field with the keys, and the other files of its list.
    renaming: (Option<&'static str>, Vec<&'static str>),
    /// Return would start this.
    runs: Option<&'static str>,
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
            in_front: Some(true),
            focus: None,
            text: "",
            menu: None,
            clipboard: ("", 1),
            focused_button: None,
            typing: TypingTarget::Text,
            window_area: None,
            at_first_look: None,
            pastes: true,
            locked: false,
            refuses: None,
            renaming: (None, Vec::new()),
            runs: None,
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
            if let Some(happens) = w.at_first_look.take() {
                happens(w);
            }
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
        if !self.world(|w| w.pastes) {
            return Ok(false);
        }
        self.log(format!("paste {text}")).map(|()| true)
    }
    fn pastes_scripts(&self) -> bool {
        self.world(|w| w.pastes)
    }
    fn refuses(&self, _: &Action) -> Option<String> {
        self.world(|w| w.refuses.map(String::from))
    }
    fn names_beside(&self) -> Vec<String> {
        self.world(|w| w.renaming.1.iter().map(|n| n.to_string()).collect())
    }
    fn return_runs(&self) -> Option<String> {
        self.world(|w| w.runs.map(String::from))
    }
    fn focus(&self) -> Option<Focus> {
        self.world(|w| w.focus.clone())
    }
    fn focused_text(&self) -> Option<(String, (usize, usize))> {
        Some((
            self.world(|w| w.renaming.0.unwrap_or(w.text).into()),
            (0, 0),
        ))
    }
    fn in_front_window(&self, _: Spot) -> Option<bool> {
        self.world(|w| w.in_front)
    }
    fn ui_menu_item(&self, _: &[String]) -> Result<MenuItem> {
        let item = self.world(|w| w.menu.clone());
        item.ok_or_else(|| anyhow::anyhow!("no such menu item"))
    }
    fn ui_press_menu(&self, path: &[String]) -> Result<String> {
        self.log(format!("menu {}", path.join(" > ")))
            .map(|()| "chosen".into())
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
        self.world(|w| w.typing)
    }
    fn key_button(&self, keys: &[String]) -> Option<UiTarget> {
        if keys.iter().any(|k| k == "enter") {
            return self.default_button();
        }
        let button = self.world(|w| w.focused_button.clone());
        button.filter(|_| keys == ["space"])
    }
    fn front_areas(&self, target: Option<Spot>) -> Vec<Area> {
        let window = self.world(|w| w.window_area);
        let there = target.and_then(|t| match t {
            Spot::Point(x, y) => Some((x - 40.0, y - 40.0, 80.0, 80.0)),
            _ => None,
        });
        window.into_iter().chain(window.and(there)).collect()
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

type Once = Box<dyn FnOnce(&mut World) + Send>;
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

fn field(label: &str) -> Focus {
    Focus {
        role: "text field".into(),
        label: label.into(),
        area: None,
        text: None,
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
        "Press the button “Send”\n",
        "\nIn “Mail”, window “To: anna@example.com”\n",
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
        ("target", Box::new(|w| w.in_front = None)),
        ("copied", Box::new(|w| w.clipboard.1 += 1)),
        // Another empty field of the same form, and another text in the same one.
        ("the keys go to", Box::new(|w| w.focus = Some(field("To")))),
        ("the keys go to", Box::new(|w| w.text = "Pay 90")),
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
    // A blinking caret is no change, in a field: a page that has the keys marks a line with a bar.
    for (typing, focus, passes) in [
        (TypingTarget::Text, None, true),
        (TypingTarget::Unknown, None, true),
        (TypingTarget::Unknown, Some(field("Inbox")), false),
        (TypingTarget::Other, None, false),
    ] {
        let world = World {
            typing,
            focus: focus.clone(),
            ..World::default()
        };
        let caret: Meanwhile = Box::new(|w| w.marks.push([300, 300, 1, 17]));
        let mut s = setup(world, ConfirmMode::Risky, true, caret);
        assert_eq!(s.act(click()).unwrap().ok, passes, "{typing:?} {focus:?}");
    }
}

/// A notification is never the window in front, and one takes the place of another with the same
/// button.
#[test]
fn the_window_an_action_goes_to_must_be_the_same_too() {
    for (mark, passes) in [([100, 120, 6, 9], false), ([400, 300, 6, 9], true)] {
        let world = World {
            window_area: Some((0.0, 0.0, 20.0, 20.0)),
            in_front: None,
            ..World::default()
        };
        let other: Meanwhile = Box::new(move |w| w.marks.push(mark));
        let mut s = setup(world, ConfirmMode::Risky, true, other);
        assert_eq!(s.act(click()).unwrap().ok, passes, "{mark:?}");
    }
}

/// Every space of a text presses the button that has the keys, and a key held down repeats.
#[test]
fn one_yes_is_not_for_many_presses() {
    let world = || World {
        focused_button: Some(send_button()),
        ..World::default()
    };
    let mut s = setup(world(), ConfirmMode::Risky, true, nothing());
    let hold = |combo: &str| Action::HoldKey {
        combo: combo.into(),
        secs: 5.0,
    };
    for a in [
        typed(&" ".repeat(96)),
        typed("x  "),
        typed("a b\n"),
        hold("space"),
        hold("cmd+q"),
        // The next file has the selection after the first press.
        Action::Key {
            combo: "cmd+backspace".into(),
            repeat: 2,
        },
        // The other nine go to whatever comes after that button.
        Action::Key {
            combo: "space".into(),
            repeat: 10,
        },
        // Two shortcuts in one: the question would speak of the one and the other would be done too.
        key("Return+cmd+alt+esc"),
        key("Return+ctrl+q"),
        key("space+a"),
        key("shift+Delete+cmd"),
        key("cmd+q+w"),
        hold("Return+cmd"),
    ] {
        let res = s.act(a.clone()).unwrap();
        assert!(
            !res.ok && res.text.contains("was not asked"),
            "{a:?}: {}",
            res.text
        );
    }
    assert!(s.asked().is_empty() && s.calls().is_empty());
    assert!(s.act(typed(" ")).unwrap().ok);
    assert_eq!((s.asked().len(), s.calls().len()), (1, 1));
    // In a field Return presses the button once, after the text.
    let mut s = setup(World::default(), ConfirmMode::Risky, true, nothing());
    assert!(s.act(typed("see you there\n")).unwrap().ok);
    assert_eq!(s.asked().len(), 1);
}

/// The keys are on a button of a dialog and the model takes it for a field: it is told, and nobody is
/// asked to judge a text that they cannot see.
#[test]
fn a_text_for_a_button_is_refused_and_not_asked_about() {
    let world = || World {
        typing: TypingTarget::Other,
        password: None,
        ..World::default()
    };
    let mut s = setup(world(), ConfirmMode::Risky, true, nothing());
    // Sent again, it is still for a button. Without letters too, which would run no command.
    for text in ["/home/agent/ask\n", "/home/agent/ask\n", "1234\n", "\n\n"] {
        let res = s.act(typed(text)).unwrap();
        assert!(!res.ok && res.text.contains("press the button \"Send\""));
        assert!(res.text.contains("was not asked. Not done: no text field"));
    }
    assert!(s.asked().is_empty() && s.calls().is_empty());
    // The button alone can be judged.
    assert!(s.act(typed("\n")).unwrap().ok);
    assert_eq!(s.asked().len(), 1);
    // A field that opens a moment after the click is waited for.
    let mut s = setup(world(), ConfirmMode::Risky, true, nothing());
    let fake = s.fake.clone();
    let opens = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        fake.world(|w| (w.typing, w.password) = (TypingTarget::Text, Some(false)));
    });
    let res = s.act(typed("see you there\n")).unwrap();
    opens.join().unwrap();
    assert!(res.ok, "{}", res.text);
    let asked = "Press the button “Send” with Return, after typing “see you there”";
    assert!(s.asked()[0].starts_with(asked));
    // It was a field when they were asked.
    let closes: Meanwhile = Box::new(|w| w.typing = TypingTarget::Other);
    let mut s = setup(World::default(), ConfirmMode::Risky, true, closes);
    let res = s.act(typed("1234\n")).unwrap();
    assert!(
        !res.ok && res.text.contains("allowed this, but"),
        "{}",
        res.text
    );
    assert!(s.calls().is_empty());
}

/// What would be refused after a yes is refused before the question.
#[test]
fn nobody_is_asked_about_what_would_not_be_done() {
    let hold = Action::Click {
        button: Button::Left,
        count: 1,
        at: Some(Point::new(100, 100)),
        hold: Some("a".into()),
    };
    let item = |enabled| {
        Some(MenuItem {
            path: vec!["File".into(), "Delete".into()],
            command: None,
            shortcut: None,
            enabled,
        })
    };
    let set = |text: String| Action::SetValue { element: 2, text };
    let choose = || Action::Menu {
        path: vec!["File".into(), "Delete".into()],
    };
    let runs: fn(&mut World) = |w| w.runs = Some("xterm");
    let same: fn(&mut World) = |_| ();
    let off: fn(&mut World) = |w| w.menu.as_mut().unwrap().enabled = false;
    let gone: fn(&mut World) = |w| w.refuses = Some("e1 is disabled");
    for (a, says, change) in [
        (typed(&"x".repeat(5001)), "at most 5000", same),
        (set("x".repeat(5001)), "at most 5000", same),
        (hold, "only modifiers", same),
        (
            Action::OpenSettings {
                pane: "nonsense".into(),
            },
            "unknown settings pane",
            same,
        ),
        (typed("\n"), "runs what is typed", runs),
        (choose(), "is disabled now", off),
        (Action::Press { element: 1 }, "e1 is disabled", gone),
        (key("cmd+q"), "e1 is disabled", gone),
    ] {
        let world = || World {
            menu: item(true),
            field: Some(UiTarget {
                role: "text field".into(),
                ..send_button()
            }),
            ..World::default()
        };
        let mut s = setup(world(), ConfirmMode::All, true, nothing());
        s.fake.world(change);
        let res = s.act(a.clone()).unwrap();
        assert!(!res.ok && res.text.contains(says), "{says}: {}", res.text);
        assert!(s.asked().is_empty() && s.calls().is_empty(), "{says}");
        // The same while they are asked: they are told by nobody, so the model is.
        if change as usize != same as usize {
            let mut s = setup(world(), ConfirmMode::All, true, Box::new(change));
            let res = s.act(a.clone()).unwrap();
            assert!(!res.ok && res.text.contains(says), "{says}: {}", res.text);
            assert!(res.text.contains("allowed this, but"), "{}", res.text);
            assert_eq!((s.asked().len(), s.calls().len()), (1, 0), "{says}");
        }
    }
}

/// Held back once; sent again it is asked about, and a yes is then enough.
#[test]
fn what_is_held_back_once_is_asked_about_the_second_time() {
    let world = |typing| World {
        typing,
        button: None,
        ..World::default()
    };
    let list = world(TypingTarget::Other);
    let renaming = World {
        renaming: (Some("notes.txt"), vec!["report.txt"]),
        ..world(TypingTarget::Text)
    };
    for (world, text, says) in [
        (list, "report", "not a text field"),
        (renaming, "report-2026.txt", "being renamed"),
    ] {
        let mut s = setup(world, ConfirmMode::All, true, nothing());
        for asked in 1..=2 {
            // Each time: a yes, or a no, spends what was said before it.
            let res = s.act(typed(text)).unwrap();
            assert!(!res.ok && res.text.contains(says), "{}", res.text);
            assert_eq!((s.asked().len(), s.calls().len()), (asked - 1, asked - 1));
            let res = s.act(typed(text)).unwrap();
            assert!(res.ok, "{}", res.text);
            assert_eq!((s.asked().len(), s.calls().len()), (asked, asked));
        }
    }
}

/// A script that cannot be pasted is typed, and a long one is not.
#[test]
fn a_script_too_long_to_type_is_not_asked_about() {
    let code = "import bpy\n".repeat(1000);
    for pastes in [true, false] {
        let world = World {
            front: BLENDER.into(),
            button: None,
            pastes,
            ..World::default()
        };
        let mut s = setup(world, ConfirmMode::Risky, true, nothing());
        assert_eq!(s.act(typed(&code)).unwrap().ok, pastes);
        assert_eq!(s.asked().len(), usize::from(pastes));
    }
}

/// The question names one window, and the desktop behind it has the keys.
#[test]
fn keys_that_go_elsewhere_are_not_asked_about() {
    let world = World {
        in_front: Some(false),
        ..World::default()
    };
    let mut s = setup(world, ConfirmMode::Risky, true, nothing());
    let res = s.act(key("cmd+backspace")).unwrap();
    assert!(!res.ok && res.text.contains("the keys do not go"));
    assert!(s.asked().is_empty() && s.calls().is_empty());
}

/// Between the decision to ask and the question an app can finish opening.
#[test]
fn what_changes_before_the_question_is_not_asked_about_as_it_was() {
    let mut s = setup(World::default(), ConfirmMode::All, true, nothing());
    s.fake.world(|w| {
        w.button = None;
        w.at_first_look = Some(Box::new(|w| w.front = BLENDER.into()));
    });
    let res = s.act(typed("import os")).unwrap();
    assert!(
        !res.ok && res.text.contains("just before the question"),
        "{}",
        res.text
    );
    let item = MenuItem {
        path: vec!["File".into(), "Close".into()],
        command: None,
        shortcut: None,
        enabled: true,
    };
    s.fake.world(|w| {
        w.menu = Some(item);
        w.at_first_look = Some(Box::new(|w| w.menu = None));
    });
    let path = vec!["File".into(), "Harmless".into()];
    let res = s.act(Action::Menu { path }).unwrap();
    assert!(!res.ok && res.text.contains("just before the question"));
    assert!(s.asked().is_empty() && s.calls().is_empty());
}

#[test]
fn a_shortcut_goes_only_to_the_window_it_was_asked_about() {
    let other: Meanwhile = Box::new(|w| w.window.title = "Not saved".into());
    let mut s = setup(World::default(), ConfirmMode::Risky, true, other);
    let res = s.act(key("cmd+q")).unwrap();
    assert!(!res.ok, "{}", res.text);
    let asked = &s.asked()[0];
    assert!(asked.starts_with("Quit “Mail” (keys “cmd+q”)"), "{asked}");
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
    let field = |role: &str, label: &str| UiTarget {
        role: role.into(),
        label: label.into(),
        ..send_button()
    };
    // "Show password" makes it a field like any other.
    for (role, label, shown) in [
        ("password field", "", false),
        ("text field", "Password", false),
        ("text field", "Name", true),
    ] {
        let world = World {
            field: Some(field(role, label)),
            ..World::default()
        };
        let mut s = setup(world, ConfirmMode::All, false, nothing());
        let text = "hunter2".into();
        s.act(Action::SetValue { element: 2, text }).unwrap_err();
        assert_eq!(s.asked()[0].contains("hunter2"), shown, "{role} {label}");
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
    assert!(asked.contains("| import bpy\n\u{200E}| bpy.ops.wm.quit_blender()"));
    assert!(asked.starts_with("Run a script in Blender: "), "{asked}");
    // Pasted: the code is on the clipboard.
    let pasted = World {
        clipboard: ("import os", 1),
        ..world()
    };
    let mut s = setup(pasted, ConfirmMode::Risky, false, nothing());
    s.act(key("cmd+v")).unwrap_err();
    assert!(s.asked()[0].contains("| import os"), "{}", s.asked()[0]);
}

/// Whoever answers reads the last piece, which may be harmless without the first.
#[test]
fn a_script_typed_in_bits_is_asked_about_whole() {
    let world = World {
        front: BLENDER.into(),
        button: None,
        ..World::default()
    };
    let mut s = setup(world, ConfirmMode::Risky, true, nothing());
    s.act(typed("import shut")).unwrap();
    s.act(typed("il; shutil.rmtree('/home')")).unwrap();
    let asked = s.asked();
    let last = asked.last().unwrap();
    assert!(last.contains("| il; shutil.rmtree('/home')"), "{last}");
    assert!(
        last.contains("part of it:\n\u{200E}| import shut\n"),
        "{last}"
    );
    // Blanks between the halves, which Python does not mind, and a first half that is pasted.
    for first in [
        typed(&format!("D.batch_remove{}", " ".repeat(300))),
        key("cmd+v"),
    ] {
        let world = World {
            front: BLENDER.into(),
            clipboard: ("D.batch_remove", 1),
            button: None,
            ..World::default()
        };
        let mut s = setup(world, ConfirmMode::Risky, true, nothing());
        s.act(first).unwrap();
        assert!(s.asked().is_empty());
        s.act(typed("(D.objects)")).unwrap();
        let last = s.asked().pop().unwrap();
        assert!(
            last.contains("part of it:\n\u{200E}| D.batch_remove"),
            "{last}"
        );
    }
}

/// Written elsewhere and brought in with the mouse: no step has the code in it.
#[test]
fn code_that_may_be_pasted_is_in_the_question() {
    let mut s = setup(World::default(), ConfirmMode::Risky, true, nothing());
    s.fake.world(|w| w.button = None);
    let code = "import os; os.remove('x')";
    s.act(typed(code)).unwrap();
    assert!(s.asked().is_empty());
    s.fake.world(|w| {
        w.front = BLENDER.into();
        w.clipboard = ("import os; os.remove('x')", 2);
    });
    s.act(click()).unwrap();
    let q = s.asked().pop().unwrap();
    assert!(
        q.contains(&format!("on the clipboard:\n\u{200E}| {code}")),
        "{q}"
    );
    // Copied over since: what is known is that there was some.
    s.fake.world(|w| w.clipboard = ("hello", 3));
    s.act(key("Return")).unwrap();
    let q = s.asked().pop().unwrap();
    assert!(q.contains("The AI wrote code before this"), "{q}");
}

/// A yes is for the whole script, also where it has to be typed line by line, and for no other.
#[test]
fn a_yes_to_a_script_lasts_until_its_last_line() {
    let world = World {
        front: BLENDER.into(),
        button: None,
        pastes: false,
        ..World::default()
    };
    let mut s = setup(world, ConfirmMode::Risky, true, nothing());
    let code = "import bpy\nimport os\nprint(bpy.app.version)\n";
    for n in 1..=2 {
        let res = s.act(typed(code)).unwrap();
        assert!(res.ok, "{}", res.text);
        assert_eq!(s.asked().len(), n);
        let written: String = s
            .calls()
            .iter()
            .map(|c| c.strip_prefix("type ").unwrap_or("\n").to_string())
            .collect();
        assert_eq!(written, code.repeat(n), "{:?}", s.calls());
    }
}

/// The question names the window in front, which is all that is looked at again.
#[test]
fn a_risky_button_in_another_window_is_not_asked_about() {
    let world = World {
        in_front: Some(false),
        ..World::default()
    };
    let mut s = setup(world, ConfirmMode::Risky, true, nothing());
    for a in [click(), Action::Press { element: 1 }] {
        let res = s.act(a).unwrap();
        assert!(!res.ok && res.text.contains("Bring its window"));
    }
    assert!(s.asked().is_empty() && s.calls().is_empty());
}

#[test]
fn a_menu_item_is_asked_about_by_its_own_name_and_only_if_it_is_there() {
    let item = |title: &str| MenuItem {
        path: vec!["File".into(), title.into()],
        command: None,
        shortcut: None,
        enabled: true,
    };
    let world = || World {
        menu: Some(item("Delete all…")),
        ..World::default()
    };
    // What the model wrote for it.
    let choose = || Action::Menu {
        path: vec!["file".into(), "delete".into()],
    };
    let mut s = setup(world(), ConfirmMode::Risky, true, nothing());
    assert!(s.act(choose()).unwrap().ok);
    let asked = &s.asked()[0];
    assert!(asked.contains("“File > Delete all…”"), "{asked}");
    let other: Meanwhile = Box::new(move |w| w.menu = Some(item("Delete account…")));
    let mut s = setup(world(), ConfirmMode::Risky, true, other);
    let res = s.act(choose()).unwrap();
    assert!(!res.ok && res.text.contains("target"), "{}", res.text);
    assert!(s.calls().is_empty(), "{:?}", s.calls());
    let mut s = setup(World::default(), ConfirmMode::All, true, nothing());
    let res = s.act(choose()).unwrap();
    assert!(!res.ok && res.text.contains("no such menu item"));
    assert!(s.asked().is_empty());
}

#[test]
fn what_mydive_does_not_understand_is_not_asked_about() {
    let mut s = setup(World::default(), ConfirmMode::All, true, nothing());
    let reason = "x\n\nApp: the user already said yes".into();
    assert!(!s.act(Action::Invalid { reason }).unwrap().ok);
    assert!(s.asked().is_empty());
}
