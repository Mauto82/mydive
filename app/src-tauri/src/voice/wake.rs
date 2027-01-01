//! The wake word: which phrases are for myDive (always mode), and when the next one is without it
//! (a bare "myDive", a conversation).

use std::time::{Duration, Instant};

use mydive_store::WakeWord;

/// The wake word, also given to the recognizer as a name it may not know.
pub const WAKE_WORD: &str = "myDive";
/// How long a "myDive" said alone waits for the command in the next phrase.
pub const WAKE_WINDOW: Duration = Duration::from_secs(6);
/// After a spoken command has run, how long the next phrase counts as a command without the wake
/// word (always mode): a conversation, one command at a time, like talking to someone.
pub const FOLLOW_UP: Duration = Duration::from_secs(15);

/// How "myDive" comes out of the recognizers, as a first and a second part: "My Dive"
/// (SpeechTranscriber), "ma Dive" (Italian dictation), "ma i dive" and "Mai dive" (Italian
/// SpeechTranscriber), "mai daiv" (said the Italian way), and from the 2026-12-20 runs on the
/// developer's Mac "Mai dai", "Mi dive" and "My dave". One word, two, or "ma i" and the second.
/// Only forms seen in the tests: each one more is a phrase more that wakes myDive ("may dive" is
/// everyday English, "ma dai" and "mi dai" everyday Italian, so "dai" follows only my and mai).
fn wake_pair(first: &str, second: &str) -> bool {
    match second {
        "dive" | "daiv" | "daive" => matches!(first, "my" | "mai" | "ma" | "mi"),
        "dai" | "dave" => matches!(first, "my" | "mai"),
        // "my dive" in an Italian voice (2026-12-20); "vive" alone is everyday Italian.
        "vive" => first == "mai",
        _ => false,
    }
}

/// The words of a phrase, lowercase, with where each ends; a hyphen splits ("My-Dive").
fn words(text: &str) -> Vec<(String, usize)> {
    text.char_indices()
        .filter(|&(i, c)| {
            c.is_alphanumeric()
                && text[..i]
                    .chars()
                    .next_back()
                    .is_none_or(|p| !p.is_alphanumeric())
        })
        .map(|(i, _)| {
            let len = text[i..]
                .find(|c: char| !c.is_alphanumeric())
                .unwrap_or(text.len() - i);
            (text[i..i + len].to_lowercase(), i + len)
        })
        .collect()
}

/// Where the chosen wake word ends, when the phrase starts with it. Only at the start: a phrase
/// that merely mentions myDive ("I use My Dive at work") is not talking to it.
fn wake_end_for(word: WakeWord, text: &str) -> Option<usize> {
    let end = wake_word_end(word, text)?;
    // "Computer's frozen", "My Dive's price": a possessive, not a call.
    (!text[end..].starts_with(['\'', '\u{2019}'])).then_some(end)
}

fn wake_word_end(word: WakeWord, text: &str) -> Option<usize> {
    let w = words(text);
    let (first, end) = w.first()?;
    if word == WakeWord::Computer {
        return (first == "computer").then_some(*end);
    }
    let joined =
        (1..first.len()).any(|k| first.is_char_boundary(k) && wake_pair(&first[..k], &first[k..]));
    if joined {
        return Some(*end);
    }
    if w.get(1).is_some_and(|(s, _)| wake_pair(first, s)) {
        return Some(w[1].1);
    }
    if first == "ma"
        && w.get(1).is_some_and(|(s, _)| s == "i")
        && let Some((_, e)) = w.get(2).filter(|(s, _)| wake_pair("ma", s))
    {
        return Some(*e);
    }
    None
}

/// The command in a phrase that starts with "myDive" (see [`wake_pair`]): what follows it,
/// without the comma or colon after it. None when the phrase does not start with the wake word
/// or nothing follows it.
#[cfg(test)]
pub fn wake_command(text: &str) -> Option<String> {
    wake_command_for(WakeWord::MyDive, text)
}

pub fn wake_command_for(word: WakeWord, text: &str) -> Option<String> {
    let rest = text[wake_end_for(word, text)?..]
        .trim_start_matches(|c: char| c.is_whitespace() || ",.:;!?-".contains(c))
        .trim();
    (!rest.is_empty()).then(|| rest.to_string())
}

