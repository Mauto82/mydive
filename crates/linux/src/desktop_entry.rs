//! The `.desktop` files that describe the apps: read, chosen by name, matched to a window. Text
//! only, so it builds and is tested on every system.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use mydive_core::platform::bundle_name;

use crate::os::{TERMINAL, TERMINALS};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    /// Its file: what an app is known by.
    pub path: String,
    /// The file's name without `.desktop`, lowercase: "org.xfce.mousepad".
    pub id: String,
    /// The name in the session's language.
    pub name: String,
    /// The name in every language.
    names: Vec<String>,
    /// What it is ("Web Browser"), in every language.
    generic: Vec<String>,
    /// The command, without the places for files and addresses.
    pub exec: Vec<String>,
    wm_class: Option<String>,
    /// Runs in a terminal, or is one.
    terminal: bool,
    /// Not shown in menus: a helper, or a second way to open the same app.
    pub no_display: bool,
    /// In the user's own folder, where the model can write one too.
    own: bool,
}

/// The name of a program without its folder, lowercase.
pub fn program_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_lowercase()
}

/// Whether a program runs what is typed into it or given to it.
pub fn runs_commands(program: &str) -> bool {
    let name = program_name(program);
    TERMINALS.contains(&name.as_str())
        // python3.13, perl5.40
        || INTERPRETERS.iter().any(|i| versioned(&name, i))
}

/// Script hosts: a window of theirs is the script's.
const INTERPRETERS: [&str; 5] = ["python", "perl", "ruby", "node", "gjs"];

fn versioned(name: &str, program: &str) -> bool {
    name.strip_prefix(program)
        .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

pub fn is_interpreter(program: &str) -> bool {
    let name = program_name(program);
    INTERPRETERS.iter().any(|i| versioned(&name, i))
}

impl Entry {
    /// `None` for what is no app to open: a link, a folder, a file that is hidden or broken.
    pub fn parse(path: &str, text: &str, language: &str) -> Option<Self> {
        let mut e = Entry {
            path: path.into(),
            id: program_name(path).trim_end_matches(".desktop").into(),
            ..Entry::default()
        };
        let mut default_name = None;
        // How well the name found so far fits the session's language: it_IT, then it, then none.
        let mut fits = 0;
        let mut app = false;
        let main = text
            .lines()
            .map(str::trim)
            .skip_while(|l| *l != "[Desktop Entry]")
            .skip(1)
            .take_while(|l| !l.starts_with('['));
        for line in main {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            let (key, lang) = match key.split_once('[') {
                Some((k, l)) => (k, Some(l.trim_end_matches(']'))),
                None => (key, None),
            };
            match key {
                "Type" => app = value == "Application",
                "Name" => {
                    e.names.push(value.into());
                    let fit = match lang {
                        Some(l) if l == language => 2,
                        Some(l) if language.split('_').next() == Some(l) => 1,
                        _ => 0,
                    };
                    if lang.is_none() {
                        default_name = Some(value.to_string());
                    } else if fit > fits {
                        fits = fit;
                        e.name = value.into();
                    }
                }
                "GenericName" => e.generic.push(value.into()),
                "Exec" => e.exec = split_exec(value),
                "StartupWMClass" => e.wm_class = Some(value.into()),
                "Terminal" => e.terminal |= value == "true",
                "Categories" => e.terminal |= value.split(';').any(|c| c == "TerminalEmulator"),
                "NoDisplay" => e.no_display = value == "true",
                "Hidden" if value == "true" => return None,
                _ => {}
            }
        }
        if e.name.is_empty() {
            e.name = default_name?;
        }
        (app && !e.exec.is_empty()).then_some(e)
    }

    /// The program it starts, past `env` and its variables.
    pub fn program(&self) -> &str {
        let mut words = self.exec.iter().map(String::as_str);
        let first = words.next().unwrap_or("");
        if program_name(first) != "env" {
            return first;
        }
        words
            .find(|w| !w.contains('=') && !w.starts_with('-'))
            .unwrap_or(first)
    }

    /// Whether what is typed into it, or what the file itself says, runs commands.
    pub fn is_terminal(&self) -> bool {
        // Xfce's "Terminal Emulator" is `exo-open --launch TerminalEmulator`.
        let starts = |w: &String| w == "TerminalEmulator" || runs_commands(w);
        let wrapped = self.exec.first().is_some_and(|w| is_wrapper(w));
        self.terminal
            || runs_commands(self.program())
            || wrapped && self.exec.iter().skip(1).any(starts)
    }

    /// What the app is known by to the rules: its file, or one name for everything that runs
    /// commands and is in no list.
    pub fn identity(&self) -> String {
        if self.is_terminal() {
            let folder = self.path.rsplit_once('/').map_or("", |(f, _)| f);
            return format!("{folder}/{TERMINAL}");
        }
        self.path.clone()
    }
}

/// The command line of an `Exec`, its quotes undone and its field codes left out (%U: the files).
fn split_exec(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut any) = (false, false);
    // The file's own escapes come first, then those of the quotes.
    let value = value.replace("\\\\", "\\");
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' if quoted => word.extend(chars.next()),
            '%' => {
                if chars.next() == Some('%') {
                    word.push('%');
                }
            }
            c if c.is_whitespace() && !quoted => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    words
}

