//! AT-SPI, the accessibility bus of Linux desktops: one thread that talks to it, and an element
//! read with a few calls sent together.
//!
//! What the elements mean is in elements.rs (the one at a point, the focused one), controls.rs
//! (the app's list) and menus.rs.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::future::{join_all, join4};
use mydive_core::region::Rect;
use serde::Serialize;
use serde::de::DeserializeOwned;
use x11rb::protocol::xproto::Window;
use zbus::connection::Builder;
use zbus::{Connection, DynamicType, OwnedObjectPath, OwnedVariant, Type, Variant, block_on};

use super::controls::Held;
use super::window_list;
use super::x::x;

/// How long an app may take to answer one call.
const CALL_LIMIT: Duration = Duration::from_secs(1);
/// How long a caller waits for the thread: the longest job is the list of controls.
const WAIT: Duration = Duration::from_secs(6);
/// Calls sent before waiting for the answers: an app answers them one by one, and each has its own
/// time limit.
const TOGETHER: usize = 128;

pub const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
pub const COMPONENT: &str = "org.a11y.atspi.Component";
pub const ACTION: &str = "org.a11y.atspi.Action";
pub const TEXT: &str = "org.a11y.atspi.Text";
pub const EDITABLE: &str = "org.a11y.atspi.EditableText";
pub const VALUE: &str = "org.a11y.atspi.Value";
pub const SELECTION: &str = "org.a11y.atspi.Selection";
const COLLECTION: &str = "org.a11y.atspi.Collection";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// What the numbers of a place are counted from.
const SCREEN: u32 = 0;
const WINDOW: u32 = 1;

/// AtspiRole, the ones that mean something here.
pub mod role {
    pub const ALERT: u32 = 2;
    pub const CANVAS: u32 = 6;
    pub const CHECK_BOX: u32 = 7;
    pub const CHECK_MENU_ITEM: u32 = 8;
    pub const COLUMN_HEADER: u32 = 10;
    pub const COMBO_BOX: u32 = 11;
    pub const DIALOG: u32 = 16;
    pub const DIRECTORY_PANE: u32 = 17;
    pub const DRAWING_AREA: u32 = 18;
    /// The panel to open or save a file, in GTK 3.
    pub const FILE_CHOOSER: u32 = 19;
    pub const FRAME: u32 = 23;
    pub const ICON: u32 = 26;
    pub const LABEL: u32 = 29;
    pub const LIST: u32 = 31;
    pub const LIST_ITEM: u32 = 32;
    pub const MENU: u32 = 33;
    pub const MENU_BAR: u32 = 34;
    pub const MENU_ITEM: u32 = 35;
    pub const TAB: u32 = 37;
    pub const PANEL: u32 = 39;
    pub const PASSWORD: u32 = 40;
    pub const POPUP_MENU: u32 = 41;
    pub const BUTTON: u32 = 43;
    pub const RADIO_BUTTON: u32 = 44;
    pub const RADIO_MENU_ITEM: u32 = 45;
    pub const SCROLL_BAR: u32 = 48;
    pub const SCROLL_PANE: u32 = 49;
    pub const SLIDER: u32 = 51;
    pub const SPIN_BUTTON: u32 = 52;
    pub const STATUS_BAR: u32 = 54;
    pub const TABLE: u32 = 55;
    pub const TABLE_CELL: u32 = 56;
    pub const TABLE_COLUMN_HEADER: u32 = 57;
    pub const TERMINAL: u32 = 60;
    pub const TEXT: u32 = 61;
    pub const TOGGLE_BUTTON: u32 = 62;
    pub const TREE: u32 = 65;
    pub const TREE_TABLE: u32 = 66;
    pub const UNKNOWN: u32 = 67;
    pub const VIEWPORT: u32 = 68;
    pub const WINDOW: u32 = 69;
    pub const PARAGRAPH: u32 = 73;
    pub const APPLICATION: u32 = 75;
    pub const ENTRY: u32 = 79;
    pub const DOCUMENT_FRAME: u32 = 82;
    pub const HEADING: u32 = 83;
    pub const FORM: u32 = 87;
    pub const LINK: u32 = 88;
    pub const TABLE_ROW: u32 = 90;
    pub const TREE_ITEM: u32 = 91;
    pub const DOCUMENT_SPREADSHEET: u32 = 92;
    pub const DOCUMENT_PRESENTATION: u32 = 93;
    pub const DOCUMENT_TEXT: u32 = 94;
    pub const DOCUMENT_WEB: u32 = 95;
    pub const DOCUMENT_EMAIL: u32 = 96;
    pub const LIST_BOX: u32 = 98;
    pub const STATIC: u32 = 116;
    pub const PUSH_BUTTON_MENU: u32 = 129;
    pub const SWITCH: u32 = 130;
}

