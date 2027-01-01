//! The front app's controls, read through the platform's accessibility API, as the model sees
//! them next to each screenshot: one line per control, `e101 button "Continue" @ (512,640)`.
//!
//! The model can then act on a control by its number (press, set_value) or on a menu item by
//! its path (menu), with no pixel to aim at. The agents that do this read the controls instead
//! of guessing them from pixels, and in Freeform the steps a pixel model failed (the shape in a
//! grid of icons, the fill colour) are a menu item and a text field (experiments section 52).
//! The screenshot stays: canvases and web pages show little to accessibility.

use crate::action::Point;
use crate::os::Os;

/// The first control's number: models counted lines and pressed one control off when numbers
/// started at 1 (axline, experiments section 52).
pub const FIRST_ID: u32 = 101;
/// The most controls listed: a window can hold thousands of rows.
pub const MAX_CONTROLS: usize = 150;
/// The longest label or value shown, in characters.
pub const TEXT_MAX: usize = 60;
/// Fewer labelled controls than this: the list says the screenshot is the better guide.
pub const SPARSE: usize = 5;

/// One control of the front app, in logical points.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub id: u32,
    /// Short role: button, checkbox, text field, menu item…
    pub role: String,
    pub label: String,
    pub value: Option<String>,
    /// disabled, checked, selected, focused…
    pub states: Vec<String>,
    /// Its centre in global logical points, when it has a frame.
    pub center: Option<(f64, f64)>,
}

/// The front app's focused window and the panels floating over it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UiView {
    pub app: String,
    pub window: String,
    pub controls: Vec<Control>,
    /// The menu bar's top-level titles, the app's own (the Apple menu left out).
    pub menus: Vec<String>,
    /// Controls found past MAX_CONTROLS.
    pub more: usize,
}

/// A menu item resolved from its path, before it is pressed: the executor asks before risky
/// ones.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    /// The titles as the menu has them, the path the model gave resolved.
    pub path: Vec<String>,
    /// The command behind it, when the platform tells (Cocoa: the action selector, terminate:).
    pub command: Option<String>,
    /// Its shortcut as a combo of canonical key names (cmd+q), when it has one.
    pub shortcut: Option<String>,
    pub enabled: bool,
}

/// Where an open window that is not on screen is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elsewhere {
    OtherDesktop,
    /// On a desktop in view and still not shown: minimised, or its app is hidden.
    Minimised,
}

/// An open window the screenshot does not show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherWindow {
    pub app: String,
    pub title: String,
    pub place: Elsewhere,
}

/// The most windows listed that are not on screen.
pub const MAX_ELSEWHERE: usize = 20;

/// The open windows the model cannot see, after the controls. `None` when there are none.
pub fn render_elsewhere(windows: &[OtherWindow], os: &Os) -> Option<String> {
    if windows.is_empty() {
        return None;
    }
    let mut out = vec![format!(
        "Open windows not on screen (to reach one: {}):",
        os.words.other_window
    )];
    for w in windows.iter().take(MAX_ELSEWHERE) {
        let place = match w.place {
            Elsewhere::OtherDesktop => "on another desktop",
            Elsewhere::Minimised => "minimised or hidden",
        };
        out.push(format!(
            "- {} — {:?}, {place}",
            clip(&w.app),
            clip(&w.title)
        ));
    }
    if windows.len() > MAX_ELSEWHERE {
        out.push(format!("(+{} more)", windows.len() - MAX_ELSEWHERE));
    }
    Some(out.join("\n"))
}

/// The lines the model reads after the screenshot. `to_model` converts a logical point into the
/// screenshot's pixels.
pub fn render(view: &UiView, to_model: &dyn Fn(f64, f64) -> Point) -> String {
    let mut out = vec![format!(
        "Controls of {} — {} (press or set_value them by number; menus by path):",
        view.app,
        if view.window.is_empty() {
            "no window"
        } else {
            &view.window
        }
    )];
    for c in &view.controls {
        let mut line = format!("e{} {}", c.id, c.role);
        if !c.label.is_empty() {
            line += &format!(" {:?}", clip(&c.label));
        }
        if let Some(v) = &c.value {
            line += &format!(" = {:?}", clip(v));
        }
        for s in &c.states {
            line += &format!(" [{s}]");
        }
        if let Some((x, y)) = c.center {
            let p = to_model(x, y);
            line += &format!(" @ ({},{})", p.x, p.y);
        }
        out.push(line);
    }
    if view.more > 0 {
        out.push(format!("(+{} more controls not listed)", view.more));
    }
    let labelled = view.controls.iter().filter(|c| !c.label.is_empty()).count();
    if labelled < SPARSE {
        out.push(
            "(few controls are readable here: a canvas, a document or a web page shows little to \
             accessibility; use the screenshot for the rest)"
                .into(),
        );
    }
    if !view.menus.is_empty() {
        out.push(format!("Menus: {}", view.menus.join(", ")));
    }
    out.join("\n")
}

fn clip(s: &str) -> String {
    let one_line: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::action::truncate(&one_line, TEXT_MAX)
}

