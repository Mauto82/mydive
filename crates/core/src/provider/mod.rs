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
use crate::screen::Shot;

pub mod anthropic;
pub mod json_protocol;
pub mod ollama;
pub mod openai;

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
            model_ms,
            usage,
            stop,
            retries: 0,
            timing: BTreeMap::new(),
            cost_usd: 0.0,
        }
    }
}

pub trait Provider: Send {
    /// e.g. `ollama:glm-5.4:cloud`; goes into logs and results.
    fn label(&self) -> String;
    /// The first request: the task, the user's instructions (a profile) if any, the screen.
    fn start(&mut self, task: &str, instructions: Option<&str>, shot: &Shot) -> Result<Decision>;
    /// Report what the last batch did; `shot` is the screen after it, or `None` when the batch
    /// ended with an image of its own (screenshot or zoom) among the results.
    fn step(&mut self, results: &[ActionResult], shot: Option<&Shot>) -> Result<Decision>;
    /// The model said done: show it the current screen and ask it to check every requirement.
    fn verify(&mut self, task: &str, shot: &Shot) -> Result<Decision>;
    /// The run reached its step limit: show the model the current screen and ask whether the
    /// task is done. Its last planned actions were not run.
    fn at_limit(&mut self, task: &str, shot: &Shot) -> Result<Decision>;
    /// Where the screenshots are processed, shown to the user (data residency).
    fn data_location(&self) -> String;
}
