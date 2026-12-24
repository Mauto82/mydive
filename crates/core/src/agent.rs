//! The loop: screenshot -> model -> batch of actions -> screenshot ..., with a verification round
//! before a "done" is accepted, and timing for every phase.

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;

use crate::action::{Action, ActionResult, PlannedAction, Point};
use crate::executor::{Abort, Executor};
use crate::notice::{self, Notice};
use crate::prompts::{follow_up_task, guide_task};
use crate::provider::{Decision, Provider, Stop, Usage};
use crate::screen::{Shot, Waited};

/// The longest wait for the screen to stop moving before the model looks at it (after the
/// fixed settle): a playing video or a progress bar never stops, and the step goes on anyway.
pub const STILL_MAX: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub max_steps: u32,
    /// How many times a "done" is sent back for a check against a fresh screenshot before it is
    /// accepted. 2 gave the best results in the spike; 0 accepts the first "done".
    pub verify: u32,
    /// Screenshots, steps.jsonl and result.json go here when set.
    pub log_dir: Option<PathBuf>,
    /// The user's own instructions (the active profile), sent with the task.
    pub instructions: Option<String>,
    /// At the step limit, how many more steps a yes gives; 0 ends the run there (the CLI, the
    /// evals and do_task keep a fixed limit).
    pub more_steps: u32,
    /// Who judges at the step limit whether the task is done.
    pub at_limit: AtLimit,
    /// Guide mode (the app only): the model shows the user one action at a time and the user
    /// does it; nothing the model plans is run but screenshot and zoom.
    pub guide: Option<Guide>,
    /// The requests this one follows, oldest first (the app's voice conversation): "the
    /// result", "bigger" or "it" refer to them. Empty for a task on its own.
    pub previous: Vec<Previous>,
}

/// The request a task follows, and how it ended: the model starts every task from the screen
/// alone, and "multiply the result by 3" after "compute 12 × 7" gave 21 × 3 (experiments
/// section 50).
#[derive(Debug, Clone)]
pub struct Previous {
    pub task: String,
    /// The run's own last words (its message), or how it ended.
    pub outcome: String,
}

/// Guide mode's settings.
#[derive(Debug, Clone)]
pub struct Guide {
    /// The language the instructions are written in, e.g. Italian.
    pub language: String,
    /// The user's Done button: go on without waiting for the screen to change. Reset before
    /// each instruction.
    pub next: Arc<AtomicBool>,
    /// How long the screen must stay still after it changed (a word being typed).
    pub quiet: Duration,
    /// How long to wait for the user before the run ends.
    pub max_wait: Duration,
}

impl Guide {
    pub fn new(language: impl Into<String>, next: Arc<AtomicBool>) -> Self {
        Self {
            language: language.into(),
            next,
            quiet: Duration::from_secs(2),
            max_wait: Duration::from_secs(600),
        }
    }
}

/// At the step limit: the user is asked whether to go on, or the model first judges from the
/// screen whether the task is done, and the user is asked only when it says no.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AtLimit {
    #[default]
    AskUser,
    ModelJudges,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            max_steps: 30,
            verify: 2,
            log_dir: None,
            instructions: None,
            more_steps: 0,
            at_limit: AtLimit::AskUser,
            guide: None,
            previous: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Done,
    MaxSteps,
    /// The user moved the mouse.
    Takeover,
    /// The user refused a confirmation.
    Denied,
    /// The kill switch.
    Stopped,
    Refusal,
    ParseError,
    MaxTokens,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunResult {
    pub task: String,
    pub provider: String,
    pub status: RunStatus,
    pub message: String,
    /// When `message` is myDive's own and not the model's, for a page that translates it.
    #[serde(skip)]
    pub notice: Option<Notice>,
    pub steps: u32,
    pub actions: u32,
    pub wall_s: f64,
    pub model_s: f64,
    pub exec_s: f64,
    pub capture_s: f64,
    pub model_ms_per_step: Vec<u64>,
    pub usage: Usage,
    pub cost_usd: f64,
    pub verify_rounds: u32,
    /// Of the verification rounds, how many times the model acted instead of confirming.
    pub verify_acted: u32,
    pub action_errors: u32,
    pub json_retries: u32,
    /// Times the user took the mouse and then let the run go on.
    pub resumed: u32,
    /// How many times the run went on past its step limit.
    pub extended: u32,
    pub log_dir: Option<PathBuf>,
}

