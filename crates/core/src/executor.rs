//! Runs planned actions on the desktop through a [`Platform`], with mydive's safety rules:
//! no keystrokes into the app running myDive, no terminals, confirmation for risky combos, and
//! a stop when the user takes the mouse.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow, bail};

use crate::action::{Action, ActionResult, Button, Direction, PlannedAction, truncate};
use crate::far::{About, CODE_BEFORE, Question, Script, invisible};
use crate::keys::{MODIFIERS, as_typed, has, parse_combo};
use crate::names::meant_for;
use crate::notice::{self, Notice};
use crate::os::Os;
use crate::platform::{
    Focus, Platform, Spot, TypingTarget, UNREADABLE, UiTarget, WindowSig, bundle_name,
    without_extension,
};
use crate::screen::Screen;
use crate::scripts::{
    MAX_SCRIPT_CHARS, ScriptApp, is_code, pastes, script_app, typed_by, types_code,
};
use crate::ui;

pub const MAX_WAIT_S: f64 = 10.0;
pub const SCROLL_LINES_PER_STEP: i32 = 3;
/// Mouse movement (logical points) that counts as the user taking over. It was 15: on the
/// developer's Mac 2 of 9 takeovers were 17 and 25 points, a hand resting on the trackpad, while
/// the others were 132 to 1655 (experiments section 47).
pub const TAKEOVER_PX: f64 = 40.0;
/// Longest text one type action may carry.
pub const MAX_TYPE_CHARS: usize = 5000;
/// Pause after a click on a menu item. A cmd+s right after Edit > Transformations > Make Upper
/// Case hung TextEdit in 4 of 8 tries (AppKit's save waits on the document's previous activity
/// forever); with 1 s in between, 0 of 8 (experiments section 31).
pub const MENU_ITEM_SETTLE: Duration = Duration::from_secs(1);

/// After giving the front back to the app a confirmed action was meant for.
const REFOCUS_SETTLE: Duration = Duration::from_millis(300);
/// After the user answers a question in myDive's HUD, moves are not a takeover for this long:
/// the hand goes back from the answer button. One re-anchor right after the click was not enough,
/// a move a moment later stopped the run (2026-12-19, the user's own Mac).
const ANSWER_GRACE: Duration = Duration::from_secs(3);
/// Between repeats of a cmd shortcut: lets the keys move if the press closed or quit something.
const REPEAT_SETTLE: Duration = Duration::from_millis(120);
/// After a yes to a button that was gone by then (a menu closes when myDive's question takes the
/// keys), the same button pressed again within this time is not asked about twice.
const GRANT: Duration = Duration::from_secs(120);
/// A question names the window in front, and what is behind it cannot be compared.
const BEHIND: &str = "Not asked, and not done: this button is in a window behind or beside the one \
    in front, and the user is told about the one in front. Bring its window to the front (a click \
    on its title), take a new look and do it again.";
/// The keys are on the desktop, a panel or a launcher, and the question names the window in front.
const KEYS_ELSEWHERE: &str = "Not asked, and not done: the keys do not go to the window in front \
    but to the desktop, a panel or a launcher, and the user is told about the one in front. Click \
    in the window that they are for, take a new look and do it again.";
/// The desktop was changing when the question was about to be put: it would have been another one.
const UNSETTLED: &str = "Not asked, and not done: something else came to the front, or the target \
    changed, just before the question to the user. Take a new look and decide again.";
/// Keys would go into the password field. A run waits for the unlock before it gets here
/// (wait_unlocked); Claude's calls are told.
const LOCKED: &str = "The screen is locked: nothing was done. Ask the user to unlock it.";

/// Between the looks at a locked screen.
const LOCK_GAP: Duration = Duration::from_secs(1);
/// Typing goes in pieces of at most this many characters, with every check repeated before each.
const TYPE_CHUNK: usize = 48;

const TERMINAL_BLOCKED: &str = "Blocked: myDive does not open or type into terminal apps. Do the task \
with the apps it names, through their own windows and menus.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmMode {
    /// Never ask (disposable VMs, evals).
    None,
    /// Ask before risky key combos (quit, force quit, move to Trash), and before a button or a
    /// menu item that deletes, sends or pays (ui::risky_label).
    Risky,
    /// Ask before every action that changes something.
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeoverMode {
    /// Stop when the mouse moves during a batch; moves while the model thinks are forgiven.
    Batch,
    /// Stop on any move since the last action.
    Strict,
    Off,
}

/// After ctrl with an arrow or a digit: macOS slides to the other desktop for about 0.7 s, and
/// until then the app in front is still the one of the desktop left behind (experiments section
/// 56).
const DESKTOP_SETTLE: Duration = Duration::from_secs(1);
/// Between the looks at a scroll, and how many before calling it still.
const SCROLL_GAP: Duration = Duration::from_millis(120);
const SCROLL_LOOKS: usize = 4;

/// What a scroll did, for the model: "OK" alone let it take the part of a list it saw for the
/// whole list. `moved` is what the pixels under the pointer say, `from` and `to` the scroll bar.
/// The bar counts only when it agrees with the pixels: it may belong to the page around the list
/// that scrolled.
fn scroll_note(d: Direction, moved: Option<bool>, from: Option<f64>, to: Option<f64>) -> String {
    let (way, end, back) = match d {
        Direction::Down => ("down", "the end", "above"),
        Direction::Up => ("up", "the start", "below"),
        Direction::Right => ("right", "the right end", "on the left"),
        Direction::Left => ("left", "the left end", "on the right"),
    };
    let forward = matches!(d, Direction::Down | Direction::Right);
    let at_end = |p: f64| if forward { p >= 0.995 } else { p <= 0.005 };
    let bar_moved = matches!((from, to), (Some(a), Some(b)) if a != b);
    if bar_moved || moved == Some(true) {
        return match to {
            Some(p) if bar_moved && at_end(p) => {
                format!("scrolled {way} to {end}; there is more {back}")
            }
            Some(p) if bar_moved => format!(
                "scrolled {way}: now at {:.0}% (0% is the start, 100% the end), more in both \
                 directions",
                (p * 100.0).clamp(1.0, 99.0)
            ),
            _ => format!(
                "scrolled {way}: it moved, so there may be more; it is at {end} only when a \
                 scroll no longer moves it"
            ),
        };
    }
    match (moved, to) {
        (_, Some(p)) if at_end(p) => format!(
            "nothing moved: what is under the pointer is already at {end} (for another list, \
             point at it)"
        ),
        (Some(false), _) => format!(
            "nothing moved under the pointer: already at {end}, or this spot does not scroll \
             (point at the list itself)"
        ),
        _ => format!("scrolled {way}"),
    }
}

/// The user's answer when the model offers ways to go on. It says which way, and allows nothing: what
/// is risky on that way is asked about as always.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Choice {
    /// One of the options, by its place.
    Option(usize),
    /// Another way, in the user's own words.
    Words(String),
    /// No answer, or the user leaves it.
    #[default]
    Nothing,
}

/// Asks the user to allow an action. The CLI shows a native dialog, the app its own.
pub trait Confirmer: Send + Sync {
    /// `what` names one action ("key cmd+q"); the dialog frames it as something myDive wants to run.
    fn confirm(&self, what: &str) -> bool;

    /// A whole question shown as written, e.g. whether to go on after a pause.
    fn ask(&self, question: &Notice) -> bool {
        self.confirm(&question.text)
    }

    /// After the user took the mouse, whether myDive may go on.
    fn resume(&self) -> bool {
        self.ask(&notice::RESUME.plain())
    }

    /// Which of these ways to go on (RunOptions choices); with none, a question only words
    /// answer. Nobody to ask: nothing is picked.
    fn choose(&self, _question: &str, _options: &[String]) -> Choice {
        Choice::Nothing
    }

    /// Whoever answers is elsewhere: they do not see this screen, answer after minutes and use
    /// no mouse here. They get a [`Question`], and their yes holds for one action and only while
    /// nothing changed.
    fn remote(&self) -> bool {
        false
    }
}

/// Refuses everything: for callers that run with `ConfirmMode::None`.
pub struct DenyAll;

impl Confirmer for DenyAll {
    fn confirm(&self, _: &str) -> bool {
        false
    }
}

#[derive(Debug, Clone)]
pub struct ExecutorOptions {
    pub confirm: ConfirmMode,
    pub takeover: TakeoverMode,
    pub allow_terminal: bool,
    /// Pause before a screenshot so animations finish.
    pub settle: Duration,
    /// A yes that comes later than this holds only for the same screen: the user may have used the
    /// computer before answering.
    pub late: Duration,
    /// Before somebody elsewhere is asked, the screen must look the same twice this far apart: a
    /// scroll bar takes a second to fade.
    pub rest: Duration,
}

impl Default for ExecutorOptions {
    fn default() -> Self {
        Self {
            confirm: ConfirmMode::Risky,
            takeover: TakeoverMode::Batch,
            allow_terminal: false,
            settle: Duration::from_millis(400),
            late: Duration::from_secs(90),
            rest: Duration::from_millis(1500),
        }
    }
}

/// What the model is told when a click's target moved before the click.
const MOVED: &str = "Not clicked: the page changed at that point after your screenshot (something \
    loaded and moved it, often an advert), so the click would have hit something else. Take a new \
    look and click your target where it is now.";

/// How long a field may take to open after a double click before text is refused.
const FIELD_WAIT: Duration = Duration::from_millis(500);
const NO_FIELD: &str = "Not typed: no text field has the keys, and in this app letters alone are \
    commands (they record, open windows, change the project). Open the field first and check in a \
    new screenshot that it is open. If a double click on the name opens something else, close that, \
    select the item and look in the menus for the command that renames it.";
const MAYBE_NO_FIELD: &str = "Not typed: what has the keys is not a text field, so letters could \
    run commands. Click or open the field first. If letters are meant to go there (a list that \
    finds what you type), send the same action again.";

/// Somebody elsewhere would allow something that cannot be checked when they answer.
const RESTLESS: &str = "Not done, and the user was not asked: the window in front keeps changing by \
    itself (a video, an advert, something that loads), so when they answer from elsewhere nobody \
    could tell whether it is still what they were asked about. Wait for it or stop it, or bring \
    a window forward that stays still, and try again.";

/// What somebody elsewhere is asked about, as the platform tells it. All of it must be the same
/// when they answer.
#[derive(PartialEq)]
struct Scene {
    keys: Option<String>,
    front: Option<String>,
    window: Option<WindowSig>,
    /// The app the action goes to.
    app: Option<String>,
    /// The risky button it presses, else the control it names or clicks.
    risky: Option<UiTarget>,
    control: Option<UiTarget>,
    in_front: Option<bool>,
    /// What has the keys, and the text in it: two empty fields of a form look the same.
    focus: Option<Focus>,
    text: Option<(String, (usize, usize))>,
    menu: Option<ui::MenuItem>,
    password: Option<bool>,
    clipboard: Option<i64>,
    /// The code that a script question is about.
    code: Option<String>,
}

