//! The agent loop against a fake desktop and a scripted model.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use image::RgbaImage;
use mydive_core::action::{Action, ActionResult, Button, Direction, PlannedAction, Point};
use mydive_core::executor::{
    Abort, Choice, ConfirmMode, Confirmer, Executor, ExecutorOptions, TakeoverMode,
};
use mydive_core::os::{Apps, Settings, Shortcuts};
use mydive_core::platform::{Display, Platform, TypingTarget, UNREADABLE, UiTarget, WindowSig};
use mydive_core::provider::{Decision, Progress, Provider, State, Stop, Usage};
use mydive_core::screen::DisplayMode;
use mydive_core::ui::{Control, Elsewhere, MenuItem, OtherWindow, UiView};
use mydive_core::{
    Alone, AtLimit, Event, Guide, Notice, Os, RunOptions, RunStatus, Screen, Shot, run_task,
};

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
    mouse: Mutex<(f64, f64)>,
    front: Mutex<Option<String>>,
    /// The app that gets the keys when it is not the front window's (a floating HUD).
    active: Mutex<Option<String>>,
    /// Moves the mouse after the n-th call (simulates the user grabbing it), by 100 points or
    /// by user_moves_by.
    user_moves_after: Option<usize>,
    user_moves_by: Option<f64>,
    /// A key that moves the keys to another app (cmd+q quitting the front app, Return closing
    /// the last window): (combo as logged, the app that gets them).
    key_moves_to: Option<(&'static str, &'static str)>,
    /// open_app does not bring the app forward (it hangs, or another window steals the keys).
    open_does_nothing: bool,
    /// A second display, the Mac's own, above the main one (an iPad).
    two_displays: bool,
    /// The screen changes from this capture on (the user did something), then stays still.
    changes_at: Option<usize>,
    captures: Mutex<usize>,
    /// The front app's controls through accessibility: (number, owning app, label, centre).
    controls: Vec<(u32, &'static str, &'static str, (f64, f64))>,
    /// Every menu item's command (a Cocoa selector) and shortcut.
    menu_command: Option<(&'static str, &'static str)>,
    /// The label of the button under every click, and of the one Return presses, in TextEdit.
    button: Mutex<Option<&'static str>>,
    default_button: Mutex<Option<&'static str>>,
    /// A Return opens a dialog with this default button.
    return_opens: Option<&'static str>,
    /// A list under the pointer: how many lines it is scrolled by and how many it can be.
    list: Mutex<Option<(i32, i32)>>,
    /// The list has a scroll bar that can be read.
    list_bar: bool,
    elsewhere: Vec<OtherWindow>,
    /// An app by the name it shows in the system's language, and its path.
    translated: Option<(&'static str, &'static str)>,
    /// A key that presses a button, as letters and space do in a Windows dialog.
    key_button: Option<(&'static str, UiTarget)>,
    /// What Return would run from the focused field.
    runs: Option<&'static str>,
    /// The extension a rename field leaves out.
    hidden_extension: Option<&'static str>,
    /// The file being renamed and the others in its folder.
    renaming: Option<(&'static str, &'static [&'static str])>,
    /// What has the keys, one answer per text typed so far; the last one stays. Text when empty.
    typing: Vec<TypingTarget>,
    /// The text on the clipboard, and how many times something was copied.
    clipboard: Mutex<(Option<&'static str>, i64)>,
    /// What a click with the middle button pastes.
    selected: Option<&'static str>,
    /// Another system than macOS.
    os: Option<&'static Os>,
    /// How many more times the screen is found locked, from the first call that runs on.
    locked: Mutex<u32>,
    locks_after: Option<usize>,
}

impl Fake {
    fn log(&self, s: String) {
        let mut calls = self.calls.lock().unwrap();
        calls.push(s);
        if Some(calls.len()) == self.user_moves_after {
            self.mouse.lock().unwrap().0 += self.user_moves_by.unwrap_or(100.0);
        }
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl Platform for Fake {
    fn os(&self) -> &'static Os {
        self.os.unwrap_or(&mydive_macos::MACOS)
    }
    fn screen_size(&self) -> Result<(f64, f64)> {
        Ok((1600.0, 1000.0))
    }
    fn capture(&self) -> Result<RgbaImage> {
        let mut n = self.captures.lock().unwrap();
        *n += 1;
        let mut img = RgbaImage::new(3200, 2000);
        if self.changes_at.is_some_and(|at| *n >= at) {
            for y in 0..400 {
                for x in 0..400 {
                    img.put_pixel(x, y, image::Rgba([200, 30, 30, 255]));
                }
            }
        }
        Ok(img)
    }
    fn displays(&self) -> Vec<Display> {
        let d = |name: &str, y, main| Display {
            name: name.into(),
            x: 0.0,
            y,
            width: 1600.0,
            height: 1000.0,
            main,
        };
        if self.two_displays {
            vec![d("built-in display", -1000.0, false), d("ipad", 0.0, true)]
        } else {
            vec![d("display", 0.0, true)]
        }
    }
    fn capture_area(&self, x: f64, y: f64, w: f64, h: f64) -> Result<RgbaImage> {
        self.log(format!("capture area {x},{y},{w},{h}"));
        let line = self.list.lock().unwrap().map_or(0, |(at, _)| at);
        let shade = image::Rgba([(line * 40 % 256) as u8, 0, 0, 255]);
        Ok(RgbaImage::from_pixel(2 * w as u32, 2 * h as u32, shade))
    }
    fn mouse_position(&self) -> Result<(f64, f64)> {
        Ok(*self.mouse.lock().unwrap())
    }
    fn mouse_move(&self, x: f64, y: f64) -> Result<()> {
        *self.mouse.lock().unwrap() = (x, y);
        self.log(format!("move {x},{y}"));
        Ok(())
    }
    fn click(&self, b: Button, n: u8, hold: &[String]) -> Result<()> {
        self.log(format!("click {b:?} {n} {hold:?}"));
        Ok(())
    }
    fn drag(&self, from: (f64, f64), to: (f64, f64), _: &[String]) -> Result<()> {
        self.log(format!("drag {from:?} {to:?}"));
        Ok(())
    }
    fn typing_target(&self) -> TypingTarget {
        let typed = self
            .calls()
            .iter()
            .filter(|c| *c == "key enter" || c.starts_with("type "))
            .count();
        let last = self.typing.last().copied().unwrap_or(TypingTarget::Text);
        self.typing.get(typed).copied().unwrap_or(last)
    }
    fn focused_text(&self) -> Option<(String, (usize, usize))> {
        self.renaming.map(|(name, _)| (name.into(), (0, 0)))
    }
    fn names_beside(&self) -> Vec<String> {
        let others = self.renaming.map_or(&[][..], |(_, others)| others);
        others.iter().map(|n| n.to_string()).collect()
    }
    fn hidden_extension(&self) -> Option<String> {
        self.hidden_extension.map(String::from)
    }
    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        self.log(format!("scroll {dx} {dy}"));
        if let Some((at, max)) = &mut *self.list.lock().unwrap() {
            *at = (*at - dy).clamp(0, *max);
        }
        Ok(())
    }
    fn key_combo(&self, keys: &[String]) -> Result<()> {
        let combo = keys.join("+");
        if let Some((k, app)) = self.key_moves_to
            && k == combo
        {
            *self.front.lock().unwrap() = Some(app.into());
            *self.active.lock().unwrap() = None;
        }
        self.log(format!("key {combo}"));
        if combo == "enter" && self.return_opens.is_some() {
            *self.default_button.lock().unwrap() = self.return_opens;
        }
        Ok(())
    }
    fn key_hold(&self, keys: &[String], _: f64) -> Result<()> {
        self.log(format!("hold {}", keys.join("+")));
        Ok(())
    }
    fn type_text(&self, text: &str) -> Result<()> {
        self.log(format!("type {text}"));
        if let Some((k, app)) = self.key_moves_to
            && k == format!("type {text}")
        {
            *self.front.lock().unwrap() = Some(app.into());
            *self.active.lock().unwrap() = Some(app.into());
        }
        if text == "\n" && self.return_opens.is_some() {
            *self.default_button.lock().unwrap() = self.return_opens;
        }
        Ok(())
    }
    fn open_app(&self, name: &str) -> Result<()> {
        let path = if name.contains('/') {
            name.to_string()
        } else {
            format!("/Applications/{name}.app")
        };
        if !self.open_does_nothing {
            *self.front.lock().unwrap() = Some(path);
            *self.active.lock().unwrap() = None;
        }
        self.log(format!("open {name}"));
        Ok(())
    }
    fn open_settings(&self, pane: &str) -> Result<()> {
        *self.front.lock().unwrap() = Some("/Applications/System Settings.app".into());
        *self.active.lock().unwrap() = None;
        self.log(format!("settings {pane}"));
        Ok(())
    }
    fn app_path(&self, name: &str) -> Option<String> {
        if let Some((_, path)) = self.translated.filter(|(shown, _)| *shown == name) {
            return Some(path.into());
        }
        Some(format!("/Applications/{name}.app"))
    }
    fn front_app(&self) -> Option<String> {
        self.front.lock().unwrap().clone()
    }
    fn active_app(&self) -> Option<String> {
        self.active.lock().unwrap().clone()
    }
    fn locked(&self) -> bool {
        let mut left = self.locked.lock().unwrap();
        if *left == 0 || self.locks_after.is_some_and(|n| self.calls().len() < n) {
            return false;
        }
        *left -= 1;
        true
    }
    fn host_apps(&self) -> Vec<String> {
        vec!["/Applications/Claude.app".into()]
    }
    fn window_signature(&self) -> Option<WindowSig> {
        let front = self.front.lock().unwrap().clone()?;
        Some(WindowSig {
            pid: 1,
            title: front,
            sheets: 0,
        })
    }
    fn clipboard_change_count(&self) -> Option<i64> {
        let (text, count) = *self.clipboard.lock().unwrap();
        text.map(|_| count)
    }
    fn clipboard_text(&self) -> std::result::Result<String, Vec<String>> {
        let (text, _) = *self.clipboard.lock().unwrap();
        text.map(String::from).ok_or(vec![])
    }
    fn middle_click_pastes(&self) -> Option<String> {
        self.selected.map(String::from)
    }
    fn paste_script(&self, text: &str) -> Result<bool> {
        self.log(format!("paste {text}"));
        Ok(true)
    }
    fn opens_at(&self, x: f64, _: f64) -> Option<String> {
        // A Finder row of a .command, at x 900; a file whose name is not told, at x 905.
        match x {
            900.0 => Some("/System/Applications/Utilities/Terminal.app".into()),
            905.0 => Some(UNREADABLE.into()),
            _ => None,
        }
    }
    fn button_at(&self, _: f64, _: f64) -> Option<UiTarget> {
        self.button.lock().unwrap().map(textedit_button)
    }
    fn default_button(&self) -> Option<UiTarget> {
        self.default_button.lock().unwrap().map(textedit_button)
    }
    fn key_button(&self, keys: &[String]) -> Option<UiTarget> {
        if let Some((_, b)) = self.key_button.as_ref().filter(|(k, _)| keys == [*k]) {
            return Some(b.clone());
        }
        keys.contains(&"enter".to_string())
            .then(|| self.default_button())
            .flatten()
    }
    fn return_runs(&self) -> Option<String> {
        self.runs.map(Into::into)
    }
    fn ui_view(&self) -> Option<UiView> {
        if self.controls.is_empty() {
            return None;
        }
        self.log("ui_view".into());
        Some(UiView {
            app: "TextEdit".into(),
            window: "notes.txt".into(),
            controls: self
                .controls
                .iter()
                .map(|(id, _, label, center)| Control {
                    id: *id,
                    role: "button".into(),
                    label: label.to_string(),
                    value: None,
                    states: Vec::new(),
                    center: Some(*center),
                })
                .collect(),
            menus: vec!["File".into(), "Edit".into()],
            more: 0,
        })
    }
    fn windows_elsewhere(&self) -> Vec<OtherWindow> {
        self.elsewhere.clone()
    }
    fn scroll_position(&self, _: f64, _: f64, horizontal: bool) -> Option<f64> {
        let (at, max) = (*self.list.lock().unwrap())?;
        (self.list_bar && !horizontal).then_some(at as f64 / max as f64)
    }
    fn ui_target(&self, id: u32) -> Option<UiTarget> {
        let (_, app, label, center) = self.controls.iter().find(|c| c.0 == id)?;
        Some(UiTarget {
            app: Some(app.to_string()),
            center: Some(*center),
            role: "button".into(),
            label: label.to_string(),
            question: None,
        })
    }
    fn ui_press(&self, id: u32) -> Result<String> {
        self.log(format!("press e{id}"));
        Ok(format!("pressed e{id}"))
    }
    fn ui_set_value(&self, id: u32, text: &str) -> Result<String> {
        self.log(format!("set e{id} {text}"));
        Ok(format!("set e{id}"))
    }
    fn ui_menu_item(&self, path: &[String]) -> Result<MenuItem> {
        let (command, shortcut) = self.menu_command.unwrap_or(("", ""));
        Ok(MenuItem {
            path: path.to_vec(),
            command: Some(command.to_string()).filter(|c| !c.is_empty()),
            shortcut: Some(shortcut.to_string()).filter(|c| !c.is_empty()),
            enabled: true,
        })
    }
    fn ui_press_menu(&self, path: &[String]) -> Result<String> {
        self.log(format!("menu {}", path.join(" > ")));
        Ok(format!("chose {}", path.join(" > ")))
    }
}

/// Plays back decisions; records what the loop sent it.
struct Script {
    decisions: Vec<Decision>,
    /// What it says when it takes stock, working alone.
    stock: Vec<(State, &'static str)>,
    seen: Arc<Mutex<Vec<String>>>,
}

fn decide(actions: Vec<Action>, done: bool, msg: &str) -> Decision {
    Decision {
        actions: actions
            .into_iter()
            .enumerate()
            .map(|(i, action)| PlannedAction {
                id: format!("a{i}"),
                action,
            })
            .collect(),
        done,
        message: msg.into(),
        options: Vec::new(),
        notice: None,
        model_ms: 10.0,
        usage: Usage {
            input_tokens: 100,
            output_tokens: 10,
            cache_read_tokens: 0,
        },
        stop: Stop::Normal,
        retries: 0,
        timing: BTreeMap::new(),
        cost_usd: 0.001,
    }
}

impl Provider for Script {
    fn label(&self) -> String {
        "script".into()
    }
    fn start(&mut self, _: &Os, task: &str, _: Option<&str>, shot: &Shot) -> Result<Decision> {
        self.seen.lock().unwrap().push(format!(
            "start {task} {}x{}{}{}",
            shot.width,
            shot.height,
            shot.note
                .as_ref()
                .map(|n| format!(" note: {n}"))
                .unwrap_or_default(),
            shot.controls
                .as_ref()
                .map(|c| format!(" controls: {c}"))
                .unwrap_or_default()
        ));
        Ok(self.decisions.remove(0))
    }
    fn step(&mut self, results: &[ActionResult], shot: Option<&Shot>) -> Result<Decision> {
        let r: Vec<String> = results
            .iter()
            .map(|r| format!("{}:{}:{}", r.id, r.ok, r.text))
            .collect();
        let controls = shot
            .and_then(|s| s.controls.as_ref())
            .map(|c| format!(" controls: {c}"))
            .unwrap_or_default();
        self.seen.lock().unwrap().push(format!(
            "step {} shot={}{controls}",
            r.join(" | "),
            shot.is_some()
        ));
        Ok(self.decisions.remove(0))
    }
    fn offer_choices(&mut self) {
        self.seen.lock().unwrap().push("offers".into());
    }
    fn chosen(&mut self, picked: &str, _: &Shot) -> Result<Decision> {
        self.seen.lock().unwrap().push(format!("chosen {picked}"));
        Ok(self.decisions.remove(0))
    }
    fn verify(&mut self, task: &str, _: &Shot) -> Result<Decision> {
        let chose = if task.contains("I chose:") {
            " with the choice"
        } else {
            ""
        };
        self.seen.lock().unwrap().push(format!("verify{chose}"));
        Ok(self.decisions.remove(0))
    }
    fn at_limit(&mut self, _: &str, _: &Shot) -> Result<Decision> {
        self.seen.lock().unwrap().push("at_limit".into());
        Ok(self.decisions.remove(0))
    }
    fn progress(&mut self, _: &str, before: Option<&str>, _: &Shot) -> Result<Progress> {
        self.seen
            .lock()
            .unwrap()
            .push(format!("progress before={before:?}"));
        let (state, summary) = self.stock.remove(0);
        Ok(Progress {
            state,
            summary: summary.into(),
            notes: format!("notes: {summary}"),
            model_ms: 10.0,
            usage: Usage {
                input_tokens: 50,
                output_tokens: 5,
                cache_read_tokens: 0,
            },
            cost_usd: 0.0,
            retries: 0,
        })
    }
    fn start_over(&mut self, p: &Progress, steps: u32, stuck: bool, _: &Shot) -> Result<Decision> {
        self.seen.lock().unwrap().push(format!(
            "start over {} steps={steps} stuck={stuck}",
            p.notes
        ));
        Ok(self.decisions.remove(0))
    }
    fn data_location(&self) -> Notice {
        Notice::raw("nowhere")
    }
}

struct Yes(bool);
impl Confirmer for Yes {
    fn confirm(&self, _: &str) -> bool {
        self.0
    }
}

fn setup(fake: Fake, confirm: ConfirmMode, allow: bool) -> (Arc<Fake>, Executor, Arc<AtomicBool>) {
    setup_with(fake, confirm, Arc::new(Yes(allow)))
}

fn setup_with(
    fake: Fake,
    confirm: ConfirmMode,
    confirmer: Arc<dyn Confirmer>,
) -> (Arc<Fake>, Executor, Arc<AtomicBool>) {
    let fake = Arc::new(fake);
    let platform: Arc<dyn Platform> = fake.clone();
    let screen = Screen::new(platform.clone(), 1280).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let opts = ExecutorOptions {
        confirm,
        takeover: TakeoverMode::Batch,
        allow_terminal: false,
        settle: Duration::ZERO,
        ..ExecutorOptions::default()
    };
    let ex = Executor::new(platform, screen, opts, confirmer, stop.clone()).unwrap();
    (fake, ex, stop)
}

fn run(
    decisions: Vec<Decision>,
    ex: &mut Executor,
    verify: u32,
) -> (mydive_core::RunResult, Vec<String>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let p = Script {
        decisions,
        stock: vec![],
        seen: seen.clone(),
    };
    let opts = RunOptions {
        max_steps: 10,
        verify,
        ..RunOptions::default()
    };
    run_opts(p, ex, opts, seen)
}

fn run_opts(
    mut p: Script,
    ex: &mut Executor,
    opts: RunOptions,
    seen: Arc<Mutex<Vec<String>>>,
) -> (mydive_core::RunResult, Vec<String>) {
    let res = run_task("the task", &mut p, ex, &opts, &mut |_: Event| {});
    let seen = seen.lock().unwrap().clone();
    (res, seen)
}

#[test]
fn with_two_displays_the_model_sees_both_and_clicks_land_on_either() {
    let (fake, mut ex, _) = setup(
        Fake {
            two_displays: true,
            ..Fake::default()
        },
        ConfirmMode::None,
        false,
    );
    let click = |x, y| Action::Click {
        button: Button::Left,
        count: 1,
        at: Some(Point::new(x, y)),
        hold: None,
    };
    let (res, seen) = run(
        vec![
            decide(
                vec![
                    Action::OpenApp {
                        app: "TextEdit".into(),
                    },
                    click(512, 320),
                    click(512, 960),
                ],
                false,
                "",
            ),
            decide(vec![], true, "x"),
        ],
        &mut ex,
        0,
    );
    assert_eq!(res.status, RunStatus::Done, "{res:?}");
    // One image of the whole desk: 1600x2000 points, the Mac's display above the main one.
    assert!(
        seen[0].starts_with("start the task 1024x1280 note: "),
        "{}",
        seen[0]
    );
    assert!(
        seen[0].contains("built-in display (above the main display)"),
        "{}",
        seen[0]
    );
    assert!(seen[0].contains("The mouse is on the ipad"), "{}", seen[0]);
    assert!(
        seen[0].contains("real arrangement, read from macOS:")
            && seen[0].contains("ipad (the main display, with the menu bar)"),
        "{}",
        seen[0]
    );
    let calls = fake.calls();
    assert!(
        calls.iter().any(|c| c == "capture area 0,-1000,1600,2000"),
        "{calls:?}"
    );
    // A click in the upper half lands on the display above (negative y), one below on the main.
    assert!(calls.iter().any(|c| c == "move 800,-500"), "{calls:?}");
    assert!(calls.iter().any(|c| c == "move 800,500"), "{calls:?}");
}

#[test]
fn only_the_main_display_when_asked() {
    let fake = Arc::new(Fake {
        two_displays: true,
        ..Fake::default()
    });
    let platform: Arc<dyn Platform> = fake.clone();
    let screen = Screen::new(platform, 1280)
        .unwrap()
        .with_displays(DisplayMode::Main);
    let shot = screen.capture().unwrap();
    assert_eq!((shot.width, shot.height), (1280, 800));
    assert!(shot.note.is_none());
    assert!(!fake.calls().iter().any(|c| c.starts_with("capture area")));
    assert_eq!(screen.to_logical(Point::new(640, 400)), (800.0, 500.0));
}

#[test]
fn clicks_land_in_logical_points_and_done_is_verified_twice() {
    let (fake, mut ex, _) = setup(Fake::default(), ConfirmMode::None, false);
    let click = Action::Click {
        button: Button::Left,
        count: 2,
        at: Some(Point::new(640, 400)),
        hold: None,
    };
    let (res, seen) = run(
        vec![
            decide(
                vec![
                    Action::OpenApp {
                        app: "TextEdit".into(),
                    },
                    click,
                ],
                false,
                "",
            ),
            decide(vec![], true, "done once"),
            decide(
                vec![Action::Type { text: "fix".into() }],
                false,
                "acting in verification",
            ),
            decide(vec![], true, "done after fixing"),
            decide(vec![], true, "confirmed"),
        ],
        &mut ex,
        2,
    );
    assert_eq!(res.status, RunStatus::Done, "{res:?}");
    assert_eq!(res.message, "confirmed");
    assert_eq!(res.verify_rounds, 2);
    assert_eq!(res.verify_acted, 1);
    assert_eq!(res.usage.input_tokens, 500);
    assert!((res.cost_usd - 0.005).abs() < 1e-9);
    // 1600x1000 logical -> 1280x800 model: (640,400) is the center.
    assert!(
        fake.calls().contains(&"move 800,500".to_string()),
        "{:?}",
        fake.calls()
    );
    assert!(fake.calls().contains(&"click Left 2 []".to_string()));
    assert_eq!(seen[0], "start the task 1280x800");
    assert_eq!(seen.iter().filter(|s| *s == "verify").count(), 2);
}

#[test]
fn verification_can_be_off() {
    let (_, mut ex, _) = setup(Fake::default(), ConfirmMode::None, false);
    let (res, seen) = run(vec![decide(vec![], true, "42")], &mut ex, 0);
    assert_eq!(res.status, RunStatus::Done);
    assert!(!seen.contains(&"verify".to_string()));
}

#[test]
fn a_failed_action_skips_the_rest_of_the_batch() {
    let (fake, mut ex, _) = setup(Fake::default(), ConfirmMode::None, false);
    let (res, seen) = run(
        vec![
            decide(
                vec![
                    Action::OpenApp {
                        app: "Notes".into(),
                    },
                    Action::Key {
                        combo: "cmd+banana".into(),
                        repeat: 1,
                    },
                    Action::Type {
                        text: "never typed".into(),
                    },
                ],
                false,
                "",
            ),
            decide(vec![], true, "gave up"),
        ],
        &mut ex,
        0,
    );
    assert_eq!(res.action_errors, 1);
    assert!(!fake.calls().iter().any(|c| c.contains("never typed")));
    assert!(seen[1].contains("a1:false:unknown key"), "{}", seen[1]);
    assert!(seen[1].contains("a2:false:not executed"), "{}", seen[1]);
    assert!(seen[1].ends_with("shot=true"));
}

#[test]
fn keystrokes_into_the_host_app_and_terminals_are_blocked() {
    let fake = Fake::default();
    *fake.front.lock().unwrap() = Some("/Applications/Claude.app".into());
    let (fake, mut ex, _) = setup(fake, ConfirmMode::None, false);
    let (_, seen) = run(
        vec![
            decide(
                vec![Action::Type {
                    text: "rm -rf".into(),
                }],
                false,
                "",
            ),
            decide(
                vec![Action::OpenApp {
                    app: "Terminal".into(),
                }],
                false,
                "",
            ),
            decide(
                vec![Action::Key {
                    combo: "cmd+tab".into(),
                    repeat: 1,
                }],
                false,
                "",
            ),
            decide(vec![], true, "x"),
        ],
        &mut ex,
        0,
    );
    assert!(
        seen[1].contains("Blocked: the frontmost window belongs to claude.app"),
        "{}",
        seen[1]
    );
    assert!(
        seen[2].contains("does not open or type into terminal apps"),
        "{}",
        seen[2]
    );
    assert!(
        seen[3].contains("a0:true"),
        "cmd shortcuts pass: {}",
        seen[3]
    );
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| c.starts_with("type") || c == "open Terminal")
    );
}

#[test]
fn a_terminal_is_not_opened_by_its_translated_name_either() {
    for name in ["Terminale", "Terminale.app"] {
        let fake = Fake {
            translated: Some((name, "/System/Applications/Utilities/Terminal.app")),
            ..Fake::default()
        };
        let (fake, mut ex, _) = setup(fake, ConfirmMode::None, false);
        let r = act(&mut ex, Action::OpenApp { app: name.into() }).unwrap();
        assert!(r.text.starts_with("Blocked"), "{name}: {r:?}");
        assert_eq!(fake.calls(), Vec::<String>::new(), "{name}");
    }
}

#[test]
fn risky_combo_needs_a_yes() {
    let (fake, mut ex, _) = setup(Fake::default(), ConfirmMode::Risky, false);
    *fake.front.lock().unwrap() = Some("/Applications/TextEdit.app".into());
    let (res, _) = run(
        vec![decide(
            vec![Action::Key {
                combo: "cmd+q".into(),
                repeat: 1,
            }],
            false,
            "",
        )],
        &mut ex,
        0,
    );
    assert_eq!(res.status, RunStatus::Denied);
    assert!(!fake.calls().iter().any(|c| c == "key command+q"));

    let (fake, mut ex, _) = setup(Fake::default(), ConfirmMode::Risky, true);
    let (_, _) = run(
        vec![
            decide(
                vec![Action::Key {
                    combo: "cmd+q".into(),
                    repeat: 1,
                }],
                false,
                "",
            ),
            decide(vec![], true, "ok"),
        ],
        &mut ex,
        0,
    );
    assert!(fake.calls().iter().any(|c| c == "key command+q"));
}

/// Answering makes the app running myDive active, as a click in its floating HUD does: it gets
/// the keys while Calculator's window stays in front.
struct AllowFromTheHost(Arc<Fake>);
impl Confirmer for AllowFromTheHost {
    fn confirm(&self, _: &str) -> bool {
        *self.0.active.lock().unwrap() = Some("/Applications/Claude.app".into());
        true
    }
}

#[test]
fn answering_in_the_host_gives_the_front_back_before_the_key() {
    let fake = Arc::new(Fake::default());
    *fake.front.lock().unwrap() = Some("/System/Applications/Calculator.app".into());
    let platform: Arc<dyn Platform> = fake.clone();
    let screen = Screen::new(platform.clone(), 1280).unwrap();
    let opts = ExecutorOptions {
        confirm: ConfirmMode::Risky,
        takeover: TakeoverMode::Batch,
        allow_terminal: false,
        settle: Duration::ZERO,
        ..ExecutorOptions::default()
    };
    let confirmer = Arc::new(AllowFromTheHost(fake.clone()));
    let stop = Arc::new(AtomicBool::new(false));
    let mut ex = Executor::new(platform, screen, opts, confirmer, stop).unwrap();
    let (_, seen) = run(
        vec![
            decide(
                vec![Action::Key {
                    combo: "cmd+q".into(),
                    repeat: 1,
                }],
                false,
                "",
            ),
            decide(vec![], true, "x"),
        ],
        &mut ex,
        0,
    );
    let calls = fake.calls();
    let reopen = calls
        .iter()
        .position(|c| c == "open /System/Applications/Calculator.app");
    let quit = calls.iter().position(|c| c == "key command+q");
    assert!(reopen.is_some() && reopen < quit, "{calls:?}");
    assert!(seen[1].contains("a0:true"), "{}", seen[1]);
}

#[test]
fn cmd_shortcuts_into_the_host_are_blocked_but_cmd_tab_passes() {
    let fake = Fake::default();
    *fake.front.lock().unwrap() = Some("/Applications/Claude.app".into());
    let (fake, mut ex, _) = setup(fake, ConfirmMode::None, false);
    let key = |combo: &str| {
        decide(
            vec![Action::Key {
                combo: combo.into(),
                repeat: 1,
            }],
            false,
            "",
        )
    };
    let (_, seen) = run(
        vec![
            key("cmd+q"),
            key("cmd+shift+tab"),
            decide(vec![], true, "x"),
        ],
        &mut ex,
        0,
    );
    assert!(seen[1].contains("Blocked"), "{}", seen[1]);
    assert!(seen[2].contains("a0:true"), "{}", seen[2]);
    assert!(!fake.calls().iter().any(|c| c == "key command+q"));
}

#[test]
fn the_user_moving_the_mouse_stops_the_batch() {
    let (fake, mut ex, _) = setup(
        Fake {
            user_moves_after: Some(2),
            ..Fake::default()
        },
        ConfirmMode::None,
        false,
    );
    let at = |x| Action::MouseMove {
        to: Point::new(x, 10),
    };
    let (res, _) = run(
        vec![decide(vec![at(10), at(20), at(30)], false, "")],
        &mut ex,
        0,
    );
    assert_eq!(res.status, RunStatus::Takeover, "{res:?}");
    assert!(
        !fake.calls().iter().any(|c| c.starts_with("move 38")),
        "{:?}",
        fake.calls()
    );
}

/// Three moves, the user moving the mouse `by` points after the second; then done.
fn moved_by(by: f64) -> RunStatus {
    let (_, mut ex, _) = setup(
        Fake {
            user_moves_after: Some(2),
            user_moves_by: Some(by),
            ..Fake::default()
        },
        ConfirmMode::None,
        false,
    );
    let at = |x| Action::MouseMove {
        to: Point::new(x, 10),
    };
    let (res, _) = run(
        vec![
            decide(vec![at(10), at(20), at(30)], false, ""),
            decide(vec![], true, "done"),
        ],
        &mut ex,
        0,
    );
    res.status
}

#[test]
fn a_hand_resting_on_the_trackpad_is_not_a_takeover() {
    // 17 and 25 points stopped runs on the developer's Mac (experiments section 47); the limit
    // is 40, pinned from both sides with literals rather than the constant.
    assert_eq!(moved_by(25.0), RunStatus::Done);
    assert_eq!(moved_by(39.0), RunStatus::Done);
    assert_eq!(moved_by(41.0), RunStatus::Takeover);
}

#[test]
fn the_user_lets_the_run_go_on_after_moving_the_mouse() {
    let (fake, mut ex, _) = setup(
        Fake {
            user_moves_after: Some(2),
            ..Fake::default()
        },
        ConfirmMode::None,
        true,
    );
    let at = |x| Action::MouseMove {
        to: Point::new(x, 10),
    };
    let (res, seen) = run(
        vec![
            decide(vec![at(10), at(20), at(30)], false, ""),
            decide(vec![], true, "done"),
        ],
        &mut ex,
        0,
    );
    assert_eq!(res.status, RunStatus::Done, "{res:?}");
    assert_eq!(res.resumed, 1);
    assert!(
        !fake.calls().iter().any(|c| c.starts_with("move 38")),
        "{:?}",
        fake.calls()
    );
    assert!(
        seen[1].contains("a2:false:not executed: the user took the mouse")
            && seen[1].contains("shot=true"),
        "{}",
        seen[1]
    );
}

/// Allows every action and never lets a run go on after a takeover.
struct AllowButNoResume;
impl Confirmer for AllowButNoResume {
    fn confirm(&self, _: &str) -> bool {
        true
    }
    fn resume(&self) -> bool {
        false
    }
}

#[test]
fn moving_the_mouse_back_after_allowing_is_not_a_takeover() {
    // The user clicks Allow in the HUD, then takes the hand back while the batch goes on.
    let (fake, mut ex, _) = setup_with(
        Fake {
            user_moves_after: Some(1),
            ..Fake::default()
        },
        ConfirmMode::Risky,
        Arc::new(AllowButNoResume),
    );
    let at = |x| Action::MouseMove {
        to: Point::new(x, 10),
    };
    let cmd_q = Action::Key {
        combo: "cmd+q".into(),
        repeat: 1,
    };
    let (res, _) = run(
        vec![
            decide(vec![cmd_q, at(10), at(20)], false, ""),
            decide(vec![], true, "done"),
        ],
        &mut ex,
        0,
    );
    assert_eq!(res.status, RunStatus::Done, "{res:?}");
    assert_eq!(fake.calls()[0], "key command+q", "{:?}", fake.calls());
    assert!(
        fake.calls().iter().any(|c| c.starts_with("move 25")),
        "{:?}",
        fake.calls()
    );
}

#[test]
fn kill_switch_stops_before_the_next_action() {
    let (fake, mut ex, stop) = setup(Fake::default(), ConfirmMode::None, false);
    stop.store(true, Ordering::Relaxed);
    let (res, _) = run(
        vec![decide(vec![Action::Type { text: "x".into() }], false, "")],
        &mut ex,
        0,
    );
    assert_eq!(res.status, RunStatus::Stopped);
    assert!(fake.calls().is_empty());
}

#[test]
fn zoom_ends_the_batch_with_its_image_and_no_extra_screenshot() {
    let (_, mut ex, _) = setup(Fake::default(), ConfirmMode::None, false);
    let (res, seen) = run(
        vec![
            decide(
                vec![Action::Zoom {
                    region: [0, 0, 640, 400],
                }],
                false,
                "",
            ),
            decide(vec![], true, "x"),
        ],
        &mut ex,
        0,
    );
    assert_eq!(res.status, RunStatus::Done);
    assert!(
        seen[1].contains("a0:true:image attached") && seen[1].ends_with("shot=false"),
        "{}",
        seen[1]
    );
}

#[test]
fn max_steps() {
    let (_, mut ex, _) = setup(Fake::default(), ConfirmMode::None, false);
    let wait = || decide(vec![Action::Wait { secs: 0.0 }], false, "");
    let (res, _) = run((0..11).map(|_| wait()).collect(), &mut ex, 0);
    assert_eq!(res.status, RunStatus::MaxSteps);
    assert_eq!(res.steps, 10);
}

/// Answers questions from a list and records them.
struct Answers(Mutex<Vec<bool>>, Mutex<Vec<String>>);
impl Confirmer for Answers {
    fn confirm(&self, _: &str) -> bool {
        true
    }
    fn ask(&self, q: &Notice) -> bool {
        self.1.lock().unwrap().push(q.text.clone());
        self.0.lock().unwrap().remove(0)
    }
}

fn limited(
    decisions: Vec<Decision>,
    answers: Vec<bool>,
    at_limit: AtLimit,
) -> (mydive_core::RunResult, Vec<String>, Vec<String>) {
    let confirmer = Arc::new(Answers(Mutex::new(answers), Mutex::new(vec![])));
    let (_, mut ex, _) = setup_with(Fake::default(), ConfirmMode::None, confirmer.clone());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let p = Script {
        decisions,
        stock: vec![],
        seen: seen.clone(),
    };
    let opts = RunOptions {
        max_steps: 3,
        verify: 0,
        more_steps: 2,
        at_limit,
        ..RunOptions::default()
    };
    let (res, seen) = run_opts(p, &mut ex, opts, seen);
    let asked = confirmer.1.lock().unwrap().clone();
    (res, seen, asked)
}

fn wait(msg: &str) -> Decision {
    decide(vec![Action::Wait { secs: 0.0 }], false, msg)
}

#[test]
fn at_the_limit_a_yes_gives_more_steps_and_a_no_ends_the_run() {
    // 3 steps, then the user says yes (2 more), then no.
    let (res, _, asked) = limited(
        (0..6).map(|i| wait(&format!("adding leg {i}"))).collect(),
        vec![true, false],
        AtLimit::AskUser,
    );
    assert_eq!(res.status, RunStatus::MaxSteps);
    assert_eq!(res.steps, 5);
    assert_eq!(res.extended, 1);
    assert_eq!(asked.len(), 2);
    assert_eq!(
        asked[0],
        "myDive used its 3 steps and the task is not finished.\n\nLast step: adding leg 3\n\nGo on for 2 more steps?"
    );
    assert!(asked[1].starts_with("myDive used its 5 steps"));
}

#[test]
fn at_the_limit_a_done_needs_no_question() {
    // The model says done right at the limit: the run ends as done, nobody is asked.
    let mut d: Vec<Decision> = (0..3).map(|_| wait("")).collect();
    d.push(decide(vec![], true, "the dog is modelled"));
    let (res, _, asked) = limited(d, vec![], AtLimit::AskUser);
    assert_eq!(res.status, RunStatus::Done);
    assert!(asked.is_empty());
}

#[test]
fn the_model_judges_first_and_asks_only_when_not_done() {
    // It judges the task done: done, no question.
    let mut d: Vec<Decision> = (0..4).map(|_| wait("")).collect();
    d.push(decide(vec![], true, "every requirement is on screen"));
    let (res, seen, asked) = limited(d, vec![], AtLimit::ModelJudges);
    assert_eq!(res.status, RunStatus::Done);
    assert_eq!(res.message, "every requirement is on screen");
    assert!(seen.contains(&"at_limit".to_string()));
    assert!(asked.is_empty());

    // It judges it not done: the user is asked, with the judge's words, and says no.
    let mut d: Vec<Decision> = (0..4).map(|_| wait("")).collect();
    d.push(wait("the tail is missing"));
    let (res, _, asked) = limited(d, vec![false], AtLimit::ModelJudges);
    assert_eq!(res.status, RunStatus::MaxSteps);
    assert_eq!(asked.len(), 1);
    assert!(asked[0].contains("Last step: the tail is missing"));
}

fn on_its_own(
    decisions: Vec<Decision>,
    stock: Vec<(State, &'static str)>,
    answers: Vec<bool>,
    max_time: Duration,
) -> (mydive_core::RunResult, Vec<String>, Vec<String>) {
    let confirmer = Arc::new(Answers(Mutex::new(answers), Mutex::new(vec![])));
    let (_, mut ex, _) = setup_with(Fake::default(), ConfirmMode::None, confirmer.clone());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let p = Script {
        decisions,
        stock,
        seen: seen.clone(),
    };
    let opts = RunOptions {
        max_steps: 3,
        verify: 1,
        alone: Some(Alone { max_time }),
        ..RunOptions::default()
    };
    let (res, seen) = run_opts(p, &mut ex, opts, seen);
    let asked = confirmer.1.lock().unwrap().clone();
    (res, seen, asked)
}

const HOUR: Duration = Duration::from_secs(3600);

#[test]
fn alone_it_goes_on_from_its_notes_without_a_question() {
    // 3 steps and a planned 4th that is dropped, twice; then done, and checked.
    let mut d: Vec<Decision> = (0..8).map(|i| wait(&format!("step {i}"))).collect();
    d.push(decide(vec![], true, "a cat"));
    d.push(decide(vec![], true, "a cat, saved"));
    let (res, seen, asked) = on_its_own(
        d,
        vec![
            (State::Advancing, "the body is there"),
            (State::Advancing, "the head too"),
        ],
        vec![],
        HOUR,
    );
    assert_eq!(res.status, RunStatus::Done, "{}", res.message);
    assert_eq!(res.message, "a cat, saved");
    assert_eq!(res.extended, 2);
    assert!(asked.is_empty());
    assert!(seen[0].starts_with("start the task\n\nI am away"));
    let stock: Vec<&String> = seen
        .iter()
        .filter(|s| s.contains("progress") || s.contains("over"))
        .collect();
    assert_eq!(
        stock,
        [
            "progress before=None",
            "start over notes: the body is there steps=3 stuck=false",
            "progress before=Some(\"the body is there\")",
            "start over notes: the head too steps=6 stuck=false",
        ]
    );
    assert!(seen.contains(&"verify".to_string()));
}

#[test]
fn alone_and_stuck_twice_it_waits_for_the_user() {
    let (res, seen, asked) = on_its_own(
        (0..8).map(|_| wait("")).collect(),
        vec![(State::Stuck, "no tail"), (State::Stuck, "still no tail")],
        vec![false],
        HOUR,
    );
    // The first time it is told to try another way, the second the user is asked.
    assert!(seen.iter().any(|s| s.ends_with("steps=3 stuck=true")));
    assert_eq!(asked.len(), 1);
    assert!(asked[0].contains("stuck") && asked[0].contains("still no tail"));
    assert_eq!(res.status, RunStatus::MaxSteps);
    assert_eq!(res.message, "still no tail");
    assert_eq!(res.steps, 6);
}

#[test]
fn alone_the_time_ends_with_a_question_and_a_yes_goes_on() {
    // No time at all: it takes stock at once, then goes on for as long again and is asked again.
    let (res, seen, asked) = on_its_own(
        (0..4).map(|_| wait("")).collect(),
        vec![(State::Advancing, "half"), (State::Advancing, "half")],
        vec![true, false],
        Duration::ZERO,
    );
    assert_eq!(asked.len(), 2);
    assert!(asked[0].contains("the time you gave it") && asked[0].contains("half"));
    assert!(seen.iter().any(|s| s.starts_with("start over")));
    assert_eq!(res.status, RunStatus::MaxSteps);
}

#[test]
fn alone_a_done_that_never_comes_ends_with_a_question() {
    // It says done when it takes stock, over and over, and never ends the task.
    let (res, _, asked) = on_its_own(
        (0..12).map(|_| wait("")).collect(),
        vec![(State::Done, "all there"), (State::Done, "all there")],
        vec![false],
        Duration::ZERO,
    );
    assert_eq!(asked.len(), 1);
    assert_eq!(res.status, RunStatus::MaxSteps);
}

#[test]
fn a_locked_screen_is_waited_for_and_what_was_planned_is_not_done() {
    // Locked after the first key of a batch: the second would go into the password field.
    let fake = Fake {
        locked: Mutex::new(1),
        locks_after: Some(1),
        ..Fake::default()
    };
    *fake.front.lock().unwrap() = Some("/System/Applications/TextEdit.app".into());
    let (fake, mut ex, _) = setup(fake, ConfirmMode::None, false);
    let text = |s: &str| Action::Type { text: s.into() };
    let (res, seen) = run(
        vec![
            decide(vec![text("one"), text("two")], false, ""),
            decide(vec![], true, "ok"),
        ],
        &mut ex,
        0,
    );
    assert_eq!(res.status, RunStatus::Done);
    assert_eq!(count(&fake, "type one"), 1);
    assert_eq!(count(&fake, "type two"), 0);
    assert!(seen[1].contains("locked the screen"), "{}", seen[1]);
}

#[test]
fn a_late_yes_holds_only_for_the_screen_it_was_asked_about() {
    let quit = |changes_at| {
        let fake = Fake {
            changes_at,
            ..Fake::default()
        };
        let (fake, mut ex, asked) = asking(fake, ConfirmMode::Risky, true);
        ex.opts.late = Duration::ZERO;
        let res = act(&mut ex, key_action("cmd+q")).unwrap();
        let again = act(&mut ex, key_action("cmd+q")).unwrap();
        let times = asked.what.lock().unwrap().len();
        (res, again.ok, times, count(&fake, "key command+q"))
    };
    // Nothing changed: it is what the user was asked about.
    let (res, _, _, _) = quit(None);
    assert!(res.ok, "{}", res.text);
    // The user used the computer before answering: not done, and asked again about what is there.
    let (res, again, times, pressed) = quit(Some(2));
    assert!(!res.ok && res.text.contains("no longer"), "{}", res.text);
    assert!(again);
    assert_eq!((times, pressed), (2, 1));
}

#[test]
fn a_stopped_run_asks_nothing() {
    let (fake, _, asked) = asking(Fake::default(), ConfirmMode::Risky, true);
    let mut ex = executor_with(&fake, asked.clone(), Arc::new(AtomicBool::new(true)));
    assert!(!ex.ask_user(&Notice::raw("go on?")));
    assert!(asked.what.lock().unwrap().is_empty());
}

#[test]
fn a_locked_screen_takes_no_keys_from_a_client_either() {
    // Claude's calls go to the executor without the loop that waits for the unlock.
    let fake = Fake {
        locked: Mutex::new(1),
        ..Fake::default()
    };
    let (fake, mut ex, _) = asking(fake, ConfirmMode::None, true);
    let text = Action::Type { text: "one".into() };
    let res = act(&mut ex, text).unwrap();
    assert!(!res.ok && res.text.contains("locked"), "{}", res.text);
    assert_eq!(count(&fake, "type one"), 0);
}

fn executor_with(
    fake: &Arc<Fake>,
    confirmer: Arc<dyn Confirmer>,
    stop: Arc<AtomicBool>,
) -> Executor {
    let platform: Arc<dyn Platform> = fake.clone();
    let screen = Screen::new(platform.clone(), 1280).unwrap();
    let opts = ExecutorOptions {
        confirm: ConfirmMode::Risky,
        takeover: TakeoverMode::Batch,
        allow_terminal: false,
        settle: Duration::ZERO,
        ..ExecutorOptions::default()
    };
    Executor::new(platform, screen, opts, confirmer, stop).unwrap()
}

fn key(combo: &str, repeat: u32) -> Decision {
    decide(
        vec![Action::Key {
            combo: combo.into(),
            repeat,
        }],
        false,
        "",
    )
}

fn count(fake: &Fake, call: &str) -> usize {
    fake.calls().iter().filter(|c| *c == call).count()
}

#[test]
fn every_repeat_is_checked_and_stops_when_the_keys_move() {
    let fake = Fake {
        key_moves_to: Some(("enter", "/Applications/Claude.app")),
        ..Fake::default()
    };
    *fake.front.lock().unwrap() = Some("/System/Applications/TextEdit.app".into());
    let (fake, mut ex, _) = setup(fake, ConfirmMode::None, false);
    let (_, seen) = run(
        vec![key("return", 3), decide(vec![], true, "x")],
        &mut ex,
        0,
    );
    assert_eq!(count(&fake, "key enter"), 1, "{:?}", fake.calls());
    assert!(
        seen[1].contains("Blocked") && seen[1].contains("1 of 3"),
        "{}",
        seen[1]
    );
}

#[test]
fn cmd_q_and_cmd_w_go_once_whatever_the_repeat() {
    let fake = Fake::default();
    *fake.front.lock().unwrap() = Some("/System/Applications/Calculator.app".into());
    let (fake, mut ex, _) = setup(fake, ConfirmMode::None, false);
    let (_, seen) = run(
        vec![key("cmd+q", 2), key("cmd+w", 50), decide(vec![], true, "x")],
        &mut ex,
        0,
    );
    assert_eq!(count(&fake, "key command+q"), 1);
    assert_eq!(count(&fake, "key command+w"), 1);
    assert!(seen[1].contains("pressed once"), "{}", seen[1]);
}

/// The user presses the kill switch while the question is up, then answers Allow.
struct StopThenAllow(Arc<AtomicBool>);
impl Confirmer for StopThenAllow {
    fn confirm(&self, _: &str) -> bool {
        self.0.store(true, Ordering::SeqCst);
        true
    }
}

#[test]
fn the_kill_switch_during_a_question_stops_the_run() {
    let fake = Arc::new(Fake::default());
    *fake.front.lock().unwrap() = Some("/System/Applications/Calculator.app".into());
    let stop = Arc::new(AtomicBool::new(false));
    let mut ex = executor_with(&fake, Arc::new(StopThenAllow(stop.clone())), stop);
    let (res, _) = run(vec![key("cmd+q", 1), decide(vec![], true, "x")], &mut ex, 0);
    assert_eq!(res.status, RunStatus::Stopped);
    assert_eq!(count(&fake, "key command+q"), 0);
}

#[test]
fn cmd_q_is_blocked_when_the_host_only_has_the_keys() {
    let fake = Fake::default();
    *fake.front.lock().unwrap() = Some("/System/Applications/Calculator.app".into());
    *fake.active.lock().unwrap() = Some("/Applications/Claude.app".into());
    let (fake, mut ex, _) = setup(fake, ConfirmMode::None, false);
    let (_, seen) = run(vec![key("cmd+q", 1), decide(vec![], true, "x")], &mut ex, 0);
    assert!(seen[1].contains("Blocked"), "{}", seen[1]);
    assert_eq!(count(&fake, "key command+q"), 0);
}

#[test]
fn the_guard_runs_again_when_the_keys_do_not_come_back() {
    let fake = Arc::new(Fake {
        open_does_nothing: true,
        ..Fake::default()
    });
    *fake.front.lock().unwrap() = Some("/System/Applications/Calculator.app".into());
    let stop = Arc::new(AtomicBool::new(false));
    let mut ex = executor_with(&fake, Arc::new(AllowFromTheHost(fake.clone())), stop);
    let (_, seen) = run(vec![key("cmd+q", 1), decide(vec![], true, "x")], &mut ex, 0);
    assert_eq!(count(&fake, "open /System/Applications/Calculator.app"), 1);
    assert!(seen[1].contains("Blocked"), "{}", seen[1]);
    assert_eq!(count(&fake, "key command+q"), 0);
}

#[test]
fn only_an_app_bundle_is_reopened_after_a_question() {
    let fake = Arc::new(Fake::default());
    *fake.front.lock().unwrap() = Some("/opt/tools/bin/viewer".into());
    let stop = Arc::new(AtomicBool::new(false));
    let mut ex = executor_with(&fake, Arc::new(AllowFromTheHost(fake.clone())), stop);
    let (_, seen) = run(vec![key("cmd+q", 1), decide(vec![], true, "x")], &mut ex, 0);
    assert!(
        !fake.calls().iter().any(|c| c.starts_with("open ")),
        "{:?}",
        fake.calls()
    );
    assert!(seen[1].contains("Blocked"), "{}", seen[1]);
}

#[test]
fn the_mydive_app_is_guarded_from_every_interface() {
    // The host here is Claude.app (an MCP client); myDive.app is only another app on screen.
    let fake = Fake::default();
    *fake.front.lock().unwrap() = Some("/Applications/myDive.app".into());
    let (fake, mut ex, _) = setup(fake, ConfirmMode::None, false);
    let (_, seen) = run(
        vec![
            key("return", 1),
            decide(vec![Action::Type { text: "x".into() }], false, ""),
            decide(vec![], true, "x"),
        ],
        &mut ex,
        0,
    );
    assert!(seen[1].contains("Blocked"), "{}", seen[1]);
    assert!(seen[2].contains("Blocked"), "{}", seen[2]);
    assert_eq!(count(&fake, "key enter"), 0);
}

#[test]
fn open_settings_takes_a_known_pane_by_name() {
    let (fake, mut ex, _) = setup(Fake::default(), ConfirmMode::Risky, false);
    let pane = |p: &str| decide(vec![Action::OpenSettings { pane: p.into() }], false, "");
    let (_, seen) = run(
        vec![pane("Displays"), pane("monitor"), decide(vec![], true, "x")],
        &mut ex,
        0,
    );
    // The name is normalized, and System Settings is waited for.
    assert_eq!(count(&fake, "settings displays"), 1, "{:?}", fake.calls());
    assert!(
        seen[1].contains("system settings.app is now frontmost"),
        "{}",
        seen[1]
    );
    // Displays says how to arrange displays: its pictures only pick one.
    assert!(seen[1].contains("click the Arrange… button"), "{}", seen[1]);
    // A pane outside the list fails with the list, so the model can pick again.
    assert!(seen[2].contains("unknown settings pane"), "{}", seen[2]);
    assert!(seen[2].contains("displays, sound"), "{}", seen[2]);
    assert!(!fake.calls().iter().any(|c| c == "settings monitor"));
}

fn guided(
    fake: Fake,
    decisions: Vec<Decision>,
    press_done: bool,
) -> (Arc<Fake>, mydive_core::RunResult, Vec<String>, Vec<Event>) {
    let (fake, mut ex, _) = setup(fake, ConfirmMode::None, true);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut p = Script {
        decisions,
        stock: vec![],
        seen: seen.clone(),
    };
    let next = Arc::new(AtomicBool::new(false));
    let guide = Guide {
        quiet: Duration::from_millis(300),
        // Long: debug frames are slow when every test runs at once.
        max_wait: Duration::from_secs(60),
        ..Guide::new("Italian", next.clone())
    };
    let opts = RunOptions {
        max_steps: 5,
        verify: 0,
        guide: Some(guide),
        ..RunOptions::default()
    };
    let mut events = Vec::new();
    let res = run_task("make a note", &mut p, &mut ex, &opts, &mut |e: Event| {
        if press_done && matches!(e, Event::Guide { .. }) {
            next.store(true, Ordering::SeqCst);
        }
        events.push(e);
    });
    let seen = seen.lock().unwrap().clone();
    (fake, res, seen, events)
}

fn click_at(x: i32, y: i32) -> Action {
    Action::Click {
        button: Button::Left,
        count: 1,
        at: Some(Point::new(x, y)),
        hold: None,
    }
}

#[test]
fn in_guide_mode_nothing_is_run_and_the_user_is_shown_one_action() {
    let (fake, res, seen, events) = guided(
        Fake::default(),
        vec![
            decide(
                vec![
                    click_at(640, 400),
                    Action::Type {
                        text: "hello".into(),
                    },
                ],
                false,
                "Fai clic sul menu File",
            ),
            decide(vec![], true, "Fatto"),
        ],
        true,
    );
    assert_eq!(res.status, RunStatus::Done, "{res:?}");
    // No click, move, key or typing reached the desktop.
    assert!(
        fake.calls().iter().all(|c| !c.starts_with("click")
            && !c.starts_with("move")
            && !c.starts_with("type")
            && !c.starts_with("key")),
        "{:?}",
        fake.calls()
    );
    assert!(
        seen[0].starts_with("start make a note\n\nGuide mode:"),
        "{}",
        seen[0]
    );
    assert!(seen[0].contains("in Italian"));
    assert!(
        seen[1].contains("a0:true:The user pressed Done"),
        "{}",
        seen[1]
    );
    assert!(seen[1].contains("a1:false:not shown"), "{}", seen[1]);
    // The model's (640,400) in a 1280x800 image of a 1600x1000 desktop.
    let shown: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Guide {
                text, at, typed, ..
            } => Some((text.clone(), *at, typed.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        shown,
        vec![(
            "Fai clic sul menu File".to_string(),
            Some([800.0, 500.0]),
            None
        )]
    );
}

#[test]
fn in_guide_mode_a_change_on_screen_moves_on_and_typing_is_shown_as_text() {
    let (_, res, seen, events) = guided(
        Fake {
            changes_at: Some(4),
            ..Fake::default()
        },
        vec![
            decide(
                vec![Action::Type {
                    text: "ciao".into(),
                }],
                false,
                "Scrivi ciao",
            ),
            decide(vec![], true, "Fatto"),
        ],
        false,
    );
    assert_eq!(res.status, RunStatus::Done, "{res:?}");
    assert!(seen[1].contains("a0:true:The user acted"), "{}", seen[1]);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Guide { typed: Some(t), at: None, .. } if t == "ciao"))
    );
}

#[test]
fn in_guide_mode_a_control_by_number_is_shown_where_it_is() {
    let (fake, res, _, events) = guided(
        Fake {
            controls: vec![
                (101, TEXTEDIT, "Continue", (700.0, 600.0)),
                (102, TEXTEDIT, "Name", (300.0, 200.0)),
            ],
            ..Fake::default()
        },
        vec![
            decide(
                vec![Action::Press { element: 101 }],
                false,
                "Premi Continua",
            ),
            decide(
                vec![Action::SetValue {
                    element: 102,
                    text: "Anna".into(),
                }],
                false,
                "Scrivi il nome",
            ),
            decide(vec![Action::Press { element: 999 }], false, "Premi OK"),
            decide(vec![], true, "Fatto"),
        ],
        true,
    );
    assert_eq!(res.status, RunStatus::Done, "{res:?}");
    let shown: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Guide { at, typed, .. } => Some((*at, typed.as_deref())),
            _ => None,
        })
        .collect();
    // In logical points, as the platform gives them; an unknown number has no place.
    assert_eq!(
        shown,
        vec![
            (Some([700.0, 600.0]), None),
            (Some([300.0, 200.0]), Some("Anna")),
            (None, None)
        ]
    );
    // Shown, not pressed or set.
    let calls = fake.calls();
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("press ") || c.starts_with("set ")),
        "{calls:?}"
    );
}

