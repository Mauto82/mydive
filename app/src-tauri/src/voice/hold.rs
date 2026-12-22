//! The right Option key as hold to talk.

use std::time::Duration;

/// How long the right Option key must be held alone before the microphone opens: Option is also
/// how @, # and accents are typed.
pub const HOLD_DELAY: Duration = Duration::from_millis(300);

/// The right Option key as hold to talk. The microphone opens once the key has been held alone
/// for [`HOLD_DELAY`]; another key or a click while it is down means it was a modifier, and what
/// was heard is dropped.
#[derive(Default)]
pub struct HoldKey {
    /// The press going on, by number: a timer for an older press does nothing.
    down: Option<u64>,
    spoiled: bool,
    presses: u64,
}

impl HoldKey {
    /// The key went down: the press to wait [`HOLD_DELAY`] for, if it is a new one.
    pub fn down(&mut self) -> Option<u64> {
        if self.down.is_some() {
            return None;
        }
        self.presses += 1;
        self.down = Some(self.presses);
        self.spoiled = false;
        Some(self.presses)
    }

    /// Another key or a click while the Option key is down. True the first time: drop the words.
    pub fn other(&mut self) -> bool {
        let first = self.down.is_some() && !self.spoiled;
        self.spoiled |= first;
        first
    }

    /// The key came up. True when what was heard runs; false when it is dropped.
    pub fn up(&mut self) -> bool {
        self.down.take().is_some() && !self.spoiled
    }

    /// Press `press` has waited [`HOLD_DELAY`]: open the microphone if it is still held alone.
    pub fn due(&self, press: u64) -> bool {
        self.down == Some(press) && !self.spoiled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_option_key_held_alone_listens() {
        let mut key = HoldKey::default();
        let press = key.down().unwrap();
        // The key repeats its down while held: still the same press.
        assert_eq!(key.down(), None);
        assert!(key.due(press));
        assert!(key.up(), "released: the words run");
        assert!(!key.due(press), "a timer after the release does nothing");
    }

    #[test]
    fn the_option_key_used_for_typing_drops_the_words() {
        // ⌥ò is @ on an Italian keyboard: the microphone never opens.
        let mut key = HoldKey::default();
        let press = key.down().unwrap();
        assert!(key.other());
        assert!(!key.due(press));
        assert!(!key.other(), "dropped once");
        assert!(!key.up());

        // Another key after the microphone opened: the words are dropped, not run.
        let press = key.down().unwrap();
        assert!(key.due(press));
        assert!(key.other());
        assert!(!key.up());

        // A key with no Option held is nothing.
        assert!(!key.other());
    }
}