/// AtspiStateType: the bits of a node's states.
pub mod state {
    pub const ACTIVE: u32 = 1;
    pub const CHECKED: u32 = 4;
    pub const EDITABLE: u32 = 7;
    pub const ENABLED: u32 = 8;
    pub const EXPANDED: u32 = 10;
    pub const FOCUSABLE: u32 = 11;
    pub const FOCUSED: u32 = 12;
    pub const HORIZONTAL: u32 = 14;
    pub const MULTI_LINE: u32 = 17;
    pub const PRESSED: u32 = 20;
    pub const SELECTABLE: u32 = 22;
    pub const SELECTED: u32 = 23;
    pub const SENSITIVE: u32 = 24;
    pub const SHOWING: u32 = 25;
    /// A scroll bar that goes up and down.
    pub const VERTICAL: u32 = 29;
    pub const INDETERMINATE: u32 = 32;
    pub const IS_DEFAULT: u32 = 39;
    pub const READ_ONLY: u32 = 43;
}

type Job = Box<dyn FnOnce(&mut Reader) + Send>;

/// The thread's inbox. An app that hangs holds the thread and not the executor.
static WORKER: Mutex<Option<Sender<Job>>> = Mutex::new(None);

/// Runs `job` on the thread and waits for its answer: `None` when it takes too long, or when there
/// is no accessibility bus.
pub fn ask<T: Send + 'static>(job: impl FnOnce(&mut Reader) -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = channel();
    let mut job: Job = Box::new(move |r| {
        let _ = tx.send(job(r));
    });
    {
        let mut worker = WORKER.lock().unwrap_or_else(|e| e.into_inner());
        // Again when the thread has ended: a job that panicked, a session that started after.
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

fn drop_then_wait<T, G>(guard: G, rx: &Receiver<T>) -> Option<T> {
    drop(guard);
    rx.recv_timeout(WAIT).ok()
}

fn start() -> Sender<Job> {
    let (tx, rx) = channel::<Job>();
    std::thread::spawn(move || {
        let Some(mut reader) = Reader::new() else {
            return;
        };
        for job in rx {
            // The one who asked gets no answer, as from an app that hangs; the next ones do.
            let _ = catch_unwind(AssertUnwindSafe(|| job(&mut reader)));
        }
    });
    tx
}

/// One call to a service outside the accessibility bus.
async fn plain<T: DeserializeOwned + Type>(
    conn: &Connection,
    (service, path, interface, method): (&str, &str, &str, &str),
    body: &(impl Serialize + DynamicType),
) -> Option<T> {
    let answer = conn
        .call_method(Some(service), path, Some(interface), method, body)
        .await
        .ok()?;
    answer.body().deserialize::<T>().ok()
}

fn session() -> Option<Connection> {
    let b = Builder::session().method_timeout(CALL_LIMIT);
    block_on(b.build()).ok()
}

/// Where the accessibility bus is: the session bus knows, and so does the X server.
fn address() -> Option<String> {
    let known = session().and_then(|c| {
        let at = (
            "org.a11y.Bus",
            "/org/a11y/bus",
            "org.a11y.Bus",
            "GetAddress",
        );
        block_on(plain::<String>(&c, at, &()))
    });
    known
        .or_else(|| {
            let x = x().ok()?;
            String::from_utf8(x.bytes(x.root, "AT_SPI_BUS")).ok()
        })
        .filter(|a| !a.is_empty())
}

pub fn is_there() -> bool {
    ask(|r| r.apps().is_some()).unwrap_or(false)
}

/// Tells the apps that someone reads their controls. Chromium, Firefox, Qt and Electron apps show
/// none until then, and the ones already running show them from now on (not Chromium's pages).
pub fn turn_on() {
    let Some(c) = session() else {
        return;
    };
    let body = ("org.a11y.Status", "IsEnabled", Variant::from(true));
    let at = ("org.a11y.Bus", "/org/a11y/bus", PROPERTIES, "Set");
    let _ = block_on(plain::<()>(&c, at, &body));
}

/// Whether the session says it is locked: GNOME's and KDE's lock screens are no window of their
/// own. `false` where there is no session manager.
pub fn session_is_locked() -> bool {
    static SYSTEM: OnceLock<Option<Connection>> = OnceLock::new();
    let bus = SYSTEM.get_or_init(|| {
        let b = Builder::system().method_timeout(CALL_LIMIT);
        block_on(b.build()).ok()
    });
    let Some(c) = bus else {
        return false;
    };
    let at = (
        "org.freedesktop.login1",
        "/org/freedesktop/login1/session/auto",
        PROPERTIES,
        "Get",
    );
    let body = ("org.freedesktop.login1.Session", "LockedHint");
    let hint: Option<OwnedVariant> = block_on(plain(c, at, &body));
    hint.is_some_and(|v| matches!(&*v, Variant::Bool(true)))
}

/// An element: the app's name on the bus and the element's place in it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Ref {
    pub app: String,
    pub path: String,
}