#[test]
fn in_guide_mode_a_zoom_is_done_by_mydive_and_nothing_is_shown() {
    let (_, res, seen, events) = guided(
        Fake::default(),
        vec![
            decide(
                vec![Action::Zoom {
                    region: [0, 0, 100, 100],
                }],
                false,
                "look",
            ),
            decide(vec![], true, "Fatto"),
        ],
        false,
    );
    assert_eq!(res.status, RunStatus::Done, "{res:?}");
    assert!(seen[1].contains("a0:true:image attached"), "{}", seen[1]);
    assert!(!events.iter().any(|e| matches!(e, Event::Guide { .. })));
}

#[test]
fn in_guide_mode_waiting_ends_when_the_user_does_nothing() {
    let (_, mut ex, _) = setup(Fake::default(), ConfirmMode::None, true);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut p = Script {
        stock: vec![],
        decisions: vec![decide(vec![click_at(10, 10)], false, "Clic")],
        seen,
    };
    let guide = Guide {
        quiet: Duration::from_millis(100),
        max_wait: Duration::from_millis(600),
        ..Guide::new("Italian", Arc::new(AtomicBool::new(false)))
    };
    let opts = RunOptions {
        guide: Some(guide),
        verify: 0,
        ..RunOptions::default()
    };
    let res = run_task("t", &mut p, &mut ex, &opts, &mut |_: Event| {});
    assert_eq!(res.status, RunStatus::Error);
    assert!(res.message.contains("nothing changed"), "{}", res.message);
}