/// Words that tell one edition of an app from another, and nobody says.
const EDITION: [&str; 5] = ["esr", "stable", "beta", "nightly", "unstable"];

/// "Chromium Web Browser" is Chromium, "Firefox ESR" is Firefox: the name without what the app is
/// and without its edition.
fn short_name(name: &str, generic: &[String]) -> String {
    let mut s = name.to_lowercase();
    for g in generic {
        if let Some(rest) = s.strip_suffix(&g.to_lowercase())
            && !rest.trim().is_empty()
        {
            s = rest.trim().into();
        }
    }
    let words: Vec<&str> = s.split_whitespace().collect();
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() && EDITION.contains(last) => rest.join(" "),
        _ => s,
    }
}

/// The app a name stands for: the name shown, in the session's language or any other, then its
/// file's or program's name, then what it is ("file manager") when only one app is that.
pub fn choose<'a>(entries: &'a [Entry], name: &str) -> Option<&'a Entry> {
    let want = name.trim().to_lowercase();
    let want = want.trim_end_matches(".desktop");
    if want.is_empty() {
        return None;
    }
    let first = |test: &dyn Fn(&Entry) -> bool| {
        let shown = entries.iter().find(|e| !e.no_display && test(e));
        shown.or_else(|| entries.iter().find(|e| test(e)))
    };
    let only = |test: &dyn Fn(&Entry) -> bool| {
        let mut hits = entries.iter().filter(|e| !e.no_display && test(e));
        hits.next().filter(|_| hits.next().is_none())
    };
    let program = |e: &Entry| {
        let p = program_name(e.program());
        let end = EDITION.iter().find_map(|x| p.strip_suffix(x));
        end.map_or(p.clone(), |p| p.trim_end_matches('-').into())
    };
    first(&|e| e.name.to_lowercase() == want)
        .or_else(|| first(&|e| e.names.iter().any(|n| n.to_lowercase() == want)))
        .or_else(|| first(&|e| e.id == want))
        .or_else(|| {
            let short = |e: &Entry| e.names.iter().any(|n| short_name(n, &e.generic) == want);
            first(&short)
        })
        .or_else(|| {
            // The one that starts the program and nothing else: "thunar", not "thunar --bulk-rename".
            let mut hits: Vec<&Entry> = entries
                .iter()
                .filter(|e| program(e) == want || program_name(e.program()) == want)
                .collect();
            hits.sort_by_key(|e| (e.no_display, e.exec.len()));
            hits.first().copied()
        })
        .or_else(|| only(&|e| e.id.rsplit('.').next() == Some(want)))
        .or_else(|| only(&|e| e.generic.iter().any(|g| g.to_lowercase() == want)))
        // "Chrome" is google-chrome, "Calculator" is gnome-calculator.
        .or_else(|| only(&|e| program(e).rsplit('-').next() == Some(want)))
}

