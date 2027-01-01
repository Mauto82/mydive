//! Where mydive keeps its state.
//!
//! - Settings and run history: SQLite in the app data folder.
//! - API keys: the system keychain (macOS Keychain, Windows Credential Manager, Secret Service on
//!   Linux), never SQLite or files: a database lands on disk and in backups in clear text.
//! - Environment variables only as a fallback for development, tests and evals.

use std::path::{Path, PathBuf};

pub mod notices;
pub mod profiles;

use anyhow::{Context, Result, bail};
use mydive_core::provider::anthropic::{self, AnthropicConfig, AnthropicProvider};
use mydive_core::provider::ollama::{DEFAULT_HOST, OllamaConfig, OllamaProvider};
use mydive_core::provider::openai::{GEMINI_DEFAULT_MODEL, OpenAiConfig, OpenAiProvider};
use mydive_core::screen::{DisplayMode, ImageFormat};
use mydive_core::{Provider, RunResult};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

const KEYCHAIN_SERVICE: &str = "mydive";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Ollama,
    Openrouter,
    /// Any OpenAI-compatible server: LM Studio, vLLM, Groq...
    OpenaiCompat,
    /// Claude through Anthropic's API, with a key (not the Claude driver, which needs none).
    Anthropic,
    /// Gemini through Google's OpenAI-compatible endpoint.
    Google,
}

impl ProviderKind {
    /// Keychain account of the provider's API key; Ollama needs none.
    pub fn key_account(self) -> Option<&'static str> {
        match self {
            ProviderKind::Ollama => None,
            ProviderKind::Openrouter => Some("openrouter"),
            ProviderKind::OpenaiCompat => Some("openai-compat"),
            ProviderKind::Anthropic => Some("anthropic"),
            ProviderKind::Google => Some("google"),
        }
    }

    fn env_var(self) -> Option<&'static str> {
        match self {
            ProviderKind::Ollama => None,
            ProviderKind::Openrouter => Some("OPENROUTER_API_KEY"),
            ProviderKind::OpenaiCompat => Some("OPENAI_API_KEY"),
            ProviderKind::Anthropic => Some("ANTHROPIC_API_KEY"),
            ProviderKind::Google => Some("GEMINI_API_KEY"),
        }
    }
}

/// At the step limit: the user is asked whether to go on (user), or the model first judges from
/// the screen whether the task is done and the user is asked only when it says no (model). The
/// user trusts some models with this and not others, so it is a choice, user by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AtLimit {
    User,
    Model,
    /// Nobody is asked: myDive goes on by itself for up to alone_minutes, and what needs the user
    /// waits for them.
    Alone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confirm {
    /// Ask before risky actions (quit, move to Trash, a button that deletes, sends or pays).
    Risky,
    /// Ask before every action.
    All,
}

/// The language of the app's own words (the orb, its bubbles, the settings, the menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// The Mac's first preferred language if myDive speaks it, English otherwise.
    #[default]
    Auto,
    It,
    En,
}

/// How large the orb's bubbles write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextSize {
    #[default]
    Normal,
    Large,
    Larger,
}

/// How the app hears tasks besides the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Voice {
    /// Keyboard only.
    #[default]
    Off,
    /// Listens while the right Option key or the orb is held; the task runs on release.
    Hold,
    /// Always listening; a phrase that starts with "myDive" runs.
    Always,
}

/// When myDive reads its answers aloud.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadAloud {
    #[default]
    Never,
    /// The task was spoken.
    IfSpoken,
    Always,
}

/// The word always mode waits for at the start of a phrase. The Italian recognizer often drops
/// "myDive", an English name it does not know, and keeps "Computer" (2026-12-20).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeWord {
    #[default]
    MyDive,
    Computer,
}

