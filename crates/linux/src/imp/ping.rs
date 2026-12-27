//! Whether an app has worked through what it was sent: the window manager's question to an app
//! that may hang (_NET_WM_PING), which an app answers when it comes to it in its queue.

use std::thread::sleep;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, EventMask, Window,
};

use super::window_list;
use super::x::{X, connect};

/// The longest wait for an app that is busy.
const PATIENCE: Duration = Duration::from_secs(2);

pub struct Ping {
    x: X,
    window: Window,
    asked: u32,
    /// Until it once does not answer.
    answers: bool,
}

impl Ping {
    /// To the window the keys go to; `None` when its app does not take the question.
    pub fn to_front() -> Option<Self> {
        let window = window_list::foreground()?;
        let x = connect().ok()?;
        let takes = x.numbers(window, "WM_PROTOCOLS");
        if !takes.contains(&x.atom("_NET_WM_PING")) {
            return None;
        }
        // The answer is sent to the root window.
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
        x.conn
            .change_window_attributes(x.root, &events)
            .ok()?
            .check()
            .ok()?;
        Some(Self {
            x,
            window,
            asked: std::process::id() << 8,
            answers: true,
        })
    }

    /// Waits until the app has got to everything sent before. `false` when it does not say.
    pub fn wait(&mut self) -> bool {
        self.answers = self.answers && self.ask().is_some();
        self.answers
    }

    fn ask(&mut self) -> Option<()> {
        self.asked = self.asked.wrapping_add(1);
        let (x, asked) = (&self.x, self.asked);
        let data = [x.atom("_NET_WM_PING"), asked, self.window, 0, 0];
        let question = ClientMessageEvent::new(32, self.window, x.atom("WM_PROTOCOLS"), data);
        x.conn
            .send_event(false, self.window, EventMask::NO_EVENT, question)
            .ok()?;
        x.conn.flush().ok()?;
        let t0 = Instant::now();
        while t0.elapsed() < PATIENCE {
            match x.conn.poll_for_event().ok()? {
                Some(Event::ClientMessage(m)) if m.format == 32 => {
                    let said = m.data.as_data32();
                    if said[0] == data[0] && said[1] == asked {
                        return Some(());
                    }
                }
                Some(_) => {}
                None => sleep(Duration::from_millis(1)),
            }
        }
        None
    }
}
