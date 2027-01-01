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
use crate::prompts::{
    alone_task, choices_task, follow_up_task, guide_task, spoken_task, task_with_choice,
    usable_options,
};
use crate::provider::{Decision, Progress, Provider, State, Stop, Usage, stoppable};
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
    /// Work with nobody at the computer: every max_steps the model takes stock and goes on from its
    /// notes, without a question, until the time is over or it is stuck. more_steps and at_limit
    /// are not used then.
    pub alone: Option<Alone>,
    /// Guide mode (the app only): the model shows the user one action at a time and the user
    /// does it; nothing the model plans is run but screenshot and zoom.
    pub guide: Option<Guide>,
    /// The requests this one follows, oldest first (the app's voice conversation): "the
    /// result", "bigger" or "it" refer to them. Empty for a task on its own.
    pub previous: Vec<Previous>,
    /// The model may stop once and offer two or three ways to go on (Confirmer::choose). Not when
    /// working alone, nor in guide mode.
    pub choices: bool,
    /// The task was said, and its answer is for the ears: a question the model can answer by itself
    /// is answered in the first reply, which is not checked against the screen.
    pub spoken: bool,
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

/// Working alone.
#[derive(Debug, Clone, Copy)]
pub struct Alone {
    /// How long before the user is asked whether to go on. Time spent waiting for the user does
    /// not count.
    pub max_time: Duration,
}

/// Stuck this many times in a row, the run stops and waits for the user. After the first the model
/// is told to try another way.
const STUCK_MAX: u32 = 2;