/// Who plans the steps: myDive's own agent with the model set here, or Claude through myDive's
/// MCP server (the task is given in Claude Code or the Claude app).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Driver {
    /// Not chosen yet: the settings window picks one from what is installed and saves it.
    #[default]
    Auto,
    Model,
    Claude,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub driver: Driver,
    pub provider: ProviderKind,
    pub ollama_host: String,
    pub ollama_model: String,
    pub openrouter_model: String,
    /// eu.openrouter.ai: requests processed only within the EU/EEA, UK and Switzerland.
    pub openrouter_eu: bool,
    pub openai_base_url: String,
    pub openai_model: String,
    pub anthropic_model: String,
    pub google_model: String,
    /// Checks of a "done" against a fresh screenshot before it is accepted.
    pub verify: u32,
    pub max_steps: u32,
    /// At the step limit, how many more steps a yes gives; 0 ends the run there.
    pub more_steps: u32,
    /// At the step limit, who judges whether the task is done first.
    pub at_limit: AtLimit,
    /// How long a task may go on by itself (AtLimit::Alone).
    pub alone_minutes: u32,
    pub confirm: Confirm,
    /// Keep screenshots and steps of each run on disk (they show whatever was on screen).
    pub keep_run_logs: bool,
    pub max_edge: u32,
    /// Screenshot encoding sent to the model: JPEG is about a third of the bytes, same tokens.
    pub image_format: ImageFormat,
    /// What the screenshot shows: every display as arranged, or only the main one.
    pub displays: DisplayMode,
    /// Apps kept out of every screenshot, as well as the app running myDive ("1Password",
    /// "Messages"). The app, the CLI and the MCP server all apply them.
    pub hidden_apps: Vec<String>,
    pub voice: Voice,
    pub read_aloud: ReadAloud,
    /// The language voice is heard in ("it_IT", "en_US"); empty: the system's.
    pub voice_locale: String,
    /// The microphone voice listens with, by its CoreAudio UID; empty: the system's input.
    pub mic: String,
    /// How much voice amplifies the microphone, in percent (100: as it comes). Only myDive's
    /// copy of the sound: the system's input volume stays as it is.
    pub mic_gain: u32,
    pub wake_word: WakeWord,
    pub language: Language,
    pub text_size: TextSize,
    /// The active profile's file in the profiles folder ([`profiles::Profiles`]); none: no
    /// instructions.
    pub profile: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            driver: Driver::Auto,
            provider: ProviderKind::Ollama,
            ollama_host: DEFAULT_HOST.into(),
            ollama_model: "glm-5.4:cloud".into(),
            openrouter_model: "z-ai/glm-5.4".into(),
            openrouter_eu: false,
            openai_base_url: "http://127.0.0.1:1234/v1".into(),
            openai_model: String::new(),
            anthropic_model: anthropic::DEFAULT_MODEL.into(),
            google_model: GEMINI_DEFAULT_MODEL.into(),
            verify: 2,
            max_steps: 30,
            more_steps: 10,
            at_limit: AtLimit::User,
            alone_minutes: 60,
            confirm: Confirm::Risky,
            keep_run_logs: false,
            max_edge: 1280,
            image_format: ImageFormat::Jpeg,
            displays: DisplayMode::All,
            hidden_apps: Vec::new(),
            voice: Voice::Off,
            read_aloud: ReadAloud::Never,
            voice_locale: String::new(),
            mic: String::new(),
            mic_gain: 100,
            wake_word: WakeWord::MyDive,
            language: Language::Auto,
            text_size: TextSize::Normal,
            profile: None,
        }
    }
}

impl Settings {
    pub fn model(&self) -> &str {
        match self.provider {
            ProviderKind::Ollama => &self.ollama_model,
            ProviderKind::Openrouter => &self.openrouter_model,
            ProviderKind::OpenaiCompat => &self.openai_model,
            ProviderKind::Anthropic => &self.anthropic_model,
            ProviderKind::Google => &self.google_model,
        }
    }

