//! mydive command line: `mydive run "task"`, `mydive mcp`, `mydive doctor`.
//!
//! API keys come from the environment here (development, tests, evals). The app keeps them in
//! the system keychain.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use mydive_core::executor::{
    Choice, ConfirmMode, Confirmer, DenyAll, Executor, ExecutorOptions, TakeoverMode,
};
use mydive_core::provider::anthropic::{self, AnthropicConfig, AnthropicProvider};
use mydive_core::provider::ollama::{DEFAULT_HOST, OllamaConfig, OllamaProvider};
use mydive_core::provider::openai::{GEMINI_DEFAULT_MODEL, OpenAiConfig, OpenAiProvider};

/// The desktop of the system this is built for: each crate gives the same names.
mod desktop {
    #[cfg(target_os = "linux")]
    pub use mydive_linux::{
        DialogConfirmer, LinuxPlatform as NativePlatform, PERMISSIONS_HELP, missing, permissions,
        run_main_loop_until,
    };
    #[cfg(target_os = "macos")]
    pub use mydive_macos::{
        DialogConfirmer, MacPlatform as NativePlatform, PERMISSIONS_HELP, permissions,
        run_main_loop_until,
    };
    #[cfg(windows)]
    pub use mydive_windows::{
        DialogConfirmer, PERMISSIONS_HELP, WindowsPlatform as NativePlatform, permissions,
        run_main_loop_until,
    };
    /// What the desktop lacks past the permissions: elsewhere it comes with the system.
    #[cfg(not(target_os = "linux"))]
    pub fn missing() -> Vec<String> {
        Vec::new()
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    compile_error!("myDive cannot see or drive a desktop on this system yet");
}

/// --model's default: the best model in the spike's measurements, through Ollama.
const DEFAULT_MODEL: &str = "glm-5.4:cloud";
use desktop::{DialogConfirmer, NativePlatform, PERMISSIONS_HELP, missing, permissions};
use mydive_core::screen::{DisplayMode, ImageFormat};
use mydive_core::{Event, Platform, Provider, RunOptions, RunStatus, Screen, run_task};
use mydive_mcp::{ClientConfirmer, Config, Delegate, MydiveServer};
use mydive_store::{Keychain, ProviderKind as StoreKind, Settings, Store, app_db_path};

#[derive(Parser)]
#[command(name = "mydive", version, about = "Let a model operate your desktop")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run one task on this desktop.
    Run(RunArgs),
    /// Serve mydive over MCP (stdio) for Claude Code, the Claude app or any MCP client.
    Mcp(McpArgs),
    /// Check permissions, the display, capture speed and the model server.
    Doctor {
        #[arg(long, default_value = DEFAULT_HOST)]
        ollama_host: String,
        /// Keep this app out of the screenshots too (repeatable), as run and mcp do.
        #[arg(long = "hide-app", value_name = "APP")]
        hide_apps: Vec<String>,
        /// Save the last screenshot, as the model would get it, to this file.
        #[arg(long)]
        save: Option<PathBuf>,
    },
    /// Print the front app's controls as the model reads them next to a screenshot.
    Controls {
        /// Keep this app out too (repeatable), as run and mcp do.
        #[arg(long = "hide-app", value_name = "APP")]
        hide_apps: Vec<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum ProviderKind {
    Ollama,
    Openrouter,
    /// Any OpenAI-compatible server (--base-url, key in OPENAI_API_KEY if needed).
    Openai,
    /// Claude through Anthropic's API (key in ANTHROPIC_API_KEY).
    Anthropic,
    /// Gemini through Google's API (key in GEMINI_API_KEY).
    Google,
}

#[derive(Clone, Copy, ValueEnum)]
enum Confirm {
    None,
    Risky,
    All,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum AskVia {
    Dialog,
    Client,
}

#[derive(Clone, Copy, ValueEnum)]
enum Takeover {
    Batch,
    Strict,
    Off,
}

#[derive(clap::Args)]
struct RunArgs {
    task: String,
    #[arg(long, value_enum, default_value = "ollama")]
    provider: ProviderKind,
    #[arg(long, default_value = DEFAULT_MODEL)]
    model: String,
    #[arg(long, default_value = DEFAULT_HOST)]
    ollama_host: String,
    /// For --provider openai.
    #[arg(long)]
    base_url: Option<String>,
    /// OpenRouter's EU endpoint: requests processed only in the EU/EEA, UK and Switzerland.
    #[arg(long)]
    eu: bool,
    /// Times a "done" is checked against a fresh screenshot before it is accepted.
    #[arg(long, default_value_t = 2)]
    verify: u32,
    #[arg(long, default_value_t = 30)]
    max_steps: u32,
    /// Work on its own for up to this many minutes: at the step limit the model takes stock and
    /// goes on from its notes, until it is done, stuck or out of time.
    #[arg(long, value_name = "MINUTES", value_parser = clap::value_parser!(u64).range(1..=1440))]
    alone: Option<u64>,
    /// Let the model stop once and offer ways to go on: the answer, a number or other words, is
    /// read from standard input. An empty line or its end picks nothing and ends the run.
    #[arg(long, conflicts_with = "alone")]
    choices: bool,
    /// The task was said aloud: a question is answered at once, in words to listen to.
    #[arg(long)]
    spoken: bool,
    #[arg(long, value_enum, default_value = "risky")]
    confirm: Confirm,
    #[arg(long, value_enum, default_value = "batch")]
    takeover: Takeover,
    /// Keep this app out of every screenshot (repeatable): "1Password", "Messages". The apps
    /// running myDive are always left out.
    #[arg(long = "hide-app", value_name = "APP")]
    hide_apps: Vec<String>,
    #[arg(long)]
    allow_terminal: bool,
    /// Long edge of the screenshots sent to the model.
    #[arg(long, default_value_t = 1280)]
    max_edge: u32,
    /// Screenshot encoding: jpeg (the default: a fifth of the bytes of png, same tokens, faster
    /// model calls) or png.
    #[arg(long, default_value = "jpeg")]
    image_format: ImageFormat,
    /// What the model sees: all (every display as arranged) or main (the display with the menu
    /// bar).
    #[arg(long, default_value = "all")]
    displays: DisplayMode,
    /// Screenshots only: no list of the front app's controls, and no press, set_value or menu
    /// (to compare runs with and without it).
    #[arg(long)]
    no_controls: bool,
    /// Save screenshots, steps.jsonl and result.json here.
    #[arg(long)]
    log_dir: Option<PathBuf>,
    /// A profile file (Markdown, as the app exports it): the user's instructions, sent with the
    /// task.
    #[arg(long)]
    profile: Option<PathBuf>,
    /// Print the result as JSON on stdout.
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args)]
struct McpArgs {
    /// No do_task tool: only the eyes-and-hands tools.
    #[arg(long)]
    no_delegate: bool,
    /// Model for do_task. Without these flags: the provider and model chosen in the mydive app
    /// (keys from the Keychain), or Ollama glm-5.4:cloud.
    #[arg(long, value_enum)]
    provider: Option<ProviderKind>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    ollama_host: Option<String>,
    #[arg(long)]
    base_url: Option<String>,
    #[arg(long)]
    eu: bool,
    /// Ask on this machine before risky actions, and before going on after a takeover.
    /// `none` only in a disposable VM.
    #[arg(long, value_enum, default_value = "risky")]
    confirm: Confirm,
    /// Where to ask: a dialog on this machine, or the MCP client (elicitation), which must put
    /// the question to a person: for a machine with nobody in front. No answer is a no.
    #[arg(long, value_enum, default_value = "dialog")]
    ask_via: AskVia,
    /// With --ask-via client: after this many minutes without an answer it is a no. The desktop
    /// waits until then.
    #[arg(long, value_name = "MINUTES", default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..=1440))]
    ask_wait: u64,
    /// `off`: never stop when the mouse moves (strict and batch are the same here).
    #[arg(long, value_enum, default_value = "batch")]
    takeover: Takeover,
    /// Keep this app out of every screenshot (repeatable): "1Password", "Messages". The apps
    /// running myDive are always left out.
    #[arg(long = "hide-app", value_name = "APP")]
    hide_apps: Vec<String>,
    #[arg(long)]
    allow_terminal: bool,
    #[arg(long, default_value_t = 1280)]
    max_edge: u32,
    /// Screenshot encoding (png or jpeg). Default: the one set in the myDive app, else jpeg.
    #[arg(long)]
    image_format: Option<ImageFormat>,
    /// Action tools return text only; the client asks for screenshots itself.
    #[arg(long)]
    no_screenshot_after: bool,
    /// Save each do_task run (screenshots, steps.jsonl) in a folder under this one.
    #[arg(long)]
    log_dir: Option<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let out = match cli.cmd {
        Cmd::Run(args) => run(args),
        Cmd::Mcp(args) => mcp(args).map(|_| true),
        Cmd::Doctor {
            ollama_host,
            hide_apps,
            save,
        } => doctor(&ollama_host, &hide_apps, save.as_deref()).map(|_| true),
        Cmd::Controls { hide_apps } => controls(&hide_apps),
    };
    match out {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

/// --model left at its default (an Ollama model) means the provider's own default.
fn own_model<'a>(model: &'a str, default: &'a str) -> &'a str {
    if model == DEFAULT_MODEL {
        default
    } else {
        model
    }
}

fn provider(a: &RunArgs) -> Result<Box<dyn Provider>> {
    Ok(match a.provider {
        ProviderKind::Ollama => {
            let mut cfg = OllamaConfig::new(&a.model);
            cfg.host = a.ollama_host.clone();
            cfg.key = std::env::var("OLLAMA_API_KEY")
                .ok()
                .filter(|k| !k.is_empty());
            Box::new(OllamaProvider::new(cfg)?)
        }
        ProviderKind::Openrouter => {
            let key = std::env::var("OPENROUTER_API_KEY").context("set OPENROUTER_API_KEY")?;
            Box::new(OpenAiProvider::new(OpenAiConfig::openrouter(
                &a.model, key, a.eu,
            ))?)
        }
        ProviderKind::Anthropic => {
            let key = std::env::var("ANTHROPIC_API_KEY").context("set ANTHROPIC_API_KEY")?;
            Box::new(AnthropicProvider::new(AnthropicConfig::new(
                own_model(&a.model, anthropic::DEFAULT_MODEL),
                key,
            ))?)
        }
        ProviderKind::Google => {
            let key = std::env::var("GEMINI_API_KEY").context("set GEMINI_API_KEY")?;
            Box::new(OpenAiProvider::new(OpenAiConfig::gemini(
                own_model(&a.model, GEMINI_DEFAULT_MODEL),
                key,
            ))?)
        }
        ProviderKind::Openai => {
            let Some(base_url) = a.base_url.clone() else {
                bail!("--provider openai needs --base-url")
            };
            Box::new(OpenAiProvider::new(OpenAiConfig {
                base_url,
                api_key: std::env::var("OPENAI_API_KEY").ok(),
                model: a.model.clone(),
                max_tokens: 2048,
            })?)
        }
    })
}

/// Where no model's work has been measured yet.
fn warn_early() {
    if cfg!(any(windows, target_os = "linux")) {
        let os = if cfg!(windows) { "Windows" } else { "Linux" };
        eprintln!(
            "warning: myDive on {os} is an early test, tried only on spare machines: use it in a \
             virtual machine"
        );
    }
}

/// Choices on standard input; every other question where it was asked before.
struct ChoosesHere(Arc<dyn Confirmer>);

impl Confirmer for ChoosesHere {
    fn confirm(&self, what: &str) -> bool {
        self.0.confirm(what)
    }

    fn ask(&self, question: &mydive_core::Notice) -> bool {
        self.0.ask(question)
    }

    fn resume(&self) -> bool {
        self.0.resume()
    }

    fn choose(&self, question: &str, options: &[String]) -> Choice {
        eprintln!("\n{question}");
        for (i, o) in options.iter().enumerate() {
            eprintln!("  {}. {o}", i + 1);
        }
        let pick = if options.is_empty() {
            "Your answer"
        } else {
            "A number, or what to do instead"
        };
        eprintln!("{pick} (empty: leave it):");
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        choice(&line, options.len())
    }
}

fn choice(line: &str, options: usize) -> Choice {
    match (line.trim(), line.trim().parse::<usize>()) {
        ("", _) => Choice::Nothing,
        (_, Ok(n)) if (1..=options).contains(&n) => Choice::Option(n - 1),
        (words, _) => Choice::Words(words.to_string()),
    }
}

fn run(a: RunArgs) -> Result<bool> {
    warn_early();
    let perms = permissions();
    if !perms.accessibility || !perms.screen_recording {
        eprintln!(
            "warning: missing permissions (accessibility: {}, screen recording: {}); run `mydive doctor`",
            perms.accessibility, perms.screen_recording
        );
    }
    let mut provider = provider(&a)?;
    let platform: Arc<dyn Platform> =
        Arc::new(NativePlatform::new().hiding(&hidden_apps(&a.hide_apps)));
    let screen = Screen::new(platform.clone(), a.max_edge)?
        .with_format(a.image_format)
        .with_displays(a.displays)
        .with_controls(!a.no_controls);
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    ctrlc::set_handler(move || {
        if s.swap(true, Ordering::Relaxed) {
            std::process::exit(130); // second Ctrl+C: leave now
        }
        eprintln!("\nstopping after the current action (Ctrl+C again to quit now)");
    })?;
    let confirm = match a.confirm {
        Confirm::None => ConfirmMode::None,
        Confirm::Risky => ConfirmMode::Risky,
        Confirm::All => ConfirmMode::All,
    };
    let confirmer: Arc<dyn Confirmer> = match confirm {
        ConfirmMode::None => Arc::new(DenyAll),
        _ => Arc::new(DialogConfirmer {
            until_back: a.alone.is_some(),
        }),
    };
    let confirmer = Arc::new(ChoosesHere(confirmer));
    let opts = ExecutorOptions {
        confirm,
        takeover: match a.takeover {
            Takeover::Batch => TakeoverMode::Batch,
            Takeover::Strict => TakeoverMode::Strict,
            Takeover::Off => TakeoverMode::Off,
        },
        allow_terminal: a.allow_terminal,
        ..ExecutorOptions::default()
    };
    // One run on the desktop at a time: the app or the MCP server may be running one.
    let _desktop = mydive_core::RunLock::take()
        .context("cannot check for other myDive runs")?
        .context(mydive_core::notice::DESKTOP_BUSY.plain())?;
    let mut executor = Executor::new(platform, screen, opts, confirmer, stop)?;
    #[cfg(target_os = "macos")]
    let _awake = a.alone.and_then(|_| mydive_macos::KeepAwake::new());
    let run_opts = RunOptions {
        max_steps: a.max_steps,
        alone: a.alone.map(|m| mydive_core::Alone {
            max_time: std::time::Duration::from_secs(m * 60),
        }),
        verify: a.verify,
        log_dir: a.log_dir.clone(),
        instructions: match &a.profile {
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .with_context(|| format!("cannot read the profile {}", path.display()))?;
                let p = mydive_store::profiles::Profile::parse(&text, "profile");
                eprintln!("profile: {}", p.name);
                Some(p.instructions).filter(|i| !i.is_empty())
            }
            None => None,
        },
        choices: a.choices,
        spoken: a.spoken,
        ..RunOptions::default()
    };
    let mut on_event = |e: Event| match e {
        Event::Started {
            provider,
            data_location,
        } => {
            eprintln!("{provider}: screenshots are processed on {data_location}");
        }
        Event::Step {
            step,
            model_ms,
            actions,
            message,
            retries,
        } => {
            let retries = if retries > 0 {
                format!(" ({retries} JSON retries)")
            } else {
                String::new()
            };
            let msg = if message.is_empty() {
                String::new()
            } else {
                format!(" | {}", short(&message, 120))
            };
            let acts = if actions.is_empty() {
                "-".to_string()
            } else {
                actions.join(", ")
            };
            eprintln!("[{step:02}] model {model_ms:6.0} ms{retries} | {acts}{msg}");
        }
        Event::Verify { round, of } => {
            eprintln!("     verify {round}/{of}: asking the model to check its result")
        }
        Event::Acted { blocked: true, .. } => eprintln!("     blocked by a safety rule"),
        Event::Acted { .. } => {}
        Event::Note { text } => eprintln!("     {text}"),
        Event::Stock { state, summary } => eprintln!("     stock: {state:?}: {summary}"),
        Event::Waiting { why } => eprintln!("     {why}"),
        Event::Guide { text, .. } => eprintln!("     guide: {text}"),
    };
    let res = run_task(
        &a.task,
        provider.as_mut(),
        &mut executor,
        &run_opts,
        &mut on_event,
    );
    if a.json {
        println!("{}", serde_json::to_string(&res)?);
    } else {
        eprintln!(
            "-> {:?}: {}\n   {} steps, {} actions, {:.1} s ({:.1} s model), {} in / {} out tokens{}",
            res.status,
            res.message,
            res.steps,
            res.actions,
            res.wall_s,
            res.model_s,
            res.usage.input_tokens,
            res.usage.output_tokens,
            if res.cost_usd > 0.0 {
                format!(", ${:.4}", res.cost_usd)
            } else {
                String::new()
            }
        );
    }
    Ok(res.status == RunStatus::Done)
}

/// The settings saved in the myDive app, or the defaults when there is no app database.
fn app_settings() -> Settings {
    app_db_path()
        .filter(|p| p.exists())
        .and_then(|p| Store::open(&p).ok())
        .and_then(|st| st.settings().ok())
        .unwrap_or_default()
}

/// The apps hidden in the myDive app's settings plus those given with --hide-app.
fn hidden_apps(flags: &[String]) -> Vec<String> {
    let mut apps = app_settings().hidden_apps;
    apps.extend(flags.iter().cloned());
    apps
}

/// The do_task model: the app's settings, then any flag given here.
fn mcp_settings(a: &McpArgs) -> Settings {
    let mut s = app_settings();
    if let Some(p) = a.provider {
        s.provider = match p {
            ProviderKind::Ollama => StoreKind::Ollama,
            ProviderKind::Openrouter => StoreKind::Openrouter,
            ProviderKind::Openai => StoreKind::OpenaiCompat,
            ProviderKind::Anthropic => StoreKind::Anthropic,
            ProviderKind::Google => StoreKind::Google,
        };
    }
    if let Some(m) = &a.model {
        match s.provider {
            StoreKind::Ollama => s.ollama_model = m.clone(),
            StoreKind::Openrouter => s.openrouter_model = m.clone(),
            StoreKind::OpenaiCompat => s.openai_model = m.clone(),
            StoreKind::Anthropic => s.anthropic_model = m.clone(),
            StoreKind::Google => s.google_model = m.clone(),
        }
    }
    if let Some(h) = &a.ollama_host {
        s.ollama_host = h.clone();
    }
    if let Some(u) = &a.base_url {
        s.openai_base_url = u.clone();
    }
    if a.eu {
        s.openrouter_eu = true;
    }
    if let Some(f) = a.image_format {
        s.image_format = f;
    }
    s.hidden_apps.extend(a.hide_apps.iter().cloned());
    s
}

fn model_label(s: &Settings) -> String {
    let provider = match s.provider {
        StoreKind::Ollama => "ollama",
        StoreKind::Openrouter => "openrouter",
        StoreKind::OpenaiCompat => "openai",
        StoreKind::Anthropic => "anthropic",
        StoreKind::Google => "google",
    };
    format!("{provider}:{}", s.model())
}

fn mcp(a: McpArgs) -> Result<()> {
    let from_afar = a.ask_via == AskVia::Client;
    if from_afar && matches!(a.confirm, Confirm::None) {
        bail!("--ask-via client asks, --confirm none does not: choose one of them");
    }
    // stdout carries the protocol: every message of ours goes to stderr.
    warn_early();
    let perms = permissions();
    if !perms.accessibility || !perms.screen_recording {
        eprintln!(
            "mydive mcp: missing permissions (accessibility: {}, screen recording: {}) for the app that starts this server",
            perms.accessibility, perms.screen_recording
        );
    }
    let settings = mcp_settings(&a);
    let delegate = (!a.no_delegate).then(|| {
        let label = model_label(&settings);
        let data_location = settings
            .build_provider(&Keychain)
            .map(|p| p.data_location().text)
            .unwrap_or_else(|e| format!("nowhere yet: {e:#}"));
        let s = settings.clone();
        Delegate {
            label,
            data_location,
            build: Box::new(move || s.build_provider(&Keychain)),
            run_lock: mydive_core::run_lock::default_path(),
        }
    });
    let confirm = match a.confirm {
        Confirm::None => ConfirmMode::None,
        Confirm::Risky => ConfirmMode::Risky,
        Confirm::All => ConfirmMode::All,
    };
    let cfg = Config {
        max_edge: a.max_edge,
        image_format: settings.image_format,
        displays: settings.displays,
        screenshot_after: !a.no_screenshot_after,
        executor: ExecutorOptions {
            confirm,
            takeover: match a.takeover {
                Takeover::Off => TakeoverMode::Off,
                _ => TakeoverMode::Batch,
            },
            allow_terminal: a.allow_terminal,
            ..ExecutorOptions::default()
        },
        run: RunOptions {
            max_steps: settings.max_steps,
            verify: settings.verify,
            log_dir: a.log_dir.clone(),
            // do_task works like the app: with the profile active there.
            instructions: mydive_store::profiles::Profiles::app()
                .and_then(|ps| ps.instructions(settings.profile.as_deref())),
            ..RunOptions::default()
        },
        delegate,
    };
    let platform: Arc<dyn Platform> = Arc::new(NativePlatform::new().hiding(&settings.hidden_apps));
    let server = match confirm {
        _ if from_afar => {
            let wait = Duration::from_secs(a.ask_wait * 60);
            MydiveServer::asking_client(platform, ClientConfirmer::new(wait), cfg)?
        }
        ConfirmMode::None => MydiveServer::new(platform, Arc::new(DenyAll), cfg)?,
        _ => MydiveServer::new(platform, Arc::new(DialogConfirmer::default()), cfg)?,
    };
    eprintln!(
        "mydive mcp on stdio (do_task: {}, confirm: {:?}{})",
        if a.no_delegate {
            "off".to_string()
        } else {
            model_label(&settings)
        },
        confirm,
        if from_afar {
            ", asked through the client"
        } else {
            ""
        }
    );
    // The server runs on its own thread; the main thread keeps the run loop turning, so the
    // active app the guards read stays current (NSWorkspace updates it only through that loop).
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let serving = std::thread::spawn(move || runtime.block_on(server.serve_stdio()));
    desktop::run_main_loop_until(|| serving.is_finished());
    serving
        .join()
        .map_err(|_| anyhow::anyhow!("the MCP server thread panicked"))?
}

fn controls(hide_apps: &[String]) -> Result<bool> {
    let platform: Arc<dyn Platform> =
        Arc::new(NativePlatform::new().hiding(&hidden_apps(hide_apps)));
    let screen = Screen::new(platform.clone(), 1280)?;
    let t0 = Instant::now();
    let Some(view) = platform.ui_view() else {
        println!(
            "no controls readable (no front window, no Accessibility permission, or an app kept out of view)"
        );
        return Ok(false);
    };
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "{}",
        mydive_core::ui::render(&view, &|x, y| screen.to_model(x, y))
    );
    eprintln!(
        "{} controls (+{} not listed) read in {ms:.0} ms",
        view.controls.len(),
        view.more
    );
    Ok(true)
}

fn short(s: &str, n: usize) -> String {
    mydive_core::action::truncate(s, n)
}

fn doctor(ollama_host: &str, hide_apps: &[String], save: Option<&std::path::Path>) -> Result<()> {
    let p = permissions();
    let mark = |ok: bool| if ok { "ok" } else { "MISSING" };
    println!("accessibility (input):          {}", mark(p.accessibility));
    println!(
        "screen recording (screenshots): {}",
        mark(p.screen_recording)
    );
    if !p.accessibility || !p.screen_recording {
        println!("  {PERMISSIONS_HELP}");
    }
    for m in missing() {
        println!("MISSING: {m}");
    }
    let platform: Arc<dyn Platform> =
        Arc::new(NativePlatform::new().hiding(&hidden_apps(hide_apps)));
    let screen = Screen::new(platform.clone(), 1280)?;
    println!(
        "display: {:.0}x{:.0} points, model sees {}x{}",
        screen.logical().0,
        screen.logical().1,
        screen.model().0,
        screen.model().1
    );
    println!(
        "frontmost app: {}",
        platform.front_app().unwrap_or_else(|| "unknown".into())
    );
    println!("window: {:?}", platform.window_signature());
    println!("running inside: {:?}", platform.host_apps());
    if p.screen_recording {
        // Both formats, so the choice in the settings can be made on this display's numbers.
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            let screen = Screen::new(platform.clone(), 1280)?.with_format(format);
            let mut times = Vec::new();
            let mut size = 0;
            for _ in 0..5 {
                let t0 = Instant::now();
                let shot = screen.capture()?;
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
                if let (Some(note), ImageFormat::Png, 1) = (&shot.note, format, times.len()) {
                    println!("the model is told:\n{note}");
                }
                size = shot.data.len();
                if let Some(path) = save {
                    std::fs::write(path.with_extension(format.ext()), &*shot.data)?;
                }
            }
            times.sort_by(f64::total_cmp);
            println!(
                "capture + resize + {}: median {:.0} ms, {} KB",
                format.ext(),
                times[2],
                size / 1024
            );
        }
    }
    let url = format!("{}/api/version", ollama_host.trim_end_matches('/'));
    match http_get(&url) {
        Ok(v) => println!("ollama at {ollama_host}: {v}"),
        Err(e) => println!("ollama at {ollama_host}: not reachable ({e})"),
    }
    Ok(())
}

fn http_get(url: &str) -> Result<String> {
    let out = std::process::Command::new("curl")
        .args(["-s", "-m", "3", url])
        .output()?;
    if !out.status.success() {
        bail!("curl exit {}", out.status);
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_a_number_other_words_or_nothing() {
        assert_eq!(choice("2\n", 2), Choice::Option(1));
        for (line, words) in [
            ("3", "3"),
            ("0", "0"),
            (" only the title\n", "only the title"),
        ] {
            assert_eq!(choice(line, 2), Choice::Words(words.into()));
        }
        assert_eq!(choice("", 2), Choice::Nothing);
        assert_eq!(choice(" \n", 2), Choice::Nothing);
    }
}
