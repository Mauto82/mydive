//! mydive command line: `mydive run "task"`, `mydive doctor`.
//!
//! API keys come from the environment here (development, tests, evals). The app keeps them in
//! the system keychain.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use mydive_core::executor::{
    ConfirmMode, Confirmer, DenyAll, Executor, ExecutorOptions, TakeoverMode,
};
use mydive_core::provider::ollama::{DEFAULT_HOST, OllamaConfig, OllamaProvider};
use mydive_core::provider::openai::{OpenAiConfig, OpenAiProvider};
use mydive_core::{Event, Platform, Provider, RunOptions, RunStatus, Screen, run_task};
use mydive_macos::{DialogConfirmer, MacPlatform, permissions};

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
    /// Check permissions, the display, capture speed and the model server.
    Doctor {
        #[arg(long, default_value = DEFAULT_HOST)]
        ollama_host: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum ProviderKind {
    Ollama,
    Openrouter,
    /// Any OpenAI-compatible server (--base-url, key in OPENAI_API_KEY if needed).
    Openai,
}

#[derive(Clone, Copy, ValueEnum)]
enum Confirm {
    None,
    Risky,
    All,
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
    #[arg(long, default_value = "glm-5.4:cloud")]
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
    #[arg(long, value_enum, default_value = "risky")]
    confirm: Confirm,
    #[arg(long, value_enum, default_value = "batch")]
    takeover: Takeover,
    #[arg(long)]
    allow_terminal: bool,
    /// Long edge of the screenshots sent to the model.
    #[arg(long, default_value_t = 1280)]
    max_edge: u32,
    /// Save screenshots, steps.jsonl and result.json here.
    #[arg(long)]
    log_dir: Option<PathBuf>,
    /// Print the result as JSON on stdout.
    #[arg(long)]
    json: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let out = match cli.cmd {
        Cmd::Run(args) => run(args),
        Cmd::Doctor { ollama_host } => doctor(&ollama_host).map(|_| true),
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

fn provider(a: &RunArgs) -> Result<Box<dyn Provider>> {
    Ok(match a.provider {
        ProviderKind::Ollama => {
            let mut cfg = OllamaConfig::new(&a.model);
            cfg.host = a.ollama_host.clone();
            Box::new(OllamaProvider::new(cfg)?)
        }
        ProviderKind::Openrouter => {
            let key = std::env::var("OPENROUTER_API_KEY").context("set OPENROUTER_API_KEY")?;
            Box::new(OpenAiProvider::new(OpenAiConfig::openrouter(
                &a.model, key, a.eu,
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

fn run(a: RunArgs) -> Result<bool> {
    let perms = permissions();
    if !perms.accessibility || !perms.screen_recording {
        eprintln!(
            "warning: missing permissions (accessibility: {}, screen recording: {}); run `mydive doctor`",
            perms.accessibility, perms.screen_recording
        );
    }
    let mut provider = provider(&a)?;
    let platform: Arc<dyn Platform> = Arc::new(MacPlatform::new());
    let screen = Screen::new(platform.clone(), a.max_edge)?;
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
        _ => Arc::new(DialogConfirmer),
    };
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
    let mut executor = Executor::new(platform, screen, opts, confirmer, stop)?;
    let run_opts = RunOptions {
        max_steps: a.max_steps,
        verify: a.verify,
        log_dir: a.log_dir.clone(),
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
        Event::Note { text } => eprintln!("     {text}"),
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

fn short(s: &str, n: usize) -> String {
    mydive_core::action::truncate(s, n)
}

fn doctor(ollama_host: &str) -> Result<()> {
    let p = permissions();
    let mark = |ok: bool| if ok { "ok" } else { "MISSING" };
    println!("accessibility (input):          {}", mark(p.accessibility));
    println!(
        "screen recording (screenshots): {}",
        mark(p.screen_recording)
    );
    if !p.accessibility || !p.screen_recording {
        println!(
            "  grant them in System Settings > Privacy & Security to the app that runs mydive (your terminal), then restart it"
        );
    }
    let platform: Arc<dyn Platform> = Arc::new(MacPlatform::new());
    let screen = Screen::new(platform.clone(), 1280)?;
    println!(
        "display: {:.0}x{:.0} points, model sees {}x{}",
        screen.logical.0, screen.logical.1, screen.model.0, screen.model.1
    );
    println!(
        "frontmost app: {}",
        platform.front_app().unwrap_or_else(|| "unknown".into())
    );
    println!("window: {:?}", platform.window_signature());
    println!("running inside: {:?}", platform.host_apps());
    if p.screen_recording {
        let mut times = Vec::new();
        let mut size = 0;
        for _ in 0..5 {
            let t0 = Instant::now();
            let shot = screen.capture()?;
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            size = shot.png.len();
        }
        times.sort_by(f64::total_cmp);
        println!(
            "capture + resize + PNG: median {:.0} ms, {} KB",
            times[2],
            size / 1024
        );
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
