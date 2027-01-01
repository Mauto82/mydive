//! Voice: runs the `mydive-listen` helper (Apple's on-device speech recognition, a Swift-only
//! API: experiments section 33) and turns what it hears into tasks.
//!
//! - Hold: listens while the right Option key (held alone for [`HOLD_DELAY`], see [`HoldKey`]) or
//!   the orb is held; on release the words run. Another key while it is held drops them.
//! - Always: listens whenever no task runs. After each pause ([`session::SILENCE`]) the phrase is settled
//!   ("flush" to the helper, which keeps a phrase open across pauses). A settled phrase that
//!   starts with "myDive" is a command ([`wake::Wake`]); it shows with a countdown ([`session::COUNTDOWN`]) the user
//!   can cancel, and what is said meanwhile goes on with it. Anything else is forgotten. Settled, because a partial can drop the
//!   wake word that the settled phrase has ("Dive apri…" became "ma Dive apri…").
//!
//! The HUD follows along through `voice` events ([`Heard`]).
//!
//! [`session`] decides what each thing heard means and [`ears`] does it (the helper's process, the
//! threads); nothing here knows the app, which gives the settings ([`Setup`]) and gets the news
//! ([`Host`]).

mod ears;
mod helper;
mod hold;
mod log;
mod mic_test;
mod mics;
mod mouth;
mod session;
mod silence;
mod wake;

use mydive_store::{Settings, WakeWord};
use serde::Serialize;

pub use ears::{Ears, Host};
pub use hold::{HOLD_DELAY, HoldKey};
pub use log::Log;
pub use mic_test::{MicTest, Tested};
pub use mics::{Mic, list_mics};
pub use mouth::{Mouth, Speaking};
pub use session::Heard;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Hold,
    Always,
}

/// How to listen: the voice settings the helper needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Setup {
    /// Empty: the Mac's first preferred language.
    pub locale: String,
    /// The microphone's CoreAudio UID; empty: the system's.
    pub mic: String,
    /// In percent.
    pub gain: u32,
    pub word: WakeWord,
}

impl From<&Settings> for Setup {
    fn from(s: &Settings) -> Self {
        Self {
            locale: s.voice_locale.clone(),
            mic: s.mic.clone(),
            gain: s.mic_gain,
            word: s.wake_word,
        }
    }
}