type RawRef = (String, OwnedObjectPath);

impl Ref {
    fn from_raw((app, path): RawRef) -> Option<Self> {
        let path = path.as_str().to_string();
        (!app.is_empty() && !path.ends_with("/null")).then_some(Self { app, path })
    }
}

/// One element as it was when it was read.
#[derive(Debug, Clone)]
pub struct Node {
    pub at: Ref,
    pub role: u32,
    states: u64,
    pub name: String,
    pub description: String,
    pub children: i32,
    /// On the screen, in the server's coordinates; `None` when it has no place there.
    pub rect: Option<Rect>,
}

impl Node {
    pub fn is(&self, state: u32) -> bool {
        self.states >> state & 1 == 1
    }

    pub fn center(&self) -> Option<(f64, f64)> {
        let r = self.rect?;
        Some((
            (r.left + r.right) as f64 / 2.0,
            (r.top + r.bottom) as f64 / 2.0,
        ))
    }

    pub fn holds(&self, px: f64, py: f64) -> bool {
        self.rect.is_some_and(|r| {
            (r.left as f64..r.right as f64).contains(&px)
                && (r.top as f64..r.bottom as f64).contains(&py)
        })
    }
}

/// How far an app's idea of the screen is from the real one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shift {
    pub dx: i32,
    pub dy: i32,
    /// Asked for places on the screen it says 0, 0 for everything: GTK 4, which only knows its own
    /// window.
    pub in_window: bool,
}

impl Shift {
    fn from(self) -> u32 {
        if self.in_window { WINDOW } else { SCREEN }
    }
}

/// A window and its element.
#[derive(Debug, Clone)]
pub struct Top {
    pub node: Node,
    pub shift: Shift,
}

/// A part of an app's elements, each after the one it is in.
#[derive(Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub kids: Vec<Vec<usize>>,
    /// Stopped before the end.
    pub cut: bool,
}

pub struct Reader {
    conn: Connection,
    pids: HashMap<String, Option<u32>>,
    /// Whether an app is made with GTK 4.
    gtk4: HashMap<String, bool>,
    /// The controls of the last list, by number.
    pub held: HashMap<u32, Held>,
}

async fn call<T: DeserializeOwned + Type>(
    conn: &Connection,
    at: &Ref,
    interface: &str,
    method: &str,
    body: &(impl Serialize + DynamicType),
) -> Option<T> {
    plain(conn, (&at.app, &at.path, interface, method), body).await
}