#[test]
fn in_guide_mode_words_without_an_action_are_still_shown_and_awaited() {
    let (_, res, seen, events) = guided(
        Fake::default(),
        vec![
            decide(vec![], false, "Apri Note dalla Dock"),
            decide(vec![], true, "Fatto"),
        ],
        true,
    );
    assert_eq!(res.status, RunStatus::Done, "{res:?}");
    assert_eq!(res.steps, 2);
    assert!(
        seen[1].contains("instruction:true:You planned no action"),
        "{}",
        seen[1]
    );
    assert!(events.iter().any(
        |e| matches!(e, Event::Guide { text, at: None, .. } if text == "Apri Note dalla Dock")
    ));
}

fn with_controls(fake: Fake, confirm: ConfirmMode, allow: bool) -> (Arc<Fake>, Executor) {
    let fake = Arc::new(fake);
    let platform: Arc<dyn Platform> = fake.clone();
    let screen = Screen::new(platform.clone(), 1280)
        .unwrap()
        .with_controls(true);
    let opts = ExecutorOptions {
        confirm,
        takeover: TakeoverMode::Batch,
        allow_terminal: false,
        settle: Duration::ZERO,
        ..ExecutorOptions::default()
    };
    let ex = Executor::new(
        platform,
        screen,
        opts,
        Arc::new(Yes(allow)),
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    (fake, ex)
}

const TEXTEDIT: &str = "/System/Applications/TextEdit.app";

#[test]
fn every_screenshot_lists_the_controls_and_the_model_acts_on_them_by_number() {
    let fake = Fake {
        controls: vec![
            (101, TEXTEDIT, "Bold", (800.0, 100.0)),
            (102, TEXTEDIT, "Font size", (400.0, 100.0)),
        ],
        ..Fake::default()
    };
    *fake.front.lock().unwrap() = Some(TEXTEDIT.into());
    let (fake, mut ex) = with_controls(fake, ConfirmMode::None, false);
    let (_, seen) = run(
        vec![
            decide(
                vec![
                    Action::Press { element: 101 },
                    Action::SetValue {
                        element: 102,
                        text: "18".into(),
                    },
                    Action::Menu {
                        path: vec!["Format".into(), "Font".into(), "Bold".into()],
                    },
                ],
                false,
                "",
            ),
            decide(vec![], true, "ok"),
        ],
        &mut ex,
        0,
    );
    // Positions in screenshot pixels: 1600 points wide, 1280 pixels.
    assert!(
        seen[0].contains("e101 button \"Bold\" @ (640,80)"),
        "{}",
        seen[0]
    );
    assert!(seen[0].contains("Menus: File, Edit"), "{}", seen[0]);
    assert!(seen[1].contains("a0:true:pressed e101"), "{}", seen[1]);
    assert!(seen[1].contains("a1:true:set e102"), "{}", seen[1]);
    assert!(
        seen[1].contains("a2:true:chose Format > Font > Bold"),
        "{}",
        seen[1]
    );
    assert!(
        seen[1].contains("controls: Controls of TextEdit"),
        "{}",
        seen[1]
    );
    let calls = fake.calls();
    assert!(calls.contains(&"press e101".to_string()), "{calls:?}");
    assert!(calls.contains(&"set e102 18".to_string()), "{calls:?}");
    assert!(
        calls.contains(&"menu Format > Font > Bold".to_string()),
        "{calls:?}"
    );
}

#[test]
fn a_file_the_file_manager_does_not_name_is_not_clicked() {
    let (fake, mut ex, _) = setup(Fake::default(), ConfirmMode::None, false);
    let clicked = ex.execute(&PlannedAction {
        id: "a".into(),
        action: click_at(724, 400),
    });
    let said = clicked.unwrap();
    assert!(!said.ok && said.text.contains("list view"), "{}", said.text);
    assert!(!fake.calls().iter().any(|c| c.starts_with("click")));
}

#[test]
fn controls_of_the_host_a_terminal_or_a_terminal_launcher_are_blocked() {
    let fake = Fake {
        controls: vec![
            (101, "/Applications/Claude.app", "Allow", (100.0, 100.0)),
            (
                102,
                "/System/Applications/Utilities/Terminal.app",
                "Run",
                (200.0, 100.0),
            ),
            (
                103,
                "/System/Library/CoreServices/Finder.app",
                "pwn.command",
                (900.0, 300.0),
            ),
        ],
        ..Fake::default()
    };
    *fake.front.lock().unwrap() = Some("/Applications/Claude.app".into());
    let (fake, mut ex) = with_controls(fake, ConfirmMode::None, false);
    let (_, seen) = run(
        vec![
            decide(vec![Action::Press { element: 101 }], false, ""),
            decide(
                vec![Action::SetValue {
                    element: 102,
                    text: "echo pwned".into(),
                }],
                false,
                "",
            ),
            decide(vec![Action::Press { element: 103 }], false, ""),
            decide(
                vec![Action::Menu {
                    path: vec!["Edit".into(), "Paste".into()],
                }],
                false,
                "",
            ),
            decide(vec![Action::Press { element: 999 }], false, ""),
            decide(vec![], true, "x"),
        ],
        &mut ex,
        0,
    );
    assert!(
        seen[1].contains("Blocked: e101 belongs to claude.app"),
        "{}",
        seen[1]
    );
    assert!(
        seen[2].contains("Blocked: e102 belongs to terminal.app"),
        "{}",
        seen[2]
    );
    assert!(
        seen[3].contains("Blocked: e103 opens in terminal.app"),
        "{}",
        seen[3]
    );
    assert!(
        seen[4].contains("Blocked: the frontmost app is claude.app"),
        "{}",
        seen[4]
    );
    assert!(
        seen[5].contains("e999 is not in the latest controls list"),
        "{}",
        seen[5]
    );
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| c.starts_with("press") || c.starts_with("set") || c.starts_with("menu")),
        "{:?}",
        fake.calls()
    );
}

