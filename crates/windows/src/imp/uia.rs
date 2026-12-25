//! UI Automation, Windows' accessibility interface: one thread that talks to it, and an element
//! read in one call.
//!
//! What the elements mean is in elements.rs (the one at a point, the focused one) and controls.rs
//! (the app's list).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR};
use windows::Win32::UI::Accessibility::*;
use windows::core::Interface;

use super::controls::Held;

/// How long an app may take to answer one call, in milliseconds.
const CALL_LIMIT: u32 = 1000;
/// How long a caller waits for the thread: the longest job is the list of controls.
const WAIT: Duration = Duration::from_secs(6);

type Job = Box<dyn FnOnce(&mut Reader) + Send>;

/// The thread's inbox. It keeps the elements, which cannot move between threads, and an app that
/// hangs holds it and not the executor.
static WORKER: Mutex<Option<Sender<Job>>> = Mutex::new(None);

/// Runs `job` on the thread and waits for its answer: `None` when it takes too long, or when
/// UI Automation is not there.
pub fn ask<T: Send + 'static>(job: impl FnOnce(&mut Reader) -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = channel();
    let mut job: Job = Box::new(move |r| {
        let _ = tx.send(job(r));
    });
    {
        let mut worker = WORKER.lock().unwrap_or_else(|e| e.into_inner());
        // Again when the thread has ended (a job that panicked).
        for _ in 0..2 {
            match worker.get_or_insert_with(start).send(job) {
                Ok(()) => return drop_then_wait(worker, &rx),
                Err(back) => {
                    job = back.0;
                    *worker = None;
                }
            }
        }
    }
    None
}

fn drop_then_wait<T, G>(guard: G, rx: &std::sync::mpsc::Receiver<T>) -> Option<T> {
    drop(guard);
    rx.recv_timeout(WAIT).ok()
}

fn start() -> Sender<Job> {
    let (tx, rx) = channel::<Job>();
    std::thread::spawn(move || {
        // Multithreaded, as UI Automation asks of its clients: this thread pumps no messages.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let Ok(mut reader) = Reader::new() else {
            return;
        };
        for job in rx {
            job(&mut reader);
        }
    });
    tx
}

pub struct Reader {
    pub auto: IUIAutomation,
    pub cache: IUIAutomationCacheRequest,
    walker: IUIAutomationTreeWalker,
    every: IUIAutomationCondition,
    /// The controls of the last list, by number.
    pub held: HashMap<u32, Held>,
}

/// What a node is read with, in one call.
const PROPERTIES: [UIA_PROPERTY_ID; 18] = [
    UIA_ControlTypePropertyId,
    UIA_NamePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_IsPasswordPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_ClassNamePropertyId,
    UIA_AutomationIdPropertyId,
    UIA_HelpTextPropertyId,
    UIA_AccessKeyPropertyId,
    UIA_ValueValuePropertyId,
    UIA_ValueIsReadOnlyPropertyId,
    UIA_RangeValueValuePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_IsInvokePatternAvailablePropertyId,
];

/// One element as it was when it was read.
#[derive(Clone)]
pub struct Node {
    pub el: IUIAutomationElement,
    pub kind: UIA_CONTROLTYPE_ID,
    pub name: String,
    /// Left, top, right, bottom.
    pub rect: (i32, i32, i32, i32),
    pub enabled: bool,
    pub offscreen: bool,
    pub password: bool,
    pub focused: bool,
    pub class: String,
    pub id: String,
    pub help: String,
    pub access_key: String,
    /// `None` when it has no value of its own.
    pub value: Option<String>,
    pub read_only: bool,
    pub range: Option<f64>,
    pub toggle: Option<i32>,
    pub selected: Option<bool>,
    pub expanded: Option<i32>,
    pub invokes: bool,
}

impl Node {
    pub fn center(&self) -> Option<(f64, f64)> {
        let (l, t, r, b) = self.rect;
        (r - l > 1 && b - t > 1).then(|| ((l + r) as f64 / 2.0, (t + b) as f64 / 2.0))
    }
}

