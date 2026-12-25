//! Who can use the Mac through myDive: a model myDive calls (Ollama here), or Claude through
//! myDive's MCP server (Claude Code, the Claude app). The settings window shows what is
//! installed, picks one the first time, and registers myDive in Claude with one click.
//!
//! myDive registers itself as this very app binary with the argument `mcp` (see `serve_mcp`):
//! nothing else to install. Claude Code is changed only through its own CLI; the Claude app's
//! config file is edited in place, keeping everything else in it.

use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Map, Value};

use tauri::State;

use crate::{AppState, CmdResult, err, notices};

/// The name myDive's server has in Claude's MCP lists.
const SERVER: &str = "mydive";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Drivers {
    pub ollama: Ollama,
    pub claude_code: Claude,
    pub claude_app: Claude,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Ollama {
    pub installed: bool,
    /// Something answers at the address set in the settings.
    pub running: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Claude {
    pub installed: bool,
    pub link: Link,
    /// The command registered under "mydive" when it is not this app, to show the user.
    pub other: Option<String>,
    /// Claude Code only: folders whose own "mydive" runs something else. Claude Code takes a
    /// folder's entry over the one for every project, so there Claude drives another myDive.
    pub folders: Vec<Folder>,
    /// Claude uses this app everywhere: linked, and no folder runs another myDive.
    pub connected: bool,
}

impl Claude {
    fn new(installed: bool, (link, other): (Link, Option<String>), folders: Vec<Folder>) -> Self {
        let connected = link == Link::ThisApp && folders.is_empty();
        Claude {
            installed,
            link,
            other,
            folders,
            connected,
        }
    }
}

/// A folder where Claude Code has a "mydive" of its own that is not this app.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Folder {
    pub path: String,
    /// The command it runs.
    pub command: String,
    /// It is in the folder's .mcp.json, a file shared with the project: myDive leaves it to
    /// the user. Otherwise it is the folder's local entry in ~/.claude.json, which Use this app
    /// removes.
    pub shared: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// No "mydive" server registered.
    None,
    /// "mydive" runs this app.
    ThisApp,
    /// "mydive" runs something else: another build, the CLI, a VM.
    Other,
}

pub fn home() -> PathBuf {
    crate::system::home().unwrap_or_default()
}

pub fn detect(ollama_host: &str, me: &Path) -> Drivers {
    let home = home();
    Drivers {
        ollama: Ollama {
            installed: ollama_installed(&home),
            running: answers(ollama_host),
        },
        claude_code: claude_code_in(&home, me),
        claude_app: Claude::new(
            claude_app_installed(&home),
            link_in(&claude_app_config(&home), me),
            Vec::new(),
        ),
    }
}

fn claude_code_in(home: &Path, me: &Path) -> Claude {
    let config = claude_code_config(home);
    Claude::new(
        claude_code_bin(home).is_some(),
        link_in(&config, me),
        folders_in(&config, me, home),
    )
}

fn is_file(p: &Path) -> bool {
    p.is_file()
}

fn ollama_installed(home: &Path) -> bool {
    places::ollama(home).iter().any(|p| p.exists()) || bin_on_path("ollama", home).is_some()
}

/// Where a command-line tool is: the usual install places (an app started from the Dock has a
/// short PATH), then PATH.
fn bin_on_path(name: &str, home: &Path) -> Option<PathBuf> {
    let mut dirs = places::tools(home);
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.iter().find_map(|d| tool_in(d, name))
}

fn tool_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let files = places::ENDINGS
        .iter()
        .map(|e| dir.join(format!("{name}{e}")));
    files.into_iter().find(|p| is_file(p))
}

pub fn claude_code_bin(home: &Path) -> Option<PathBuf> {
    tool_in(&home.join(".claude/local"), "claude").or_else(|| bin_on_path("claude", home))
}

fn claude_app_installed(home: &Path) -> bool {
    places::claude_app(home).iter().any(|p| p.exists())
}

/// Where programs are installed, and the Claude app keeps its configuration.
#[cfg(not(windows))]
mod places {
    use std::path::{Path, PathBuf};

