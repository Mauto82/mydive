//! Model vendors. A provider turns a task and screenshots into planned actions.
//!
//! - [`ollama::OllamaProvider`]: Ollama's `/api/chat` (local models or Ollama cloud), JSON
//!   constrained by a schema.
//! - [`openai::OpenAiProvider`]: OpenAI-compatible chat completions (OpenRouter, Google Gemini,
//!   LM Studio, vLLM...), same JSON protocol.
//! - [`anthropic::AnthropicProvider`]: Claude through the Messages API with an API key, same
//!   JSON protocol through structured outputs.
//!
//! Both speak the protocol in [`json_protocol`]; a provider with a native computer-use tool
//! (Claude) maps that tool's actions onto the same [`crate::Action`] type.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::Serialize;

use crate::action::{ActionResult, PlannedAction};
use crate::notice::Notice;
use crate::os::Os;
use crate::screen::Shot;

pub mod anthropic;
pub mod json_protocol;
pub mod ollama;
pub mod openai;

/// Busy or rate-limited answers worth asking again: Gemini's free tier answered 503 "high
/// demand" on 2 of 3 tasks (experiments section 46), and a run that stops there loses its steps.
const TRANSIENT: [u16; 5] = [429, 500, 502, 503, 529];
/// Waits before the 2nd, 3rd and 4th try; a Retry-After of up to a minute is followed instead.
const RETRY_WAITS: [u64; 3] = [2, 6, 15];

thread_local! {
    /// The kill switch of the run on this thread: see [`stoppable`].
    static STOP: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// Runs `f` with every request made in it, on this thread, given up as soon as `stop` is set: a
/// model once wrote for 150 seconds, and Stop waited for it (2026-12-28).
pub(crate) fn stoppable<R>(stop: Arc<AtomicBool>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Arc<AtomicBool>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            STOP.set(self.0.take());
        }
    }
    let _restore = Restore(STOP.replace(Some(stop)));
    f()
}

const STOP_EVERY: Duration = Duration::from_millis(100);

fn check_stop() -> Result<()> {
    let stopped = STOP.with_borrow(|s| s.as_ref().is_some_and(|s| s.load(Ordering::Relaxed)));
    anyhow::ensure!(!stopped, "stopped while waiting for the model");
    Ok(())
}

/// A wait that ends with an error when the run is stopped.
pub(crate) fn pause(wait: Duration) -> Result<()> {
    let end = Instant::now() + wait;
    loop {
        check_stop()?;
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(STOP_EVERY));
    }
}

type Answer = (reqwest::StatusCode, Option<u64>, String);

