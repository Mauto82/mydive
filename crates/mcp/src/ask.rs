//! The yes or no questions sent to the MCP client (elicitation) instead of a dialog on this
//! machine: in a VM nobody is there to click, and what drives the desktop could.
//!
//! Up to MCP 2025-11-25 the server sends the client a request of its own and waits. From
//! 2026-07-28 it may not: the call itself answers "input required", and the client sends it again
//! with the answer. The call goes on where it was, so it waits here in between ([`Parked`]).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use mydive_core::{Confirmer, Notice};
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ClientResult, ElicitRequest, ElicitRequestParams,
    ElicitResult, ElicitationAction, ElicitationSchema, InputRequest, InputRequiredResult,
    ProgressToken, ProtocolVersion, ServerRequest,
};
use rmcp::service::{PeerRequestOptions, RequestContext};
use rmcp::{ErrorData as McpError, Peer, RoleServer};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::{MydiveServer, error_result, notices};

/// How long a question waits for its answer, unless the caller says otherwise: more than a
/// bridge to a phone waits, so that its no comes first and says why.
pub const ASK_WAIT: Duration = Duration::from_secs(20 * 60);
/// A call that ended without its client coming back for the result is kept this much longer.
const KEPT: Duration = Duration::from_secs(10 * 60);
/// The one field of the form, and the name of the question among those of a result.
const ALLOW: &str = "allow";
/// After this many questions in a row without a yes or a no, no more are asked. A few times it may
/// be somebody asleep; for ever, it would be a message to them every time the wait is over.
pub(crate) const MOST_UNANSWERED: u8 = 3;
/// How many answered questions are remembered, to know an answer that comes twice.
const SPENT: usize = 64;

/// Why there was no yes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum No {
    /// Somebody said no.
    Said,
    /// The question was put, and nothing came back that is a yes or a no.
    Unanswered(String),
    /// Nobody could be asked.
    Unasked(String),
    /// The client gave the call up, or is gone.
    Cancelled,
}

impl No {
    fn unasked(why: impl Into<String>) -> Self {
        Self::Unasked(why.into())
    }

    fn unanswered(why: impl Into<String>) -> Self {
        Self::Unanswered(why.into())
    }

    /// For the client's model. Nothing for a plain no.
    pub(crate) fn why(&self) -> Option<&str> {
        match self {
            Self::Said => None,
            Self::Cancelled => Some("the call was cancelled"),
            Self::Unanswered(why) | Self::Unasked(why) => Some(why),
        }
    }
}

tokio::task_local! {
    /// The way to the client of the call this task runs.
    static LINE: Line;
}

/// How the questions of one call reach its client.
#[derive(Clone)]
pub(crate) struct Line {
    way: Way,
    /// The client cancelled the call, or is gone.
    ct: CancellationToken,
    runtime: Handle,
    /// Where the progress of the call goes now. No token between two rounds: what was sent for a
    /// request must stop when it is answered.
    progress: Arc<Mutex<Option<ProgressToken>>>,
}

#[derive(Clone)]
enum Way {
    Request(Peer<RoleServer>),
    Rounds(mpsc::UnboundedSender<Event>),
    /// The client did not say that it can ask its user.
    Nowhere,
}

/// What a call does that its client must hear of.
enum Event {
    Asks(String, oneshot::Sender<Result<(), No>>),
    Ends(Result<CallToolResponse, McpError>),
}

impl Line {
    pub(crate) fn current() -> Option<Self> {
        LINE.try_with(Clone::clone).ok()
    }

    pub(crate) fn progress(&self) -> Arc<Mutex<Option<ProgressToken>>> {
        self.progress.clone()
    }