impl Scene {
    fn changed(&self, before: &Scene) -> Option<&'static str> {
        if self == before {
            None
        } else if self.front != before.front || self.keys != before.keys {
            Some("another app came to the front")
        } else if self.window != before.window {
            Some("another window or dialog came to the front")
        } else if self.clipboard != before.clipboard || self.code != before.code {
            Some("something else was copied")
        } else if self.focus != before.focus || self.text != before.text {
            Some("the keys go to something else, or the text there is another one")
        } else {
            Some("its target is gone or is another one")
        }
    }
}

/// What came of asking somebody elsewhere.
enum Afar {
    /// Nothing to ask, or a yes.
    Go(Yes),
    Not(ActionResult),
}

/// Why an action is asked about, if it is not that all of them are.
#[derive(PartialEq)]
struct ToAsk {
    script: Option<&'static ScriptApp>,
    button: Option<UiTarget>,
}

/// What a yes is for, beyond the action itself.
#[derive(Default)]
struct Yes {
    /// The risky button it presses.
    button: Option<UiTarget>,
    /// The app it may run code in.
    script: Option<&'static str>,
}

/// Ends the whole run, as opposed to a failed action, which the model gets to see.
#[derive(Debug, Clone, PartialEq)]
pub enum Abort {
    Takeover(String),
    /// The action the user said no to.
    Denied(String),
    /// The app the user allows no scripts in.
    DeniedScripts(&'static str),
    Stopped,
}

pub struct Executor {
    platform: Arc<dyn Platform>,
    pub screen: Screen,
    pub opts: ExecutorOptions,
    confirmer: Arc<dyn Confirmer>,
    hosts: Vec<String>,
    expected: (f64, f64),
    /// Until then a move re-anchors instead of stopping (ANSWER_GRACE).
    grace_until: Option<Instant>,
    /// A button the user allowed that was gone after the answer: (app, label, when). See GRANT.
    granted: Option<(Option<String>, String, Instant)>,
    /// How long the run waited for the user: questions, a locked screen.
    waited: Duration,
    /// The last action was a click not made because its target had moved.
    held_back: bool,
    /// Text was just held back because no text field seemed open. See [`Executor::no_field`].
    fieldless: bool,
    /// A name not given because it fits another file better: (the file, the name). See
    /// [`Executor::wrong_file`].
    doubted: Option<(String, String)>,
    /// The app this task may run scripts in, once the user said yes.
    scripts_allowed: Option<&'static str>,
    /// A client drives the desktop itself: its yes for scripts ends after a pause (new_task).
    client: bool,
    /// Code was typed during this task, wherever: saved to a file it can be opened in Blender.
    code_written: bool,
    /// What was typed in an app that runs scripts, since code can come in bits.
    typed_there: String,
    /// The same for a question to somebody far away, who has to read it: what was pasted too, and
    /// no run of blanks to push the rest out. The other one says that its beginning is missing.
    put_there: String,
    put_there_cut: bool,
    /// The model read how to work with scripts in this app (ScriptApp::note).
    scripts_told: bool,
    /// The clipboard's count when the task began: a later one was copied during it.
    clipboard_at_start: Option<i64>,
    stop: Arc<AtomicBool>,
}

impl Executor {
    pub fn new(
        platform: Arc<dyn Platform>,
        screen: Screen,
        opts: ExecutorOptions,
        confirmer: Arc<dyn Confirmer>,
        stop: Arc<AtomicBool>,
    ) -> Result<Self> {
        let mut hosts: Vec<String> = platform
            .host_apps()
            .iter()
            .map(|h| bundle_name(h))
            .collect();
        let mydive = platform.os().apps.mydive;
        if !hosts.iter().any(|h| h == mydive) {
            hosts.push(mydive.into());
        }
        let expected = platform.mouse_position()?;
        let clipboard_at_start = platform.clipboard_change_count();
        Ok(Self {
            platform,
            screen,
            opts,
            confirmer,
            hosts,
            expected,
            grace_until: None,
            granted: None,
            waited: Duration::ZERO,
            held_back: false,
            fieldless: false,
            doubted: None,
            scripts_allowed: None,
            client: false,
            code_written: false,
            typed_there: String::new(),
            put_there: String::new(),
            put_there_cut: false,
            scripts_told: false,
            clipboard_at_start,
            stop,
        })
    }

    pub(crate) fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    /// For a client that drives the desktop itself, over many tasks.
    pub fn for_client(mut self) -> Self {
        self.client = true;
        self
    }

    /// Another task begins with the same executor: the yes for scripts was for the last one. The
    /// code written or copied meanwhile is still around.
    pub fn new_task(&mut self) {
        self.scripts_allowed = None;
        self.scripts_told = false;
    }

    /// This one works for a client that `other` works for too: code it left behind counts here.
    pub fn after(mut self, other: &Self) -> Self {
        self.clipboard_at_start = other.clipboard_at_start;
        self.code_written = other.code_written;
        self
    }

    /// The model starts over from its notes and no longer has what it was told.
    pub fn forgotten(&mut self) {
        self.scripts_told = false;
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// How long the run has waited for the user so far.
    pub fn waited(&self) -> Duration {
        self.waited
    }

    /// Asks through the confirmer, unless the run was stopped meanwhile, and keeps count of the
    /// time it takes. The time returned goes on while the computer sleeps, which Instant does not.
    fn asking<R: Default>(&mut self, ask: impl FnOnce(&dyn Confirmer) -> R) -> (R, Duration) {
        if self.stopped() {
            return (R::default(), Duration::ZERO);
        }
        let (t0, asked) = (Instant::now(), SystemTime::now());
        let answer = ask(&*self.confirmer);
        let took = t0.elapsed();
        self.waited += took;
        (answer, asked.elapsed().unwrap_or_default().max(took))
    }

    /// While the screen is locked there is nothing to see, and a key would land in the password
    /// field: waits until the user unlocks it. `true` when it was locked: the screen the model
    /// planned on is gone.
    pub fn wait_unlocked(&mut self, on_lock: &mut dyn FnMut()) -> Result<bool, Abort> {
        if !self.platform.locked() {
            return Ok(false);
        }
        on_lock();
        let t0 = Instant::now();
        while self.platform.locked() {
            if self.stopped() {
                return Err(Abort::Stopped);
            }
            sleep(LOCK_GAP);
        }
        self.waited += t0.elapsed();
        self.after_answer(None);
        Ok(true)
    }

    pub fn settle(&self) {
        sleep(self.opts.settle);
    }

    pub fn window_signature(&self) -> Option<WindowSig> {
        self.platform.window_signature()
    }

    /// Called when the model's answer arrives. In batch mode, moves made while the model was
    /// thinking are forgiven: returns how far the mouse moved, then re-anchors.
    pub fn start_batch(&mut self) -> f64 {
        let Ok(now) = self.platform.mouse_position() else {
            return 0.0;
        };
        let moved = dist(now, self.expected);
        if self.opts.takeover != TakeoverMode::Strict {
            self.expected = now;
        }
        moved
    }

    fn check_takeover(&mut self) -> Result<(), Abort> {
        if self.opts.takeover == TakeoverMode::Off {
            return Ok(());
        }
        let now = self
            .platform
            .mouse_position()
            .map_err(|e| Abort::Takeover(e.to_string()))?;
        if self.grace_until.is_some_and(|t| Instant::now() < t) {
            self.expected = now;
            return Ok(());
        }
        if dist(now, self.expected) > TAKEOVER_PX {
            return Err(Abort::Takeover(format!(
                "mouse moved by the user ({:.0},{:.0}) -> ({:.0},{:.0})",
                self.expected.0, self.expected.1, now.0, now.1
            )));
        }
        Ok(())
    }

    /// Run one action. A failed action comes back as an `ActionResult` the model can read;
    /// `Err` ends the run.
    pub fn execute(&mut self, pa: &PlannedAction) -> Result<ActionResult, Abort> {
        // It presses Return as well, and every check below looks for a newline.
        if let Action::Type { text } = &pa.action
            && text.contains('\r')
        {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            return self.execute(&PlannedAction {
                id: pa.id.clone(),
                action: Action::Type { text },
            });
        }
        if self.stopped() {
            return Err(Abort::Stopped);
        }
        if self.platform.locked() && !pa.action.is_passive() {
            return Ok(ActionResult::error(&pa.id, LOCKED));
        }
        self.check_takeover()?;
        if let Err(blocked) = self.guard_host(&pa.action) {
            return Ok(ActionResult::error(&pa.id, blocked));
        }
        // Text held back goes through only when it is sent again at once, not after a click.
        if !pa.action.is_passive() && !matches!(pa.action, Action::Type { .. }) {
            self.fieldless = false;
        }
        // Once in a row: where something always moves (a video), the second click goes through.
        let held_back = std::mem::take(&mut self.held_back);
        if let Action::Click { at: Some(p), .. } = &pa.action
            && !held_back
            && self.screen.moved_at(*p)
        {
            self.held_back = true;
            return Ok(ActionResult::error(&pa.id, MOVED));
        }
        let mut asked = None;
        if self.confirmer.remote() {
            match self.ask_from_afar(pa)? {
                Afar::Go(yes) => {
                    asked = yes.button;
                    // For this action, which is typed in pieces: the next one sets it again.
                    self.scripts_allowed = yes.script;
                }
                Afar::Not(res) => return Ok(res),
            }
        } else if let Some(app) = self.unasked_code(&pa.action)
            && let Some(not_done) = self.ask_for_scripts(pa, app)?
        {
            return Ok(not_done);
        }
        self.keep_track_of_code(&pa.action);
        let mut res = self.execute_allowed(pa, asked)?;
        if res.ok
            && !self.scripts_told
            && let Some(note) = self.script_app_in_front().and_then(|a| a.note)
        {
            res.text.push_str(note);
            self.scripts_told = true;
        }
        Ok(res)
    }

    /// The app the user must allow scripts in before this action, if there is one.
    fn unasked_code(&self, a: &Action) -> Option<&'static ScriptApp> {
        if self.opts.confirm != ConfirmMode::Risky {
            return None;
        }
        self.puts_code_in(a)
            .filter(|app| self.scripts_allowed != Some(app.name))
    }

