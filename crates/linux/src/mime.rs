//! Which app a file opens in, by its name, as the desktop's own tables say. Text only, so it builds
//! and is tested on every system.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

/// Files that are programs: a file manager runs them, or shows them in an editor, by a setting
/// myDive does not read. `.desktop` files start whatever they say.
const PROGRAMS: [&str; 16] = [
    "desktop", "sh", "bash", "zsh", "fish", "csh", "ksh", "py", "pyw", "pl", "rb", "run", "bin",
    "appimage", "jar", "out",
];

/// Whether opening a file with this name can run it.
pub fn is_program(name: &str) -> bool {
    name.trim()
        .rsplit_once('.')
        .is_some_and(|(_, ext)| PROGRAMS.contains(&ext.to_lowercase().as_str()))
}

/// The kinds those files are of, which a file manager tells by what is in them: a program without
/// an ending too.
pub const PROGRAM_KINDS: [&str; 18] = [
    "application/x-desktop",
    "application/x-executable",
    "application/x-pie-executable",
    "application/x-sharedlib",
    "application/x-shellscript",
    "application/x-csh",
    "application/x-perl",
    "application/x-ruby",
    "application/x-awk",
    "application/vnd.appimage",
    "application/x-iso9660-appimage",
    "application/x-java-archive",
    "application/java-archive",
    "application/x-ms-dos-executable",
    "application/vnd.microsoft.portable-executable",
    "text/x-python",
    "text/x-python3",
    "text/x-lua",
];

/// What a kind is called, in every language and in lowercase, from its file in shared-mime-info:
/// `<comment xml:lang="it">Script shell</comment>`.
pub fn called(xml: &str) -> Vec<String> {
    let texts = xml.split("<comment").skip(1);
    texts
        .filter_map(|t| t.split_once('>')?.1.split_once("</comment>"))
        .map(|(name, _)| name.trim().to_lowercase())
        .filter(|n| !n.is_empty())
        .collect()
}

/// The kinds a name can be, the likeliest first, from shared-mime-info's `globs2`:
/// "50:text/plain:*.txt". Only the names with a star in front, which are nearly all.
pub fn kinds(globs: &str, name: &str) -> Vec<String> {
    let name = name.trim().to_lowercase();
    let mut hits: Vec<(u32, usize, &str)> = globs
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut parts = l.splitn(4, ':');
            let (weight, kind, glob) = (parts.next()?, parts.next()?, parts.next()?);
            let end = glob.strip_prefix('*')?;
            let fits = !end.contains(['*', '?', '[']) && name.ends_with(&end.to_lowercase());
            fits.then_some((weight.parse().ok()?, end.len(), kind))
        })
        .collect();
    // A longer ending says more: .tar.gz is no .gz.
    hits.sort_by_key(|(weight, len, _)| std::cmp::Reverse((*weight, *len)));
    hits.into_iter().map(|(_, _, k)| k.to_string()).collect()
}

/// The apps a table gives for a kind: a `mimeapps.list` or a `mimeinfo.cache`, in this section.
fn listed<'a>(table: &'a str, section: &str, kind: &str) -> Vec<&'a str> {
    table
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != section)
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.trim() == kind)
        .flat_map(|(_, apps)| apps.split(';'))
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .collect()
}

/// The files of the apps for a kind, the first the one that opens it: chosen by the user or the
/// system, else the first that says it can. `tables` in their order, the user's first.
pub fn openers<'a>(tables: &'a [String], kind: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    // Every text can be opened as a plain one.
    let plain = (kind.starts_with("text/") && kind != "text/plain").then_some("text/plain");
    for kind in [Some(kind), plain].into_iter().flatten() {
        for section in [
            "[Default Applications]",
            "[Added Associations]",
            "[MIME Cache]",
        ] {
            for t in tables {
                out.extend(listed(t, section, kind));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLOBS: &str = "# comment\n50:text/plain:*.txt\n50:application/gzip:*.gz\n\
        50:application/x-compressed-tar:*.tar.gz\n80:image/svg+xml:*.svg\n50:text/x-makefile:makefile";

    #[test]
    fn a_name_has_its_kind() {
        assert_eq!(kinds(GLOBS, "Notes.TXT"), ["text/plain"]);
        assert_eq!(kinds(GLOBS, "a.tar.gz")[0], "application/x-compressed-tar");
        assert!(kinds(GLOBS, "makefile.x").is_empty());
    }

    #[test]
    fn the_users_choice_comes_before_what_apps_say_they_can_open() {
        let tables = [
            "[Default Applications]\ntext/plain=mousepad.desktop;\n[Other]\ntext/plain=no.desktop"
                .to_string(),
            "[MIME Cache]\ntext/plain=vim.desktop;mousepad.desktop;\ntext/csv=calc.desktop".into(),
        ];
        assert_eq!(openers(&tables, "text/plain")[0], "mousepad.desktop");
        assert_eq!(openers(&tables, "text/csv")[0], "calc.desktop");
        assert_eq!(openers(&tables, "text/x-log")[0], "mousepad.desktop");
        assert!(openers(&tables, "image/png").is_empty());
    }

    #[test]
    fn a_kind_has_its_names() {
        let xml = "<mime-type type=\"application/x-desktop\">\n  <comment>Desktop entry</comment>\n\
            <comment xml:lang=\"it\">Voce desktop</comment>\n <glob pattern=\"*.desktop\"/>";
        assert_eq!(called(xml), ["desktop entry", "voce desktop"]);
    }

    #[test]
    fn what_runs_is_known_by_its_ending() {
        for n in ["setup.sh", "Tool.AppImage", "app.desktop", "x.PY"] {
            assert!(is_program(n), "{n}");
        }
        for n in ["notes.txt", "sh", "photo.png", "report.pdf"] {
            assert!(!is_program(n), "{n}");
        }
    }
}