    async fn ask(&self, question: String, limit: Duration) -> Result<(), No> {
        match &self.way {
            Way::Request(peer) => self.by_request(peer, question, limit).await,
            Way::Rounds(client) => {
                let (tx, mut rx) = oneshot::channel();
                let gone = || No::unasked("the MCP client went away");
                client.send(Event::Asks(question, tx)).map_err(|_| gone())?;
                tokio::select! {
                    biased;
                    () = self.ct.cancelled() => Err(No::Cancelled),
                    answer = &mut rx => answer.map_err(|_| gone())?,
                    () = tokio::time::sleep(limit) => Err(late(limit)),
                }
            }
            Way::Nowhere => Err(No::unasked(
                "this MCP client cannot put a question to its user (it does not declare \
                 elicitation), and myDive runs with --ask-via client",
            )),
        }
    }

    async fn by_request(
        &self,
        peer: &Peer<RoleServer>,
        question: String,
        limit: Duration,
    ) -> Result<(), No> {
        let request = ServerRequest::ElicitRequest(ElicitRequest::new(form(question)));
        let mut sent = peer
            .send_cancellable_request(request, PeerRequestOptions::no_options())
            .await
            .map_err(|e| No::unasked(format!("the MCP client cannot be reached: {e}")))?;
        let no = tokio::select! {
            biased;
            () = self.ct.cancelled() => No::Cancelled,
            answer = &mut sent.rx => {
                return match answer {
                    Ok(Ok(ClientResult::ElicitResult(answer))) => verdict(answer),
                    Ok(Ok(_)) => Err(No::unanswered(ODD)),
                    // It may have failed with the question already in front of somebody.
                    Ok(Err(e)) => {
                        Err(No::Unanswered(format!("the MCP client answered with an error: {e}")))
                    }
                    Err(_) => Err(No::unasked("the MCP client went away")),
                };
            }
            () = tokio::time::sleep(limit) => late(limit),
        };
        // So that the question does not stay open where nobody waits for it any more.
        let _ = sent.cancel(no.why().map(String::from)).await;
        Err(no)
    }
}

const ODD: &str = "the MCP client sent back something else than a yes or a no";

/// Only an accepted form with `allow` ticked, and nothing else in it, is a yes. A client can leave
/// a box that is not ticked out of the form.
fn verdict(answer: ElicitResult) -> Result<(), No> {
    let form = answer.content.unwrap_or_default();
    match answer.action {
        ElicitationAction::Accept if form == json!({ ALLOW: true }) => Ok(()),
        ElicitationAction::Accept if form == json!({ ALLOW: false }) || form == json!({}) => {
            Err(No::Said)
        }
        ElicitationAction::Decline => Err(No::Said),
        ElicitationAction::Cancel => {
            Err(No::unanswered("the question was closed without an answer"))
        }
        _ => Err(No::unanswered(ODD)),
    }
}

fn late(limit: Duration) -> No {
    let time = match limit.as_secs() {
        s if s < 120 => format!("{s} seconds"),
        s => format!("{} minutes", s / 60),
    };
    No::Unanswered(format!("nobody answered within {time}"))
}

fn form(question: String) -> ElicitRequestParams {
    let schema = ElicitationSchema::builder().required_bool_with(ALLOW, |b| b.title("Allow it"));
    ElicitRequestParams::FormElicitationParams {
        meta: None,
        message: question,
        requested_schema: schema.build_unchecked(),
    }
}

/// A call in MCP 2026-07-28, which outlives the request that began it.
struct Live {
    events: mpsc::UnboundedReceiver<Event>,
    ct: CancellationToken,
    progress: Arc<Mutex<Option<ProgressToken>>>,
}

/// One that waits for its client to come back with an answer. The key it is found by is random,
/// good once, and only with the same tool and arguments: the answer is to that question.
struct Parked {
    call: Live,
    what: (String, Value),
    answer: oneshot::Sender<Result<(), No>>,
    since: Instant,
}

