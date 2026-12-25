//! What the app and the voice helper tell the user. The helper sends only the code and the values
//! (`{"kind":"error","code":"mic_none"}`); its English is here with the rest, and the
//! translations in app/src/locales. The tests check that none is missing or left over.

mydive_core::notices! {
    TASK_EMPTY = "task_empty", "type a task first";
    TASK_RUNNING = "task_running", "a task is already running";
    LOCK_FAILED = "lock_failed", "cannot check for other myDive runs: {detail}";
    /// The kill switch's.
    KEYS_TAKEN = "keys_taken",
        "myDive cannot start: another program uses ⌘⇧⎋, the keys that stop myDive at any time. Close that program and open myDive again.";
    KEY_EMPTY = "key_empty", "the key is empty";
    CLAUDE_MISSING = "claude_missing", "Claude Code not found";
    CLAUDE_SLOW = "claude_slow", "claude did not answer in {secs} s";
    CLAUDE_ADD_FAILED = "claude_add_failed", "claude mcp add failed: {detail}";
    CLAUDE_FOLDERS = "claude_folders",
        "connected, but these folders still use another myDive: {folders}";
    CLAUDE_CONFIG_JSON = "claude_config_json",
        "{path} is not valid JSON, left as it is: {detail}";
    CLAUDE_CONFIG_SHAPE = "claude_config_shape",
        "{path} does not have the form Claude's configuration has, left as it is";
    /// Names the program with its path: a copy elsewhere, or a program merely called Claude,
    /// shows where it lives.
    CLIENT_ASKS = "client_asks",
        "{name} ({path}) wants to use this Mac through myDive: see the screen and use the mouse and keyboard, with myDive's safety rules. Everything started from {name} counts as {name}.\n\nAllow it from now on?";
    VOICE_MACOS = "voice_macos", "voice needs macOS {version} or later";
    VOICE_NOT_HERE = "voice_not_here", "voice is not available on Windows yet";
    VOICE_HELPER_MISSING = "voice_helper_missing",
        "the voice helper (mydive-listen) is missing from the app";
    VOICE_FAILED = "voice_failed", "could not listen: {detail}";
    VOICE_HELD = "voice_held", "held for a minute: what was heard is dropped";
    VOICE_UNFINISHED = "voice_unfinished",
        "the voice helper did not finish: what was heard is dropped";
    VOICE_ENDED = "voice_ended", "the voice helper stopped before listening";
    AUDIO_STUCK = "audio_stuck", "the Mac's audio service (coreaudiod) does not answer";
    AUDIO_STUCK_RESTART = "audio_stuck_restart",
        "the Mac's audio service (coreaudiod) does not answer: restart the Mac, or run sudo killall coreaudiod";
    MIC_TEST_BUSY = "mic_test_busy", "a task is running: test the microphone when it ends";
    MIC_LOST = "mic_lost", "the microphone stopped sending sound";
    MIC_LOST_ALWAYS = "mic_lost_always",
        "the microphone stopped sending sound: myDive listens again in a moment";
    MIC_LOST_HOLD = "mic_lost_hold", "the microphone stopped sending sound: try again";
    /// The input is only digital silence.
    MIC_MUTED = "mic_muted",
        "the microphone sends only silence: it may be muted, or its input volume is at zero (System Settings, Sound)";
    MIC_QUIET = "mic_quiet",
        "no sound came from the microphone: check the input in System Settings, Sound";
    MIC_NOT_OPEN = "mic_not_open",
        "the microphone did not open: is myDive allowed in System Settings, Privacy & Security, Microphone?";
}

