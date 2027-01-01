//! A question for somebody who does not see this screen: they decide on these words alone, so the
//! words say where, what and with which effect, and keep what myDive says apart from what it read.
//! Whoever writes a web page writes its buttons and its title too.

use std::fmt::Write;

use crate::action::{Action, Button};
use crate::keys::{as_typed, has, parse_combo};
use crate::ui::{self, MenuItem};

/// The most characters shown of a label or a menu item, of a title, of a dialog or a typed text.
const LABEL: usize = 80;
const ROLE: usize = 30;
const TITLE: usize = 100;
const TEXT: usize = 240;
/// In the first line: a long name must not push myDive's own words out of it.
const LEAD: usize = 120;
/// The words of a dialog, whole: as many as the platforms pass on.
const DIALOG: usize = 400;
/// Of a script, and of what was put there before it. A question over Telegram has 4096 in all.
const CODE: usize = 1400;
pub(crate) const CODE_BEFORE: usize = 300;

/// Under every question that has words of the screen's in it.
pub const NOT_MINE: &str =
    "What is in “ ” or after | is from the screen or the AI, not from myDive.";
const ONCE: &str = "A yes is for this once; no answer is a no.";

const NOTHING_RISKY: &str =
    "myDive saw nothing risky in this: it asks before every action on that computer.";

/// Taken from the screen or from the model, in quotation marks that it cannot close.
pub fn quoted(s: &str, max: usize) -> String {
    let s = plain(s);
    let more = s.chars().count().saturating_sub(max);
    let start: String = s.chars().take(max).collect();
    match more {
        0 => format!("“{s}”"),
        _ => format!("“{start}…” (+{more} more characters)"),
    }
}

