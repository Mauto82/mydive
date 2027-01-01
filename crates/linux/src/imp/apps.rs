//! Apps by the names the desktop's menus show, opened or brought to the front, and the app each
//! window belongs to.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use mydive_core::platform::bundle_name;
use x11rb::protocol::xproto::Window;

use super::{bus, processes, window_list};
use crate::desktop_entry::{self, Entry, is_interpreter, program_name, runs_commands};
use crate::os::MYDIVE;

/// The title of myDive's question (dialog.rs), whose window is zenity's.
pub const QUESTION_TITLE: &str = "myDive";

/// How long the list of apps holds: an app installed during a run is found soon after.
const FRESH: Duration = Duration::from_secs(5);

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// The session's language, as the files name it: it_IT.
fn language() -> String {
    let set = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(var);
    let set = set.unwrap_or_default();
    set.split(['.', '@']).next().unwrap_or("").into()
}

fn home() -> PathBuf {
    PathBuf::from(var("HOME").unwrap_or_else(|| "/nonexistent".into()))
}

/// Where the `.desktop` files are, the user's own first.
fn folders() -> Vec<PathBuf> {
    let own = var("XDG_DATA_HOME").map_or_else(|| home().join(".local/share"), PathBuf::from);
    let system = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut out = vec![own.join("applications")];
    out.push(own.join("flatpak/exports/share/applications"));
    out.extend(std::env::split_paths(&system).map(|d| d.join("applications")));
    out.push("/var/lib/flatpak/exports/share/applications".into());
    let mut seen = Vec::new();
    out.retain(|d| {
        let new = !seen.contains(d);
        seen.push(d.clone());
        new
    });
    out
}

/// Every `.desktop` file in a folder and in those inside it.
fn files_in(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(list) = fs::read_dir(folder) else {
        return;
    };
    let mut here: Vec<PathBuf> = list.flatten().map(|e| e.path()).collect();
    here.sort();
    for path in here {
        if path.extension().is_some_and(|e| e == "desktop") {
            out.push(path);
        } else if depth > 0 && path.is_dir() {
            files_in(&path, depth - 1, out);
        }
    }
}

/// Whether this user can have written the file, and so the model in an editor: it is in their
/// home, or it is theirs.
fn is_own(path: &Path) -> bool {
    let me = fs::metadata("/proc/self").map_or(0, |m| m.uid());
    path.starts_with(home()) || me != 0 && fs::metadata(path).is_ok_and(|m| m.uid() == me)
}

/// What the desktop's menus list, and the hidden entries, which tell the app of a window.
pub fn installed() -> Arc<Vec<Entry>> {
    static LAST: Mutex<Option<(Instant, Arc<Vec<Entry>>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, list)) = last.as_ref()
        && at.elapsed() < FRESH
    {
        return list.clone();
    }
    let language = language();
    let (mut system, mut own) = (Vec::new(), Vec::new());
    for folder in folders() {
        let mut files = Vec::new();
        files_in(&folder, 2, &mut files);
        for f in files {
            let Ok(text) = fs::read(&f) else {
                continue;
            };
            let text = String::from_utf8_lossy(&text);
            let Some(e) = Entry::parse(&f.to_string_lossy(), &text, &language) else {
                continue;
            };
            let list = if is_own(&f) { &mut own } else { &mut system };
            // The first folder that has a file hides the same one in the others.
            if !list.iter().any(|o: &Entry| o.id == e.id) {
                list.push(e);
            }
        }
    }
    let list = Arc::new(desktop_entry::trusted(system, own));
    *last = Some((Instant::now(), list.clone()));
    list
}

/// The app a name stands for: a `.desktop` file by its path, only among the installed ones, else
/// the name the menus show.
pub fn find(name: &str) -> Option<Entry> {
    let name = name.trim();
    let apps = installed();
    if name.contains('/') {
        // The name a window's app goes by, too: that is how it is brought back to the front.
        return apps
            .iter()
            .find(|e| e.path == name)
            .or_else(|| apps.iter().find(|e| e.identity() == name))
            .cloned();
    }
    desktop_entry::choose(&apps, name).cloned()
}

/// What a window's app is known by to the rules: the path of its `.desktop` file; for what runs
/// commands, the path of the program or one name for them all; for an app without a file, its
/// program.
pub fn identity(w: Window) -> Option<String> {
    let classes = window_list::classes(w);
    let pid = window_list::pid_of(w);
    let exe = pid.and_then(processes::exe_of);
    let program = exe.as_deref().map(program_name).unwrap_or_default();
    if program == "zenity" && window_list::title(w) == QUESTION_TITLE {
        return Some(format!("/{MYDIVE}"));
    }
    // The app running myDive goes by its program, which is among the hosts from the start: its
    // window can open later, and be another program's by its file.
    if pid.is_some_and(processes::is_own) {
        return exe;
    }
    // Before the files: a terminal can have one with any name.
    if runs_commands(&program) && !is_interpreter(&program) {
        return exe;
    }
    if let Some(c) = classes.iter().find(|c| runs_commands(c)) {
        return Some(format!("/{}", c.to_lowercase()));
    }
    let names: Vec<&str> = classes.iter().map(String::as_str).collect();
    let apps = installed();
    if let Some(e) = desktop_entry::of_window(&apps, &names, &program) {
        return Some(e.identity());
    }
    pid.and_then(processes::named_program)
        .or_else(|| classes.last().map(|c| format!("/{}", c.to_lowercase())))
}