/// Progress for a UI or a terminal.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Started {
        provider: String,
        data_location: String,
    },
    Step {
        step: u32,
        model_ms: f64,
        actions: Vec<String>,
        message: String,
        retries: u32,
    },
    Verify {
        round: u32,
        of: u32,
    },
    /// A batch ran and the model is called again; `blocked` when a safety rule refused an action.
    Acted {
        step: u32,
        ok: bool,
        blocked: bool,
    },
    Note {
        text: String,
    },
    /// Guide mode: the user should do this. `at` is where, in logical points, for actions with
    /// a place; `typed` the text to type or the keys to press.
    Guide {
        step: u32,
        text: String,
        action: String,
        typed: Option<String>,
        at: Option<[f64; 2]>,
    },
}

pub fn run_task(
    task: &str,
    provider: &mut dyn Provider,
    executor: &mut Executor,
    opts: &RunOptions,
    on_event: &mut dyn FnMut(Event),
) -> RunResult {
    let mut res = RunResult {
        task: task.to_string(),
        provider: provider.label(),
        status: RunStatus::Error,
        message: String::new(),
        notice: None,
        steps: 0,
        actions: 0,
        wall_s: 0.0,
        model_s: 0.0,
        exec_s: 0.0,
        capture_s: 0.0,
        model_ms_per_step: Vec::new(),
        usage: Usage::default(),
        cost_usd: 0.0,
        verify_rounds: 0,
        verify_acted: 0,
        action_errors: 0,
        json_retries: 0,
        resumed: 0,
        extended: 0,
        log_dir: opts.log_dir.clone(),
    };
    let mut log = Log::open(opts.log_dir.as_ref());
    on_event(Event::Started {
        provider: provider.label(),
        data_location: provider.data_location().text,
    });
    let t0 = Instant::now();
    if let Err(end) = run_loop(task, provider, executor, opts, on_event, &mut res, &mut log) {
        let (status, why) = match end {
            End::Abort(Abort::Takeover(m)) => (RunStatus::Takeover, Notice::raw(m)),
            End::Abort(Abort::Denied(what)) => {
                (RunStatus::Denied, notice::DENIED.with(&[("what", &what)]))
            }
            End::Abort(Abort::Stopped) => (RunStatus::Stopped, notice::STOPPED.plain()),
            End::Error(e) => (RunStatus::Error, Notice::of(&e)),
        };
        res.status = status;
        res.message = why.text.clone();
        res.notice = Some(why);
    }
    res.wall_s = t0.elapsed().as_secs_f64();
    log.result(&res);
    res
}

enum End {
    Abort(Abort),
    Error(anyhow::Error),
}

impl From<anyhow::Error> for End {
    fn from(e: anyhow::Error) -> Self {
        End::Error(e)
    }
}

