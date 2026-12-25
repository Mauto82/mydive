//! myDive's MCP server inside the app, so the screen and the input go through myDive.app's own
//! permissions instead of the terminal's or the Claude app's.
//!
//! Claude starts `mydive-app mcp` (relay.rs): a relay that connects to this socket and
//! copies bytes both ways. Here each connection gets its own MCP server on the same executor and
//! safety rules, with the HUD asking the questions. Because the app's permissions are lent out,
//! the first connection from each program asks the user, naming the app behind it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mydive_core::executor::{ConfirmMode, Confirmer, ExecutorOptions, TakeoverMode};
use mydive_core::{Notice, Platform};
use mydive_mcp::{Config, MydiveServer};
use tauri::{AppHandle, Manager};

use mydive_store::{Keychain, Settings, allowed_clients, save_allowed_clients};

use crate::questions::HudConfirmer;
use crate::system::{
    APP_EXE, Desktop, Pid, allowed_as, ancestors, apps_in, exe_of, same_program, shown_in,
};
use crate::wire::{self, Stream};
use crate::{AppState, notices};

/// The socket's path, the same for the app and the relay.
pub fn path() -> Option<PathBuf> {
    crate::system::socket_path()
}

/// Who is behind a connection, from its process chain.
#[derive(Debug, Clone, PartialEq)]
pub struct Client {
    /// What the user allows: the nearest .app (Terminal, Claude), or the topmost executable
    /// when no app is behind it (a launch agent, tart's guest agent).
    pub key: String,
    /// For the question: "Terminal", "Claude".
    pub name: String,
    /// The apps in the chain: out of the screenshots and out of reach, like the hosts of a server
    /// they start themselves.
    pub hosts: Vec<String>,
}

impl Client {
    /// `chain`: executables from the relay up to launchd, nearest first. The relay itself (this
    /// app's binary) is not the client. `shown`: the programs whose windows it is shown in, when
    /// the chain does not tell (Windows): the nearest is the app behind it.
    pub fn from_chain(chain: &[String], shown: &[String], me: &str) -> Option<Self> {
        // Any myDive relay, this copy of the app or another: what started it is the client. A
        // program that only names itself like one gains nothing, it is judged by its parent.
        let relay = |c: &String| same_program(c, me) || same_end(c, APP_EXE);
        let chain: Vec<String> = chain.iter().filter(|c| !relay(c)).cloned().collect();
        let shown = shown.iter().filter(|c| !relay(c)).cloned();
        let hosts: Vec<String> = apps_in(&shown.chain(chain.iter().cloned()).collect::<Vec<_>>())
            .into_iter()
            .filter(|a| !a.ends_with("/myDive.app"))
            .collect();
        // On Windows what is left with no app is the system: a yes to Explorer would be a yes to
        // all it starts.
        let last = chain.last().filter(|_| !cfg!(windows));
        let key = hosts.first().or(last).map(|k| allowed_as(k))?;
        let name = name_of(&key);
        Some(Client { key, name, hosts })
    }

    fn question(&self) -> Notice {
        notices::CLIENT_ASKS.with(&[("name", &self.name), ("path", &self.key)])
    }
}

/// Whether a path ends so, as same_program compares them.
fn same_end(path: &str, end: &str) -> bool {
    path.len()
        .checked_sub(end.len())
        .and_then(|at| path.get(at..))
        .is_some_and(|p| same_program(p, end))
}

/// "Terminal", from the path of Terminal.app; "claude", from that of claude.exe.
fn name_of(path: &str) -> String {
    let file = Path::new(path)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let ends = if cfg!(windows) {
        [".exe", ".EXE"]
    } else {
        [".app", ".app"]
    };
    let name = ends.iter().find_map(|e| file.strip_suffix(e));
    name.unwrap_or(&file).to_string()
}

/// After a no (or no answer), how long new programs are refused without a question.
const QUIET: Duration = Duration::from_secs(600);

