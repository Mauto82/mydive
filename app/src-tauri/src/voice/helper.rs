//! The voice helper (mydive-listen, app/voice/listen.swift): where it is, how it is started and
//! the lines it sends.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};

use mydive_core::Notice;
use mydive_store::WakeWord;
use serde::Deserialize;

use super::wake::WAKE_WORD;
use super::{Purpose, Setup};
use crate::notices;

/// The oldest macOS the helper runs on (SpeechAnalyzer).
#[cfg(target_os = "macos")]
const MIN_MACOS: u32 = 26;

/// Whether this system can run the helper.
pub fn runs_here() -> Result<(), Notice> {
    #[cfg(target_os = "macos")]
    if mydive_macos::os_major() < MIN_MACOS {
        return Err(notices::VOICE_MACOS.with(&[("version", &MIN_MACOS)]));
    }
    #[cfg(windows)]
    return Err(notices::VOICE_NOT_HERE.plain());
    #[cfg(not(windows))]
    Ok(())
}

#[derive(Deserialize)]
pub struct Line {
    pub kind: String,
    #[serde(default)]
    pub text: String,
    /// What the user is told, by code (notices.rs helper), and its values.
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub args: BTreeMap<String, String>,
    /// The characters of a final phrase where a word starts after a pause.
    #[serde(default)]
    pub pauses: Vec<usize>,
}

impl Line {
    /// What this line tells the user; without a known code, macOS's own words.
    pub fn notice(&self) -> Notice {
        let Some(kind) = notices::helper::ALL.iter().find(|k| k.code == self.code) else {
            return Notice::raw(&self.text);
        };
        let args: Vec<(&str, &dyn Display)> = self
            .args
            .iter()
            .map(|(k, v)| (k.as_str(), v as &dyn Display))
            .collect();
        kind.with(&args)
    }
}

/// The helper's program: the one in the app, or a stand-in for the tests.
#[derive(Default)]
pub struct Helper(pub Option<PathBuf>);

impl Helper {
    /// Starts it. Its stdin stays open in the child: closing it would end the listening.
    pub fn start(&self, args: &[String]) -> Result<(Child, ChildStdout), Notice> {
        let path = self
            .0
            .clone()
            .or_else(beside_the_app)
            .ok_or_else(|| notices::VOICE_HELPER_MISSING.plain())?;
        let mut child = Command::new(path)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| notices::VOICE_FAILED.with(&[("detail", &e)]))?;
        let out = child.stdout.take().expect("stdout is piped");
        Ok((child, out))
    }
}

/// A shell script in the helper's place: `script` prints its lines and reads the commands.
#[cfg(all(test, unix))]
pub fn stand_in(name: &str, script: &str) -> Helper {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::temp_dir().join(format!("mydive-{name}-{}.sh", std::process::id()));
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Helper(Some(path))
}

fn beside_the_app() -> Option<PathBuf> {
    // Tauri puts the sidecar next to the app's executable, without its target suffix.
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("mydive-listen");
    p.exists().then_some(p)
}

/// What the helper is started with to listen for `purpose`.
pub fn args(setup: &Setup, purpose: Purpose) -> Vec<String> {
    let mut args: Vec<String> = vec!["--word".into(), WAKE_WORD.into()];
    args.extend(engine_args(purpose).iter().map(|a| a.to_string()));
    if !setup.locale.is_empty() {
        args.extend(["--locale".into(), setup.locale.clone()]);
    }
    args.extend(mic_args(&setup.mic, setup.gain));
    if setup.word == WakeWord::Computer {
        args.extend(["--word".into(), "Computer".into()]);
    }
    args
}

/// The recognizer for each purpose. Always mode needs words while they are spoken: it settles a
/// phrase after a pause in them, and on macOS 27.4 SpeechTranscriber gave nothing until the input
/// ended (first words after 5.4–9 s against 1.0–1.4 s for dictation, experiments section 51), so
/// no phrase ever settled. Hold mode gets its words on release either way and keeps
/// SpeechTranscriber, which misheard fewer words (section 33).
fn engine_args(purpose: Purpose) -> &'static [&'static str] {
    match purpose {
        Purpose::Always => &["--engine", "dictation"],
        Purpose::Hold => &[],
    }
}

fn mic_args(mic: &str, gain: u32) -> Vec<String> {
    let mut args = Vec::new();
    if !mic.is_empty() {
        args.extend(["--device".to_string(), mic.to_string()]);
    }
    if gain != 100 {
        args.extend(["--gain".to_string(), format!("{:.2}", gain as f32 / 100.0)]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_reach_the_helper() {
        let setup = Setup {
            locale: "it_IT".into(),
            mic: "airpods".into(),
            gain: 150,
            word: WakeWord::Computer,
        };
        assert_eq!(
            args(&setup, Purpose::Always).join(" "),
            "--word myDive --engine dictation --locale it_IT --device airpods --gain 1.50 --word Computer"
        );
        let plain = Setup {
            gain: 100,
            ..Setup::default()
        };
        assert_eq!(args(&plain, Purpose::Hold), ["--word", "myDive"]);
    }

    #[test]
    fn a_line_without_a_known_code_says_the_mac_s_own_words() {
        let line = |json: &str| serde_json::from_str::<Line>(json).unwrap().notice();
        let known = line(r#"{"kind":"note","code":"mic_in_use","args":{"mic":"AirPods"}}"#);
        assert!(known.is(&notices::helper::MIC_IN_USE));
        assert_eq!(known.text, "microphone: AirPods");
        let own = line(r#"{"kind":"error","text":"The operation failed"}"#);
        assert_eq!(own, Notice::raw("The operation failed"));
    }

    #[test]
    fn the_system_microphone_and_full_gain_send_no_argument() {
        assert!(mic_args("", 100).is_empty());
        assert_eq!(
            mic_args("BuiltInMicrophoneDevice", 255),
            ["--device", "BuiltInMicrophoneDevice", "--gain", "2.55"]
        );
        assert_eq!(mic_args("", 50), ["--gain", "0.50"]);
    }

    #[test]
    fn always_mode_listens_with_dictation_and_hold_mode_with_speech() {
        assert_eq!(engine_args(Purpose::Always), ["--engine", "dictation"]);
        assert!(engine_args(Purpose::Hold).is_empty());
    }
}
