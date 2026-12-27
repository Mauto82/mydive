//! The yes or no question to the user, as a native dialog.

use std::process::Command;

use mydive_core::Notice;
use mydive_core::executor::Confirmer;

/// Native dialog through osascript: works whatever app has focus.
#[derive(Default)]
pub struct DialogConfirmer {
    /// Waits for an answer as long as it takes, for a run that works alone.
    pub until_back: bool,
}

impl DialogConfirmer {
    /// Deny is the default button, and no answer in 60 s is a no unless until_back.
    fn dialog(&self, text: &str) -> bool {
        // Long enough for 200 typed characters with their escapes and the "(+N more characters)"
        // note: a cut here would hide that the user is not seeing everything.
        let text: String = text.replace(['"', '\\'], "'").chars().take(1200).collect();
        let text = text.replace('\n', "\\n");
        let patience = if self.until_back {
            ""
        } else {
            " giving up after 60"
        };
        let script = format!(
            "display dialog \"{text}\" with title \"myDive\" \
             buttons {{\"Deny\", \"Allow\"}} default button \"Deny\"{patience}"
        );
        Command::new("osascript")
            .args(["-e", &script])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("button returned:Allow"))
            .unwrap_or(false)
    }
}

impl Confirmer for DialogConfirmer {
    fn confirm(&self, what: &str) -> bool {
        self.dialog(&format!("myDive wants to run:\n\n{what}"))
    }

    fn ask(&self, question: &Notice) -> bool {
        self.dialog(&question.text)
    }
}