/// What the app keeps about the socket's clients.
#[derive(Default)]
pub struct Clients {
    /// Said no to since the app started: refused without asking again.
    denied: Mutex<HashSet<String>>,
    /// Until when every program not on the list is refused without a question, after a no: a
    /// program cannot keep raising the question under new names until a habitual click lands.
    quiet_until: Mutex<Option<Instant>>,
    /// One connection question at a time; other new clients are refused meanwhile.
    asking: AtomicBool,
    /// The servers of the open connections and whose they are, for the kill switch.
    live: Mutex<Vec<(u64, String, MydiveServer)>>,
    /// Stopped with the kill switch since the app started: a new connection of theirs starts
    /// paused, so reconnecting does not skip the question the kill switch raises.
    killed: Mutex<HashSet<String>>,
    next: AtomicU64,
    /// One turn for every client and for the app's own run: two never act at once.
    turn: Arc<Mutex<()>>,
}

impl Clients {
    /// The kill switch: every connected client's running action stops and the next one asks.
    pub fn interrupt(&self) {
        let live = self.live.lock().unwrap();
        let mut killed = self.killed.lock().unwrap();
        for (_, key, s) in live.iter() {
            s.interrupt();
            killed.insert(key.clone());
        }
    }

    /// Held by the app's own run for as long as it lasts.
    pub fn turn(&self) -> Arc<Mutex<()>> {
        self.turn.clone()
    }
}

/// Listens until the app quits. Another myDive already listening keeps the socket.
pub fn listen(app: AppHandle) {
    let Some(path) = path() else { return };
    tauri::async_runtime::spawn(async move {
        loop {
            listen_at(&app, &path).await;
            let Some(wait) = wire::AGAIN else { return };
            tokio::time::sleep(wait).await;
        }
    });
}

/// Until it cannot any more.
async fn listen_at(app: &AppHandle, path: &Path) {
    // Another copy of this app keeps the socket; anything else squatting on it is replaced
    // (relays check who answers anyway, see relay.rs reach_app).
    if let Ok(s) = wire::connect(path).await
        && is_me(&s)
    {
        eprintln!("myDive: another myDive serves {}", path.display());
        return;
    }
    let mut listener = match wire::bind(path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("myDive: cannot listen on {}: {e}", path.display());
            return;
        }
    };
    while let Ok(stream) = wire::accept(&mut listener).await {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = serve(app, stream).await {
                eprintln!("myDive mcp client: {e:#}");
            }
        });
    }
}

/// This process's executable, as the kernel names it (exe_of), so it compares with peers.
pub fn me() -> String {
    exe_of(std::process::id() as Pid).unwrap_or_default()
}

/// Whether the process at the other end of a connection runs this same program, from the kernel.
pub fn is_me(s: &Stream) -> bool {
    let exe = wire::peer(s).and_then(exe_of);
    exe.is_some_and(|e| same_program(&e, &me()))
}

/// How an MCP server works for Claude: the user's screen settings, the CLI's safety defaults.
pub fn config(settings: &Settings) -> Config {
    Config {
        max_edge: settings.max_edge,
        image_format: settings.image_format,
        displays: settings.displays,
        screenshot_after: true,
        executor: ExecutorOptions {
            confirm: ConfirmMode::Risky,
            takeover: TakeoverMode::Batch,
            ..ExecutorOptions::default()
        },
        run: Default::default(),
        delegate: None,
    }
}