    /// The app that would run the code this action puts in or runs, if it does either. Its
    /// controls cannot be read, so once there is code around (written or copied during the task)
    /// any click or Return there may paste it, open it or run it.
    fn puts_code_in(&self, a: &Action) -> Option<&'static ScriptApp> {
        let around = || self.code_written || self.copied_code();
        match a {
            Action::Type { text } => {
                let app = self.script_app_in_front()?;
                let all = || is_code(&format!("{}{text}", self.put_before()));
                (is_code(text) || all() || text.contains('\n') && around()).then_some(app)
            }
            Action::Key { combo, .. } | Action::HoldKey { combo, .. } => {
                let app = self.script_app_in_front()?;
                let keys = as_typed(&parse_combo(combo).ok()?);
                let runs = app.runs.iter().any(|r| r.iter().all(|k| has(&keys, k)));
                let typed =
                    typed_by(&keys).is_some_and(|k| is_code(&format!("{}{k}", self.put_before())));
                let code = runs
                    || typed
                    || types_code(&keys)
                    || pastes(&keys) && self.code_on_clipboard()
                    || has(&keys, "enter") && around();
                code.then_some(app)
            }
            Action::Click { at, button, .. } => self.script_app_at(*at).filter(|_| {
                let pastes = || self.platform.middle_click_pastes();
                around() || *button == Button::Middle && pastes().is_some_and(|t| is_code(&t))
            }),
            Action::Drag { from, to } => self
                .script_app_at(Some(*from))
                .or_else(|| self.script_app_at(Some(*to)))
                .filter(|_| around()),
            Action::Press { element } | Action::SetValue { element, .. } => {
                let app = self.platform.ui_target(*element)?.app?;
                let code = matches!(a, Action::SetValue { text, .. } if is_code(text));
                script_app(self.os().apps.scripts, &app).filter(|_| code || around())
            }
            Action::Menu { .. } => self.script_app_in_front().filter(|_| around()),
            _ => None,
        }
    }

