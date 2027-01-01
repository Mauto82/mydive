//! The voice log.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use super::helper::Line;

const VOICE_LOG_MAX: u64 = 512 * 1024;

/// The voice log (Logs/org.mydive.desktop/voice.log): what the helper did, so "it does not hear
/// me" can be told apart from "it hears and does not understand". Not the words: in always mode
/// the microphone hears every conversation in the room. Past VOICE_LOG_MAX it starts over, the
/// previous one kept as voice.old.log. Each line has the time since this was opened.
pub struct Log {
    file: Option<File>,
    started: Instant,
}

impl Log {
    /// Without a folder (or when it cannot be written) nothing is logged.
    pub fn open(dir: Option<PathBuf>) -> Self {
        Self {
            file: dir.and_then(open),
            started: Instant::now(),
        }
    }

    pub fn say(&mut self, line: &str) {
        if let Some(f) = &mut self.file {
            let _ = writeln!(f, "{:>6} ms  {line}", self.started.elapsed().as_millis());
        }
    }
}

fn open(dir: PathBuf) -> Option<File> {
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("voice.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > VOICE_LOG_MAX) {
        let _ = std::fs::rename(&path, dir.join("voice.old.log"));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// A helper line as the voice log keeps it: the levels left out (about 12 a second), and of what
/// was heard only how long it was.
pub fn loggable(line: &str, parsed: Option<&Line>) -> Option<String> {
    match parsed.map(|l| l.kind.as_str()) {
        // Who speaks matters only to a command that waits: session.rs says it then.
        Some("level" | "silent" | "talking" | "quiet") => None,
        Some(kind @ ("partial" | "final")) => Some(format!(
            "{kind}: {} characters",
            parsed.map_or(0, |l| l.text.chars().count())
        )),
        _ => Some(line.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voice_log_never_holds_the_words() {
        let line = r#"{"kind":"final","text":"myDive apri le note"}"#;
        let parsed: Line = serde_json::from_str(line).unwrap();
        let kept = loggable(line, Some(&parsed)).unwrap();
        assert_eq!(kept, "final: 19 characters");
        assert!(!kept.contains("note"));
        let line = r#"{"kind":"partial","text":"apri"}"#;
        let parsed: Line = serde_json::from_str(line).unwrap();
        assert_eq!(
            loggable(line, Some(&parsed)).unwrap(),
            "partial: 4 characters"
        );
        let line = r#"{"kind":"level","text":"0.3"}"#;
        let parsed: Line = serde_json::from_str(line).unwrap();
        assert_eq!(loggable(line, Some(&parsed)), None);
        let line = r#"{"kind":"silent"}"#;
        let parsed: Line = serde_json::from_str(line).unwrap();
        assert_eq!(loggable(line, Some(&parsed)), None);
    }
}