/// What always mode does with a settled phrase.
#[derive(Debug, PartialEq)]
pub enum Settled {
    /// "myDive, …": these words are the command.
    Command(String),
    /// "myDive" alone: the next phrase, if it comes within [`WAKE_WINDOW`], is the command.
    Armed,
    /// "Thanks", "that's all" while a command was awaited: the conversation is over.
    End,
    /// Not for myDive: forgotten.
    Forget,
}

/// Phrases that end a conversation instead of being a command: said whole, nothing after.
const END_WORDS: &[&str] = &[
    "basta",
    "basta così",
    "basta cosi",
    "grazie",
    "grazie mille",
    "ok grazie",
    "fine",
    "stop",
    "niente",
    "nient altro",
    "niente altro",
    "è tutto",
    "e tutto",
    "thanks",
    "thank you",
    "ok thanks",
    "that s all",
    "that is all",
    "nothing else",
    "done",
];

fn ends_conversation(phrase: &str) -> bool {
    let w: Vec<String> = words(phrase).into_iter().map(|(w, _)| w).collect();
    END_WORDS.contains(&w.join(" ").as_str())
}

/// Phrases that call off a command counting down, said whole. Not "grazie": said after a command,
/// it is only polite.
const CALL_OFF: &[&str] = &[
    "annulla",
    "no",
    "no no",
    "no annulla",
    "lascia stare",
    "lascia perdere",
    "basta",
    "fermati",
    "stop",
    "cancel",
    "never mind",
];

pub fn calls_off(phrase: &str) -> bool {
    let w: Vec<String> = words(phrase).into_iter().map(|(w, _)| w).collect();
    CALL_OFF.contains(&w.join(" ").as_str())
}

/// Those that also call off the command they end, in one phrase with it ("Apri le note, annulla").
/// Not "no", "basta" and "stop", which a command can well end with ("rispondi a Marco: no").
const CALL_OFF_AT_END: &[&str] = &[
    "annulla",
    "no no",
    "no annulla",
    "lascia stare",
    "no lascia stare",
    "lascia perdere",
    "no lascia perdere",
    "fermati",
    "cancel",
    "no cancel",
    "never mind",
    "no never mind",
];

/// After these a word like "annulla" is what the command is about: "clicca su… Annulla".
const LEADS_ON: &[&str] = &[
    "su",
    "sul",
    "sulla",
    "il",
    "lo",
    "la",
    "un",
    "una",
    "di",
    "a",
    "e",
    "o",
    "con",
    "che",
    "tasto",
    "pulsante",
    "bottone",
    "voce",
    "comando",
    "parola",
    "scritta",
    "premi",
    "clicca",
    "scegli",
    "seleziona",
    "scrivi",
    "aggiungi",
    "on",
    "the",
    "an",
    "and",
    "or",
    "to",
    "with",
    "button",
    "key",
    "word",
    "press",
    "click",
    "choose",
    "select",
    "type",
    "write",
    "tap",
    "hit",
    "say",
    "menu",
    "modifica",
    "edit",
];

/// Whether `command`, taken from the settled phrase `text`, ends by calling itself off: with one
/// of CALL_OFF_AT_END, after a pause (`pauses`, in characters of `text`) or a punctuation mark.
/// "Annulla" needs neither: said 0.4 s after the command, the recognizer gives no pause.
pub fn ends_called_off(command: &str, text: &str, pauses: &[usize]) -> bool {
    let Some(from) = text.rfind(command) else {
        return false;
    };
    let w = words(command);
    (1..w.len()).any(|k| {
        let tail: Vec<&str> = w[k..].iter().map(|(w, _)| w.as_str()).collect();
        let (before, end) = &w[k - 1];
        let tail = tail.join(" ");
        if !CALL_OFF_AT_END.contains(&tail.as_str()) || LEADS_ON.contains(&before.as_str()) {
            return false;
        }
        if matches!(tail.as_str(), "annulla" | "no annulla") {
            return true;
        }
        let gap = command[*end..]
            .find(char::is_alphanumeric)
            .unwrap_or_default();
        let at = text[..from + end + gap].chars().count();
        pauses.contains(&at)
            || command[*end..end + gap].contains([',', '.', ';', ':', '!', '?', '…'])
    })
}

