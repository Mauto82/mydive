//! The questions that go to the MCP client, line by line as the client sees them, in both ways MCP
//! has for them: a request of the server's (up to 2025-11-25), or a call that is sent again with
//! the answer (2026-07-28).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use image::RgbaImage;
use mydive_core::provider::{Decision, Progress, Stop, Usage};
use mydive_core::screen::ImageFormat;
use mydive_core::{
    Action, ActionResult, Button, ExecutorOptions, Notice, Os, PlannedAction, Platform, Provider,
    RunOptions, Shot, WindowSig,
};
use mydive_mcp::{ClientConfirmer, Config, Delegate, MydiveServer};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio::time::timeout;

struct World {
    keys: Vec<String>,
    mouse: (f64, f64),
    title: String,
}

struct Fake(Mutex<World>);

impl Fake {
    fn keys(&self) -> Vec<String> {
        self.0.lock().unwrap().keys.clone()
    }
}

impl Platform for Fake {
    fn os(&self) -> &'static Os {
        &mydive_macos::MACOS
    }
    fn screen_size(&self) -> Result<(f64, f64)> {
        Ok((160.0, 100.0))
    }
    fn capture(&self) -> Result<RgbaImage> {
        Ok(RgbaImage::new(160, 100))
    }
    fn mouse_position(&self) -> Result<(f64, f64)> {
        Ok(self.0.lock().unwrap().mouse)
    }
    fn mouse_move(&self, x: f64, y: f64) -> Result<()> {
        self.0.lock().unwrap().mouse = (x, y);
        Ok(())
    }
    fn click(&self, _: Button, _: u8, _: &[String]) -> Result<()> {
        Ok(())
    }
    fn drag(&self, _: (f64, f64), _: (f64, f64), _: &[String]) -> Result<()> {
        Ok(())
    }
    fn scroll(&self, _: i32, _: i32) -> Result<()> {
        Ok(())
    }
    fn key_combo(&self, keys: &[String]) -> Result<()> {
        self.0.lock().unwrap().keys.push(keys.join("+"));
        Ok(())
    }
    fn key_hold(&self, _: &[String], _: f64) -> Result<()> {
        Ok(())
    }
    fn type_text(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn open_app(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn app_path(&self, name: &str) -> Option<String> {
        Some(format!("/Applications/{name}.app"))
    }
    fn front_app(&self) -> Option<String> {
        Some("/Applications/TextEdit.app".into())
    }
    fn host_apps(&self) -> Vec<String> {
        vec![]
    }
    fn window_signature(&self) -> Option<WindowSig> {
        Some(WindowSig {
            pid: 1,
            title: self.0.lock().unwrap().title.clone(),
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

/// A model that quits the app and then says done.
struct Quits;

fn decision(actions: Vec<Action>) -> Decision {
    let plan = |(i, action)| PlannedAction {
        id: format!("a{i}"),
        action,
    };
    Decision {
        done: actions.is_empty(),
        actions: actions.into_iter().enumerate().map(plan).collect(),
        message: "quitting".into(),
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

impl Provider for Quits {
    fn label(&self) -> String {
        "script".into()
    }
    fn start(&mut self, _: &Os, _: &str, _: Option<&str>, _: &Shot) -> Result<Decision> {
        Ok(decision(vec![quit()]))
    }
    fn step(&mut self, _: &[ActionResult], _: Option<&Shot>) -> Result<Decision> {
        Ok(decision(vec![]))
    }
    fn verify(&mut self, _: &str, _: &Shot) -> Result<Decision> {
        Ok(decision(vec![]))
    }
    fn at_limit(&mut self, _: &str, _: &Shot) -> Result<Decision> {
        anyhow::bail!("not here")
    }
    fn progress(&mut self, _: &str, _: Option<&str>, _: &Shot) -> Result<Progress> {
        anyhow::bail!("not here")
    }
    fn start_over(&mut self, _: &Progress, _: u32, _: bool, _: &Shot) -> Result<Decision> {
        anyhow::bail!("not here")
    }
    fn data_location(&self) -> Notice {
        Notice::raw("this test")
    }
}

fn quit() -> Action {
    Action::Key {
        combo: "cmd+q".into(),
        repeat: 1,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mcp {
    Old,
    New,
}
const BOTH: [Mcp; 2] = [Mcp::Old, Mcp::New];

const YES: &str = r#"{"action": "accept", "content": {"allow": true}}"#;

/// The client's end of the pipe.
struct Client {
    mcp: Mcp,
    asks: bool,
    fake: Arc<Fake>,
    next: u64,
    read: BufReader<ReadHalf<DuplexStream>>,
    write: WriteHalf<DuplexStream>,
    served: tokio::task::JoinHandle<()>,
}

/// A question the server waits for, and how to answer it.
struct Question {
    text: String,
    form: Value,
    /// Old: the id of the server's request. New: the state to give back.
    key: Value,
    call: Value,
}

async fn client(mcp: Mcp, asks: bool, limit: Duration) -> Client {
    let fake = Arc::new(Fake(Mutex::new(World {
        keys: vec![],
        mouse: (0.0, 0.0),
        title: "notes.txt".into(),
    })));
    let lock = format!("mydive-ask-{}-{:p}.lock", std::process::id(), &*fake);
    let cfg = Config {
        max_edge: 1280,
        image_format: ImageFormat::Png,
        displays: Default::default(),
        screenshot_after: false,
        executor: ExecutorOptions {
            settle: Duration::ZERO,
            rest: Duration::from_millis(1),
            ..ExecutorOptions::default()
        },
        run: RunOptions {
            max_steps: 3,
            verify: 1,
            ..RunOptions::default()
        },
        delegate: Some(Delegate {
            label: "label".into(),
            data_location: "this test".into(),
            build: Box::new(|| Ok(Box::new(Quits) as Box<dyn Provider>)),
            run_lock: std::env::temp_dir().join(lock),
        }),
    };
    let server = MydiveServer::asking_client(fake.clone(), ClientConfirmer::new(limit), cfg);
    let server = server.unwrap();
    let (ours, theirs) = tokio::io::duplex(1 << 20);
    let (read, write) = tokio::io::split(theirs);
    let served = tokio::spawn(async move {
        let _ = server.serve_io(read, write).await;
    });
    let (read, write) = tokio::io::split(ours);
    let mut c = Client {
        mcp,
        asks,
        fake,
        next: 0,
        read: BufReader::new(read),
        write,
        served,
    };
    if mcp == Mcp::Old {
        let hello = json!({"protocolVersion": "2025-11-25", "capabilities": c.capabilities(),
            "clientInfo": {"name": "test", "version": "0"}});
        c.request("initialize", hello).await;
        assert!(c.receive().await["result"].is_object());
        c.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
    }
    c
}

impl Client {
    fn capabilities(&self) -> Value {
        match self.asks {
            true => json!({"elicitation": {}}),
            false => json!({}),
        }
    }

    async fn send(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.write.write_all(line.as_bytes()).await.unwrap();
    }

    async fn request(&mut self, method: &str, mut params: Value) -> u64 {
        self.next += 1;
        if self.mcp == Mcp::New {
            params["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("2026-07-28");
            params["_meta"]["io.modelcontextprotocol/clientCapabilities"] = self.capabilities();
            params["_meta"]["io.modelcontextprotocol/clientInfo"] =
                json!({"name": "test", "version": "0"});
        }
        let id = self.next;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
        id
    }

    async fn receive(&mut self) -> Value {
        let mut line = String::new();
        let read = self.read.read_line(&mut line);
        let n = timeout(Duration::from_secs(20), read).await;
        assert!(n.expect("nothing came").unwrap() > 0, "the server hung up");
        serde_json::from_str(&line).unwrap()
    }

    /// Sends a call and returns the question it raises.
    async fn asked(&mut self, call: Value) -> Question {
        self.request("tools/call", call.clone()).await;
        self.question(call).await
    }

    async fn question(&mut self, call: Value) -> Question {
        let mut got = self.receive().await;
        let (mut params, key) = match self.mcp {
            Mcp::Old => {
                assert_eq!(got["method"], "elicitation/create", "{got}");
                (got["params"].take(), got["id"].take())
            }
            Mcp::New => {
                let r = &mut got["result"];
                assert_eq!(r["resultType"], "input_required", "{r}");
                let ask = &mut r["inputRequests"]["allow"];
                assert_eq!(ask["method"], "elicitation/create");
                (ask["params"].take(), r["requestState"].take())
            }
        };
        Question {
            text: params["message"].as_str().unwrap().into(),
            form: params["requestedSchema"].take(),
            key,
            call,
        }
    }

    async fn answer(&mut self, q: &Question, answer: &str) {
        let answer: Value = serde_json::from_str(answer).unwrap();
        match self.mcp {
            Mcp::Old => {
                self.send(json!({"jsonrpc": "2.0", "id": q.key, "result": answer}))
                    .await;
            }
            Mcp::New => {
                let mut again = q.call.clone();
                again["requestState"] = q.key.clone();
                again["inputResponses"] = json!({"allow": answer});
                self.request("tools/call", again).await;
            }
        }
    }

    /// The text of the call's result, and whether it is an error.
    async fn result(&mut self) -> (String, bool) {
        let got = self.receive().await;
        let r = &got["result"];
        let text = r["content"][0]["text"].as_str();
        let text = text.unwrap_or_else(|| panic!("no result: {got}"));
        (text.into(), r["isError"] == true)
    }

    fn keys(&self) -> Vec<String> {
        self.fake.keys()
    }

    fn world(&self, f: impl FnOnce(&mut World)) {
        f(&mut self.fake.0.lock().unwrap());
    }
}

const LONG: Duration = Duration::from_secs(60);

fn press(keys: &str) -> Value {
    json!({"name": "press_key", "arguments": {"keys": keys}})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_from_the_client_does_that_action_once() {
    for mcp in BOTH {
        let mut c = client(mcp, true, LONG).await;
        for n in 1..=2 {
            let q = c.asked(press("cmd+q")).await;
            for part in [
                "Quit “TextEdit” (keys “cmd+q”)",
                "In “TextEdit”, window “notes.txt”",
            ] {
                assert!(q.text.contains(part), "{mcp:?} {part}: {}", q.text);
            }
            // One yes or no box, which is all that a bridge to a phone can show.
            let form = json!({"type": "object", "required": ["allow"], "properties":
                {"allow": {"type": "boolean", "title": "Allow it"}}});
            assert_eq!(q.form, form, "{mcp:?}");
            assert_eq!(c.keys().len(), n - 1, "{mcp:?}: not before the answer");
            c.answer(&q, YES).await;
            let (text, error) = c.result().await;
            assert!(!error, "{mcp:?}: {text}");
            assert_eq!(c.keys(), vec!["command+q"; n], "{mcp:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn anything_but_a_ticked_yes_is_a_no() {
    let cases = [
        (r#"{"action": "decline"}"#, "did not allow"),
        (
            r#"{"action": "accept", "content": {"allow": false}}"#,
            "did not allow",
        ),
        (r#"{"action": "cancel"}"#, "closed without an answer"),
        (r#"{"action": "accept"}"#, "something else"),
        // A client that leaves out a box that is not ticked.
        (r#"{"action": "accept", "content": {}}"#, "did not allow"),
        (
            r#"{"action": "accept", "content": {"allow": "true"}}"#,
            "something else",
        ),
        (
            r#"{"action": "accept", "content": {"allow": 1}}"#,
            "something else",
        ),
        (
            r#"{"action": "accept", "content": {"allow": true, "deny": true}}"#,
            "something else",
        ),
        (
            r#"{"action": "decline", "content": {"allow": true}}"#,
            "did not allow",
        ),
        (r#"{"allow": true}"#, ""),
        ("true", ""),
    ];
    for mcp in BOTH {
        for (answer, why) in cases {
            let mut c = client(mcp, true, LONG).await;
            let q = c.asked(press("cmd+q")).await;
            c.answer(&q, answer).await;
            let (text, error) = c.result().await;
            assert!(error && text.contains(why), "{mcp:?} {answer}: {text}");
            assert!(text.contains("cmd+q"), "{mcp:?} {answer}: {text}");
            assert!(c.keys().is_empty(), "{mcp:?} {answer}");
        }
        // An error instead of an answer.
        if mcp == Mcp::Old {
            let mut c = client(mcp, true, LONG).await;
            let q = c.asked(press("cmd+q")).await;
            let e = json!({"code": -32601, "message": "no such method"});
            c.send(json!({"jsonrpc": "2.0", "id": q.key, "error": e}))
                .await;
            let (text, error) = c.result().await;
            assert!(error && text.contains("answered with an error"), "{text}");
            assert!(c.keys().is_empty());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_answer_in_time_is_a_no_and_a_late_yes_does_nothing() {
    for mcp in BOTH {
        let mut c = client(mcp, true, Duration::from_millis(400)).await;
        let q = c.asked(press("cmd+q")).await;
        if mcp == Mcp::Old {
            // The question is withdrawn, so that it does not stay open on somebody's phone.
            let got = c.receive().await;
            assert_eq!(got["method"], "notifications/cancelled", "{got}");
            assert_eq!(got["params"]["requestId"], q.key);
            let (text, error) = c.result().await;
            assert!(error && text.contains("nobody answered within"), "{text}");
            c.answer(&q, YES).await;
        } else {
            tokio::time::sleep(Duration::from_millis(700)).await;
            c.answer(&q, YES).await;
            let (text, error) = c.result().await;
            assert!(error && text.contains("nobody answered within"), "{text}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(c.keys().is_empty(), "{mcp:?}");
        // Nothing goes on without a yes, risky or not, and after three questions that nobody
        // answers no more of them are sent.
        for left in [true, true, false] {
            c.request("tools/call", press("a")).await;
            if left {
                let q = c.question(press("a")).await;
                assert!(q.text.contains("did not answer in time"), "{}", q.text);
                if mcp == Mcp::Old {
                    c.receive().await;
                } else {
                    tokio::time::sleep(Duration::from_millis(700)).await;
                    c.answer(&q, YES).await;
                }
            }
            let (text, error) = c.result().await;
            assert!(error && text.starts_with("Paused"), "{mcp:?}: {text}");
        }
        assert!(c.keys().is_empty(), "{mcp:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_cannot_ask_gets_a_clear_no() {
    for mcp in BOTH {
        let mut c = client(mcp, false, LONG).await;
        c.request("tools/call", press("cmd+q")).await;
        let (text, error) = c.result().await;
        let says = text.contains("cannot put a question to its user");
        assert!(error && says && text.contains("cmd+q"), "{mcp:?}: {text}");
        assert!(!text.contains("did not allow"), "nobody said no: {text}");
        assert!(c.keys().is_empty(), "{mcp:?}");
        // What needs no yes still goes through.
        c.request("tools/call", press("cmd+s")).await;
        assert!(!c.result().await.1);
        assert_eq!(c.keys(), ["command+s"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_goes_away_leaves_nothing_behind() {
    for mcp in BOTH {
        let mut c = client(mcp, true, LONG).await;
        c.asked(press("cmd+q")).await;
        let Client {
            fake,
            read,
            write,
            served,
            ..
        } = c;
        drop((read, write));
        timeout(Duration::from_secs(5), served)
            .await
            .expect("the server ends with its client")
            .unwrap();
        // The call that waited has ended as well: nothing else holds the desktop.
        let t0 = Instant::now();
        while Arc::strong_count(&fake) > 1 {
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "{mcp:?}: still there"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(fake.keys().is_empty(), "{mcp:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_call_does_nothing_whatever_the_answer() {
    let mut c = client(Mcp::Old, true, LONG).await;
    let q = c.asked(press("cmd+q")).await;
    let id = c.next;
    c.send(
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": id, "reason": "Esc"}}),
    )
    .await;
    let got = c.receive().await;
    assert_eq!(got["method"], "notifications/cancelled", "{got}");
    c.answer(&q, YES).await;
    // It was not a no: the next action needs no permission to go on.
    c.request("tools/call", press("cmd+s")).await;
    let (text, error) = loop {
        let got = c.receive().await;
        if got["id"] == c.next {
            let text = got["result"]["content"][0]["text"].to_string();
            break (text, got["result"]["isError"] == true);
        }
    };
    assert!(!error, "{text}");
    assert_eq!(c.keys(), ["command+s"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_to_a_screen_that_changed_does_nothing() {
    for mcp in BOTH {
        let mut c = client(mcp, true, LONG).await;
        let q = c.asked(press("cmd+q")).await;
        c.world(|w| w.title = "another.txt".into());
        c.answer(&q, YES).await;
        let (text, error) = c.result().await;
        assert!(error && text.contains("another window"), "{mcp:?}: {text}");
        assert!(c.keys().is_empty(), "{mcp:?}");
        // It is not a no either: asked again, about what is there now.
        let q = c.asked(press("cmd+q")).await;
        assert!(q.text.contains("“another.txt”"), "{}", q.text);
        c.answer(&q, YES).await;
        assert!(!c.result().await.1);
        assert_eq!(c.keys().len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn after_somebody_took_the_mouse_a_yes_lets_it_look_not_act() {
    for mcp in BOTH {
        let mut c = client(mcp, true, LONG).await;
        c.request("tools/call", press("a")).await;
        assert!(!c.result().await.1);
        c.world(|w| w.mouse = (150.0, 90.0));
        c.request("tools/call", press("b")).await;
        let (text, error) = c.result().await;
        assert!(error && text.starts_with("Stopped"), "{text}");
        let q = c.asked(press("c")).await;
        assert!(
            q.text.contains("Somebody, or something, moved"),
            "{}",
            q.text
        );
        c.answer(&q, YES).await;
        // "c" was planned for the screen of before.
        let (text, error) = c.result().await;
        assert!(error && text.contains("Take a screenshot"), "{text}");
        assert_eq!(c.keys(), ["a"], "{mcp:?}");
        c.request("tools/call", press("d")).await;
        assert!(!c.result().await.1);
        assert_eq!(c.keys(), ["a", "d"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn do_task_asks_through_the_client_too() {
    for mcp in BOTH {
        for yes in [true, false] {
            let mut c = client(mcp, true, LONG).await;
            let call = json!({"name": "do_task", "arguments": {"task": "quit it"}});
            let q = c.asked(call).await;
            assert!(
                q.text.contains("Quit “TextEdit” (keys “cmd+q”)"),
                "{}",
                q.text
            );
            let answer = if yes { YES } else { r#"{"action": "decline"}"# };
            c.answer(&q, answer).await;
            let (text, error) = c.result().await;
            assert_eq!(error, !yes, "{mcp:?}: {text}");
            assert_eq!(c.keys().len(), usize::from(yes), "{mcp:?}");
            if !yes {
                // Another task is not another way around the no.
                let q = c.asked(press("cmd+s")).await;
                assert!(q.text.contains("You did not allow this"), "{}", q.text);
                assert!(q.text.contains("cmd+q"), "{}", q.text);
            }
        }
    }
}

/// In 2026-07-28 what comes back is the client's word: the state is good for one answer, to the
/// question it came with.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_is_good_once_and_for_its_own_question() {
    let refused = |(text, error): (String, bool)| {
        assert!(error && text.starts_with("Refused"), "{text}");
    };
    let mut c = client(Mcp::New, true, LONG).await;
    // A yes that nobody was asked for: it is asked now.
    let mut call = press("cmd+q");
    call["inputResponses"] = json!({"allow": {"action": "accept", "content": {"allow": true}}});
    let q = c.asked(call).await;
    // A state that myDive never gave.
    let forged = Question {
        key: json!("00000000000000000000000000000000"),
        call: press("cmd+q"),
        text: String::new(),
        form: Value::Null,
    };
    c.answer(&forged, YES).await;
    refused(c.result().await);
    assert!(c.keys().is_empty());
    // The right one, and then the same again.
    let q = Question {
        call: press("cmd+q"),
        ..q
    };
    c.answer(&q, YES).await;
    assert!(!c.result().await.1);
    c.answer(&q, YES).await;
    refused(c.result().await);
    assert_eq!(c.keys().len(), 1);
    // With another action than the one asked about: neither is done, now or later.
    c.answer(&q, YES).await;
    let (text, error) = c.result().await;
    assert!(error && text.contains("used already"), "{text}");
    let q = c.asked(press("cmd+q")).await;
    for keys in ["cmd+option+esc", "cmd+q"] {
        let other = Question {
            call: press(keys),
            key: q.key.clone(),
            text: String::new(),
            form: Value::Null,
        };
        c.answer(&other, YES).await;
        refused(c.result().await);
    }
    assert_eq!(c.keys().len(), 1);
    // Back without an answer, to the question whether to go on.
    let q = c.asked(press("cmd+q")).await;
    assert!(q.text.contains("go on"), "{}", q.text);
    let mut again = press("cmd+q");
    again["requestState"] = q.key.clone();
    c.request("tools/call", again).await;
    let (text, error) = c.result().await;
    assert!(error && text.contains("without an answer"), "{text}");
    assert_eq!(c.keys().len(), 1);
}

/// Whatever else is changed on the way back, somebody said no.
#[tokio::test(flavor = "multi_thread")]
async fn a_no_with_another_action_is_still_a_no() {
    let mut c = client(Mcp::New, true, LONG).await;
    let q = c.asked(press("cmd+q")).await;
    let other = Question {
        call: press("a"),
        ..q
    };
    c.answer(&other, r#"{"action": "decline"}"#).await;
    let (text, error) = c.result().await;
    assert!(error && text.contains("did not allow"), "{text}");
    let q = c.asked(press("a")).await;
    assert!(q.text.contains("cmd+q"), "{}", q.text);
    assert!(c.keys().is_empty());
}

/// A phone must not ring for ever because its answers do not get through.
#[tokio::test(flavor = "multi_thread")]
async fn after_three_questions_without_an_answer_no_more_are_sent() {
    let odd = r#"{"action": "accept", "content": {"allow": "yes"}}"#;
    for mcp in BOTH {
        for answer in [odd, r#"{"action": "cancel"}"#] {
            let mut c = client(mcp, true, LONG).await;
            for _ in 0..3 {
                let q = c.asked(press("cmd+q")).await;
                c.answer(&q, answer).await;
                assert!(c.result().await.1);
            }
            c.request("tools/call", press("a")).await;
            let (text, error) = c.result().await;
            assert!(error && text.contains("3 questions in a row"), "{text}");
            assert!(c.keys().is_empty(), "{mcp:?}");
        }
    }
    // Calls given up count too, and a yes in between starts again.
    let mut c = client(Mcp::Old, true, LONG).await;
    for gives_up in [true, true, false, true, true, true] {
        let q = c.asked(press("cmd+q")).await;
        if !gives_up {
            c.answer(&q, YES).await;
            assert!(!c.result().await.1);
            continue;
        }
        c.send(
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": {"requestId": c.next, "reason": "Esc"}}),
        )
        .await;
        let got = c.receive().await;
        assert_eq!(got["method"], "notifications/cancelled", "{got}");
    }
    c.request("tools/call", press("a")).await;
    let text = loop {
        let got = c.receive().await;
        if got["id"] == c.next {
            break got["result"]["content"][0]["text"].to_string();
        }
    };
    assert!(text.contains("3 questions in a row"), "{text}");
    assert_eq!(c.keys().len(), 1);
}

/// The progress of a request must stop once it is answered: what follows goes with the next one.
#[tokio::test(flavor = "multi_thread")]
async fn progress_follows_the_request_that_is_open() {
    let mut c = client(Mcp::New, true, LONG).await;
    let mut call = json!({"name": "do_task", "arguments": {"task": "quit it"}});
    call["_meta"]["progressToken"] = json!("first");
    c.request("tools/call", call.clone()).await;
    let mut tokens = Vec::new();
    let mut state = Value::Null;
    loop {
        let got = c.receive().await;
        if got["method"] == "notifications/progress" {
            tokens.push(got["params"]["progressToken"].clone());
            continue;
        }
        let r = &got["result"];
        if r["resultType"] != "input_required" {
            assert!(r["isError"] != true, "{got}");
            break;
        }
        state = r["requestState"].clone();
        assert!(tokens.iter().all(|t| t == "first"), "{tokens:?}");
        tokens.clear();
        let mut again = call.clone();
        again["_meta"]["progressToken"] = json!("second");
        again["requestState"] = state.clone();
        again["inputResponses"] = json!({"allow": serde_json::from_str::<Value>(YES).unwrap()});
        c.request("tools/call", again).await;
    }
    assert!(state.is_string());
    assert!(
        !tokens.is_empty() && tokens.iter().all(|t| t == "second"),
        "{tokens:?}"
    );
}