#[test]
fn a_menu_item_that_quits_or_deletes_needs_a_yes() {
    for (command, shortcut) in [
        ("terminate:", "cmd+q"),
        ("moveToTrash:", ""),
        ("", "cmd+backspace"),
    ] {
        let fake = Fake {
            menu_command: Some((command, shortcut)),
            ..Fake::default()
        };
        *fake.front.lock().unwrap() = Some(TEXTEDIT.into());
        let (fake, mut ex) = with_controls(fake, ConfirmMode::Risky, false);
        let (res, _) = run(
            vec![decide(
                vec![Action::Menu {
                    path: vec!["TextEdit".into(), "Quit TextEdit".into()],
                }],
                false,
                "",
            )],
            &mut ex,
            0,
        );
        assert_eq!(res.status, RunStatus::Denied, "{command} {shortcut}");
        assert!(!fake.calls().iter().any(|c| c.starts_with("menu")));
    }
    // An ordinary item runs without asking.
    let fake = Fake {
        menu_command: Some(("saveDocument:", "cmd+s")),
        ..Fake::default()
    };
    *fake.front.lock().unwrap() = Some(TEXTEDIT.into());
    let (fake, mut ex) = with_controls(fake, ConfirmMode::Risky, false);
    let _ = run(
        vec![
            decide(
                vec![Action::Menu {
                    path: vec!["File".into(), "Save".into()],
                }],
                false,
                "",
            ),
            decide(vec![], true, "ok"),
        ],
        &mut ex,
        0,
    );
    assert!(fake.calls().contains(&"menu File > Save".to_string()));
}