fn run_loop(
    task: &str,
    provider: &mut dyn Provider,
    ex: &mut Executor,
    opts: &RunOptions,
    on_event: &mut dyn FnMut(Event),
    res: &mut RunResult,
    log: &mut Log,
) -> Result<(), End> {
    // A follow-up carries what it follows for the whole run: its verification needs it too.
    let followed;
    let task = if opts.previous.is_empty() {
        task
    } else {
        followed = follow_up_task(task, &opts.previous);
        followed.as_str()
    };
    let shot = ex.screen.capture()?;
    res.capture_s += shot.capture_ms / 1000.0;
    log.shot("step00.png", &shot);
    let first = match &opts.guide {
        Some(g) => guide_task(ex.os(), task, &g.language),
        None => task.to_string(),
    };
    let mut decision = provider.start(ex.os(), &first, opts.instructions.as_deref(), &shot)?;
    // A "done" that answers a check is accepted; a "done" after more actions is checked again.
    let mut checked = false;

    let mut limit = opts.max_steps;
    let mut step = 0;
    loop {
        step += 1;
        if ex.stopped() {
            return Err(End::Abort(Abort::Stopped));
        }
        if step > limit {
            if opts.more_steps == 0 {
                break;
            }
            if !decision.done && opts.at_limit == AtLimit::ModelJudges {
                ex.settle();
                let shot = ex.screen.capture_still(STILL_MAX)?;
                res.capture_s += shot.capture_ms / 1000.0;
                log.shot(&format!("step{step:02}.limit.png"), &shot);
                account(res, &decision);
                on_event(Event::Note {
                    text: "step limit: is the task done?".into(),
                });
                decision = provider.at_limit(task, &shot)?;
                // Its own check of the screen: a done here is final.
                checked = decision.done;
            }
            // A done goes on to be checked and accepted; anything else needs the user's yes.
            if !decision.done
                && !ex.ask_user(&limit_question(limit, opts.more_steps, &decision.message))
            {
                break;
            }
            limit += opts.more_steps;
            res.extended += 1;
        }
        res.steps = step;
        account(res, &decision);
        on_event(Event::Step {
            step,
            model_ms: decision.model_ms,
            actions: decision
                .actions
                .iter()
                .map(|a| a.action.describe())
                .collect(),
            message: decision.message.clone(),
            retries: decision.retries,
        });

        let failure = match decision.stop {
            Stop::Normal => None,
            Stop::Refusal => Some(RunStatus::Refusal),
            Stop::ParseError => Some(RunStatus::ParseError),
            Stop::MaxTokens => Some(RunStatus::MaxTokens),
        };
        if let Some(status) = failure {
            res.status = status;
            res.message = decision.message;
            res.notice = decision.notice;
            return Ok(());
        }

        if decision.done && res.verify_rounds < opts.verify && !checked {
            res.verify_rounds += 1;
            ex.settle();
            let vshot = ex.screen.capture_still(STILL_MAX)?;
            res.capture_s += vshot.capture_ms / 1000.0;
            log.shot(&format!("step{step:02}.verify.png"), &vshot);
            log.step(json!({"step": step, "model_ms": decision.model_ms.round(), "usage": decision.usage,
                "message": decision.message, "verify": res.verify_rounds, "actions": [], "results": []}));
            on_event(Event::Verify {
                round: res.verify_rounds,
                of: opts.verify,
            });
            decision = provider.verify(task, &vshot)?;
            checked = true;
            if !decision.done {
                res.verify_acted += 1;
            }
            continue;
        }
        checked = false;
        if decision.done {
            res.status = RunStatus::Done;
            res.message = decision.message;
            return Ok(());
        }

        let t_exec = Instant::now();
        let mut results: Vec<ActionResult> = Vec::new();
        let mut failed = false;
        if let Some(g) = &opts.guide {
            results = guide_step(ex, g, &decision.actions, &decision.message, step, on_event)?;
            failed = results.first().is_some_and(|r| !r.ok);
            res.actions += u32::from(!results.is_empty());
        } else {
            let moved = ex.start_batch();
            if moved > crate::executor::TAKEOVER_PX {
                on_event(Event::Note {
                    text: format!(
                        "mouse moved {moved:.0} pt while the model was thinking: ignored"
                    ),
                });
            }

            // Run the batch in order; stop at the first failure.
            for pa in &decision.actions {
                if failed {
                    results.push(ActionResult::skipped(
                        &pa.id,
                        "not executed (earlier action failed)",
                    ));
                    continue;
                }
                let r = match ex.execute(pa) {
                    Ok(r) => r,
                    // The user took the mouse: pause and ask. Yes skips the rest of this batch, and
                    // the model gets a fresh look, since the user may have changed the screen.
                    Err(Abort::Takeover(why)) => {
                        on_event(Event::Note {
                            text: format!("paused: {why}"),
                        });
                        if !ex.resume_after_takeover() {
                            return Err(End::Abort(Abort::Takeover(why)));
                        }
                        res.resumed += 1;
                        on_event(Event::Note {
                            text: "resumed by the user".into(),
                        });
                        results.push(ActionResult::skipped(
                            &pa.id,
                            "not executed: the user took the mouse, then let you go on. The screen \
                             may have changed: look at it before acting again.",
                        ));
                        failed = true;
                        continue;
                    }
                    Err(abort) => return Err(End::Abort(abort)),
                };
                if !r.ok {
                    failed = true;
                    res.action_errors += 1;
                }
                if let Some(img) = &r.image {
                    res.capture_s += img.capture_ms / 1000.0;
                }
                results.push(r);
            }
            res.actions += decision.actions.len() as u32;
        }

        // Always hand the model a fresh view: if the batch did not end with an image, take one.
        let obs = if results.last().is_none_or(|r| r.image.is_none()) {
            ex.settle();
            let s = ex.screen.capture_still(STILL_MAX)?;
            res.capture_s += s.capture_ms / 1000.0;
            Some(s)
        } else {
            None
        };
        res.exec_s += t_exec.elapsed().as_secs_f64();
        let last = obs
            .as_ref()
            .or_else(|| results.last().and_then(|r| r.image.as_ref()));
        if let Some(last) = last {
            log.shot(&format!("step{step:02}.png"), last);
        }
        log.step(json!({
            "step": step, "model_ms": decision.model_ms.round(), "timing": decision.timing,
            "retries": decision.retries, "usage": decision.usage, "message": decision.message,
            "guide": opts.guide.is_some(),
            "actions": decision.actions,
            "results": results.iter().map(|r| json!({"ok": r.ok, "skipped": r.skipped,
                "text": if r.image.is_some() { "<image>" } else { r.text.as_str() }})).collect::<Vec<_>>(),
        }));

        on_event(Event::Acted {
            step,
            ok: !failed,
            blocked: results.iter().any(|r| r.text.starts_with("Blocked")),
        });
        decision = provider.step(&results, obs.as_ref())?;
    }
    res.status = RunStatus::MaxSteps;
    Ok(())
}

