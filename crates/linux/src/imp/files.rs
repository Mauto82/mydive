//! The files a file manager shows, and the apps they open in.

use std::fs;
use std::path::{Path, PathBuf};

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

/// The app a file with this name opens in, by the name the rules know it by; what can run is a
/// terminal's. `None` when nothing says: an unknown kind, or a name without an ending, which can
/// be a program as well.
pub fn opener_of(name: &str) -> Option<String> {
    if mime::is_program(name) {
        return Some(format!("/{TERMINAL}"));
    }
    let globs = folders("XDG_DATA_DIRS", "/usr/local/share:/usr/share")
        .iter()
        .find_map(|d| fs::read_to_string(d.join("mime/globs2")).ok())?;
    let tables = tables();
    let installed = apps::installed();
    let first = mime::kinds(&globs, name).into_iter().next()?;
    mime::openers(&tables, &first).into_iter().find_map(|file| {
        let file = file.to_lowercase();
        let own = |e: &&crate::desktop_entry::Entry| bundle_name(&e.path) == file;
        installed.iter().find(own).map(|e| e.identity())
    })
}

/// The file a status bar names: "“run.sh”  |  10 bytes  |  Shell script".
pub fn named_in(bar: &str) -> Option<String> {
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
