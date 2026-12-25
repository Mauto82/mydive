//! Claude's connection, with this test in Claude's place: it starts the relay, `mydive-app mcp`, as
//! Claude does.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use mydive_core::platform::Platform;
use mydive_windows::WindowsPlatform;
use serde_json::{Value, json};

use crate::{Found, ORB, Orb, exe, orb_drawn, orb_in, picture, start, visible, wait, window};

struct Claude {
    relay: Child,
    to: Option<ChildStdin>,
    from: Receiver<String>,
}

fn read(out: ChildStdout) -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    rx
}

impl Claude {
    fn start() -> Self {
        let mut relay = Command::new(exe())
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut claude = Self {
            to: relay.stdin.take(),
            from: read(relay.stdout.take().unwrap()),
            relay,
        };
        claude.send(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}}}),
        );
        claude
    }

    fn send(&mut self, message: Value) {
        // An error when the app has closed the connection: the answer that is not there tells it.
        let _ = writeln!(self.to.as_mut().unwrap(), "{message}");
    }

    fn answer(&self, secs: u64) -> Option<Value> {
        let line = self.from.recv_timeout(Duration::from_secs(secs)).ok()?;
        Some(serde_json::from_str(&line).unwrap())
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}}));
        self.answer(60).expect("no answer")["result"].take()
    }

    /// Claude leaves: the relay ends by itself.
    fn leave(mut self) {
        self.to = None;
        wait("the relay's end", || self.relay.try_wait().unwrap());
    }

    fn refused(mut self) {
        assert_eq!(self.answer(20), None);
        wait("the relay's end", || self.relay.try_wait().unwrap());
    }
}

impl Drop for Claude {
    fn drop(&mut self) {
        let _ = self.relay.kill();
        let _ = self.relay.wait();
    }
}

#[test]
#[ignore = "takes over the desktop"]
fn through_the_app() {
    let desk = WindowsPlatform::new();

    // A no closes the connection, and the same program does not ask again.
    let app = start();
    let orb = app.ready();
    let claude = Claude::start();
    let asks = orb.wait_for("Needs you");
    picture(&desk, "claude-asks");
    assert!(asks.contains("wants to use this PC"), "{asks}");
    orb.press("Deny");
    claude.refused();
    Claude::start().refused();
    drop(app);

    // Claude's program opens the app when it is not open. The question comes again, and a yes
    // lets it look and act.
    let mut claude = Claude::start();
    let (window, pid) = wait("the app the relay opened", || {
        window(ORB, |_| true).filter(|(h, _)| visible(*h))
    });
    let _app = Found(pid);
    std::thread::sleep(Duration::from_secs(3));
    let orb = Orb::new(window);
    let at = orb.center();
    orb.wait_for("Needs you");
    orb.press("Allow");
    let hello = claude.answer(20).expect("no answer to initialize");
    assert!(hello["result"]["serverInfo"].is_object(), "{hello}");
    claude.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let opened = claude.call("open_app", json!({"name": "Notepad"}));
    println!("  {}", opened["content"][0]["text"]);
    let seen = claude.call("screenshot", json!({}));
    let content = seen["content"].as_array().unwrap();
    let data = content.iter().find_map(|c| c["data"].as_str()).unwrap();
    let img = image::load_from_memory(&B64.decode(data).unwrap()).unwrap();
    let img = img.to_rgba8();
    let dir = std::path::PathBuf::from(std::env::var("MYDIVE_DESKTOP_TEST").unwrap());
    img.save(dir.join("model-claude.png")).unwrap();
    let scale = img.width() as f64 / desk.screen_size().unwrap().0;
    let to = |v: i32| (v as f64 * scale).round() as i32;
    assert!(orb_drawn(&desk, at.0, at.1), "it is on the user's screen");
    assert!(!orb_in(&img, to(at.0), to(at.1)), "Claude sees the orb");

    // The emergency stop: Claude's next action waits for the user, and so does a new connection.
    desk.key_combo(&["ctrl".into(), "option".into(), "esc".into()])
        .unwrap();
    std::thread::sleep(Duration::from_secs(1));
    claude.leave();
    let mut claude = Claude::start();
    assert!(claude.answer(20).is_some(), "allowed once, asked again");
    claude.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    claude.send(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "type_text", "arguments": {"text": "x"}}}));
    let asks = orb.wait_for("Needs you");
    picture(&desk, "claude-stopped");
    assert!(asks.contains("Ctrl+Alt+Esc"), "{asks}");
    orb.press("Stop");
    let refused = claude.answer(30).expect("no answer after the stop");
    println!(
        "  after the stop: {}",
        refused["result"]["content"][0]["text"]
    );
    assert_eq!(refused["result"]["isError"], json!(true), "{refused}");
}
