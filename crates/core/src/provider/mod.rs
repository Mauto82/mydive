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

use std::collections::BTreeMap;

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

/// Sends `req`, again after a pause when the vendor is busy, and returns the last status and body.
pub(crate) fn send_retrying(
    req: reqwest::blocking::RequestBuilder,
    url: &str,
) -> Result<(reqwest::StatusCode, String)> {
    use anyhow::Context;
    let mut waits = RETRY_WAITS.iter();
    loop {
        let attempt = req.try_clone().context("request cannot be repeated")?;
        let resp = attempt
            .send()
            .with_context(|| format!("cannot reach {url}"))?;
        let status = resp.status();
        let after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|s| *s <= 60);
        let text = resp.text()?;
        match waits.next() {
            Some(wait) if TRANSIENT.contains(&status.as_u16()) => {
                std::thread::sleep(std::time::Duration::from_secs(after.unwrap_or(*wait)));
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
    /// The final answer when done; otherwise the model's note on the step.
    pub message: String,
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
}
