//! A task from the orb, typed or spoken: one run at a time, on a thread of its own. Progress
//! reaches the windows as `agent-event`, the end as `agent-finished`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mydive_core::executor::{ConfirmMode, Executor, ExecutorOptions, TakeoverMode};
use mydive_core::prompts::FOLLOWS_MAX;
use mydive_core::{
    Event, Guide, Notice, Platform, Previous, Provider, RunLock, RunOptions, RunResult, Screen,
    run_task,
};
use mydive_store::profiles::Profiles;
use mydive_store::{Confirm, Keychain, Settings};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::language::ui_lang;
use crate::questions::HudConfirmer;
use crate::system::Desktop;
use crate::{AppState, CmdResult, aloud, err, guide, hud, notices, talk};

#[derive(Default)]
pub struct Tasks {
    running: AtomicBool,
    stop: Arc<AtomicBool>,
    /// Guide mode's Done button (guide_next): the run goes on without waiting for the screen.
    guide_next: Arc<AtomicBool>,
    /// The orb's guide toggle (set_guide_mode): a spoken command follows it like a typed one.
    guide_mode: AtomicBool,
    /// The runs of the voice conversation, oldest first, each task and how it ended: a command
    /// said in the conversation follows them all (RunOptions previous), so "the result",
    /// "bigger" or "inside it" mean something however many commands back. A spoken command
    /// with the wake word starts it afresh.
    conversation: Mutex<Vec<Previous>>,
}

impl Tasks {
    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn guide_mode(&self) -> bool {
        self.guide_mode.load(Ordering::SeqCst)
    }

    /// The runs a spoken command follows; one outside a conversation starts it afresh.
    pub fn previous(&self, follows: bool) -> Vec<Previous> {
        let mut conversation = self.conversation.lock().unwrap();
        if !follows {
            conversation.clear();
        }
        conversation.clone()
    }

    fn remember(&self, task: &str, finished: &Finished) {
        let said = &finished.message.text;
        let mut conversation = self.conversation.lock().unwrap();
        conversation.push(Previous {
            task: task.to_string(),
            outcome: if said.is_empty() {
                finished.status.clone()
            } else {
                said.clone()
            },
        });
        let over = conversation.len().saturating_sub(FOLLOWS_MAX);
        conversation.drain(..over);
    }
}

/// Everything a run needs, ready before its thread starts.
struct Job {
    /// One run on the desktop at a time, also against the CLI and the MCP server.
    desktop: RunLock,
    task: String,
    guide: bool,
    previous: Vec<Previous>,
    /// Said, not typed.
    spoken: bool,
    settings: Settings,
    provider: Box<dyn Provider>,
    log_dir: Option<PathBuf>,
}

/// Starts a task. Off the main thread: it reads the provider's key, and macOS may ask the user
/// about the keychain.
pub fn begin(
    app: &AppHandle,
    task: String,
    guide: bool,
    previous: Vec<Previous>,
    spoken: bool,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let task = task.trim().to_string();
    if task.is_empty() {
        return Err(notices::TASK_EMPTY.plain());
    }
    if state.tasks.running.swap(true, Ordering::SeqCst) {
        return Err(notices::TASK_RUNNING.plain());
    }
    // Before the key is read: a stop while macOS asks about the keychain ends the run too.
    state.tasks.stop.store(false, Ordering::SeqCst);
    state.talk.close();
    let job = match prepare(&state, task, guide, previous) {
        Ok(job) => Job { spoken, ..job },
        Err(e) => {
            state.tasks.running.store(false, Ordering::SeqCst);
            talk::listen_always(app);
            return Err(e);
        }
    };
    hud::run_starts(app);
    let app = app.clone();
    std::thread::spawn(move || run(&app, job));
    Ok(())
}

/// Fails here, not on the run's thread, when the desktop is taken or a key is missing.
fn prepare(state: &AppState, task: String, guide: bool, previous: Vec<Previous>) -> CmdResult<Job> {
    let desktop = match RunLock::take() {
        Ok(Some(lock)) => lock,
        Ok(None) => return Err(mydive_core::notice::DESKTOP_BUSY.plain()),
        Err(e) => return Err(notices::LOCK_FAILED.with(&[("detail", &e)])),
    };
    let settings = state.settings().map_err(err)?;
    let provider = settings.build_provider(&Keychain).map_err(err)?;
    let log_dir = settings.keep_run_logs.then(|| {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        state.data_dir.join("runs").join(stamp.to_string())
    });
    Ok(Job {
        desktop,
        task,
        guide,
        previous,
        spoken: false,
        settings,
        provider,
        log_dir,
    })
}