/// Time to finish and check for a run that says it is done when its time is over.
const FINISHING: Duration = Duration::from_secs(120);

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
            alone: None,
            guide: None,
            previous: Vec::new(),
            choices: false,
            spoken: false,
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
    /// The model offered ways to go on and the user picked none.
    NotChosen,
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
    /// Working alone, the model took stock and goes on.
    Stock {
        state: State,
        summary: String,
    },
    /// The run waits for the user (a locked screen).
    Waiting {
        why: Notice,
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
    let ended = stoppable(executor.stop_flag(), || {
        run_loop(task, provider, executor, opts, on_event, &mut res, &mut log)
    });
    if let Err(end) = ended {
        let (status, why) = match end {
            // A stop gives up the request under way, which comes back as an error.
            End::Error(_) if executor.stopped() => (RunStatus::Stopped, notice::STOPPED.plain()),
            End::Abort(Abort::Takeover(m)) => (RunStatus::Takeover, Notice::raw(m)),
            End::Abort(Abort::Denied(what)) => {
                (RunStatus::Denied, notice::DENIED.with(&[("what", &what)]))
            }
            End::Abort(Abort::DeniedScripts(app)) => (
                RunStatus::Denied,
                notice::DENIED_SCRIPTS.with(&[("app", &app)]),
            ),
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

impl From<Abort> for End {
    fn from(a: Abort) -> Self {
        End::Abort(a)
    }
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
    let said;
    let task = if opts.spoken {
        said = spoken_task(task);
        said.as_str()
    } else {
        task
    };
    ex.wait_unlocked(&mut || say_locked(on_event))?;
    let shot = ex.screen.capture()?;
    res.capture_s += shot.capture_ms / 1000.0;
    log.shot("step00.png", &shot);
    let first = match &opts.guide {
        Some(g) => guide_task(ex.os(), task, &g.language),
        None if opts.alone.is_some() => alone_task(task),
        None if opts.choices => {
            provider.offer_choices();
            choices_task(task)
        }
        None => task.to_string(),
    };
    // The task and, once the user has chosen a way, the choice.
    let mut task = task.to_string();
    let mut asked = false;
    let mut alone = opts.alone.map(OnItsOwn::new);
    let mut decision = provider.start(ex.os(), &first, opts.instructions.as_deref(), &shot)?;
    // A "done" that answers a check is accepted; a "done" after more actions is checked again.
    let mut checked = false;
    // Checks since the last stock-taking: hours later a done is checked again.
    let mut verified = 0;

    let mut limit = opts.max_steps;
    let mut step = 0;
    loop {
        step += 1;
        if ex.stopped() {
            return Err(End::Abort(Abort::Stopped));
        }
        if let Some(a) = &mut alone {
            // A done at the limit goes on to be checked and accepted, as below.
            if (step > limit || a.time_over(ex)) && !decision.done && decision.stop == Stop::Normal
            {
                account(res, &decision);
                let Some(d) = a.take_stock(&task, provider, ex, on_event, res, log, step)? else {
                    break;
                };
                decision = d;
                checked = false;
                verified = 0;
                limit = step + opts.max_steps.max(1) - 1;
                res.extended += 1;
            }
        } else if step > limit {
            if opts.more_steps == 0 {
                break;
            }
            if !decision.done && opts.at_limit == AtLimit::ModelJudges {
                let shot = look(ex, res, on_event)?;
                log.shot(&format!("step{step:02}.limit.png"), &shot);
                account(res, &decision);
                on_event(Event::Note {
                    text: "step limit: is the task done?".into(),
                });
                decision = provider.at_limit(&task, &shot)?;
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

        // A question to the user: with ways to go on, or one only they can answer (a name). One per
        // run: a second one is the model's last word, as any other.
        let options = usable_options(&decision.options);
        let asks = decision.options.len() > 1 && !options.is_empty() || is_question(&decision);
        if opts.choices && asks && !asked {
            asked = true;
            log.step(
                json!({"step": step, "model_ms": decision.model_ms.round(), "usage": decision.usage,
                "message": decision.message, "options": options, "actions": [], "results": []}),
            );
            match ex.choose(&decision.message, &options) {
                Some(picked) => {
                    task = task_with_choice(&task, &decision.message, &picked);
                    let shot = look(ex, res, on_event)?;
                    log.shot(&format!("step{step:02}.chosen.png"), &shot);
                    decision = provider.chosen(&picked, &shot)?;
                    checked = false;
                    continue;
                }
                None if ex.stopped() => return Err(End::Abort(Abort::Stopped)),
                // A courtesy after a done already checked: it stays done.
                None if options.is_empty() && decision.done && checked => {}
                // Left alone, nothing more is done: not even a check, which could act on a guess.
                None => {
                    res.status = RunStatus::NotChosen;
                    res.message = options
                        .iter()
                        .fold(decision.message, |m, o| format!("{m}\n- {o}"));
                    return Ok(());
                }
            }
        }

        // A spoken question answered at once did nothing the screen could show.
        let answered = opts.spoken && step == 1;
        if decision.done && verified < opts.verify && !checked && !answered {
            verified += 1;
            res.verify_rounds += 1;
            let vshot = look(ex, res, on_event)?;
            log.shot(&format!("step{step:02}.verify.png"), &vshot);
            log.step(json!({"step": step, "model_ms": decision.model_ms.round(), "usage": decision.usage,
                "message": decision.message, "verify": res.verify_rounds, "actions": [], "results": []}));
            on_event(Event::Verify {
                round: verified,
                of: opts.verify,
            });
            decision = provider.verify(&task, &vshot)?;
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
                if ex.wait_unlocked(&mut || say_locked(on_event))? {
                    results.push(ActionResult::skipped(
                        &pa.id,
                        "not executed: the user locked the screen and has unlocked it now. The \
                         screen may have changed: look at it before acting again.",
                    ));
                    failed = true;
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
            Some(look(ex, res, on_event)?)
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

/// The screen as it is now, still, and not the lock screen.
fn look(
    ex: &mut Executor,
    res: &mut RunResult,
    on_event: &mut dyn FnMut(Event),
) -> Result<Shot, End> {
    ex.wait_unlocked(&mut || say_locked(on_event))?;
    ex.settle();
    let shot = ex.screen.capture_still(STILL_MAX)?;
    res.capture_s += shot.capture_ms / 1000.0;
    Ok(shot)
}

fn say_locked(on_event: &mut dyn FnMut(Event)) {
    on_event(Event::Waiting {
        why: notice::LOCKED.plain(),
    });
}

/// What follows a stock-taking.
#[derive(Debug, PartialEq)]
enum Next {
    GoOn,
    /// The time is over but it says it is done: a little longer, to end the task and be checked.
    Finish,
    AskTime,
    AskStuck,
}

/// A run with nobody at the computer, from one stock-taking to the next.
struct OnItsOwn {
    max_time: Duration,
    /// Working time after which the user is asked.
    until: Duration,
    started: Instant,
    /// The summary of the last time.
    before: Option<String>,
    stuck: u32,
    /// The last time it said the task was done, and it was not.
    said_done: bool,
    /// The time to finish (FINISHING) was given: once, or it could be asked for again and again.
    finishing: bool,
}

impl OnItsOwn {
    fn new(a: Alone) -> Self {
        Self {
            max_time: a.max_time,
            until: a.max_time,
            started: Instant::now(),
            before: None,
            stuck: 0,
            said_done: false,
            finishing: false,
        }
    }

    /// The time worked: without the waits for the user.
    fn worked(&self, ex: &Executor) -> Duration {
        self.started.elapsed().saturating_sub(ex.waited())
    }

    fn time_over(&self, ex: &Executor) -> bool {
        self.worked(ex) >= self.until
    }

    /// The model says where the work is and starts over from its notes: the conversation would
    /// not fit otherwise, and the notes are what the next stretch is judged against. The user is
    /// asked only when the time is over or the work does not advance, however long that takes.
    /// `None`: the run ends here.
    #[allow(clippy::too_many_arguments)]
    fn take_stock(
        &mut self,
        task: &str,
        provider: &mut dyn Provider,
        ex: &mut Executor,
        on_event: &mut dyn FnMut(Event),
        res: &mut RunResult,
        log: &mut Log,
        step: u32,
    ) -> Result<Option<Decision>, End> {
        let mut shot = look(ex, res, on_event)?;
        log.shot(&format!("step{step:02}.stock.png"), &shot);
        let p = provider.progress(task, self.before.as_deref(), &shot)?;
        if ex.stopped() {
            return Err(End::Abort(Abort::Stopped));
        }
        res.model_s += p.model_ms / 1000.0;
        res.usage.add(&p.usage);
        res.cost_usd += p.cost_usd;
        res.json_retries += p.retries;
        self.stuck = if p.state == State::Stuck {
            self.stuck + 1
        } else {
            0
        };
        log.step(
            json!({"step": step, "model_ms": p.model_ms.round(), "usage": p.usage,
            "stock": p.state, "summary": p.summary, "notes": p.notes,
            "worked_s": self.worked(ex).as_secs(), "actions": [], "results": []}),
        );
        on_event(Event::Stock {
            state: p.state,
            summary: p.summary.clone(),
        });
        // Done is not taken at its word: the model says it again from the screen, and it is checked.
        // It gets one more stretch for that, or a done that never comes would go on for ever.
        let question = match self.next(p.state, self.time_over(ex)) {
            Next::GoOn => None,
            Next::Finish => {
                self.finishing = true;
                self.until = self.worked(ex) + FINISHING;
                None
            }
            Next::AskTime => Some(self.ask_time(&p)),
            Next::AskStuck => Some(notice::ALONE_STUCK.with(&[("summary", &p.summary)])),
        };
        if let Some(q) = question {
            let yes = ex.ask_user(&q);
            if ex.stopped() {
                return Err(End::Abort(Abort::Stopped));
            }
            if !yes {
                res.message = p.summary;
                return Ok(None);
            }
            self.until = self.worked(ex) + self.max_time;
            self.stuck = 0;
            self.finishing = false;
            // The user was here: the screen is not the one the notes were taken on.
            shot = look(ex, res, on_event)?;
        }
        self.said_done = p.state == State::Done;
        ex.forgotten();
        let stuck = p.state == State::Stuck;
        let decision = provider.start_over(&p, step - 1, stuck, &shot)?;
        self.before = Some(p.summary);
        Ok(Some(decision))
    }

    fn next(&self, state: State, over: bool) -> Next {
        let claims = state == State::Done;
        if claims && !self.said_done && !over {
            Next::GoOn
        } else if claims && !self.said_done && !self.finishing {
            Next::Finish
        } else if over {
            Next::AskTime
        } else if claims || self.stuck >= STUCK_MAX {
            Next::AskStuck
        } else {
            Next::GoOn
        }
    }

    fn ask_time(&self, p: &Progress) -> Notice {
        let minutes = self.max_time.as_secs().div_ceil(60);
        notice::ALONE_TIME.with(&[("minutes", &minutes), ("summary", &p.summary)])
    }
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

/// An answer with no actions that ends by asking something.
fn is_question(d: &Decision) -> bool {
    d.actions.is_empty() && d.message.trim_end().ends_with('?')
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saying_done_now_and_then_does_not_stretch_the_time() {
        let mut run = OnItsOwn::new(Alone {
            max_time: Duration::ZERO,
        });
        assert_eq!(run.next(State::Done, true), Next::Finish);
        // It got its two minutes, then said it was not done, then done again.
        run.finishing = true;
        assert_eq!(run.next(State::Advancing, false), Next::GoOn);
        assert_eq!(run.next(State::Done, true), Next::AskTime);
        // Before the time is over, done twice in a row without ending the task is being stuck.
        assert_eq!(run.next(State::Done, false), Next::GoOn);
        run.said_done = true;
        assert_eq!(run.next(State::Done, false), Next::AskStuck);
    }
}
