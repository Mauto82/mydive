//! A model that costs nothing: answers Ollama's own calls on this machine, with what a test tells it
//! to do, and keeps what it was shown.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use image::RgbaImage;
use mydive_core::platform::Platform;
use mydive_windows::WindowsPlatform;
use serde_json::{Value, json};

/// What the model was asked: the latest words, and the picture with them.
pub struct Asked {
    pub text: String,
    pub picture: Option<RgbaImage>,
    /// The screen as the user has it then, myDive's windows and all.
    pub screen: RgbaImage,
}

#[derive(Default)]
struct Script {
    /// The next answers, each a list of actions; after them the task is done.
    steps: std::collections::VecDeque<Value>,
    forever: Option<Value>,
    asked: Vec<Asked>,
}

#[derive(Clone)]
pub struct Model(Arc<Mutex<Script>>);

impl Model {
    /// At the address the settings have until they are changed.
    pub fn start() -> Self {
        static ONE: OnceLock<Model> = OnceLock::new();
        ONE.get_or_init(Self::listen).clone()
    }

    fn listen() -> Self {
        let model = Self(Arc::default());
        let listener = TcpListener::bind("127.0.0.1:11434").unwrap();
        let answering = model.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let model = answering.clone();
                std::thread::spawn(move || model.serve(stream));
            }
        });
        model
    }

    /// The actions of each step of the next task.
    pub fn will(&self, steps: impl IntoIterator<Item = Value>) {
        let mut script = self.0.lock().unwrap();
        script.steps = steps.into_iter().collect();
        script.forever = None;
        script.asked.clear();
    }

    /// The same actions at every step, never done.
    pub fn never_ends(&self, actions: Value) {
        self.will([]);
        self.0.lock().unwrap().forever = Some(actions);
    }

    pub fn times(&self) -> usize {
        self.0.lock().unwrap().asked.len()
    }

    pub fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut self.0.lock().unwrap().asked)
    }

    fn serve(&self, stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut stream = stream;
        while let Some(body) = body(&mut reader) {
            let reply = if body["messages"].is_array() {
                self.reply(&body)
            } else {
                json!({})
            };
            let text = reply.to_string();
            let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: ";
            if write!(stream, "{head}{}\r\n\r\n{text}", text.len()).is_err() {
                return;
            }
        }
    }

    fn reply(&self, body: &Value) -> Value {
        let last = body["messages"].as_array().unwrap().last().unwrap();
        let text = last["content"].as_str().unwrap_or_default().to_string();
        let picture = last["images"][0].as_str().map(|p| {
            let bytes = B64.decode(p).unwrap();
            image::load_from_memory(&bytes).unwrap().to_rgba8()
        });
        let screen = WindowsPlatform::new().capture().unwrap();
        let mut script = self.0.lock().unwrap();
        script.asked.push(Asked {
            text,
            picture,
            screen,
        });
        let step = script.steps.pop_front().or_else(|| script.forever.clone());
        let answer = match step {
            Some(actions) => {
                json!({"observation": "as planned", "actions": actions, "done": false, "message": ""})
            }
            None => {
                json!({"observation": "as planned", "actions": [], "done": true, "message": "It is all done"})
            }
        };
        json!({"message": {"content": answer.to_string()}, "done_reason": "stop"})
    }
}

/// The body of the next request; none when the caller has left.
fn body(reader: &mut BufReader<TcpStream>) -> Option<Value> {
    let mut len = 0;
    let mut started = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim().to_lowercase();
        if let Some(n) = line.strip_prefix("content-length:") {
            len = n.trim().parse().ok()?;
        }
        if line.is_empty() && started {
            break;
        }
        started = true;
    }
    let mut buf = vec![0; len];
    reader.read_exact(&mut buf).ok()?;
    Some(serde_json::from_slice(&buf).unwrap_or(Value::Null))
}