fn run(app: &AppHandle, mut job: Job) {
    let state = app.state::<AppState>();
    // Claude's calls through the socket wait while the app's own run acts.
    let turn = state.clients.turn();
    let turn = turn.lock().unwrap_or_else(|p| p.into_inner());
    let finished = match execute(app, &mut job) {
        Ok(res) => {
            if let Err(e) = state.store.lock().unwrap().record_run(&res) {
                eprintln!("cannot record the run: {e:#}");
            }
            Finished::from(&res)
        }
        Err(e) => Finished {
            status: "error".into(),
            message: Notice::of(&e),
            ..Finished::default()
        },
    };
    state.tasks.remember(&job.task, &finished);
    drop(job.desktop);
    guide::mark(app, None, "", 0);
    // Before the run counts as over: always mode must not open the microphone under the voice.
    let words = aloud::reads(&job.settings, job.spoken)
        .then(|| aloud::ending(&job.settings, &finished.status, &finished.message))
        .flatten();
    let speaking = words.and_then(|words| talk::say(app, &words));
    state.tasks.running.store(false, Ordering::SeqCst);
    // A run stopped mid-batch (takeover, the kill switch) sends no event after its actions:
    // its last bubble must take clicks.
    state.hud.acting(false);
    // The HUD stays, with how it ended in a bubble it sizes itself to.
    let _ = app.emit("agent-finished", finished);
    // Claude's calls wait for this too: Escape is myDive's while it speaks, and theirs would be lost.
    if let Some(speaking) = speaking {
        talk::hear_out(app, speaking);
    }
    drop(turn);
    talk::listen_always(app);
}

fn execute(app: &AppHandle, job: &mut Job) -> anyhow::Result<RunResult> {
    let state = app.state::<AppState>();
    let settings = &job.settings;
    let platform: Arc<dyn Platform> = Arc::new(Desktop::new().hiding(&settings.hidden_apps));
    let screen = Screen::new(platform.clone(), settings.max_edge)?
        .with_format(settings.image_format)
        .with_displays(settings.displays)
        .with_controls(true);
    let opts = ExecutorOptions {
        confirm: match settings.confirm {
            Confirm::Risky => ConfirmMode::Risky,
            Confirm::All => ConfirmMode::All,
        },
        takeover: TakeoverMode::Batch,
        ..ExecutorOptions::default()
    };
    // In guide mode the user does every step: there is nobody to go on without.
    let alone = !job.guide && settings.at_limit == mydive_store::AtLimit::Alone;
    let stop = state.tasks.stop.clone();
    let confirmer = Arc::new(HudConfirmer::for_run(
        app,
        stop.clone(),
        alone,
        job.spoken,
        aloud::reads(settings, job.spoken),
    ));
    let mut executor = Executor::new(platform, screen, opts, confirmer.clone(), stop)?;
    let run_opts = RunOptions {
        max_steps: settings.max_steps,
        verify: settings.verify,
        log_dir: job.log_dir.take(),
        instructions: Profiles::app().and_then(|ps| ps.instructions(settings.profile.as_deref())),
        more_steps: settings.more_steps,
        at_limit: match settings.at_limit {
            mydive_store::AtLimit::Model => mydive_core::AtLimit::ModelJudges,
            _ => mydive_core::AtLimit::AskUser,
        },
        alone: alone.then(|| mydive_core::Alone {
            max_time: Duration::from_secs(60 * u64::from(settings.alone_minutes.max(1))),
        }),
        guide: job.guide.then(|| {
            let language = match ui_lang(settings.language) {
                "it" => "Italian",
                _ => "English",
            };
            Guide::new(language, state.tasks.guide_next.clone())
        }),
        previous: std::mem::take(&mut job.previous),
        // Alone there is nobody to choose; in guide mode the user already decides every step.
        choices: !alone && !job.guide,
        // Guide mode has its own words for what it says.
        spoken: job.spoken && !job.guide,
    };
    let guide = job.guide;
    let mut on_event = |e: Event| {
        confirmer.working(!matches!(e, Event::Waiting { .. }));
        show(app, guide, e);
    };
    Ok(run_task(
        &job.task,
        job.provider.as_mut(),
        &mut executor,
        &run_opts,
        &mut on_event,
    ))
}