impl Reader {
    fn new() -> windows::core::Result<Self> {
        unsafe {
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))?;
            if let Ok(limited) = auto.cast::<IUIAutomation2>() {
                let _ = limited.SetConnectionTimeout(CALL_LIMIT);
                let _ = limited.SetTransactionTimeout(CALL_LIMIT);
            }
            let cache = auto.CreateCacheRequest()?;
            for p in PROPERTIES {
                cache.AddProperty(p)?;
            }
            Ok(Self {
                walker: auto.ControlViewWalker()?,
                every: auto.ControlViewCondition()?,
                auto,
                cache,
                held: HashMap::new(),
            })
        }
    }

    pub fn read(&self, el: &IUIAutomationElement) -> Option<Node> {
        node(unsafe { el.BuildUpdatedCache(&self.cache) }.ok()?)
    }

    pub fn window(&self, hwnd: isize) -> Option<Node> {
        let hwnd = HWND(hwnd as *mut _);
        node(unsafe { self.auto.ElementFromHandleBuildCache(hwnd, &self.cache) }.ok()?)
    }

    pub fn at(&self, x: f64, y: f64) -> Option<Node> {
        let at = POINT {
            x: x.round() as i32,
            y: y.round() as i32,
        };
        node(unsafe { self.auto.ElementFromPointBuildCache(at, &self.cache) }.ok()?)
    }

    pub fn focused(&self) -> Option<Node> {
        node(unsafe { self.auto.GetFocusedElementBuildCache(&self.cache) }.ok()?)
    }

    pub fn parent(&self, n: &Node) -> Option<Node> {
        let up = unsafe { self.walker.GetParentElementBuildCache(&n.el, &self.cache) };
        node(up.ok()?)
    }

    /// The node and up to `max` of those around it, innermost first.
    pub fn around(&self, n: Node, max: usize) -> Vec<Node> {
        let mut out = vec![n];
        while out.len() <= max {
            let Some(up) = self.parent(&out[out.len() - 1]) else {
                break;
            };
            out.push(up);
        }
        out
    }

    pub fn children(&self, n: &Node) -> Vec<Node> {
        self.find(n, TreeScope_Children, &self.every)
    }

    /// Every element of these kinds inside.
    pub fn inside(&self, n: &Node, kinds: &[UIA_CONTROLTYPE_ID]) -> Vec<Node> {
        let mut out = Vec::new();
        for k in kinds {
            let value = VARIANT::from(k.0);
            let of_kind = unsafe {
                self.auto
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &value)
            };
            if let Ok(c) = of_kind {
                out.extend(self.find(n, TreeScope_Descendants, &c));
            }
        }
        out
    }

    fn find(&self, n: &Node, scope: TreeScope, wanted: &IUIAutomationCondition) -> Vec<Node> {
        let found = unsafe { n.el.FindAllBuildCache(scope, wanted, &self.cache) };
        let Ok(found) = found else {
            return Vec::new();
        };
        let len = unsafe { found.Length() }.unwrap_or(0);
        (0..len)
            .filter_map(|i| node(unsafe { found.GetElement(i) }.ok()?))
            .collect()
    }
}

