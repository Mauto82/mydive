//! The yes or no question to the user, asked with zenity, which most desktops have.

use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use mydive_core::Notice;
use mydive_core::executor::Confirmer;

use super::apps::QUESTION_TITLE;

const PATIENCE: Duration = Duration::from_secs(60);
pub const PROGRAM: &str = "zenity";

#[derive(Default)]
pub struct DialogConfirmer {
    /// Waits for an answer as long as it takes, for a run that works alone.
    pub until_back: bool,
}

impl DialogConfirmer {
    fn patience(&self) -> Duration {
        if self.until_back {
            Duration::from_secs(30 * 24 * 3600)
        } else {
            PATIENCE
        }
    }
}

/// Cancel is the default button, and no answer in time is a no, as when the dialog cannot be shown
/// at all.
fn dialog(text: &str, patience: Duration) -> bool {
    let text: String = text.chars().take(1200).collect();
    let started = Command::new(PROGRAM)
        .args([
            "--question",
            "--no-markup",
            "--default-cancel",
            "--width=420",
        ])
        .args(["--icon=dialog-warning", "--title", QUESTION_TITLE])
        .args(["--ok-label=OK", "--cancel-label=Cancel"])
        // With the sign: a text that starts with a dash is not another option.
        .arg(format!("--text={text}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match started {
        Ok(c) => c,
        Err(e) => {
            eprintln!("mydive: cannot ask the user ({PROGRAM}: {e}), so the answer is no: {text}");
            return false;
        }
    };
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if t0.elapsed() < patience => sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

impl Confirmer for DialogConfirmer {
    fn confirm(&self, what: &str) -> bool {
        dialog(
            &format!("myDive wants to run:\n\n{what}\n\nOK lets it."),
            self.patience(),
        )
    }

    fn ask(&self, question: &Notice) -> bool {
        dialog(&question.text, self.patience())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imp::{apps, window_list};

    #[test]
    #[ignore = "shows a dialog"]
    fn no_answer_is_a_no_and_closes_the_dialog() {
        let shown = || {
            let mut all = window_list::managed().into_iter();
            all.any(|w| apps::identity(w).as_deref() == Some("/mydive-app.desktop"))
        };
        let t0 = Instant::now();
        let asking = std::thread::spawn(|| dialog("-- nobody <b>answers", Duration::from_secs(3)));
        while !shown() {
            assert!(t0.elapsed() < Duration::from_secs(3), "no dialog came up");
            sleep(Duration::from_millis(50));
        }
        assert!(!asking.join().unwrap());
        assert!(t0.elapsed() < Duration::from_secs(5));
        sleep(Duration::from_millis(300));
        assert!(!shown());
    }
}