    /// What a tool's file can end in.
    pub const ENDINGS: [&str; 1] = [""];

    pub fn ollama(home: &Path) -> Vec<PathBuf> {
        app("Ollama.app", home)
    }

    pub fn claude_app(home: &Path) -> Vec<PathBuf> {
        app("Claude.app", home)
    }

    fn app(name: &str, home: &Path) -> Vec<PathBuf> {
        vec![
            Path::new("/Applications").join(name),
            home.join("Applications").join(name),
        ]
    }

    pub fn tools(home: &Path) -> Vec<PathBuf> {
        vec![
            home.join(".local/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
            home.join(".npm-global/bin"),
        ]
    }

    pub fn claude_app_config(home: &Path) -> PathBuf {
        home.join("Library/Application Support/Claude/claude_desktop_config.json")
    }
}

/// Under the user's folder, where the installers of all three put them: no program is asked and
/// the registry is not read.
#[cfg(windows)]
mod places {
    use std::path::{Path, PathBuf};

    /// A tool installed with npm is a .cmd.
    pub const ENDINGS: [&str; 2] = [".exe", ".cmd"];

    /// The Claude app, installed as a package: Windows may give it a folder of its own in place of
    /// AppData.
    const PACKAGE: &str = "AppData/Local/Packages/Claude_pzs8sxrjxfjjc";

    pub fn ollama(home: &Path) -> Vec<PathBuf> {
        vec![home.join("AppData/Local/Programs/Ollama/ollama.exe")]
    }

    pub fn claude_app(home: &Path) -> Vec<PathBuf> {
        vec![
            home.join(PACKAGE),
            home.join("AppData/Local/AnthropicClaude"),
        ]
    }

    pub fn tools(home: &Path) -> Vec<PathBuf> {
        vec![
            home.join(".local/bin"),
            home.join("AppData/Roaming/npm"),
            home.join("AppData/Local/Microsoft/WinGet/Links"),
        ]
    }

    /// The one written last, when both are there: that is the one the app uses. A new one beside
    /// an old one would hide the servers in it.
    pub fn claude_app_config(home: &Path) -> PathBuf {
        let file = "Roaming/Claude/claude_desktop_config.json";
        let usual = home.join("AppData").join(file);
        let own = home.join(PACKAGE).join("LocalCache").join(file);
        let written = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).ok();
        if written(&own) > written(&usual) {
            own
        } else {
            usual
        }
    }
}

/// Claude Code keeps servers added with `--scope user` here.
fn claude_code_config(home: &Path) -> PathBuf {
    home.join(".claude.json")
}

fn claude_app_config(home: &Path) -> PathBuf {
    places::claude_app_config(home)
}

/// A TCP connection to the host and port of an http(s) address, within half a second.
fn answers(url: &str) -> bool {
    let rest = url
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    let hostport = rest.split('/').next().unwrap_or("");
    if hostport.is_empty() {
        return false;
    }
    let with_port = if hostport
        .rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
    {
        hostport.to_string()
    } else if url.trim().starts_with("https://") {
        format!("{hostport}:443")
    } else {
        format!("{hostport}:80")
    };
    let Ok(addrs) = with_port.to_socket_addrs() else {
        return false;
    };
    addrs
        .into_iter()
        .any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(500)).is_ok())
}

/// The "mydive" entry of a config's mcpServers, as a command line.
fn registered(config: &Path) -> Option<(String, Vec<String>)> {
    entry_command(&read_json(config, CONFIG_MAX)?)
}

/// Biggest ~/.claude.json or Claude app config read; a project's .mcp.json, PROJECT_FILE_MAX.
const CONFIG_MAX: u64 = 64 << 20;
const PROJECT_FILE_MAX: u64 = 1 << 20;

/// A JSON file, only if it is a regular file (a symlink to one counts) of at most `max` bytes:
/// a .mcp.json committed as a link to /dev/zero or a pipe never ends, and the settings window
/// would wait on it forever.
fn read_json(path: &Path, max: u64) -> Option<Value> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(max)
        .read_to_string(&mut text)
        .ok()?;
    serde_json::from_str(&text).ok()
}

