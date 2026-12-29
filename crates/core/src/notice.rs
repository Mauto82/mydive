//! What myDive itself tells the user, as opposed to what the model writes: a code, the values it
//! carries and the English text. The app's pages translate by code (app/src/locales), the CLI,
//! the logs and the MCP server use the text, and code that decides on a notice compares the code.
//! Each crate declares its own with [`notices!`]; a test in the app checks that every one has its
//! translation (app/src-tauri/src/notices.rs).

use std::collections::BTreeMap;
use std::fmt::{self, Display};

use serde::Serialize;

/// One thing myDive can say: `en` has the values as `{name}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub code: &'static str,
    pub en: &'static str,
}

impl Kind {
    /// This notice, with no values.
    pub fn plain(&self) -> Notice {
        self.with(&[])
    }

    pub fn with(&self, args: &[(&str, &dyn Display)]) -> Notice {
        let args: BTreeMap<String, String> = args
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Notice {
            text: fill(self.en, &args),
            code: Some(self.code),
            args,
        }
    }

    /// The names of the values in the text.
    pub fn names(&self) -> Vec<&'static str> {
        names(self.en)
    }
}

/// The names between braces in a text, in order.
pub fn names(text: &str) -> Vec<&str> {
    text.split('{')
        .skip(1)
        .filter_map(|rest| rest.split_once('}').map(|(name, _)| name))
        .collect()
}

/// In one pass: a value that holds braces (a window title, the model's words) stays as it is.
fn fill(text: &str, args: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((name, after)) = after.split_once('}') else {
            out.push('{');
            rest = after;
            continue;
        };
        match args.get(name) {
            Some(value) => out.push_str(value),
            None => {
                debug_assert!(false, "no value for {name} in {text:?}");
                out.push_str(&format!("{{{name}}}"));
            }
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// A [`Kind`] with its values, or words from elsewhere (the model, macOS, a vendor's error),
/// which have no code and are shown as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub code: Option<&'static str>,
    pub args: BTreeMap<String, String>,
    pub text: String,
}

impl Notice {
    /// Words that are not myDive's own.
    pub fn raw(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn is(&self, kind: &Kind) -> bool {
        self.code == Some(kind.code)
    }

    /// The notice an error carries, else the error's own words.
    pub fn of(e: &anyhow::Error) -> Self {
        e.downcast_ref::<Self>()
            .cloned()
            .unwrap_or_else(|| Self::raw(format!("{e:#}")))
    }
}

impl Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Notice {}

/// Declares kinds as constants, and `ALL` with every one of them.
#[macro_export]
macro_rules! notices {
    ($($(#[$doc:meta])* $name:ident = $code:literal, $en:literal;)*) => {
        $($(#[$doc])* pub const $name: $crate::notice::Kind =
            $crate::notice::Kind { code: $code, en: $en };)*
        /// Every notice declared here.
        pub const ALL: &[$crate::notice::Kind] = &[$($name),*];
    };
}

notices! {
    LIMIT = "limit",
        "myDive used its {used} steps and the task is not finished.\n\nGo on for {more} more steps?";
    /// `last`: the model's last words, which say where it got to.
    LIMIT_LAST = "limit_last",
        "myDive used its {used} steps and the task is not finished.\n\nLast step: {last}\n\nGo on for {more} more steps?";
    /// Working alone, the time the user gave is over; `summary`: the model's words on where it is.
    ALONE_TIME = "alone_time",
        "myDive worked on its own for {minutes} minutes, the time you gave it, and the task is not finished.\n\n{summary}\n\nGo on for another {minutes} minutes?";
    ALONE_STUCK = "alone_stuck",
        "myDive is stuck and stopped to wait for you.\n\n{summary}\n\nLet it try again?";
    /// The screen was locked and is waited for.
    LOCKED = "locked", "the screen is locked: waiting until you unlock it";
    RESUME = "resume",
        "myDive paused because you moved the mouse.\n\nLet it continue using the mouse and keyboard?";
    /// The user said no to `what`, one action.
    DENIED = "denied", "the user did not allow: {what}";
    DENIED_SCRIPTS = "denied_scripts", "the user did not allow scripts in {app}";
    /// Asked once per task, before the first code goes into an app that runs it.
    SCRIPTS = "scripts",
        "For this task myDive wants to write and run scripts in {app}.\n\nA script can do whatever you can on this computer: read and delete files, use the network. myDive does not check it.\n\nAllow scripts until this task ends?";
    /// The same for a client that drives the desktop itself and does not say where a task ends.
    SCRIPTS_CLIENT = "scripts_client",
        "The app that controls this computer through myDive wants to write and run scripts in {app}.\n\nA script can do whatever you can on this computer: read and delete files, use the network. myDive does not check it.\n\nAllow scripts until it does nothing for 10 minutes?";
    STOPPED = "stopped", "stopped by the user";
    DESKTOP_BUSY = "desktop_busy",
        "another myDive run is using the desktop (the app, the CLI or the MCP server)";
    /// `why`: empty, or the vendor's category in brackets.
    CLAUDE_DECLINED = "claude_declined", "Claude declined{why}";
    CONTENT_FILTER = "content_filter", "blocked by the provider's content filter";
    AT_OLLAMA_CLOUD = "at_ollama_cloud",
        "Ollama cloud (ollama.com servers): screenshots leave this computer";
    AT_THIS_COMPUTER = "at_this_computer",
        "this computer (local model): screenshots never leave it";
    AT_OLLAMA_SERVER = "at_ollama_server", "the Ollama server at {host}";
    AT_OPENROUTER_EU = "at_openrouter_eu",
        "OpenRouter EU endpoint: processed and routed only within the EU/EEA, UK and Switzerland";
    AT_OPENROUTER = "at_openrouter",
        "OpenRouter: the model's provider, wherever OpenRouter routes it (not limited to the EU)";
    AT_GOOGLE = "at_google", "Google's Gemini API: processed by Google, not limited to the EU";
    AT_ANTHROPIC = "at_anthropic",
        "Anthropic's API (Claude): processed by Anthropic, not limited to the EU";
    AT_SERVER = "at_server", "the server at {url}";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_filled_once_and_kept_as_they_are() {
        let n = LIMIT_LAST.with(&[("used", &3), ("more", &2), ("last", &"typed {used} $1")]);
        assert_eq!(
            n.text,
            "myDive used its 3 steps and the task is not finished.\n\nLast step: typed {used} $1\n\nGo on for 2 more steps?"
        );
        assert_eq!(n.args["last"], "typed {used} $1");
        assert_eq!(LIMIT_LAST.names(), ["used", "last", "more"]);
    }

    #[test]
    fn an_error_keeps_its_notice_through_anyhow() {
        use anyhow::Context;
        let kept = |e: anyhow::Error| Notice::of(&e);
        assert!(kept(STOPPED.plain().into()).is(&STOPPED));
        let missing = None::<()>.context(DESKTOP_BUSY.plain()).unwrap_err();
        assert!(kept(missing).is(&DESKTOP_BUSY));
        let below = Err::<(), _>(anyhow::anyhow!("no such item"))
            .context(STOPPED.plain())
            .unwrap_err();
        assert!(kept(below).is(&STOPPED), "a notice given as context");
        let other = kept(anyhow::anyhow!("timed out").context("cannot reach x"));
        assert_eq!(other, Notice::raw("cannot reach x: timed out"));
    }
}