    pub fn build_provider(&self, keys: &dyn KeyStore) -> Result<Box<dyn Provider>> {
        if self.model().trim().is_empty() {
            bail!(notices::NO_MODEL.plain());
        }
        Ok(match self.provider {
            ProviderKind::Ollama => {
                let mut cfg = OllamaConfig::new(&self.ollama_model);
                cfg.host = self.ollama_host.clone();
                Box::new(OllamaProvider::new(cfg)?)
            }
            ProviderKind::Openrouter => {
                let key = api_key(keys, self.provider)?
                    .context(notices::KEY_MISSING.with(&[("provider", &"OpenRouter")]))?;
                Box::new(OpenAiProvider::new(OpenAiConfig::openrouter(
                    &self.openrouter_model,
                    key,
                    self.openrouter_eu,
                ))?)
            }
            ProviderKind::OpenaiCompat => Box::new(OpenAiProvider::new(OpenAiConfig {
                base_url: self.openai_base_url.clone(),
                api_key: api_key(keys, self.provider)?,
                model: self.openai_model.clone(),
                max_tokens: 2048,
            })?),
            ProviderKind::Anthropic => {
                let key = api_key(keys, self.provider)?
                    .context(notices::KEY_MISSING.with(&[("provider", &"Anthropic")]))?;
                Box::new(AnthropicProvider::new(AnthropicConfig::new(
                    &self.anthropic_model,
                    key,
                ))?)
            }
            ProviderKind::Google => {
                let key = api_key(keys, self.provider)?
                    .context(notices::KEY_MISSING.with(&[("provider", &"Google Gemini")]))?;
                Box::new(OpenAiProvider::new(OpenAiConfig::gemini(
                    &self.google_model,
                    key,
                ))?)
            }
        })
    }
}

/// The app's database, in Tauri's app data dir for `org.mydive.desktop`: the CLI and the MCP
/// server read the settings the user chose in the app from here.
/// The orb's place: how far its window's bottom-right corner is from the screen's, in points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HudPosition {
    pub right: f64,
    pub bottom: f64,
    /// The display it is on, by name; empty or gone: the main one.
    #[serde(default)]
    pub screen: String,
}

impl Default for HudPosition {
    /// Bottom right, above the Dock.
    fn default() -> Self {
        Self {
            right: 24.0,
            bottom: 72.0,
            screen: String::new(),
        }
    }
}

pub fn app_db_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home?.join("Library/Application Support")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(".local/share")))?
    };
    Some(base.join("org.mydive.desktop").join("mydive.db"))
}

/// The programs the user allowed to use the Mac through the myDive app's MCP socket (an .app
/// path, or an executable when no app is behind them). In the keychain, not in the database: any
/// program of the user can write the database, and adding itself here would skip the question. On
/// Windows it still can: the Credential Manager asks nobody.
pub fn allowed_clients(keys: &dyn KeyStore) -> Vec<String> {
    keys.get(CLIENTS_ACCOUNT)
        .ok()
        .flatten()
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default()
}

pub fn save_allowed_clients(keys: &dyn KeyStore, clients: &[String]) -> Result<()> {
    if clients.is_empty() {
        return keys.delete(CLIENTS_ACCOUNT);
    }
    keys.set(CLIENTS_ACCOUNT, &serde_json::to_string(clients)?)
}

const CLIENTS_ACCOUNT: &str = "mcp-clients";

/// API keys. [`Keychain`] in the app; tests use an in-memory store.
pub trait KeyStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>>;
    fn set(&self, account: &str, secret: &str) -> Result<()>;
    fn delete(&self, account: &str) -> Result<()>;
}

pub struct Keychain;

impl KeyStore for Keychain {
    fn get(&self, account: &str) -> Result<Option<String>> {
        match keyring::Entry::new(KEYCHAIN_SERVICE, account)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e).context(notices::KEYCHAIN_READ.plain()),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<()> {
        keyring::Entry::new(KEYCHAIN_SERVICE, account)?
            .set_password(secret)
            .context(notices::KEYCHAIN_WRITE.plain())
    }