/// A folder on another computer: asking about it can wait for a network that is not there.
#[cfg(windows)]
fn guarded(path: &Path, _: &Path) -> bool {
    let path = path.to_string_lossy();
    path.starts_with("//") || path.starts_with(r"\\")
}

/// Folders macOS guards (Desktop, Documents, Downloads, iCloud Drive) and other volumes:
/// touching them asks the user for access, or waits on a network share. Their local entries
/// are still listed from ~/.claude.json; their .mcp.json is not read.
#[cfg(not(windows))]
fn guarded(path: &Path, home: &Path) -> bool {
    path.starts_with("/Volumes")
        || [
            "Desktop",
            "Documents",
            "Downloads",
            "Library/Mobile Documents",
        ]
        .iter()
        .any(|d| path.starts_with(home.join(d)))
}

/// The "mydive" entry of an object with mcpServers, as a command line.
fn entry_command(json: &Value) -> Option<(String, Vec<String>)> {
    let entry = json.get("mcpServers")?.get(SERVER)?;
    let command = entry.get("command")?.as_str()?.to_string();
    let args = entry
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    Some((command, args))
}

fn link_in(config: &Path, me: &Path) -> (Link, Option<String>) {
    match registered(config) {
        None => (Link::None, None),
        Some(entry) => match other_than(entry, me) {
            None => (Link::ThisApp, None),
            Some(line) => (Link::Other, Some(line)),
        },
    }
}

