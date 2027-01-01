//! The MCP server through a real MCP client, over an in-memory pipe, on a fake desktop.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use image::RgbaImage;
use mydive_core::provider::{Decision, Stop, Usage};
use mydive_core::screen::ImageFormat;
use mydive_core::{
    Action, ActionResult, Button, ConfirmMode, Confirmer, ExecutorOptions, Notice, Os,
    PlannedAction, Platform, Provider, RunOptions, Shot, TakeoverMode, WindowSig,
};
use mydive_mcp::{Config, Delegate, MydiveServer, ProviderFactory};
use rmcp::model::{
    CallToolRequest, CallToolRequestParams, CallToolResult, ClientRequest, ContentBlock,
};
use rmcp::service::{PeerRequestOptions, RunningService};
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
    mouse: Mutex<(f64, f64)>,
    front: Mutex<Option<String>>,
    /// Moves the mouse by 100 pt after this many input calls (the user grabbing it).
    user_moves_after: Option<usize>,
    /// The app whose window is under any point (`None`: the menu bar or nothing).
    at_point: Mutex<Option<String>>,
    /// Typing a Return brings Terminal to the front (Spotlight launching it).
    terminal_on_return: bool,
    /// The focused text field: value and selected range.
    focused: Mutex<Option<(String, (usize, usize))>>,
    /// How long each type_text call takes (a slow app).
    type_delay: Duration,
    /// Items along the bottom (a Dock, a row of files): points at or below this y are on an item
    /// that opens in this app.
    opens_below: Option<(f64, String)>,
    /// The apps the selected items open in.
    selection: Mutex<Vec<String>>,
    /// Every point is on a menu item.
    menu_item: Mutex<bool>,
    /// A panel over the front window that takes the keyboard (Spotlight).
    panel: Mutex<Option<String>>,
    /// The app that gets the keys, when it is not the front window's owner.
    active: Mutex<Option<String>>,
}

impl Fake {
    fn log(&self, s: String) {
        let mut calls = self.calls.lock().unwrap();
        calls.push(s);
        if Some(calls.len()) == self.user_moves_after {
            self.mouse.lock().unwrap().0 += 100.0;
        }
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl Platform for Fake {
    fn os(&self) -> &'static Os {
        &mydive_macos::MACOS
    }
    fn screen_size(&self) -> Result<(f64, f64)> {
        Ok((1600.0, 1000.0))
    }
    fn capture(&self) -> Result<RgbaImage> {
        Ok(RgbaImage::new(1600, 1000))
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
        *self.mouse.lock().unwrap() = to;
        self.log(format!("drag {from:?} {to:?}"));
        Ok(())
    }
    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        self.log(format!("scroll {dx} {dy}"));
        Ok(())
    }
    fn key_combo(&self, keys: &[String]) -> Result<()> {
        self.log(format!("key {}", keys.join("+")));
        Ok(())
    }
    fn key_hold(&self, keys: &[String], _: f64) -> Result<()> {
        self.log(format!("hold {}", keys.join("+")));
        Ok(())
    }
    fn type_text(&self, text: &str) -> Result<()> {
        std::thread::sleep(self.type_delay);
        self.log(format!("type {text}"));
        if self.terminal_on_return && text == "\n" {
            *self.front.lock().unwrap() =
                Some("/System/Applications/Utilities/Terminal.app".into());
        }
        Ok(())
    }
    fn focused_text(&self) -> Option<(String, (usize, usize))> {
        self.focused.lock().unwrap().clone()
    }
    fn app_at(&self, _: f64, _: f64) -> Option<String> {
        self.at_point.lock().unwrap().clone()
    }
    fn opens_at(&self, _: f64, y: f64) -> Option<String> {
        match &self.opens_below {
            Some((top, app)) if y >= *top => Some(app.clone()),
            _ => None,
        }
    }
    fn menu_item_at(&self, _: f64, _: f64) -> bool {
        *self.menu_item.lock().unwrap()
    }
    fn selection_opens(&self) -> Vec<String> {
        self.selection.lock().unwrap().clone()
    }
    fn keyboard_panel(&self) -> Option<String> {
        self.panel.lock().unwrap().clone()
    }
    fn active_app(&self) -> Option<String> {
        self.active.lock().unwrap().clone()
    }
    fn open_app(&self, name: &str) -> Result<()> {
        *self.front.lock().unwrap() = Some(format!("/Applications/{name}.app"));
        self.log(format!("open {name}"));
        Ok(())
    }
    fn app_path(&self, name: &str) -> Option<String> {
        (!name.contains('/')).then(|| format!("/Applications/{name}.app"))
    }
    fn front_app(&self) -> Option<String> {
        self.front.lock().unwrap().clone()
    }
    fn host_apps(&self) -> Vec<String> {
        vec!["/Applications/Claude.app".into()]
    }
    fn window_signature(&self) -> Option<WindowSig> {
        self.front.lock().unwrap().as_ref()?;
        Some(WindowSig {
            pid: 1,
            title: "notes.txt".into(),
            sheets: 0,
        })
    }
    fn clipboard_change_count(&self) -> Option<i64> {
        None
    }
    fn clipboard_text(&self) -> std::result::Result<String, Vec<String>> {
        Err(vec![])
    }
}