/// The model's control reference: 107, "107", "e107" or "E107".
pub fn parse_id(s: &str) -> Option<u32> {
    let t = s.trim();
    let t = t.strip_prefix(['e', 'E']).unwrap_or(t);
    t.parse().ok()
}

/// How a button that deletes, sends or pays starts, in the two languages of myDive's interface.
/// Whole words, compared after [`label_words`]. A list and not a model: it holds whoever drives
/// the Mac, costs nothing, and only ever adds a question.
const RISKY_LABELS: [&str; 62] = [
    // Deletes, or loses unsaved work.
    "delete",
    "erase",
    "discard",
    "don't save",
    "move to trash",
    "move to the trash",
    "move to bin",
    "empty trash",
    "empty the trash",
    "empty bin",
    "empty recycle bin",
    "move to recycle bin",
    "elimina",
    "cancella",
    "svuota",
    "sposta nel cestino",
    "non salvare",
    "scarta",
    "close without saving",
    "quit without saving",
    "chiudi senza salvare",
    "esci senza salvare",
    // Starts a program the system does not trust, as a Linux file manager asks.
    "launch anyway",
    "run anyway",
    "run in terminal",
    "execute in terminal",
    "mark executable",
    "mark as secure and launch",
    "allow launching",
    "avvia comunque",
    "esegui comunque",
    "esegui nel terminale",
    // Sends or makes public.
    "send",
    "submit",
    "publish",
    "invia",
    "spedisci",
    "pubblica",
    // Pays.
    "pay",
    "buy",
    "purchase",
    "subscribe",
    "order now",
    "place order",
    "place your order",
    "confirm order",
    "confirm payment",
    "confirm purchase",
    "confirm and pay",
    "review and pay",
    "paga",
    "acquista",
    "compra",
    "abbonati",
    "ordina ora",
    "effettua ordine",
    "effettua l'ordine",
    "conferma ordine",
    "conferma l'ordine",
    "conferma pagamento",
    "conferma acquisto",
    "conferma e paga",
];

/// Labels that start like a risky one and are not: the order of shapes, clearing a field.
const HARMLESS_LABELS: [&str; 8] = [
    "send to back",
    "send back",
    "send backward",
    "send backwards",
    "cancella ricerca",
    "cancella testo",
    "cancella formattazione",
    "cancella filtri",
];

/// Lowercase words, punctuation and apostrophes as breaks: "Don’t Save…" is don, t, save.
fn label_words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// Whether a button with this label deletes, sends or pays, as far as its first words tell. A
/// sentence that has the word further on ("How to delete a file") does not.
pub fn risky_label(label: &str) -> bool {
    let words = label_words(label);
    // Alone it posts; "Post office" does not.
    if words == ["post"] {
        return true;
    }
    let starts = |list: &[&str]| list.iter().any(|p| words.starts_with(&label_words(p)));
    starts(&RISKY_LABELS) && !starts(&HARMLESS_LABELS)
}

/// Labels that say yes to whatever the dialog asks.
const AGREEING_LABELS: [&str; 12] = [
    "yes",
    "yes to all",
    "ok",
    "continue",
    "confirm",
    "proceed",
    "sì",
    "sì tutti",
    "sì a tutti",
    "continua",
    "conferma",
    "procedi",
];

/// Words of a question whose yes deletes, sends or pays.
const RISKY_WORDS: [&str; 20] = [
    "delete",
    "erase",
    "discard",
    "permanently",
    "uninstall",
    "format",
    "send",
    "publish",
    "pay",
    "purchase",
    "eliminare",
    "elimina",
    "cancellare",
    "definitivamente",
    "disinstallare",
    "formattare",
    "inviare",
    "pubblicare",
    "pagare",
    "acquistare",
];

/// The first word that makes [`risky_answer`] ask, and where it begins, in characters.
pub fn risky_word(text: &str) -> Option<(usize, String)> {
    let mut at = 0;
    for w in text.split(|c: char| !c.is_alphanumeric()) {
        let low = w.to_lowercase();
        if RISKY_WORDS.contains(&low.as_str()) {
            return Some((at, low));
        }
        at += w.chars().count() + 1;
    }
    None
}

