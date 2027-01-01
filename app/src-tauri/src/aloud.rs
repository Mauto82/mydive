//! What myDive says aloud, and when: how a task ended and what it asks, The answer
//! stays in the bubble too. How it speaks is voice/mouth.rs.

use std::collections::HashMap;

use mydive_core::Notice;
use mydive_core::executor::Choice;
use mydive_store::{ReadAloud, Settings};

use crate::language::{ui_lang, words};

/// The most that is read of a text, in characters: about a minute. The answer to a spoken task is
/// asked for in a few sentences (prompts.rs SPOKEN_TEXT); this is for the others.
const AT_MOST: usize = 600;

/// Something to say, and the language it is probably in ("" : the Mac's).
#[derive(Debug, Clone, PartialEq)]
pub struct Words {
    pub text: String,
    pub language: String,
}

/// Whether a task's answers are read: always, or when it was `spoken`.
pub fn reads(settings: &Settings, spoken: bool) -> bool {
    match settings.read_aloud {
        ReadAloud::Never => false,
        ReadAloud::IfSpoken => spoken,
        ReadAloud::Always => true,
    }
}

/// How a task ended. None: nothing to say, since the user ended it.
pub fn ending(settings: &Settings, status: &str, message: &Notice) -> Option<Words> {
    if matches!(status, "stopped" | "takeover" | "denied" | "not_chosen") {
        return None;
    }
    let lang = ui_lang(settings.language);
    let ours = words(lang);
    if status == "done" && message.code.is_none() {
        let (mut text, all) = brief(&message.text);
        if !text.is_empty() {
            if !all && let Some(rest) = ours.get("aloud.rest") {
                text.push_str(&format!(" {rest}"));
            }
            return Some(by_the_model(settings, text));
        }
    }
    let label = || ours.get(&format!("status.{status}")).cloned();
    let text = said(&ours, message).or_else(label)?;
    Some(Words {
        text: brief(&text).0,
        language: lang.into(),
    })
}

/// A question with its ways, numbered as they can be answered.
pub fn choice(settings: &Settings, question: &str, options: &[String]) -> Words {
    let ours = words(ui_lang(settings.language));
    let mut text = brief(question).0;
    for (i, option) in options.iter().enumerate() {
        let nth = ours.get(&format!("aloud.way{}", i + 1));
        let nth = nth.map(String::as_str).unwrap_or_default();
        text.push_str(&format!(" {nth}: {}.", plain(option)));
    }
    by_the_model(settings, text)
}

/// Permissions are given with a click: the voice only calls the user to the screen.
pub fn permission(settings: &Settings) -> Words {
    let lang = ui_lang(settings.language);
    Words {
        text: words(lang).remove("aloud.permission").unwrap_or_default(),
        language: lang.into(),
    }
}

/// The model answers in the language of the task: the one the user speaks.
fn by_the_model(settings: &Settings, text: String) -> Words {
    Words {
        text,
        language: settings.voice_locale.clone(),
    }
}

/// A notice of myDive's own, in the user's language, its values in their places.
fn said(ours: &HashMap<String, String>, notice: &Notice) -> Option<String> {
    let own = ours.get(&format!("notice.{}", notice.code?))?;
    let fill = |text: String, (k, v): (&String, &String)| text.replace(&format!("{{{k}}}"), v);
    Some(notice.args.iter().fold(own.clone(), fill))
}

/// Only what has a sound: no markup, no address (read letter by letter), no [[command]] for the
/// synthesizer.
fn plain(text: &str) -> String {
    let marks = [
        '*', '`', '#', '_', '|', '[', ']', '<', '>', '"', '“', '”', '«', '»',
    ];
    text.split_whitespace()
        // A link is its words.
        .map(|w| w.split_once("](").map_or(w, |(text, _)| text))
        .filter(|w| !w.contains("://"))
        .map(|w| match w.trim_matches(marks) {
            // A file's own underscores stay, and are read as a space.
            word if word.contains('_') => word.replace('_', " "),
            word => word.replace(marks, ""),
        })
        .filter(|w| !w.is_empty() && w != "-")
        .collect::<Vec<_>>()
        .join(" ")
}