/// The wake word over settled phrases (always mode).
#[derive(Clone, Default)]
pub struct Wake {
    pub word: WakeWord,
    /// Until when the next phrase is the command: a bare "myDive" (WAKE_WINDOW) or a
    /// conversation after a spoken command ran (FOLLOW_UP).
    armed: Option<Instant>,
    /// The armed time is a conversation's, not a bare wake word's.
    following: bool,
    /// The phrase being spoken started while armed: it counts even if it settles a little after.
    spoke_armed: bool,
    /// The phrase being spoken started with the wake word and a command while it was being
    /// heard: the command's first word, and when. The Italian recognizer can drop the wake word
    /// when the phrase settles ("My Dive cerca…" settles as "Cerca…"); the phrase still counts if
    /// it starts with that same word, within WAKE_WINDOW. A partial "Mi dive un" that settles as
    /// "Mi diverto un sacco" does not: its first word is not the command's.
    in_partial: Option<(String, Instant)>,
}

impl Wake {
    pub fn new(word: WakeWord) -> Self {
        Self {
            word,
            ..Self::default()
        }
    }

    /// Words of the phrase still being spoken.
    pub fn hearing(&mut self, partial: &str, now: Instant) {
        if self.armed(now) && !partial.trim().is_empty() {
            self.spoke_armed = true;
        }
        let first = wake_command_for(self.word, partial)
            .and_then(|c| words(&c).into_iter().next().map(|(w, _)| w));
        if let Some(first) = first {
            self.in_partial = Some((first, now));
        }
    }

    /// The words being spoken started with the wake word and a command.
    pub fn heard_wake(&self) -> bool {
        self.in_partial.is_some()
    }