fn textedit_button(label: &'static str) -> UiTarget {
    UiTarget {
        app: Some(TEXTEDIT.into()),
        center: None,
        role: "button".into(),
        label: label.into(),
        question: None,
    }
}

/// Answers yes or no, keeps what it was asked, and can close the menu under the question.
struct Asked {
    allow: bool,
    what: Mutex<Vec<String>>,
    closes_menu_of: Mutex<Option<Arc<Fake>>>,
}

impl Confirmer for Asked {
    fn confirm(&self, what: &str) -> bool {
        self.what.lock().unwrap().push(what.into());
        if let Some(fake) = self.closes_menu_of.lock().unwrap().take() {
            *fake.button.lock().unwrap() = None;
        }
        self.allow
    }
}

fn asking(fake: Fake, confirm: ConfirmMode, allow: bool) -> (Arc<Fake>, Executor, Arc<Asked>) {
    *fake.front.lock().unwrap() = Some(TEXTEDIT.into());
    let asked = Arc::new(Asked {
        allow,
        what: Mutex::new(Vec::new()),
        closes_menu_of: Mutex::new(None),
    });
    let (fake, ex, _) = setup_with(fake, confirm, asked.clone());
    (fake, ex, asked)
}

fn act(ex: &mut Executor, action: Action) -> Result<ActionResult, Abort> {
    ex.execute(&PlannedAction {
        id: "a".into(),
        action,
    })
}

