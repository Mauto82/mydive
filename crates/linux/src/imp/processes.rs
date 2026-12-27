//! Processes, read from /proc: the program of one, and who runs myDive.

use std::fs;
use std::sync::OnceLock;

use crate::desktop_entry::{is_interpreter, program_name};

/// The system's own programs above every other: the session, the desktop, the file manager that
/// started something. They are where the user works, not apps that run myDive.
const SYSTEM: [&str; 46] = [
    "systemd",
    "init",
    "tini",
    "docker-init",
    "dumb-init",
    "login",
    "sshd",
    "sshd-session",
    "su",
    "sudo",
    "dbus-daemon",
    "dbus-broker",
    "gdm-x-session",
    "gdm-session-worker",
    "gdm3",
    "lightdm",
    "sddm",
    "sddm-helper",
    "xinit",
    "startx",
    "xorg",
    "xvfb",
    "gnome-session-binary",
    "gnome-shell",
    "mutter",
    "startplasma-x11",
    "plasmashell",
    "ksmserver",
    "kwin_x11",
    "xfce4-session",
    "xfwm4",
    "xfce4-panel",
    "xfdesktop",
    "mate-session",
    "mate-panel",
    "marco",
    "cinnamon",
    "cinnamon-session-binary",
    "lxsession",
    "lxpanel",
    "openbox",
    "i3",
    "thunar",
    "nautilus",
    "nemo",
    "dolphin",
];

/// The desktops' panels and shells, whose run dialogs are windows of theirs.
const PANELS: [&str; 10] = [
    "gnome-shell",
    "gnome-panel",
    "cinnamon",
    "mate-panel",
    "xfce4-panel",
    "lxpanel",
    "lxqt-panel",
    "plasmashell",
    "budgie-panel",
    "tint2",
];

/// Whether an app, by the name it goes by, is one of those.
pub fn is_panel(app: &str) -> bool {
    let name = program_name(app);
    PANELS.contains(&name.trim_end_matches(".desktop"))
}

pub fn exe_of(pid: u32) -> Option<String> {
    if let Ok(path) = fs::read_link(format!("/proc/{pid}/exe")) {
        let path = path.to_string_lossy();
        // An app updated while it runs.
        return Some(path.trim_end_matches(" (deleted)").to_string());
    }
    // Another user's process: its name is all it shows.
    let name = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// What a script host runs: `python3 /usr/bin/terminator` is /usr/bin/terminator.
pub fn script_of(pid: u32) -> Option<String> {
    let line = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let words: Vec<String> = line
        .split(|b| *b == 0)
        .map(|w| String::from_utf8_lossy(w).into_owned())
        .collect();
    let script = words.iter().skip(1).find(|w| !w.starts_with('-'))?;
    // `python3 -c "..."`: the text is no name.
    let inline = words.iter().take(8).any(|w| w == "-c" || w == "-e");
    (!inline && !script.is_empty() && !script.contains(char::is_whitespace)).then(|| script.clone())
}

fn parent_of(pid: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name comes second, in brackets, and can hold spaces and brackets itself.
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(1)?.parse().ok()
}

/// Each process from `pid` up, nearest first, and its program.
fn chain(pid: u32) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let mut pid = pid;
    while pid > 0 && out.len() < 64 {
        let Some(exe) = exe_of(pid) else {
            break;
        };
        out.push((pid, exe));
        let Some(parent) = parent_of(pid) else {
            break;
        };
        pid = parent;
    }
    out
}

/// The processes myDive runs inside, itself first, without the system's.
pub fn own_chain() -> Vec<(u32, String)> {
    let mut out = chain(std::process::id());
    out.retain(|(_, exe)| !SYSTEM.contains(&program_name(exe).as_str()));
    out
}

/// Whether a process is one of those, which do not change during a run.
pub fn is_own(pid: u32) -> bool {
    static OWN: OnceLock<Vec<u32>> = OnceLock::new();
    let own = OWN.get_or_init(|| own_chain().into_iter().map(|(p, _)| p).collect());
    own.contains(&pid)
}

/// The program a window goes by when no `.desktop` file is its own: for a script host, the script.
pub fn named_program(pid: u32) -> Option<String> {
    let exe = exe_of(pid)?;
    if !is_interpreter(&exe) {
        return Some(exe);
    }
    Some(script_of(pid).unwrap_or(exe))
}

/// Whether a program is installed, by the folders of PATH.
pub fn in_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_knows_its_program_and_its_parents() {
        let me = std::process::id();
        let exe = std::env::current_exe().unwrap();
        assert_eq!(exe_of(me).as_deref(), exe.to_str());
        assert!(parent_of(me).is_some());
        assert_eq!(chain(me)[0].0, me);
        assert_eq!(exe_of(u32::MAX), None);
        assert!(in_path("sh") && !in_path("no-such-program"));
    }
}