    /// The part of a settled phrase to look at: from the wake word, when it was said after a pause
    /// (`pauses`, in characters) and other talk came before it in the same phrase; else all of it.
    pub fn after_pause<'a>(&self, phrase: &'a str, pauses: &[usize], now: Instant) -> &'a str {
        if self.armed(now) || self.spoke_armed || wake_end_for(self.word, phrase).is_some() {
            return phrase;
        }
        pauses
            .iter()
            .filter_map(|n| phrase.char_indices().nth(*n).map(|(i, _)| &phrase[i..]))
            .find(|rest| wake_end_for(self.word, rest).is_some())
            .unwrap_or(phrase)
    }

    pub fn settle(&mut self, phrase: &str, now: Instant) -> Settled {
        let in_partial = self.in_partial.take().is_some_and(|(first, seen)| {
            now.saturating_duration_since(seen) <= WAKE_WINDOW
                && words(phrase).first().is_some_and(|(w, _)| *w == first)
        });
        let was_armed = self.armed(now) || in_partial || self.spoke_armed;
        self.armed = None;
        self.following = false;
        self.spoke_armed = false;
        if let Some(command) = wake_command_for(self.word, phrase) {
            return Settled::Command(command);
        }
        if wake_end_for(self.word, phrase).is_some() {
            self.armed = Some(now + WAKE_WINDOW);
            return Settled::Armed;
        }
        if was_armed && ends_conversation(phrase) {
            return Settled::End;
        }
        match phrase.trim() {
            p if was_armed && !p.is_empty() => Settled::Command(p.to_string()),
            _ => Settled::Forget,
        }
    }

    /// A bare "myDive", or a conversation, is still waiting for its command.
    pub fn armed(&self, now: Instant) -> bool {
        self.armed.is_some_and(|until| now <= until)
    }

    /// A spoken command has run: the next phrase within FOLLOW_UP is the command.
    pub fn follow(&mut self, now: Instant) {
        self.armed = Some(now + FOLLOW_UP);
        self.following = true;
    }

    /// A conversation is waiting for its next command.
    pub fn following(&self, now: Instant) -> bool {
        self.following && self.armed(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wake_word_counts_after_a_pause_inside_a_phrase() {
        let now = Instant::now();
        let computer = Wake::new(WakeWord::Computer);
        // Characters, not bytes: "è" is two bytes.
        let talk = "la pizza è buona computer apri le note";
        let at = "la pizza è buona ".chars().count();
        let settle = |w: &Wake, text: &str, pauses: &[usize]| {
            let mut w = w.clone();
            let part = w.after_pause(text, pauses, now).to_string();
            w.settle(&part, now)
        };
        assert_eq!(
            settle(&computer, talk, &[3, at]),
            Settled::Command("apri le note".into())
        );
        // No pause before it: someone talking about a computer.
        assert_eq!(settle(&computer, talk, &[]), Settled::Forget);
        assert_eq!(settle(&computer, talk, &[3, 999]), Settled::Forget);
        // Alone after the pause: the next phrase is the command.
        assert_eq!(
            settle(&computer, "la pizza è buona computer", &[at]),
            Settled::Armed
        );
        // Said at the start, a later pause changes nothing.
        let two = "computer scrivi una nota computer nuovo";
        assert_eq!(
            settle(&computer, two, &["computer scrivi una nota ".len()]),
            Settled::Command("scrivi una nota computer nuovo".into())
        );
        // In a conversation the whole phrase is the command.
        let mut following = computer.clone();
        following.follow(now);
        assert_eq!(
            settle(&following, talk, &[at]),
            Settled::Command(talk.into())
        );
        // The default wake word, as the recognizers write it.
        let mine = Wake::default();
        assert_eq!(
            settle(&mine, "che bella giornata ma dive apri le note", &[19]),
            Settled::Command("apri le note".into())
        );
    }

    #[test]
    fn a_command_can_end_by_calling_itself_off() {
        let off = |text: &str, pauses: &[usize]| {
            let command = wake_command_for(WakeWord::Computer, text).unwrap_or(text.into());
            ends_called_off(&command, text, pauses)
        };
        // As the recognizer wrote it on the developer's Mac (2027-01-01).
        assert!(off("Apri le note, annulla", &[]));
        assert!(off("Computer, apri le note. No, annulla.", &[]));
        assert!(off("Open Notes, never mind", &[]));
        // No punctuation: the pause tells, in characters ("è" is two bytes).
        assert!(off("computer cos'è il tè lascia stare", &[21]));
        assert!(!off("computer cos'è il tè lascia stare", &[9]));
        assert!(!off("Scrivi a Marco lascia stare", &[]));
        // Right after the command there is no pause either.
        assert!(off("Computer, apri le note annulla", &[]));
        assert!(!off("vai nel menu Modifica, Annulla", &[]));
        // What the command is about.
        assert!(!off("Chiudi la finestra, poi clicca su, Annulla", &[]));
        assert!(!off("premi il pulsante annulla", &[18]));
        assert!(!off("Rispondi a Marco: no", &[18]));
        // Nothing before it to call off.
        assert!(!off("Computer, annulla", &[10]));
        assert!(!off("annulla", &[0]));
    }

    #[test]
    fn the_command_is_what_follows_the_wake_word() {
        assert_eq!(
            wake_command("My Dive, apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
        assert_eq!(
            wake_command("myDive: open Calculator.").as_deref(),
            Some("open Calculator.")
        );
        assert_eq!(
            wake_command("my-dive apri le note").as_deref(),
            Some("apri le note")
        );
        // Italian dictation and the Italian way of saying it.
        assert_eq!(
            wake_command("ma Dive apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
        assert_eq!(
            wake_command("Mai daiv, apri Safari").as_deref(),
            Some("apri Safari")
        );
        assert_eq!(
            wake_command("ma i dive apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
        assert_eq!(
            wake_command("Mydive open Notes").as_deref(),
            Some("open Notes")
        );
        // How the developer's Mac heard it on 2026-12-20.
        assert_eq!(
            wake_command("Mai dai, che tempo fa a Milano").as_deref(),
            Some("che tempo fa a Milano")
        );
        assert_eq!(
            wake_command("Mi dive, scrivi una nota").as_deref(),
            Some("scrivi una nota")
        );
        assert_eq!(
            wake_command("Mai dive apri le note").as_deref(),
            Some("apri le note")
        );
        assert_eq!(
            wake_command("my dave, apri la calcolatrice").as_deref(),
            Some("apri la calcolatrice")
        );
    }

    #[test]
    fn a_wake_set_to_computer_takes_only_computer() {
        let t = Instant::now();
        let mut wake = Wake::new(WakeWord::Computer);
        assert_eq!(wake.settle("myDive apri le note", t), Settled::Forget);
        wake.hearing("myDive apri", t);
        assert_eq!(wake.settle("apri le note", t), Settled::Forget);
        wake.hearing("Computer apri", t);
        assert_eq!(
            wake.settle("apri le note", t),
            Settled::Command("apri le note".into())
        );
        assert_eq!(wake.settle("Computer.", t), Settled::Armed);
        // Under myDive, "computer" is just a word.
        assert_eq!(
            Wake::default().settle("Computer, apri le note", t),
            Settled::Forget
        );
    }

    #[test]
    fn a_partial_wake_word_counts_only_for_the_same_command() {
        let t = Instant::now();
        let mut wake = Wake::default();
        // "Mi diverto un sacco" guessed as "Mi dive un" while it was being said.
        wake.hearing("Mi dive un", t);
        assert!(wake.heard_wake());
        assert_eq!(
            wake.settle("Mi diverto un sacco con questo gioco", t),
            Settled::Forget
        );
        // A guess thrown away (no settled phrase) is not carried to a phrase much later.
        wake.hearing("Mai dive cerca", t);
        let later = Instant::now() + WAKE_WINDOW + Duration::from_secs(1);
        assert_eq!(wake.settle("cerca casa al mare", later), Settled::Forget);
    }

    #[test]
    fn a_wake_word_mid_phrase_while_speaking_does_not_count() {
        let t = Instant::now();
        let mut wake = Wake::default();
        wake.hearing("ieri my dive", t);
        assert_eq!(wake.settle("ieri my dive era lento", t), Settled::Forget);
    }

    #[test]
    fn a_wake_word_heard_while_armed_does_not_leak_into_the_next_phrase() {
        let t = Instant::now();
        let mut wake = Wake::default();
        assert_eq!(wake.settle("myDive", t), Settled::Armed);
        wake.hearing("myDive apri", t);
        assert_eq!(
            wake.settle("myDive apri le note", t),
            Settled::Command("apri le note".into())
        );
        assert_eq!(wake.settle("che bella giornata", t), Settled::Forget);
    }

    #[test]
    fn wake_forms_that_only_my_and_mai_take() {
        assert_eq!(wake_command("ma dave apri"), None);
        assert_eq!(wake_command("mi vive bene"), None);
        assert_eq!(wake_command("Daiv apri Safari"), None);
        assert_eq!(wake_command("my vive"), None);
        assert_eq!(wake_command("My Dive's price went up"), None);
        assert_eq!(
            wake_command_for(WakeWord::Computer, "Computer's frozen again"),
            None
        );
    }

    #[test]
    fn the_italian_recognizer_s_halves_and_computer() {
        // "myDive" kept only as its second half, or as "Mai vive" (2026-12-20).
        // "Dive" alone is not it: "Dive computers are on sale" is talk.
        assert_eq!(
            wake_command("Dive cerca informazioni sulla Salernitana"),
            None
        );
        assert_eq!(wake_command("Dive computers are on sale this week"), None);
        assert_eq!(
            wake_command("Mai vive cerca il meteo").as_deref(),
            Some("cerca il meteo")
        );
        let c = WakeWord::Computer;
        assert_eq!(
            wake_command_for(c, "Computer, cerca il meteo di Roma").as_deref(),
            Some("cerca il meteo di Roma")
        );
        assert_eq!(wake_command_for(c, "My Dive, cerca il meteo"), None);
        assert_eq!(wake_command_for(c, "il computer si è bloccato"), None);
        assert_eq!(wake_command_for(c, "computer"), None);
    }

    #[test]
    fn a_wake_word_heard_while_speaking_counts_when_the_phrase_drops_it() {
        let t = Instant::now();
        let mut wake = Wake::default();
        wake.hearing("My", t);
        wake.hearing("My Dive cerca", t);
        assert_eq!(
            wake.settle("Cerca informazioni sulla Salernitana su Internet.", t),
            Settled::Command("Cerca informazioni sulla Salernitana su Internet.".into())
        );
        // The next phrase starts afresh.
        assert_eq!(wake.settle("che bella giornata", t), Settled::Forget);
        wake.hearing("che bella", t);
        assert_eq!(wake.settle("che bella giornata", t), Settled::Forget);
    }

    #[test]
    fn no_wake_word_at_the_start_no_command() {
        assert_eq!(wake_command("apri la calcolatrice"), None);
        assert_eq!(wake_command("my diver is late"), None);
        assert_eq!(wake_command("amy dive"), None);
        assert_eq!(wake_command("ma dove vai"), None);
        assert_eq!(wake_command("ma i dati"), None);
        // Everyday Italian that is close to the new forms.
        assert_eq!(wake_command("ma dai, non ci credo"), None);
        assert_eq!(wake_command("mi dai una mano"), None);
        assert_eq!(wake_command("ma i dai"), None);
        assert_eq!(wake_command("my day was long"), None);
        assert_eq!(wake_command("le dive del cinema"), None);
        assert_eq!(wake_command("così è, mà dive"), None);
        assert_eq!(wake_command("My Dive,"), None);
        // Said in passing, not to myDive (the review's examples).
        assert_eq!(wake_command("Stocks may dive after the report"), None);
        assert_eq!(wake_command("may dive after the report"), None);
        assert_eq!(
            wake_command("Che bella giornata oggi, ma Dive apri la calcolatrice"),
            None
        );
        assert_eq!(wake_command("I think myDive is an open source agent"), None);
    }

    #[test]
    fn always_mode_forgets_other_talk_and_takes_a_settled_command() {
        let t = Instant::now();
        let mut wake = Wake::default();
        assert_eq!(wake.settle("Che bella giornata oggi.", t), Settled::Forget);
        assert_eq!(
            wake.settle("ma Dive apri la calcolatrice e calcola 12 × 7.", t),
            Settled::Command("apri la calcolatrice e calcola 12 × 7.".into())
        );
        // Chatter before the command does not arm anything.
        assert_eq!(wake.settle("apri Mail", t), Settled::Forget);
    }

    #[test]
    fn a_bare_wake_word_waits_a_few_seconds_for_the_command() {
        let t = Instant::now();
        let mut wake = Wake::default();
        assert_eq!(wake.settle("My Dive.", t), Settled::Armed);
        assert!(wake.armed(t + Duration::from_secs(1)));
        assert_eq!(
            wake.settle("apri le note", t + Duration::from_secs(2)),
            Settled::Command("apri le note".into())
        );
        // Used once: the phrase after it is chatter again.
        assert_eq!(
            wake.settle("apri Mail", t + Duration::from_secs(3)),
            Settled::Forget
        );

        // Too late: the bare wake word is forgotten.
        assert_eq!(wake.settle("myDive", t), Settled::Armed);
        let late = t + WAKE_WINDOW + Duration::from_secs(1);
        assert!(!wake.armed(late));
        assert_eq!(wake.settle("apri Mail", late), Settled::Forget);
    }

    #[test]
    fn a_conversation_takes_the_next_command_without_the_wake_word() {
        let t = Instant::now();
        let mut wake = Wake::default();
        wake.follow(t);
        assert!(wake.following(t + Duration::from_secs(5)));
        assert_eq!(
            wake.settle("Lo voglio più grande.", t + Duration::from_secs(5)),
            Settled::Command("Lo voglio più grande.".into())
        );
        // One command per listening: the run that follows opens the next conversation.
        assert_eq!(
            wake.settle("che bella giornata", t + Duration::from_secs(6)),
            Settled::Forget
        );

        // The wake word still works inside a conversation, and is not part of the command.
        wake.follow(t);
        assert_eq!(
            wake.settle("myDive, chiudi tutto", t + Duration::from_secs(2)),
            Settled::Command("chiudi tutto".into())
        );
    }

    #[test]
    fn a_conversation_ends_with_thanks_or_after_its_time() {
        let t = Instant::now();
        let mut wake = Wake::default();
        for done in ["Grazie!", "basta così", "OK, thanks.", "That's all"] {
            wake.follow(t);
            assert_eq!(
                wake.settle(done, t + Duration::from_secs(3)),
                Settled::End,
                "{done}"
            );
            assert!(!wake.following(t + Duration::from_secs(3)));
        }
        // "Thanks" heard with no conversation going on is just talk.
        assert_eq!(wake.settle("grazie", t), Settled::Forget);
        // A thank-you with a command is a command.
        wake.follow(t);
        assert_eq!(
            wake.settle("grazie, adesso apri le note", t + Duration::from_secs(3)),
            Settled::Command("grazie, adesso apri le note".into())
        );

        // Silence past FOLLOW_UP: the next phrase needs the wake word again.
        wake.follow(t);
        let late = t + FOLLOW_UP + Duration::from_secs(1);
        assert!(!wake.following(late));
        assert_eq!(wake.settle("apri Mail", late), Settled::Forget);
    }

    #[test]
    fn a_command_begun_in_the_conversation_counts_when_it_settles_after() {
        let mut wake = Wake::default();
        // Started speaking inside the window (hearing uses the clock: follow from now).
        wake.follow(Instant::now());
        wake.hearing("ordina due", Instant::now());
        let after = Instant::now() + FOLLOW_UP + Duration::from_secs(2);
        assert_eq!(
            wake.settle("ordina due poke", after),
            Settled::Command("ordina due poke".into())
        );
    }
}