fn left_click() -> Action {
    Action::Click {
        button: Button::Left,
        count: 1,
        at: Some(Point::new(100, 100)),
        hold: None,
    }
}

fn ret(repeat: u32) -> Action {
    Action::Key {
        combo: "return".into(),
        repeat,
    }
}

#[test]
fn a_button_that_deletes_sends_or_pays_needs_a_yes_however_it_is_pressed() {
    let fake = || Fake {
        controls: vec![(101, TEXTEDIT, "Elimina", (800.0, 100.0))],
        button: Mutex::new(Some("Send")),
        default_button: Mutex::new(Some("Buy now")),
        ..Fake::default()
    };
    let cases = [
        (
            Action::Press { element: 101 },
            "press \"Elimina\" in TextEdit",
        ),
        (left_click(), "click \"Send\" in TextEdit"),
        (ret(1), "key return, which presses \"Buy now\" in TextEdit"),
        (
            Action::Type { text: "x\n".into() },
            "type \"x\\n\", which presses \"Buy now\" in TextEdit",
        ),
    ];
    for (action, question) in cases {
        let (f, mut ex, asked) = asking(fake(), ConfirmMode::Risky, false);
        let res = act(&mut ex, action.clone());
        assert!(matches!(res, Err(Abort::Denied(_))), "{question}");
        assert_eq!(*asked.what.lock().unwrap(), [question]);
        assert_eq!(f.calls(), Vec::<String>::new(), "{question}");
        // Allowed: it runs, asked once.
        let (f, mut ex, asked) = asking(fake(), ConfirmMode::Risky, true);
        let res = act(&mut ex, action.clone()).unwrap();
        assert!(res.ok, "{question}: {}", res.text);
        assert_eq!(asked.what.lock().unwrap().len(), 1);
        assert!(!f.calls().is_empty());
        // No questions at all in a disposable VM.
        let (_, mut ex, asked) = asking(fake(), ConfirmMode::None, false);
        assert!(act(&mut ex, action).unwrap().ok);
        assert!(asked.what.lock().unwrap().is_empty());
    }
}

#[test]
fn ordinary_buttons_and_the_calculator_are_not_asked_about() {
    let fake = Fake {
        controls: vec![
            (101, TEXTEDIT, "Save", (800.0, 100.0)),
            (
                102,
                "/System/Applications/Calculator.app",
                "Delete",
                (1.0, 1.0),
            ),
        ],
        button: Mutex::new(Some("Send to Back")),
        ..Fake::default()
    };
    let (_, mut ex, asked) = asking(fake, ConfirmMode::Risky, false);
    for a in [
        Action::Press { element: 101 },
        Action::Press { element: 102 },
        left_click(),
        ret(1),
    ] {
        assert!(act(&mut ex, a).unwrap().ok);
    }
    assert!(asked.what.lock().unwrap().is_empty());
}

#[test]
fn a_menu_item_that_closed_under_the_question_is_not_clicked_blind_nor_asked_twice() {
    let fake = Fake {
        button: Mutex::new(Some("Move to Trash")),
        ..Fake::default()
    };
    let (fake, mut ex, asked) = asking(fake, ConfirmMode::Risky, true);
    *asked.closes_menu_of.lock().unwrap() = Some(fake.clone());
    let res = act(&mut ex, left_click()).unwrap();
    assert!(
        !res.ok && res.text.contains("no longer there"),
        "{}",
        res.text
    );
    assert!(!fake.calls().iter().any(|c| c.starts_with("click")));
    // The model opens the menu again: the yes still holds, once.
    *fake.button.lock().unwrap() = Some("Move to Trash");
    assert!(act(&mut ex, left_click()).unwrap().ok);
    assert_eq!(asked.what.lock().unwrap().len(), 1);
    assert!(act(&mut ex, left_click()).unwrap().ok);
    assert_eq!(asked.what.lock().unwrap().len(), 2);
}

#[test]
fn a_return_does_not_press_the_risky_button_of_a_dialog_the_one_before_opened() {
    for action in [
        ret(3),
        Action::Type {
            text: "\n\nx".into(),
        },
    ] {
        let fake = Fake {
            return_opens: Some("Delete"),
            ..Fake::default()
        };
        let (fake, mut ex, asked) = asking(fake, ConfirmMode::Risky, true);
        let res = act(&mut ex, action).unwrap();
        assert!(!res.ok && res.text.contains("Delete"), "{}", res.text);
        assert_eq!(fake.calls().len(), 1, "{:?}", fake.calls());
        assert!(asked.what.lock().unwrap().is_empty());
    }
}

#[test]
fn a_menu_item_named_send_needs_a_yes_without_a_known_command() {
    let (fake, mut ex, asked) = asking(Fake::default(), ConfirmMode::Risky, false);
    let menu = |title: &str| Action::Menu {
        path: vec!["Message".into(), title.into()],
    };
    assert!(matches!(act(&mut ex, menu("Send")), Err(Abort::Denied(_))));
    assert_eq!(asked.what.lock().unwrap().len(), 1);
    assert!(act(&mut ex, menu("Send to Back")).unwrap().ok);
    assert!(!fake.calls().contains(&"menu Message > Send".to_string()));
}

/// The results of scrolling a list of 9 lines, 3 at a time, from line `at`.
fn scroll_results(at: i32, bar: bool, ways: &[Direction]) -> Vec<String> {
    let fake = Fake {
        list: Mutex::new(Some((at, 9))),
        list_bar: bar,
        ..Fake::default()
    };
    let (_fake, mut ex, _) = asking(fake, ConfirmMode::None, true);
    ways.iter()
        .map(|d| {
            let action = Action::Scroll {
                at: Some(Point::new(200, 300)),
                direction: *d,
                amount: 1,
            };
            act(&mut ex, action).unwrap().text
        })
        .collect()
}

#[test]
fn a_scroll_tells_the_model_whether_the_list_goes_on() {
    use Direction::{Down, Up};
    let r = scroll_results(3, true, &[Down, Down, Down, Up]);
    assert!(r[0].contains("now at 67%"), "{r:?}");
    assert!(
        r[1].contains("to the end") && r[1].contains("more above"),
        "{r:?}"
    );
    assert!(r[2].contains("already at the end"), "{r:?}");
    assert!(r[3].contains("now at 67%"), "{r:?}");
    // No scroll bar to read (web pages, Electron apps): the pixels alone.
    let r = scroll_results(6, false, &[Down, Down]);
    assert!(r[0].contains("there may be more"), "{r:?}");
    assert!(r[1].contains("nothing moved under the pointer"), "{r:?}");
}

#[test]
fn windows_on_another_desktop_come_with_the_screenshot_even_without_controls() {
    let shot = |controls| {
        let fake = Fake {
            elsewhere: vec![OtherWindow {
                app: "TextEdit".into(),
                title: "preventivo.txt".into(),
                place: Elsewhere::OtherDesktop,
            }],
            controls,
            ..Fake::default()
        };
        let screen = Screen::new(Arc::new(fake), 1280)
            .unwrap()
            .with_controls(true);
        screen.capture().unwrap().controls.unwrap()
    };
    let with = shot(vec![(
        101,
        "/Applications/TextEdit.app",
        "Bold",
        (10.0, 10.0),
    )]);
    assert!(with.contains("e101 button \"Bold\""), "{with}");
    assert!(
        with.contains("\"preventivo.txt\", on another desktop"),
        "{with}"
    );
    assert!(shot(vec![]).contains("preventivo.txt"));
}

#[test]
fn a_click_waits_when_its_target_moved_while_the_model_was_thinking() {
    let click = |x, y| Action::Click {
        button: Button::Left,
        count: 1,
        at: Some(Point { x, y }),
        hold: None,
    };
    let clicks = |f: &Fake| f.calls().iter().filter(|c| c.starts_with("click")).count();
    let setup = |changes_at| {
        let fake = Arc::new(Fake {
            front: Mutex::new(Some("/Applications/Safari.app".into())),
            changes_at,
            ..Fake::default()
        });
        let screen = Screen::new(fake.clone(), 1280).unwrap();
        let opts = ExecutorOptions {
            settle: Duration::ZERO,
            ..ExecutorOptions::default()
        };
        let stop = Arc::new(AtomicBool::new(false));
        let ex = Executor::new(fake.clone(), screen, opts, Arc::new(Yes(true)), stop).unwrap();
        (fake, ex)
    };
    let run = |ex: &mut Executor, a: Action| {
        ex.execute(&PlannedAction {
            id: "a".into(),
            action: a,
        })
        .unwrap()
    };

    // An advert fills the top left corner after the screenshot.
    let (fake, mut ex) = setup(Some(2));
    ex.screen.capture().unwrap();
    let r = run(&mut ex, click(80, 80));
    assert!(!r.ok && r.text.starts_with("Not clicked"), "{}", r.text);
    assert_eq!(clicks(&fake), 0);
    // The next one goes through, screenshot or not: something that always moves must not block.
    assert!(run(&mut ex, click(80, 80)).ok);
    assert_eq!(clicks(&fake), 1);

    // Elsewhere on the same screen nothing moved.
    let (fake, mut ex) = setup(Some(2));
    ex.screen.capture().unwrap();
    assert!(run(&mut ex, click(600, 400)).ok);
    assert_eq!(clicks(&fake), 1);

    // After an action of its own the screen is meant to change.
    let (fake, mut ex) = setup(Some(2));
    ex.screen.capture().unwrap();
    run(
        &mut ex,
        Action::Key {
            combo: "escape".into(),
            repeat: 1,
        },
    );
    assert!(run(&mut ex, click(80, 80)).ok);
    assert_eq!(clicks(&fake), 1);
}

/// A system unlike the Mac, to check that the rules follow its data and not the Mac's.
static PC: Os = Os {
    name: "PC",
    keys: Shortcuts {
        main: "ctrl",
        risky: &[&["option", "f4"]],
        opens_window: &[],
        closes: &[&["ctrl", "w"], &["option", "f4"]],
        switch_app: ["option", "tab"],
        switches_desktop: |_| false,
    },
    apps: Apps {
        extension: ".exe",
        terminals: &["cmd.exe"],
        mydive: "mydive.exe",
        calculator: "calc.exe",
        letter_commands: &[],
        scripts: &[],
    },
    settings: Settings {
        app: "Settings",
        panes: &["display"],
        note: |_| None,
    },
    ..mydive_macos::MACOS
};