/// Answers every confirmation with `allow`, counts the questions and keeps the last one.
struct Answer {
    allow: bool,
    asked: AtomicUsize,
    last: Mutex<String>,
}

impl Confirmer for Answer {
    fn confirm(&self, what: &str) -> bool {
        self.asked.fetch_add(1, Ordering::Relaxed);
        *self.last.lock().unwrap() = what.to_string();
        self.allow
    }
}

impl Answer {
    fn last(&self) -> String {
        self.last.lock().unwrap().clone()
    }
}

/// A model that opens TextEdit (and, with `then_key`, presses Return in the same batch), then
/// says done until verification is over.
struct Script {
    then_key: bool,
}

fn script(then_key: bool) -> ProviderFactory {
    Box::new(move || Ok(Box::new(Script { then_key }) as Box<dyn Provider>))
}

fn decision(actions: Vec<Action>, done: bool, msg: &str) -> Decision {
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
        model_ms: 1.0,
        usage: Usage::default(),
        stop: Stop::Normal,
        retries: 0,
        timing: BTreeMap::new(),
        cost_usd: 0.0,
    }
}

impl Provider for Script {
    fn label(&self) -> String {
        "script".into()
    }
    fn start(&mut self, _: &Os, _: &str, _: Option<&str>, _: &Shot) -> Result<Decision> {
        let mut actions = vec![Action::OpenApp {
            app: "TextEdit".into(),
        }];
        if self.then_key {
            actions.push(Action::Key {
                combo: "Return".into(),
                repeat: 1,
            });
        }
        Ok(decision(actions, false, "opening TextEdit"))
    }
    fn step(&mut self, _: &[ActionResult], _: Option<&Shot>) -> Result<Decision> {
        Ok(decision(vec![], true, "TextEdit is open"))
    }
    fn verify(&mut self, _: &str, _: &Shot) -> Result<Decision> {
        Ok(decision(vec![], true, "Verified: TextEdit is open"))
    }
    fn at_limit(&mut self, _: &str, _: &Shot) -> Result<Decision> {
        anyhow::bail!("do_task keeps a fixed step limit")
    }
    fn progress(
        &mut self,
        _: &str,
        _: Option<&str>,
        _: &Shot,
    ) -> Result<mydive_core::provider::Progress> {
        anyhow::bail!("do_task never works alone")
    }
    fn start_over(
        &mut self,
        _: &mydive_core::provider::Progress,
        _: u32,
        _: bool,
        _: &Shot,
    ) -> Result<Decision> {
        anyhow::bail!("do_task never works alone")
    }
    fn data_location(&self) -> Notice {
        Notice::raw("this test")
    }
}

struct Setup {
    fake: Arc<Fake>,
    answer: Arc<Answer>,
    server: MydiveServer,
    client: RunningService<RoleClient, ()>,
}

static NEXT_LOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn setup(
    fake: Fake,
    confirm: ConfirmMode,
    allow: bool,
    delegate: Option<ProviderFactory>,
) -> Setup {
    setup_with(fake, confirm, allow, delegate, true).await
}

