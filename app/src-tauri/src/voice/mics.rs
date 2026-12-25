//! The Mac's inputs, for the settings.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mydive_core::Notice;
use serde::Serialize;

use super::log::Log;
use crate::{notices, system};

/// An input the system has.
#[derive(Debug, Clone, Serialize)]
pub struct Mic {
    pub uid: String,
    pub name: String,
    pub default: bool,
}

/// How long listing the inputs may take. CoreAudio can hang when the system's audio service
/// (coreaudiod) is stuck: it then never answers (2026-12-20, the developer's Mac). While a
/// microphone opens it answers late, up to about 5 s: with 3 s here a working one was called stuck
/// at every start (experiments section 59).
pub const LIST_LIMIT: Duration = Duration::from_secs(10);

/// The system's inputs, the one it uses now marked default. Never waits past LIST_LIMIT: a listing
/// that hangs keeps its thread, and no other starts until it is back.
pub fn list_mics(mut log: Log) -> Result<Vec<Mic>, Notice> {
    static LISTING: AtomicBool = AtomicBool::new(false);
    let started = Instant::now();
    let found = within(LIST_LIMIT, &LISTING, system::audio_inputs);
    let took = started.elapsed().as_millis();
    match &found {
        Some(mics) => log.say(&format!("microphones listed: {} in {took} ms", mics.len())),
        None => log.say("microphones not listed: no answer"),
    }
    let mics = found.ok_or_else(|| notices::AUDIO_STUCK.plain())?;
    Ok(mics
        .into_iter()
        .map(|m| Mic {
            uid: m.uid,
            name: m.name,
            default: m.default,
        })
        .collect())
}

/// What `work` gives, if it answers within `limit`. One at a time (`busy`): a call waits for the
/// one before it, inside the same limit.
fn within<T: Send + 'static>(
    limit: Duration,
    busy: &'static AtomicBool,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let started = Instant::now();
    while busy.swap(true, Ordering::SeqCst) {
        if started.elapsed() >= limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let done = work();
        busy.store(false, Ordering::SeqCst);
        let _ = tx.send(done);
    });
    rx.recv_timeout(limit.saturating_sub(started.elapsed()))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hung_listing_ends_at_the_limit_and_does_not_pile_up() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let limit = Duration::from_millis(150);
        assert_eq!(within(limit, &BUSY, || 7), Some(7));
        let hang = || std::thread::sleep(Duration::from_millis(600));
        let t = Instant::now();
        assert_eq!(within(limit, &BUSY, hang), None);
        // The next one does not start while the first hangs.
        assert_eq!(within(limit, &BUSY, || ()), None);
        assert!(
            t.elapsed() < Duration::from_millis(550),
            "{:?}",
            t.elapsed()
        );
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(within(limit, &BUSY, || 8), Some(8));
    }
}