#[test]
fn on_another_system_the_rules_follow_its_own_shortcuts_and_apps() {
    let on = |front: &str| {
        let fake = Fake {
            os: Some(&PC),
            ..Fake::default()
        };
        let set = asking(fake, ConfirmMode::Risky, false);
        *set.0.front.lock().unwrap() = Some(front.into());
        set
    };
    let press = |combo: &str, repeat| Action::Key {
        combo: combo.into(),
        repeat,
    };
    // Its own closing shortcut goes once, the Mac's is a key like any other.
    let (fake, mut ex, _) = on("/apps/notepad.exe");
    let once = act(&mut ex, press("ctrl+w", 3)).unwrap();
    assert!(once.text.contains("pressed once, not 3 times"), "{once:?}");
    act(&mut ex, press("cmd+w", 3)).unwrap();
    assert_eq!(count(&fake, "key ctrl+w"), 1);
    assert_eq!(count(&fake, "key command+w"), 3);
    // Quitting asks; cmd+q means nothing there.
    let (fake, mut ex, asked) = on("/apps/notepad.exe");
    act(&mut ex, press("cmd+q", 1)).unwrap();
    assert!(asked.what.lock().unwrap().is_empty());
    assert!(matches!(
        act(&mut ex, press("alt+f4", 1)),
        Err(Abort::Denied(_))
    ));
    assert_eq!(count(&fake, "key option+f4"), 0);
    // Its terminals are kept out by name, by path and by what is in front.
    let open = |app: &str| Action::OpenApp { app: app.into() };
    for app in ["/system/CMD.exe", "cmd.exe"] {
        let r = act(&mut ex, open(app)).unwrap();
        assert!(r.text.starts_with("Blocked"), "{r:?}");
    }
    let r = act(&mut ex, open("/docs/notes.txt")).unwrap();
    assert!(r.text.contains("the path of an .exe"), "{r:?}");
    for (front, combo, passes) in [
        ("/system/cmd.exe", "a", false),
        ("/system/cmd.exe", "ctrl+v", false),
        ("/system/cmd.exe", "ctrl+m", false),
        ("/system/cmd.exe", "alt+tab", true),
        ("/apps/mydive.exe", "ctrl+w", false),
        ("/apps/mydive.exe", "tab", false),
        ("/apps/mydive.exe", "alt+tab", true),
        ("/apps/notepad.exe", "ctrl+v", true),
    ] {
        let (_, mut ex, _) = on(front);
        let r = act(&mut ex, press(combo, 1)).unwrap();
        assert_eq!(r.ok, passes, "{combo} in {front}: {r:?}");
    }
}

#[test]
fn a_yes_to_a_deleting_question_needs_a_yes_by_key_and_by_letter() {
    let yes = UiTarget {
        question: Some("Delete File. Permanently delete a.txt?".into()),
        ..textedit_button("Yes")
    };
    for (key, action) in [
        ("space", key_action("space")),
        ("y", key_action("y")),
        ("y", Action::Type { text: "yes".into() }),
        ("space", Action::Type { text: "a b".into() }),
    ] {
        let fake = Fake {
            key_button: Some((key, yes.clone())),
            ..Fake::default()
        };
        let (f, mut ex, asked) = asking(fake, ConfirmMode::Risky, false);
        assert!(matches!(act(&mut ex, action), Err(Abort::Denied(_))));
        let what = asked.what.lock().unwrap().join("");
        assert!(what.contains("\"Yes\" to \"Delete File."), "{what}");
        assert_eq!(f.calls(), Vec::<String>::new());
    }
}

fn key_action(combo: &str) -> Action {
    Action::Key {
        combo: combo.into(),
        repeat: 1,
    }
}

#[test]
fn return_does_not_run_a_command_from_an_address_bar() {
    let fake = || Fake {
        runs: Some("cmd /c calc"),
        ..Fake::default()
    };
    let (f, mut ex, _) = asking(fake(), ConfirmMode::None, true);
    let r = act(&mut ex, key_action("return")).unwrap();
    assert!(r.text.starts_with("Blocked"), "{r:?}");
    assert_eq!(f.calls(), Vec::<String>::new());
    // The text goes in, the Return after it does not.
    let text = "cmd /c calc\n".into();
    let r = act(&mut ex, Action::Type { text }).unwrap();
    assert!(!r.ok && r.text.contains("Blocked"), "{r:?}");
    assert!(
        !f.calls().iter().any(|c| c.contains('\n')),
        "{:?}",
        f.calls()
    );
}

#[test]
fn a_hidden_extension_is_not_typed_twice() {
    let fake = |hidden| Fake {
        hidden_extension: hidden,
        ..Fake::default()
    };
    let typed = |hidden, text: &str| {
        let (f, mut ex, _) = asking(fake(hidden), ConfirmMode::None, true);
        let r = act(&mut ex, Action::Type { text: text.into() }).unwrap();
        assert!(r.ok, "{r:?}");
        (f.calls(), r.text)
    };
    let (calls, says) = typed(Some("txt"), "new-name.TXT\n");
    assert_eq!(calls, ["type new-name", "type \n"]);
    assert!(says.contains("hidden"), "{says}");
    // Another extension is a part of the name, and so is one that nothing hides.
    for (hidden, text) in [
        (Some("txt"), "new.md"),
        (Some("txt"), ".txt"),
        (None, "new.txt"),
    ] {
        assert_eq!(typed(hidden, text).0, [format!("type {text}")]);
    }
}

#[test]
fn a_name_meant_for_another_file_is_not_typed() {
    let fake = || Fake {
        renaming: Some((
            "Ghiaccio - Lume (Soul Remix).mp3",
            &["Iride - Cover Mix (Sette Moli).mp3", "Lume - Fiordo.mp3"],
        )),
        controls: vec![(101, TEXTEDIT, "Name", (300.0, 200.0))],
        ..Fake::default()
    };
    let iride = "Iride - Mix (Sette Moli).mp3";
    let (f, mut ex, _) = asking(fake(), ConfirmMode::None, true);
    let mut typed = |text: &str| act(&mut ex, Action::Type { text: text.into() }).unwrap();
    let r = typed(iride);
    assert!(!r.ok && r.text.contains("Ghiaccio") && r.text.contains("Iride - Cover Mix"));
    assert!(f.calls().is_empty());
    assert!(typed("Ghiaccio - Soul Remix (Lume).mp3").ok);
    // Another name came between, so it is doubted again; typed twice in a row, it is meant.
    assert!(!typed(iride).ok);
    assert!(typed(iride).ok);
    assert_eq!(f.calls().len(), 2);

    // Written into the field as a value, it is the same name.
    let front = fake();
    *front.front.lock().unwrap() = Some(TEXTEDIT.into());
    let (f, mut ex) = with_controls(front, ConfirmMode::None, false);
    ex.screen.capture().unwrap();
    let set = Action::SetValue {
        element: 101,
        text: iride.into(),
    };
    let r = act(&mut ex, set).unwrap();
    assert!(r.text.contains("Not typed"), "{}", r.text);
    assert!(f.calls().iter().all(|c| !c.contains("Iride")));
}

/// The front app and what has its keys, one answer per text typed so far.
fn typing_in(app: &str, typing: &[TypingTarget]) -> (Arc<Fake>, Executor) {
    let fake = Fake {
        typing: typing.to_vec(),
        ..Fake::default()
    };
    let (f, ex, _) = asking(fake, ConfirmMode::Risky, true);
    *f.front.lock().unwrap() = Some(app.into());
    (f, ex)
}

#[test]
fn no_text_where_letters_are_commands() {
    use TypingTarget::*;
    const LOGIC: &str = "/Applications/Logic Pro.app";
    let write =
        |ex: &mut Executor, text: &str| act(ex, Action::Type { text: text.into() }).unwrap();
    // No field open, or the app does not say: nothing is typed, however often it is sent.
    for target in [Other, Unknown] {
        let (f, mut ex) = typing_in(LOGIC, &[target]);
        for text in ["Bass", "Bass", "1"] {
            let r = write(&mut ex, text);
            assert!(!r.ok && r.text.contains("commands"), "{r:?}");
        }
        assert!(f.calls().is_empty(), "{:?}", f.calls());
    }
    // A Return closes the field: the names after it would be commands.
    let (f, mut ex) = typing_in(LOGIC, &[Text, Text, Unknown]);
    let r = write(&mut ex, "Bass\nPiano\n");
    assert!(!r.ok && r.text.contains("after 5 of 11"), "{r:?}");
    assert_eq!(f.calls(), ["type Bass", "type \n"]);
    // Return alone is a key like any other.
    assert!(write(&mut ex, "\n").ok);
}

#[test]
fn text_outside_a_field_is_held_back_once() {
    use TypingTarget::*;
    let write =
        |ex: &mut Executor, text: &str| act(ex, Action::Type { text: text.into() }).unwrap();
    let (f, mut ex) = typing_in("/System/Applications/Photos.app", &[Other]);
    let r = write(&mut ex, "beach");
    assert!(!r.ok && r.text.contains("same action again"), "{r:?}");
    // A click in between: it may have missed the field again.
    let click = Action::Click {
        at: Some(Point { x: 10, y: 10 }),
        button: Button::Left,
        count: 1,
        hold: None,
    };
    act(&mut ex, click).unwrap();
    assert!(!write(&mut ex, "beach").ok);
    assert!(write(&mut ex, "beach").ok);
    assert_eq!(
        f.calls().iter().filter(|c| c.starts_with("type")).count(),
        1
    );
    // Calculator has no field, and digits are no commands; Blender does not say.
    let (_, mut ex) = typing_in("/System/Applications/Calculator.app", &[Other]);
    assert!(write(&mut ex, "12*12=").ok);
    let (_, mut ex) = typing_in(BLENDER, &[Unknown]);
    assert!(write(&mut ex, "Cube").ok);
}

const BLENDER: &str = "/Applications/Blender 5.3.app";
const SCRIPT: &str = "import bpy\nfor x in range(3):\n    bpy.ops.mesh.primitive_cube_add()";

fn in_blender(confirm: ConfirmMode, allow: bool) -> (Arc<Fake>, Executor, Arc<Asked>) {
    let (f, ex, asked) = asking(Fake::default(), confirm, allow);
    *f.front.lock().unwrap() = Some(BLENDER.into());
    *f.active.lock().unwrap() = Some(BLENDER.into());
    (f, ex, asked)
}

fn typing(text: &str) -> Action {
    Action::Type { text: text.into() }
}

fn pressing(combo: &str) -> Action {
    Action::Key {
        combo: combo.into(),
        repeat: 1,
    }
}

#[test]
fn a_no_to_scripts_ends_the_run_in_words_the_app_translates() {
    let (_, mut ex, _) = in_blender(ConfirmMode::Risky, false);
    let (res, _) = run(vec![decide(vec![typing(SCRIPT)], false, "")], &mut ex, 0);
    assert_eq!(res.status, RunStatus::Denied);
    let notice = res.notice.unwrap();
    assert_eq!(notice.code, Some("denied_scripts"));
    assert_eq!(notice.args["app"], "Blender");
    assert_eq!(res.message, "the user did not allow scripts in Blender");
}

#[test]
fn scripts_are_asked_about_once_per_task() {
    let (f, mut ex, asked) = in_blender(ConfirmMode::Risky, true);
    // Work by hand asks nothing.
    for a in [pressing("g"), pressing("y"), typing("-0.3\n"), left_click()] {
        assert!(act(&mut ex, a).unwrap().ok);
    }
    assert!(asked.what.lock().unwrap().is_empty());
    for a in [
        typing(SCRIPT),
        pressing("option+p"),
        typing(SCRIPT),
        pressing("option+p"),
    ] {
        assert!(act(&mut ex, a).unwrap().ok);
    }
    {
        let what = asked.what.lock().unwrap();
        assert_eq!(what.len(), 1, "{what:?}");
        assert!(what[0].contains("scripts in Blender"));
    }
    // In one go, never key by key.
    let calls = f.calls.lock().unwrap().join("|");
    assert_eq!(calls.matches("paste import bpy").count(), 2, "{calls}");
    assert!(!calls.contains("type import"), "{calls}");
    // The next task asks again.
    ex.new_task();
    act(&mut ex, typing(SCRIPT)).unwrap();
    assert_eq!(asked.what.lock().unwrap().len(), 2);
}

#[test]
fn every_way_of_putting_code_in_asks_and_a_no_does_nothing() {
    for a in [
        typing(SCRIPT),
        typing("import os"),
        typing("os.remove('a')"),
        pressing("option+p"),
        pressing("shift+9"),
        pressing("cmd+v"),
        pressing("ctrl+v"),
        // Blender's own Paste, in its menus.
        left_click(),
    ] {
        let (f, mut ex, asked) = in_blender(ConfirmMode::Risky, false);
        *f.clipboard.lock().unwrap() = (Some("import os"), 7);
        let r = act(&mut ex, a.clone());
        assert_eq!(r.unwrap_err(), Abort::DeniedScripts("Blender"), "{a:?}");
        assert_eq!(asked.what.lock().unwrap().len(), 1, "{a:?}");
        let calls = f.calls.lock().unwrap().join("|");
        assert!(
            !["paste", "type", "key", "click"]
                .iter()
                .any(|c| calls.contains(c)),
            "{calls}"
        );
    }
}

#[test]
fn code_elsewhere_and_the_users_own_clipboard_ask_nothing() {
    // In TextEdit it is text, typed as always.
    let (f, mut ex, asked) = asking(Fake::default(), ConfirmMode::Risky, false);
    assert!(act(&mut ex, typing(SCRIPT)).unwrap().ok);
    assert!(!f.calls.lock().unwrap().join("|").contains("paste"));
    // Code the user copied before the task: clicking in Blender does not paste it.
    let fake = Fake {
        clipboard: Mutex::new((Some("import os"), 7)),
        ..Fake::default()
    };
    let (f, mut ex, asked2) = asking(fake, ConfirmMode::Risky, false);
    *f.front.lock().unwrap() = Some(BLENDER.into());
    *f.active.lock().unwrap() = Some(BLENDER.into());
    assert!(act(&mut ex, left_click()).unwrap().ok);
    assert!(asked.what.lock().unwrap().is_empty() && asked2.what.lock().unwrap().is_empty());
}

