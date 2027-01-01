//! Claude through the Anthropic Messages API, with an API key. It speaks the same JSON protocol as
//! the other providers (one screenshot per turn, one JSON object back), constrained by
//! `output_config.format`, not Claude's native computer-use tool: one loop for every vendor.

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

pub const ANTHROPIC: &str = "https://api.anthropic.com/v1";
/// The Messages API version. It refuses sampling parameters (temperature) on every model.
const API_VERSION: &str = "2026-10-21";
/// On a safety classifier's decline the API runs the same request again on a fallback model.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";

#[derive(Clone)]
pub struct AnthropicConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    /// Thinking counts against it, so it is larger than the other providers' 2048.
    pub max_tokens: u32,
}

impl std::fmt::Debug for AnthropicConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the key.
        f.debug_struct("AnthropicConfig")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .finish()
    }
}

impl AnthropicConfig {
    pub fn new(model: impl Into<String>, api_key: String) -> Self {
        Self {
            base_url: ANTHROPIC.into(),
            api_key,
            model: model.into(),
            max_tokens: 16000,
        }
    }
}

/// Structured outputs need `additionalProperties: false` on every object of the schema.
fn closed(schema: &Value) -> Value {
    match schema {
        Value::Object(map) => {
            let mut out: serde_json::Map<String, Value> =
                map.iter().map(|(k, v)| (k.clone(), closed(v))).collect();
            if map.get("type").and_then(Value::as_str) == Some("object") {
                out.insert("additionalProperties".into(), Value::Bool(false));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(closed).collect()),
        other => other.clone(),
    }
}

/// The request body: the system prompt apart, the turns in order, two turns of the same role
/// merged (the API wants them alternating).
fn body(cfg: &AnthropicConfig, messages: &[Msg], schema: &Value) -> Value {
    let system: Vec<&str> = messages
        .iter()
        .filter(|m| m.role == Role::System)
        .map(|m| m.text.as_str())
        .collect();
    let mut turns: Vec<Value> = Vec::new();
    for m in messages.iter().filter(|m| m.role != Role::System) {
        let role = if m.role == Role::User {
            "user"
        } else {
            "assistant"
        };
        let mut blocks = vec![json!({"type": "text", "text": m.text})];
        if let Some(shot) = &m.image {
            blocks.push(json!({"type": "image", "source": {
                "type": "base64",
                "media_type": shot.format.mime(),
                "data": B64.encode(shot.data.as_slice()),
            }}));
        }
        match turns.last_mut() {
            Some(last) if last["role"] == role => {
                if let Some(content) = last["content"].as_array_mut() {
                    content.extend(blocks);
                }
            }
            _ => turns.push(json!({"role": role, "content": blocks})),
        }
    }
    json!({
        "model": cfg.model,
        "max_tokens": cfg.max_tokens,
        "system": system.join("\n\n"),
        "messages": turns,
        "output_config": {
            "effort": "medium",
            "format": {"type": "json_schema", "schema": closed(schema)},
        },
        // The system prompt and the turns so far are cached; each step adds one screenshot.
        "cache_control": {"type": "ephemeral"},
        "fallbacks": "default",
    })
}

/// The reply's text blocks (thinking blocks left out), and how it stopped.
fn reply(v: &Value) -> Reply {
    let content: String = v["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect()
        })
        .unwrap_or_default();
    let stop = v["stop_reason"].as_str().unwrap_or("");
    let usage = &v["usage"];
    Reply {
        content,
        usage: Usage {
            input_tokens: usage["input_tokens"].as_u64().unwrap_or(0)
                + usage["cache_creation_input_tokens"].as_u64().unwrap_or(0),
            output_tokens: usage["output_tokens"].as_u64().unwrap_or(0),
            cache_read_tokens: usage["cache_read_input_tokens"].as_u64().unwrap_or(0),
        },
        timing: BTreeMap::new(),
        cost_usd: 0.0,
        refusal: (stop == "refusal").then(|| {
            let why = v["stop_details"]["category"].as_str();
            let why = why.map(|c| format!(" ({c})")).unwrap_or_default();
            notice::CLAUDE_DECLINED.with(&[("why", &why)])
        }),
        truncated: stop == "max_tokens",
    }
}