    fn delete(&self, account: &str) -> Result<()> {
        match keyring::Entry::new(KEYCHAIN_SERVICE, account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e).context(notices::KEYCHAIN_WRITE.plain()),
        }
    }
}

/// The keychain first, then the environment (development and evals).
pub fn api_key(keys: &dyn KeyStore, kind: ProviderKind) -> Result<Option<String>> {
    let Some(account) = kind.key_account() else {
        return Ok(None);
    };
    if let Some(k) = keys.get(account)?.filter(|k| !k.is_empty()) {
        return Ok(Some(k));
    }
    Ok(kind
        .env_var()
        .and_then(|v| std::env::var(v).ok())
        .filter(|k| !k.is_empty()))
}

#[derive(Debug, Clone, Serialize)]
pub struct RunRow {
    pub id: i64,
    pub started_at: String,
    pub task: String,
    pub provider: String,
    pub status: String,
    pub message: String,
    pub steps: u32,
    pub wall_s: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Self::init(
            Connection::open(path).with_context(|| format!("cannot open {}", path.display()))?,
        )
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(db: Connection) -> Result<Self> {
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS runs (
               id INTEGER PRIMARY KEY,
               started_at TEXT NOT NULL DEFAULT (datetime('now')),
               task TEXT NOT NULL, provider TEXT NOT NULL, status TEXT NOT NULL, message TEXT NOT NULL,
               steps INTEGER NOT NULL, wall_s REAL NOT NULL,
               input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL, cost_usd REAL NOT NULL,
               log_dir TEXT
             );",
        )?;
        Ok(Self { db })
    }

    pub fn settings(&self) -> Result<Settings> {
        let raw: Option<String> = self
            .db
            .query_row(
                "SELECT value FROM settings WHERE key = 'settings'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        // Unknown or missing fields fall back to defaults (serde(default)): old databases keep working.
        Ok(raw
            .and_then(|r| serde_json::from_str(&r).ok())
            .unwrap_or_default())
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES ('settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![serde_json::to_string(s)?],
        )?;
        Ok(())
    }

    /// Where the user put the orb: its distance from the screen's bottom-right corner, in points.
    /// Kept apart from the settings, which the settings window saves whole.
    pub fn hud_position(&self) -> Result<Option<HudPosition>> {
        let raw: Option<String> = self
            .db
            .query_row("SELECT value FROM settings WHERE key = 'hud'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
    }

    pub fn save_hud_position(&self, p: &HudPosition) -> Result<()> {
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES ('hud', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![serde_json::to_string(p)?],
        )?;
        Ok(())
    }

    pub fn record_run(&self, r: &RunResult) -> Result<i64> {
        let status = serde_json::to_value(r.status)?
            .as_str()
            .unwrap_or("error")
            .to_string();
        self.db.execute(
            "INSERT INTO runs (task, provider, status, message, steps, wall_s, input_tokens, output_tokens, cost_usd, log_dir)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                r.task,
                r.provider,
                status,
                r.message,
                r.steps,
                r.wall_s,
                r.usage.input_tokens as i64,
                r.usage.output_tokens as i64,
                r.cost_usd,
                r.log_dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
            ],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn recent_runs(&self, limit: u32) -> Result<Vec<RunRow>> {
        let mut st = self.db.prepare(
            "SELECT id, started_at, task, provider, status, message, steps, wall_s, input_tokens, output_tokens, cost_usd
             FROM runs ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = st.query_map(params![limit], |r| {
            Ok(RunRow {
                id: r.get(0)?,
                started_at: r.get(1)?,
                task: r.get(2)?,
                provider: r.get(3)?,
                status: r.get(4)?,
                message: r.get(5)?,
                steps: r.get(6)?,
                wall_s: r.get(7)?,
                input_tokens: r.get::<_, i64>(8)? as u64,
                output_tokens: r.get::<_, i64>(9)? as u64,
                cost_usd: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct MemKeys(Mutex<HashMap<String, String>>);

    impl KeyStore for MemKeys {
        fn get(&self, a: &str) -> Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(a).cloned())
        }
        fn set(&self, a: &str, s: &str) -> Result<()> {
            self.0.lock().unwrap().insert(a.into(), s.into());
            Ok(())
        }
        fn delete(&self, a: &str) -> Result<()> {
            self.0.lock().unwrap().remove(a);
            Ok(())
        }
    }

    #[test]
    fn allowed_clients_live_in_the_key_store() {
        let keys = MemKeys(Mutex::new(HashMap::new()));
        assert!(allowed_clients(&keys).is_empty());
        save_allowed_clients(&keys, &["/Applications/Claude.app".into()]).unwrap();
        assert_eq!(
            allowed_clients(&keys),
            vec!["/Applications/Claude.app".to_string()]
        );
        save_allowed_clients(&keys, &[]).unwrap();
        assert!(keys.0.lock().unwrap().is_empty());
        // Not JSON (written by something else): nobody is allowed.
        keys.set(CLIENTS_ACCOUNT, "/tmp/evil").unwrap();
        assert!(allowed_clients(&keys).is_empty());
    }

    #[test]
    fn settings_round_trip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mydive.db");
        let store = Store::open(&path).unwrap();
        assert_eq!(store.settings().unwrap(), Settings::default());
        let s = Settings {
            provider: ProviderKind::Openrouter,
            openrouter_eu: true,
            verify: 1,
            hidden_apps: vec!["1Password".into(), "Messages".into()],
            ..Settings::default()
        };
        store.save_settings(&s).unwrap();
        drop(store);
        assert_eq!(Store::open(&path).unwrap().settings().unwrap(), s);
    }

    #[test]
    fn settings_from_an_older_version_keep_working() {
        let store = Store::in_memory().unwrap();
        store
            .db
            .execute(
                "INSERT INTO settings VALUES ('settings', '{\"verify\": 0, \"gone\": 1}')",
                [],
            )
            .unwrap();
        let s = store.settings().unwrap();
        assert_eq!(s.verify, 0);
        assert_eq!(s.max_steps, Settings::default().max_steps);
        assert!(s.hidden_apps.is_empty());
    }

    #[test]
    fn microphone_settings_default_to_the_system_input_at_full_gain() {
        let d = Settings::default();
        assert_eq!((d.mic.as_str(), d.mic_gain), ("", 100));
        assert_eq!(d.wake_word, WakeWord::MyDive);
        // A database from before these fields: myDive hears, it does not read a gain of 0.
        let store = Store::in_memory().unwrap();
        store
            .db
            .execute(
                "INSERT INTO settings VALUES ('settings', '{\"verify\": 0}')",
                [],
            )
            .unwrap();
        let s = store.settings().unwrap();
        assert_eq!((s.mic.as_str(), s.mic_gain), ("", 100));
        assert_eq!(s.wake_word, WakeWord::MyDive);
    }

    #[test]
    fn wake_word_names_match_the_settings_page() {
        // app/index.html sends these; a renamed variant would reset every setting.
        assert_eq!(
            serde_json::to_string(&WakeWord::MyDive).unwrap(),
            "\"my_dive\""
        );
        assert_eq!(
            serde_json::to_string(&WakeWord::Computer).unwrap(),
            "\"computer\""
        );
    }

    #[test]
    fn voice_is_off_until_the_user_picks_it() {
        assert_eq!(Settings::default().voice, Voice::Off);
        // A database from before voice existed: the microphone stays closed.
        let store = Store::in_memory().unwrap();
        store
            .db
            .execute(
                "INSERT INTO settings VALUES ('settings', '{\"verify\": 0}')",
                [],
            )
            .unwrap();
        let s = store.settings().unwrap();
        assert_eq!(s.voice, Voice::Off);
        assert_eq!(s.voice_locale, "");
        assert_eq!(s.read_aloud, ReadAloud::Never, "and it does not speak");
        let name = serde_json::to_value(ReadAloud::IfSpoken).unwrap();
        assert_eq!(name, "if_spoken");
        // Saved and read back under the names the settings page sends.
        let s = Settings {
            voice: Voice::Always,
            voice_locale: "it_IT".into(),
            ..Settings::default()
        };
        store.save_settings(&s).unwrap();
        assert_eq!(store.settings().unwrap(), s);
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(json["voice"], "always");
        assert_eq!(serde_json::to_value(Voice::Hold).unwrap(), "hold");
    }

    #[test]
    fn the_orb_stays_where_it_was_put() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mydive.db");
        let store = Store::open(&path).unwrap();
        assert_eq!(store.hud_position().unwrap(), None);
        let p = HudPosition {
            right: 300.0,
            bottom: 500.5,
            screen: "DELL U2720Q".into(),
        };
        store.save_hud_position(&p).unwrap();
        // Saving the settings (the settings window sends them whole) does not move it.
        store.save_settings(&Settings::default()).unwrap();
        drop(store);
        assert_eq!(Store::open(&path).unwrap().hud_position().unwrap(), Some(p));
    }

    #[test]
    fn keys_never_reach_the_database() {
        let store = Store::in_memory().unwrap();
        let keys = MemKeys::default();
        keys.set("openrouter", "sk-or-secret").unwrap();
        let s = Settings {
            provider: ProviderKind::Openrouter,
            ..Settings::default()
        };
        store.save_settings(&s).unwrap();
        assert!(s.build_provider(&keys).is_ok());
        let dump: String = store
            .db
            .query_row("SELECT group_concat(value) FROM settings", [], |r| r.get(0))
            .unwrap();
        assert!(!dump.contains("sk-or"));
    }

    #[test]
    fn anthropic_and_google_take_their_keys_from_the_keychain() {
        let keys = MemKeys::default();
        for (kind, what) in [
            (ProviderKind::Anthropic, "Anthropic API key"),
            (ProviderKind::Google, "Gemini API key"),
        ] {
            let s = Settings {
                provider: kind,
                ..Settings::default()
            };
            let err = s.build_provider(&keys).err().unwrap().to_string();
            assert!(err.contains(what), "{err}");
        }
        keys.set("anthropic", "sk-ant-secret").unwrap();
        keys.set("google", "g-secret").unwrap();
        let label = |kind| {
            Settings {
                provider: kind,
                ..Settings::default()
            }
            .build_provider(&keys)
            .unwrap()
            .label()
        };
        assert_eq!(label(ProviderKind::Anthropic), "anthropic:claude-opus-5-5");
        assert_eq!(label(ProviderKind::Google), "google:gemini-helium");
        assert_eq!(
            serde_json::to_string(&ProviderKind::Anthropic).unwrap(),
            "\"anthropic\""
        );
    }

    #[test]
    fn openrouter_without_a_key_explains_what_to_do() {
        let s = Settings {
            provider: ProviderKind::Openrouter,
            ..Settings::default()
        };
        let keys = MemKeys::default();
        if std::env::var("OPENROUTER_API_KEY").is_err() {
            let err = s.build_provider(&keys).err().unwrap().to_string();
            assert!(err.contains("OpenRouter API key"), "{err}");
        }
    }

    #[test]
    fn default_provider_is_ollama_with_no_runs_yet() {
        let store = Store::in_memory().unwrap();
        let s = Settings::default();
        let p = s.build_provider(&MemKeys::default()).unwrap();
        assert_eq!(p.label(), "ollama:glm-5.4:cloud");
        assert!(store.recent_runs(10).unwrap().is_empty());
    }
}
