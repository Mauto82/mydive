//! The files a file manager shows, and the apps they open in.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use mydive_core::platform::bundle_name;

use super::apps;
use crate::mime;
use crate::os::TERMINAL;

/// Programs whose windows show files, by a part of the name they go by. xfdesktop's are the icons
/// on the desktop.
const FILE_MANAGERS: [&str; 11] = [
    "thunar",
    "nautilus",
    "nemo",
    "caja",
    "pcmanfm",
    "dolphin",
    "spacefm",
    "doublecmd",
    "krusader",
    "konqueror",
    "xfdesktop",
];

pub fn is_file_manager(app: &str) -> bool {
    let name = bundle_name(app);
    FILE_MANAGERS.iter().any(|f| name.contains(f))
}

fn folders(var: &str, default: &str) -> Vec<PathBuf> {
    let set = std::env::var(var).ok().filter(|v| !v.is_empty());
    std::env::split_paths(&set.unwrap_or_else(|| default.into())).collect()
}

/// The user's own choices, the system's, then what the installed apps say they open.
fn tables() -> Vec<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let data = folders("XDG_DATA_DIRS", "/usr/local/share:/usr/share");
    let mut files: Vec<PathBuf> = folders("XDG_CONFIG_HOME", &format!("{home}/.config"));
    files.extend(folders("XDG_CONFIG_DIRS", "/etc/xdg"));
    let own = folders("XDG_DATA_HOME", &format!("{home}/.local/share"));
    let of_apps = own.iter().chain(&data).map(|d| d.join("applications"));
    let of_apps: Vec<PathBuf> = of_apps.collect();
    files.extend(of_apps.iter().cloned());
    files
        .iter()
        .map(|d| d.join("mimeapps.list"))
        .chain(of_apps.iter().map(|d| d.join("mimeinfo.cache")))
        .filter_map(|f| fs::read_to_string(f).ok())
        .collect()
}

/// Whether a text is what the desktop calls a kind of program: "Executable", "Shell script",
/// "Desktop entry", in any language.
fn names_program(text: &str) -> bool {
    static CALLED: OnceLock<HashSet<String>> = OnceLock::new();
    let called = CALLED.get_or_init(|| {
        let data = folders("XDG_DATA_DIRS", "/usr/local/share:/usr/share");
        let files = data.iter().flat_map(|d| {
            let of_kind = |k: &&str| d.join(format!("mime/{k}.xml"));
            mime::PROGRAM_KINDS.iter().map(of_kind)
        });
        files
            .filter_map(|f| fs::read_to_string(f).ok())
            .flat_map(|xml| mime::called(&xml))
            .collect()
    });
    called.contains(&text.trim().to_lowercase())
}

/// The app a file opens in, by the name the rules know it by, from the texts of its line in a
/// list, or from what a status bar says of it: its name, what kind it is. What can run is a
/// terminal's. `None` when nothing says.
pub fn opener_of_any(texts: &[String]) -> Option<String> {
    if texts.iter().any(|t| names_program(t)) {
        return Some(format!("/{TERMINAL}"));
    }
    let texts = texts.iter().filter(|n| !n.trim().is_empty());
    let mut openers: Vec<String> = texts.filter_map(|n| opener_of(n)).collect();
    // One that runs commands counts whichever column says it.
    let runs = |a: &String| a.ends_with(TERMINAL);
    match openers.iter().position(runs) {
        Some(i) => Some(openers.swap_remove(i)),
        None => openers.into_iter().next(),
    }
}

/// The app a file with this name opens in. `None` for an unknown kind, or a name without an
/// ending, which can be a program as well.
pub fn opener_of(name: &str) -> Option<String> {
    let runs = || Some(format!("/{TERMINAL}"));
    if mime::is_program(name) {
        return runs();
    }
    // The user's own kinds, which the model can write: a .txt can be made a launcher there.
    let home = std::env::var("HOME").unwrap_or_default();
    let own = folders("XDG_DATA_HOME", &format!("{home}/.local/share"));
    let own_globs = own.first().map(|d| d.join("mime/globs2"));
    let own_globs = own_globs.and_then(|f| fs::read_to_string(f).ok());
    if own_globs.is_some_and(|g| {
        let kinds = mime::kinds(&g, name);
        kinds.iter().any(|k| mime::PROGRAM_KINDS.contains(&&**k))
    }) {
        return runs();
    }
    let globs = folders("XDG_DATA_DIRS", "/usr/local/share:/usr/share")
        .iter()
        .find_map(|d| fs::read_to_string(d.join("mime/globs2")).ok())?;
    let tables = tables();
    let installed = apps::installed();
    let first = mime::kinds(&globs, name).into_iter().next()?;
    mime::openers(&tables, &first).into_iter().find_map(|file| {
        let named = |e: &&crate::desktop_entry::Entry| bundle_name(&e.path) == file.to_lowercase();
        let known = installed.iter().find(named).map(|e| e.identity());
        // One in the user's folder that is not among the apps was left out for what it starts.
        let left_out = || {
            own.iter()
                .any(|d| d.join("applications").join(file).exists())
        };
        known.or_else(|| left_out().then(runs).flatten())
    })
}

/// What a status bar says of the one file selected, its name first: "“run.sh”  |  10 bytes  |
/// Shell script".
pub fn told_by(bar: &str) -> Option<Vec<String>> {
    let name = named_in(bar)?;
    let more = bar.split('|').skip(1).map(|p| p.trim().to_string());
    Some(std::iter::once(name).chain(more).collect())
}

fn named_in(bar: &str) -> Option<String> {
    let bar = bar.trim_start();
    let close = match bar.chars().next()? {
        '"' => '"',
        '“' => '”',
        '„' => '“',
        '«' => '»',
        '‘' => '’',
        '\'' => '\'',
        _ => return None,
    };
    let rest = &bar[bar.chars().next()?.len_utf8()..];
    // The last one: a name can have quotes too.
    let end = rest.split('|').next()?.rfind(close)?;
    let name = rest[..end].trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// A folder by its full path. Not an address (smb://, sftp://): looking would send something to
/// another computer.
pub fn is_folder(text: &str) -> bool {
    let text = text.trim();
    let path = match text.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", std::env::var("HOME").unwrap_or_default()),
        None => text.trim_start_matches("file://").to_string(),
    };
    path.starts_with('/') && Path::new(&path).is_dir()
}

#[cfg(test)]
mod tests {
    use super::named_in;

    #[test]
    fn a_status_bar_names_the_file_selected() {
        for (bar, name) in [
            ("\"run.sh\"  |  10 bytes  |  Shell script", Some("run.sh")),
            ("“a \"b\".txt” | 5 byte", Some("a \"b\".txt")),
            ("« lettera.odt » | 3 ko", Some("lettera.odt")),
            ("2 files: 15 bytes  |  Free space: 117.6\u{a0}GiB", None),
            ("Selection: 2 files: 15 bytes", None),
            ("", None),
        ] {
            assert_eq!(named_in(bar).as_deref(), name, "{bar}");
        }
    }
}
