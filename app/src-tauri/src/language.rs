//! The language the app speaks, and the words Rust itself draws. The pages translate with the same
//! files (i18n.ts).

use std::collections::HashMap;

use mydive_store::Language;
use tauri::State;

use crate::{AppState, system};

/// The language the app speaks: the one chosen, or with Auto the Mac's first preferred language
/// when it is Italian, English otherwise. The pages translate with it (i18n.ts).
pub fn ui_lang(chosen: Language) -> &'static str {
    match chosen {
        Language::It => "it",
        Language::En => "en",
        Language::Auto if system::preferred_language().starts_with("it") => "it",
        Language::Auto => "en",
    }
}

#[tauri::command]
pub fn ui_language(state: State<AppState>) -> &'static str {
    ui_lang(state.settings_or_default().language)
}

/// The pages' words in a language, for what Rust itself draws (the menu bar icon's menu), on
/// Windows with the words that differ there.
pub fn words(lang: &str) -> HashMap<String, String> {
    let file = match lang {
        "it" => include_str!("../../src/locales/it.json"),
        _ => include_str!("../../src/locales/en.json"),
    };
    let read = |file| -> HashMap<String, String> {
        serde_json::from_str(file).expect("a language file is a flat list of words")
    };
    #[allow(unused_mut)]
    let mut words = read(file);
    #[cfg(windows)]
    words.extend(read(match lang {
        "it" => include_str!("../../src/locales/windows/it.json"),
        _ => include_str!("../../src/locales/windows/en.json"),
    }));
    words
}

/// A notice in the user's language, for what Rust itself shows.
#[cfg(windows)]
pub fn say(notice: &mydive_core::notice::Kind, chosen: Language) -> String {
    let word = format!("notice.{}", notice.code);
    let said = words(ui_lang(chosen)).remove(&word);
    said.unwrap_or_else(|| notice.en.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_is_the_chosen_one() {
        assert_eq!(ui_lang(Language::It), "it");
        assert_eq!(ui_lang(Language::En), "en");
        assert!(["it", "en"].contains(&ui_lang(Language::Auto)));
        assert_eq!(words("it")["tray.quit"], "Esci da myDive");
        assert_eq!(words("en")["tray.quit"], "Quit myDive");
    }
}
