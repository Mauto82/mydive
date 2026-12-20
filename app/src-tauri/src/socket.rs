//! myDive's MCP server inside the app, so the screen and the input go through myDive.app's own
//! permissions instead of the terminal's or the Claude app's.
//!
//! Claude starts `mydive-app mcp` (lib.rs serve_mcp): a relay that connects to this socket and
//! copies bytes both ways. Here each connection gets its own MCP server on the same executor and
//! safety rules, with the HUD asking the questions. Because the app's permissions are lent out,
//! the first connection from each program asks the user, naming the app behind it.

use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mydive_core::Platform;
use mydive_core::executor::{ConfirmMode, Confirmer, ExecutorOptions, TakeoverMode};
use mydive_macos::{MacPlatform, ancestors, apps_in, exe_of};
use mydive_mcp::{Config, MydiveServer};
use tauri::{AppHandle, Manager};
use tokio::net::{UnixListener, UnixStream};

use mydive_store::{Keychain, allowed_clients, save_allowed_clients};

use crate::{AppState, HudConfirmer};

/// The socket's path, the same for the app and the relay: next to the settings database.
pub fn path() -> Option<PathBuf> {
    mydive_store::app_db_path().map(|db| db.with_file_name("mcp.sock"))
}

/// The relay's executable inside any myDive bundle.
const RELAY: &str = "/myDive.app/Contents/MacOS/mydive-app";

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
    /// app's binary) is not the client.
    pub fn from_chain(chain: &[String], me: &str) -> Option<Self> {
        // Any myDive relay, this copy of the app or another: what started it is the client. A
        // program that only names itself like one gains nothing, it is judged by its parent.
        let relay = |c: &String| c == me || c.ends_with(RELAY);
        let chain: Vec<String> = chain.iter().filter(|c| !relay(c)).cloned().collect();
        let hosts: Vec<String> = apps_in(&chain)
            .into_iter()
            .filter(|a| !a.ends_with("/myDive.app"))
            .collect();
        let key = hosts.first().cloned().or_else(|| chain.last().cloned())?;
        let file = key.trim_end_matches('/').rsplit('/').next().unwrap_or(&key);
        let name = file.strip_suffix(".app").unwrap_or(file).to_string();
        Some(Client { key, name, hosts })
    }

    /// Names the program with its path: a copy elsewhere, or a program merely called Claude,
    /// shows where it lives.
    fn question(&self) -> String {
        format!(
            "{} ({}) wants to use this Mac through myDive: see the screen and use the mouse and keyboard, with myDive's safety rules. Everything started from {} counts as {}.\n\nAllow it from now on?",
            self.name, self.key, self.name, self.name
        )
    }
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
        // Another copy of this app keeps the socket; anything else squatting on it is replaced
        // (relays check who answers anyway, see lib.rs reach_app).
        if let Ok(s) = UnixStream::connect(&path).await
            && peer_exe(&s).is_some_and(|e| e == me())
        {
            eprintln!("myDive: another myDive serves {}", path.display());
            return;
        }
        let _ = std::fs::remove_file(&path);
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("myDive: cannot listen on {}: {e}", path.display());
                return;
            }
        };
        // Only this user: other accounts on the Mac cannot even connect.
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        while let Ok((stream, _)) = listener.accept().await {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = serve(app, stream).await {
                    eprintln!("myDive mcp client: {e:#}");
                }
            });
        }
    });
}

/// This process's executable, as the kernel names it (exe_of), so it compares with peers.
pub fn me() -> String {
    exe_of(std::process::id() as i32).unwrap_or_default()
}

/// The executable of the process at the other end of a connection, from the kernel.
pub fn peer_exe(s: &UnixStream) -> Option<String> {
    exe_of(s.peer_cred().ok()?.pid()?)
}

async fn serve(app: AppHandle, stream: UnixStream) -> anyhow::Result<()> {
    let pid = stream
        .peer_cred()?
        .pid()
        .ok_or_else(|| anyhow::anyhow!("no peer pid"))?;
    let me = me();
    let client = tokio::task::spawn_blocking(move || Client::from_chain(&ancestors(pid), &me))
        .await?
        .ok_or_else(|| anyhow::anyhow!("no process behind the connection"))?;
    let app2 = app.clone();
    let c2 = client.clone();
    if !tokio::task::spawn_blocking(move || allowed(&app2, &c2)).await? {
        anyhow::bail!("{} was not allowed", client.key);
    }

    let state = app.state::<AppState>();
    let settings = state.store.lock().unwrap().settings()?;
    let platform: Arc<dyn Platform> = Arc::new(
        MacPlatform::new()
            .hiding(&settings.hidden_apps)
            .with_hosts(&client.hosts),
    );
    let confirmer: Arc<dyn Confirmer> = Arc::new(HudConfirmer::new(&app));
    let cfg = Config {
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
    };
    let clients = &state.clients;
    let server = MydiveServer::new(platform, confirmer, cfg)?.sharing_turn(clients.turn.clone());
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
    let (read, write) = stream.into_split();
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
    let answer = HudConfirmer::new(app).ask_if_free(&client.question());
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
    list.iter()
        .map(|k| {
            let file = Path::new(k)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_else(|| k.clone());
            let name = file.strip_suffix(".app").unwrap_or(&file).to_string();
            (name, k.clone())
        })
        .collect()
}

#[cfg(test)]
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
            ME,
        )
        .unwrap();
        assert_eq!(c.key, "/usr/local/bin/tart-guest-agent");
        assert!(c.hosts.is_empty());
    }

    #[test]
    fn mydive_itself_is_never_the_client() {
        // A relay started by another myDive window or by the app itself: nothing else behind.
        assert_eq!(Client::from_chain(&chain(&[ME]), ME), None);
        let c = Client::from_chain(
            &chain(&[
                ME,
                "/Applications/myDive.app/Contents/MacOS/mydive-app",
                "/bin/zsh",
            ]),
            ME,
        )
        .unwrap();
        assert_eq!(c.key, "/bin/zsh");
    }
}