fn node(el: IUIAutomationElement) -> Option<Node> {
    // `true`: a property the element does not have comes back as an object, which is none of the
    // types below, and not as a default that would read as "unchecked" or "empty".
    let get = |p: UIA_PROPERTY_ID| unsafe { el.GetCachedPropertyValueEx(p, true) }.ok();
    let text = |p| get(p).filter(|v| v.vt() == VT_BSTR).map(|v| v.to_string());
    let flag = |p| get(p).and_then(|v| bool::try_from(&v).ok());
    let int = |p| get(p).and_then(|v| i32::try_from(&v).ok());
    let rect = unsafe { el.CachedBoundingRectangle() }.unwrap_or_default();
    let password = flag(UIA_IsPasswordPropertyId).unwrap_or(false);
    Some(Node {
        kind: unsafe { el.CachedControlType() }.ok()?,
        name: text(UIA_NamePropertyId).unwrap_or_default(),
        rect: (rect.left, rect.top, rect.right, rect.bottom),
        enabled: flag(UIA_IsEnabledPropertyId).unwrap_or(true),
        offscreen: flag(UIA_IsOffscreenPropertyId).unwrap_or(false),
        password,
        focused: flag(UIA_HasKeyboardFocusPropertyId).unwrap_or(false),
        class: text(UIA_ClassNamePropertyId).unwrap_or_default(),
        id: text(UIA_AutomationIdPropertyId).unwrap_or_default(),
        help: text(UIA_HelpTextPropertyId).unwrap_or_default(),
        access_key: text(UIA_AccessKeyPropertyId).unwrap_or_default(),
        value: text(UIA_ValueValuePropertyId).filter(|_| !password),
        read_only: flag(UIA_ValueIsReadOnlyPropertyId).unwrap_or(false),
        range: get(UIA_RangeValueValuePropertyId).and_then(|v| f64::try_from(&v).ok()),
        toggle: int(UIA_ToggleToggleStatePropertyId),
        selected: flag(UIA_SelectionItemIsSelectedPropertyId),
        expanded: int(UIA_ExpandCollapseExpandCollapseStatePropertyId),
        invokes: flag(UIA_IsInvokePatternAvailablePropertyId).unwrap_or(false),
        el,
    })
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::thread::sleep;

    use super::*;
    use crate::imp::{apps, elements, keyboard, window_list};

    fn focus(when: &str) {
        ask(|r| {
            let chain = r.focused().map(|n| r.around(n, 12)).unwrap_or_default();
            for n in chain {
                println!(
                    "    {} class={:?} id={:?} name={:?} value={:?} key={:?}",
                    n.kind.0, n.class, n.id, n.name, n.value, n.access_key
                );
            }
        });
        println!("  ^ {when}; Return runs {:?}", elements::return_runs());
    }

    fn keys(k: &[&str]) {
        let k: Vec<String> = k.iter().map(|s| s.to_string()).collect();
        keyboard::combo(&k).unwrap();
        sleep(Duration::from_secs(1));
    }

    fn kill_notepad() {
        let _ = Command::new("taskkill")
            .args(["/f", "/im", "notepad.exe"])
            .output();
        sleep(Duration::from_millis(500));
    }

    fn close_explorer() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
        for h in explorers() {
            unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
        }
        sleep(Duration::from_secs(1));
    }

    fn explorers() -> Vec<HWND> {
        let all = window_list::titled().into_iter();
        all.filter(|h| window_list::class(*h) == "CabinetWClass")
            .collect()
    }

    /// Presses ctrl+l, types, and says whether the address bar got it.
    fn address_bar_takes_keys(when: &str) -> bool {
        focus(when);
        keyboard::combo(&["ctrl".into(), "l".into()]).unwrap();
        sleep(Duration::from_millis(200));
        keyboard::type_text("cmd").unwrap();
        sleep(Duration::from_millis(500));
        let took = elements::return_runs().as_deref() == Some("cmd");
        if !took {
            let front = window_list::foreground().and_then(window_list::app_of);
            println!("  the keys went elsewhere, in front {front:?}");
            focus("after typing");
        }
        keys(&["esc"]);
        keys(&["esc"]);
        took
    }

    /// Just started, then brought back from behind another window.
    #[test]
    #[ignore = "takes over the desktop"]
    fn an_app_just_opened_takes_the_first_shortcut() {
        close_explorer();
        let mut seen = Vec::new();
        for how in ["just started", "brought back", "brought back again"] {
            let t0 = std::time::Instant::now();
            apps::open("File Explorer").unwrap();
            println!("  {how}: open after {:?}", t0.elapsed());
            seen.push((how, address_bar_takes_keys(how)));
            apps::open("Notepad").unwrap();
            sleep(Duration::from_secs(1));
        }
        kill_notepad();
        println!("  {seen:?}");
        assert!(seen.iter().all(|(_, took)| *took), "{seen:?}");
    }

    /// Which way of bringing a window back leaves it able to take keys: only measured.
    #[test]
    #[ignore = "takes over the desktop"]
    fn ways_to_the_front() {
        use windows::Win32::UI::WindowsAndMessaging::{
            SW_MINIMIZE, SW_RESTORE, SetForegroundWindow, ShowWindow,
        };
        let mut seen = Vec::new();
        for way in ["asked", "a key first", "alt first", "minimised", "alt+tab"] {
            close_explorer();
            apps::open("File Explorer").unwrap();
            sleep(Duration::from_secs(1));
            let h = explorers()[0];
            apps::open("Notepad").unwrap();
            sleep(Duration::from_secs(1));
            unsafe {
                match way {
                    "a key first" => apps::tap(apps::Tap::Nothing),
                    "alt first" => apps::tap(apps::Tap::Alt),
                    "minimised" => {
                        let _ = ShowWindow(h, SW_MINIMIZE);
                        let _ = ShowWindow(h, SW_RESTORE);
                    }
                    "alt+tab" => keyboard::combo(&["option".into(), "tab".into()]).unwrap(),
                    _ => {}
                }
                if way != "alt+tab" {
                    let _ = SetForegroundWindow(h);
                }
            }
            sleep(Duration::from_millis(500));
            let front = window_list::foreground() == Some(h);
            seen.push((way, front, front && address_bar_takes_keys(way)));
        }
        kill_notepad();
        for (way, front, took) in seen {
            println!("  {way}: in front {front}, takes ctrl+l {took}");
        }
    }

    /// Where the new apps put an open menu and a question: only printed.
    #[test]
    #[ignore = "takes over the desktop"]
    fn what_new_apps_open() {
        let windows = |when: &str| {
            println!("OPEN {when}");
            for h in window_list::on_screen() {
                let id = h.0 as isize;
                let kids = ask(move |r| {
                    let root = r.window(id)?;
                    let inside = r.children(&root);
                    let all: Vec<String> = inside
                        .iter()
                        .map(|n| {
                            format!(
                                "{} {:?} {:?} off {}",
                                n.kind.0, n.class, n.name, n.offscreen
                            )
                        })
                        .collect();
                    let items = r.inside(&root, &[UIA_MenuItemControlTypeId]).len();
                    Some(format!("{items} menu items, children {all:?}"))
                });
                println!(
                    "OPEN   {id} pid {} {:?} {:?} {:?} opaque {} {:?}",
                    window_list::pid_of(h),
                    window_list::class(h),
                    window_list::title(h),
                    window_list::rect_of(h, false),
                    window_list::is_opaque(h),
                    kids.flatten().unwrap_or_default()
                );
            }
            println!("OPEN   in front {:?}", window_list::foreground());
            ask(|r| {
                let chain = r.focused().map(|n| r.around(n, 12)).unwrap_or_default();
                for n in chain {
                    println!(
                        "OPEN     {} {:?} {:?} {:?} {:?}",
                        n.kind.0, n.class, n.id, n.name, n.rect
                    );
                }
            });
        };
        kill_notepad();
        apps::open("Notepad").unwrap();
        sleep(Duration::from_secs(2));
        keyboard::type_text("not saved").unwrap();
        keys(&["option", "f"]);
        windows("the File menu, by alt+f");
        keys(&["esc"]);
        keys(&["esc"]);
        keys(&["ctrl", "w"]);
        windows("the question of a closed tab");
        keys(&["tab"]);
        focus("one tab further");
        keys(&["esc"]);
        kill_notepad();
    }

    #[test]
    #[ignore = "looks at the desktop"]
    fn what_the_taskbar_names() {
        let (w, h) = crate::imp::screen::size().unwrap();
        let mut last = String::new();
        for x in (0..w as i32).step_by(16) {
            let line = ask(move |r| {
                let n = r.at(x as f64, h - 20.0)?;
                Some(format!(
                    "{} class={:?} id={:?} {:?}",
                    n.kind.0, n.class, n.id, n.name
                ))
            })
            .flatten()
            .unwrap_or_default();
            if line != last {
                println!("    x {x}: {line}");
            }
            last = line;
        }
    }

    /// Names and classes are nobody's promise: this prints those the rules rely on.
    #[test]
    #[ignore = "takes over the desktop"]
    fn where_the_focus_is_in_the_shells_windows() {
        kill_notepad();
        apps::open("File Explorer").unwrap();
        sleep(Duration::from_secs(3));
        focus("File Explorer, just opened");
        keys(&["ctrl", "l"]);
        keyboard::type_text("cmd /c echo").unwrap();
        sleep(Duration::from_secs(1));
        focus("its address bar");
        let bar = elements::return_runs();
        keys(&["esc"]);
        keys(&["esc"]);
        keys(&["ctrl", "f"]);
        keyboard::type_text("report").unwrap();
        sleep(Duration::from_secs(1));
        focus("its search field");
        let search = elements::return_runs();
        keys(&["esc"]);
        keys(&["option", "f4"]);
        apps::open("Notepad").unwrap();
        sleep(Duration::from_secs(1));
        keys(&["ctrl", "o"]);
        // A busy machine can take seconds to open it: the keys would go to the document.
        for _ in 0..50 {
            if window_list::foreground().is_some_and(|w| window_list::class(w) == "#32770") {
                break;
            }
            sleep(Duration::from_millis(200));
        }
        sleep(Duration::from_millis(500));
        focus("the name in an Open panel");
        let name = elements::return_runs();
        keys(&["option", "d"]);
        keyboard::type_text("cmd").unwrap();
        sleep(Duration::from_secs(1));
        focus("the address bar of an Open panel");
        let runs = elements::return_runs();
        keys(&["esc"]);
        keys(&["esc"]);
        kill_notepad();
        assert_eq!(bar.as_deref(), Some("cmd /c echo"));
        assert_eq!(runs.as_deref(), Some("cmd"));
        assert_eq!((search, name), (None, None));
    }
}
