//! Ollama's `/api/chat`: local models, or Ollama cloud models (`glm-5.4:cloud`) through the
//! local Ollama app, or straight from ollama.com with a key. Structured outputs (`format` = JSON schema) keep replies parseable.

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

pub const DEFAULT_HOST: &str = "http://127.0.0.1:11434";

/// The longest answer. Of 11,265 answers the longest had 2,743 tokens; without a limit one went on
/// for 150 seconds and more than 20,000 (2026-12-28, experiments section 76).
const MAX_TOKENS: u32 = 4096;
/// Where a script can be written: with one an answer took up to 7,400 tokens (section 77).
const SCRIPT_TOKENS: u32 = 8192;
/// The last time a cut off answer is asked again.
const LONG_TOKENS: u32 = 16384;

#[derive(Debug, Clone)]
pub struct OllamaConfig {
    pub host: String,
    /// For ollama.com itself: the local app signs in on its own.
    pub key: Option<String>,
    pub model: String,
    pub num_ctx: u32,
    pub think: bool,
}

impl OllamaConfig {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            host: DEFAULT_HOST.into(),
            key: None,
            model: model.into(),
            num_ctx: 16384,
            think: false,
        }
    }

    pub fn is_cloud(&self) -> bool {
        self.model.ends_with(":cloud") || self.model.ends_with("-cloud") || self.at_ollama_com()
    }

    fn at_ollama_com(&self) -> bool {
        let host = self.host.trim_end_matches('/');
        host == "https://ollama.com"
    }
}

pub struct OllamaTransport {
    cfg: OllamaConfig,
    http: reqwest::blocking::Client,
    long: bool,
    script: bool,
}

impl OllamaTransport {
    pub fn new(cfg: OllamaConfig) -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(300))
            .build()?;
        Ok(Self {
            cfg,
            http,
            long: false,
            script: false,
        })
    }
}

impl OllamaTransport {
    fn max_tokens(&self) -> u32 {
        match (self.long, self.script) {
            (true, _) => LONG_TOKENS,
            (_, true) => SCRIPT_TOKENS,
            _ => MAX_TOKENS,
        }
    }
}

impl Transport for OllamaTransport {
    fn allow_long(&mut self, long: bool) {
        self.long = long;
    }

    fn expect_script(&mut self, yes: bool) {
        self.script = yes;
    }

    fn send(&mut self, messages: &[Msg], schema: &Value, temperature: f32) -> Result<Reply> {
        let messages: Vec<Value> = messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    Role::System => "system",
                    Role::User => "user",
                    Role::Assistant => "assistant",
                };
                let mut v = json!({"role": role, "content": m.text});
                // Ollama takes bare base64 and sniffs the format (PNG or JPEG).
                if let Some(shot) = &m.image {
                    v["images"] = json!([B64.encode(shot.data.as_slice())]);
                }
                v
            })
            .collect();
        let body = json!({
            "model": self.cfg.model,
            "messages": messages,
            "format": schema,
            "stream": false,
            "think": self.cfg.think,
            "options": {
                "temperature": temperature,
                "num_ctx": self.cfg.num_ctx,
                "num_predict": self.max_tokens(),
            },
        });
        let url = format!("{}/api/chat", self.cfg.host.trim_end_matches('/'));
        let mut req = self.http.post(&url).json(&body);
        // To no other address: the host is a setting, the key is the user's account.
        if let Some(key) = self.cfg.key.as_ref().filter(|_| self.cfg.at_ollama_com()) {
            req = req.bearer_auth(key);
        }
        let (status, text) = send_retrying(req, &format!("Ollama at {url}"))?;
        if !status.is_success() {
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string))
                .unwrap_or(text);
            bail!("Ollama {status}: {msg}");
        }
        let v: Value = serde_json::from_str(&text).context("Ollama reply is not JSON")?;
        let ms = |k: &str| v[k].as_u64().unwrap_or(0) / 1_000_000;
        let timing = BTreeMap::from([
            ("load_ms".to_string(), ms("load_duration")),
            ("prompt_ms".to_string(), ms("prompt_eval_duration")),
            ("gen_ms".to_string(), ms("eval_duration")),
        ]);
        Ok(Reply {
            content: v["message"]["content"].as_str().unwrap_or("").to_string(),
            usage: Usage {
                input_tokens: v["prompt_eval_count"].as_u64().unwrap_or(0),
                output_tokens: v["eval_count"].as_u64().unwrap_or(0),
                cache_read_tokens: 0,
            },
            timing,
            cost_usd: 0.0,
            refusal: None,
            truncated: v["done_reason"].as_str() == Some("length"),
        })
    }
}

pub struct OllamaProvider {
    cfg: OllamaConfig,
    agent: JsonAgent<OllamaTransport>,
}

impl OllamaProvider {
    pub fn new(cfg: OllamaConfig) -> Result<Self> {
        Ok(Self {
            agent: JsonAgent::new(OllamaTransport::new(cfg.clone())?),
            cfg,
        })
    }
}

impl Provider for OllamaProvider {
    fn label(&self) -> String {
        format!("ollama:{}", self.cfg.model)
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
        let local = ["127.0.0.1", "localhost", "[::1]"]
            .iter()
            .any(|h| self.cfg.host.contains(h));
        match (self.cfg.is_cloud(), local) {
            (true, _) => notice::AT_OLLAMA_CLOUD.plain(),
            (false, true) => notice::AT_THIS_COMPUTER.plain(),
            (false, false) => notice::AT_OLLAMA_SERVER.with(&[("host", &self.cfg.host)]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ollama_com_is_the_cloud_and_gets_the_key() {
        let at = |host: &str| OllamaConfig {
            host: host.into(),
            ..OllamaConfig::new("glm-5.4")
        };
        assert!(at("https://ollama.com").at_ollama_com());
        assert!(at("https://ollama.com/").is_cloud());
        for host in [
            DEFAULT_HOST,
            "http://ollama.com",
            "https://ollama.com.example.org",
            "https://ollama.com@example.org",
        ] {
            assert!(!at(host).at_ollama_com(), "{host}");
        }
    }

    #[test]
    fn an_answer_has_more_room_only_where_a_script_can_be_written() {
        let mut t = OllamaTransport::new(OllamaConfig::new("glm-5.4")).unwrap();
        assert_eq!(t.max_tokens(), 4096);
        t.expect_script(true);
        assert_eq!(t.max_tokens(), 8192);
        t.allow_long(true);
        assert_eq!(t.max_tokens(), 16384);
        t.allow_long(false);
        t.expect_script(false);
        assert_eq!(t.max_tokens(), 4096);
    }
}