fn text_of(v: Option<&OwnedVariant>) -> String {
    match v.map(|v| &**v) {
        Some(Variant::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

async fn read(conn: &Connection, at: Ref, shift: Shift) -> Option<Node> {
    // One by one: asked for all of them together, Qt 6 crashes, and the user's work goes with it.
    let one = |name: &'static str| {
        let at = &at;
        async move { call::<OwnedVariant>(conn, at, PROPERTIES, "Get", &(ACCESSIBLE, name)).await }
    };
    let words = join_all(["Name", "Description", "ChildCount"].map(one));
    let role = call::<u32>(conn, &at, ACCESSIBLE, "GetRole", &());
    let states = call::<Vec<u32>>(conn, &at, ACCESSIBLE, "GetState", &());
    let from = shift.from();
    let place = call::<(i32, i32, i32, i32)>(conn, &at, COMPONENT, "GetExtents", &from);
    let (words, role, states, place) = join4(words, role, states, place).await;
    let (role, states) = (role?, states?);
    let rect = place.and_then(|p| rect_from(p, shift));
    Some(Node {
        role,
        states: states
            .iter()
            .take(2)
            .enumerate()
            .fold(0, |a, (i, s)| a | (*s as u64) << (32 * i)),
        name: text_of(words[0].as_ref()),
        description: text_of(words[1].as_ref()),
        children: match words[2].as_deref() {
            Some(Variant::I32(n)) => *n,
            _ => 0,
        },
        rect,
        at,
    })
}

/// An app gives -1, or the lowest number there is, for what has no place on the screen, and GTK 4 a
/// size of millions for something without one: it would be at every point.
fn rect_from((left, top, w, h): (i32, i32, i32, i32), shift: Shift) -> Option<Rect> {
    let sized = |n: i32| (2..1_000_000).contains(&n);
    let on = sized(w) && sized(h) && left > -30_000 && top > -30_000;
    let (left, top) = (left.checked_add(shift.dx)?, top.checked_add(shift.dy)?);
    on.then(|| Rect::new(left, top, left.saturating_add(w), top.saturating_add(h)))
}

/// How much of a tree is read.
pub struct Limits {
    pub until: Instant,
    pub nodes: usize,
    pub depth: usize,
    /// Children read of one element.
    pub children: usize,
}

impl Limits {
    pub fn of(time: Duration) -> Self {
        Self {
            until: Instant::now() + time,
            nodes: 4000,
            depth: 60,
            children: 400,
        }
    }
}

impl Reader {
    fn new() -> Option<Self> {
        let address = address()?;
        let b = Builder::address(address.as_str()).method_timeout(CALL_LIMIT);
        Some(Self {
            conn: block_on(b.build()).ok()?,
            pids: HashMap::new(),
            gtk4: HashMap::new(),
            held: HashMap::new(),
        })
    }

    pub fn call<T: DeserializeOwned + Type>(
        &self,
        at: &Ref,
        interface: &str,
        method: &str,
        body: &(impl Serialize + DynamicType),
    ) -> Option<T> {
        block_on(call(&self.conn, at, interface, method, body))
    }

    /// The same call to many elements, without a body.
    pub fn call_each<T: DeserializeOwned + Type>(
        &self,
        all: &[Ref],
        interface: &str,
        method: &str,
        body: &(impl Serialize + DynamicType),
    ) -> Vec<Option<T>> {
        let mut out = Vec::with_capacity(all.len());
        for some in all.chunks(TOGETHER) {
            let calls = some
                .iter()
                .map(|at| call(&self.conn, at, interface, method, body));
            out.extend(block_on(join_all(calls)));
        }
        out
    }

    pub fn property(&self, at: &Ref, interface: &str, name: &str) -> Option<OwnedVariant> {
        self.call(at, PROPERTIES, "Get", &(interface, name))
    }

    pub fn number(&self, at: &Ref, name: &str) -> Option<f64> {
        match &*self.property(at, VALUE, name)? {
            Variant::F64(v) => Some(*v),
            _ => None,
        }
    }

    pub fn read(&self, at: &Ref, shift: Shift) -> Option<Node> {
        block_on(read(&self.conn, at.clone(), shift))
    }

    fn read_each(&self, all: Vec<Ref>, shift: Shift) -> Vec<Node> {
        let mut out = Vec::with_capacity(all.len());
        for some in all.chunks(TOGETHER) {
            let reads = some.iter().map(|at| read(&self.conn, at.clone(), shift));
            out.extend(block_on(join_all(reads)).into_iter().flatten());
        }
        out
    }

    /// Asks again for the places of what shows and has none: Firefox works them out after the first
    /// question.
    pub fn place(&self, nodes: &mut [Node], shift: Shift) {
        let lost = |n: &Node| n.rect.is_none() && n.is(state::SHOWING);
        let at: Vec<Ref> = nodes
            .iter()
            .filter(|n| lost(n))
            .map(|n| n.at.clone())
            .collect();
        if at.is_empty() {
            return;
        }
        let places: Vec<Option<(i32, i32, i32, i32)>> =
            self.call_each(&at, COMPONENT, "GetExtents", &shift.from());
        for (n, p) in nodes.iter_mut().filter(|n| lost(n)).zip(places) {
            n.rect = p.and_then(|p| rect_from(p, shift));
        }
    }

    fn children(&self, at: &Ref) -> Vec<Ref> {
        self.call::<Vec<RawRef>>(at, ACCESSIBLE, "GetChildren", &())
            .unwrap_or_default()
            .into_iter()
            .filter_map(Ref::from_raw)
            .collect()
    }

    pub fn first_child(&self, at: &Ref) -> Option<Ref> {
        self.child_from(at, ACCESSIBLE, "GetChildAtIndex", 0)
    }

    pub fn parent(&self, at: &Ref) -> Option<Ref> {
        match &*self.property(at, ACCESSIBLE, "Parent")? {
            Variant::Structure(s) => {
                let (Variant::Str(app), Variant::ObjectPath(path)) =
                    (s.fields().first()?, s.fields().get(1)?)
                else {
                    return None;
                };
                Ref::from_raw((app.to_string(), path.to_owned().into()))
            }
            _ => None,
        }
    }

    /// An element and those it is in, nearest first, up to its window.
    pub fn around(&self, node: Node, shift: Shift, most: usize) -> Vec<Node> {
        let mut out = vec![node];
        while out.len() < most {
            let last = &out[out.len() - 1].at;
            let Some(up) = self.parent(last).and_then(|p| self.read(&p, shift)) else {
                break;
            };
            if up.role == role::APPLICATION || out.iter().any(|n| n.at == up.at) {
                break;
            }
            out.push(up);
        }
        out
    }

    /// The apps on the bus; `None` when it does not answer.
    fn apps(&self) -> Option<Vec<Ref>> {
        let root = Ref {
            app: "org.a11y.atspi.Registry".into(),
            path: "/org/a11y/atspi/accessible/root".into(),
        };
        let raw: Vec<RawRef> = self.call(&root, ACCESSIBLE, "GetChildren", &())?;
        Some(raw.into_iter().filter_map(Ref::from_raw).collect())
    }

    fn pid_of(&mut self, app: &str) -> Option<u32> {
        if let Some(known) = self.pids.get(app) {
            return *known;
        }
        let bus = "org.freedesktop.DBus";
        let at = (
            bus,
            "/org/freedesktop/DBus",
            bus,
            "GetConnectionUnixProcessID",
        );
        let pid = block_on(plain(&self.conn, at, &app));
        self.pids.insert(app.into(), pid);
        pid
    }

    fn is_gtk4(&mut self, app: &Ref) -> bool {
        if let Some(known) = self.gtk4.get(&app.app) {
            return *known;
        }
        let Some(name) = self.toolkit(app) else {
            return false;
        };
        let is = name == "GTK";
        self.gtk4.insert(app.app.clone(), is);
        is
    }

    /// The windows a process shows on the bus, and what their places are counted from.
    fn tops_of(&mut self, pid: u32) -> (Vec<Node>, Shift) {
        let mut out = Vec::new();
        let mut shift = Shift::default();
        for app in self.apps().unwrap_or_default() {
            if self.pid_of(&app.app) == Some(pid) {
                let tops = self.children(&app);
                shift.in_window = self.is_gtk4(&app);
                out.extend(self.read_each(tops, shift));
            }
        }
        (out, shift)
    }

    /// The element of a window, and how to correct the places its app gives.
    pub fn top(&mut self, w: Window) -> Option<Top> {
        let (tops, shift) = self.tops_of(window_list::pid_of(w)?);
        match_window(&tops, &Shape::of(w)?, shift)
    }

    /// The elements of several windows of one app, those that have one.
    pub fn tops(&mut self, windows: &[Window]) -> Vec<(Window, Top)> {
        let Some(pid) = windows.iter().find_map(|w| window_list::pid_of(*w)) else {
            return Vec::new();
        };
        let (mut tops, shift) = self.tops_of(pid);
        let mut out = Vec::new();
        for w in windows {
            let found = Shape::of(*w).and_then(|s| match_window(&tops, &s, shift));
            if let Some(t) = found {
                tops.retain(|n| n.at != t.node.at);
                out.push((*w, t));
            }
        }
        out
    }

    /// The elements in one, level by level: `enter` says whether to look inside each.
    pub fn tree(
        &self,
        top: &Node,
        shift: Shift,
        limits: &Limits,
        enter: impl Fn(&Node) -> bool,
    ) -> Tree {
        let mut t = Tree {
            nodes: vec![top.clone()],
            kids: vec![Vec::new()],
            cut: false,
        };
        let mut level = vec![0];
        for _ in 0..limits.depth {
            let inside: Vec<usize> = level
                .into_iter()
                .filter(|i| t.nodes[*i].children != 0 && enter(&t.nodes[*i]))
                .collect();
            if inside.is_empty() {
                break;
            }
            level = Vec::new();
            for some in inside.chunks(TOGETHER) {
                if Instant::now() > limits.until || t.nodes.len() > limits.nodes {
                    t.cut = true;
                    return t;
                }
                let at: Vec<Ref> = some.iter().map(|i| t.nodes[*i].at.clone()).collect();
                let lists: Vec<Option<Vec<RawRef>>> =
                    self.call_each(&at, ACCESSIBLE, "GetChildren", &());
                let mut refs = Vec::new();
                let mut parents = HashMap::new();
                for (i, list) in some.iter().zip(lists) {
                    let list = list.unwrap_or_default();
                    t.cut |= list.len() > limits.children;
                    for r in list.into_iter().take(limits.children) {
                        if let Some(r) = Ref::from_raw(r) {
                            parents.insert(r.clone(), *i);
                            refs.push(r);
                        }
                    }
                }
                for some in refs.chunks(TOGETHER) {
                    if Instant::now() > limits.until || t.nodes.len() > limits.nodes {
                        t.cut = true;
                        return t;
                    }
                    for n in self.read_each(some.to_vec(), shift) {
                        let Some(parent) = parents.get(&n.at) else {
                            continue;
                        };
                        let i = t.nodes.len();
                        t.kids[*parent].push(i);
                        t.nodes.push(n);
                        t.kids.push(Vec::new());
                        level.push(i);
                    }
                }
            }
        }
        t
    }

    /// The elements inside one that have all these states and one of these roles, any when there are
    /// none: in one question, or one after the other in what shows when the app's toolkit does not
    /// answer such questions (GTK 4, Qt).
    pub fn find(&self, top: &Node, shift: Shift, states: &[u32], roles: &[u32]) -> Vec<Node> {
        if let Some(found) = self.matching(top, shift, states, roles) {
            return found;
        }
        let limits = Limits::of(Duration::from_millis(700));
        let t = self.tree(top, shift, &limits, |n| n.is(state::SHOWING));
        let fits = |n: &Node| {
            states.iter().all(|s| n.is(*s)) && (roles.is_empty() || roles.contains(&n.role))
        };
        t.nodes.into_iter().skip(1).filter(fits).collect()
    }

    fn matching(
        &self,
        top: &Node,
        shift: Shift,
        states: &[u32],
        roles: &[u32],
    ) -> Option<Vec<Node>> {
        const ALL: i32 = 1;
        const ANY: i32 = 2;
        const IN_ORDER: u32 = 1;
        let mut has = vec![0i32; 2];
        for s in states {
            has[*s as usize / 32] |= 1 << (s % 32);
        }
        let highest = roles.iter().max().map_or(0, |r| *r as usize / 32 + 1);
        let mut is = vec![0i32; highest.max(4)];
        for r in roles {
            is[*r as usize / 32] |= 1 << (r % 32);
        }
        let rule = (
            has,
            ALL,
            HashMap::<String, String>::new(),
            ALL,
            is,
            if roles.is_empty() { ALL } else { ANY },
            Vec::<String>::new(),
            ALL,
            false,
        );
        let body = (rule, IN_ORDER, 400i32, true);
        let found: Vec<RawRef> = self.call(&top.at, COLLECTION, "GetMatches", &body)?;
        let found = found.into_iter().filter_map(Ref::from_raw).collect();
        Some(self.read_each(found, shift))
    }

    /// The element another one is tied to: the label of a field.
    pub fn related(&self, at: &Ref, kind: u32) -> Option<Ref> {
        let all: Vec<(u32, Vec<RawRef>)> = self.call(at, ACCESSIBLE, "GetRelationSet", &())?;
        let (_, mut refs) = all.into_iter().find(|(k, r)| *k == kind && !r.is_empty())?;
        Ref::from_raw(refs.swap_remove(0))
    }

    /// The element a method gives for a number: the child selected first.
    pub fn child_from(&self, at: &Ref, interface: &str, method: &str, i: i32) -> Option<Ref> {
        Ref::from_raw(self.call(at, interface, method, &i)?)
    }

    pub fn set_property(&self, at: &Ref, interface: &str, name: &str, value: Variant<'_>) {
        let _ = self.call::<()>(at, PROPERTIES, "Set", &(interface, name, value));
    }

    /// What the app says is at a point inside an element.
    pub fn child_at(&self, at: &Ref, x: i32, y: i32, shift: Shift) -> Option<Ref> {
        let body = (x - shift.dx, y - shift.dy, shift.from());
        Ref::from_raw(self.call(at, COMPONENT, "GetAccessibleAtPoint", &body)?)
    }

    pub fn integer(&self, at: &Ref, interface: &str, name: &str) -> Option<i32> {
        match &*self.property(at, interface, name)? {
            Variant::I32(n) => Some(*n),
            _ => None,
        }
    }

    /// What its app is made with: "gtk" is GTK 3, "GTK" is GTK 4.
    pub fn toolkit(&self, at: &Ref) -> Option<String> {
        let app = Ref {
            app: at.app.clone(),
            path: "/org/a11y/atspi/accessible/root".into(),
        };
        let name = self.property(&app, "org.a11y.atspi.Application", "ToolkitName");
        name.map(|n| text_of(Some(&n)))
    }

    /// How long a field's text is.
    pub fn length(&self, at: &Ref) -> Option<i32> {
        self.integer(at, TEXT, "CharacterCount")
    }

    /// A field's text, unless it is longer than this.
    pub fn text(&self, at: &Ref, most: i32) -> Option<String> {
        let all = self.length(at)?;
        if all > most {
            return None;
        }
        self.beginning(at, most)
    }

    /// The first characters of a field's text. Firefox gives nothing at all when asked for more
    /// than there are.
    pub fn beginning(&self, at: &Ref, most: i32) -> Option<String> {
        let end = self.length(at)?.min(most);
        if end == 0 {
            return Some(String::new());
        }
        self.call(at, TEXT, "GetText", &(0i32, end))
    }
}

/// What the X server says of a window, to find its element.
struct Shape {
    title: String,
    window: Rect,
    /// With the window manager's border and title bar.
    frame: Rect,
    /// The titles of the same app's other windows.
    others: Vec<String>,
}

impl Shape {
    fn of(w: Window) -> Option<Self> {
        let window = window_list::rect_of(w)?;
        Some(Self {
            title: window_list::title(w),
            window,
            frame: window_list::frame_rect(w).unwrap_or(window),
            others: window_list::beside(w)
                .into_iter()
                .map(window_list::title)
                .collect(),
        })
    }
}

/// How far apart two rectangles can be and still be one window: some toolkits count the window
/// manager's border, others their own shadow.
const NEAR: i32 = 80;

fn near(a: &Rect, b: &Rect) -> bool {
    let close = |x: i32, y: i32| (x - y).abs() <= NEAR;
    close(a.left, b.left)
        && close(a.top, b.top)
        && close(a.right, b.right)
        && close(a.bottom, b.bottom)
}

fn same_size(a: &Rect, b: &Rect) -> bool {
    let close = |x: i32, y: i32| (x - y).abs() <= NEAR;
    close(a.right - a.left, b.right - b.left) && close(a.bottom - a.top, b.bottom - b.top)
}

fn match_window(tops: &[Node], w: &Shape, from: Shift) -> Option<Top> {
    // Chromium's own Save panel is not on the bus, and the window under it is in the same place.
    let theirs = |n: &Node| !n.name.is_empty() && n.name != w.title && w.others.contains(&n.name);
    let placed = |n: &Node| {
        !from.in_window
            && n.rect
                .is_some_and(|r| near(&r, &w.window) || near(&r, &w.frame))
    };
    let titled = |n: &Node| !w.title.is_empty() && n.name == w.title;
    let whole = |n: &Node| {
        let kinds = [role::FRAME, role::WINDOW, role::DIALOG, role::ALERT];
        kinds.contains(&n.role) || n.is(state::ACTIVE)
    };
    let sized = |n: &Node| n.rect.is_some_and(|r| same_size(&r, &w.window));
    let find = |test: &dyn Fn(&Node) -> bool| tops.iter().find(|n| !theirs(n) && test(n));
    let node = find(&|n| titled(n) && placed(n))
        .or_else(|| find(&placed))
        .or_else(|| find(&|n| titled(n) && sized(n)))
        .or_else(|| find(&titled))
        .or_else(|| find(&|n| sized(n) && whole(n) && n.is(state::SHOWING)))?;
    let mut node = node.clone();
    let shift = match node.rect {
        // GTK 4 adds up the corners from the window down, and the window's own is its border, which
        // comes before 0: it is there twice.
        Some(r) if from.in_window => {
            node.rect = Some(w.window);
            Shift {
                dx: w.window.left - 2 * r.left,
                dy: w.window.top - 2 * r.top,
                ..from
            }
        }
        // Counted from its window all the same: the corner says by how much.
        Some(r) if !placed(&node) => {
            node.rect = Some(w.window);
            Shift {
                dx: w.window.left - r.left,
                dy: w.window.top - r.top,
                ..from
            }
        }
        _ => from,
    };
    Some(Top { node, shift })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, role: u32, rect: (i32, i32, i32, i32)) -> Node {
        Node {
            at: Ref {
                app: ":1.5".into(),
                path: format!("/{name}{}", rect.0),
            },
            role,
            states: 1 << state::SHOWING,
            name: name.into(),
            description: String::new(),
            children: 1,
            rect: Some(Rect::new(rect.0, rect.1, rect.2, rect.3)),
        }
    }

    fn shape(title: &str, r: (i32, i32, i32, i32)) -> Shape {
        let window = Rect::new(r.0, r.1, r.2, r.3);
        let frame = Rect::new(r.0 - 1, r.1 - 20, r.2 + 1, r.3 + 5);
        Shape {
            title: title.into(),
            window,
            frame,
            others: Vec::new(),
        }
    }

    #[test]
    fn a_window_finds_its_element_by_place_and_title() {
        let tops = [
            node("notes", role::FRAME, (0, 0, 600, 400)),
            node("notes", role::FRAME, (300, 280, 900, 680)),
            node("", role::WINDOW, (320, 330, 500, 600)),
        ];
        let at = |t: &str, r| match_window(&tops, &shape(t, r), Shift::default()).unwrap();
        assert_eq!(at("notes", (301, 300, 899, 675)).node.at, tops[1].at);
        assert_eq!(at("", (320, 330, 500, 600)).node.at, tops[2].at);
        assert_eq!(at("notes", (301, 300, 899, 675)).shift, Shift::default());
        assert!(
            match_window(&tops, &shape("other", (900, 0, 950, 40)), Shift::default()).is_none()
        );
    }

    #[test]
    fn a_window_without_an_element_does_not_get_the_one_under_it() {
        let tops = [node("Page - Chromium", role::FRAME, (10, 10, 1060, 790))];
        let mut panel = shape("Save File", (1, 20, 1125, 795));
        panel.others = vec!["Page - Chromium".into()];
        assert!(match_window(&tops, &panel, Shift::default()).is_none());
        // A dialog can have another name on the bus: GTK 3 says Question.
        let tops = [
            node("notes", role::FRAME, (320, 160, 960, 650)),
            node("Question", role::ALERT, (366, 344, 914, 475)),
        ];
        let mut dialog = shape("Save Changes", (366, 344, 914, 475));
        dialog.others = vec!["notes".into()];
        let found = match_window(&tops, &dialog, Shift::default()).unwrap();
        assert_eq!(found.node.at, tops[1].at);
    }

    #[test]
    fn an_app_that_counts_from_its_window_is_corrected() {
        // As GNOME Text Editor says them, with its window's corner at 580, 0.
        let tops = [node("notes", role::FRAME, (-5, -5, 695, 515))];
        let from = Shift {
            in_window: true,
            ..Shift::default()
        };
        let top = match_window(&tops, &shape("notes", (580, 0, 1280, 520)), from).unwrap();
        assert_eq!(top.node.rect, Some(Rect::new(580, 0, 1280, 520)));
        // The content begins inside the border, at 585, 5.
        assert_eq!(
            rect_from((-5, -5, 690, 510), top.shift),
            Some(Rect::new(585, 5, 1275, 515))
        );
        let tops = [node("Calculator", role::FRAME, (0, 0, 400, 500))];
        let of = shape("Calculator", (500, 200, 900, 700));
        let top = match_window(&tops, &of, Shift::default()).unwrap();
        assert_eq!((top.shift.dx, top.shift.dy), (500, 200));
    }
}
