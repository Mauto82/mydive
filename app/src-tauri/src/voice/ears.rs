//! Listening for real: the helper's process, a thread that reads it and one that keeps the time.
//! What each line means is session.rs.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mydive_core::Notice;

use super::helper::{self, Helper, Line};
use super::log::{Log, loggable};
use super::session::{Do, Heard, Next, QuickEnds, Session};
use super::{Purpose, Setup};

/// After "stop", how long the helper gets to hand over what it heard before it is ended.
pub const STOP_GRACE: Duration = Duration::from_secs(4);
/// How often a listening looks at the clock.
const TICK: Duration = Duration::from_millis(200);

/// Whom the ears work for: the app, or a test.
pub trait Host: Clone + Send + 'static {
    fn tell(&self, heard: Heard);
    /// Where a listening writes what the helper did.
    fn log(&self) -> Log;
    /// A spoken command counts down (true), or no longer does.
    fn counting(&self, on: bool);
    /// A listening is over: the words to run, or (always mode, nothing for myDive) an empty text
    /// to listen again.
    fn heard(&self, text: String, purpose: Purpose);
}

struct Listening {
    /// Which listening this is: a reader that finds another one (or none) was cancelled.
    id: u64,
    child: Child,
    purpose: Purpose,
    /// "stop" was sent: the input closes on purpose, a gap in the levels is not a lost microphone.
    stopping: bool,
}

/// What the reader and the clock share. Locked while what it asks is done, so the two never tell
/// the HUD things in another order than they happened.
struct Live {
    session: Session,
    log: Log,
}

#[derive(Default)]
pub struct Ears {
    helper: Helper,
    now: Mutex<Option<Listening>>,
    next: AtomicU64,
    /// The listening whose command waits out its countdown; cancelling clears it.
    counting: Mutex<Option<u64>>,
    /// Always-mode listenings in a row that ended soon after they started.
    quick_ends: AtomicU32,
    /// A spoken command started a run: the next always-mode listening is a conversation
    /// (FOLLOW_UP). Taken by that listening once the microphone opens.
    follow: AtomicBool,
    /// The current listening took a conversation: its command follows the last run.
    conversing: AtomicBool,
}

/// How many of the test audio files (MYDIVE_VOICE_FILE, separated by ':') have played. Each plays
/// in one listening, once: always mode listens again after a command, and would run it forever.
static FILES_PLAYED: AtomicUsize = AtomicUsize::new(0);

/// The audio file to play now. Tests in a VM without a microphone: files play as if spoken, one
/// per listening, each once (a conversation is "myDive, …" in the first and the next command in
/// the second). None: the microphone. Some(None): all have played, nothing more to hear.
fn test_file() -> Option<Option<String>> {
    let files = std::env::var("MYDIVE_VOICE_FILE").ok()?;
    let next = files.split(':').nth(FILES_PLAYED.load(Ordering::SeqCst));
    Some(next.map(str::to_string))
}

/// How long always mode waits before listening again after a listening that ended by itself:
/// a second, doubling while listenings keep ending within seconds (the helper failing), up to a
/// minute.
fn relisten_delay(quick_ends: u32) -> Duration {
    Duration::from_secs(1 << quick_ends.min(6)).min(Duration::from_secs(60))
}

impl Ears {
    fn current(&self) -> Option<u64> {
        self.now.lock().unwrap().as_ref().map(|l| l.id)
    }

    /// Whether listening `id` was told to stop; None when it is no longer the one running.
    fn stopping(&self, id: u64) -> Option<bool> {
        let now = self.now.lock().unwrap();
        now.as_ref().filter(|l| l.id == id).map(|l| l.stopping)
    }