/// An event of the run, on the screen: the bubble, and in guide mode the mark where the user
/// should act until the next event.
fn show(app: &AppHandle, guide: bool, e: Event) {
    if guide {
        match &e {
            Event::Guide {
                at, action, step, ..
            } => guide::mark(app, *at, action, *step),
            _ => guide::mark(app, None, "", 0),
        }
    }
    app.state::<AppState>().hud.acting(acts(guide, &e));
    let _ = app.emit("agent-event", e);
}

/// Whether actions run right after this event. In guide mode nothing does: the guide bubble takes
/// clicks.
fn acts(guide: bool, e: &Event) -> bool {
    !guide && matches!(e, Event::Step { actions, .. } if !actions.is_empty())
}

#[derive(Clone, Default, Serialize)]
struct Finished {
    status: String,
    /// The model's words, or a notice.
    message: Notice,
    steps: u32,
    wall_s: f64,
    input_tokens: u64,
    output_tokens: u64,
    cost_usd: f64,
}

impl From<&RunResult> for Finished {
    fn from(r: &RunResult) -> Self {
        Self {
            status: serde_json::to_value(r.status)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
            message: r.notice.clone().unwrap_or_else(|| Notice::raw(&r.message)),
            steps: r.steps,
            wall_s: r.wall_s,
            input_tokens: r.usage.input_tokens,
            output_tokens: r.usage.output_tokens,
            cost_usd: r.cost_usd,
        }
    }
}

/// Off the main thread, as when a spoken command starts a task: it reads the provider's key.
#[tauri::command]
pub async fn start_task(app: AppHandle, task: String, guide: Option<bool>) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        begin(&app, task, guide.unwrap_or(false), Vec::new(), false)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn stop_task(state: State<AppState>) {
    state.tasks.stop();
    state.questions.no_to_all();
}

/// The orb's guide toggle, so that spoken commands follow it too.
#[tauri::command]
pub fn set_guide_mode(state: State<AppState>, on: bool) {
    state.tasks.guide_mode.store(on, Ordering::SeqCst);
}

/// Guide mode's Done: the user did what the bubble says, whether or not the screen shows it.
#[tauri::command]
pub fn guide_next(state: State<AppState>) {
    state.tasks.guide_next.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(status: &str, message: &str) -> Finished {
        Finished {
            status: status.into(),
            message: Notice::raw(message),
            ..Finished::default()
        }
    }

    #[test]
    fn a_conversation_goes_on_until_a_command_starts_afresh() {
        let tasks = Tasks::default();
        let told = |follows| -> Vec<(String, String)> {
            let previous = tasks.previous(follows).into_iter();
            previous.map(|p| (p.task, p.outcome)).collect()
        };
        assert_eq!(told(true), []);
        tasks.remember("draw a circle", &ended("done", "The circle is there"));
        // A run with no words of its own is told by how it ended.
        tasks.remember("make it green", &ended("stopped", ""));
        let both = [
            ("draw a circle".into(), "The circle is there".into()),
            ("make it green".into(), "stopped".into()),
        ];
        assert_eq!(told(true), both);
        assert_eq!(told(true), both, "asking does not use it up");
        assert_eq!(told(false), []);
        assert_eq!(told(true), [], "and the old one is gone");
    }

    #[test]
    fn a_conversation_keeps_the_latest_runs() {
        let tasks = Tasks::default();
        for n in 0..FOLLOWS_MAX + 3 {
            tasks.remember(&format!("task {n}"), &ended("done", "ok"));
        }
        let kept = tasks.previous(true);
        assert_eq!(kept.len(), FOLLOWS_MAX);
        assert_eq!(kept[0].task, "task 3");
    }

    #[test]
    fn only_a_step_with_actions_acts() {
        let step = |actions: &[&str]| Event::Step {
            step: 1,
            model_ms: 0.0,
            actions: actions.iter().map(|a| a.to_string()).collect(),
            message: String::new(),
            retries: 0,
        };
        assert!(acts(false, &step(&["click"])));
        assert!(!acts(false, &step(&[])), "the last step says it is done");
        assert!(!acts(true, &step(&["click"])), "the user does it");
        let acted = Event::Acted {
            step: 1,
            ok: true,
            blocked: false,
        };
        assert!(!acts(false, &acted));
    }
}