pub struct AnthropicTransport {
    cfg: AnthropicConfig,
    http: reqwest::blocking::Client,
}

impl AnthropicTransport {
    pub fn new(cfg: AnthropicConfig) -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(300))
            .build()?;
        Ok(Self { cfg, http })
    }
}

impl Transport for AnthropicTransport {
    /// `temperature` is not sent: this API version refuses sampling parameters. The protocol's
    /// retry at 0.3 then differs only by the dropped bad replies.
    fn send(&mut self, messages: &[Msg], schema: &Value, _temperature: f32) -> Result<Reply> {
        let url = format!("{}/messages", self.cfg.base_url.trim_end_matches('/'));
        let req = self
            .http
            .post(&url)
            .header("x-api-key", &self.cfg.api_key)
            .header("anthropic-version", API_VERSION)
            .header("anthropic-beta", FALLBACK_BETA)
            .json(&body(&self.cfg, messages, schema));
        let (status, text) = send_retrying(req, &url)?;
        if !status.is_success() {
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                .unwrap_or(text);
            bail!("Anthropic {status}: {msg}");
        }
        let v: Value = serde_json::from_str(&text).context("reply is not JSON")?;
        Ok(reply(&v))
    }
}

pub struct AnthropicProvider {
    cfg: AnthropicConfig,
    agent: JsonAgent<AnthropicTransport>,
}

impl AnthropicProvider {
    pub fn new(cfg: AnthropicConfig) -> Result<Self> {
        Ok(Self {
            agent: JsonAgent::new(AnthropicTransport::new(cfg.clone())?),
            cfg,
        })
    }
}

impl Provider for AnthropicProvider {
    fn label(&self) -> String {
        format!("anthropic:{}", self.cfg.model)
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
        notice::AT_ANTHROPIC.plain()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os::TEST_OS;
    use crate::provider::json_protocol::schema;

    #[test]
    fn every_object_in_the_schema_is_closed() {
        let s = closed(&schema(&TEST_OS, true));
        assert_eq!(s["additionalProperties"], false);
        assert_eq!(
            s["properties"]["actions"]["items"]["additionalProperties"],
            false
        );
        // Arrays and strings are left as they are.
        assert!(
            s["properties"]["actions"]
                .get("additionalProperties")
                .is_none()
        );
    }

    #[test]
    fn turns_alternate_and_the_system_prompt_goes_apart() {
        let msgs = [
            Msg {
                role: Role::System,
                text: "rules".into(),
                image: None,
                controls_at: None,
            },
            Msg {
                role: Role::User,
                text: "task".into(),
                image: None,
                controls_at: None,
            },
            Msg {
                role: Role::User,
                text: "more".into(),
                image: None,
                controls_at: None,
            },
            Msg {
                role: Role::Assistant,
                text: "{}".into(),
                image: None,
                controls_at: None,
            },
        ];
        let b = body(
            &AnthropicConfig::new(DEFAULT_MODEL, "k".into()),
            &msgs,
            &schema(&TEST_OS, true),
        );
        assert_eq!(b["system"], "rules");
        let turns = b["messages"].as_array().unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0]["role"], "user");
        assert_eq!(turns[0]["content"].as_array().unwrap().len(), 2);
        assert_eq!(turns[1]["role"], "assistant");
        assert!(b.get("temperature").is_none());
    }

    #[test]
    fn the_reply_is_its_text_blocks_and_a_refusal_is_said() {
        let v = json!({
            "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": "{\"done\": true}"}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 10, "cache_creation_input_tokens": 5, "cache_read_input_tokens": 100, "output_tokens": 7},
        });
        let r = reply(&v);
        assert_eq!(r.content, "{\"done\": true}");
        assert_eq!((r.usage.input_tokens, r.usage.cache_read_tokens), (15, 100));
        assert!(r.refusal.is_none() && !r.truncated);
        let refused = reply(
            &json!({"content": [], "stop_reason": "refusal", "stop_details": {"category": "cyber"}}),
        );
        assert_eq!(refused.refusal.unwrap().text, "Claude declined (cyber)");
        assert!(reply(&json!({"content": [], "stop_reason": "max_tokens"})).truncated);
    }
}