    /// Opens the microphone, if nothing is listening and `may` (checked while no one else can
    /// open or close it: a task starting at the same moment wins).
    pub fn listen(
        self: &Arc<Self>,
        host: &impl Host,
        setup: &Setup,
        purpose: Purpose,
        may: impl FnOnce() -> bool,
    ) {
        let mut now = self.now.lock().unwrap();
        if now.is_some() || !may() {
            return;
        }
        let file = test_file();
        if file == Some(None) {
            return;
        }
        let file = file.flatten();
        let from_file = file.is_some();
        let (child, out) = match self.open(setup, purpose, file) {
            Ok(opened) => opened,
            Err(notice) => return host.tell(Heard::Error { notice }),
        };
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        *now = Some(Listening {
            id,
            child,
            purpose,
            stopping: false,
        });
        drop(now);

        let mut log = host.log();
        log.say(&format!("listen {purpose:?}"));
        let live = Arc::new(Mutex::new(Live {
            session: Session::new(purpose, setup.word, from_file, Instant::now()),
            log,
        }));
        {
            let (ears, host, live) = (self.clone(), host.clone(), live.clone());
            std::thread::spawn(move || ears.keep_time(id, &live, &host));
        }
        let (ears, host) = (self.clone(), host.clone());
        std::thread::spawn(move || {
            ears.read(id, purpose, out, &live, &host);
            ears.finish(id, purpose, from_file, &live, &host);
        });
    }

    fn open(
        &self,
        setup: &Setup,
        purpose: Purpose,
        file: Option<String>,
    ) -> Result<(Child, ChildStdout), Notice> {
        helper::runs_here()?;
        let mut args = helper::args(setup, purpose);
        if let Some(file) = file {
            args.extend(["--file".into(), file]);
        }
        self.helper.start(&args)
    }

    fn keep_time(&self, id: u64, live: &Mutex<Live>, host: &impl Host) {
        loop {
            std::thread::sleep(TICK);
            let Some(stopping) = self.stopping(id) else {
                return;
            };
            let mut live = live.lock().unwrap();
            self.call_off(id, &mut live, host);
            let todo = live.session.tick(stopping, Instant::now());
            self.act(id, todo, &mut live.log, host);
        }
    }