#[test]
fn a_middle_click_pastes_what_is_selected() {
    let click = |button| Action::Click {
        button,
        count: 1,
        at: Some(Point::new(100, 100)),
        hold: None,
    };
    for (selected, button, asks) in [
        (Some("import os"), Button::Middle, true),
        (Some("import os"), Button::Left, false),
        (Some("Orange cat"), Button::Middle, false),
        (None, Button::Middle, false),
    ] {
        let fake = Fake {
            selected,
            ..Fake::default()
        };
        let (f, mut ex, asked) = asking(fake, ConfirmMode::Risky, false);
        *f.front.lock().unwrap() = Some(BLENDER.into());
        *f.active.lock().unwrap() = Some(BLENDER.into());
        let done = act(&mut ex, click(button)).is_ok();
        assert_eq!(done, !asks, "{selected:?} {button:?}");
        assert_eq!(asked.what.lock().unwrap().len(), usize::from(asks));
    }
}

#[test]
fn the_model_reads_once_how_to_work_in_blender() {
    let (f, mut ex, _) = in_blender(ConfirmMode::Risky, true);
    let note = "Blender runs Python scripts";
    assert!(act(&mut ex, pressing("g")).unwrap().text.contains(note));
    assert!(!act(&mut ex, pressing("y")).unwrap().text.contains(note));
    // It starts over from its notes: told again.
    ex.forgotten();
    assert!(act(&mut ex, pressing("g")).unwrap().text.contains(note));
    *f.front.lock().unwrap() = Some(TEXTEDIT.into());
    *f.active.lock().unwrap() = Some(TEXTEDIT.into());
    ex.forgotten();
    assert!(!act(&mut ex, pressing("g")).unwrap().text.contains(note));
}

#[test]
fn a_script_can_be_longer_than_other_text() {
    let long = format!("import bpy\n{}", "x = 1\n".repeat(1500));
    let (_, mut ex, _) = in_blender(ConfirmMode::Risky, true);
    assert!(act(&mut ex, typing(&long)).unwrap().ok);
    let too_long = "x = 1\n".repeat(4000);
    assert!(!act(&mut ex, typing(&too_long)).unwrap().ok);
    let (_, mut ex, _) = asking(Fake::default(), ConfirmMode::Risky, true);
    assert!(!act(&mut ex, typing(&long)).unwrap().ok);
}

#[test]
fn code_written_elsewhere_counts_in_blender() {
    // Saved from TextEdit, opened in Blender: nothing tells the click that runs it.
    let (f, mut ex, asked) = asking(Fake::default(), ConfirmMode::Risky, false);
    act(&mut ex, typing(SCRIPT)).unwrap();
    let to_blender = || {
        *f.front.lock().unwrap() = Some(BLENDER.into());
        *f.active.lock().unwrap() = Some(BLENDER.into());
    };
    to_blender();
    assert!(asked.what.lock().unwrap().is_empty());
    let drag = Action::Drag {
        from: Point::new(100, 100),
        to: Point::new(100, 200),
    };
    for a in [left_click(), drag, pressing("return"), typing("a.py\n")] {
        assert!(act(&mut ex, a.clone()).is_err(), "{a:?}");
    }
}

#[test]
fn code_in_bits_and_by_name_is_asked_about() {
    for (first, then) in [
        (typing("imp"), typing("ort os")),
        (pressing("o"), pressing("s")),
        (typing("for exit"), typing(".a in exec,:pass")),
        (pressing("g"), pressing("f3")),
    ] {
        let (_, mut ex, asked) = in_blender(ConfirmMode::Risky, false);
        let _ = act(&mut ex, first);
        assert!(act(&mut ex, then.clone()).is_err(), "{then:?}");
        assert!(!asked.what.lock().unwrap().is_empty());
    }
    // Numbers one after the other are not lines of code.
    let (_, mut ex, asked) = in_blender(ConfirmMode::Risky, false);
    for a in [
        pressing("s"),
        typing("0.5\n"),
        pressing("g"),
        typing("-1\n"),
        typing("gatto.blend\n"),
    ] {
        assert!(act(&mut ex, a).unwrap().ok);
    }
    assert!(asked.what.lock().unwrap().is_empty());
}

#[test]
fn blender_coming_to_the_front_stops_code_being_typed() {
    let fake = Fake {
        key_moves_to: Some(("type a", BLENDER)),
        ..Fake::default()
    };
    let (f, mut ex, _) = asking(fake, ConfirmMode::Risky, false);
    let r = act(&mut ex, typing("a\nimport os\n")).unwrap();
    assert!(
        !r.ok && r.text.contains("Blender came to the front"),
        "{}",
        r.text
    );
    assert!(!f.calls.lock().unwrap().join("|").contains("import"));
}

#[test]
fn a_clients_yes_says_when_it_ends_and_what_it_wrote_still_counts() {
    let (f, ex, asked) = in_blender(ConfirmMode::Risky, true);
    let mut ex = ex.for_client();
    act(&mut ex, typing(SCRIPT)).unwrap();
    assert!(asked.what.lock().unwrap()[0].contains("until it does nothing for 10 minutes"));
    // The next task: what the last one wrote is still there to run.
    ex.new_task();
    act(&mut ex, left_click()).unwrap();
    assert_eq!(asked.what.lock().unwrap().len(), 2);
    // So does a task handed to myDive's own agent.
    let (_, other, asked) = in_blender(ConfirmMode::Risky, true);
    let mut other = other.after(&ex);
    act(&mut other, left_click()).unwrap();
    assert_eq!(asked.what.lock().unwrap().len(), 1);
    drop(f);
}

/// Picks what it is told to, and keeps what it was asked. Says yes to no action.
struct Picks(Choice, Mutex<Vec<String>>);
impl Confirmer for Picks {
    fn confirm(&self, what: &str) -> bool {
        self.1.lock().unwrap().push(format!("confirm {what}"));
        false
    }
    fn choose(&self, question: &str, options: &[String]) -> Choice {
        let asked = format!("{question} [{}]", options.join("|"));
        self.1.lock().unwrap().push(asked);
        self.0.clone()
    }
}

fn offer(question: &str, options: &[&str]) -> Decision {
    Decision {
        options: options.iter().map(|o| o.to_string()).collect(),
        ..decide(vec![], true, question)
    }
}

fn choosing(
    decisions: Vec<Decision>,
    picks: Choice,
    opts: RunOptions,
) -> (mydive_core::RunResult, Vec<String>, Vec<String>, Arc<Fake>) {
    let confirmer = Arc::new(Picks(picks, Mutex::new(vec![])));
    let (fake, mut ex, _) = setup_with(Fake::default(), ConfirmMode::Risky, confirmer.clone());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let p = Script {
        decisions,
        stock: vec![],
        seen: seen.clone(),
    };
    let (res, seen) = run_opts(p, &mut ex, opts, seen);
    let asked = confirmer.1.lock().unwrap().clone();
    (res, seen, asked, fake)
}

fn with_choices() -> RunOptions {
    RunOptions {
        max_steps: 10,
        verify: 1,
        choices: true,
        ..RunOptions::default()
    }
}

#[test]
fn a_choice_goes_back_to_the_model_and_the_run_goes_on() {
    for (picks, words) in [
        (Choice::Option(1), "Names only"),
        (Choice::Words("  only the title ".into()), "only the title"),
    ] {
        let (res, seen, asked, _) = choosing(
            vec![
                offer("How?", &["With Music", "Names only"]),
                wait("on it"),
                decide(vec![], true, "done that way"),
                decide(vec![], true, "checked"),
            ],
            picks,
            with_choices(),
        );
        assert_eq!(res.status, RunStatus::Done);
        assert_eq!(asked, ["How? [With Music|Names only]"]);
        // Asked before any check, and the check knows what was chosen.
        assert_eq!(seen[0], "offers");
        assert!(seen[1].contains("becomes a button"), "{}", seen[1]);
        assert_eq!(seen[2], format!("chosen {words}"));
        assert_eq!(seen[4], "verify with the choice");
    }
}

#[test]
fn nothing_picked_ends_the_run_as_not_chosen() {
    for picks in [
        Choice::Nothing,
        Choice::Option(7),
        Choice::Words("  ".into()),
    ] {
        let (res, seen, _, _) = choosing(
            vec![offer("How?", &["A way", "B way"])],
            picks,
            with_choices(),
        );
        assert_eq!(res.status, RunStatus::NotChosen);
        assert_eq!(res.message, "How?\n- A way\n- B way");
        assert_eq!(seen.len(), 2, "{seen:?}");
    }
}

#[test]
fn a_choice_allows_nothing() {
    // "Quit the app" is picked; the shortcut that quits still asks, and the no stands.
    let (res, _, asked, fake) = choosing(
        vec![offer("How?", &["Quit the app", "Keep it"]), key("cmd+q", 1)],
        Choice::Option(0),
        with_choices(),
    );
    assert_eq!(res.status, RunStatus::Denied);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[1].contains("cmd+q"), "{asked:?}");
    let calls = fake.calls();
    assert!(!calls.iter().any(|l| l.contains("key")), "{calls:?}");
}

#[test]
fn one_question_a_run_and_only_when_on() {
    // A second question is the last word of the run.
    let twice = vec![
        offer("How?", &["A way", "B way"]),
        offer("And now?", &["C way", "D way"]),
        decide(vec![], true, "checked"),
    ];
    let (res, _, asked, _) = choosing(twice, Choice::Option(0), with_choices());
    assert_eq!((res.status, asked.len()), (RunStatus::Done, 1));

    // Off, and with one way only: a done like any other.
    let (res, seen, asked, _) = choosing(
        vec![offer("Done.", &["Only way"]), decide(vec![], true, "ok")],
        Choice::Option(0),
        with_choices(),
    );
    assert_eq!((res.status, asked.len()), (RunStatus::Done, 0));
    assert_eq!(seen[2], "verify");
    let off = RunOptions {
        choices: false,
        ..with_choices()
    };
    let asks = || {
        vec![
            offer("Which one?", &["A way", "B way"]),
            decide(vec![], true, "ok"),
        ]
    };
    let (res, _, asked, _) = choosing(asks(), Choice::Option(0), off.clone());
    assert_eq!((res.status, asked.len()), (RunStatus::Done, 0));
    let (_, seen, _, _) = choosing(
        vec![
            wait(""),
            decide(vec![], true, "ok"),
            decide(vec![], true, "ok"),
        ],
        Choice::Nothing,
        off,
    );
    assert!(seen[0].starts_with("start the task 1"), "{}", seen[0]);
}

#[test]
fn a_question_only_words_answer_is_asked_too() {
    let asks = || {
        vec![
            decide(vec![], true, "Which name?"),
            decide(vec![], true, "written"),
            decide(vec![], true, "checked"),
        ]
    };
    let (res, seen, asked, _) = choosing(asks(), Choice::Words("Mario".into()), with_choices());
    assert_eq!(res.status, RunStatus::Done);
    assert_eq!(asked, ["Which name? []"]);
    assert_eq!(seen[2], "chosen Mario");
    // Left alone: nothing more is done, not even a check that could act on a guess.
    let (res, seen, _, _) = choosing(asks(), Choice::Nothing, with_choices());
    assert_eq!(
        (res.status, res.message.as_str()),
        (RunStatus::NotChosen, "Which name?")
    );
    assert_eq!(seen.len(), 2, "{seen:?}");
}

#[test]
fn a_courtesy_after_a_checked_done_leaves_it_done() {
    let replies = vec![
        decide(vec![], true, "written"),
        decide(vec![], true, "Written. Anything else?"),
    ];
    let (res, _, asked, _) = choosing(replies, Choice::Nothing, with_choices());
    assert_eq!(
        (res.status, asked.len(), res.message.as_str()),
        (RunStatus::Done, 1, "Written. Anything else?")
    );
}

// --- a task that was spoken --------------------------------------------------------

fn spoken() -> RunOptions {
    RunOptions {
        spoken: true,
        ..with_choices()
    }
}

#[test]
fn a_spoken_question_answered_at_once_is_not_checked() {
    let answer = || {
        vec![
            decide(vec![], true, "It is 84."),
            decide(vec![], true, "ok"),
        ]
    };
    let (res, seen, _, _) = choosing(answer(), Choice::Nothing, spoken());
    assert_eq!((res.status, res.steps), (RunStatus::Done, 1));
    assert_eq!(res.message, "It is 84.");
    let first = &seen[1];
    assert!(
        first.contains("read aloud") && first.contains("becomes a button"),
        "{first}"
    );
    // Typed, the same answer is checked as always, and the model is told nothing about a voice.
    let (res, seen, _, _) = choosing(answer(), Choice::Nothing, with_choices());
    assert_eq!((res.steps, res.verify_rounds), (2, 1));
    assert!(!seen[1].contains("aloud"), "{}", seen[1]);
}

#[test]
fn a_spoken_task_that_acted_is_checked() {
    let (res, seen, _, _) = choosing(
        vec![
            wait("on it"),
            decide(vec![], true, "done"),
            decide(vec![], true, "The file is in the Trash."),
        ],
        Choice::Nothing,
        spoken(),
    );
    assert_eq!((res.status, res.verify_rounds), (RunStatus::Done, 1));
    assert_eq!(seen.last().unwrap(), "verify");
}