/// Asks through the client of the call under way ([`MydiveServer::asking_client`]).
pub struct ClientConfirmer {
    limit: Duration,
    /// The call that has the desktop.
    line: Mutex<Option<Line>>,
    no: Mutex<Option<No>>,
    /// Questions in a row without a yes or a no.
    unanswered: AtomicU8,
    asking: AtomicBool,
    parked: Mutex<HashMap<String, Parked>>,
    /// The keys of the last ones answered.
    spent: Mutex<VecDeque<String>>,
    gone: CancellationToken,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Default for ClientConfirmer {
    fn default() -> Self {
        Self::new(ASK_WAIT)
    }
}

impl ClientConfirmer {
    /// `limit`: after this long without an answer, it is a no.
    pub fn new(limit: Duration) -> Self {
        Self {
            limit,
            line: Mutex::default(),
            no: Mutex::default(),
            unanswered: AtomicU8::new(0),
            asking: AtomicBool::new(false),
            parked: Mutex::default(),
            spent: Mutex::default(),
            gone: CancellationToken::new(),
        }
    }

    /// The questions from here on are of this call.
    pub(crate) fn take(&self, line: Option<Line>) {
        *lock(&self.line) = line;
        *lock(&self.no) = None;
    }

    /// Why the last question got no yes.
    pub(crate) fn last_no(&self) -> Option<No> {
        lock(&self.no).clone()
    }

    /// Too many questions got no answer: whoever would get the next one is left in peace.
    pub(crate) fn gave_up(&self) -> bool {
        self.unanswered.load(Ordering::Relaxed) >= MOST_UNANSWERED
    }

    /// A question waits for its answer, and the desktop with it.
    pub(crate) fn asking(&self) -> bool {
        self.asking.load(Ordering::Relaxed)
    }

    /// The client is gone: every question is a no and every call stops.
    pub(crate) fn hang_up(&self) {
        self.gone.cancel();
        lock(&self.parked).clear();
    }

    fn put(&self, question: String) -> bool {
        let line = lock(&self.line).clone();
        self.asking.store(true, Ordering::Relaxed);
        let answer = match line {
            Some(line) => line.runtime.block_on(line.ask(question, self.limit)),
            None => Err(No::unasked("no MCP client is there to ask")),
        };
        self.asking.store(false, Ordering::Relaxed);
        if let Some(why) = answer.as_ref().err().and_then(No::why) {
            eprintln!("mydive mcp: taken as a no: {why}");
        }
        let yes = answer.is_ok();
        match &answer {
            Ok(()) | Err(No::Said) => self.unanswered.store(0, Ordering::Relaxed),
            Err(No::Unanswered(_) | No::Cancelled) => {
                let more = self.unanswered.load(Ordering::Relaxed).saturating_add(1);
                self.unanswered.store(more, Ordering::Relaxed);
            }
            Err(No::Unasked(_)) => {}
        }
        *lock(&self.no) = answer.err();
        yes
    }

    /// Runs a tool, with a way for its questions to reach the client.
    pub(crate) async fn call(
        &self,
        server: &MydiveServer,
        mut request: CallToolRequestParams,
        mut context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let rounds = context
            .protocol_version()
            .is_some_and(|v| v >= ProtocolVersion::V_2026_07_28);
        let token = context.meta.get_progress_token();
        // The request ends before its call does, and the call ends with the client.
        let ct = self.gone.child_token();
        let round = std::mem::replace(&mut context.ct, ct.clone());
        if rounds && let Some(key) = request.request_state.take() {
            return self.go_on(&key, request, round, token).await;
        }
        let can_ask = context
            .client_capabilities()
            .and_then(|c| c.elicitation)
            .is_some_and(|e| e.supports_form());
        let progress = Arc::new(Mutex::new(token.clone()));
        let (tx, events) = mpsc::unbounded_channel();
        let line = Line {
            way: match (can_ask, rounds) {
                (false, _) => Way::Nowhere,
                (true, false) => Way::Request(context.peer.clone()),
                (true, true) => Way::Rounds(tx.clone()),
            },
            ct: ct.clone(),
            runtime: Handle::current(),
            progress: progress.clone(),
        };
        let server = server.clone();
        if !rounds {
            let tool = ToolCallContext::new(&server, request, context);
            let call = LINE.scope(line, server.tool_router.call(tool));
            tokio::pin!(call);
            return tokio::select! {
                out = &mut call => out,
                () = round.cancelled() => {
                    ct.cancel();
                    call.await
                }
            };
        }
        let what = what(&request);
        tokio::spawn(async move {
            let tool = ToolCallContext::new(&server, request, context);
            let out = LINE.scope(line, server.tool_router.call(tool)).await;
            let _ = tx.send(Event::Ends(out));
        });
        let call = Live {
            events,
            ct,
            progress,
        };
        self.round(call, what, round, token).await
    }