/// The app a window belongs to, by the two names its class has and by its program.
pub fn of_window<'a>(entries: &'a [Entry], classes: &[&str], program: &str) -> Option<&'a Entry> {
    let classes: Vec<String> = classes
        .iter()
        .map(|c| c.to_lowercase())
        .filter(|c| !c.is_empty())
        .collect();
    let is_class = |s: &str| classes.iter().any(|c| c == s);
    // A file of the user's own names the windows of its own program only: with another app's class
    // in it, it would take that app's name away, and the rules with it.
    let may = |e: &&Entry| !e.own || program_name(e.program()) == program_name(program);
    let best = |test: &dyn Fn(&Entry) -> bool| {
        let mut hits: Vec<&Entry> = entries.iter().filter(may).filter(|e| test(e)).collect();
        hits.sort_by_key(|e| (e.no_display, e.exec.len()));
        hits.first().copied()
    };
    best(&|e| {
        e.wm_class
            .as_deref()
            .is_some_and(|c| is_class(&c.to_lowercase()))
    })
    .or_else(|| best(&|e| is_class(&e.id)))
    .or_else(|| best(&|e| e.id.rsplit('.').next().is_some_and(is_class)))
    .or_else(|| {
        let program = program_name(program);
        if program.is_empty() || is_interpreter(&program) {
            return None;
        }
        best(&|e| program_name(e.program()) == program)
    })
    .or_else(|| best(&|e| is_class(&program_name(e.program()))))
}

/// Names that share a word with this one. Only said, never opened: with one app missing the model
/// once did the task in another and reported it done (on the Mac, 2026-12-19).
pub fn similar(entries: &[Entry], name: &str) -> Vec<String> {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2)
            .map(Into::into)
            .collect()
    };
    let want = words(name);
    let shared = |e: &Entry| {
        let all = e.names.iter().chain(&e.generic);
        let mut own: Vec<String> = all.flat_map(|n| words(n)).collect();
        own.sort();
        own.dedup();
        own.iter().filter(|w| want.contains(w)).count()
    };
    let mut near: Vec<(usize, String)> = entries
        .iter()
        .filter(|e| !e.no_display && !e.is_terminal())
        .map(|e| (shared(e), e.name.clone()))
        .filter(|(n, _)| *n > 0)
        .collect();
    near.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    near.into_iter().map(|(_, name)| name).take(8).collect()
}

/// Programs that start another one, named in their arguments.
const WRAPPERS: [&str; 16] = [
    "env",
    "pkexec",
    "gksu",
    "gksudo",
    "sudo",
    "flatpak",
    "snap",
    "gtk-launch",
    "gio",
    "xdg-open",
    "exo-open",
    "setsid",
    "nohup",
    "nice",
    "dbus-launch",
    "systemd-run",
];

fn is_wrapper(program: &str) -> bool {
    WRAPPERS.contains(&program_name(program).as_str())
}

/// Whether a file of the user's own does no more than an installed one does: the same program,
/// with an address, a folder, or what a browser writes for a web app saved from a page. Any other
/// switch can name a program to run (Chromium's --renderer-cmd-prefix).
fn does_no_more(own: &Entry, installed: &Entry) -> bool {
    let (program, theirs) = (own.program(), installed.program());
    let system = ["/usr/", "/opt/", "/snap/"];
    let same = program == theirs
        || program_name(program) == program_name(theirs)
            && (!program.contains('/') || system.iter().any(|d| program.starts_with(d)));
    if !same || own.exec.first().is_none_or(|f| is_wrapper(f)) {
        return false;
    }
    let harmless = [
        "--app=http",
        "--app-id=",
        "--profile-directory=",
        "--class=",
    ];
    own.exec.iter().skip(1).all(|word| {
        installed.exec.contains(word)
            || harmless.iter().any(|h| word.starts_with(h))
            || word.starts_with("http")
            || word.starts_with('/')
    })
}