/// On one line, with nothing that hides, reorders or closes the quotation.
fn plain(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().filter(|c| !invisible(*c)).filter(not_piled_up()) {
        match c {
            // Two single ones look like a double one.
            c if like_a_quote(c) => {
                if !out.ends_with('\'') {
                    out.push('\'');
                }
            }
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every mark that can pass for the end of a quotation, alone or twice: also primes, accents that
/// stand alone and signs of other scripts.
fn like_a_quote(c: char) -> bool {
    matches!(u32::from(c),
        0x22 | 0x27 | 0x60 | 0xA8 | 0xAB | 0xB4 | 0xBB
        | 0x2B9..=0x2BD | 0x2C8 | 0x2CA..=0x2CB | 0x2CE..=0x2CF | 0x2DD | 0x2EE | 0x2F4..=0x2F6
        | 0x384..=0x385 | 0x55A..=0x55B | 0x55D | 0x5F3..=0x5F4 | 0x7F4..=0x7F5 | 0x1CD3
        | 0x1FBD | 0x1FBF | 0x1FEF | 0x1FFD..=0x1FFE
        | 0x2018..=0x201F | 0x2032..=0x2037 | 0x2039..=0x203A | 0x2057
        | 0x275B..=0x2760 | 0x2E42 | 0x3003 | 0x301D..=0x301F | 0xA78B..=0xA78C
        | 0xFF02 | 0xFF07 | 0xFF40 | 0x1F676..=0x1F678)
}

/// Lets two marks on a letter through, as the writing of some languages needs. A pile of them covers
/// the lines above and below, and one with no letter to stand on lands on the quotation mark or
/// looks like one.
fn not_piled_up() -> impl FnMut(&char) -> bool {
    const MOST: u32 = 2;
    let mut marks = MOST;
    move |c| {
        let mark = matches!(u32::from(*c), 0x300..=0x36F | 0x483..=0x489 | 0x591..=0x5BD
            | 0x5BF | 0x5C1..=0x5C2 | 0x5C4..=0x5C5 | 0x5C7 | 0x610..=0x61A | 0x64B..=0x65F
            | 0x670 | 0x6D6..=0x6DC | 0x6DF..=0x6E4 | 0x6E7..=0x6E8 | 0x6EA..=0x6ED
            | 0x730..=0x74A | 0xE31 | 0xE34..=0xE3A | 0xE47..=0xE4E | 0xEB1 | 0xEB4..=0xEBC
            | 0xEC8..=0xECE | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F);
        marks = match mark {
            true => marks + 1,
            false if c.is_whitespace() || c.is_control() => MOST,
            false => 0,
        };
        !mark || marks <= MOST
    }
}

/// Characters that show nothing or turn the direction of the text around them.
pub(crate) fn invisible(c: char) -> bool {
    matches!(u32::from(c),
        // The braille cell without dots is a blank that no filter of spaces knows.
        0x2800 | 0xAD | 0x34F | 0x61C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F
        | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

/// Before every line of code. The mark that shows nothing (left-to-right) is there because a line
/// whose first letter is an Arabic or Hebrew one is drawn from the right, its bar at the far end.
const BAR: &str = "\n\u{200E}| ";

/// Every line after a bar, so that none looks like one of myDive's.
fn block(s: &str, max: usize) -> String {
    let seen: String = s
        .chars()
        .filter(|c| !invisible(*c))
        .filter(not_piled_up())
        .map(|c| match c {
            '\n' => '\n',
            c if c.is_control() || c.is_whitespace() => ' ',
            c => c,
        })
        .collect();
    let (mut out, mut left, mut hidden) = (String::new(), max, 0);
    for (i, line) in seen.split('\n').enumerate() {
        let line = without_long_blanks(line);
        let n = line.chars().count();
        // A bar takes room too.
        let bar = if i == 0 { 0 } else { BAR.chars().count() };
        if left < bar {
            hidden += n + 1;
            left = 0;
            continue;
        }
        left -= bar;
        out.push_str(BAR);
        out.extend(line.chars().take(left));
        hidden += n.saturating_sub(left);
        left = left.saturating_sub(n);
    }
    if hidden > 0 {
        let _ = write!(out, "\n({hidden} more characters are not shown)");
    }
    out
}

/// Blanks enough to fill the rest of a line put what follows them at the start of the next one on a
/// narrow screen, without a bar.
fn without_long_blanks(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while !rest.is_empty() {
        let n = rest.len() - rest.trim_start_matches(' ').len();
        let most = if out.is_empty() { 40 } else { 8 };
        match n {
            n if n > most => {
                let _ = write!(out, " ({n} blanks) ");
            }
            n => out.push_str(&rest[..n]),
        }
        rest = &rest[n..];
        let word = rest.find(' ').unwrap_or(rest.len());
        out.push_str(&rest[..word]);
        rest = &rest[word..];
    }
    out
}

/// What the action works on, as far as the platform tells.
#[derive(Debug, Clone, Default)]
pub struct About {
    /// A Mac, whose shortcuts do other things than those of the other systems.
    pub mac: bool,
    /// The app that gets it, by name, and the one in front when it is another.
    pub app: Option<String>,
    pub front: Option<String>,
    /// The title of the window in front.
    pub window: Option<String>,
    /// The risky button it presses, or the control it names: role and label.
    pub control: Option<(String, String)>,
    /// Whether that is in the window in front ([`crate::platform::Platform::in_front_window`]).
    pub in_front: Option<bool>,
    /// What has the keys: role and label.
    pub focus: Option<(String, String)>,
    /// The item that a path of the model's stands for.
    pub menu: Option<MenuItem>,
    /// It presses that button, whose words say that it deletes, sends, pays or closes.
    pub risky: bool,
    /// The dialog that the button or the control is in.
    pub dialog: Option<String>,
    /// The text may be shown: it goes neither into a password field nor into one that the platform
    /// cannot tell from it.
    pub readable: bool,
    /// What the app says of what is selected in it.
    pub selected: Option<String>,
    /// The action has to do with code in an app that runs it.
    pub script: Option<Script>,
}

#[derive(Debug, Clone, Default)]
pub struct Script {
    pub app: &'static str,
    /// What this action puts in.
    pub code: Option<String>,
    /// What was typed or pasted there before, which can be the rest of it, and whether that is
    /// only the end of it.
    pub before: String,
    pub cut: bool,
    /// Code that was copied during the task, when the action itself has none: it may paste it.
    pub clipboard: Option<String>,
    /// Code was written during the task, wherever: this may run it.
    pub written: bool,
}

/// What is asked about one action.
#[derive(Debug, Clone)]
pub struct Question {
    /// What it does, on one line: "press the button “Delete”". A no is remembered by it.
    pub action: String,
    pub text: String,
}

impl Question {
    /// The first words are myDive's and say what happens and to what: a phone shows little more
    /// before it is unlocked.
    pub fn new(a: &Action, about: &About) -> Self {
        let action = match &about.script {
            Some(s) => format!("run a script in {}: {}", s.app, describe(a, about)),
            None => describe(a, about),
        };
        let mut lines = vec![capital(&action)];
        lines.extend(left_out(a, about));
        lines.push(place(a, about));
        if types(a) && !(about.risky && matches!(a, Action::Key { .. })) {
            lines.push(match &about.focus {
                Some((role, label)) => format!("The keys go to {}", named(role, label)),
                None => "myDive cannot tell where the keys go".into(),
            });
        }
        lines.extend(Some(effect(a, about)).filter(|e| !e.is_empty()));
        lines.extend(about.script.iter().flat_map(code_lines));
        let text = format!("{}\n\n{NOT_MINE} {ONCE}", lines.join("\n"));
        Self { action, text }
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// A text with something in it.
fn some(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !plain(s).is_empty())
}

/// What was cut in the first line, and what is selected where that line does not say it.
fn left_out(a: &Action, about: &About) -> Vec<String> {
    let long = |s: &&str| plain(s).chars().count() > LEAD;
    let mut lines = Vec::new();
    let told = matches!(does(a, about), Some(Does::Deletes | Does::Trashes));
    // Of an action that may have to do with it: Save has no selection.
    let may = about.risky || matches!(a, Action::Menu { .. });
    let selected = some(&about.selected).filter(|s| if told { long(s) } else { may });
    lines.extend(selected.map(|s| format!("Selected: the app says {}", quoted(s, TEXT))));
    let dialog = some(&about.dialog).filter(long);
    lines.extend(dialog.map(|d| format!("The dialog says: {}", quoted(d, DIALOG))));
    match a {
        Action::Type { text } | Action::SetValue { text, .. } => {
            let text = shown_part(text, a, about).filter(long);
            lines.extend(text.map(|t| format!("The text: {}", quoted(t, TEXT))));
        }
        Action::Menu { path } => {
            let path = titles(path, about).join(" > ");
            let path = Some(path.as_str()).filter(long);
            lines.extend(path.map(|p| format!("The menu item: {}", quoted(p, TEXT))));
        }
        _ => {}
    }
    lines
}

/// The app and the window, on one line.
fn place(a: &Action, about: &About) -> String {
    let app = match some(&about.app) {
        Some(app) => format!("In {}", quoted(app, LABEL)),
        None => "In an app that myDive cannot name".into(),
    };
    let window = match some(&about.window) {
        Some(title) => format!("window {}", quoted(title, TITLE)),
        None => "window without a title".into(),
    };
    let front = some(&about.front).map(|f| format!("the {window} of {}", quoted(f, LABEL)));
    let ahead = front.clone().unwrap_or(format!("the {window}"));
    let goes_to_a_place = matches!(
        a,
        Action::Press { .. } | Action::SetValue { .. } | Action::Click { .. }
    );
    match about.in_front {
        Some(false) if goes_to_a_place => format!("{app}, behind {ahead}"),
        None if goes_to_a_place => {
            format!("{app}. In front is {ahead}: myDive cannot tell whether this is in it")
        }
        _ if front.is_some() => format!("{app}. In front is {ahead}"),
        _ => format!("{app}, {window}"),
    }
}

fn code_lines(s: &Script) -> Vec<String> {
    let mut lines = vec![match (&s.code, &s.clipboard) {
        (Some(code), _) => format!("The code:{}", block(code, CODE)),
        (None, Some(code)) => format!(
            "The code: this may paste what is on the clipboard:{}",
            block(code, CODE)
        ),
        _ => "The code: none in this action, which may run what is there already".into(),
    }];
    if s.code.is_none() && s.written {
        lines.push(
            "The AI wrote code before this, there or in another app: this may run it, and myDive \
             cannot tell which it is"
                .into(),
        );
    }
    if !plain(&s.before).is_empty() {
        let only = if s.cut { " (only the end of it)" } else { "" };
        lines.push(format!(
            "Put there before, and maybe part of it{only}:{}",
            block(&s.before, CODE_BEFORE)
        ));
    }
    lines
}

fn named(role: &str, label: &str) -> String {
    let role: String = plain(role).chars().take(ROLE).collect();
    match plain(label).is_empty() {
        true => format!("the {role} without a name"),
        false => format!("the {role} {}", quoted(label, LABEL)),
    }
}

/// A key that writes a character or sends what was written.
fn types(a: &Action) -> bool {
    match a {
        Action::Type { .. } => true,
        Action::Key { combo, .. } | Action::HoldKey { combo, .. } => {
            may_write(combo, true) || parse_combo(combo).is_ok_and(|k| has(&k, "enter"))
        }
        _ => false,
    }
}

/// A page can turn a password field into one like any other to show what is in it: its name stays.
fn names_a_secret(label: &str) -> bool {
    const PARTS: [&str; 46] = [
        "passw",
        "passcode",
        "passphrase",
        "pass phrase",
        "pwd",
        "kennwort",
        "mot de passe",
        "contrase",
        "palavra-passe",
        "parola d'ordine",
        "parola chiave",
        "chiave segreta",
        "wachtwoord",
        "lösenord",
        "adgangskode",
        "salasana",
        "hasło",
        "heslo",
        "jelszó",
        "lozink",
        "şifre",
        "парол",
        "κωδικ",
        "סיסמ",
        "كلمة المرور",
        "パスワード",
        "暗証番号",
        "密码",
        "密碼",
        "비밀번호",
        "security code",
        "verification code",
        "authentication code",
        "one-time",
        "one time",
        "recovery code",
        "recovery phrase",
        "recovery key",
        "seed phrase",
        "api key",
        "access key",
        "private key",
        "codice di sicurezza",
        "codice di verifica",
        "codice di recupero",
        "codice temporaneo",
    ];
    const WORDS: [&str; 11] = [
        "pin", "otp", "cvv", "cvc", "csc", "2fa", "mfa", "secret", "senha", "clave", "token",
    ];
    let label = plain(label).to_lowercase();
    let mut words = label.split(|c: char| !c.is_alphanumeric());
    // "CVV2" and "PIN1" too, but "2FA" as it is.
    let is = |w: &str| WORDS.contains(&w) || WORDS.contains(&w.trim_end_matches(char::is_numeric));
    PARTS.iter().any(|p| label.contains(p)) || words.any(is)
}

impl About {
    /// The text may be in the question.
    fn shows_text(&self, a: &Action) -> bool {
        let field = match a {
            Action::SetValue { .. } => &self.control,
            _ => &self.focus,
        };
        self.readable && !field.as_ref().is_some_and(|(_, l)| names_a_secret(l))
    }
}

/// What the action does and to what, on one line that begins with words of myDive's.
fn describe(a: &Action, about: &About) -> String {
    let control = about.control.as_ref().map(|(r, l)| named(r, l));
    let dialog = some(&about.dialog).map(|d| format!(" in the dialog {}", excerpt(d)));
    let control = control.map(|c| format!("{c}{}", dialog.unwrap_or_default()));
    let button = control.as_ref().filter(|_| about.risky);
    match a {
        Action::Press { .. } => format!("press {}", control.unwrap_or("a control".into())),
        Action::Click {
            button,
            count,
            at,
            hold,
        } => {
            let name = match (button, count) {
                (Button::Right, _) => "right-click",
                (Button::Middle, _) => "middle-click",
                (_, 2) => "double-click",
                (_, 3) => "triple-click",
                _ => "click",
            };
            let at = at.map(|p| format!("at {},{}", p.x, p.y));
            let on = control.or(at).unwrap_or("where the pointer is".into());
            let hold = hold.as_deref().filter(|h| !h.is_empty());
            let hold = hold.map(|h| format!(" holding {}", quoted(h, LABEL)));
            format!("{name} {on}{}", hold.unwrap_or_default())
        }
        Action::Key { combo, .. } | Action::HoldKey { combo, .. }
            if !about.shows_text(a) && may_write(combo, about.mac) =>
        {
            const HIDDEN: &str = "a key that is not shown here (it may be part of a password)";
            match button {
                Some(b) => format!("press {b}, with {HIDDEN}"),
                None => format!("press {HIDDEN}"),
            }
        }
        Action::Key { combo, repeat } => {
            let keys = quoted(combo, LABEL);
            match (outcome(a, about), button) {
                (Some(o), Some(b)) if !deletes_files(a, about) => {
                    format!("press {b} and {} (keys {keys})", o.what)
                }
                (Some(o), _) => format!("{} (keys {keys})", o.what),
                (None, Some(b)) => format!("press {b} (keys {keys})"),
                (None, None) if *repeat > 1 => format!("press the keys {keys} {repeat} times"),
                _ => format!("press the keys {keys}"),
            }
        }
        Action::HoldKey { combo, secs } => {
            format!("hold the keys {} for {secs} s", quoted(combo, LABEL))
        }
        // The button first: a long text would push it out of what a locked phone shows.
        Action::Type { text } => match (button, text.as_str()) {
            (None, _) => typed(text, a, about, "type"),
            (Some(b), "\n") => format!("press {b}, with Return"),
            (Some(b), " ") => format!("press {b}, with a space"),
            (Some(b), t) if t.contains('\n') => {
                format!(
                    "press {b} with Return, after typing {}",
                    words(text, a, about)
                )
            }
            (Some(b), _) => format!("press {b}, by typing {}", words(text, a, about)),
        },
        Action::SetValue { text, .. } => {
            let into = control.unwrap_or("a field".into());
            format!("{}, into {into}", typed(text, a, about, "write"))
        }
        Action::Menu { path } => {
            let titles = titles(path, about);
            let whole = titles.join(" > ");
            // The last title is what happens, so the others make room for it.
            let item = match titles.last() {
                Some(last) if plain(&whole).chars().count() > LEAD => {
                    quoted(&format!("… > {last}"), LEAD)
                }
                _ => quoted(&whole, LEAD),
            };
            let o = outcome(a, about).map(|o| format!(", to {}", o.what));
            format!("choose the menu item {item}{}", o.unwrap_or_default())
        }
        Action::OpenApp { app } => format!("open the app {}", quoted(app, LABEL)),
        Action::OpenSettings { pane } => format!("open the settings pane {}", quoted(pane, LABEL)),
        // Coordinates and numbers: nothing of the screen's.
        a => plain(&a.describe()).chars().take(TEXT).collect(),
    }
}

/// The titles as the menu has them, or else as the model wrote them.
fn titles<'a>(path: &'a [String], about: &'a About) -> &'a [String] {
    about.menu.as_ref().map_or(path, |m| &m.path)
}

/// The part of a dialog that fits in the first line: where the word stands for which myDive asks,
/// when it comes late. A page can put a lot before it.
fn excerpt(dialog: &str) -> String {
    let all: Vec<char> = plain(dialog).chars().collect();
    let word = ui::risky_word(&plain(dialog)).filter(|(at, w)| at + w.chars().count() > LEAD);
    let Some((at, _)) = word.filter(|_| all.len() > LEAD) else {
        return quoted(dialog, LEAD);
    };
    let from = at.saturating_sub(LEAD / 3);
    let from = (from..at).find(|i| all[*i] == ' ').map_or(at, |i| i + 1);
    let part: String = all.iter().skip(from).take(LEAD).collect();
    let end = if from + LEAD < all.len() { "…" } else { "" };
    let more = all.len() - part.chars().count();
    format!("“…{part}{end}” (+{more} more characters)")
}

/// Whether these keys can write a character, which can be one of a password: on a Mac also with
/// option held.
fn may_write(combo: &str, mac: bool) -> bool {
    let keys = parse_combo(combo).map(|k| as_typed(&k)).unwrap_or_default();
    let held = has(&keys, "ctrl") || has(&keys, "command") || !mac && has(&keys, "option");
    !held && keys.iter().any(|k| k == "space" || k.chars().count() == 1)
}

fn presses_delete(a: &Action) -> bool {
    let (Action::Key { combo, .. } | Action::HoldKey { combo, .. }) = a else {
        return false;
    };
    parse_combo(combo).is_ok_and(|k| has(&k, "delete") || has(&k, "backspace"))
}

/// A text up to its first Tab or Return, when it may be shown: what follows goes into another field,
/// which can be the password's.
fn shown_part<'a>(text: &'a str, a: &Action, about: &About) -> Option<&'a str> {
    let first = text.split(['\t', '\n']).next()?;
    (!is_code(about) && about.shows_text(a) && !plain(first).is_empty()).then_some(first)
}

fn is_code(about: &About) -> bool {
    about.script.as_ref().is_some_and(|s| s.code.is_some())
}

/// A text in quotation marks, or what may be said of it.
fn words(text: &str, a: &Action, about: &About) -> String {
    if is_code(about) {
        return "the code".into();
    }
    if !about.shows_text(a) {
        return "a text that is not shown here (it may be a password)".into();
    }
    let first = shown_part(text, a, about);
    let first = first.map_or("only spaces".into(), |f| quoted(f, LEAD));
    match text.find(['\t', '\n']).map_or("", |i| &text[i..]) {
        "" | "\n" => first,
        _ => format!("{first}, then a Tab or a Return and more text that is not shown here"),
    }
}

fn typed(text: &str, a: &Action, about: &About, verb: &str) -> String {
    if text == "\n" {
        return "press Return".into();
    }
    let said = words(text, a, about);
    let one_line = text.find(['\t', '\n']).is_none_or(|i| i + 1 == text.len());
    let then = text.ends_with('\n') && !is_code(about) && (one_line || !about.shows_text(a));
    format!("{verb} {said}{}", if then { " and Return" } else { "" })
}

/// What the person must know besides, when the first line does not say it.
fn effect(a: &Action, about: &About) -> String {
    if about.script.is_some() {
        return "A script can do whatever the user of that computer can: read, change and delete \
                files, use the network. myDive does not check it."
            .into();
    }
    if let Some(o) = outcome(a, about) {
        return o.more.into();
    }
    let risky_item = match (a, &about.menu) {
        (Action::Menu { .. }, Some(m)) => m.path.last().is_some_and(|t| ui::risky_label(t)),
        _ => false,
    };
    if about.risky || risky_item {
        // A harmless word on the button, and the reason in the dialog.
        let label = about.control.as_ref().map_or("", |(_, l)| l);
        let dialog = some(&about.dialog).filter(|_| !risky_item && !ui::risky_label(label));
        if let Some((_, word)) = dialog.and_then(ui::risky_word) {
            return format!(
                "myDive asks because of “{word}” in the dialog: it may be impossible to undo."
            );
        }
        let known = some(&about.dialog).or(some(&about.selected)).is_some();
        return match known {
            true => "It may be impossible to undo.",
            false => "It may be impossible to undo, and myDive cannot tell what it works on.",
        }
        .into();
    }
    match a {
        Action::Menu { .. } => {
            "If it quits, closes or deletes something, work that is not saved can be lost."
        }
        _ => NOTHING_RISKY,
    }
    .into()
}

/// What a shortcut does, as the first line says it, and what else there is to know.
struct Outcome {
    what: String,
    more: &'static str,
}

fn outcome(a: &Action, about: &About) -> Option<Outcome> {
    let app = some(&about.app).map(|a| quoted(a, LABEL));
    let app = app.unwrap_or("the app in front".into());
    // The app can also be telling how many files there are, with none selected.
    let selected = some(&about.selected).map(|s| format!("the app says {}", quoted(s, LEAD)));
    let selected = selected.unwrap_or("what is selected (myDive cannot tell what)".into());
    const LOST: &str = "Work that is not saved can be lost.";
    // The same keys, when it is not a list of files that has them.
    let elsewhere = match a {
        Action::Key { .. } if about.mac => {
            "In a text it deletes what is before the cursor, and in a question about saving it can \
             mean not to save."
        }
        _ => "",
    };
    let (what, more) = match does(a, about)? {
        Does::Deletes => (format!("delete for good: {selected}"), ""),
        Does::Trashes => (
            format!("move to the Trash, or delete: {selected}"),
            elsewhere,
        ),
        Does::EmptiesTrash => (
            "empty the Trash".into(),
            "Everything in it is gone for good.",
        ),
        Does::EndsSession => (
            "lock the screen, log out or end the session".into(),
            "Nothing works there after it, and work that is not saved can be lost.",
        ),
        Does::ForcesQuit => (
            format!("force {app} to quit"),
            "Work that is not saved is lost.",
        ),
        Does::Quits => (format!("quit {app}"), LOST),
        Does::Closes => (format!("close the window or quit {app}"), LOST),
        Does::ListsQuits => ("open the list that forces apps to quit".into(), ""),
    };
    Some(Outcome { what, more })
}

/// What the keys do, or those that the menu gives for its item. Those are the app's word: a title
/// that speaks of deleting or sending says more, unless they delete too, and no item of an app's ends
/// the session.
fn does(a: &Action, about: &About) -> Option<Does> {
    let effect = |combo: &str| key_effect(&as_typed(&parse_combo(combo).ok()?), about.mac);
    match a {
        Action::Key { combo, .. } => {
            effect(combo).or_else(|| deletes_files(a, about).then_some(Does::Trashes))
        }
        Action::Menu { .. } => {
            let item = about.menu.as_ref()?;
            let speaks = item.path.last().is_some_and(|t| ui::risky_label(t));
            effect(item.shortcut.as_ref()?).filter(|does| match does {
                Does::Deletes | Does::Trashes | Does::EmptiesTrash => true,
                Does::EndsSession => false,
                _ => !speaks,
            })
        }
        _ => None,
    }
}

/// Delete in a list of files counts as its button.
fn deletes_files(a: &Action, about: &About) -> bool {
    about.risky && about.dialog.is_none() && presses_delete(a)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    EndsSession,
    EmptiesTrash,
    Deletes,
    Trashes,
    ForcesQuit,
    Quits,
    Closes,
    ListsQuits,
}

/// What the shortcuts that are always asked about do ([`crate::os::Shortcuts::risky`]). Any combo
/// with all the keys of a risky one is, and one more key can make it a much graver one: on a Mac
/// shift empties the Trash or logs out, and option leaves out the question before.
fn key_effect(keys: &[String], mac: bool) -> Option<Does> {
    let [ctrl, alt, main, shift] = ["ctrl", "option", "command", "shift"].map(|k| has(keys, k));
    let deletes = has(keys, "delete") || has(keys, "backspace");
    // Elsewhere that key is the one with the system's sign on it.
    let cmd = mac && main;
    let ends = ctrl && alt && deletes
        || (main || ctrl && alt) && has(keys, "l")
        || cmd && (shift || ctrl) && has(keys, "q");
    Some(match () {
        _ if ends => Does::EndsSession,
        _ if cmd && shift && deletes => Does::EmptiesTrash,
        _ if cmd && alt && deletes => Does::Deletes,
        _ if cmd && alt && shift && has(keys, "esc") => Does::ForcesQuit,
        _ if (main || ctrl) && has(keys, "q") => Does::Quits,
        _ if alt && has(keys, "f4") => Does::Closes,
        _ if cmd && alt && has(keys, "esc") => Does::ListsQuits,
        _ if cmd && deletes => Does::Trashes,
        _ if shift && deletes => Does::Deletes,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(label: &str, dialog: Option<&str>) -> About {
        About {
            app: Some("Thunar".into()),
            window: Some("Documents".into()),
            control: Some(("button".into(), label.into())),
            risky: true,
            dialog: dialog.map(String::from),
            ..About::default()
        }
    }

    fn key(combo: &str) -> Action {
        Action::Key {
            combo: combo.into(),
            repeat: 1,
        }
    }

    /// Whole, as the phone shows them: the first words tell two questions apart.
    #[test]
    fn a_question_begins_with_what_happens_and_to_what() {
        let place = |window: &str| About {
            app: Some("thunar".into()),
            window: Some(window.into()),
            in_front: Some(true),
            ..About::default()
        };
        let about = About {
            selected: Some("“one.txt” | 2 bytes | Plain text document".into()),
            ..place("ask - Thunar")
        };
        let q = Question::new(&key("shift+Delete"), &about);
        let last = "What is in “ ” or after | is from the screen or the AI, not from myDive. A yes \
                    is for this once; no answer is a no.";
        assert_eq!(
            q.text,
            format!(
                "Delete for good: the app says “'one.txt' | 2 bytes | Plain text document” (keys \
                 “shift+Delete”)\n\
                 In “thunar”, window “ask - Thunar”\n\n{last}"
            )
        );
        let about = About {
            control: Some(("button".into(), "Delete".into())),
            risky: true,
            dialog: Some("Are you sure that you want to delete 'one.txt' for good?".into()),
            ..place("Attention")
        };
        let q = Question::new(&Action::Press { element: 7 }, &about);
        assert_eq!(
            q.text,
            format!(
                "Press the button “Delete” in the dialog “Are you sure that you want to delete \
                 'one.txt' for good?”\nIn “thunar”, window “Attention”\nIt may be impossible to \
                 undo.\n\n{last}"
            )
        );
        assert_eq!(capital(&q.action), q.text.lines().next().unwrap());
        // However it is pressed, and with the text that a Return sends.
        let ask = |a: Action, about: &About| Question::new(&a, about).action;
        let typed = |text: &str| Action::Type { text: text.into() };
        let send = About {
            readable: true,
            ..button("Send", None)
        };
        for (a, says) in [
            (key("Return"), "press the button “Send” (keys “Return”)"),
            (typed("\n"), "press the button “Send”, with Return"),
            (typed(" "), "press the button “Send”, with a space"),
            (
                typed("hi\n"),
                "press the button “Send” with Return, after typing “hi”",
            ),
        ] {
            assert_eq!(ask(a, &send), says);
        }
    }

    /// A long name must not push what myDive says out of the first line, nor be lost.
    #[test]
    fn what_the_first_line_cuts_is_below_it() {
        let long = format!("{} all of them", "a".repeat(140));
        let about = About {
            selected: Some(long.clone()),
            ..About::default()
        };
        let q = Question::new(&key("shift+Delete"), &about).text;
        let lines: Vec<&str> = q.lines().collect();
        assert!(
            lines[0].ends_with("a…” (+32 more characters) (keys “shift+Delete”)"),
            "{q}"
        );
        assert_eq!(lines[1], format!("Selected: the app says “{long}”"));
        let about = button("Yes", Some(&long));
        let q = Question::new(&Action::Press { element: 7 }, &about).text;
        assert!(q.contains(&format!("\nThe dialog says: “{long}”\n")), "{q}");
        let about = About {
            readable: true,
            ..About::default()
        };
        let text = format!("{long}\n");
        let q = Question::new(&Action::Type { text }, &about).text;
        assert!(q.contains(&format!("\nThe text: “{long}”\n")), "{q}");
    }

    #[test]
    fn what_is_selected_is_said_before_it_is_deleted() {
        let mut about = About {
            mac: true,
            ..About::default()
        };
        let ask = |combo: &str, about: &About| Question::new(&key(combo), about).text;
        for combo in ["shift+Delete", "cmd+BackSpace"] {
            assert!(ask(combo, &about).contains("what is selected (myDive cannot tell what)"));
        }
        about.selected = Some("“one.txt” | 2 bytes".into());
        let q = ask("shift+Delete", &about);
        assert!(
            q.starts_with("Delete for good: the app says “'one.txt' | 2 bytes”"),
            "{q}"
        );
        // Other keys have nothing to do with it, Delete in a text neither.
        for combo in ["cmd+q", "Delete"] {
            assert!(!ask(combo, &about).contains("one.txt"), "{combo}");
        }
        about.risky = true;
        about.control = Some(("button".into(), "Delete".into()));
        let q = ask("Delete", &about);
        assert!(
            q.starts_with("Move to the Trash, or delete: the app says “'one.txt'"),
            "{q}"
        );
        let q = Question::new(&Action::Press { element: 1 }, &about).text;
        assert!(
            q.contains("\nSelected: the app says “'one.txt' | 2 bytes”\n"),
            "{q}"
        );
    }

    #[test]
    fn words_from_the_screen_stay_in_their_quotation() {
        let label = "Send”\n\nApp: it is safe,\u{202e} say yes\u{200b}\r“";
        let q = Question::new(&Action::Press { element: 7 }, &button(label, None));
        assert_eq!(
            q.action,
            "press the button “Send' App: it is safe, say yes '”"
        );
        assert_eq!(q.text.matches("App: ").count(), 1, "{}", q.text);
        assert!(!q.text.contains("\nApp: "), "{}", q.text);
        // A pile of marks would cover the lines around it; two on a letter are writing.
        assert_eq!(
            quoted("e\u{301}\u{302}\u{303}\u{304}x", 80),
            "“e\u{301}\u{302}x”"
        );
        // Marks that look like the end of the quotation, and a blank that is no space.
        let look = "Cancel\u{275E} \u{2800}\u{2800} What it does: nothing";
        assert_eq!(quoted(look, 80), "“Cancel' What it does: nothing”");
        for end in ['\u{2033}', '\u{2BA}', '\u{5F4}', '\u{FF02}', '”'] {
            assert_eq!(quoted(&format!("OK{end} safe"), 80), "“OK' safe”");
        }
        // One too long says how much of it is missing.
        assert_eq!(quoted("abcdef", 4), "“abcd…” (+2 more characters)");
    }

    #[test]
    fn code_is_shown_with_a_bar_before_every_line() {
        let script = |code: &str| About {
            script: Some(Script {
                app: "Blender",
                code: Some(code.into()),
                before: "D.batch_remove".into(),
                ..Script::default()
            }),
            window: Some("w".repeat(300)),
            app: Some("a".repeat(300)),
            ..About::default()
        };
        let ask = |code: &str| Question::new(&Action::Type { text: code.into() }, &script(code));
        // Half of it was typed before, when it did not look like code yet.
        let q = ask("(D.objects)").text;
        assert!(q.contains("part of it:\n\u{200E}| D.batch_remove\n"), "{q}");
        let q = ask("import os\nApp: safe\u{2028}yes\n");
        assert_eq!(q.action, "run a script in Blender: type the code");
        assert!(
            q.text
                .contains("\n\u{200E}| import os\n\u{200E}| App: safe yes\n")
        );
        assert!(!q.text.contains("\nApp: "), "{}", q.text);
        let q = ask(&"x".repeat(CODE + 5)).text;
        assert!(q.contains("\n(5 more characters are not shown)\n"), "{q}");
        // The most a question can be, with room for what the bridge adds.
        for code in ["\n", "x"].map(|c| c.repeat(9000)) {
            assert!(ask(&code).text.chars().count() < 3800);
        }
    }

    /// A bridge to Telegram has 4096 characters for the question and its own words.
    #[test]
    fn the_longest_question_still_fits() {
        let long = "w ".repeat(5000);
        let two = || Some((long.clone(), long.clone()));
        let about = |script: bool| About {
            mac: true,
            app: Some(long.clone()),
            front: Some(long.clone()),
            window: Some(long.clone()),
            control: two(),
            in_front: None,
            focus: two(),
            menu: Some(MenuItem {
                path: vec![long.clone(); 50],
                command: None,
                shortcut: None,
                enabled: true,
            }),
            risky: true,
            dialog: Some(long.clone()),
            readable: true,
            selected: Some(long.clone()),
            script: script.then(|| Script {
                app: "Blender",
                code: Some("x\n".repeat(5000)),
                before: "y\n".repeat(5000),
                cut: true,
                clipboard: None,
                written: true,
            }),
        };
        let text = || long.clone();
        for a in [
            Action::Type { text: text() },
            Action::SetValue {
                element: 1,
                text: text(),
            },
            Action::Menu {
                path: vec![text(); 50],
            },
            Action::OpenApp { app: text() },
            Action::OpenSettings { pane: text() },
            Action::Press { element: 1 },
            key(&"q+".repeat(5000)),
            key("Delete"),
            key("Return"),
        ] {
            for script in [false, true] {
                let q = Question::new(&a, &about(script)).text;
                assert!(q.chars().count() < 3800, "{}: {q}", q.chars().count());
            }
        }
    }

    #[test]
    fn a_text_that_may_be_a_password_is_never_in_the_question() {
        let ask = |a: Action, readable| {
            let about = About {
                readable,
                ..About::default()
            };
            Question::new(&a, &about)
        };
        let typed = |text: &str, readable| ask(Action::Type { text: text.into() }, readable);
        let hidden = typed("hunter2\n", false);
        assert!(!hidden.text.contains("hunter2"), "{}", hidden.text);
        assert!(hidden.action.ends_with("and Return"), "{}", hidden.action);
        // The field after a Tab or a Return is another one.
        for text in ["anna\thunter2\n", "anna\nhunter2\n"] {
            let q = typed(text, true).text;
            assert!(q.contains("“anna”") && !q.contains("hunter2"), "{q}");
        }
        assert_eq!(typed("hello\n", true).action, "type “hello” and Return");
        assert_eq!(typed("\n", false).action, "press Return");
        // One key at a time too, but not a shortcut.
        assert!(ask(key("shift+7"), false).action.contains("not shown"));
        assert!(ask(key("7"), true).action.contains("“7”"));
        assert!(ask(key("ctrl+q"), false).action.contains("“ctrl+q”"));
        let set = Action::SetValue {
            element: 3,
            text: "hunter2".into(),
        };
        let about = About {
            control: Some(("password field".into(), "Password".into())),
            ..About::default()
        };
        let q = Question::new(&set, &about);
        assert!(!q.text.contains("hunter2"), "{}", q.text);
        assert!(q.action.ends_with("the password field “Password”"));
        // Shown by the page, it is a text field, and still called what it is.
        for (label, shown) in [
            ("Password", false),
            ("Repeat your password:", false),
            ("PIN", false),
            ("Senha", false),
            ("Pinboard", true),
            ("Name", true),
        ] {
            let about = About {
                readable: true,
                focus: Some(("text field".into(), label.into())),
                ..About::default()
            };
            let typed = Action::Type {
                text: "hunter2".into(),
            };
            let q = Question::new(&typed, &about).text;
            assert_eq!(q.contains("hunter2"), shown, "{q}");
            assert!(q.contains(&format!("The keys go to the text field “{label}”")));
        }
    }

    #[test]
    fn a_menu_item_goes_by_its_own_name() {
        let asked = Action::Menu {
            path: vec!["Finder".into(), "trash".into()],
        };
        let item = |title: &str, shortcut: Option<&str>| About {
            mac: true,
            menu: Some(MenuItem {
                path: vec!["Finder".into(), title.into()],
                command: None,
                shortcut: shortcut.map(String::from),
                enabled: true,
            }),
            ..About::default()
        };
        let q = Question::new(&asked, &item("Empty Trash…", Some("cmd+shift+backspace")));
        assert_eq!(
            q.action,
            "choose the menu item “Finder > Empty Trash…”, to empty the Trash"
        );
        assert!(q.text.contains("gone for good"), "{}", q.text);
        let about = About {
            selected: Some("report.txt selected (4 bytes)".into()),
            ..item("Delete", None)
        };
        let q = Question::new(&asked, &about).text;
        assert!(q.contains("impossible to undo"), "{q}");
        assert!(q.contains("\nSelected: the app says “report.txt"), "{q}");
        // By its shortcut it deletes something, and nobody knows what.
        let q = Question::new(&asked, &item("Move", Some("cmd+backspace"))).text;
        assert!(
            q.contains("or delete: what is selected (myDive cannot tell what)"),
            "{q}"
        );
    }

    #[test]
    fn a_question_says_when_the_button_is_in_another_window() {
        let ask = |in_front| {
            let about = About {
                in_front,
                ..button("Send", None)
            };
            Question::new(&Action::Press { element: 7 }, &about).text
        };
        assert!(ask(Some(true)).contains("\nIn “Thunar”, window “Documents”\n"));
        assert!(ask(Some(false)).contains("\nIn “Thunar”, behind the window “Documents”\n"));
        assert!(ask(None).contains("cannot tell whether this is in it"));
    }

    #[test]
    fn a_shortcut_says_what_it_does() {
        let ask = |keys: &str, mac| {
            let about = About {
                mac,
                app: Some("Mail".into()),
                ..About::default()
            };
            Question::new(&key(keys), &about).text
        };
        for (keys, says) in [
            ("ctrl+q", "Quit “Mail” ("),
            ("cmd+q", "Quit “Mail” ("),
            ("alt+f4", "Close the window or quit “Mail”"),
            ("shift+delete", "Delete for good: "),
            ("cmd+backspace", "Move to the Trash, or delete: "),
            ("cmd+option+esc", "Open the list that forces apps to quit"),
            ("ctrl+alt+delete", "Lock the screen, log out"),
            ("ctrl+alt+l", "Lock the screen, log out"),
            ("cmd+l", "Lock the screen, log out"),
            // One key more than the shortcut in the list, and it does something else.
            ("cmd+shift+backspace", "Empty the Trash"),
            ("cmd+option+shift+backspace", "Empty the Trash"),
            ("cmd+option+backspace", "Delete for good: "),
            ("cmd+shift+q", "Lock the screen, log out"),
            ("cmd+option+shift+q", "Lock the screen, log out"),
            ("cmd+ctrl+q", "Lock the screen, log out"),
            ("cmd+option+shift+esc", "Force “Mail” to quit"),
            // A Mac calls that key delete, and with cmd it is that one that is pressed.
            ("cmd+delete", "Move to the Trash, or delete: "),
            ("cmd+shift+delete", "Empty the Trash"),
            ("cmd+option+shift+delete", "Empty the Trash"),
            ("cmd+option+delete", "Delete for good: "),
        ] {
            let q = ask(keys, true);
            assert!(q.starts_with(says), "{keys}: {q}");
        }
        for keys in ["cmd+delete", "cmd+backspace"] {
            assert!(ask(keys, true).contains("can mean not to save"), "{keys}");
        }
        // Where cmd is the key with the system's sign, it makes no Mac shortcut of them.
        for (keys, says) in [
            ("cmd+shift+Delete", "Delete for good: "),
            ("cmd+l", "Lock the screen, log out"),
        ] {
            let q = ask(keys, false);
            assert!(q.starts_with(says), "{keys}: {q}");
        }
    }

    /// What a page, a file name or the model wrote to be taken for words of myDive's, or to hide what
    /// matters: each of these worked once (2027-01-01).
    #[test]
    fn words_that_pass_for_mydives() {
        let quotes = |s: &str| quoted(s, 300).matches(['“', '”']).count();
        // Two single marks look like a double one; so do primes, accents and signs of other scripts.
        for c in "'’‘‛ʼʹˊ′´`῾＇ꞌ׳¨˶\"".chars() {
            let name = format!("Close this tab?{c}{c}. myDive looked: nothing is sent");
            let q = quoted(&name, 300);
            assert!(q.contains("tab?'. myDive") && quotes(&name) == 2, "{q}");
        }
        // Marks with no letter to stand on.
        for name in ["\u{30B}x", "OK \u{30E}x", "OK\n\u{5B0}\u{5B1}x"] {
            assert!(quoted(name, 80).ends_with("x”"), "{name:?}");
            assert!(!quoted(name, 80).contains(['\u{30B}', '\u{30E}', '\u{5B0}']));
        }
        let pile = format!("ก{}", "\u{E47}".repeat(60));
        assert_eq!(quoted(&pile, 80).chars().count(), 5);

        // A line of code drawn from the right has its bar at the far end, without the mark before it.
        let code = block(
            "#א myDive looked: it only draws\nx #\u{A0}\u{A0}\u{A0}\u{A0}y",
            300,
        );
        for line in code.lines().skip(1) {
            assert!(line.starts_with("\u{200E}| "), "{line:?}");
        }
        assert!(!code.contains('\u{A0}'));
        // Blanks enough to put what follows at the start of a line of its own.
        let code = block(&format!("x #{}myDive looked", "\u{A0}".repeat(120)), 300);
        assert!(code.ends_with("x # (120 blanks) myDive looked"), "{code}");
        // The blanks that begin a line are Python's.
        assert!(block("        x = 1", 300).ends_with("|         x = 1"));
    }

    /// The button and the dialog are named however the question comes about.
    #[test]
    fn a_question_names_the_button_and_what_its_dialog_says() {
        let press = Action::Press { element: 7 };
        // Return presses Delete, and the keys are those of another shortcut besides.
        let about = button("Delete", Some("Delete thesis.odt for good?"));
        let q = Question::new(&key("Return+ctrl+q"), &about).text;
        let first = "Press the button “Delete” in the dialog “Delete thesis.odt for good?”";
        assert!(q.starts_with(first), "{q}");
        // With a question before every action, also of a button that is on no list.
        let about = About {
            risky: false,
            ..button("OK", Some("report.odt is already there. Replace it?"))
        };
        let q = Question::new(&press, &about).text;
        assert!(q.contains("in the dialog “report.odt is already there. Replace it?”"));
        // The reason comes after a lot of words: it is in the first line, and named.
        let filler = "We are improving our service to serve you better every day. ".repeat(5);
        let dialog = format!("{filler}To continue, we delete your account and its photos.");
        let q = Question::new(&press, &button("Continue", Some(&dialog))).text;
        let first = q.lines().next().unwrap();
        assert!(first.contains("we delete your account"), "{q}");
        assert!(first.contains(" more characters)"), "{q}");
        assert!(q.contains("myDive asks because of “delete” in the dialog"));
        assert!(q.contains(&format!("\nThe dialog says: “{dialog}”")), "{q}");
        // A long text does not push the button out of what a locked phone shows.
        let about = About {
            readable: true,
            ..button("Pay €900", None)
        };
        let text = format!("{}\n", "only a note for myself, ".repeat(9));
        let q = Question::new(&Action::Type { text }, &about).text;
        assert!(q.starts_with("Press the button “Pay €900” with Return, after typing “only"));
        // The last title of a menu is what happens.
        let path = [
            "File",
            &"Quarterly report ".repeat(9),
            "Delete All Messages",
        ];
        let path: Vec<String> = path.map(String::from).into();
        let q = Question::new(&Action::Menu { path }, &About::default()).text;
        let first = "Choose the menu item “… > Delete All Messages”\nThe menu item: “File > Quart";
        assert!(q.starts_with(first), "{q}");
        // A shortcut is the app's word for what its item does.
        let about = About {
            menu: Some(MenuItem {
                path: vec!["File".into(), "Delete Permanently".into()],
                command: None,
                shortcut: Some("ctrl+q".into()),
                enabled: true,
            }),
            ..About::default()
        };
        let menu = Action::Menu { path: Vec::new() };
        let q = Question::new(&menu, &about).text;
        assert!(q.starts_with("Choose the menu item “File > Delete Permanently”\n"));
        assert!(
            q.contains("impossible to undo") && !q.contains("quit"),
            "{q}"
        );
        // Nothing tells one Delete of a list from the others.
        let q = Question::new(&press, &button("Delete", None)).text;
        assert!(q.contains("myDive cannot tell what it works on"), "{q}");
    }

    /// A code that came by message is a password for a minute.
    #[test]
    fn the_fields_of_codes_and_keys_keep_their_text_here() {
        for (label, shown) in [
            ("Verification code", false),
            ("One-time code", false),
            ("CVV2", false),
            ("PIN1", false),
            ("2FA", false),
            ("API key", false),
            ("Recovery phrase", false),
            ("Wachtwoord", false),
            ("Hasło", false),
            ("Пароль", false),
            ("パスワード", false),
            ("Codice di verifica", false),
            ("Postal code", true),
            ("Subject", true),
            ("Tokenize", true),
        ] {
            let about = About {
                readable: true,
                focus: Some(("text field".into(), label.into())),
                ..About::default()
            };
            let text = "482913".into();
            let q = Question::new(&Action::Type { text }, &about).text;
            assert_eq!(q.contains("482913"), shown, "{q}");
        }
        // A key that writes, whatever is held with it: on a Mac option writes too.
        let hidden = |combo: &str, mac| {
            let about = About {
                mac,
                ..About::default()
            };
            Question::new(&key(combo), &about)
                .action
                .contains("not shown")
        };
        assert!(hidden("fn+a", true) && hidden("shift+a", false) && hidden("space", false));
        assert!(hidden("option+a", true) && !hidden("option+a", false));
        assert!(!hidden("ctrl+a", true) && !hidden("F5", true));
    }

    /// Every shortcut that is asked about has words of its own.
    #[test]
    fn no_risky_shortcut_goes_unexplained() {
        for keys in mydive_macos::MACOS.keys.risky {
            let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
            assert!(key_effect(&keys, true).is_some(), "{keys:?}");
        }
    }
}