async fn serve(app: AppHandle, stream: Stream) -> anyhow::Result<()> {
    let pid = wire::peer(&stream).ok_or_else(|| anyhow::anyhow!("no peer pid"))?;
    let me = me();
    let find = move || Client::from_chain(&ancestors(pid), &shown_in(pid), &me);
    let client = tokio::task::spawn_blocking(find)
        .await?
        .ok_or_else(|| anyhow::anyhow!("no process behind the connection"))?;
    let app2 = app.clone();
    let c2 = client.clone();
    if !tokio::task::spawn_blocking(move || allowed(&app2, &c2)).await? {
        anyhow::bail!("{} was not allowed", client.key);
    }

    let state = app.state::<AppState>();
    let settings = state.settings()?;
    let platform: Arc<dyn Platform> = Arc::new(
        Desktop::new()
            .hiding(&settings.hidden_apps)
            .with_hosts(&client.hosts),
    );
    let confirmer: Arc<dyn Confirmer> = Arc::new(HudConfirmer::new(&app));
    let clients = &state.clients;
    let server = MydiveServer::new(platform, confirmer, config(&settings))?
        .sharing_turn(clients.turn.clone());
    let id = clients.next.fetch_add(1, Ordering::Relaxed);
    {
        // Under the same lock as interrupt: a kill switch press is either seen here or reaches
        // this server through the live list.
        let mut live = clients.live.lock().unwrap();
        if clients.killed.lock().unwrap().contains(&client.key) {
            server.interrupt();
        }
        live.push((id, client.key.clone(), server.clone()));
    }
    let (read, write) = wire::split(stream);
    let out = server.serve_io(read, write).await;
    clients.live.lock().unwrap().retain(|(i, _, _)| *i != id);
    out
}

/// Allowed before, or allowed now by the user in the HUD. A no is kept for that program until
/// the app restarts, and quiets every new program for a while.
fn allowed(app: &AppHandle, client: &Client) -> bool {
    let state = app.state::<AppState>();
    let clients = &state.clients;
    if allowed_clients(&Keychain).contains(&client.key) {
        return true;
    }
    if clients.denied.lock().unwrap().contains(&client.key) {
        return false;
    }
    if clients
        .quiet_until
        .lock()
        .unwrap()
        .is_some_and(|t| Instant::now() < t)
    {
        return false;
    }
    if clients.asking.swap(true, Ordering::SeqCst) {
        return false;
    }
    // Only when no other question is up: a bubble that changes under the cursor could take a
    // click meant for another question.
    let answer = HudConfirmer::new(app).ask_if_free(client.question());
    clients.asking.store(false, Ordering::SeqCst);
    match answer {
        None => false,
        Some(true) => {
            let mut list = allowed_clients(&Keychain);
            if !list.contains(&client.key) {
                list.push(client.key.clone());
            }
            if let Err(e) = save_allowed_clients(&Keychain, &list) {
                eprintln!("myDive: cannot keep the allowed programs: {e:#}");
            }
            true
        }
        Some(false) => {
            clients.denied.lock().unwrap().insert(client.key.clone());
            *clients.quiet_until.lock().unwrap() = Some(Instant::now() + QUIET);
            false
        }
    }
}

