//! OpenAI-compatible chat completions: OpenRouter (one key, many models, EU-only endpoint),
//! LM Studio, vLLM, Groq. Same JSON protocol as Ollama, sent as `response_format: json_schema`.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::action::ActionResult;
use crate::notice::{self, Notice};
use crate::os::Os;
use crate::provider::json_protocol::{JsonAgent, Msg, Reply, Role, Transport};
use crate::provider::{Decision, Progress, Provider, Usage, send_retrying};
use crate::screen::Shot;

pub const OPENROUTER: &str = "https://openrouter.ai/api/v1";
/// Requests processed and routed only within the EU/EEA, UK and Switzerland (Business and
/// Enterprise plans; not every model is available there).
pub const OPENROUTER_EU: &str = "https://eu.openrouter.ai/api/v1";
/// Google's OpenAI-compatible endpoint for the Gemini API.
pub const GEMINI: &str = "https://generativelanguage.googleapis.com/v1beta/openai";
/// The model in Google's OpenAI-compatibility examples (December 2026).
pub const GEMINI_DEFAULT_MODEL: &str = "gemini-helium";

/// Where a script can be written, as for Ollama: 2048 tokens are half of one.
const SCRIPT_TOKENS: u32 = 8192;

#[derive(Clone)]
pub struct OpenAiConfig {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub max_tokens: u32,
}

impl std::fmt::Debug for OpenAiConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the key.
        f.debug_struct("OpenAiConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<set>"))
            .field("model", &self.model)
            .finish()
    }
}

impl OpenAiConfig {
    pub fn openrouter(model: impl Into<String>, api_key: String, eu_only: bool) -> Self {
        Self {
            base_url: if eu_only { OPENROUTER_EU } else { OPENROUTER }.into(),
            api_key: Some(api_key),
            model: model.into(),
            max_tokens: 2048,
        }
    }

    pub fn gemini(model: impl Into<String>, api_key: String) -> Self {
        Self {
            base_url: GEMINI.into(),
            api_key: Some(api_key),
            model: model.into(),
            max_tokens: 2048,
        }
    }

    fn is_gemini(&self) -> bool {
        self.base_url.contains("generativelanguage.googleapis.com")
    }

    fn is_openrouter(&self) -> bool {
        self.base_url.contains("openrouter.ai")
    }
}

pub struct OpenAiTransport {
    cfg: OpenAiConfig,
    http: reqwest::blocking::Client,
    script: bool,
}

impl OpenAiTransport {
    pub fn new(cfg: OpenAiConfig) -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(300))
            .build()?;
        Ok(Self {
            cfg,
            http,
            script: false,
        })
    }
}

impl OpenAiTransport {
    fn max_tokens(&self) -> u32 {
        match self.script {
            true => self.cfg.max_tokens.max(SCRIPT_TOKENS),
            false => self.cfg.max_tokens,
        }
    }
}

impl Transport for OpenAiTransport {
    fn expect_script(&mut self, yes: bool) {
        self.script = yes;
    }