/// Guide mode, one turn: a look (screenshot, zoom, wait) is done here; any other first action is
/// shown to the user (Event::Guide) and the loop waits until they did it or pressed Done. The
/// rest of the batch is not used. Nothing reaches the executor: the user acts, not myDive.
fn guide_step(
    ex: &mut Executor,
    g: &Guide,
    actions: &[PlannedAction],
    message: &str,
    step: u32,
    on_event: &mut dyn FnMut(Event),
) -> Result<Vec<ActionResult>, End> {
    // glm wrote the instruction and planned nothing, turn after turn (VM, 2026-12-20): the
    // words are shown anyway and the wait is the same, so the loop never spins.
    let Some((first, rest)) = actions.split_first() else {
        let r = show_and_wait(ex, g, None, message, step, on_event, "instruction")?;
        return Ok(vec![r]);
    };
    let id = first.id.as_str();
    let looked = match &first.action {
        Action::Screenshot => Some(ActionResult::image(id, ex.screen.capture()?)),
        Action::Zoom { region } => Some(ActionResult::image(id, ex.screen.zoom(*region)?)),
        Action::Wait { secs } => {
            sleep(Duration::from_secs_f64(secs.clamp(0.0, 10.0)));
            Some(ActionResult::ok(id))
        }
        Action::Invalid { reason } => Some(ActionResult::error(id, reason.clone())),
        _ => None,
    };
    let mut results = vec![match looked {
        Some(r) => r,
        None => show_and_wait(ex, g, Some(&first.action), message, step, on_event, id)?,
    }];
    results.extend(rest.iter().map(|pa| {
        ActionResult::skipped(
            &pa.id,
            "not shown: in guide mode the user does one action per turn",
        )
    }));
    Ok(results)
}

