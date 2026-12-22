//! An input that gives no sound: lost, muted or just quiet.

use std::time::{Duration, Instant};

use mydive_core::Notice;

use super::Purpose;
use crate::notices;

/// Level lines (about 12 a second) a listening must have had before silence counts as "no sound".
const SILENT_LEVELS: u32 = 6;
/// With the microphone open, level lines come about 12 times a second whatever the loudness. A
/// gap this long means the input stopped (the audio setup changed and did not come back).
pub const MIC_GAP: Duration = Duration::from_secs(5);
/// How long the input may be digital silence (the helper's "silent" lines) before always mode
/// says so; the microphone test says it sooner, MUTED_TEST.
pub const MUTED_AFTER: Duration = Duration::from_secs(15);
pub const MUTED_TEST: Duration = Duration::from_secs(3);

/// Digital silence in one listening: since when without a break, and whether it was said.
#[derive(Debug, Default)]
pub struct Silence {
    since: Option<Instant>,
    told: bool,
}

impl Silence {
    /// A "silent" line at `now`: true once, when it has lasted `after` without a break.
    pub fn silent(&mut self, now: Instant, after: Duration) -> bool {
        let since = *self.since.get_or_insert(now);
        let tell = !self.told && now.duration_since(since) >= after;
        self.told |= tell;
        tell
    }

    /// A level line: the silence is broken. True if it had been said, so it is taken back.
    pub fn sound(&mut self) -> bool {
        self.since = None;
        std::mem::take(&mut self.told)
    }
}

/// What a listening that ended on its own says about its input, if it got only quiet: only
/// digital silence in a hold is MIC_MUTED (always mode says it with Muted while it listens); level
/// lines all at 0 are a quiet input. Needs SILENT_LEVELS of them: a quick click-click can end
/// before the first level. Nothing for an audio file, which has its own silences.
pub fn quiet_error(
    purpose: Purpose,
    silents: u32,
    levels: u32,
    loudest: f32,
    from_file: bool,
) -> Option<Notice> {
    if from_file || levels < SILENT_LEVELS {
        return None;
    }
    if silents == levels {
        return (purpose == Purpose::Hold).then(|| notices::MIC_MUTED.plain());
    }
    (loudest == 0.0).then(|| notices::MIC_QUIET.plain())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_said_once_after_its_time_and_taken_back_by_sound() {
        let t0 = Instant::now();
        let s = |secs| t0 + Duration::from_secs(secs);
        let mut quiet = Silence::default();
        assert!(!quiet.silent(s(0), MUTED_AFTER));
        assert!(!quiet.silent(s(14), MUTED_AFTER));
        assert!(quiet.silent(s(15), MUTED_AFTER), "said at MUTED_AFTER");
        assert!(!quiet.silent(s(16), MUTED_AFTER), "said once");
        assert!(quiet.sound(), "sound takes it back");
        assert!(!quiet.sound(), "only once");
        // A break starts the clock again: 10 s and 20 s after it are not yet 15 s of silence.
        let mut broken = Silence::default();
        broken.silent(s(0), MUTED_AFTER);
        assert!(!broken.sound(), "nothing to take back");
        assert!(!broken.silent(s(10), MUTED_AFTER));
        assert!(!broken.silent(s(20), MUTED_AFTER));
        assert!(broken.silent(s(25), MUTED_AFTER));
    }

    #[test]
    fn a_hold_of_only_digital_silence_is_a_muted_microphone() {
        let (hold, always) = (Purpose::Hold, Purpose::Always);
        let muted = quiet_error(hold, 6, 6, 0.0, false).unwrap();
        assert!(muted.is(&notices::MIC_MUTED), "{muted}");
        // Always mode said it while listening: no second message when it ends.
        assert_eq!(quiet_error(always, 6, 6, 0.0, false), None);
        // Levels all at 0: a quiet input, not a muted one.
        let quiet = quiet_error(hold, 0, 6, 0.0, false).unwrap();
        assert!(quiet.is(&notices::MIC_QUIET), "{quiet}");
        // Some sound, too few lines, or an audio file: nothing to say.
        assert_eq!(quiet_error(hold, 3, 6, 0.2, false), None);
        assert_eq!(quiet_error(hold, 5, 5, 0.0, false), None);
        assert_eq!(quiet_error(hold, 6, 6, 0.0, true), None);
    }
}