/// A text as it is read, and whether that is all of it: every sentence that fits in [`AT_MOST`].
fn brief(text: &str) -> (String, bool) {
    let mut out = String::new();
    // Where the last whole sentence ends.
    let mut whole = 0;
    for line in text.lines().map(plain).filter(|l| !l.is_empty()) {
        for word in line.split(' ') {
            if out.chars().count() + word.chars().count() >= AT_MOST {
                if whole > 0 {
                    out.truncate(whole);
                }
                return (out, false);
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(word);
            if word.ends_with(['.', '!', '?']) {
                whole = out.len();
            }
        }
        // A heading or a list's line ends there too.
        if !out.ends_with(['.', '!', '?', ':', ',', ';']) {
            out.push('.');
            whole = out.len();
        }
    }
    (out, true)
}

/// What was said to a choice: one of its ways by its number or its words, nothing, or other words
/// for the model.
pub fn answer(said: &str, options: &[String]) -> Choice {
    let bare = |text: &str| -> Vec<String> {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let words = bare(said);
    if words.is_empty() {
        return Choice::Nothing;
    }
    const LEAVE: [&str; 9] = [
        "lascia stare",
        "lascia perdere",
        "annulla",
        "nessuna",
        "nessuna delle due",
        "leave it",
        "cancel",
        "never mind",
        "neither",
    ];
    if LEAVE.contains(&words.join(" ").as_str()) {
        return Choice::Nothing;
    }
    if let Some(i) = options.iter().position(|o| bare(o) == words) {
        return Choice::Option(i);
    }
    // Only the number, with at most an article or "option" around: "the first week" is an answer
    // in the user's own words.
    const AROUND: [&str; 12] = [
        "la", "il", "l", "the", "opzione", "option", "numero", "number", "scelta", "one", "scelgo",
        "quella",
    ];
    let number = |w: &str| match w {
        "prima" | "primo" | "uno" | "1" | "first" => Some(0),
        "seconda" | "secondo" | "due" | "2" | "second" | "two" => Some(1),
        "terza" | "terzo" | "tre" | "3" | "third" | "three" => Some(2),
        "ultima" | "ultimo" | "last" => options.len().checked_sub(1),
        _ => None,
    };
    let left: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|w| !AROUND.contains(w))
        .collect();
    let nth = match left[..] {
        // "one", and "option one": an article in "the first one", the number here.
        [] if words.last().is_some_and(|w| w == "one") => Some(0),
        [w] => number(w),
        _ => None,
    };
    match nth.filter(|i| *i < options.len()) {
        Some(i) => Choice::Option(i),
        None => Choice::Words(said.trim().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use mydive_store::Language;

    use super::*;
    use crate::notices;

    fn italian() -> Settings {
        Settings {
            language: Language::It,
            voice_locale: "it_IT".into(),
            ..Settings::default()
        }
    }

    #[test]
    fn it_speaks_only_when_it_was_asked_to() {
        let reads = |read_aloud, spoken| {
            let settings = Settings {
                read_aloud,
                ..Settings::default()
            };
            super::reads(&settings, spoken)
        };
        assert!(!super::reads(&Settings::default(), true), "off by default");
        assert!(!reads(ReadAloud::IfSpoken, false));
        assert!(reads(ReadAloud::IfSpoken, true));
        assert!(reads(ReadAloud::Always, false));
    }

    #[test]
    fn an_answer_is_read_whole_unless_it_is_very_long() {
        let read = |text: &str| brief(text).0;
        assert_eq!(
            read("Fatto. report-march.txt è nel cestino. In prova5 resta report-aprile.txt."),
            "Fatto. report-march.txt è nel cestino. In prova5 resta report-aprile.txt."
        );
        assert_eq!(read("12 × 7 = 84"), "12 × 7 = 84.");
        assert_eq!(
            read("**Tre file** in `foto`:\n- gatto_1.png\n- [cane](https://example.com/a)"),
            "Tre file in foto: gatto 1.png. cane."
        );
        assert_eq!(
            read("Vedi https://example.com/una/pagina per i dettagli della cosa."),
            "Vedi per i dettagli della cosa."
        );
        assert!(!read("[[volm 1.0]] ciao a tutti").contains(['[', ']']));
        let long = read(&"parola ".repeat(200));
        assert!(long.chars().count() <= AT_MOST && long.ends_with("parola"));
        // Cut at a sentence, and said so.
        let sentences = "Questa è una frase. ".repeat(60);
        let (part, all) = brief(&sentences);
        assert!(!all && part.chars().count() > AT_MOST - 30 && part.ends_with("frase."));
        let said = ending(&italian(), "done", &Notice::raw(&sentences)).unwrap();
        assert!(said.text.ends_with("frase. Il resto è nel fumetto."));
        assert_eq!(read(" \n "), "");
    }

    #[test]
    fn how_a_task_ended_is_said_in_the_users_language() {
        let ending = |status: &str, message: &Notice| ending(&italian(), status, message);
        let done = ending("done", &Notice::raw("La cartella Rossi e figli è pronta.")).unwrap();
        assert_eq!(done.text, "La cartella Rossi e figli è pronta.");
        assert_eq!(done.language, "it_IT");
        let bare = ending("done", &Notice::default()).unwrap();
        assert_eq!(
            (bare.text.as_str(), bare.language.as_str()),
            ("Fatto.", "it")
        );
        let limit = ending("max_steps", &Notice::raw("half done")).unwrap();
        assert_eq!(limit.text, "Mi sono arreso (limite di passi).");
        let own = ending("error", &notices::VOICE_MACOS.with(&[("version", &26)])).unwrap();
        assert!(own.text.contains("macOS 26"), "{}", own.text);
        for by_the_user in ["stopped", "takeover", "denied", "not_chosen"] {
            assert_eq!(ending(by_the_user, &Notice::raw("x")), None);
        }
    }

    #[test]
    fn a_choice_is_read_with_its_numbers() {
        let ways = ["report-april.txt".to_string(), "Entrambi".to_string()];
        let read = choice(&italian(), "Quale report sposto?", &ways);
        assert_eq!(
            read.text,
            "Quale report sposto? Prima: report-april.txt. Seconda: Entrambi."
        );
        assert_eq!(
            choice(&italian(), "Che nome uso?", &[]).text,
            "Che nome uso?"
        );
        assert!(permission(&italian()).text.contains("permesso"));
    }

    #[test]
    fn a_way_is_picked_by_number_or_by_its_words() {
        let ways = ["Tieni entrambi".to_string(), "Sostituisci".to_string()];
        let said = |text: &str| answer(text, &ways);
        for first in [
            "la prima",
            "Uno.",
            "opzione 1",
            "the first one",
            "tieni entrambi",
            "option one",
        ] {
            assert_eq!(said(first), Choice::Option(0), "{first}");
        }
        for second in ["Seconda!", "l'ultima", "number two", "sostituisci"] {
            assert_eq!(said(second), Choice::Option(1), "{second}");
        }
        for leave in ["Lascia stare.", "never mind", "  "] {
            assert_eq!(said(leave), Choice::Nothing, "{leave}");
        }
        for own in ["la terza", "la prima settimana", "quello di marzo"] {
            assert_eq!(said(own), Choice::Words(own.into()), "{own}");
        }
        // A name is an answer, whatever it sounds like.
        assert_eq!(
            answer("Rossi e figli", &[]),
            Choice::Words("Rossi e figli".into())
        );
        assert_eq!(answer("due", &[]), Choice::Words("due".into()));
    }
}