fn show_and_wait(
    ex: &mut Executor,
    g: &Guide,
    action: Option<&Action>,
    message: &str,
    step: u32,
    on_event: &mut dyn FnMut(Event),
    id: &str,
) -> Result<ActionResult, End> {
    let on_shot = |p: Point| {
        let (x, y) = ex.screen.to_logical(p);
        [x, y]
    };
    let at = match action {
        Some(Action::Click { at: Some(p), .. } | Action::Scroll { at: Some(p), .. }) => {
            Some(on_shot(*p))
        }
        Some(Action::Drag { from, .. }) => Some(on_shot(*from)),
        Some(Action::MouseMove { to }) => Some(on_shot(*to)),
        Some(Action::Press { element } | Action::SetValue { element, .. }) => {
            ex.control_center(*element).map(|(x, y)| [x, y])
        }
        _ => None,
    };
    let typed = match action {
        Some(Action::Type { text } | Action::SetValue { text, .. }) => Some(text.clone()),
        Some(Action::Key { combo, repeat }) if *repeat > 1 => Some(format!("{combo} x{repeat}")),
        Some(Action::Key { combo, .. } | Action::HoldKey { combo, .. }) => Some(combo.clone()),
        _ => None,
    };
    g.next.store(false, Ordering::SeqCst);
    on_event(Event::Guide {
        step,
        text: message.trim().to_string(),
        action: action.map(Action::describe).unwrap_or_default(),
        typed,
        at,
    });
    let waited = ex.screen.wait_change(g.quiet, g.max_wait, &|| {
        ex.stopped() || g.next.load(Ordering::SeqCst)
    })?;
    if ex.stopped() {
        return Err(End::Abort(Abort::Stopped));
    }
    let what = match waited {
        Waited::Changed => {
            "The user acted and the screen changed. Check on the screenshot that your \
             instruction was followed before giving the next one."
        }
        Waited::Interrupted => {
            "The user pressed Done: they say they followed your instruction. Check on the \
             screenshot that it took effect."
        }
        Waited::TimedOut => {
            return Err(End::Error(anyhow::anyhow!(
                "guide mode: nothing changed on the screen for {} s",
                g.max_wait.as_secs()
            )));
        }
    };
    let text = if action.is_none() {
        format!(
            "You planned no action, so nothing could be pointed out on the screen: always plan \
             the one action, with its coordinates. {what}"
        )
    } else {
        what.to_string()
    };
    Ok(ActionResult::text(id, text))
}

/// The question at the step limit; the model's last words say where it got to.
fn limit_question(used: u32, more: u32, message: &str) -> Notice {
    let last: String = message.trim().chars().take(300).collect();
    if last.is_empty() {
        return notice::LIMIT.with(&[("used", &used), ("more", &more)]);
    }
    notice::LIMIT_LAST.with(&[("used", &used), ("last", &last), ("more", &more)])
}

fn account(res: &mut RunResult, d: &Decision) {
    res.model_s += d.model_ms / 1000.0;
    res.model_ms_per_step.push(d.model_ms.round() as u64);
    res.usage.add(&d.usage);
    res.cost_usd += d.cost_usd;
    res.json_retries += d.retries;
}

/// Run logs in the spike's layout, so its eval tools read them.
struct Log {
    dir: Option<PathBuf>,
    steps: Option<File>,
}

impl Log {
    fn open(dir: Option<&PathBuf>) -> Self {
        let Some(dir) = dir else {
            return Self {
                dir: None,
                steps: None,
            };
        };
        let ok = fs::create_dir_all(dir).is_ok();
        let steps = ok
            .then(|| File::create(dir.join("steps.jsonl")).ok())
            .flatten();
        Self {
            dir: ok.then(|| dir.clone()),
            steps,
        }
    }

    fn shot(&self, name: &str, shot: &Shot) {
        if let Some(dir) = &self.dir {
            // The extension follows the format actually sent.
            let name = std::path::Path::new(name).with_extension(shot.format.ext());
            let _ = fs::write(dir.join(name), shot.data.as_slice());
        }
    }

    fn step(&mut self, v: serde_json::Value) {
        if let Some(f) = &mut self.steps {
            let _ = writeln!(f, "{v}");
        }
    }

    fn result(&self, res: &RunResult) {
        if let Some(dir) = &self.dir {
            let _ = fs::write(
                dir.join("result.json"),
                serde_json::to_vec_pretty(res).unwrap_or_default(),
            );
        }
    }
}