    fn script_app_at(&self, at: Option<crate::Point>) -> Option<&'static ScriptApp> {
        let (x, y) = match at {
            Some(p) => self.screen.to_logical(p),
            None => self.platform.mouse_position().ok()?,
        };
        match self.platform.app_at(x, y) {
            Some(path) => script_app(self.os().apps.scripts, &path),
            None => self.script_app_in_front(),
        }
    }

    /// Copied since the run began: the user's own clipboard says nothing about what a click does.
    fn copied_code(&self) -> bool {
        self.platform.clipboard_change_count() != self.clipboard_at_start
            && self.code_on_clipboard()
    }

    fn keep_track_of_code(&mut self, a: &Action) {
        if self.os().apps.scripts.is_empty() {
            return;
        }
        let there = self.script_app_in_front().is_some();
        if there && self.confirmer.remote() {
            self.keep_what_is_put_there(a);
        }
        match a {
            Action::Type { text } | Action::SetValue { text, .. } => {
                self.code_written |= is_code(text);
                if there {
                    self.typed_there.push_str(&text.replace('\n', " "));
                }
            }
            Action::Key { combo, .. } if there => {
                if let Ok(keys) = parse_combo(combo)
                    && let Some(k) = typed_by(&keys).or(has(&keys, "enter").then_some(" "))
                {
                    self.typed_there.push_str(k);
                }
            }
            _ => {}
        }
        // The start of a word is enough to find it whole with what comes next.
        let extra = self.typed_there.chars().count().saturating_sub(200);
        self.typed_there = self.typed_there.chars().skip(extra).collect();
    }

    fn put_before(&self) -> &str {
        match self.confirmer.remote() {
            true => &self.put_there,
            false => &self.typed_there,
        }
    }

    fn keep_what_is_put_there(&mut self, a: &Action) {
        let times = match a {
            Action::Key { repeat, .. } => (*repeat).clamp(1, 100) as usize,
            _ => 1,
        };
        let enter = matches!(a, Action::Key { combo, .. } | Action::HoldKey { combo, .. }
            if parse_combo(combo).is_ok_and(|k| has(&k, "enter")));
        let more = self.code_of(a).or(enter.then(|| " ".into()));
        let Some(more) = more else { return };
        // A long clipboard pasted many times: once is enough to show its end.
        let times = times.min(1 + 10_000 / more.len().max(1));
        for c in more.repeat(times).chars() {
            let blank = c.is_whitespace() || invisible(c);
            if !blank {
                self.put_there.push(c);
            } else if !self.put_there.ends_with(' ') {
                self.put_there.push(' ');
            }
        }
        let extra = self.put_there.chars().count().saturating_sub(CODE_BEFORE);
        self.put_there_cut |= extra > 0;
        self.put_there = self.put_there.chars().skip(extra).collect();
    }

    fn script_app_in_front(&self) -> Option<&'static ScriptApp> {
        let scripts = self.os().apps.scripts;
        if scripts.is_empty() {
            return None;
        }
        [self.platform.active_app(), self.platform.front_app()]
            .into_iter()
            .flatten()
            .find_map(|path| script_app(scripts, &path))
    }

    fn code_on_clipboard(&self) -> bool {
        self.platform.clipboard_text().is_ok_and(|t| is_code(&t))
    }

    /// Asks once per task. Some: the action is not done, and why.
    fn ask_for_scripts(
        &mut self,
        pa: &PlannedAction,
        app: &'static ScriptApp,
    ) -> Result<Option<ActionResult>, Abort> {
        let before = self.keys_owner();
        let mouse = self.expected;
        let picture = self.screen.picture();
        let kind = match self.client {
            true => notice::SCRIPTS_CLIENT,
            false => notice::SCRIPTS,
        };
        let question = kind.with(&[("app", &app.name)]);
        let (allowed, took) = self.asking(|c| c.ask(&question));
        if self.stopped() {
            return Err(Abort::Stopped);
        }
        if !allowed {
            return Err(Abort::DeniedScripts(app.name));
        }
        self.scripts_allowed = Some(app.name);
        self.after_answer(before);
        if self.stopped() {
            return Err(Abort::Stopped);
        }
        // Blender gives the keys to the area under the pointer, which went to the answer.
        if self.platform.mouse_move(mouse.0, mouse.1).is_ok() {
            self.expected = mouse;
        }
        if let Err(blocked) = self.guard_host(&pa.action) {
            return Ok(Some(ActionResult::error(&pa.id, blocked)));
        }
        let same = || Some(picture?.same(&self.screen.picture()?));
        // A click goes to a place, and the answer may have changed what is there.
        let must_be_same = took > self.opts.late || matches!(pa.action, Action::Click { .. });
        Ok((must_be_same && same() != Some(true)).then(|| {
            ActionResult::error(
                &pa.id,
                format!(
                    "Not done: the user allowed scripts in {}, but the screen is no longer the \
                     one they were asked about. Look at it and go on from there: they are not \
                     asked again.",
                    app.name
                ),
            )
        }))
    }

    /// Asks somebody who does not see this screen, once for all that this action needs a yes for.
    /// They answer after minutes, and meanwhile nobody looked: the yes holds only if the apps, the
    /// window, the target and the picture are those they were asked about. Unlike with a dialog
    /// here there is no hand to wait for and no focus to give back, so any move is a takeover, and
    /// no yes is kept for later.
    fn ask_from_afar(&mut self, pa: &PlannedAction) -> Result<Afar, Abort> {
        let a = &pa.action;
        let not = |why: String| Ok(Afar::Not(ActionResult::error(&pa.id, why)));
        // What myDive does not understand fails by itself.
        if self.opts.confirm == ConfirmMode::None || matches!(a, Action::Invalid { .. }) {
            return Ok(Afar::Go(Yes::default()));
        }
        let Some(first) = self.asks_about(a) else {
            return Ok(Afar::Go(Yes::default()));
        };
        // What a text sent again goes through on: it is spent here, and given back for this action
        // alone if it gets its yes.
        let said = (self.fieldless, self.doubted.clone());
        if let Some(why) = self.refused_anyway(a) {
            return not(format!("The user was not asked. {why}"));
        }
        let spot = self.spot(a);
        let Some(picture) = self.screen.at_rest(self.opts.rest, spot) else {
            return not(RESTLESS.into());
        };
        // That took seconds, and an app that was opening can be there now.
        if self.asks_about(a).as_ref() != Some(&first) {
            return not(UNSETTLED.into());
        }
        let ToAsk { script, button } = first;
        let scene = self.scene(a, script);
        let menu_gone = matches!(a, Action::Menu { .. }) && scene.menu.is_none();
        if scene.risky != button || menu_gone {
            return not(UNSETTLED.into());
        }
        if scene.in_front == Some(false) {
            if spot == Some(Spot::Keys) {
                return not(KEYS_ELSEWHERE.into());
            }
            if button.is_some() {
                return not(BEHIND.into());
            }
        }
        let question = Question::new(a, &self.about(a, &scene, script));
        let (allowed, took) = self.asking(|c| c.ask(&Notice::raw(question.text)));
        if self.stopped() {
            return Err(Abort::Stopped);
        }
        if !allowed {
            return Err(Abort::Denied(question.action));
        }
        if self.platform.locked() {
            return not(LOCKED.into());
        }
        self.check_takeover()?;
        if let Err(blocked) = self.guard_host(a) {
            return not(blocked);
        }
        (self.fieldless, self.doubted) = said.clone();
        if let Some(why) = self.refused_anyway(a) {
            return not(format!(
                "The user allowed this, but something changed since they were asked. {why}"
            ));
        }
        let changed = self.scene(a, script).changed(&scene);
        // Last, since what follows it is the action.
        let look = || match self.screen.rest(spot) {
            Some(now) => now.changed(&picture),
            None => Some("the screen can no longer be seen"),
        };
        // Menus are opened to be read, and one can take a moment to close.
        let look_again = |_| {
            sleep(Duration::from_millis(300));
            look()
        };
        let changed = changed.or_else(|| look().and_then(look_again));
        if let Some(what) = changed {
            let after = match took.as_secs() {
                s @ 0..120 => format!("{s} s"),
                s => format!("{} min", s / 60),
            };
            return not(format!(
                "Not done: the user allowed this ({}) after {after}, from elsewhere, but since \
                 they were asked {what}. Take a new look and, if this is still right, do it \
                 again: they are asked about what is there now.",
                question.action
            ));
        }
        (self.fieldless, self.doubted) = said;
        match self.stopped() {
            true => Err(Abort::Stopped),
            false => Ok(Afar::Go(Yes {
                button: scene.risky,
                script: script.map(|app| app.name),
            })),
        }
    }

    /// What must be asked about before this action, if anything must.
    fn asks_about(&mut self, a: &Action) -> Option<ToAsk> {
        let script = self.puts_code_in(a);
        let button = self.risky_button(a);
        let asks = script.is_some() || self.needs_confirmation(a, button.as_ref());
        asks.then_some(ToAsk { script, button })
    }

    /// Why this would not be done even with a yes, as far as that can be told beforehand. A person
    /// is not called for it, and does not read "allowed" about what never happened. The checks are
    /// those of the action itself, which makes them again.
    fn refused_anyway(&mut self, a: &Action) -> Option<String> {
        if let Some(why) = self.more_than_once(a) {
            return Some(format!("Not done: {why}"));
        }
        let why = match a {
            Action::Type { text } => {
                if text.starts_with('\n')
                    && let Err(blocked) = self.guard_return()
                {
                    return Some(blocked);
                }
                match self.goes_in_whole(text) && self.platform.pastes_scripts() {
                    true => None,
                    false => self.held_back_text(text),
                }
            }
            Action::SetValue { text, .. } => self.wrong_file(text).or_else(|| too_long(text)),
            Action::Click { hold, .. } => hold_keys(hold).err().map(|e| format!("{e:#}")),
            Action::Menu { path } => match self.platform.ui_menu_item(path) {
                Ok(item) => is_disabled(&item),
                Err(e) => Some(format!("{e:#}")),
            },
            Action::OpenSettings { pane } => {
                self.settings_pane(pane).err().map(|e| format!("{e:#}"))
            }
            _ => None,
        };
        why.or_else(|| self.platform.refuses(a))
    }

    /// Whether no text field has the keys, nor gets them in the next moment: one that was just
    /// clicked can take that long.
    fn no_field_comes(&self) -> bool {
        let start = Instant::now();
        while self.platform.typing_target() == TypingTarget::Other {
            if start.elapsed() >= FIELD_WAIT {
                return true;
            }
            sleep(Duration::from_millis(100));
        }
        false
    }

    /// Why this would do more than what one yes is for, or something that nobody could judge.
    fn more_than_once(&self, a: &Action) -> Option<String> {
        if let Action::Key { combo, .. } | Action::HoldKey { combo, .. } = a {
            let keys = parse_combo(combo).ok()?;
            let held = |k: &String| MODIFIERS.contains(&k.as_str());
            if !keys.iter().rev().skip(1).all(held) {
                return Some(
                    "these are more keys than one shortcut has, pressed in the order they are \
                     written in, and the user would be told about one of them. Write the keys to \
                     hold first and a single other one last; for two shortcuts do two actions."
                        .into(),
                );
            }
        }
        match a {
            Action::Key { combo, repeat } if *repeat > 1 => {
                let keys = as_typed(&parse_combo(combo).ok()?);
                (self.os().keys.is_risky(&keys) || self.risky_button(a).is_some()).then(|| {
                    "the user would allow these keys once, for what they do now. Press them once \
                     and look at what happened."
                        .into()
                })
            }
            Action::HoldKey { combo, .. } => {
                let keys = as_typed(&parse_combo(combo).ok()?);
                (self.os().keys.is_risky(&keys) || self.risky_button(a).is_some()).then(|| {
                    "a key held down repeats by itself, and the user would allow it once. Press \
                     it instead of holding it."
                        .into()
                })
            }
            // On a button a text writes nothing: its spaces and its Return press it. Nobody could
            // judge it either, since the text may be a password for a field that is not open.
            Action::Type { text } if text.chars().count() > 1 => {
                let astray = self.risky_button(a).is_some() && self.no_field_comes();
                let text = text.replace('\n', "");
                let b = self
                    .risky_button(&Action::Type { text })
                    .or_else(|| self.risky_button(a).filter(|_| astray))?;
                Some(format!(
                    "no text field has the keys, and this text would press the {} {:?}. Open or \
                     click the field that it is for, check in a new screenshot that it has the \
                     keys, then type it. To press the button, press it on its own.",
                    b.role, b.label
                ))
            }
            _ => None,
        }
    }

    fn spot(&self, a: &Action) -> Option<Spot> {
        match a {
            Action::Press { element } | Action::SetValue { element, .. } => {
                Some(Spot::Control(*element))
            }
            Action::Click { at, .. } => {
                let (x, y) = match at {
                    Some(p) => self.screen.to_logical(*p),
                    None => self.platform.mouse_position().ok()?,
                };
                Some(Spot::Point(x, y))
            }
            Action::Key { .. } | Action::HoldKey { .. } | Action::Type { .. } => Some(Spot::Keys),
            _ => None,
        }
    }

    fn scene(&self, a: &Action, script: Option<&'static ScriptApp>) -> Scene {
        let point = match a {
            Action::Click { at, .. } | Action::Scroll { at, .. } => match at {
                Some(p) => Some(self.screen.to_logical(*p)),
                None => self.platform.mouse_position().ok(),
            },
            Action::Drag { from: p, .. } | Action::MouseMove { to: p } => {
                Some(self.screen.to_logical(*p))
            }
            _ => None,
        };
        let keys = self.keys_owner();
        let risky = self.risky_button(a);
        let control = match a {
            Action::Press { element } | Action::SetValue { element, .. } => {
                self.platform.ui_target(*element)
            }
            Action::Click { .. } => point.and_then(|(x, y)| self.platform.button_at(x, y)),
            _ => None,
        };
        let named = risky.as_ref().or(control.as_ref());
        let app = named
            .and_then(|t| t.app.clone())
            .or_else(|| point.and_then(|(x, y)| self.platform.app_at(x, y)))
            .or_else(|| keys.clone());
        Scene {
            front: self.platform.front_app(),
            window: self.platform.window_signature(),
            app,
            password: self.platform.password_field(match a {
                Action::SetValue { element, .. } => Some(*element),
                _ => None,
            }),
            clipboard: self.platform.clipboard_change_count(),
            in_front: self.spot(a).and_then(|s| self.platform.in_front_window(s)),
            focus: self.platform.focus(),
            text: self.platform.focused_text(),
            menu: match a {
                Action::Menu { path } => self.platform.ui_menu_item(path).ok(),
                _ => None,
            },
            code: script.and_then(|_| self.code_of(a)),
            keys,
            risky,
            control,
        }
    }

    fn about(&self, a: &Action, scene: &Scene, script: Option<&'static ScriptApp>) -> About {
        let name = |p: &String| self.os().apps.name(p).to_string();
        let control = scene.risky.as_ref().or(scene.control.as_ref());
        About {
            mac: self.os().keys.main == "command",
            app: scene.app.as_ref().map(name),
            front: scene
                .front
                .as_ref()
                .filter(|f| Some(*f) != scene.app.as_ref())
                .map(name),
            window: scene.window.as_ref().map(|w| w.title.clone()),
            control: control.map(|t| (t.role.clone(), t.label.clone())),
            in_front: scene.in_front,
            focus: scene.focus.clone().map(|f| (f.role, f.label)),
            menu: scene.menu.clone(),
            risky: scene.risky.is_some(),
            dialog: control.and_then(|t| t.question.clone()),
            readable: scene.password == Some(false),
            selected: match a {
                Action::Key { .. } | Action::HoldKey { .. } | Action::Menu { .. } => {
                    self.platform.selection_words()
                }
                _ => scene
                    .risky
                    .as_ref()
                    .and_then(|_| self.platform.selection_words()),
            },
            script: script.map(|app| Script {
                app: app.name,
                code: scene.code.clone(),
                before: self.put_there.clone(),
                cut: self.put_there_cut,
                clipboard: (scene.code.is_none() && self.copied_code())
                    .then(|| self.platform.clipboard_text().ok())
                    .flatten(),
                written: self.code_written,
            }),
        }
    }

    /// What an action puts into an app that runs code, when it is in the action or on the
    /// clipboard. What was put there before is in `put_there`.
    fn code_of(&self, a: &Action) -> Option<String> {
        let code = match a {
            Action::Type { text } | Action::SetValue { text, .. } => text.clone(),
            Action::Key { combo, .. } | Action::HoldKey { combo, .. } => {
                let keys = as_typed(&parse_combo(combo).ok()?);
                match typed_by(&keys) {
                    Some(k) => k.to_string(),
                    None if pastes(&keys) => self.platform.clipboard_text().ok()?,
                    None => return None,
                }
            }
            Action::Click {
                button: Button::Middle,
                ..
            } => self.platform.middle_click_pastes()?,
            _ => return None,
        };
        (!code.trim().is_empty()).then_some(code)
    }

    /// The rest of [`Executor::execute`], once scripts are settled. `asked`: the risky button
    /// that somebody elsewhere allowed.
    fn execute_allowed(
        &mut self,
        pa: &PlannedAction,
        asked: Option<UiTarget>,
    ) -> Result<ActionResult, Abort> {
        let button = self.risky_button(&pa.action);
        if self.confirmer.remote() {
            let allowed = |b| asked.as_ref().is_some_and(|a| same_button(a, b));
            if button.as_ref().is_some_and(|b| !allowed(b)) {
                return Ok(ActionResult::error(
                    &pa.id,
                    "Not done: a button that needs the user's yes came up just now. Take a new \
                     look and, if this is still right, do it again.",
                ));
            }
        } else if self.needs_confirmation(&pa.action, button.as_ref()) {
            let what = match &button {
                Some(b) => describe_press(self.os(), &pa.action, b),
                None => pa.action.describe(),
            };
            let before = self.keys_owner();
            // The user may read it hours later: cmd+q alone does not say what would quit.
            let to_app = matches!(
                pa.action,
                Action::Key { .. } | Action::HoldKey { .. } | Action::Menu { .. }
            );
            let app = before
                .as_deref()
                .filter(|_| to_app && button.is_none())
                .and_then(|a| Path::new(a).file_stem()?.to_str());
            let what = app.map_or(what.clone(), |app| format!("{what} in {app}"));
            let picture = self.screen.picture();
            let (allowed, took) = self.asking(|c| c.confirm(&what));
            // The kill switch while the question is up: the run stops, whatever the answer.
            if self.stopped() {
                return Err(Abort::Stopped);
            }
            if !allowed {
                return Err(Abort::Denied(what));
            }
            self.after_answer(before);
            if self.stopped() {
                return Err(Abort::Stopped);
            }
            if let Err(blocked) = self.guard_host(&pa.action) {
                return Ok(ActionResult::error(&pa.id, blocked));
            }
            // The yes was for that button. Answering takes the keys away from the app, which
            // closes an open menu: the same click would land on whatever is under it.
            if let Some(b) = &button {
                let now = self.risky_button(&pa.action);
                if !now.is_some_and(|n| same_button(&n, b)) {
                    let error = format!(
                        "The user allowed {:?}, but it is no longer there (a menu closes while the \
                         user answers). Take a screenshot, open it again and choose it: the user \
                         is not asked twice.",
                        b.label
                    );
                    self.granted = Some((b.app.clone(), b.label.clone(), Instant::now()));
                    return Ok(ActionResult::error(&pa.id, error));
                }
            }
            // The user may have used the computer before answering: another message may be open, or
            // another file selected, and the yes was not for that one.
            let same = || Some(picture?.same(&self.screen.picture()?));
            if took > self.opts.late && same() != Some(true) {
                return Ok(ActionResult::error(
                    &pa.id,
                    format!(
                        "Not done: the user allowed {what} after {} minutes, and the screen is no \
                         longer the one they were asked about. Look at it and, if this is still \
                         right, do it again: the user is asked about what is there now.",
                        took.as_secs().div_ceil(60)
                    ),
                ));
            }
        }
        if !pa.action.is_passive() {
            self.screen.acted();
        }
        if let Action::Type { text } = &pa.action {
            return self.type_checked(&pa.id, text, button);
        }
        if let Action::SetValue { text, .. } = &pa.action
            && let Some(why) = self.wrong_file(text)
        {
            return Ok(ActionResult::error(&pa.id, why));
        }
        // Asked before the click: the menu is gone after it.
        let on_menu_item = match &pa.action {
            Action::Click { at: Some(p), .. } => {
                let (x, y) = self.screen.to_logical(*p);
                self.platform.menu_item_at(x, y)
            }
            Action::Menu { .. } => true,
            _ => false,
        };
        let res = self
            .dispatch(pa)
            .unwrap_or_else(|e| ActionResult::error(&pa.id, format!("{e:#}")));
        // A menu command still running when the next shortcut arrives can hang the app.
        if on_menu_item && res.ok {
            sleep(MENU_ITEM_SETTLE);
        }
        // Expect the mouse where the action put it, not where it is now: a move the user makes
        // while an action runs must still count as taking over.
        let target = match &pa.action {
            Action::Click { at: Some(p), .. } | Action::Scroll { at: Some(p), .. } => Some(*p),
            Action::MouseMove { to } | Action::Drag { to, .. } => Some(*to),
            _ => None,
        };
        if let Some(p) = target {
            self.expected = self.screen.to_logical(p);
        }
        Ok(res)
    }

    /// The user answered a question: clicking the answer and taking the hand back are not taking
    /// over, and answering can bring another app to the front (a click in myDive's own HUD makes
    /// myDive the active app), so the keys go back to the app that had them, or a key meant for
    /// one app lands in another. Only an .app is reopened: open -a on a bare program can start
    /// it in Terminal.
    fn after_answer(&mut self, before: Option<String>) {
        if let Ok(pos) = self.platform.mouse_position() {
            self.expected = pos;
        }
        // They did not touch this computer to answer.
        if self.confirmer.remote() {
            return;
        }
        self.grace_until = Some(Instant::now() + ANSWER_GRACE);
        if let Some(app) = before
            .filter(|b| self.keys_owner().as_ref() != Some(b))
            .filter(|b| self.os().apps.is_app(b))
        {
            let _ = self.platform.open_app(&app);
            std::thread::sleep(REFOCUS_SETTLE);
        }
    }

    /// After a takeover the run pauses and asks the user whether to go on (Confirmer::resume). Yes
    /// re-anchors where the mouse is, with the same grace and the keys given back to the app the
    /// user left in front. The kill switch, or no answer, ends the run as before.
    pub fn resume_after_takeover(&mut self) -> bool {
        let before = self.keys_owner();
        let (yes, _) = self.asking(|c| c.resume());
        if !yes || self.stopped() {
            return false;
        }
        self.after_answer(before);
        !self.stopped()
    }

    /// A question to the user in the middle of a run (going on past the step limit). A yes is an
    /// answer, not a takeover, as after a pause.
    pub fn ask_user(&mut self, question: &Notice) -> bool {
        let before = self.keys_owner();
        let (yes, _) = self.asking(|c| c.ask(question));
        if !yes || self.stopped() {
            return false;
        }
        self.after_answer(before);
        !self.stopped()
    }

    /// The way the user picks, in the words the model gets: an option, or their own. None when
    /// nothing was picked.
    pub fn choose(&mut self, question: &str, options: &[String]) -> Option<String> {
        let before = self.keys_owner();
        let (choice, _) = self.asking(|c| c.choose(question, options));
        let picked = match choice {
            Choice::Option(i) => options.get(i).cloned(),
            Choice::Words(w) => Some(w.trim().to_string()).filter(|w| !w.is_empty()),
            Choice::Nothing => None,
        }?;
        if self.stopped() {
            return None;
        }
        self.after_answer(before);
        (!self.stopped()).then_some(picked)
    }

    /// Type in pieces, each Return on its own, and repeat the stop, takeover and host checks
    /// before every piece: a Return can bring another app to the front (Spotlight launching
    /// Terminal), and a long text must not outlast the user's move or the kill switch. `allowed` is
    /// the risky button the user said yes to: one Return may press it.
    fn type_checked(
        &mut self,
        id: &str,
        text: &str,
        mut allowed: Option<UiTarget>,
    ) -> Result<ActionResult, Abort> {
        let total = text.chars().count();
        // An app that runs code can come to the front once the text has begun (cmd+tab just before).
        let code = is_code(text);
        if self.goes_in_whole(text) {
            match self.platform.paste_script(text) {
                Ok(true) => return Ok(ActionResult::ok(id)),
                Ok(false) => {}
                Err(e) => return Ok(ActionResult::error(id, format!("{e:#}"))),
            }
        }
        let insists = self.fieldless;
        if let Some(why) = self.held_back_text(text) {
            return Ok(ActionResult::error(id, why));
        }
        // File Explorer adds the extension it hides: "new.txt" typed there becomes "new.txt.txt",
        // and nothing on the screen says so.
        let hidden = self.without_hidden_extension(text);
        let text = hidden.as_deref().unwrap_or(text);
        // Finder's rename field and the Save panel's name field select the name without its
        // extension: "budget-backup.txt" typed there becomes "budget-backup.txt.txt". Models
        // retype the full name every time, so select the whole name first.
        let whole_name = self.selects_name_only(text);
        if whole_name
            && let Err(e) = self
                .platform
                .key_combo(&[self.os().keys.main.to_string(), "a".to_string()])
        {
            return Ok(ActionResult::error(id, format!("{e:#}")));
        }
        let mut typed = 0;
        let mut after_return = false;
        for (i, piece) in type_pieces(text).iter().enumerate() {
            if i > 0 {
                if self.stopped() {
                    return Err(Abort::Stopped);
                }
                if self.platform.locked() {
                    return Ok(ActionResult::error(
                        id,
                        format!("{LOCKED} (stopped after {typed} of {total} characters)"),
                    ));
                }
                self.check_takeover()?;
                if let Err(blocked) = self.guard_host(&Action::Type {
                    text: String::new(),
                }) {
                    return Ok(ActionResult::error(
                        id,
                        format!("{blocked} (stopped after {typed} of {total} characters)"),
                    ));
                }
                if code
                    && let Some(app) = self.unasked_code(&Action::Type {
                        text: text.to_string(),
                    })
                {
                    return Ok(ActionResult::error(
                        id,
                        format!(
                            "Stopped after {typed} of {total} characters: {} came to the front. \
                             Take a screenshot before typing there.",
                            app.name
                        ),
                    ));
                }
                // A dialog the Return before opened: nobody was asked about its button.
                if let Some(b) = self.risky_button(&Action::Type {
                    text: piece.to_string(),
                }) && !allowed.take().is_some_and(|a| same_button(&a, &b))
                {
                    return Ok(ActionResult::error(
                        id,
                        format!(
                            "Stopped after {typed} of {total} characters: the next key would press \
                             {:?}. Take a screenshot, and press it on its own if the task needs it.",
                            b.label
                        ),
                    ));
                }
            }
            // The Return before closed the field, and the next name would be commands.
            if after_return && let Some(why) = self.no_field(piece, insists) {
                return Ok(ActionResult::error(
                    id,
                    format!("{why} (stopped after {typed} of {total} characters)"),
                ));
            }
            after_return = piece == "\n";
            if piece == "\n"
                && let Err(blocked) = self.guard_return()
            {
                return Ok(ActionResult::error(
                    id,
                    format!("{blocked} (stopped after {typed} of {total} characters)"),
                ));
            }
            if let Err(e) = self.platform.type_text(piece) {
                return Ok(ActionResult::error(id, format!("{e:#}")));
            }
            if piece == "\n" {
                allowed = None;
            }
            if piece.ends_with('\t') {
                // The app has to move the focus before it can say where the next key goes.
                std::thread::sleep(FOCUS_SETTLE);
            }
            typed += piece.chars().count();
        }
        if hidden.is_some() {
            return Ok(ActionResult::text(
                id,
                "OK (extensions are hidden here and this field adds the file's own: myDive typed \
                 the name without it, so it is not doubled)",
            ));
        }
        if whole_name {
            return Ok(ActionResult::text(
                id,
                "OK (the field had only the name before the extension selected: myDive selected \
                 the whole name first, so the extension is not doubled)",
            ));
        }
        Ok(ActionResult::ok(id))
    }

    /// Several lines in an app that runs code are a script.
    fn goes_in_whole(&self, text: &str) -> bool {
        text.chars().count() <= MAX_SCRIPT_CHARS
            && text.trim_end_matches('\n').contains('\n')
            && self.script_app_in_front().is_some()
    }

    /// Why this text is not typed at all. What was said once lets the same text through next time.
    fn held_back_text(&mut self, text: &str) -> Option<String> {
        let total = text.chars().count();
        if total > MAX_TYPE_CHARS {
            return Some(format!(
                "type at most {MAX_TYPE_CHARS} characters per action ({total} given): split the text"
            ));
        }
        let insists = std::mem::take(&mut self.fieldless);
        if let Some(why) = self.no_field(text, insists) {
            self.fieldless = true;
            return Some(why);
        }
        self.wrong_file(text)
    }

    /// Why this text is not typed: no text field has the keys, and its letters would be commands.
    /// Where the app does not say what has them, only the apps known for it are kept out; where
    /// it is something else, once in a row, since a list may be searched by typing.
    fn no_field(&self, text: &str, insists: bool) -> Option<String> {
        if text.trim_matches(['\n', '\t']).is_empty() {
            return None;
        }
        let commands = self.keys_owner().is_some_and(|app| {
            let list = self.os().apps.letter_commands;
            list.contains(&bundle_name(&app).as_str())
        });
        let letters = text.chars().any(char::is_alphabetic);
        let held = |target| match target {
            TypingTarget::Text => false,
            _ if commands => true,
            TypingTarget::Other => letters && !insists,
            TypingTarget::Unknown => false,
        };
        let start = Instant::now();
        while held(self.platform.typing_target()) {
            if start.elapsed() >= FIELD_WAIT {
                return Some(if commands { NO_FIELD } else { MAYBE_NO_FIELD }.into());
            }
            sleep(Duration::from_millis(100));
        }
        None
    }

    /// Why this name is not typed: the file being renamed is not the one it describes. Said once;
    /// the same name for the same file then goes through, since only the task can tell.
    fn wrong_file(&mut self, text: &str) -> Option<String> {
        let said = self.doubted.take();
        let new = text.trim_end_matches('\n');
        if new.is_empty() || new.contains('\n') {
            return None;
        }
        let others = self.platform.names_beside();
        if others.is_empty() {
            return None;
        }
        let (old, _) = self.platform.focused_text()?;
        let other = meant_for(&old, new, &others)?;
        let doubt = Some((old.clone(), new.to_string()));
        if said == doubt {
            return None;
        }
        self.doubted = doubt;
        Some(format!(
            "Not typed: the file being renamed is {old:?}, and this name looks meant for \
             {other:?}. Its name field is still open: type the right name for {old:?}, or press \
             escape and select the other file. If this name is right for {old:?}, type it again."
        ))
    }

    /// A file name to type where its extension is hidden and added again, without the extension.
    fn without_hidden_extension(&self, text: &str) -> Option<String> {
        let name = text.trim_end_matches('\n');
        if name.contains('\n') || !name.contains('.') {
            return None;
        }
        let stem = without_extension(name, &self.platform.hidden_extension()?)?;
        Some(format!("{stem}{}", &text[name.len()..]))
    }

    /// The focused field holds a file name with only its stem selected, and the text to type ends
    /// with the same extension.
    fn selects_name_only(&self, text: &str) -> bool {
        if text.contains('\n') {
            return false;
        }
        let Some((value, (start, len))) = self.platform.focused_text() else {
            return false;
        };
        let Some((stem, ext)) = value.rsplit_once('.') else {
            return false;
        };
        if stem.is_empty() || ext.is_empty() || ext.len() > 8 || ext.contains(' ') {
            return false;
        }
        start == 0
            && len == stem.encode_utf16().count()
            && text
                .to_lowercase()
                .ends_with(&format!(".{}", ext.to_lowercase()))
    }

    /// Refuse a click or drag that would land in the app running myDive or in a terminal (a window,
    /// or its menu bar). When the platform cannot tell who gets the point, the frontmost app
    /// decides; when it cannot tell that either, the click is refused.
    fn guard_point(&self, lx: f64, ly: f64) -> Result<(), String> {
        let owner = self.platform.app_at(lx, ly);
        let protected = |p: &str| self.is_terminal(Some(p)) || self.hosts.contains(&bundle_name(p));
        // An item that opens in a terminal (Terminal's Dock icon, a .command in Finder): a click
        // launches or selects it, and a file dropped on it opens there.
        let opens = self.platform.opens_at(lx, ly);
        if opens.as_deref() == Some(UNREADABLE) && !self.opts.allow_terminal {
            return Err(
                "Blocked: this file manager does not say which file is at that point, and it may \
                 be a program. Switch it to its list view first (in its View menu), then take a \
                 screenshot."
                    .into(),
            );
        }
        if let Some(app) = opens.filter(|a| protected(a)) {
            return Err(format!(
                "Blocked: the item at that point opens in {}, the app running myDive or a terminal. \
                 Leave it alone and do the task with other apps.",
                bundle_name(&app)
            ));
        }
        if self.platform.menu_item_at(lx, ly) {
            self.guard_selection()?;
        }
        let front = self.platform.front_app();
        if owner.is_none() && front.is_none() {
            // The hit test failed and no window is in front: nothing says whose point it is.
            return Err(
                "Blocked: myDive cannot tell which app is at that point. Take a screenshot \
                 and try again, or use open_app to bring the target app to the front."
                    .into(),
            );
        }
        let blocked = match &owner {
            Some(o) => protected(o),
            None => front.as_deref().is_some_and(protected),
        };
        if !blocked {
            return Ok(());
        }
        let app = owner
            .or(front)
            .map(|p| bundle_name(&p))
            .unwrap_or_else(|| "an unknown app".into());
        Err(format!(
            "Blocked: that point is on {app}, the app running myDive or a terminal. Use open_app to \
             bring the target app to the front, then take a screenshot."
        ))
    }

    /// Refuse a Return that would run what is in the field as a command.
    fn guard_return(&self) -> Result<(), String> {
        match self.platform.return_runs() {
            Some(text) if !self.opts.allow_terminal => Err(format!(
                "Blocked: this field runs what is typed into it, and {:?} is not a folder. Type the \
                 full path of an existing folder, or press Escape.",
                truncate(&text, ui::TEXT_MAX)
            )),
            _ => Ok(()),
        }
    }

    /// Refuse what could open the selection while it holds an item that opens in a terminal: a
    /// .command selected in Finder runs on cmd+o, on Return in an Open panel or from a menu.
    fn guard_selection(&self) -> Result<(), String> {
        match self
            .platform
            .selection_opens()
            .into_iter()
            .find(|a| self.is_terminal(Some(a)))
        {
            Some(app) => Err(format!(
                "Blocked: the selection holds an item that opens in {}, a terminal. Click an empty \
                 spot or another item, or press an arrow key, then take a screenshot.",
                bundle_name(&app)
            )),
            None => Ok(()),
        }
    }

    /// The system this executor drives.
    pub fn os(&self) -> &'static Os {
        self.platform.os()
    }

    /// Where control `element` of the latest list is, in global logical points (guide mode's ring).
    pub fn control_center(&self, element: u32) -> Option<(f64, f64)> {
        self.platform.ui_target(element)?.center
    }

    /// The button this action would press, when its label says it deletes, sends or pays: a control
    /// by number, a click on it, or a Return that presses a dialog's default button.
    fn risky_button(&self, a: &Action) -> Option<UiTarget> {
        if self.opts.confirm == ConfirmMode::None {
            return None;
        }
        let button = match a {
            Action::Press { element } => self
                .platform
                .ui_target(*element)
                .filter(|t| ["button", "menu button", "menu item", "link"].contains(&&*t.role)),
            Action::Click {
                button: Button::Left,
                at,
                ..
            } => {
                let (x, y) = match at {
                    Some(p) => self.screen.to_logical(*p),
                    None => self.platform.mouse_position().ok()?,
                };
                self.platform.button_at(x, y)
            }
            // Each key of a combo with more than one: they all go down.
            Action::Key { combo, .. } | Action::HoldKey { combo, .. } => {
                let keys = as_typed(&parse_combo(combo).ok()?);
                let (held, others): (Vec<_>, Vec<_>) = keys
                    .iter()
                    .cloned()
                    .partition(|k| MODIFIERS.contains(&k.as_str()));
                if others.len() < 2 {
                    self.platform.key_button(&keys)
                } else {
                    return others.into_iter().find_map(|k| {
                        let one: Vec<String> = held.iter().cloned().chain([k]).collect();
                        self.platform.key_button(&one).filter(|b| self.is_risky(b))
                    });
                }
            }
            Action::Type { text } if text.contains('\n') => self.platform.default_button(),
            // The first character, and a space wherever it is: the others do nothing on a focused
            // button. What they would meet after a tab is not there yet (type_pieces).
            Action::Type { text } => {
                let first = text.chars().next()?.to_lowercase().to_string();
                let first = (first != " ").then_some(first);
                let space = text.contains(' ').then(|| "space".to_string());
                let mut keys = first.into_iter().chain(space);
                return keys
                    .find_map(|k| self.platform.key_button(&[k]).filter(|b| self.is_risky(b)));
            }
            _ => None,
        };
        button.filter(|b| self.is_risky(b))
    }

    fn is_risky(&self, button: &UiTarget) -> bool {
        let calculator = button
            .app
            .as_deref()
            .is_some_and(|a| bundle_name(a) == self.os().apps.calculator);
        let risky = ui::risky_label(&button.label)
            || button
                .question
                .as_deref()
                .is_some_and(|q| ui::risky_answer(&button.label, q));
        !calculator && risky
    }

    /// Whether to ask the user first. `button` is the risky button the action would press.
    fn needs_confirmation(&mut self, a: &Action, button: Option<&UiTarget>) -> bool {
        if let Some(b) = button
            && let Some((_, _, at)) = self
                .granted
                .take_if(|(app, label, _)| *app == b.app && *label == b.label)
            && at.elapsed() < GRANT
        {
            return false;
        }
        match self.opts.confirm {
            ConfirmMode::None => false,
            ConfirmMode::All => !matches!(
                a,
                Action::Screenshot | Action::Zoom { .. } | Action::Wait { .. }
            ),
            ConfirmMode::Risky => match a {
                Action::Key { combo, .. } | Action::HoldKey { combo, .. } => {
                    parse_combo(combo)
                        .map(|k| self.os().keys.is_risky(&as_typed(&k)))
                        .unwrap_or(true)
                        || button.is_some()
                }
                Action::Menu { path } => self.risky_menu(path),
                _ => button.is_some(),
            },
        }
    }

    /// A menu item that quits, closes, deletes or moves to the Trash, told by the command behind
    /// it (the same in every language), by its shortcut, or by its title (Message > Send). One that
    /// cannot be found is judged by the title asked for: it may be there a moment later.
    fn risky_menu(&self, path: &[String]) -> bool {
        let Ok(item) = self.platform.ui_menu_item(path) else {
            return path.last().is_some_and(|t| ui::risky_label(t));
        };
        item.command
            .as_deref()
            .is_some_and(|c| self.os().risky_commands.contains(&c))
            || item
                .shortcut
                .as_deref()
                .and_then(|s| parse_combo(s).ok())
                .is_some_and(|k| self.os().keys.is_risky(&k))
            || item.path.last().is_some_and(|t| ui::risky_label(t))
    }

    /// Press and set_value go to the control's own app, whatever is in front: it must not be the
    /// app running myDive or a terminal, nor an item that opens in one (a Finder row of a
    /// .command), and nothing may open the selection while it holds such an item.
    fn guard_control(&self, element: u32) -> Result<(), String> {
        let Some(target) = self.platform.ui_target(element) else {
            return Err(format!(
                "e{element} is not in the latest controls list: take a screenshot and use a number \
                 from the new list"
            ));
        };
        let protected = |p: &str| self.is_terminal(Some(p)) || self.hosts.contains(&bundle_name(p));
        match target.app.as_deref() {
            Some(app) if protected(app) => {
                return Err(format!(
                    "Blocked: e{element} belongs to {}, the app running myDive or a terminal. Use \
                     open_app to bring the target app to the front, then take a screenshot.",
                    bundle_name(app)
                ));
            }
            Some(_) => {}
            None => {
                return Err(format!(
                    "Blocked: myDive cannot tell which app e{element} belongs to. Take a \
                     screenshot and try again."
                ));
            }
        }
        if let Some((x, y)) = target.center
            && let Some(app) = self.platform.opens_at(x, y).filter(|a| protected(a))
        {
            return Err(format!(
                "Blocked: e{element} opens in {}, the app running myDive or a terminal. Leave it \
                 alone and do the task with other apps.",
                bundle_name(&app)
            ));
        }
        self.guard_selection()
    }

    /// Menus go to the app whose menu bar is shown (the active app; the front window's when the
    /// active one is myDive): neither may be the app running myDive or a terminal, as for keys.
    fn guard_menu(&self) -> Result<(), String> {
        let protected = |p: &str| self.is_terminal(Some(p)) || self.hosts.contains(&bundle_name(p));
        let front = self.platform.front_app();
        if front.is_none() {
            return Err(
                "Blocked: myDive cannot tell which app is in front. Use open_app to \
                        bring the target app to the front."
                    .into(),
            );
        }
        match [front, self.platform.active_app()]
            .into_iter()
            .flatten()
            .find(|a| protected(a))
        {
            Some(app) => Err(format!(
                "Blocked: the frontmost app is {}, the app running myDive or a terminal. Use \
                 open_app to bring the target app to the front, then take a screenshot.",
                bundle_name(&app)
            )),
            None => self.guard_selection(),
        }
    }

    fn is_terminal(&self, path: Option<&str>) -> bool {
        !self.opts.allow_terminal
            && path.is_some_and(|p| self.os().apps.terminals.contains(&bundle_name(p).as_str()))
    }

    /// Refuse keystrokes that would land in the app running myDive (a stray Return there runs a
    /// command or sends a chat message) or in a terminal. Cmd shortcuts without Return pass, so
    /// the agent can still cmd+tab away; open_app is the reliable way out.
    fn guard_host(&self, a: &Action) -> Result<(), String> {
        let keys = match a {
            Action::Click { at, .. } => {
                let (x, y) = match at {
                    Some(p) => self.screen.to_logical(*p),
                    None => self.platform.mouse_position().map_err(|e| e.to_string())?,
                };
                return self.guard_point(x, y);
            }
            Action::Drag { from, to } => {
                let (fx, fy) = self.screen.to_logical(*from);
                let (tx, ty) = self.screen.to_logical(*to);
                return self.guard_point(fx, fy).and(self.guard_point(tx, ty));
            }
            Action::OpenApp { app } => {
                // A path opens the bundle it names or lies in: ".../Terminal.app/Contents/MacOS/
                // Terminal" launches Terminal, so every .app in it is checked. A path with no
                // .app in it is a file or a URL, which `open` would hand to its default app.
                let ext = self.os().apps.extension;
                let meant = self.platform.app_path(app);
                if app.contains(std::path::is_separator) {
                    let bundles: Vec<&str> = app
                        .split(std::path::is_separator)
                        .filter(|c| self.os().apps.is_app(c))
                        .collect();
                    if bundles.is_empty() {
                        return Err(format!(
                            "Blocked: open_app takes an app name or the path of an {ext}, \
                             not a file or a URL. Open files from the app's own Open panel."
                        ));
                    }
                    // And by what it is, where a file with any name can start a terminal (Linux).
                    return if bundles.iter().any(|b| self.is_terminal(Some(b)))
                        || self.is_terminal(meant.as_deref())
                    {
                        Err(TERMINAL_BLOCKED.into())
                    } else {
                        Ok(())
                    };
                }
                // By the name as given and by the app it stands for: "Terminale.app" is no file
                // on an Italian Mac, and opens Terminal.
                let named = if self.os().apps.is_app(app) {
                    app.clone()
                } else {
                    format!("{app}{ext}")
                };
                return if self.is_terminal(Some(&named)) || self.is_terminal(meant.as_deref()) {
                    Err(TERMINAL_BLOCKED.into())
                } else {
                    Ok(())
                };
            }
            Action::Press { element } | Action::SetValue { element, .. } => {
                return self.guard_control(*element);
            }
            Action::Menu { .. } => return self.guard_menu(),
            Action::Type { .. } => Vec::new(),
            Action::Key { combo, .. } | Action::HoldKey { combo, .. } => {
                parse_combo(combo).map_err(|e| e.to_string())?
            }
            _ => return Ok(()),
        };
        // Spotlight floats above the front window, so front_app does not see it, and it runs
        // shell scripts: while it is up only escape (to close it) passes.
        if let Some(panel) = self
            .platform
            .keyboard_panel()
            .filter(|p| self.is_terminal(Some(p)))
            && keys != ["esc"]
        {
            return Err(format!(
                "Blocked: {} is open and takes the keyboard, and it can run shell scripts. Press \
                 escape to close it, then use open_app.",
                bundle_name(&panel)
            ));
        }
        if has(&keys, "enter") {
            self.guard_return()?;
        }
        // Moving the selection is fine; anything else may open it.
        let navigation = !keys.is_empty()
            && keys.iter().all(|k| {
                matches!(
                    k.as_str(),
                    "esc" | "up" | "down" | "left" | "right" | "tab" | "shift"
                )
            });
        if !navigation {
            self.guard_selection()?;
        }
        let front = self.platform.front_app();
        // Keys go to the active app. It owns the front window, except when a floating window has
        // the keyboard (iTerm's hotkey window, an app's quick-entry panel): both must pass.
        let active = self.platform.active_app();
        let cmd_shortcut = self.os().keys.has_main(&keys) && !has(&keys, "enter");
        let in_host = |app: &Option<String>| {
            app.as_deref()
                .is_some_and(|a| self.hosts.contains(&bundle_name(a)))
        };
        // cmd+tab (and shift+cmd+tab) switch away from anything.
        let app_switch = self.os().keys.switches_app(&keys);
        // In a terminal only cmd shortcuts pass, and not cmd+v (pasting runs text too). Where
        // shortcuts use ctrl none does: ctrl+m is Return there, and ctrl+r runs the history.
        let harmless = cmd_shortcut && self.os().keys.main != "ctrl" && !has(&keys, "v");
        if (self.is_terminal(front.as_deref()) || self.is_terminal(active.as_deref()))
            && !app_switch
            && !harmless
        {
            return Err(TERMINAL_BLOCKED.into());
        }
        // Other cmd shortcuts pass, but not into the app running myDive: cmd+q there quits it.
        if app_switch || cmd_shortcut && !in_host(&front) && !in_host(&active) {
            return Ok(());
        }
        if let Some(a) = active.filter(|a| self.hosts.contains(&bundle_name(a))) {
            return Err(format!(
                "Blocked: the keyboard belongs to {}, the app running myDive. Use open_app to bring \
                 the target app to the front, then take a screenshot.",
                bundle_name(&a)
            ));
        }
        match front {
            Some(f) if !self.hosts.contains(&bundle_name(&f)) => Ok(()),
            other => Err(format!(
                "Blocked: the frontmost window belongs to {}, the app running myDive. Use open_app to \
                 bring the target app to the front, then take a screenshot.",
                other
                    .map(|f| bundle_name(&f))
                    .unwrap_or_else(|| "an unknown app".into())
            )),
        }
    }

    fn dispatch(&mut self, pa: &PlannedAction) -> Result<ActionResult> {
        let id = pa.id.as_str();
        let p = &self.platform;
        match &pa.action {
            Action::Screenshot => {
                self.settle();
                Ok(ActionResult::image(id, self.screen.capture()?))
            }
            Action::Zoom { region } => {
                self.settle();
                Ok(ActionResult::image(id, self.screen.zoom(*region)?))
            }
            Action::Click {
                button,
                count,
                at,
                hold,
            } => {
                if let Some(at) = at {
                    let (x, y) = self.screen.to_logical(*at);
                    p.mouse_move(x, y)?;
                }
                p.click(*button, (*count).clamp(1, 3), &hold_keys(hold)?)?;
                Ok(ActionResult::ok(id))
            }
            Action::Drag { from, to } => {
                p.drag(
                    self.screen.to_logical(*from),
                    self.screen.to_logical(*to),
                    &[],
                )?;
                Ok(ActionResult::ok(id))
            }
            Action::MouseMove { to } => {
                let (x, y) = self.screen.to_logical(*to);
                p.mouse_move(x, y)?;
                Ok(ActionResult::ok(id))
            }
            Action::Scroll {
                at,
                direction,
                amount,
            } => {
                let (x, y) = match at {
                    Some(at) => {
                        let (x, y) = self.screen.to_logical(*at);
                        p.mouse_move(x, y)?;
                        // What the pointer lights up as it arrives is not the scroll.
                        sleep(SCROLL_GAP);
                        (x, y)
                    }
                    None => p.mouse_position()?,
                };
                let horizontal = matches!(direction, Direction::Left | Direction::Right);
                let before = self.screen.around(x, y);
                let from = p.scroll_position(x, y, horizontal);
                let n = (*amount).clamp(1, 50) as i32 * SCROLL_LINES_PER_STEP;
                match direction {
                    Direction::Up => p.scroll(0, n)?,
                    Direction::Down => p.scroll(0, -n)?,
                    Direction::Left => p.scroll(-n, 0)?,
                    Direction::Right => p.scroll(n, 0)?,
                }
                let moved = before.map(|b| {
                    (0..SCROLL_LOOKS).any(|_| {
                        sleep(SCROLL_GAP);
                        self.screen.around(x, y).is_some_and(|now| b.differs(&now))
                    })
                });
                let to = self.scroll_rest(x, y, horizontal, moved);
                Ok(ActionResult::text(
                    id,
                    scroll_note(*direction, moved, from, to),
                ))
            }
            Action::Type { text } => {
                p.type_text(text)?;
                Ok(ActionResult::ok(id))
            }
            Action::Key { combo, repeat } => self.key(id, &pa.action, combo, *repeat),
            Action::HoldKey { combo, secs } => {
                p.key_hold(&parse_combo(combo)?, secs.clamp(0.0, MAX_WAIT_S))?;
                Ok(ActionResult::ok(id))
            }
            Action::Wait { secs } => {
                sleep(Duration::from_secs_f64(secs.clamp(0.0, MAX_WAIT_S)));
                Ok(ActionResult::ok(id))
            }
            Action::OpenApp { app } => self.open_app(id, app),
            Action::OpenSettings { pane } => self.open_settings(id, pane),
            Action::Press { element } => Ok(ActionResult::text(id, p.ui_press(*element)?)),
            Action::SetValue { element, text } => {
                if let Some(why) = too_long(text) {
                    bail!(why);
                }
                Ok(ActionResult::text(id, p.ui_set_value(*element, text)?))
            }
            Action::Menu { path } => {
                let item = p.ui_menu_item(path)?;
                if let Some(why) = is_disabled(&item) {
                    bail!(why);
                }
                Ok(ActionResult::text(id, p.ui_press_menu(path)?))
            }
            Action::Invalid { reason } => bail!("{reason}"),
        }
    }

    /// The app that gets the keys: the active app (a floating panel or HUD can have them while
    /// another app's window is in front), else the front window's.
    fn keys_owner(&self) -> Option<String> {
        self.platform
            .active_app()
            .or_else(|| self.platform.front_app())
    }

    fn key(&self, id: &str, action: &Action, combo: &str, repeat: u32) -> Result<ActionResult> {
        let keys = parse_combo(combo)?;
        let shortcuts = &self.os().keys;
        let cmd = shortcuts.has_main(&keys);
        // cmd+q and cmd+w can close the app that has the keys, and the next press would go to
        // whatever comes next (once, myDive itself): they go once.
        let closes = shortcuts.closes(&keys);
        let n = if closes { 1 } else { repeat.clamp(1, 50) };
        let copying = shortcuts.copies(&keys);
        let window = shortcuts.opens_window(&keys);
        let base = if window {
            self.platform.window_signature()
        } else {
            None
        };
        let before = if copying {
            self.platform.clipboard_change_count()
        } else {
            None
        };
        let owner = self.keys_owner();
        for i in 0..n {
            // Every press is checked like the first: the one before may have moved the keys.
            if i > 0 {
                if cmd {
                    sleep(REPEAT_SETTLE);
                }
                if self.stopped() {
                    return Ok(ActionResult::error(
                        id,
                        format!("stopped after {i} of {n} presses: the run was stopped"),
                    ));
                }
                if let Err(blocked) = self.guard_host(action) {
                    return Ok(ActionResult::error(
                        id,
                        format!("{blocked} ({i} of {n} presses were sent)"),
                    ));
                }
                let now = self.keys_owner();
                if let Some(b) = self.risky_button(action) {
                    return Ok(ActionResult::error(
                        id,
                        format!(
                            "Stopped after {i} of {n} presses: the next would press {:?}. Take a \
                             screenshot, and press it on its own if the task needs it.",
                            b.label
                        ),
                    ));
                }
                if now != owner {
                    return Ok(ActionResult::error(
                        id,
                        format!(
                            "Blocked: after {i} of {n} presses the keys moved to {}. Take a \
                             screenshot before pressing more.",
                            now.as_deref().map(bundle_name).unwrap_or("no app".into())
                        ),
                    ));
                }
            }
            self.platform.key_combo(&keys)?;
        }
        if closes && repeat > 1 {
            return Ok(ActionResult::text(
                id,
                format!(
                    "pressed once, not {repeat} times: {} go one at a time. Take a \
                     screenshot, then press again if needed.",
                    self.os().words.closing_keys
                ),
            ));
        }
        if copying {
            return Ok(ActionResult::text(id, self.clipboard_report(before)));
        }
        if window {
            return Ok(ActionResult::text(
                id,
                self.await_window(base, Duration::from_secs(2)),
            ));
        }
        // Until then the app in front is still the one left behind.
        if (shortcuts.switches_desktop)(&keys) || shortcuts.switches_app(&keys) {
            sleep(DESKTOP_SETTLE);
        }
        Ok(ActionResult::ok(id))
    }

    /// The scroll position once it has stopped changing: apps scroll with an animation.
    fn scroll_rest(&self, x: f64, y: f64, horizontal: bool, moved: Option<bool>) -> Option<f64> {
        let mut last = self.platform.scroll_position(x, y, horizontal)?;
        if moved == Some(false) {
            return Some(last);
        }
        for _ in 0..SCROLL_LOOKS {
            sleep(SCROLL_GAP);
            let now = self.platform.scroll_position(x, y, horizontal)?;
            if now == last {
                break;
            }
            last = now;
        }
        Some(last)
    }

    /// After the model's own cmd+c / cmd+x: say whether the copy happened and what it holds,
    /// so it does not paste blind (models often copy with nothing selected).
    fn clipboard_report(&self, before: Option<i64>) -> String {
        let Some(before) = before else {
            return "OK".into();
        };
        let changed = (0..10).any(|_| {
            let c = self.platform.clipboard_change_count() != Some(before);
            if !c {
                sleep(Duration::from_millis(50)); // the app writes the pasteboard asynchronously
            }
            c
        });
        if !changed {
            return "OK, but the clipboard did not change: probably nothing was selected".into();
        }
        match self.platform.clipboard_text() {
            Ok(text) => format!(
                "OK, the clipboard now holds {} characters: {:?}",
                text.chars().count(),
                truncate(&text, 80)
            ),
            Err(kinds) => format!(
                "OK, the clipboard now holds non-text data ({})",
                if kinds.is_empty() {
                    "unknown".into()
                } else {
                    kinds.join(", ")
                }
            ),
        }
    }

    /// After a shortcut that may open a window: wait for it, then a grace period. Open and Save
    /// panels show their title before they take keys.
    fn await_window(&self, base: Option<WindowSig>, timeout: Duration) -> String {
        let Some(base) = base else {
            sleep(Duration::from_millis(300));
            return "OK".into();
        };
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let sig = self.platform.window_signature();
            if sig.as_ref() != Some(&base) {
                sleep(Duration::from_millis(300));
                let (title, sheet) = match &sig {
                    Some(s) if !s.title.is_empty() => (s.title.clone(), s.sheets > 0),
                    Some(s) => ("no focused window".into(), s.sheets > 0),
                    None => ("no focused window".into(), false),
                };
                let sheet = if sheet { ", with a sheet open" } else { "" };
                return format!("OK (now in front: {title:?}{sheet})");
            }
            sleep(Duration::from_millis(50));
        }
        "OK (no window, panel or sheet opened or closed within 2 s)".into()
    }

    fn open_app(&self, id: &str, name: &str) -> Result<ActionResult> {
        self.platform
            .open_app(name)
            .with_context(|| format!("cannot open app {name:?}"))?;
        self.wait_front(id, name)
    }

    /// A pane by its fixed name, whatever the Mac's language: the model searching the settings
    /// for a translated word landed on the wrong pane.
    fn settings_pane(&self, pane: &str) -> Result<String> {
        let pane = pane.trim().to_lowercase().replace([' ', '-'], "_");
        let settings = &self.os().settings;
        if settings.panes.is_empty() {
            bail!(
                "myDive knows no settings panes on {}: open the desktop's settings app with open_app",
                self.os().name
            );
        }
        if !settings.panes.contains(&pane.as_str()) {
            bail!(
                "unknown settings pane {pane:?}; open_settings takes one of: {}",
                settings.panes.join(", ")
            );
        }
        Ok(pane)
    }

    fn open_settings(&self, id: &str, pane: &str) -> Result<ActionResult> {
        let pane = self.settings_pane(pane)?;
        let settings = &self.os().settings;
        self.platform
            .open_settings(&pane)
            .with_context(|| format!("cannot open the settings pane {pane:?}"))?;
        // Already in front on another pane, System Settings is "ready" at once: give the pane
        // time to load.
        sleep(Duration::from_millis(600));
        let mut res = self.wait_front(id, settings.app)?;
        if let (true, Some(note)) = (res.ok, (settings.note)(&pane)) {
            res.text.push_str(note);
        }
        Ok(res)
    }

    /// Wait until the app asked for is frontmost, then until it is ready for keys.
    fn wait_front(&self, id: &str, name: &str) -> Result<ActionResult> {
        let target = self.platform.app_path(name).map(|t| bundle_name(&t));
        // Safari and System Settings take ~4 s cold.
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut front = None;
        while Instant::now() < deadline {
            front = self.platform.front_app();
            // Wait for the app asked for, not just any app: right after the launch the previous
            // app is still in front.
            let ready = match (&front, &target) {
                (Some(f), Some(t)) => bundle_name(f) == *t,
                (Some(f), None) => !self.hosts.contains(&bundle_name(f)),
                _ => false,
            };
            if ready {
                self.wait_ready(Duration::from_secs(2));
                return Ok(ActionResult::text(
                    id,
                    format!(
                        "{} is now frontmost",
                        front.as_deref().map(bundle_name).unwrap_or_default()
                    ),
                ));
            }
            sleep(Duration::from_millis(100));
        }
        let now = front
            .as_deref()
            .map(bundle_name)
            .unwrap_or_else(|| "unknown".into());
        bail!("opened {name:?} but it did not come to the front within 8 s (frontmost: {now})")
    }

    /// A just-launched app can drop the first shortcut: wait until it has a focused window (some
    /// apps start with none), then a short grace period.
    fn wait_ready(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self
                .platform
                .window_signature()
                .is_some_and(|s| !s.title.is_empty())
            {
                break;
            }
            sleep(Duration::from_millis(100));
        }
        sleep(Duration::from_millis(400));
    }
}