/// An app's name as the menus show it, which open_app takes: "Mousepad", and not
/// "org.xfce.mousepad".
pub fn shown_name(identity: &str) -> String {
    let apps = installed();
    let own = apps.iter().find(|e| e.path == identity);
    own.map_or_else(
        || crate::LINUX.apps.name(identity).to_string(),
        |e| e.name.clone(),
    )
}

/// Whether the window runs what is typed into it.
pub fn is_terminal(w: Window) -> bool {
    identity(w).is_some_and(|a| crate::os::TERMINALS.contains(&bundle_name(&a).as_str()))
}

/// The apps running myDive: its parent processes by their program, by their `.desktop` file, and
/// by whatever their windows go by.
pub fn own_hosts() -> Vec<String> {
    let chain = processes::own_chain();
    let mut out: Vec<String> = Vec::new();
    let mut add = |name: String| {
        if !out.contains(&name) {
            out.push(name);
        }
    };
    let apps = installed();
    for (_, exe) in &chain {
        add(exe.clone());
        // The files of the shells and the script hosts are other people's scripts.
        if !runs_commands(exe)
            && let Some(e) = desktop_entry::of_window(&apps, &[], exe)
        {
            add(e.identity());
        }
    }
    for w in window_list::managed() {
        if let Some(pid) = window_list::pid_of(w)
            && chain.iter().any(|(p, _)| *p == pid)
            && let Some(app) = identity(w)
        {
            add(app);
        }
    }
    out
}

/// Brings the app's window to the front, or starts the app when it has none.
/// The app of this name, or an error with the names that are like it.
pub fn wanted(name: &str) -> Result<Entry> {
    find(name).ok_or_else(|| {
        let near = desktop_entry::similar(&installed(), name);
        let near = if near.is_empty() {
            String::new()
        } else {
            format!("; similar names: {}", near.join(", "))
        };
        anyhow!("no app is called {name:?} on this computer{near}")
    })
}

pub fn open(name: &str) -> Result<()> {
    let app = wanted(name)?;
    let theirs = app.identity();
    if let Some(w) = window_of(&theirs) {
        to_front(w);
        return Ok(());
    }
    bus::turn_on();
    start(&app)?;
    settle(&theirs);
    Ok(())
}

/// The topmost window of an app, minimised ones too, with a title: helpers often have none.
fn window_of(identity: &str) -> Option<Window> {
    let named = |w: &Window| !window_list::title(*w).is_empty();
    window_list::managed()
        .into_iter()
        .filter(named)
        .find(|w| self::identity(*w).as_deref() == Some(identity))
}

fn is_front(w: Window) -> bool {
    window_list::foreground() == Some(w)
}

fn to_front(w: Window) {
    let _ = window_list::activate(w);
    for _ in 0..20 {
        if is_front(w) {
            // The app still has to learn that it has the keys.
            sleep(Duration::from_millis(100));
            return;
        }
        sleep(Duration::from_millis(50));
    }
}

/// Waits for the window of an app just started, and brings it to the front when the window
/// manager left it behind.
fn settle(identity: &str) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(15) {
        sleep(Duration::from_millis(100));
        if let Some(w) = window_of(identity) {
            // Most come to the front by themselves, a moment after they appear.
            sleep(Duration::from_millis(400));
            if !is_front(w) {
                to_front(w);
            }
            return;
        }
    }
}

/// Browsers on Chromium's engine: without this switch they show their own buttons to the
/// accessibility bus and nothing of the page (experiments section 75).
const CHROMIUM: [&str; 9] = [
    "chromium",
    "chromium-browser",
    "chrome",
    "google-chrome",
    "google-chrome-stable",
    "google-chrome-beta",
    "brave-browser",
    "brave-browser-stable",
    "microsoft-edge-stable",
];
const SHOW_THE_PAGE: &str = "--force-renderer-accessibility";

/// Its command, on its own: not a child whose end is this program's.
fn start(app: &Entry) -> Result<()> {
    let (program, words) = app.exec.split_first().context("an empty command")?;
    let mut command = Command::new(program);
    command.args(words);
    if CHROMIUM.contains(&program_name(app.program()).as_str()) {
        command.arg(SHOW_THE_PAGE);
    }
    command
        // Firefox and the older toolkits ask the environment, not the bus.
        .env("GNOME_ACCESSIBILITY", "1")
        .env("QT_LINUX_ACCESSIBILITY_ALWAYS_ON", "1")
        .current_dir(home().is_dir().then(home).unwrap_or_else(|| "/".into()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Ctrl+C in the terminal that runs myDive stops myDive alone.
        .process_group(0);
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => bail!("cannot start {}: {e}", app.name),
    };
    // Its end is waited for, or it stays listed as a dead process.
    std::thread::spawn(move || child.wait());
    Ok(())
}