    fn send(&mut self, messages: &[Msg], schema: &Value, temperature: f32) -> Result<Reply> {
        let messages: Vec<Value> = messages
            .iter()
            .map(|m| match (m.role, &m.image) {
                (Role::User, Some(shot)) => json!({"role": "user", "content": [
                    {"type": "text", "text": m.text},
                    {"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", shot.format.mime(), B64.encode(shot.data.as_slice()))}},
                ]}),
                (role, _) => json!({"role": match role {
                    Role::System => "system", Role::User => "user", Role::Assistant => "assistant",
                }, "content": m.text}),
            })
            .collect();
        let mut body = json!({
            "model": self.cfg.model,
            "messages": messages,
            "temperature": temperature,
            "max_tokens": self.max_tokens(),
            "response_format": {"type": "json_schema", "json_schema": {"name": "mydive_step", "schema": schema}},
        });
        if self.cfg.is_openrouter() {
            body["usage"] = json!({"include": true}); // reply carries the cost in USD
        }
        let url = format!(
            "{}/chat/completions",
            self.cfg.base_url.trim_end_matches('/')
        );
        let mut req = self.http.post(&url).json(&body);
        if let Some(key) = &self.cfg.api_key {
            req = req.bearer_auth(key);
        }
        if self.cfg.is_openrouter() {
            req = req.header("X-Title", "mydive");
        }
        let (status, text) = send_retrying(req, &url)?;
        if !status.is_success() {
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                .unwrap_or(text);
            bail!("{} {status}: {msg}", self.cfg.base_url);
        }
        let v: Value = serde_json::from_str(&text).context("reply is not JSON")?;
        let choice = &v["choices"][0];
        let finish = choice["finish_reason"].as_str().unwrap_or("");
        let refusal = choice["message"]["refusal"]
            .as_str()
            .map(Notice::raw)
            .or_else(|| (finish == "content_filter").then(|| notice::CONTENT_FILTER.plain()));
        Ok(Reply {
            content: choice["message"]["content"]
                .as_str()
                .unwrap_or("")
                .to_string(),
            usage: Usage {
                input_tokens: v["usage"]["prompt_tokens"].as_u64().unwrap_or(0),
                output_tokens: v["usage"]["completion_tokens"].as_u64().unwrap_or(0),
                cache_read_tokens: v["usage"]["prompt_tokens_details"]["cached_tokens"]
                    .as_u64()
                    .unwrap_or(0),
            },
            timing: BTreeMap::new(),
            cost_usd: v["usage"]["cost"].as_f64().unwrap_or(0.0),
            refusal,
            truncated: finish == "length",
        })
    }
}

pub struct OpenAiProvider {
    cfg: OpenAiConfig,
    agent: JsonAgent<OpenAiTransport>,
}

impl OpenAiProvider {
    pub fn new(cfg: OpenAiConfig) -> Result<Self> {
        Ok(Self {
            agent: JsonAgent::new(OpenAiTransport::new(cfg.clone())?),
            cfg,
        })
    }
}

impl Provider for OpenAiProvider {
    fn label(&self) -> String {
        let vendor = if self.cfg.is_openrouter() {
            "openrouter"
        } else if self.cfg.is_gemini() {
            "google"
        } else {
            "openai-compat"
        };
        format!("{vendor}:{}", self.cfg.model)
    }

    fn start(
        &mut self,
        os: &Os,
        task: &str,
        instructions: Option<&str>,
        shot: &Shot,
    ) -> Result<Decision> {
        self.agent.start(os, task, instructions, shot)
    }

    fn step(&mut self, results: &[ActionResult], shot: Option<&Shot>) -> Result<Decision> {
        self.agent.step(results, shot)
    }

    fn offer_choices(&mut self) {
        self.agent.choices = true;
    }

    fn chosen(&mut self, picked: &str, shot: &Shot) -> Result<Decision> {
        self.agent.chosen(picked, shot)
    }

    fn verify(&mut self, task: &str, shot: &Shot) -> Result<Decision> {
        self.agent.verify(task, shot)
    }

    fn at_limit(&mut self, task: &str, shot: &Shot) -> Result<Decision> {
        self.agent.at_limit(task, shot)
    }

    fn progress(&mut self, task: &str, before: Option<&str>, shot: &Shot) -> Result<Progress> {
        self.agent.progress(task, before, shot)
    }

    fn start_over(
        &mut self,
        progress: &Progress,
        steps: u32,
        stuck: bool,
        shot: &Shot,
    ) -> Result<Decision> {
        self.agent.start_over(progress, steps, stuck, shot)
    }

    fn data_location(&self) -> Notice {
        if self.cfg.base_url.starts_with(OPENROUTER_EU) {
            notice::AT_OPENROUTER_EU.plain()
        } else if self.cfg.is_openrouter() {
            notice::AT_OPENROUTER.plain()
        } else if self.cfg.is_gemini() {
            notice::AT_GOOGLE.plain()
        } else {
            notice::AT_SERVER.with(&[("url", &self.cfg.base_url)])
        }
    }
}