/// One request, on a thread of its own: a blocking read cannot be interrupted, so after a stop it
/// is left to end by itself and its answer is dropped.
fn send_once(req: reqwest::blocking::RequestBuilder, url: &str) -> Result<Answer> {
    use anyhow::Context;
    let (tx, rx) = mpsc::channel();
    let url = url.to_string();
    std::thread::spawn(move || {
        let answer = || -> Result<Answer> {
            let resp = req.send().with_context(|| format!("cannot reach {url}"))?;
            let status = resp.status();
            let after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|s| *s <= 60);
            Ok((status, after, resp.text()?))
        };
        let _ = tx.send(answer());
    });
    loop {
        check_stop()?;
        match rx.recv_timeout(STOP_EVERY) {
            Ok(answer) => return answer,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// Sends `req`, again after a pause when the vendor is busy, and returns the last status and body.
pub(crate) fn send_retrying(
    req: reqwest::blocking::RequestBuilder,
    url: &str,
) -> Result<(reqwest::StatusCode, String)> {
    use anyhow::Context;
    let mut waits = RETRY_WAITS.iter();
    loop {
        let attempt = req.try_clone().context("request cannot be repeated")?;
        let (status, after, text) = send_once(attempt, url)?;
        match waits.next() {
            Some(wait) if TRANSIENT.contains(&status.as_u16()) => {
                pause(Duration::from_secs(after.unwrap_or(*wait)))?;
            }
            _ => return Ok((status, text)),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
}

impl Usage {
    pub fn add(&mut self, other: &Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    /// The model planned actions or finished normally.
    Normal,
    /// The reply could not be parsed, even after retries.
    ParseError,
    /// The model or a safety classifier declined.
    Refusal,
    MaxTokens,
}

#[derive(Debug, Clone)]
pub struct Decision {
    pub actions: Vec<PlannedAction>,
    pub done: bool,
    /// The final answer when done; otherwise the model's note on the step, or its question when
    /// there are `options`.
    pub message: String,
    /// Ways the user can choose from: only after [`Provider::offer_choices`], and never with
    /// actions.
    pub options: Vec<String>,
    /// When `message` is myDive's own and not the model's (a refusal).
    pub notice: Option<Notice>,
    pub model_ms: f64,
    pub usage: Usage,
    pub stop: Stop,
    /// Extra requests the provider made for this decision (invalid JSON).
    pub retries: u32,
    /// Provider-specific timing, e.g. Ollama load / prompt / generation ms.
    pub timing: BTreeMap<String, u64>,
    /// What the requests for this decision cost, when the vendor reports it.
    pub cost_usd: f64,
}

impl Decision {
    pub fn failed(stop: Stop, message: String, model_ms: f64, usage: Usage) -> Self {
        Self {
            actions: Vec::new(),
            done: true,
            message,
            options: Vec::new(),
            notice: None,
            model_ms,
            usage,
            stop,
            retries: 0,
            timing: BTreeMap::new(),
            cost_usd: 0.0,
        }
    }
}

/// Where the work is, by the model's own account, when it works alone (RunOptions alone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Done,
    Advancing,
    Stuck,
}

/// The model taking stock.
#[derive(Debug, Clone)]
pub struct Progress {
    pub state: State,
    /// For the user: what is done and what is missing.
    pub summary: String,
    /// For the model itself, when the conversation starts over.
    pub notes: String,
    pub model_ms: f64,
    pub usage: Usage,
    pub cost_usd: f64,
    pub retries: u32,
}

pub trait Provider: Send {
    /// e.g. `ollama:glm-5.4:cloud`; goes into logs and results.
    fn label(&self) -> String;
    /// Before [`Provider::start`]: the model may ask the user to choose between ways to go on.
    fn offer_choices(&mut self) {}
    /// What the user chose, and the screen now.
    fn chosen(&mut self, _picked: &str, _shot: &Shot) -> Result<Decision> {
        anyhow::bail!("this provider offers no choices")
    }
    /// The first request: the system the model drives, the task, the user's instructions (a
    /// profile) if any, the screen.
    fn start(
        &mut self,
        os: &Os,
        task: &str,
        instructions: Option<&str>,
        shot: &Shot,
    ) -> Result<Decision>;
    /// Report what the last batch did; `shot` is the screen after it, or `None` when the batch
    /// ended with an image of its own (screenshot or zoom) among the results.
    fn step(&mut self, results: &[ActionResult], shot: Option<&Shot>) -> Result<Decision>;
    /// The model said done: show it the current screen and ask it to check every requirement.
    fn verify(&mut self, task: &str, shot: &Shot) -> Result<Decision>;
    /// The run reached its step limit: show the model the current screen and ask whether the
    /// task is done. Its last planned actions were not run.
    fn at_limit(&mut self, task: &str, shot: &Shot) -> Result<Decision>;
    /// Working alone: ask where the work is, before the conversation gets too long. Its last
    /// planned actions were not run. `before` is the summary of the last time.
    fn progress(&mut self, task: &str, before: Option<&str>, shot: &Shot) -> Result<Progress>;
    /// Start the conversation over: the rules, the task and the notes of the last
    /// [`Provider::progress`], without the steps so far. `stuck`: the work was not advancing.
    fn start_over(
        &mut self,
        progress: &Progress,
        steps: u32,
        stuck: bool,
        shot: &Shot,
    ) -> Result<Decision>;
    /// Where the screenshots are processed, shown to the user (data residency).
    fn data_location(&self) -> Notice;
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// A server that answers each connection with the next canned response.
    fn serve(responses: Vec<&'static str>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for r in responses {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let _ = s.write_all(r.as_bytes());
            }
        });
        url
    }

    #[test]
    fn a_busy_vendor_is_asked_again_and_an_error_is_not() {
        let url = serve(vec![
            "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 0\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy",
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
        ]);
        let http = reqwest::blocking::Client::new();
        let (status, body) = send_retrying(http.post(&url).body("{}"), &url).unwrap();
        assert_eq!((status.as_u16(), body.as_str()), (200, "ok"));

        let url = serve(vec![
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 3\r\nConnection: close\r\n\r\nkey",
        ]);
        let (status, _) = send_retrying(http.post(&url).body("{}"), &url).unwrap();
        assert_eq!(status.as_u16(), 401);
    }

    #[test]
    fn a_stop_does_not_wait_for_the_answer() {
        // Accepts and never answers, like a model that keeps writing.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let pressed = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            pressed.store(true, Ordering::Relaxed);
        });
        let t0 = Instant::now();
        let http = reqwest::blocking::Client::new();
        let answer = stoppable(stop.clone(), || {
            send_retrying(http.post(&url).body("{}"), &url)
        });
        assert!(answer.is_err() && t0.elapsed() < Duration::from_secs(3));
        assert!(stoppable(stop, || pause(Duration::from_secs(60))).is_err());
        // Only for that run: the next one on this thread is not stopped.
        assert!(pause(Duration::ZERO).is_ok());
    }
}