/// Whether this button says yes to a question about deleting, sending or paying ("Are you sure you
/// want to permanently delete this file?" Yes): there the label alone is harmless.
pub fn risky_answer(label: &str, question: &str) -> bool {
    let label = label_words(label);
    AGREEING_LABELS.iter().any(|a| label == label_words(a))
        && label_words(question)
            .iter()
            .any(|w| RISKY_WORDS.contains(&w.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os::TEST_OS;

    #[test]
    fn a_label_that_deletes_sends_or_pays_is_risky_in_both_languages() {
        for l in [
            "Delete",
            "Delete…",
            "Don’t Save",
            "Don't Save",
            "Move to Trash",
            "Send",
            "Send Message",
            "Post",
            "Buy now",
            "Place your order",
            "Pay €12.00",
            "Elimina",
            "ELIMINA TUTTO",
            "Sposta nel Cestino",
            "Non salvare",
            "Invia",
            "🗑 Cancella evento",
            "Paga con carta",
            "Effettua l’ordine",
            "Conferma e paga",
        ] {
            assert!(risky_label(l), "{l}");
        }
        for l in [
            "",
            "Cancel",
            "Annulla",
            "Save",
            "Salva",
            "OK",
            "Sender",
            "Payments",
            "Buyer",
            "Post office",
            "Ordina",
            "Send to Back",
            "Send Backward",
            "Cancella ricerca",
            "How to delete a file",
            "Eliminati di recente",
        ] {
            assert!(!risky_label(l), "{l}");
        }
    }

    fn control(id: u32, role: &str, label: &str) -> Control {
        Control {
            id,
            role: role.into(),
            label: label.into(),
            value: None,
            states: Vec::new(),
            center: None,
        }
    }

    #[test]
    fn controls_render_one_line_each_in_screenshot_pixels() {
        let mut fill = control(102, "color well", "Fill");
        fill.value = Some("rgb 0.2 0.78 0.35 1".into());
        fill.center = Some((200.0, 100.0));
        let mut bold = control(103, "checkbox", "Bold");
        bold.states = vec!["checked".into()];
        let view = UiView {
            app: "Freeform".into(),
            window: "Untitled".into(),
            controls: vec![
                control(101, "button", "Continue"),
                fill,
                bold,
                control(104, "button", "Zoom in"),
                control(105, "text field", "hex"),
            ],
            menus: vec!["Freeform".into(), "File".into(), "Insert".into()],
            more: 0,
        };
        let half = |x: f64, y: f64| Point::new((x / 2.0) as i32, (y / 2.0) as i32);
        let text = render(&view, &half);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("Controls of Freeform — Untitled"));
        assert_eq!(lines[1], "e101 button \"Continue\"");
        assert_eq!(
            lines[2],
            "e102 color well \"Fill\" = \"rgb 0.2 0.78 0.35 1\" @ (100,50)"
        );
        assert_eq!(lines[3], "e103 checkbox \"Bold\" [checked]");
        assert_eq!(*lines.last().unwrap(), "Menus: Freeform, File, Insert");
        assert!(!text.contains("few controls"));
    }

    #[test]
    fn a_canvas_says_to_use_the_screenshot_and_long_lists_say_how_many_are_left_out() {
        let view = UiView {
            app: "Game".into(),
            controls: vec![control(101, "button", "Close")],
            more: 40,
            ..UiView::default()
        };
        let text = render(&view, &|_, _| Point::new(0, 0));
        assert!(text.contains("— no window"));
        assert!(text.contains("(+40 more controls not listed)"));
        assert!(text.contains("use the screenshot"));
    }

    #[test]
    fn a_yes_is_risky_when_the_question_is() {
        let q = "Delete File. Are you sure you want to permanently delete this file?";
        assert!(risky_answer("Yes", q));
        assert!(!risky_answer("No", q));
        assert!(!risky_answer("Cancel", q));
        let it = "Elimina file. Eliminare definitivamente il file?";
        assert!(risky_answer("Sì", it));
        assert!(!risky_answer(
            "Yes",
            "Notes.txt already exists. Replace it?"
        ));
        assert!(!risky_answer("OK", "The file was deleted by another app."));
    }

    #[test]
    fn windows_not_on_screen_say_where_they_are() {
        assert_eq!(render_elsewhere(&[], &TEST_OS), None);
        let w = |title: &str, place| OtherWindow {
            app: "TextEdit".into(),
            title: title.into(),
            place,
        };
        let text = render_elsewhere(
            &[
                w("preventivo.txt", Elsewhere::OtherDesktop),
                w("a\nb", Elsewhere::Minimised),
            ],
            &TEST_OS,
        )
        .unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].contains("not on screen"));
        assert_eq!(
            lines[1],
            "- TextEdit — \"preventivo.txt\", on another desktop"
        );
        assert_eq!(lines[2], "- TextEdit — \"a b\", minimised or hidden");
        let many = vec![w("x", Elsewhere::OtherDesktop); MAX_ELSEWHERE + 3];
        assert!(
            render_elsewhere(&many, &TEST_OS)
                .unwrap()
                .ends_with("(+3 more)")
        );
    }

    #[test]
    fn labels_are_one_line_and_clipped() {
        let mut c = control(
            101,
            "text",
            &format!("line one\nline two {}", "x".repeat(100)),
        );
        c.value = Some("a\tb".into());
        let view = UiView {
            controls: vec![c],
            ..UiView::default()
        };
        let text = render(&view, &|_, _| Point::new(0, 0));
        let line = text.lines().nth(1).unwrap();
        assert!(
            line.starts_with("e101 text \"line one line two x"),
            "{line}"
        );
        assert!(line.contains("...\" = \"a b\""), "{line}");
    }

    #[test]
    fn ids_parse_with_or_without_the_e() {
        assert_eq!(parse_id("e107"), Some(107));
        assert_eq!(parse_id(" E107 "), Some(107));
        assert_eq!(parse_id("107"), Some(107));
        assert_eq!(parse_id("button"), None);
    }
}