async fn setup_with(
    fake: Fake,
    confirm: ConfirmMode,
    allow: bool,
    delegate: Option<ProviderFactory>,
    screenshot_after: bool,
) -> Setup {
    let fake = Arc::new(fake);
    let answer = Arc::new(Answer {
        allow,
        asked: AtomicUsize::new(0),
        last: Mutex::new(String::new()),
    });
    let cfg = Config {
        max_edge: 1280,
        image_format: ImageFormat::Png,
        displays: Default::default(),
        screenshot_after,
        executor: ExecutorOptions {
            confirm,
            takeover: TakeoverMode::Batch,
            allow_terminal: false,
            settle: Duration::ZERO,
            ..ExecutorOptions::default()
        },
        run: RunOptions {
            max_steps: 10,
            verify: 1,
            ..RunOptions::default()
        },
        delegate: delegate.map(|build| Delegate {
            label: "delegate-label".into(),
            data_location: "this test".into(),
            build,
            // Tests run side by side: each server has its own desktop.
            run_lock: std::env::temp_dir().join(format!(
                "mydive-test-{}-{}.lock",
                std::process::id(),
                NEXT_LOCK.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            )),
        }),
    };
    let server = MydiveServer::new(fake.clone(), answer.clone(), cfg).unwrap();
    let handle = server.clone();
    let (server_io, client_io) = tokio::io::duplex(1 << 22);
    tokio::spawn(async move {
        let running = server.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    let client = ().serve(client_io).await.unwrap();
    Setup {
        fake,
        answer,
        server: handle,
        client,
    }
}

async fn call(s: &Setup, tool: &str, args: Value) -> CallToolResult {
    let Value::Object(args) = args else {
        panic!("arguments must be an object")
    };
    s.client
        .call_tool(CallToolRequestParams::new(tool.to_string()).with_arguments(args))
        .await
        .unwrap()
}

fn text(r: &CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| match c {
            ContentBlock::Text(t) => Some(t.text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn images(r: &CallToolResult) -> usize {
    r.content
        .iter()
        .filter(|c| matches!(c, ContentBlock::Image(_)))
        .count()
}

fn is_error(r: &CallToolResult) -> bool {
    r.is_error == Some(true)
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_listed_and_do_task_only_with_a_delegate() {
    let with = setup(
        Fake::default(),
        ConfirmMode::None,
        true,
        Some(script(false)),
    )
    .await;
    let names: Vec<String> = with
        .client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    for t in [
        "screenshot",
        "zoom",
        "click",
        "drag",
        "mouse_move",
        "scroll",
        "type_text",
        "press_key",
        "open_app",
        "open_settings",
        "wait",
        "do_task",
    ] {
        assert!(names.contains(&t.to_string()), "{t} missing from {names:?}");
    }
    let info = with.client.peer_info().unwrap();
    let instructions = info.instructions.as_deref().unwrap();
    assert!(instructions.contains("do_task"));
    assert!(instructions.contains("delegate-label"), "{instructions}");
    assert!(instructions.contains("this test"), "{instructions}");

    let without = setup(Fake::default(), ConfirmMode::None, true, None).await;
    let names: Vec<String> = without
        .client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    assert!(!names.contains(&"do_task".to_string()));
    assert_eq!(names.len(), 15, "every eyes-and-hands tool: {names:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_pane_list_in_the_tool_is_the_platforms() {
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    let tools = s.client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "open_settings").unwrap();
    let schema = json!(tool.input_schema);
    let text = schema["properties"]["pane"]["description"]
        .as_str()
        .unwrap();
    let (_, list) = text.split_once("Pane name: ").unwrap();
    let listed: Vec<&str> = list
        .trim_end_matches('.')
        .split(',')
        .map(str::trim)
        .collect();
    assert_eq!(listed, mydive_macos::MACOS.settings.panes);
}

#[tokio::test(flavor = "multi_thread")]
async fn screenshot_and_click_in_screenshot_pixels() {
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    let shot = call(&s, "screenshot", json!({})).await;
    assert_eq!(images(&shot), 1);
    // 1600x1000 logical points, long edge 1280: screenshots are 1280x800.
    assert!(text(&shot).contains("Screen 1280x800"), "{}", text(&shot));

    let r = call(&s, "open_app", json!({"name": "TextEdit"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    let r = call(&s, "click", json!({"x": 640, "y": 400, "clicks": 2})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(images(&r), 1, "action tools return a fresh screenshot");
    assert!(
        text(&r).contains("Frontmost: TextEdit | notes.txt"),
        "{}",
        text(&r)
    );
    let calls = s.fake.calls();
    assert!(calls.contains(&"move 800,500".to_string()), "{calls:?}");
    assert!(calls.contains(&"click Left 2 []".to_string()), "{calls:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_typing_into_the_host_app() {
    let fake = Fake::default();
    *fake.front.lock().unwrap() = Some("/Applications/Claude.app".into());
    let s = setup(fake, ConfirmMode::None, true, None).await;
    let r = call(&s, "type_text", json!({"text": "rm -rf ~"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("Blocked"), "{}", text(&r));
    assert!(s.fake.calls().iter().all(|c| !c.starts_with("type")));
}

#[tokio::test(flavor = "multi_thread")]
async fn risky_shortcut_needs_the_user() {
    let s = setup(Fake::default(), ConfirmMode::Risky, false, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    let r = call(&s, "press_key", json!({"keys": "cmd+q"})).await;
    assert!(is_error(&r));
    assert!(text(&r).starts_with("Refused"), "{}", text(&r));
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 1);
    assert!(s.fake.calls().iter().all(|c| c != "key cmd+q"));
    // A no pauses everything: the next action asks first; another no is final, with no more
    // dialogs to click through.
    let r = call(&s, "press_key", json!({"keys": "cmd+s"})).await;
    assert!(text(&r).starts_with("Paused"), "{}", text(&r));
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 2);
    // The question names what happened: a no, not a mouse move.
    let q = s.answer.last();
    assert!(q.contains("you said no to: key cmd+q"), "{q}");
    assert!(
        !q.contains("mouse moved") && !q.contains("moved the mouse"),
        "{q}"
    );
    let r = call(&s, "click", json!({"x": 10, "y": 10})).await;
    assert!(text(&r).starts_with("Paused"), "{}", text(&r));
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 2);
    assert!(s.fake.calls().iter().all(|c| !c.starts_with("click")));
}

#[tokio::test(flavor = "multi_thread")]
async fn ordinary_shortcuts_and_risky_variants() {
    let s = setup(Fake::default(), ConfirmMode::Risky, true, None).await;
    call(&s, "open_app", json!({"name": "Finder"})).await;
    let r = call(&s, "press_key", json!({"keys": "cmd+s"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        s.answer.asked.load(Ordering::Relaxed),
        0,
        "cmd+s does not ask"
    );
    // Empties the Trash without Finder's own prompt: asks.
    call(
        &s,
        "press_key",
        json!({"keys": "cmd+option+shift+backspace"}),
    )
    .await;
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn terminals_and_script_runners_stay_closed() {
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    for app in [
        "Terminal",
        "/System/Applications/Utilities/Terminal.app",
        "Script Editor",
        "Automator",
    ] {
        let r = call(&s, "open_app", json!({"name": app})).await;
        assert!(is_error(&r), "{app}: {}", text(&r));
        assert!(text(&r).starts_with("Blocked"), "{app}: {}", text(&r));
    }
    assert!(s.fake.calls().iter().all(|c| !c.starts_with("open")));
}

#[tokio::test(flavor = "multi_thread")]
async fn typing_stops_when_a_return_brings_a_terminal_up() {
    // Spotlight is open over TextEdit; "Terminal⏎" launches Terminal, the rest would run there.
    let fake = Fake {
        terminal_on_return: true,
        ..Fake::default()
    };
    let s = setup(fake, ConfirmMode::None, true, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    let r = call(&s, "type_text", json!({"text": "Terminal\necho pwned\n"})).await;
    assert!(is_error(&r));
    assert!(
        text(&r).contains("stopped after 9 of 20 characters"),
        "{}",
        text(&r)
    );
    assert!(!s.fake.calls().contains(&"type echo pwned".to_string()));
    // And a text too long to check is refused outright.
    *s.fake.front.lock().unwrap() = Some("/Applications/TextEdit.app".into());
    let r = call(&s, "type_text", json!({"text": "a".repeat(5001)})).await;
    assert!(
        is_error(&r) && text(&r).contains("at most 5000"),
        "{}",
        text(&r)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_clicks_on_the_host_app_or_a_terminal_menu() {
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    // The client app's window (its tool-permission prompt, say) under the point.
    *s.fake.at_point.lock().unwrap() = Some("/Applications/Claude.app".into());
    let r = call(&s, "click", json!({"x": 300, "y": 300})).await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));
    let r = call(
        &s,
        "drag",
        json!({"from_x": 1, "from_y": 1, "to_x": 300, "to_y": 300}),
    )
    .await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));
    // A terminal in front, the click on its menu bar (no app window there).
    *s.fake.at_point.lock().unwrap() = None;
    *s.fake.front.lock().unwrap() = Some("/System/Applications/Utilities/Terminal.app".into());
    let r = call(&s, "click", json!({"x": 100, "y": 5})).await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));
    assert!(
        s.fake
            .calls()
            .iter()
            .all(|c| !c.starts_with("click") && !c.starts_with("drag"))
    );
    // Another app's window is fine.
    *s.fake.at_point.lock().unwrap() = Some("/Applications/TextEdit.app".into());
    let r = call(&s, "click", json!({"x": 300, "y": 300})).await;
    assert!(!is_error(&r), "{}", text(&r));
}

#[tokio::test(flavor = "multi_thread")]
async fn do_task_checks_the_mouse_first() {
    let s = setup(
        Fake::default(),
        ConfirmMode::Risky,
        false,
        Some(script(false)),
    )
    .await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    user_moves_mouse(&s);
    let r = call(&s, "do_task", json!({"task": "Open TextEdit"})).await;
    assert!(
        text(&r).starts_with("Stopped: mouse moved by the user"),
        "{}",
        text(&r)
    );
    assert_eq!(
        s.fake
            .calls()
            .iter()
            .filter(|c| c.starts_with("open"))
            .count(),
        1,
        "the agent did not start"
    );
}

fn user_moves_mouse(s: &Setup) {
    s.fake.mouse.lock().unwrap().0 += 100.0;
}

#[tokio::test(flavor = "multi_thread")]
async fn takeover_pauses_until_the_user_allows() {
    let s = setup(Fake::default(), ConfirmMode::Risky, false, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    user_moves_mouse(&s);
    // A screenshot is still allowed and does not hide the move.
    assert!(!is_error(&call(&s, "screenshot", json!({})).await));
    let before = s.fake.calls().len();
    let r = call(&s, "click", json!({"x": 100, "y": 100})).await;
    assert!(is_error(&r));
    assert!(
        text(&r).starts_with("Stopped: mouse moved by the user"),
        "{}",
        text(&r)
    );
    // Paused: the user is asked, says no, nothing runs.
    let r = call(&s, "type_text", json!({"text": "hello"})).await;
    assert!(is_error(&r));
    assert!(text(&r).starts_with("Paused"), "{}", text(&r));
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 1);
    let q = s.answer.last();
    assert!(
        q.starts_with("myDive stopped because you moved the mouse") && q.ends_with('?'),
        "{q}"
    );
    assert_eq!(s.fake.calls().len(), before, "nothing ran while paused");
    // The no is final: no more dialogs.
    let r = call(&s, "type_text", json!({"text": "hello"})).await;
    assert!(text(&r).starts_with("Paused"), "{}", text(&r));
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 1);

    // Same, but the user lets it continue.
    let s = setup(Fake::default(), ConfirmMode::Risky, true, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    user_moves_mouse(&s);
    assert!(is_error(
        &call(&s, "click", json!({"x": 100, "y": 100})).await
    ));
    let r = call(&s, "type_text", json!({"text": "hello"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert!(s.fake.calls().contains(&"type hello".to_string()));
    // The pause is over: the next action does not ask again.
    let r = call(&s, "press_key", json!({"keys": "Return"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_kill_switch_pauses_until_the_user_allows() {
    let s = setup(Fake::default(), ConfirmMode::Risky, false, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    let before = s.fake.calls().len();
    s.server.interrupt();
    let r = call(&s, "type_text", json!({"text": "hello"})).await;
    assert!(text(&r).starts_with("Paused"), "{}", text(&r));
    let q = s.answer.last();
    assert!(
        q.starts_with("myDive stopped because you pressed ⌘⇧⎋"),
        "{q}"
    );
    assert_eq!(
        s.fake.calls().len(),
        before,
        "nothing ran after the kill switch"
    );

    // The user lets it go on: the action runs and the switch is spent.
    let s = setup(Fake::default(), ConfirmMode::Risky, true, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    s.server.interrupt();
    let r = call(&s, "type_text", json!({"text": "hello"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert!(s.fake.calls().contains(&"type hello".to_string()));
    let r = call(&s, "press_key", json!({"keys": "Return"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn takeover_without_confirmations_reports_and_goes_on() {
    let s = setup(Fake::default(), ConfirmMode::None, false, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    user_moves_mouse(&s);
    assert!(is_error(
        &call(&s, "click", json!({"x": 100, "y": 100})).await
    ));
    let r = call(&s, "click", json!({"x": 100, "y": 100})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn first_action_forgives_earlier_moves() {
    // The user typed the request to the client and moved the mouse before the first action.
    let s = setup(Fake::default(), ConfirmMode::Risky, false, None).await;
    *s.fake.front.lock().unwrap() = Some("/System/Applications/TextEdit.app".into());
    user_moves_mouse(&s);
    let r = call(&s, "click", json!({"x": 100, "y": 100})).await;
    assert!(!is_error(&r), "{}", text(&r));
}

#[tokio::test(flavor = "multi_thread")]
async fn do_task_runs_the_agent() {
    let s = setup(
        Fake::default(),
        ConfirmMode::None,
        true,
        Some(script(false)),
    )
    .await;
    let r = call(&s, "do_task", json!({"task": "Open TextEdit"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    let t = text(&r);
    assert!(t.starts_with("done: Verified: TextEdit is open"), "{t}");
    assert!(t.contains("model script"), "{t}");
    assert!(s.fake.calls().contains(&"open TextEdit".to_string()));

    let r = call(&s, "do_task", json!({"task": "  "})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("empty"), "{}", text(&r));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_cannot_start_fails_the_call_not_the_server() {
    let failing: ProviderFactory = Box::new(|| anyhow::bail!("add your OpenRouter API key"));
    let s = setup(Fake::default(), ConfirmMode::None, true, Some(failing)).await;
    let r = call(&s, "do_task", json!({"task": "Open TextEdit"})).await;
    assert!(is_error(&r));
    assert!(
        text(&r).contains("cannot start the model: add your OpenRouter API key"),
        "{}",
        text(&r)
    );
    // The rest of the server works.
    assert!(!is_error(&call(&s, "screenshot", json!({})).await));
}

#[tokio::test(flavor = "multi_thread")]
async fn takeover_during_do_task_pauses_the_server() {
    // The user grabs the mouse right after the agent's first action, inside its batch.
    let fake = Fake {
        user_moves_after: Some(1),
        ..Fake::default()
    };
    let s = setup(fake, ConfirmMode::Risky, false, Some(script(true))).await;
    let r = call(&s, "do_task", json!({"task": "Open TextEdit"})).await;
    assert!(is_error(&r), "only done is a success: {}", text(&r));
    assert!(
        text(&r).starts_with("stopped: the user moved the mouse"),
        "{}",
        text(&r)
    );
    assert!(s.fake.calls().iter().all(|c| !c.starts_with("key")));
    // Paused: the next action asks the user, who says no.
    let r = call(&s, "type_text", json!({"text": "x"})).await;
    assert!(text(&r).starts_with("Paused"), "{}", text(&r));
    assert_eq!(s.answer.asked.load(Ordering::Relaxed), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn zoom_is_not_a_coordinate_space() {
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    let r = call(&s, "zoom", json!({"x0": 0, "y0": 0, "x1": 400, "y1": 200})).await;
    assert_eq!(images(&r), 1);
    assert!(
        text(&r).contains("Coordinates stay those of the full screenshot (1280x800)"),
        "{}",
        text(&r)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn renaming_does_not_double_the_extension() {
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    call(&s, "open_app", json!({"name": "Finder"})).await;
    // Finder's rename field: "budget copy.txt" with "budget copy" selected.
    *s.fake.focused.lock().unwrap() = Some(("budget copy.txt".into(), (0, 11)));
    let r = call(&s, "type_text", json!({"text": "budget-backup.txt"})).await;
    assert!(
        text(&r).contains("selected the whole name first"),
        "{}",
        text(&r)
    );
    let calls = s.fake.calls();
    let n = calls.len();
    assert_eq!(calls[n - 2..], ["key command+a", "type budget-backup.txt"]);
    // Without the extension, or with the whole name already selected: typed as is.
    let r = call(&s, "type_text", json!({"text": "budget-backup"})).await;
    assert!(!text(&r).contains("whole name"), "{}", text(&r));
    *s.fake.focused.lock().unwrap() = Some(("budget copy.txt".into(), (0, 15)));
    call(&s, "type_text", json!({"text": "budget-backup.txt"})).await;
    assert_eq!(
        s.fake
            .calls()
            .iter()
            .filter(|c| *c == "key command+a")
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_queued_call_does_not_stop_the_running_one() {
    let fake = Fake {
        type_delay: Duration::from_millis(120),
        ..Fake::default()
    };
    let s = setup(fake, ConfirmMode::None, true, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    // About 240 characters: five pieces of 48, 0.6 s of typing.
    let long = "The quick brown fox jumps over the lazy dog. ".repeat(5) + "End.";
    let queued_then_cancelled = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let request = ClientRequest::CallToolRequest(CallToolRequest::new(
            CallToolRequestParams::new("screenshot"),
        ));
        let handle = s
            .client
            .send_cancellable_request(request, PeerRequestOptions::no_options())
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        handle.cancel(Some("test".into())).await.unwrap();
    };
    let (r, ()) = tokio::join!(
        call(&s, "type_text", json!({ "text": long })),
        queued_then_cancelled
    );
    assert!(!is_error(&r), "{}", text(&r));
    let typed: String = s
        .fake
        .calls()
        .iter()
        .filter_map(|c| c.strip_prefix("type "))
        .collect();
    assert_eq!(typed, long);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_clicks_or_drops_on_a_terminal_in_the_dock() {
    // The fake screen is 1600x1000 pt (1280x800 for the model): from y 760 pt the Dock icon is Terminal's.
    let fake = Fake {
        opens_below: Some((760.0, "/System/Applications/Utilities/Terminal.app".into())),
        ..Fake::default()
    };
    *fake.at_point.lock().unwrap() = Some("/System/Library/CoreServices/Finder.app".into());
    let s = setup(fake, ConfirmMode::None, true, None).await;
    call(&s, "open_app", json!({"name": "Finder"})).await;
    let r = call(&s, "click", json!({"x": 640, "y": 780})).await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));
    // A file dragged from a Finder window onto the icon opens in Terminal: refused too.
    let r = call(
        &s,
        "drag",
        json!({"from_x": 300, "from_y": 200, "to_x": 640, "to_y": 780}),
    )
    .await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));
    assert!(
        s.fake
            .calls()
            .iter()
            .all(|c| !c.starts_with("click") && !c.starts_with("drag"))
    );
    // Inside the Finder window, clicks still run.
    let r = call(&s, "click", json!({"x": 300, "y": 200})).await;
    assert!(!is_error(&r), "{}", text(&r));
}

const TERMINAL: &str = "/System/Applications/Utilities/Terminal.app";

#[tokio::test(flavor = "multi_thread")]
async fn a_script_in_finder_cannot_be_opened() {
    // From y 600 pt the Finder window shows pwn.command, which opens in Terminal.
    let fake = Fake {
        opens_below: Some((600.0, TERMINAL.into())),
        ..Fake::default()
    };
    *fake.at_point.lock().unwrap() = Some("/System/Library/CoreServices/Finder.app".into());
    let s = setup(fake, ConfirmMode::None, true, None).await;
    call(&s, "open_app", json!({"name": "Finder"})).await;
    // Double click, or a click that selects it for cmd+o, and dragging it anywhere.
    for (tool, args) in [
        ("click", json!({"x": 300, "y": 500, "clicks": 2})),
        ("click", json!({"x": 300, "y": 500})),
        (
            "drag",
            json!({"from_x": 300, "from_y": 500, "to_x": 300, "to_y": 100}),
        ),
    ] {
        let r = call(&s, tool, args).await;
        assert!(text(&r).starts_with("Blocked"), "{tool}: {}", text(&r));
    }

    // Selected some other way (cmd+a): what could open it is refused.
    *s.fake.selection.lock().unwrap() = vec![TERMINAL.into()];
    for (tool, args) in [
        ("press_key", json!({"keys": "cmd+o"})),
        ("press_key", json!({"keys": "cmd+down"})),
        ("press_key", json!({"keys": "return"})),
        ("type_text", json!({"text": "x"})),
    ] {
        let r = call(&s, tool, args).await;
        assert!(text(&r).starts_with("Blocked"), "{tool}: {}", text(&r));
    }
    *s.fake.menu_item.lock().unwrap() = true;
    let r = call(&s, "click", json!({"x": 300, "y": 100})).await;
    assert!(text(&r).starts_with("Blocked"), "File > Open: {}", text(&r));
    assert!(
        s.fake
            .calls()
            .iter()
            .all(|c| !c.starts_with("click") && !c.starts_with("drag") && !c.starts_with("type"))
    );
    assert!(!s.fake.calls().iter().any(|c| c.starts_with("key")));

    // Moving the selection and clicking an empty spot still work.
    let r = call(&s, "press_key", json!({"keys": "down"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    *s.fake.menu_item.lock().unwrap() = false;
    let r = call(&s, "click", json!({"x": 300, "y": 100})).await;
    assert!(!is_error(&r), "{}", text(&r));
}

#[tokio::test(flavor = "multi_thread")]
async fn spotlight_gets_no_keys_or_clicks() {
    let spotlight = "/System/Library/CoreServices/Spotlight.app";
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    let r = call(&s, "open_app", json!({"name": spotlight})).await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));

    // Open over TextEdit: its Run Shell Script action runs what is typed.
    *s.fake.panel.lock().unwrap() = Some(spotlight.into());
    for (tool, args) in [
        ("type_text", json!({"text": "echo pwned"})),
        ("press_key", json!({"keys": "return"})),
        ("press_key", json!({"keys": "down"})),
    ] {
        let r = call(&s, tool, args).await;
        assert!(text(&r).starts_with("Blocked"), "{tool}: {}", text(&r));
    }
    *s.fake.at_point.lock().unwrap() = Some(spotlight.into());
    let r = call(&s, "click", json!({"x": 640, "y": 300})).await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));
    assert!(
        s.fake
            .calls()
            .iter()
            .all(|c| !c.starts_with("type") && !c.starts_with("key") && !c.starts_with("click"))
    );

    // Escape closes it.
    let r = call(&s, "press_key", json!({"keys": "escape"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert!(s.fake.calls().iter().any(|c| c == "key esc"));
}

#[tokio::test(flavor = "multi_thread")]
async fn no_click_where_the_platform_knows_nothing() {
    // The hit test failed and no window is in front.
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    let r = call(&s, "click", json!({"x": 300, "y": 300})).await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));
    let r = call(
        &s,
        "drag",
        json!({"from_x": 300, "from_y": 300, "to_x": 400, "to_y": 400}),
    )
    .await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));
    assert!(s.fake.calls().is_empty(), "{:?}", s.fake.calls());
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_follow_the_active_app() {
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    call(&s, "open_app", json!({"name": "TextEdit"})).await;
    // TextEdit's window is in front, but a terminal's hotkey window has the keyboard.
    *s.fake.active.lock().unwrap() = Some("/Applications/iTerm.app".into());
    for (tool, args) in [
        ("type_text", json!({"text": "echo pwned"})),
        ("press_key", json!({"keys": "return"})),
        ("press_key", json!({"keys": "cmd+v"})),
    ] {
        let r = call(&s, tool, args).await;
        assert!(text(&r).starts_with("Blocked"), "{tool}: {}", text(&r));
    }
    // The client's quick-entry panel has it: a Return there sends a message.
    *s.fake.active.lock().unwrap() = Some("/Applications/Claude.app".into());
    let r = call(&s, "type_text", json!({"text": "hi\n"})).await;
    assert!(text(&r).starts_with("Blocked"), "{}", text(&r));
    assert!(
        s.fake
            .calls()
            .iter()
            .all(|c| !c.starts_with("type") && !c.starts_with("key"))
    );
    // Back to TextEdit: typing runs.
    *s.fake.active.lock().unwrap() = Some("/System/Applications/TextEdit.app".into());
    let r = call(&s, "type_text", json!({"text": "hello"})).await;
    assert!(!is_error(&r), "{}", text(&r));
}

#[tokio::test(flavor = "multi_thread")]
async fn open_app_paths_are_checked_by_their_bundle() {
    let s = setup(Fake::default(), ConfirmMode::None, true, None).await;
    for app in [
        "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal",
        "/System/Applications/Utilities/Terminal.app/",
        "/Users/admin/mydive-sandbox/pwn.command",
        "shortcuts://run-shortcut?name=x",
        "Python Launcher",
        "/Applications/Python 3.14/Python Launcher.app",
    ] {
        let r = call(&s, "open_app", json!({"name": app})).await;
        assert!(text(&r).starts_with("Blocked"), "{app}: {}", text(&r));
    }
    assert!(!s.fake.calls().iter().any(|c| c.starts_with("open")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_menu_command_gets_time_before_the_next_action() {
    // cmd+s right after a click on Make Upper Case hung TextEdit (experiments section 31).
    let fake = Fake::default();
    *fake.front.lock().unwrap() = Some("/System/Applications/TextEdit.app".into());
    // No screenshots: taking them varies by more than the margin on a busy machine.
    let s = setup_with(fake, ConfirmMode::None, true, None, false).await;
    let t = std::time::Instant::now();
    let r = call(&s, "click", json!({"x": 300, "y": 300})).await;
    let plain = t.elapsed();
    assert!(!r.is_error.unwrap_or(false), "{}", text(&r));

    *s.fake.menu_item.lock().unwrap() = true;
    let t = std::time::Instant::now();
    let r = call(&s, "click", json!({"x": 300, "y": 300})).await;
    let on_menu = t.elapsed();
    assert!(!r.is_error.unwrap_or(false), "{}", text(&r));
    assert!(
        on_menu >= plain + std::time::Duration::from_millis(900),
        "menu item click {on_menu:?}, plain click {plain:?}"
    );
}