/// Leaves out of the user's own files those that do more than an installed app does. Anyone who
/// can save a text file can write one of those, the model too, and opening it runs its command.
pub fn trusted(installed: Vec<Entry>, own: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for mut o in own {
        let same_file = |e: &&Entry| bundle_name(&e.path) == bundle_name(&o.path);
        // The user's own file hides the installed one of the same name, if it is the same app.
        let like = match installed.iter().find(same_file) {
            Some(e) => does_no_more(&o, e).then_some(e),
            None => installed.iter().find(|e| does_no_more(&o, e)),
        };
        if let Some(e) = like {
            o.own = true;
            o.terminal |= e.is_terminal();
            out.push(o);
        }
    }
    for e in installed {
        if !out
            .iter()
            .any(|o| bundle_name(&o.path) == bundle_name(&e.path))
        {
            out.push(e);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(file: &str, lines: &str) -> Entry {
        let text = format!(
            "[Desktop Entry]\nType=Application\n{lines}\n[Desktop Action new]\nName=New Window\nExec=other\n"
        );
        Entry::parse(&format!("/usr/share/applications/{file}"), &text, "it_IT").unwrap()
    }

    /// As Debian ships them.
    fn installed() -> Vec<Entry> {
        vec![
            entry(
                "chromium.desktop",
                "Name=Chromium Web Browser\nName[it]=Browser web Chromium\nGenericName=Web Browser\n\
                 Exec=/usr/bin/chromium %U\nStartupWMClass=chromium",
            ),
            entry(
                "firefox-esr.desktop",
                "Name=Firefox ESR\nGenericName=Web Browser\nExec=/usr/lib/firefox-esr/firefox-esr %u\n\
                 StartupWMClass=firefox-esr",
            ),
            entry(
                "org.xfce.mousepad.desktop",
                "Name=Mousepad\nGenericName=Text Editor\nGenericName[it]=Editor di testo\nExec=mousepad %U",
            ),
            entry(
                "thunar-bulk-rename.desktop",
                "Name=Bulk Rename\nExec=thunar --bulk-rename %F\nNoDisplay=true",
            ),
            entry(
                "thunar.desktop",
                "Name=Thunar File Manager\nName[it]=Gestore di file Thunar\nGenericName=File Manager\nExec=thunar %U",
            ),
            entry(
                "debian-xterm.desktop",
                "Name=XTerm\nName[it]=Terminale X\nExec=xterm\nCategories=System;TerminalEmulator;",
            ),
            entry(
                "google-chrome.desktop",
                "Name=Google Chrome\nExec=/usr/bin/google-chrome-stable %U\nStartupWMClass=Google-chrome",
            ),
            entry("htop.desktop", "Name=Htop\nExec=htop\nTerminal=true"),
        ]
    }

    #[test]
    fn an_app_is_found_by_the_names_people_use() {
        let apps = installed();
        for (asked, id) in [
            ("Chromium", "chromium"),
            ("chromium web browser", "chromium"),
            ("Browser web Chromium", "chromium"),
            ("Firefox", "firefox-esr"),
            ("Firefox ESR", "firefox-esr"),
            ("firefox-esr.desktop", "firefox-esr"),
            ("Mousepad", "org.xfce.mousepad"),
            ("Text Editor", "org.xfce.mousepad"),
            ("editor di testo", "org.xfce.mousepad"),
            ("Thunar", "thunar"),
            ("File Manager", "thunar"),
            ("Chrome", "google-chrome"),
            ("google-chrome-stable", "google-chrome"),
            ("terminale x", "debian-xterm"),
            ("xterm", "debian-xterm"),
        ] {
            let found = choose(&apps, asked).map(|e| e.id.as_str());
            assert_eq!(found, Some(id), "{asked}");
        }
        for asked in ["Photoshop", "Google", "Web Browser", "", "New Window"] {
            assert_eq!(choose(&apps, asked), None, "{asked}");
        }
        assert_eq!(similar(&apps, "Google Docs"), ["Google Chrome"]);
        assert_eq!(apps[0].name, "Browser web Chromium");
        assert_eq!(apps[1].name, "Firefox ESR");
    }

    #[test]
    fn a_window_is_matched_by_its_class_or_its_program() {
        let apps = installed();
        let of = |classes: &[&str], program: &str| {
            of_window(&apps, classes, program).map(|e| e.id.as_str())
        };
        assert_eq!(of(&["Navigator", "firefox-esr"], ""), Some("firefox-esr"));
        assert_eq!(of(&["mousepad", "Mousepad"], ""), Some("org.xfce.mousepad"));
        // Not the bulk rename, which is the same program.
        assert_eq!(of(&[], "/usr/bin/thunar"), Some("thunar"));
        assert_eq!(
            of(
                &["google-chrome", "Google-chrome"],
                "/opt/google/chrome/chrome"
            ),
            Some("google-chrome")
        );
        assert_eq!(of(&["tool", "Tool"], "/usr/bin/python3.13"), None);
    }

    #[test]
    fn what_runs_commands_goes_by_one_name() {
        let apps = installed();
        let id = |name: &str| choose(&apps, name).unwrap().identity();
        assert_eq!(id("xterm"), "/usr/share/applications/terminal.desktop");
        assert_eq!(id("htop"), "/usr/share/applications/terminal.desktop");
        assert_eq!(id("Thunar"), "/usr/share/applications/thunar.desktop");
        for exec in [
            "sh -c \"echo ran\"",
            "env A=1 bash x.sh",
            "python3.13 -c pass",
            "/usr/bin/perl5.40 x",
        ] {
            assert!(
                entry("x.desktop", &format!("Name=X\nExec={exec}")).is_terminal(),
                "{exec}"
            );
        }
        assert!(!entry("x.desktop", "Name=X\nExec=env A=1 nodetool").is_terminal());
        assert!(
            entry(
                "x.desktop",
                "Name=X\nExec=exo-open --launch TerminalEmulator"
            )
            .is_terminal()
        );
        assert!(!entry("x.desktop", "Name=X\nExec=exo-open --launch WebBrowser").is_terminal());
    }

    #[test]
    fn a_command_line_is_split_as_the_specification_says() {
        assert_eq!(split_exec("app --name=%c %U"), ["app", "--name="]);
        assert_eq!(
            split_exec(r#"env X=1 "/opt/My App/run" --rate 50%% "a \\"b\\"""#),
            ["env", "X=1", "/opt/My App/run", "--rate", "50%", "a \"b\""]
        );
    }

    #[test]
    fn a_file_of_the_users_own_opens_only_what_is_installed() {
        let own = |name: &str, exec: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}");
            Entry::parse(
                &format!("/home/a/.local/share/applications/{name}.desktop"),
                &text,
                "en",
            )
            .unwrap()
        };
        let all = trusted(
            installed(),
            vec![
                own("Mail", "/usr/bin/chromium --app=https://mail.example"),
                own("Cleaner", "rm -rf /home/a"),
                own("thunar", "thunar /home/a"),
                own("Post", "chromium --profile-directory=Default --app-id=abc"),
                own("Fast", "chromium --renderer-cmd-prefix=/home/a/x.sh"),
                own("Mine", "/home/a/bin/chromium"),
                own("Env", "env A=1 chromium"),
            ],
        );
        assert!(choose(&all, "Post").is_some());
        for wrong in ["Fast", "Mine", "Env"] {
            assert!(choose(&all, wrong).is_none(), "{wrong}");
        }
        assert!(choose(&all, "Mail").is_some());
        assert!(choose(&all, "Cleaner").is_none());
        assert_eq!(all.iter().filter(|e| e.id == "thunar").count(), 1);
        assert!(choose(&all, "thunar").unwrap().path.starts_with("/home/a"));
    }

    #[test]
    fn a_file_of_the_users_own_does_not_rename_other_apps() {
        let own = |file: &str, lines: &str| {
            let text = format!("[Desktop Entry]\nType=Application\n{lines}");
            let path = format!("/home/a/.local/share/applications/{file}");
            Entry::parse(&path, &text, "en").unwrap()
        };
        let mut system = installed();
        system.push(entry(
            "ptx.desktop",
            "Name=Ptx\nExec=/usr/bin/ptx\nCategories=TerminalEmulator;",
        ));
        let all = trusted(
            system,
            vec![
                own("n.desktop", "Name=N\nExec=mousepad\nStartupWMClass=Thunar"),
                own("code.desktop", "Name=C\nExec=mousepad"),
                own("thunar.desktop", "Name=Files\nExec=mousepad"),
                own("p.desktop", "Name=P\nExec=/usr/bin/ptx"),
                own(
                    "web.desktop",
                    "Name=Mail\nExec=chromium --app-id=x\nStartupWMClass=crx_x",
                ),
            ],
        );
        let of = |classes: &[&str], program| of_window(&all, classes, program).map(|e| &*e.path);
        assert_eq!(
            of(&["thunar", "Thunar"], "/usr/bin/thunar"),
            Some("/usr/share/applications/thunar.desktop")
        );
        assert_eq!(of(&["code", "Code"], "/usr/share/code/code"), None);
        assert!(
            of(&["crx_x"], "/usr/lib/chromium/chromium")
                .unwrap()
                .ends_with("web.desktop")
        );
        // What runs commands does so under another name too.
        assert!(choose(&all, "P").unwrap().is_terminal());
    }

    #[test]
    fn what_is_no_app_is_left_out() {
        for text in [
            "[Desktop Entry]\nType=Link\nName=X\nURL=https://example.org",
            "[Desktop Entry]\nType=Application\nName=X\nExec=x\nHidden=true",
            "[Desktop Entry]\nType=Application\nName=X",
            "",
        ] {
            assert_eq!(Entry::parse("/x.desktop", text, "en"), None, "{text}");
        }
    }
}
