//! Processes, asked to the kernel: the program of one, and who runs myDive.

use std::collections::HashMap;
use std::sync::Mutex;

use mydive_core::platform::bundle_name;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND};
use windows::Win32::System::Console::{
    AttachConsole, FreeConsole, GetConsoleWindow, SetConsoleCtrlHandler,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOTOWNER, GetAncestor};
use windows::core::PWSTR;

use super::window_list::{self, app_of};

/// The system's own processes above every program: the desktop, not an app that runs myDive.
const SYSTEM: [&str; 11] = [
    "explorer.exe",
    "services.exe",
    "svchost.exe",
    "wininit.exe",
    "winlogon.exe",
    "userinit.exe",
    "sihost.exe",
    "smss.exe",
    "csrss.exe",
    "taskhostw.exe",
    "system",
];

struct Process(HANDLE);

impl Process {
    fn open(pid: u32) -> Option<Self> {
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .ok()
            .map(Self)
    }

    fn path(&self) -> Option<String> {
        let mut buf = vec![0u16; 32768];
        let mut n = buf.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
        }
        .ok()?;
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }

    fn started(&self) -> Option<u64> {
        let (mut start, mut a, mut b, mut c) = Default::default();
        unsafe { GetProcessTimes(self.0, &mut start, &mut a, &mut b, &mut c) }.ok()?;
        let FILETIME {
            dwLowDateTime: low,
            dwHighDateTime: high,
        } = start;
        Some((high as u64) << 32 | low as u64)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub fn exe_of(pid: u32) -> Option<String> {
    Process::open(pid)?.path()
}

/// Every process and its parent.
fn table() -> HashMap<u32, u32> {
    let mut out = HashMap::new();
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return out;
    };
    let mut e = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snap, &mut e) }.is_ok();
    while more {
        out.insert(e.th32ProcessID, e.th32ParentProcessID);
        more = unsafe { Process32NextW(snap, &mut e) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snap) };
    out
}

/// The programs from `pid` up, nearest first.
pub fn ancestors(pid: u32) -> Vec<String> {
    chain(pid).into_iter().map(|(_, exe)| exe).collect()
}

/// Each process from `pid` up, nearest first, and its program. A parent's number can be reused
/// once it has ended: a "parent" younger than its child is somebody else.
fn chain(pid: u32) -> Vec<(u32, String)> {
    let table = table();
    let mut chain = Vec::new();
    let mut pid = pid;
    let mut child_started = u64::MAX;
    while let Some(parent) = table.get(&pid).filter(|_| chain.len() < 64) {
        // One of the system's, which says nothing of itself, is above every program.
        let read = |p: Process| Some((p.started()?, p.path()?));
        let Some((started, path)) = Process::open(pid).and_then(read) else {
            break;
        };
        if started > child_started {
            break;
        }
        chain.push((pid, path));
        child_started = started;
        pid = *parent;
    }
    chain
}

/// The programs myDive runs inside, itself first: its parents, and the window its console is
/// shown in, which is no parent when Windows hands a console to Windows Terminal.
pub fn own_hosts() -> Vec<String> {
    let mut hosts = ancestors(std::process::id());
    let console = unsafe { GetConsoleWindow() };
    if !console.is_invalid() {
        let owner = unsafe { GetAncestor(console, GA_ROOTOWNER) };
        for h in [console, owner] {
            if !h.is_invalid() {
                hosts.extend(app_of(h));
            }
        }
    }
    apps_in(&hosts)
}

/// What `ask` says of the window of a process's console. This process enters that console for a
/// moment, as Windows wants to tell it: none when it is in one already (a command, a debug build).
fn in_console_of<T>(pid: u32, ask: impl FnOnce(HWND) -> Option<T>) -> Option<T> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // A Ctrl+C typed there meanwhile would end this process too.
    let deaf = |on: bool| {
        let _ = unsafe { SetConsoleCtrlHandler(None, on) };
    };
    deaf(true);
    let said = unsafe { AttachConsole(pid) }.ok().and_then(|()| {
        let said = ask(unsafe { GetConsoleWindow() });
        let _ = unsafe { FreeConsole() };
        said
    });
    deaf(false);
    said
}

/// The programs whose windows a process is shown in, nearest first: that of the first process from
/// it up that has a window (an app, a shell in a console of its own), and what draws that window
/// when it is another: a console, or the terminal Windows handed the console to.
pub fn shown_in(pid: u32) -> Vec<String> {
    for (pid, exe) in chain(pid) {
        if apps_in(std::slice::from_ref(&exe)).is_empty() {
            return Vec::new();
        }
        let mut screens = window_list::screens_of(pid);
        if screens.is_empty() {
            screens.extend(in_console_of(pid, window_list::terminal_of));
        }
        if screens.is_empty() {
            continue;
        }
        // A shell in a terminal that is not its parent: the terminal is the app.
        let mut out = match screens.iter().any(|s| s.terminal) {
            true => Vec::new(),
            false => vec![exe],
        };
        out.extend(screens.into_iter().filter_map(|s| app_of(s.window)));
        return apps_in(&out);
    }
    Vec::new()
}

/// The programs of a chain without the system's own, each once, nearest first.
pub fn apps_in(chain: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    chain
        .iter()
        .filter(|h| !SYSTEM.contains(&bundle_name(h).as_str()))
        .filter(|h| seen.insert(h.to_lowercase()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chain_starts_here_and_leaves_the_system_out() {
        let me = std::env::current_exe().unwrap();
        let hosts = own_hosts();
        assert_eq!(
            hosts.first().map(|h| bundle_name(h)),
            Some(bundle_name(&me.to_string_lossy()))
        );
        assert!(hosts.len() > 1, "cargo runs the tests: {hosts:?}");
        assert!(!hosts.iter().any(|h| bundle_name(h) == "explorer.exe"));
    }

    #[test]
    #[ignore = "opens a console"]
    fn a_shell_in_a_console_is_shown_in_it() {
        use std::os::windows::process::CommandExt;
        const NEW_CONSOLE: u32 = 0x10;
        let mut shell = std::process::Command::new("cmd.exe")
            .args(["/c", "ping -n 30 127.0.0.1"])
            .creation_flags(NEW_CONSOLE)
            .spawn()
            .unwrap();
        // The app has no console, and only then can it ask for another's.
        let _ = unsafe { FreeConsole() };
        let mut names = Vec::new();
        // A console of its own, or the terminal the user chose for them.
        let right = |n: &[String]| n == ["cmd.exe", "conhost.exe"] || n == ["windowsterminal.exe"];
        for half in 1..=40 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let shown = shown_in(shell.id());
            let now: Vec<_> = shown.iter().map(|s| bundle_name(s)).collect();
            if now != names {
                println!("after {} ms: {shown:?}", half * 500);
                names = now;
            }
            if right(&names) {
                break;
            }
        }
        if !right(&names) {
            println!("the shell is {}, in {:?}", shell.id(), chain(shell.id()));
            window_list::print_all();
        }
        let _ = shell.kill();
        let _ = shell.wait();
        assert!(right(&names), "{names:?}");
    }
}