/// For the settings: the allowed programs, by name and path.
pub fn names(list: &[String]) -> Vec<(String, String)> {
    list.iter().map(|k| (name_of(k), k.clone())).collect()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    const ME: &str = "/Applications/myDive.app/Contents/MacOS/mydive-app";

    fn chain(c: &[&str]) -> Vec<String> {
        c.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn claude_code_in_a_terminal_is_the_terminal() {
        let c = Client::from_chain(
            &chain(&[
                ME,
                "/Users/me/.local/bin/claude",
                "-zsh",
                "login",
                "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal",
            ]),
            &[],
            ME,
        )
        .unwrap();
        assert_eq!(c.key, "/System/Applications/Utilities/Terminal.app");
        assert_eq!(c.name, "Terminal");
        assert_eq!(c.hosts, vec![c.key.clone()]);
    }

    #[test]
    fn the_claude_app_through_its_helper_is_claude() {
        let c = Client::from_chain(
            &chain(&[
                ME,
                "/Applications/Claude.app/Contents/Frameworks/Claude Helper.app/Contents/MacOS/Claude Helper",
                "/Applications/Claude.app/Contents/MacOS/Claude",
            ]),
            &[],
            ME,
        )
        .unwrap();
        assert_eq!(c.key, "/Applications/Claude.app");
        assert_eq!(c.name, "Claude");
    }

    #[test]
    fn no_app_behind_it_names_the_topmost_program() {
        let c = Client::from_chain(
            &chain(&[ME, "/bin/sh", "/usr/local/bin/tart-guest-agent"]),
            &[],
            ME,
        )
        .unwrap();
        assert_eq!(c.key, "/usr/local/bin/tart-guest-agent");
        assert_eq!(c.name, "tart-guest-agent");
        assert!(c.hosts.is_empty());
    }

    #[test]
    fn a_relay_from_another_copy_of_mydive_is_not_the_client() {
        let c = Client::from_chain(
            &chain(&[
                "/tmp/new/myDive.app/Contents/MacOS/mydive-app",
                "/bin/sh",
                "/usr/local/bin/tart-guest-agent",
            ]),
            &[],
            ME,
        )
        .unwrap();
        assert_eq!(c.key, "/usr/local/bin/tart-guest-agent");
        assert!(c.hosts.is_empty());
    }

    #[test]
    fn mydive_itself_is_never_the_client() {
        // A relay started by another myDive window or by the app itself: nothing else behind.
        assert_eq!(Client::from_chain(&chain(&[ME]), &[], ME), None);
        let c = Client::from_chain(
            &chain(&[
                ME,
                "/Applications/myDive.app/Contents/MacOS/mydive-app",
                "/bin/zsh",
            ]),
            &[],
            ME,
        )
        .unwrap();
        assert_eq!(c.key, "/bin/zsh");
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    const ME: &str = r"C:\Users\me\AppData\Local\myDive\mydive-app.exe";
    const SHELL: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
    const CODE: &str = r"C:\Users\me\.local\bin\claude.exe";
    const EXPLORER: &str = r"C:\Windows\explorer.exe";

    fn client(chain: &[&str], shown: &[&str]) -> Option<Client> {
        let owned = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Client::from_chain(&owned(chain), &owned(shown), ME)
    }

    #[test]
    fn claude_code_in_a_terminal_is_the_terminal() {
        let terminal = r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.24.1.0_x64__8wekyb3d8bbwe\WindowsTerminal.exe";
        // Its child, and handed the console of a shell that Explorer started.
        for chain in [
            &[ME, CODE, SHELL, terminal, EXPLORER][..],
            &[ME, CODE, SHELL, EXPLORER],
        ] {
            let c = client(chain, &[terminal]).unwrap();
            assert_eq!(
                c.key,
                r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_8wekyb3d8bbwe\WindowsTerminal.exe"
            );
            assert_eq!(c.name, "WindowsTerminal");
            // Out of the pictures by the path it has now.
            assert_eq!(c.hosts, [terminal, CODE, SHELL]);
        }
    }

    #[test]
    fn a_shell_in_a_console_of_its_own_is_the_shell() {
        let console = r"C:\Windows\System32\conhost.exe";
        let c = client(&[ME, CODE, SHELL, EXPLORER], &[SHELL, console]).unwrap();
        assert_eq!((c.key.as_str(), c.name.as_str()), (SHELL, "powershell"));
        assert_eq!(c.hosts, [SHELL, console, CODE]);
    }

    #[test]
    fn the_claude_app_is_claude_also_with_its_window_closed() {
        let app = r"C:\Program Files\WindowsApps\Claude_1.2.3.0_x64__pzs8sxrjxfjjc\app\claude.exe";
        for shown in [&[app][..], &[]] {
            let c = client(&[ME, app, app, EXPLORER], shown).unwrap();
            assert_eq!(c.name, "claude");
            assert_eq!(c.hosts, [app]);
            assert!(!c.key.contains("1.2.3"), "{}", c.key);
        }
    }

    #[test]
    fn mydive_is_never_the_client() {
        assert_eq!(client(&[ME, EXPLORER], &[]), None, "nobody is behind it");
        assert_eq!(client(&[ME], &[ME]), None);
        let other = r"D:\test\MyDive-App.exe";
        assert_eq!(client(&[other, ME, SHELL], &[]).unwrap().key, SHELL);
    }
}