fn too_long(value: &str) -> Option<String> {
    let total = value.chars().count();
    (total > MAX_TYPE_CHARS).then(|| {
        format!(
            "set_value takes at most {MAX_TYPE_CHARS} characters ({total} given): split the text"
        )
    })
}

fn is_disabled(item: &ui::MenuItem) -> Option<String> {
    let path = || item.path.join(" > ");
    (!item.enabled).then(|| format!("{} is disabled now: take a screenshot to see why", path()))
}

fn hold_keys(hold: &Option<String>) -> Result<Vec<String>> {
    match hold {
        Some(h) if !h.is_empty() => {
            let keys = parse_combo(h)?;
            if let Some(k) = keys.iter().find(|k| !MODIFIERS.contains(&k.as_str())) {
                return Err(anyhow!(
                    "only modifiers can be held during a click, not {k:?}"
                ));
            }
            Ok(keys)
        }
        _ => Ok(Vec::new()),
    }
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// The longest part of a dialog's text shown when asking about its Yes.
const QUESTION_MAX: usize = 200;

/// The same button before and after a question. Not by position: a window may have moved.
fn same_button(a: &UiTarget, b: &UiTarget) -> bool {
    a.app == b.app && a.label == b.label
}

/// What the user is asked: the button by its label, which says more than a number or a point.
fn describe_press(os: &Os, a: &Action, b: &UiTarget) -> String {
    let mut button = format!("{:?}", truncate(&b.label, ui::TEXT_MAX));
    if let Some(q) = b.question.as_deref().filter(|_| !ui::risky_label(&b.label)) {
        button += &format!(" to {:?}", truncate(q, QUESTION_MAX));
    }
    let app = b
        .app
        .as_deref()
        .map(|p| format!(" in {}", os.apps.name(p)))
        .unwrap_or_default();
    match a {
        Action::Press { .. } => format!("press {button}{app}"),
        Action::Click { .. } => format!("click {button}{app}"),
        _ => format!("{}, which presses {button}{app}", a.describe()),
    }
}

/// How long an app takes to move the focus after a tab.
const FOCUS_SETTLE: Duration = Duration::from_millis(100);

/// Text split for typing: every newline is a piece of its own, the rest in pieces of at most
/// `TYPE_CHUNK` characters.
fn type_pieces(text: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut cur = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c == '\n' {
            if !cur.is_empty() {
                pieces.push(std::mem::take(&mut cur));
            }
            pieces.push("\n".into());
            continue;
        }
        cur.push(c);
        // A tab can leave the keys on a button, which a space presses: what follows is checked as a
        // text of its own. Not for a table without spaces, where each check would cost time.
        let next = rest.split(['\t', '\n']).next().unwrap_or("");
        let checked = c == '\t' && next.contains(' ');
        if checked || cur.chars().count() >= TYPE_CHUNK {
            pieces.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        pieces.push(cur);
    }
    pieces
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    #[test]
    fn a_tab_ends_a_piece_when_a_space_follows() {
        assert_eq!(type_pieces("a b\tc d\n"), ["a b\t", "c d", "\n"]);
        assert_eq!(type_pieces("a\t \tb\tc"), ["a\t", " \tb\tc"]);
        assert_eq!(type_pieces("1\t2\n3\t4"), ["1\t2", "\n", "3\t4"]);
    }

    #[test]
    fn a_scroll_says_where_it_ended() {
        let note = |d, moved, from, to| scroll_note(d, moved, from, to);
        let down = Direction::Down;
        assert_eq!(
            note(down, Some(true), Some(0.2), Some(1.0)),
            "scrolled down to the end; there is more above"
        );
        assert!(note(down, Some(true), Some(0.2), Some(0.4)).contains("now at 40%"));
        // Close to an end is not the end.
        assert!(note(down, Some(true), Some(0.2), Some(0.994)).contains("now at 99%"));
        assert_eq!(
            note(Direction::Up, Some(false), Some(0.0), Some(0.0)),
            "nothing moved: what is under the pointer is already at the start (for another list, \
             point at it)"
        );
        // The bar did not move with the pixels: it belongs to the page around the list.
        assert!(note(down, Some(true), Some(1.0), Some(1.0)).contains("may be more"));
        assert!(note(down, Some(false), None, None).contains("or this spot does not scroll"));
        assert!(note(down, Some(false), Some(0.5), Some(0.5)).contains("does not scroll"));
        assert_eq!(note(down, None, None, None), "scrolled down");
    }
}
