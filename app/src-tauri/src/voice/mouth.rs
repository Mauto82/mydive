//! Speaking for real: the helper reads one short text aloud (`--speak`) and ends. One text at a
//! time; ending the helper is silence at once. What is said is aloud.rs.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::helper::{self, Helper};
use super::log::Log;

/// A text read for longer than this is cut: the helper is stuck, and the microphone waits for it.
const SPEAK_LIMIT: Duration = Duration::from_secs(100);

/// A text being read, for [`Mouth::wait`].
pub struct Speaking {
    id: u64,
    out: ChildStdout,
}

#[derive(Default)]
pub struct Mouth {
    helper: Helper,
    now: Mutex<Option<(u64, Child)>>,
    next: AtomicU64,
}

impl Mouth {
    /// The microphone stays closed while this is true: myDive would hear itself.
    pub fn speaking(&self) -> bool {
        self.now.lock().unwrap().is_some()
    }

    /// Starts reading `text`, in the place of what was being read. `expected` is the language it
    /// is probably in ("it_IT"; empty: the Mac's). None: this Mac cannot, and nothing is said.
    pub fn start(&self, text: &str, expected: &str, log: &mut Log) -> Option<Speaking> {
        // The text is one line, the helper's first.
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() || helper::runs_here().is_err() {
            return None;
        }
        let mut args = vec!["--speak".to_string()];
        if !expected.is_empty() {
            args.extend(["--locale".into(), expected.into()]);
        }
        self.silence();
        let mut now = self.now.lock().unwrap();
        let (mut child, out) = match self.helper.start(&args) {
            Ok(started) => started,
            Err(e) => {
                log.say(&format!("speak: {}", e.text));
                return None;
            }
        };
        if let Some(stdin) = &mut child.stdin {
            let _ = writeln!(stdin, "{line}");
            let _ = stdin.flush();
        }
        // Never the words, as for what is heard.
        log.say(&format!("speak: {} characters", line.chars().count()));
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        if let Some((_, mut old)) = now.replace((id, child)) {
            end(&mut old);
        }
        Some(Speaking { id, out })
    }

    /// Waits until it has been read, or silenced. True when it was read to the end.
    pub fn wait(&self, speaking: Speaking, log: &mut Log) -> bool {
        let Speaking { id, out } = speaking;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        let started = std::time::Instant::now();
        // The helper's lines end when it does.
        while let Ok(line) = rx.recv_timeout(SPEAK_LIMIT.saturating_sub(started.elapsed())) {
            log.say(&line);
        }
        let mut now = self.now.lock().unwrap();
        match now.take_if(|(n, _)| *n == id) {
            Some((_, mut child)) => {
                end(&mut child);
                true
            }
            None => {
                log.say("silenced");
                false
            }
        }
    }

    /// Stops at once. Whether something was being read.
    pub fn silence(&self) -> bool {
        match self.now.lock().unwrap().take() {
            Some((_, mut child)) => {
                end(&mut child);
                true
            }
            None => false,
        }
    }
}

fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use super::*;
    use crate::voice::helper::stand_in;

    fn mouth(name: &str, script: &str) -> Mouth {
        Mouth {
            helper: stand_in(name, script),
            ..Mouth::default()
        }
    }

    fn start(mouth: &Mouth, text: &str) -> Option<Speaking> {
        mouth.start(text, "it_IT", &mut Log::open(None))
    }

    fn wait(mouth: &Mouth, speaking: Speaking) -> bool {
        mouth.wait(speaking, &mut Log::open(None))
    }

    #[test]
    fn a_text_goes_to_the_helper_on_one_line_and_is_over_when_it_ends() {
        let heard = std::env::temp_dir().join(format!("mydive-heard-{}", std::process::id()));
        let script = format!(
            "read text; echo \"$* $text\" > '{}'; echo '{{\"kind\":\"done\"}}'",
            heard.display()
        );
        let mouth = mouth("mouth", &script);
        assert!(start(&mouth, " \n ").is_none(), "nothing to say");
        assert!(!mouth.speaking());
        let speaking = start(&mouth, "Fatto:\nla cartella c'è.").unwrap();
        assert!(mouth.speaking());
        assert!(wait(&mouth, speaking));
        assert!(!mouth.speaking());
        let said = std::fs::read_to_string(heard).unwrap();
        assert_eq!(said, "--speak --locale it_IT Fatto: la cartella c'è.\n");
    }

    #[test]
    fn silence_is_at_once() {
        // sleep in the script's own place: killing it leaves nothing holding the pipe.
        let mouth = Arc::new(mouth("long", "read text\nexec sleep 30"));
        assert!(!mouth.silence(), "nothing was being read");
        let speaking = start(&mouth, "a long answer").unwrap();
        let m = mouth.clone();
        let silencer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            assert!(m.silence());
        });
        let t = Instant::now();
        assert!(!wait(&mouth, speaking));
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        silencer.join().unwrap();
    }

    #[test]
    fn a_new_text_takes_the_place_of_the_one_being_read() {
        let mouth = mouth("two", "read text\nexec sleep 30");
        let first = start(&mouth, "one").unwrap();
        let second = start(&mouth, "two").unwrap();
        assert!(!wait(&mouth, first), "silenced by the second");
        assert!(mouth.speaking(), "and the second goes on");
        mouth.silence();
        assert!(!wait(&mouth, second));
    }
}