    fn read(
        &self,
        id: u64,
        purpose: Purpose,
        out: ChildStdout,
        live: &Mutex<Live>,
        host: &impl Host,
    ) {
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            let parsed = serde_json::from_str::<Line>(&line).ok();
            let mut live = live.lock().unwrap();
            if let Some(kept) = loggable(&line, parsed.as_ref()) {
                live.log.say(&kept);
            }
            let Some(line) = parsed else { continue };
            // Before the line: words that go on with a cancelled command would bring it back.
            self.call_off(id, &mut live, host);
            let now = Instant::now();
            let todo = if line.kind == "ready" {
                live.session.opened(self.take_follow(purpose), now)
            } else {
                live.session.line(line, now)
            };
            self.act(id, todo, &mut live.log, host);
            if live.session.done() {
                break;
            }
        }
    }

    /// A command cancelled by Esc or a click: the microphone stays open for another one.
    fn call_off(&self, id: u64, live: &mut Live, host: &impl Host) {
        if live.session.counting() && !self.counts(id) {
            live.log.say("command cancelled");
            let todo = live.session.call_off();
            self.act(id, todo, &mut live.log, host);
        }
    }

    fn act(&self, id: u64, todo: Vec<Do>, log: &mut Log, host: &impl Host) {
        for step in todo {
            match step {
                Do::Tell(heard) => {
                    match heard {
                        Heard::Countdown { .. } => {
                            *self.counting.lock().unwrap() = Some(id);
                            host.counting(true);
                        }
                        Heard::Off if self.counts(id) => {
                            self.counting.lock().unwrap().take();
                            host.counting(false);
                        }
                        _ => {}
                    }
                    host.tell(heard);
                }
                Do::Log(line) => log.say(&line),
                Do::Flush => self.send(id, "flush"),
                Do::Stop => self.send(id, "stop"),
                Do::End => self.end(id),
                Do::Drop(notice) => {
                    if self.cancel_listening(id) {
                        host.tell(Heard::Error { notice });
                    }
                }
            }
        }
    }

    /// The helper has nothing more to say.
    fn finish(
        &self,
        id: u64,
        purpose: Purpose,
        from_file: bool,
        live: &Mutex<Live>,
        host: &impl Host,
    ) {
        let ending = {
            let mut live = live.lock().unwrap();
            let ending = live.session.end(Instant::now());
            live.log.say(&ending.log);
            ending
        };
        let ended = {
            let mut now = self.now.lock().unwrap();
            now.take_if(|l| l.id == id)
        };
        let Some(mut ended) = ended else {
            // Cancelled: what was heard goes nowhere.
            host.counting(false);
            return;
        };
        let _ = ended.child.wait();
        if from_file {
            FILES_PLAYED.fetch_add(1, Ordering::SeqCst);
        }
        if let Some(heard) = ending.tell {
            host.tell(heard);
        }
        match ending.next {
            Next::Run { text, wait } => {
                let runs = purpose == Purpose::Hold || self.wait_out(id, wait);
                host.counting(false);
                if !runs {
                    host.tell(Heard::Off);
                }
                host.heard(if runs { text } else { String::new() }, purpose);
            }
            Next::Again(count) => {
                std::thread::sleep(relisten_delay(self.count(count)));
                host.heard(String::new(), purpose);
            }
            Next::Rest => {}
        }
    }

    /// The quick ends in a row, this one counted.
    fn count(&self, this: QuickEnds) -> u32 {
        match this {
            QuickEnds::OneMore => self.quick_ends.fetch_add(1, Ordering::Relaxed) + 1,
            QuickEnds::Now(n) => {
                self.quick_ends.store(n, Ordering::Relaxed);
                n
            }
        }
    }

    /// Whether the listening that opens now is a conversation: only an always-mode one takes it.
    fn take_follow(&self, purpose: Purpose) -> bool {
        let follow = purpose == Purpose::Always && self.follow.swap(false, Ordering::SeqCst);
        self.conversing.store(follow, Ordering::SeqCst);
        follow
    }

    /// Ends listening; what was said so far still comes out, if the helper hands it over within
    /// STOP_GRACE. Past it the helper is ended: the orb must not stay listening.
    pub fn stop(self: &Arc<Self>) {
        if let Some(id) = self.current() {
            self.send(id, "stop");
            let ears = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(STOP_GRACE);
                ears.end(id);
            });
        }
    }

    /// Ends the helper of listening `id`, if it is still the one running, and lets its reader
    /// finish (it reports what went wrong).
    fn end(&self, id: u64) {
        if let Some(l) = self.now.lock().unwrap().as_mut().filter(|l| l.id == id) {
            let _ = l.child.kill();
        }
    }

    /// A command for the helper ("stop", "flush"), if listening `id` is still the one running.
    fn send(&self, id: u64, line: &str) {
        if let Some(l) = self.now.lock().unwrap().as_mut().filter(|l| l.id == id) {
            l.stopping |= line == "stop";
            if let Some(stdin) = &mut l.child.stdin {
                let _ = writeln!(stdin, "{line}");
                let _ = stdin.flush();
            }
        }
    }

    /// Ends listening `id`, if it is still the one running, and drops what it heard.
    fn cancel_listening(&self, id: u64) -> bool {
        let mut now = self.now.lock().unwrap();
        if now.as_ref().is_none_or(|l| l.id != id) {
            return false;
        }
        if let Some(mut l) = now.take() {
            let _ = l.child.kill();
            let _ = l.child.wait();
        }
        true
    }

    /// Ends listening and drops what was heard, and cancels a spoken command waiting out its
    /// countdown (a task started another way, voice turned off, the kill switch).
    pub fn cancel(&self) {
        self.cancel_countdown();
        self.follow(false);
        if let Some(mut l) = self.now.lock().unwrap().take() {
            let _ = l.child.kill();
            let _ = l.child.wait();
        }
    }

    /// Cancels a spoken command waiting out its countdown, and with it the conversation.
    pub fn cancel_countdown(&self) {
        self.counting.lock().unwrap().take();
        self.follow(false);
        self.conversing.store(false, Ordering::SeqCst);
    }

    /// The command just heard was said in a conversation: it follows the last run.
    pub fn conversing(&self) -> bool {
        self.conversing.load(Ordering::SeqCst)
    }

    /// Whether the next always-mode listening is a conversation (FOLLOW_UP): set when a spoken
    /// command starts its run; anything that cancels voice clears it.
    pub fn follow(&self, on: bool) {
        self.follow.store(on, Ordering::SeqCst);
    }

    /// Whether the command of listening `id` was heard and not cancelled.
    fn counts(&self, id: u64) -> bool {
        *self.counting.lock().unwrap() == Some(id)
    }

    /// Waits out the rest of a countdown. True when it was not cancelled: the command runs.
    fn wait_out(&self, id: u64, rest: Duration) -> bool {
        let end = Instant::now() + rest;
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
            if !self.counts(id) {
                return false;
            }
        }
        self.counting
            .lock()
            .unwrap()
            .take_if(|n| *n == id)
            .is_some()
    }

    pub fn purpose(&self) -> Option<Purpose> {
        self.now.lock().unwrap().as_ref().map(|l| l.purpose)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::process::{Command, Stdio};

    use super::*;
    use crate::notices;
    use crate::voice::helper::stand_in;
    use mydive_core::notice::Kind;
    use std::sync::mpsc::{Receiver, Sender, channel};

    #[derive(Debug, PartialEq)]
    enum News {
        Told(Heard),
        Heard(String, Purpose),
    }

    #[derive(Clone)]
    struct Test(Sender<News>);

    impl Host for Test {
        fn tell(&self, heard: Heard) {
            let _ = self.0.send(News::Told(heard));
        }
        fn log(&self) -> Log {
            Log::open(None)
        }
        fn counting(&self, _: bool) {}
        fn heard(&self, text: String, purpose: Purpose) {
            let _ = self.0.send(News::Heard(text, purpose));
        }
    }

    fn ears(name: &str, script: &str) -> (Arc<Ears>, Test, Receiver<News>) {
        let ears = Ears {
            helper: stand_in(name, script),
            ..Ears::default()
        };
        let (tx, rx) = channel();
        (Arc::new(ears), Test(tx), rx)
    }

    fn listen(ears: &Arc<Ears>, host: &Test, purpose: Purpose) {
        ears.listen(host, &Setup::default(), purpose, || true);
    }

    fn next(rx: &Receiver<News>) -> News {
        rx.recv_timeout(Duration::from_secs(8)).expect("news")
    }

    fn told_error(kind: &Kind) -> News {
        News::Told(Heard::Error {
            notice: kind.plain(),
        })
    }

    #[test]
    fn a_hold_runs_what_the_helper_hands_over_on_stop() {
        let script = r#"echo '{"kind":"ready"}'
            read order
            [ "$order" = stop ] && echo '{"kind":"final","text":"apri le note"}'
            echo '{"kind":"done"}'"#;
        let (ears, host, rx) = ears("hold", script);
        listen(&ears, &host, Purpose::Hold);
        let purpose = Purpose::Hold;
        assert_eq!(next(&rx), News::Told(Heard::Listening { purpose }));
        assert_eq!(ears.purpose(), Some(purpose));
        // One listening at a time.
        listen(&ears, &host, Purpose::Always);
        ears.stop();
        let text = "apri le note".to_string();
        assert_eq!(next(&rx), News::Told(Heard::Words { text: text.clone() }));
        assert_eq!(next(&rx), News::Heard(text, purpose));
        assert_eq!(ears.purpose(), None);
    }

    #[test]
    fn a_command_in_a_conversation_stops_the_helper_and_runs() {
        let script = r#"echo '{"kind":"ready"}'
            echo '{"kind":"final","text":"scrivi ciao"}'
            read order
            [ "$order" = stop ] && echo '{"kind":"done"}'"#;
        let (ears, host, rx) = ears("follow", script);
        ears.follow(true);
        listen(&ears, &host, Purpose::Always);
        let heard = std::iter::from_fn(|| Some(next(&rx)))
            .find(|n| matches!(n, News::Heard(..)))
            .unwrap();
        // With no wake word: the last command had just run.
        assert_eq!(heard, News::Heard("scrivi ciao".into(), Purpose::Always));
        assert!(ears.conversing());
        assert!(!ears.follow.load(Ordering::SeqCst), "taken once");
    }

    #[test]
    fn a_cancelled_listening_says_and_runs_nothing() {
        let script = r#"echo '{"kind":"ready"}'
            echo '{"kind":"final","text":"elimina tutto"}'
            read order"#;
        let (ears, host, rx) = ears("cancel", script);
        listen(&ears, &host, Purpose::Hold);
        next(&rx);
        next(&rx);
        ears.cancel();
        assert_eq!(ears.purpose(), None);
        let after = rx.recv_timeout(Duration::from_millis(600));
        assert!(after.is_err(), "{after:?}");
    }

    #[test]
    fn a_task_that_starts_first_keeps_the_microphone_closed() {
        let (ears, host, rx) = ears("may", r#"echo '{"kind":"ready"}'"#);
        ears.listen(&host, &Setup::default(), Purpose::Always, || false);
        assert_eq!(ears.purpose(), None);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn a_helper_that_ignores_stop_is_ended() {
        // sleep in the script's own place: killing it leaves nothing holding the pipe.
        let (ears, host, rx) = ears("deaf", "echo '{\"kind\":\"ready\"}'\nexec sleep 30");
        listen(&ears, &host, Purpose::Hold);
        next(&rx);
        ears.stop();
        let t = Instant::now();
        assert_eq!(next(&rx), told_error(&notices::VOICE_UNFINISHED));
        assert!(t.elapsed() >= STOP_GRACE - TICK, "{:?}", t.elapsed());
        assert_eq!(ears.purpose(), None);
    }

    #[test]
    fn a_helper_that_crashes_or_is_missing_is_said() {
        let (ears, host, rx) = ears("crash", "exit 1");
        listen(&ears, &host, Purpose::Always);
        assert_eq!(next(&rx), told_error(&notices::MIC_NOT_OPEN));
        let gone = Arc::new(Ears::default());
        listen(&gone, &host, Purpose::Always);
        assert_eq!(next(&rx), told_error(&notices::VOICE_HELPER_MISSING));
        assert_eq!(gone.purpose(), None);
    }

    #[test]
    fn always_mode_backs_off_when_the_helper_keeps_ending() {
        assert_eq!(relisten_delay(0), Duration::from_secs(1));
        assert_eq!(relisten_delay(1), Duration::from_secs(2));
        assert_eq!(relisten_delay(3), Duration::from_secs(8));
        assert_eq!(relisten_delay(40), Duration::from_secs(60));
    }

    #[test]
    fn a_cancelled_command_does_not_run() {
        // With the microphone open: it goes on listening, and the next command is taken.
        let script = r#"echo '{"kind":"ready"}'
            echo '{"kind":"final","text":"myDive apri le note"}'
            sleep 1
            echo '{"kind":"final","text":"myDive apri il calendario"}'
            read order
            echo '{"kind":"done"}'"#;
        let (ears, host, rx) = ears("calloff", script);
        listen(&ears, &host, Purpose::Always);
        let until = |wanted: fn(&News) -> bool| {
            std::iter::from_fn(|| Some(next(&rx)))
                .find(&wanted)
                .unwrap()
        };
        until(|n| matches!(n, News::Told(Heard::Countdown { .. })));
        ears.cancel_countdown();
        until(|n| *n == News::Told(Heard::Off));
        assert_eq!(ears.purpose(), Some(Purpose::Always));
        let ran = until(|n| matches!(n, News::Heard(..)));
        assert_eq!(
            ran,
            News::Heard("apri il calendario".into(), Purpose::Always)
        );
    }

    #[test]
    fn a_command_is_cancelled_after_its_listening_ended_too() {
        let script = r#"echo '{"kind":"ready"}'
            echo '{"kind":"final","text":"myDive apri le note"}'
            echo '{"kind":"done"}'"#;
        let (ears, host, rx) = ears("late", script);
        listen(&ears, &host, Purpose::Always);
        while !matches!(next(&rx), News::Told(Heard::Countdown { .. })) {}
        while ears.purpose().is_some() {
            std::thread::sleep(Duration::from_millis(20));
        }
        ears.cancel_countdown();
        assert_eq!(next(&rx), News::Told(Heard::Off));
        // Nothing to run: listen again.
        assert_eq!(next(&rx), News::Heard(String::new(), Purpose::Always));
    }

    #[test]
    fn cancelling_ends_listening_and_only_the_current_one() {
        let ears = Ears::default();
        let child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        *ears.now.lock().unwrap() = Some(Listening {
            id: 7,
            child,
            purpose: Purpose::Hold,
            stopping: false,
        });
        assert!(
            !ears.cancel_listening(6),
            "an older listening is gone already"
        );
        assert_eq!(ears.purpose(), Some(Purpose::Hold));
        assert!(ears.cancel_listening(7));
        assert_eq!(ears.current(), None);
    }
}