/// None when the entry runs this app, else its command line.
fn other_than((command, args): (String, Vec<String>), me: &Path) -> Option<String> {
    (Path::new(&command) != me || args != ["mcp"]).then(|| {
        std::iter::once(command)
            .chain(args)
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// The folders Claude Code knows (the "projects" of ~/.claude.json) that have a "mydive" of
/// their own running something else: a local entry there, or one in the folder's .mcp.json that
/// the user enabled in Claude Code (an .mcp.json server runs only once approved). Folders that
/// no longer exist are left out: nothing runs there. Guarded folders (`guarded`) are not
/// touched: their local entries are listed as they are, their .mcp.json is not read.
fn folders_in(config: &Path, me: &Path, home: &Path) -> Vec<Folder> {
    let Some(json) = read_json(config, CONFIG_MAX) else {
        return Vec::new();
    };
    let Some(projects) = json.get("projects").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (path, project) in projects {
        let dir = Path::new(path);
        let guarded = guarded(dir, home);
        if !guarded && !dir.is_dir() {
            continue;
        }
        if let Some(command) = entry_command(project).and_then(|e| other_than(e, me)) {
            found.push(Folder {
                path: path.clone(),
                command,
                shared: false,
            });
        }
        let names = |key: &str| {
            project
                .get(key)
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(SERVER)))
        };
        let enabled = names("enabledMcpjsonServers") && !names("disabledMcpjsonServers");
        if guarded || !enabled {
            continue;
        }
        if let Some(command) = read_json(&dir.join(".mcp.json"), PROJECT_FILE_MAX)
            .and_then(|j| entry_command(&j))
            .and_then(|e| other_than(e, me))
        {
            found.push(Folder {
                path: path.clone(),
                command,
                shared: true,
            });
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// The local entries Use this app removes: those the user was shown (`shown`, the folder paths
/// on screen) that are still local and still run something else. Never a shared .mcp.json.
fn local_removals(found: &[Folder], shown: &[String]) -> Vec<String> {
    found
        .iter()
        .filter(|f| !f.shared && shown.contains(&f.path))
        .map(|f| f.path.clone())
        .collect()
}

/// How long one claude command may take before it is ended.
const CLAUDE_LIMIT: Duration = Duration::from_secs(30);

/// Runs a command with CLAUDE_LIMIT, ending it after that: claude is a node script that can
/// hang (a login prompt, a slow disk), and the settings would wait with it.
fn run_limited(cmd: &mut Command) -> anyhow::Result<std::process::Output> {
    use std::process::Stdio;
    // No console shows up for it.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(cmd, 0x0800_0000);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let started = std::time::Instant::now();
    while child.try_wait()?.is_none() {
        if started.elapsed() >= CLAUDE_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!(notices::CLAUDE_SLOW.with(&[("secs", &CLAUDE_LIMIT.as_secs())]));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(child.wait_with_output()?)
}

/// Registers this app as the "mydive" server of Claude Code, for every project (user scope),
/// replacing an earlier "mydive" there, and removes the folders' own entries the user was shown
/// (`shown`).
pub fn connect_claude_code(me: &Path, shown: &[String]) -> anyhow::Result<()> {
    let home = home();
    let claude = claude_code_bin(&home).ok_or_else(|| notices::CLAUDE_MISSING.plain())?;
    connect_claude_code_with(&claude, &claude_code_config(&home), &home, me, shown)
}

fn connect_claude_code_with(
    claude: &Path,
    config: &Path,
    home: &Path,
    me: &Path,
    shown: &[String],
) -> anyhow::Result<()> {
    // A claude installed with npm is a node script: node must be on the PATH it runs with.
    let mut path = vec![claude.parent().map(Path::to_path_buf).unwrap_or_default()];
    if !cfg!(windows) {
        path.push(PathBuf::from("/opt/homebrew/bin"));
        path.push(PathBuf::from("/usr/local/bin"));
    }
    if let Some(p) = std::env::var_os("PATH") {
        path.extend(std::env::split_paths(&p));
    }
    let path = std::env::join_paths(path)?;
    let claude_in = |dir: Option<&str>, args: &[&str]| {
        let mut cmd = Command::new(claude);
        cmd.args(args).env("PATH", &path);
        if let Some(dir) = dir {
            cmd.current_dir(dir);
        }
        run_limited(&mut cmd)
    };
    // A folder's own entry wins over the one for every project: take away those that run
    // something else, each from its folder (local scope is per folder). First, and without
    // stopping at a folder that fails: the entry for every project must be there at the end.
    // .mcp.json files are the project's, shared with others: left alone, and still listed.
    let mut failed = Vec::new();
    for folder in local_removals(&folders_in(config, me, home), shown) {
        let removed = claude_in(
            Some(&folder),
            &["mcp", "remove", "--scope", "local", SERVER],
        );
        match removed {
            Ok(out) if out.status.success() => {}
            Ok(out) => failed.push(format!(
                "{folder} ({})",
                String::from_utf8_lossy(&out.stderr).trim()
            )),
            Err(e) => failed.push(format!("{folder} ({e})")),
        }
    }
    if registered(config).is_some() {
        claude_in(None, &["mcp", "remove", "--scope", "user", SERVER])?;
    }
    let me = me.to_string_lossy();
    let out = claude_in(
        None,
        &["mcp", "add", "--scope", "user", SERVER, "--", &me, "mcp"],
    )?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!(notices::CLAUDE_ADD_FAILED.with(&[("detail", &said.trim())]));
    }
    if !failed.is_empty() {
        anyhow::bail!(notices::CLAUDE_FOLDERS.with(&[("folders", &failed.join(", "))]));
    }
    Ok(())
}

/// Adds this app as the "mydive" server in the Claude app's config, keeping the rest of the
/// file. The Claude app reads it when it starts.
pub fn connect_claude_app(me: &Path) -> anyhow::Result<()> {
    write_server(&claude_app_config(&home()), me)
}

fn write_server(config: &Path, me: &Path) -> anyhow::Result<()> {
    let mut json: Value = match std::fs::read_to_string(config) {
        Ok(text) if !text.trim().is_empty() => serde_json::from_str(&text).map_err(|e| {
            notices::CLAUDE_CONFIG_JSON.with(&[("path", &config.display()), ("detail", &e)])
        })?,
        _ => Value::Object(Map::new()),
    };
    let root = json
        .as_object_mut()
        .ok_or_else(|| notices::CLAUDE_CONFIG_SHAPE.with(&[("path", &config.display())]))?;
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| notices::CLAUDE_CONFIG_SHAPE.with(&[("path", &config.display())]))?;
    servers.insert(
        SERVER.into(),
        serde_json::json!({ "command": me.to_string_lossy(), "args": ["mcp"] }),
    );
    if let Some(dir) = config.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Written beside it, then renamed: a crash leaves the old file, never half a new one.
    let tmp = config.with_extension("json.mydive-tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&json)? + "\n")?;
    std::fs::rename(&tmp, config)?;
    Ok(())
}

/// This app's own binary: what Claude starts as myDive's MCP server (`mydive-app mcp`).
fn this_binary() -> CmdResult<PathBuf> {
    std::env::current_exe().map_err(err)
}

/// Off the main thread, like connect_claude: it reads files in every folder Claude Code knows,
/// and the HUD, the tray and the kill switch run on the main thread.
#[tauri::command]
pub async fn detect_drivers(state: State<'_, AppState>) -> CmdResult<Drivers> {
    let host = state.settings().map_err(err)?.ollama_host;
    let me = this_binary()?;
    tauri::async_runtime::spawn_blocking(move || detect(&host, &me))
        .await
        .map_err(err)
}

/// `target`: "code" (Claude Code) or "app" (the Claude app). `folders`: the Claude Code folders
/// the settings showed with another myDive; only those are cleaned up. Off the main thread:
/// claude is a node script and runs once per folder.
#[tauri::command]
pub async fn connect_claude(target: String, folders: Option<Vec<String>>) -> CmdResult<()> {
    let me = this_binary()?;
    tauri::async_runtime::spawn_blocking(move || match target.as_str() {
        "code" => connect_claude_code(&me, &folders.unwrap_or_default()),
        "app" => connect_claude_app(&me),
        _ => Err(anyhow::anyhow!("unknown Claude: {target}")),
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mydive-drivers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // /var is a link to /private/var: claude sees the real path as its folder.
        d.canonicalize().unwrap()
    }

    #[test]
    fn the_claude_app_config_keeps_everything_else() {
        let d = dir("keep");
        let config = d.join("claude_desktop_config.json");
        std::fs::write(
            &config,
            r#"{"theme":"dark","mcpServers":{"files":{"command":"/bin/files"},"mydive":{"command":"/old/mydive","args":["mcp","--no-delegate"]}}}"#,
        )
        .unwrap();
        let me = Path::new("/Applications/myDive.app/Contents/MacOS/mydive-app");
        assert_eq!(link_in(&config, me).0, Link::Other);
        write_server(&config, me).unwrap();
        let json: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(json["theme"], "dark");
        assert_eq!(json["mcpServers"]["files"]["command"], "/bin/files");
        assert_eq!(link_in(&config, me), (Link::ThisApp, None));
    }

    #[test]
    fn a_broken_config_is_left_alone() {
        let d = dir("broken");
        let config = d.join("claude_desktop_config.json");
        std::fs::write(&config, "{ not json").unwrap();
        let me = Path::new("/x/mydive-app");
        assert!(write_server(&config, me).is_err());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "{ not json");
    }

    #[test]
    fn a_missing_config_is_created() {
        let d = dir("missing");
        let config = d.join("Claude/claude_desktop_config.json");
        let me = Path::new("/x/mydive-app");
        assert_eq!(link_in(&config, me).0, Link::None);
        write_server(&config, me).unwrap();
        assert_eq!(link_in(&config, me).0, Link::ThisApp);
    }

    /// A home with a ~/.claude.json: this app for every project, folder "old" with a stale
    /// local mydive, "shared" with an enabled .mcp.json mydive, "unapproved" with one the user
    /// never enabled, "fine" with this app, "zero" whose .mcp.json is a link to /dev/zero, a
    /// guarded folder (Downloads) with a stale local entry, and a folder that is gone.
    fn home_with_folders(name: &str) -> (PathBuf, &'static Path) {
        let home = dir(name);
        let me = Path::new("/Applications/myDive.app/Contents/MacOS/mydive-app");
        let p = |f: &str| home.join(f).to_string_lossy().into_owned();
        for f in ["old", "fine", "shared", "unapproved", "zero"] {
            std::fs::create_dir_all(home.join(f)).unwrap();
        }
        let vm = r#"{"mcpServers":{"mydive":{"command":"/vm/mydive","args":["mcp"]}}}"#;
        std::fs::write(home.join("shared/.mcp.json"), vm).unwrap();
        std::fs::write(home.join("unapproved/.mcp.json"), vm).unwrap();
        std::os::unix::fs::symlink("/dev/zero", home.join("zero/.mcp.json")).unwrap();
        let this = serde_json::json!({"command": me, "args": ["mcp"]});
        let old = serde_json::json!({"command": "/old/target/release/mydive", "args": ["mcp"]});
        let json = serde_json::json!({
            "mcpServers": {"mydive": this},
            "projects": {
                p("old"): {"mcpServers": {"mydive": old}},
                p("fine"): {"mcpServers": {"mydive": this}},
                p("shared"): {"mcpServers": {}, "enabledMcpjsonServers": ["mydive"]},
                p("unapproved"): {"mcpServers": {}, "enabledMcpjsonServers": []},
                p("zero"): {"enabledMcpjsonServers": ["mydive"]},
                p("Downloads/x"): {"mcpServers": {"mydive": old}, "enabledMcpjsonServers": ["mydive"]},
                "/no/such/folder": {"mcpServers": {"mydive": {"command": "/gone"}}},
            }
        });
        std::fs::write(home.join(".claude.json"), json.to_string()).unwrap();
        (home, me)
    }

    #[test]
    fn a_folder_with_another_mydive_is_found() {
        let (home, me) = home_with_folders("folders");
        let p = |f: &str| home.join(f).to_string_lossy().into_owned();
        let found = folders_in(&home.join(".claude.json"), me, &home);
        let stale = "/old/target/release/mydive mcp";
        let folder = |path: String, command: &str, shared| Folder {
            path,
            command: command.into(),
            shared,
        };
        assert_eq!(
            found,
            vec![
                // Guarded: listed from ~/.claude.json, never touched (it does not even exist).
                folder(p("Downloads/x"), stale, false),
                folder(p("old"), stale, false),
                folder(p("shared"), "/vm/mydive mcp", true),
            ]
        );
        // The settings do not say connected, through detect's own path.
        let code = claude_code_in(&home, me);
        assert_eq!(code.link, Link::ThisApp);
        assert!(!code.connected);
        assert_eq!(code.folders, found);
    }

    #[test]
    fn use_this_app_removes_only_the_local_entries_shown() {
        let f = |path: &str, shared| Folder {
            path: path.into(),
            command: "/old/mydive mcp".into(),
            shared,
        };
        let found = [
            f("/a", false),
            f("/b", true),
            f("/c", false),
            f("/d", false),
        ];
        // /d appeared after the window was drawn: not shown, not removed.
        let shown = ["/a", "/b", "/c"].map(String::from);
        assert_eq!(local_removals(&found, &shown), ["/a", "/c"]);
    }

    /// A fake claude that logs its folder and arguments, and fails in folders named "locked".
    fn fake_claude(home: &Path) -> (PathBuf, PathBuf) {
        let log = home.join("claude.log");
        let bin = home.join("claude");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$PWD $*\" >> '{}'\ncase \"$PWD\" in *locked*) echo no >&2; exit 1;; esac\n",
                log.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        (bin, log)
    }

    #[test]
    fn use_this_app_leaves_the_project_file_and_always_adds() {
        let (home, me) = home_with_folders("connect");
        let p = |f: &str| home.join(f).to_string_lossy().into_owned();
        let (claude, log) = fake_claude(&home);
        let before = std::fs::read(home.join("shared/.mcp.json")).unwrap();
        let shown = [p("old"), p("shared")];
        connect_claude_code_with(&claude, &home.join(".claude.json"), &home, me, &shown).unwrap();
        let log = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(
            lines[0],
            format!("{} mcp remove --scope local mydive", p("old"))
        );
        assert!(!log.contains(&p("shared")), "{log}");
        assert!(
            lines
                .iter()
                .any(|l| l.ends_with("mcp remove --scope user mydive"))
        );
        assert!(lines.last().unwrap().contains(&format!(
            "mcp add --scope user mydive -- {} mcp",
            me.display()
        )));
        assert_eq!(
            std::fs::read(home.join("shared/.mcp.json")).unwrap(),
            before
        );
        // The fake claude changed nothing, so the shared folder is still listed.
        assert!(
            folders_in(&home.join(".claude.json"), me, &home)
                .iter()
                .any(|f| f.shared)
        );
    }

    #[test]
    fn a_folder_that_fails_does_not_cost_the_entry_for_every_project() {
        let (home, me) = home_with_folders("locked");
        let locked = home.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        let config = home.join(".claude.json");
        let mut json: Value =
            serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        json["projects"][locked.to_string_lossy().as_ref()] =
            serde_json::json!({"mcpServers": {"mydive": {"command": "/old/mydive"}}});
        std::fs::write(&config, json.to_string()).unwrap();
        let (claude, log) = fake_claude(&home);
        let shown = [locked.to_string_lossy().into_owned()];
        let e = connect_claude_code_with(&claude, &config, &home, me, &shown).unwrap_err();
        assert!(e.to_string().contains("locked"), "{e}");
        let log = std::fs::read_to_string(&log).unwrap();
        assert!(
            log.lines().last().unwrap().contains("mcp add --scope user"),
            "{log}"
        );
    }

    #[test]
    fn nothing_answers_on_a_closed_port() {
        assert!(!answers("http://127.0.0.1:9"));
        assert!(!answers(""));
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    fn home(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mydive-drivers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(file: &Path, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    #[test]
    fn both_claudes_are_found_where_their_installers_put_them() {
        let home = home("found");
        assert!(!claude_app_installed(&home));
        write(&home.join("AppData/Roaming/npm/claude.cmd"), "");
        assert!(claude_code_bin(&home).unwrap().ends_with("npm/claude.cmd"));
        write(&home.join(".local/bin/claude.exe"), "");
        assert!(claude_code_bin(&home).unwrap().ends_with("bin/claude.exe"));
        std::fs::create_dir_all(home.join("AppData/Local/AnthropicClaude")).unwrap();
        assert!(claude_app_installed(&home));
    }

    #[test]
    fn the_claude_app_s_config_is_the_one_it_uses() {
        let home = home("config");
        let me = Path::new(r"C:\x\mydive-app.exe");
        let usual = home.join("AppData/Roaming/Claude/claude_desktop_config.json");
        assert_eq!(claude_app_config(&home), usual, "none yet");
        write(&usual, r#"{"mcpServers":{"files":{"command":"files"}}}"#);
        std::thread::sleep(Duration::from_millis(50));
        write_server(&claude_app_config(&home), me).unwrap();
        assert_eq!(link_in(&usual, me).0, Link::ThisApp);
        assert!(std::fs::read_to_string(&usual).unwrap().contains("files"));
        // The package's own copy, written later.
        std::thread::sleep(Duration::from_millis(50));
        let own = home
            .join(places_package())
            .join("claude_desktop_config.json");
        write(&own, "{}");
        assert_eq!(claude_app_config(&home), own);
    }

    fn places_package() -> &'static str {
        "AppData/Local/Packages/Claude_pzs8sxrjxfjjc/LocalCache/Roaming/Claude"
    }

    /// A claude of npm: a .cmd, which takes its arguments through cmd.exe.
    #[test]
    fn claude_code_is_asked_to_add_this_app() {
        let home = home("add with space");
        let log = home.join("log.txt");
        let claude = home.join("claude.cmd");
        write(&claude, &format!("@echo %* >> \"{}\"\r\n", log.display()));
        let me = Path::new(r"C:\Program Files\my Dive\mydive-app.exe");
        connect_claude_code_with(&claude, &home.join(".claude.json"), &home, me, &[]).unwrap();
        let said = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            said.trim(),
            r#"mcp add --scope user mydive -- "C:\Program Files\my Dive\mydive-app.exe" mcp"#
        );
    }
}