    /// The client is back with an answer.
    async fn go_on(
        &self,
        key: &str,
        request: CallToolRequestParams,
        round: CancellationToken,
        token: Option<ProgressToken>,
    ) -> Result<CallToolResponse, McpError> {
        let Some(parked) = lock(&self.parked).remove(key) else {
            let known = lock(&self.spent).iter().any(|k| k == key);
            return Ok(error_result(if known {
                "Refused: this answer was used already, and what it allowed may have been done. \
                 Take a new look first, and send the action again (without requestState) only if \
                 it was not: the user is asked again."
            } else {
                "Refused: this answers no question that is open here (its time was over, or \
                 myDive was restarted since), so this call did nothing. Take a new look, and send \
                 the action again without requestState if it is still to be done: the user is \
                 asked again."
            })
            .into());
        };
        {
            let mut spent = lock(&self.spent);
            spent.truncate(SPENT - 1);
            spent.push_front(key.to_string());
        }
        let same = what(&request) == parked.what;
        let answer = request
            .input_responses
            .and_then(|mut all| all.remove(ALLOW))
            .and_then(|a| serde_json::from_value(a).ok())
            .ok_or(No::unanswered("the MCP client came back without an answer"))
            .and_then(verdict);
        // A yes is to the question that was put. A no is a no, whatever it comes with.
        let answer = answer.and_then(|()| match same {
            true => Ok(()),
            false => Err(No::unanswered(
                "the answer came back with another action than the one that was asked about",
            )),
        });
        // Too late: the call has ended with a no, which is the next event.
        let _ = parked.answer.send(answer);
        self.round(parked.call, parked.what, round, token).await
    }

    /// Follows a call until its next question or its end.
    async fn round(
        &self,
        mut call: Live,
        what: (String, Value),
        round: CancellationToken,
        token: Option<ProgressToken>,
    ) -> Result<CallToolResponse, McpError> {
        *lock(&call.progress) = token;
        let event = tokio::select! {
            biased;
            () = round.cancelled() => {
                call.ct.cancel();
                call.events.recv().await
            }
            event = call.events.recv() => event,
        };
        *lock(&call.progress) = None;
        let (question, answer) = match event {
            Some(Event::Asks(question, answer)) => (question, answer),
            Some(Event::Ends(out)) => return out,
            None => return Err(McpError::internal_error("the call ended by itself", None)),
        };
        let mut key = [0; 16];
        getrandom::fill(&mut key).map_err(|e| McpError::internal_error(e.to_string(), None))?;
        let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
        let mut all = lock(&self.parked);
        all.retain(|_, p| p.since.elapsed() < self.limit + KEPT);
        // Looked at under the lock that hang_up empties the list with.
        if self.gone.is_cancelled() {
            return Err(McpError::internal_error("the client is gone", None));
        }
        let parked = Parked {
            call,
            what,
            answer,
            since: Instant::now(),
        };
        all.insert(key.clone(), parked);
        let question = InputRequest::Elicitation(ElicitRequest::new(form(question)));
        let questions = BTreeMap::from([(ALLOW.to_string(), question)]);
        Ok(InputRequiredResult::new(Some(questions), Some(key)).into())
    }
}

fn what(request: &CallToolRequestParams) -> (String, Value) {
    let arguments = request.arguments.clone().unwrap_or_default();
    (request.name.to_string(), Value::Object(arguments))
}

impl Confirmer for ClientConfirmer {
    fn confirm(&self, what: &str) -> bool {
        self.put(format!("myDive wants to run:\n\n{what}"))
    }

    fn ask(&self, question: &Notice) -> bool {
        self.put(notices::from_afar(question))
    }

    fn remote(&self) -> bool {
        true
    }
}
