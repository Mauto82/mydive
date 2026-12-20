//! Who can use the Mac through myDive: a model myDive calls (Ollama here), or Claude through
//! myDive's MCP server (Claude Code, the Claude app). The settings window shows what is
//! installed, picks one the first time, and registers myDive in Claude with one click.
//!
//! myDive registers itself as this very app binary with the argument `mcp` (see `serve_mcp`):
//! nothing else to install. Claude Code is changed only through its own CLI; the Claude app's
//! config file is edited in place, keeping everything else in it.

use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Map, Value};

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
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

pub fn detect(ollama_host: &str, me: &Path) -> Drivers {
    let home = home();
    Drivers {
        ollama: Ollama {
            installed: ollama_installed(&home),
            running: answers(ollama_host),
        },
        claude_code: {
            let (link, other) = link_in(&claude_code_config(&home), me);
            Claude {
                installed: claude_code_bin(&home).is_some(),
                link,
                other,
            }
        },
        claude_app: {
            let (link, other) = link_in(&claude_app_config(&home), me);
            Claude {
                installed: claude_app_installed(&home),
                link,
                other,
            }
        },
    }
}

fn is_file(p: &Path) -> bool {
    p.is_file()
}

fn ollama_installed(home: &Path) -> bool {
    [
        PathBuf::from("/Applications/Ollama.app"),
        home.join("Applications/Ollama.app"),
    ]
    .iter()
    .any(|p| p.exists())
        || bin_on_path("ollama", home).is_some()
}

/// Where a command-line tool is: the usual install places (an app started from the Dock has a
/// short PATH), then PATH.
fn bin_on_path(name: &str, home: &Path) -> Option<PathBuf> {
    let mut dirs = vec![
        home.join(".local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        home.join(".npm-global/bin"),
    ];
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| is_file(p))
}

pub fn claude_code_bin(home: &Path) -> Option<PathBuf> {
    let local = home.join(".claude/local/claude");
    if is_file(&local) {
        return Some(local);
    }
    bin_on_path("claude", home)
}

fn claude_app_installed(home: &Path) -> bool {
    [
        PathBuf::from("/Applications/Claude.app"),
        home.join("Applications/Claude.app"),
    ]
    .iter()
    .any(|p| p.exists())
}

/// Claude Code keeps servers added with `--scope user` here.
fn claude_code_config(home: &Path) -> PathBuf {
    home.join(".claude.json")
}

fn claude_app_config(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Claude/claude_desktop_config.json")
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
    let text = std::fs::read_to_string(config).ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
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
        Some((command, args)) if Path::new(&command) == me && args == ["mcp"] => {
            (Link::ThisApp, None)
        }
        Some((command, args)) => {
            let line = std::iter::once(command)
                .chain(args)
                .collect::<Vec<_>>()
                .join(" ");
            (Link::Other, Some(line))
        }
    }
}

/// Registers this app as the "mydive" server of Claude Code, for every project (user scope),
/// replacing an earlier "mydive" there.
pub fn connect_claude_code(me: &Path) -> anyhow::Result<()> {
    let home = home();
    let claude = claude_code_bin(&home).ok_or_else(|| anyhow::anyhow!("Claude Code not found"))?;
    // A claude installed with npm is a node script: node must be on the PATH it runs with.
    let mut path = vec![
        claude.parent().map(Path::to_path_buf).unwrap_or_default(),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Some(p) = std::env::var_os("PATH") {
        path.extend(std::env::split_paths(&p));
    }
    let path = std::env::join_paths(path)?;
    let run = |args: &[&str]| Command::new(&claude).args(args).env("PATH", &path).output();
    if registered(&claude_code_config(&home)).is_some() {
        run(&["mcp", "remove", "--scope", "user", SERVER])?;
    }
    let me = me.to_string_lossy();
    let out = run(&["mcp", "add", "--scope", "user", SERVER, "--", &me, "mcp"])?;
    if !out.status.success() {
        anyhow::bail!(
            "claude mcp add failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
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
            anyhow::anyhow!("{} is not valid JSON, left as it is: {e}", config.display())
        })?,
        _ => Value::Object(Map::new()),
    };
    let root = json
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("{} is not a JSON object", config.display()))?;
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("mcpServers in {} is not an object", config.display()))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mydive-drivers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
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

    #[test]
    fn nothing_answers_on_a_closed_port() {
        assert!(!answers("http://127.0.0.1:9"));
        assert!(!answers(""));
    }
}