/// Sent by the helper (app/voice/listen.swift), by code.
pub mod helper {
    mydive_core::notices! {
        MIC_ASK = "mic_ask", "Allow myDive to use the microphone";
        MIC_ALLOWED = "mic_allowed", "microphone allowed";
        MIC_DENIED = "mic_denied",
            "myDive may not use the microphone: allow it in System Settings > Privacy & Security > Microphone.";
        MIC_NONE = "mic_none", "no microphone";
        MIC_IN_USE = "mic_in_use", "microphone: {mic}";
        MIC_FALLBACK = "mic_fallback",
            "the chosen microphone is not connected: using the system's";
        MIC_CHANGED = "mic_changed", "the microphone changed: opening it again";
        MIC_NOT_REOPENED = "mic_not_reopened", "the microphone did not open: {detail}";
        MIC_NOT_STARTED = "mic_not_started", "The microphone did not start: {detail}";
        SPEECH_LANGUAGE = "speech_language",
            "Speech recognition does not support {language} on this Mac.";
        SPEECH_DOWNLOAD = "speech_download",
            "Downloading the speech model for {language}, once…";
        SPEECH_DOWNLOAD_FAILED = "speech_download_failed",
            "The speech model for {language} could not be downloaded: {detail}";
        SPEECH_NOT_STARTED = "speech_not_started", "Speech recognition did not start: {detail}";
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use mydive_core::notice::{Kind, names};

    /// The notices' keys in a language file start with this.
    const PREFIX: &str = "notice.";

    fn every_kind() -> Vec<Kind> {
        [
            mydive_core::notice::ALL,
            mydive_store::notices::ALL,
            mydive_mcp::notices::ALL,
            super::ALL,
            super::helper::ALL,
        ]
        .concat()
    }

    fn src(path: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(path)
    }

    /// The language files, by language: en.json has no notices, their English is in Rust.
    fn languages() -> BTreeMap<String, BTreeMap<String, String>> {
        language_files("src/locales")
    }

    fn language_files(dir: &str) -> BTreeMap<String, BTreeMap<String, String>> {
        std::fs::read_dir(src(dir))
            .unwrap()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let lang = name.strip_suffix(".json")?.to_string();
                let text = std::fs::read_to_string(e.path()).unwrap();
                let words = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
                Some((lang, words))
            })
            .collect()
    }

    fn set<'a>(names: impl IntoIterator<Item = &'a str>) -> BTreeSet<&'a str> {
        names.into_iter().collect()
    }

    #[test]
    fn every_notice_has_one_code() {
        let kinds = every_kind();
        assert_eq!(set(kinds.iter().map(|k| k.code)).len(), kinds.len());
    }

    #[test]
    fn every_language_has_every_notice_with_its_values_and_no_other() {
        let kinds = every_kind();
        let languages = languages();
        assert!(languages.contains_key("it"));
        for (lang, words) in languages.iter().filter(|(l, _)| *l != "en") {
            let have = set(words.keys().filter_map(|k| k.strip_prefix(PREFIX)));
            let want = set(kinds.iter().map(|k| k.code));
            let diff = |a: &BTreeSet<&str>, b: &BTreeSet<&str>| {
                a.difference(b).map(|s| s.to_string()).collect::<Vec<_>>()
            };
            assert_eq!(diff(&want, &have), [""; 0], "missing in {lang}.json");
            assert_eq!(diff(&have, &want), [""; 0], "left over in {lang}.json");
            for k in &kinds {
                let text = &words[&format!("{PREFIX}{}", k.code)];
                assert_eq!(
                    set(names(text)),
                    set(k.names()),
                    "{} in {lang}.json",
                    k.code
                );
            }
        }
    }

    #[test]
    fn every_language_has_the_same_words_with_the_same_values() {
        let languages = languages();
        let en = &languages["en"];
        assert!(!en.keys().any(|k| k.starts_with(PREFIX)));
        for (lang, words) in &languages {
            let own = words.keys().filter(|k| !k.starts_with(PREFIX));
            assert_eq!(
                set(own.map(String::as_str)),
                set(en.keys().map(String::as_str)),
                "{lang}.json"
            );
            for (key, text) in en {
                assert_eq!(
                    set(names(&words[key])),
                    set(names(text)),
                    "{key} in {lang}.json"
                );
            }
        }
    }

    #[test]
    fn on_windows_no_words_name_the_mac() {
        // Of the voice, which is not there yet.
        let voice = ["voice_macos", "audio_stuck", "speech_language"];
        let windows = language_files("src/locales/windows");
        let languages = languages();
        assert!(windows.keys().eq(languages.keys()));
        for (lang, mut words) in languages {
            if lang == "en" {
                let kinds = every_kind();
                words.extend(
                    kinds
                        .iter()
                        .map(|k| (format!("{PREFIX}{}", k.code), k.en.to_string())),
                );
            }
            for (key, text) in &windows[&lang] {
                let base = words
                    .insert(key.clone(), text.clone())
                    .unwrap_or_else(|| panic!("{key} in windows/{lang}.json is no word"));
                assert_eq!(set(names(text)), set(names(&base)), "{key} in {lang}");
            }
            for (key, text) in &words {
                let code = key.strip_prefix(PREFIX).unwrap_or("");
                if voice.iter().any(|v| code.starts_with(v)) {
                    continue;
                }
                for mac in [
                    "Mac",
                    "⌘",
                    "⌥",
                    "⎋",
                    "Finder",
                    "Keychain",
                    "Portachiavi",
                    "Dock",
                ] {
                    assert!(!text.contains(mac), "{key} in {lang} says {mac}: {text}");
                }
            }
        }
    }

    /// Each call in the helper names its notice as `code: "…"`, its values after it on the line.
    #[test]
    fn the_helper_sends_only_known_codes_and_all_of_them() {
        let swift = std::fs::read_to_string(src("voice/listen.swift")).unwrap();
        let mut sent = BTreeSet::new();
        for line in swift
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with("//"))
        {
            let Some((_, rest)) = line.split_once("code: \"") else {
                continue;
            };
            let (code, rest) = rest.split_once('"').unwrap();
            let kind = super::helper::ALL
                .iter()
                .find(|k| k.code == code)
                .unwrap_or_else(|| panic!("the helper sends {code}, which is not declared"));
            for name in kind.names() {
                assert!(
                    rest.contains(&format!("\"{name}\": ")),
                    "{code} without {name}: {line}"
                );
            }
            sent.insert(code.to_string());
        }
        let known: BTreeSet<_> = super::helper::ALL
            .iter()
            .map(|k| k.code.to_string())
            .collect();
        assert_eq!(sent, known);
    }
}
