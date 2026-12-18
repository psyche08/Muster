//! Orca's chats, driven while the app runs: the link the daemon reads on a
//! period and one controller per listed chat (ADR 0011).
//!
//! The runtime reports what waits for a person and what runs. Every
//! change goes through [`super::rpc`], bound to the launch of Orca the link
//! was checked on. Nothing is sent twice: an operation Orca may have
//! carried out is asked about, never repeated.
//!
//! Orca's control is always on (ADR 0011): the driver builds the link
//! wherever Orca's home is known. The request and result shapes used here come from Orca 1.4.278's installed code and are
//! not confirmed on a running instance (ADR 0011, "To confirm on a running
//! instance").

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use muster_proto::v1::QuestionAnswer;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::create::{self, Launched};
use super::journal::{self, Prompt, Turn};
use super::options::{self, Choices};
use super::rpc::{self, CallError, Request};
use super::source;
use super::start;
use super::store::{self, Lease};
use crate::app_link::Host;
use crate::controller::{Controller, ControllerEvent, ProcessIdentity, ProcessState};
use crate::model::{ControllerKind, PendingInteraction, SessionState};
use crate::{AgentService, Error};

mod reads;
mod terminal;
pub use terminal::{PaneCheck, PaneProcess, Terminal};

/// How often the daemon reads the link.
const PERIOD: Duration = Duration::from_secs(2);
/// How long Orca may stay silent on a read or an answer.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long Orca may stay silent on a send.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// How long Orca may stay silent while it starts a chat.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(60);
/// How often an operation waiting for a started Orca looks again.
const START_POLL: Duration = Duration::from_millis(500);

/// The prefix of an interaction id: `orca-prompt:<item id>@<revision>`.
const PROMPT: &str = "orca-prompt:";
/// Orca holds a message sent during a turn in its queue only when it
/// offers this.
const QUEUED_MESSAGES: &str = "agent-session.queued-messages.v2";

/// What a refused change means. Only a refusal Orca is known to give
/// before it starts anything says that nothing changed
/// ([`rpc::Refusal::not_started`]); any other leaves the outcome unknown,
/// so that the change is never made again under a new operation id.
impl From<rpc::Refusal> for Error {
    fn from(refusal: rpc::Refusal) -> Self {
        if refusal.already_resolved() {
            Error::Conflict(crate::display!(agent_errors::ALREADY_ANSWERED_ORCA))
        } else if refusal.stale() {
            Error::Conflict(crate::display!(
                agent_errors::CHANGED_ORCA_SINCE_READ_READ_AGAIN
            ))
        } else if refusal.not_started() {
            Error::Unavailable(crate::display!(
                agent_errors::ORCA_REFUSED_UNCHANGED,
                code = refusal.code,
                message = refusal.message
            ))
        } else if refusal.outcome_unknown() {
            Error::UnknownOutcome(crate::display!(
                agent_errors::ORCA_DOES_NOT_KNOW_WHAT_BECAME
            ))
        } else {
            Error::UnknownOutcome(crate::display!(
                agent_errors::ORCA_REFUSED_UNKNOWN,
                code = refusal.code,
                message = refusal.message
            ))
        }
    }
}

/// What a failed change means.
impl From<CallError> for Error {
    fn from(error: CallError) -> Self {
        match error {
            CallError::NotSent(why) => {
                Error::Unavailable(crate::display!(agent_errors::ORCA_NOT_SENT, why = why))
            }
            CallError::Unknown(why) => {
                Error::UnknownOutcome(crate::display!(agent_errors::ORCA_FAILED, why = why))
            }
            CallError::Refused(refusal) => refusal.into(),
        }
    }
}

/// A read that failed changed nothing, whatever came back.
fn unread(error: CallError) -> Error {
    Error::Unavailable(crate::display!(agent_errors::ORCA_UNCHANGED, error = error))
}

/// Whether a `sendRecorded` result says the message is recorded. Only an
/// explicit `true` is evidence.
fn recorded(result: &Value) -> bool {
    result["recorded"] == true || (result["ok"] == true && result["value"]["recorded"] == true)
}

/// What one chat shows: its state, what waits for a person, its last turn.
#[derive(Clone, Debug, PartialEq)]
struct View {
    state: SessionState,
    prompts: Vec<Prompt>,
    turn: Option<Turn>,
}

fn interaction_id(prompt: &Prompt) -> String {
    format!("{PROMPT}{}@{}", prompt.item_id, prompt.revision)
}

/// What an option is called on a card: its label, or its id when Orca gave
/// it none.
fn option_name(option: &muster_proto::v1::QuestionOption) -> &str {
    if option.label.is_empty() {
        &option.id
    } else {
        &option.label
    }
}

impl View {
    fn interactions(&self, session: &str) -> Vec<PendingInteraction> {
        self.prompts
            .iter()
            .map(|prompt| {
                if !prompt.approval {
                    return PendingInteraction {
                        id: interaction_id(prompt),
                        session: session.into(),
                        kind: "question".into(),
                        prompt: String::new(),
                        options: Vec::new(),
                        questions: prompt.questions.clone(),
                        optional: false,
                        actions: Vec::new(),
                    };
                }
                let card = prompt.questions.first();
                let text = match card {
                    Some(card) if !card.header.is_empty() && !card.prompt.is_empty() => {
                        format!("{}: {}", card.header, card.prompt)
                    }
                    Some(card) if !card.prompt.is_empty() => card.prompt.clone(),
                    Some(card) => card.header.clone(),
                    None => prompt.title.clone(),
                };
                PendingInteraction {
                    id: interaction_id(prompt),
                    session: session.into(),
                    kind: "approval".into(),
                    prompt: text,
                    options: card
                        .map(|card| {
                            card.options
                                .iter()
                                .map(|option| option_name(option).to_owned())
                                .collect()
                        })
                        .unwrap_or_default(),
                    questions: Vec::new(),
                    optional: false,
                    actions: Vec::new(),
                }
            })
            .collect()
    }
}

/// One read of the store: every chat that may be doing something.
#[derive(Clone, Debug, Default, PartialEq)]
struct Snapshot {
    /// The store's stamp at the read; `None` when the read failed, so the
    /// next refresh reads again.
    stamp: Option<(SystemTime, u64)>,
    /// Whether the session records were read. A chat they show at rest has
    /// no view, and is idle only when they were read.
    catalog: bool,
    views: HashMap<String, View>,
}

impl Snapshot {
    fn interactions(&self, session: &str) -> Vec<PendingInteraction> {
        self.views
            .get(session)
            .map(|view| view.interactions(session))
            .unwrap_or_default()
    }

    /// A chat the read did not have to look into is idle.
    fn state(&self, session: &str) -> SessionState {
        match self.views.get(session) {
            Some(view) => view.state,
            None if self.catalog => SessionState::Idle,
            None => SessionState::Unknown,
        }
    }
}

/// What a chat is bound to: the launch of Orca and the runtime that launch
/// serves. Orca can start its runtime anew inside one launch, and a binding
/// made under one runtime id is void under the next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Serving {
    process: ProcessIdentity,
    runtime: Arc<str>,
}

impl Serving {
    fn of(link: &rpc::Link) -> Self {
        Self {
            process: link.process(),
            runtime: link.runtime_id().into(),
        }
    }

    fn is(&self, link: &rpc::Link) -> bool {
        self.process == link.process() && *self.runtime == *link.runtime_id()
    }
}

#[derive(Clone)]
enum Status {
    /// Orca's runtime could not be read. The launch that served it last is
    /// kept while it is not known to have exited, so that its exit is
    /// still noticed.
    Unreachable(Option<ProcessIdentity>),
    Live(Arc<rpc::Link>, Snapshot),
    /// The launch that served it exited.
    Gone(ProcessIdentity),
}

impl Status {
    /// The launch that serves the runtime now.
    fn process(&self) -> Option<ProcessIdentity> {
        match self {
            Status::Live(link, _) => Some(link.process()),
            _ => None,
        }
    }

    /// The launch whose controllers are still attached: the one that
    /// serves now, or the one that served last and has not exited.
    fn served(&self) -> Option<ProcessIdentity> {
        match self {
            Status::Live(link, _) => Some(link.process()),
            Status::Unreachable(process) => *process,
            Status::Gone(_) => None,
        }
    }

    fn shown(&self, process: ProcessIdentity) -> Option<&Snapshot> {
        match self {
            Status::Live(link, snapshot) if link.process() == process => Some(snapshot),
            _ => None,
        }
    }
}

/// Who serves the runtime socket, for a call a controller makes between
/// two reads of the link. The daemon's [`Host`] verified the launch at the
/// last read; here the kernel names the socket's process and only that
/// launch's pid is accepted. As with every link, a pid reused inside one
/// period would be noticed at the next read, not by this call.
struct Launch(ProcessIdentity);

impl Host for Launch {
    fn verify(&self, pid: u32) -> Option<ProcessIdentity> {
        (pid == self.0.pid).then_some(self.0)
    }
    fn exited(&self, _: ProcessIdentity) -> bool {
        false
    }
    #[cfg(unix)]
    fn socket_peer(&self, socket: &std::os::unix::net::UnixStream) -> Option<u32> {
        crate::deepseek_app::peer_pid(socket)
    }
}

#[derive(Clone)]
struct PendingSend {
    /// Muster's operation.
    operation: String,
    /// The operation id Orca was given for it.
    orca: String,
    confirmation: Option<crate::control_guard::Confirmation>,
}

/// Orca's live link. Orca's control is always on (ADR 0011): the link
/// reads the runtime whenever Orca serves one.
pub struct Bridge {
    home: PathBuf,
    db: PathBuf,
    offline: bool,
    operations: Option<PathBuf>,
    status: Mutex<Status>,
    /// The send of each chat that Orca has not confirmed.
    pending: Mutex<HashMap<String, PendingSend>>,
    /// The last confirmed send of each chat.
    confirmed: Mutex<HashMap<String, String>>,
    /// The Codex and Claude Code sessions Orca's terminals run (ADR 0011).
    hosting: Mutex<terminal::Hosting>,
    /// The prompt to each of those sessions that Orca has not confirmed.
    prompts: Mutex<HashMap<String, terminal::PendingPrompt>>,
    /// The last confirmed prompt to each of those sessions.
    prompted: Mutex<HashMap<String, String>>,
    /// Where each of those sessions' terminal was at the last successful
    /// read, kept when Orca stops answering (ADR 0011).
    marks: Mutex<HashMap<String, super::ax_fallback::Mark>>,
    /// The sessions whose last prompt found Orca's runtime unreachable
    /// before anything was dispatched, and when.
    unreachable: Mutex<HashMap<String, std::time::Instant>>,
    /// The CLIs in Orca's terminals that Orca's identity record does not
    /// name, found by their own processes (ADR 0011).
    adopted: Mutex<HashMap<String, terminal::Adopted>>,
    /// When Muster starts an Orca that is not running (ADR 0011).
    starter: start::Starter,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// A new Orca operation id for a request that is made once.
fn fresh_id() -> Result<String, Error> {
    let mut entropy = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut entropy);
    rpc::operation_id(now_ms(), entropy)
}

/// The part of an Orca operation id that follows from Muster's operation:
/// sixteen bytes of a hash over what the request is for.
fn mark(purpose: &str, subject: &str, operation: &str) -> [u8; 16] {
    let mut hasher = Sha256::new();
    for part in [purpose, subject, operation] {
        hasher.update(part.as_bytes());
        hasher.update(b"\0");
    }
    let digest = hasher.finalize();
    let mut mark = [0u8; 16];
    mark.copy_from_slice(&digest[..16]);
    mark
}

/// A send's mark, so that the send can be found again after a daemon
/// restart.
fn send_mark(session: &str, operation: &str) -> [u8; 16] {
    mark("muster.orca.send", session, operation)
}

impl Bridge {
    /// The link of the Orca whose data directory is `home`. It reads
    /// nothing until the daemon refreshes it.
    #[cfg(all(test, unix))]
    fn new(home: PathBuf) -> Arc<Self> {
        Self::configured(home, true, None)
    }
    pub(super) fn configured(
        home: PathBuf,
        offline: bool,
        operations: Option<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db: home.join(store::DB),
            offline,
            operations,
            home,
            status: Mutex::new(Status::Unreachable(None)),
            pending: Mutex::new(HashMap::new()),
            confirmed: Mutex::new(HashMap::new()),
            hosting: Mutex::new(terminal::Hosting::default()),
            prompts: Mutex::new(HashMap::new()),
            prompted: Mutex::new(HashMap::new()),
            marks: Mutex::new(HashMap::new()),
            unreachable: Mutex::new(HashMap::new()),
            adopted: Mutex::new(HashMap::new()),
            starter: start::Starter::default(),
        })
    }

    /// When Muster starts an Orca that is not running (ADR 0011).
    pub fn starter(&self) -> &start::Starter {
        &self.starter
    }

    /// The instance of Orca the link is read on. When no Orca runs and
    /// Muster may start one, it is started in the background, hidden, at
    /// the next read, and its runtime is waited for up to [`start::WAIT`]
    /// (ADR 0011). An Orca that runs but does not answer is not waited for:
    /// the error is the one [`Self::serving`] gives.
    pub async fn serving_or_start(&self) -> Result<Serving, Error> {
        let refused = match self.serving() {
            Ok(at) => return Ok(at),
            Err(error) => error,
        };
        let absent = matches!(
            &*self.status.lock().unwrap(),
            Status::Unreachable(None) | Status::Gone(_)
        );
        let asked = std::time::Instant::now();
        if self.offline || !absent || !self.starter.want(asked) {
            return Err(refused);
        }
        let deadline = tokio::time::Instant::now() + start::WAIT;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(START_POLL).await;
            crate::control_guard::check()?;
            if let Ok(at) = self.serving() {
                return Ok(at);
            }
            if self.starter.declined_since(asked) {
                return Err(refused);
            }
        }
        Err(Error::Unavailable(crate::display!(
            agent_errors::ORCA_STARTED_DID_NOT_ANSWER,
            seconds = start::WAIT.as_secs()
        )))
    }

    fn live(&self, at: &Serving) -> Option<(Arc<rpc::Link>, Snapshot)> {
        match &*self.status.lock().unwrap() {
            Status::Live(link, snapshot) if at.is(link) => Some((link.clone(), snapshot.clone())),
            _ => None,
        }
    }

    fn view(&self, at: &Serving, session: &str) -> Option<View> {
        self.live(at)?.1.views.get(session).cloned()
    }

    /// Reads the chats that may be doing something. The store is read only
    /// when it changed since `previous`.
    fn snapshot(&self, previous: &Snapshot) -> Snapshot {
        if !self.offline {
            return Snapshot::default();
        }
        let stamp = crate::discovery::sqlite_stamp(&self.db).ok();
        if stamp.is_some() && stamp == previous.stamp {
            return previous.clone();
        }
        let catalog = match store::sessions(&self.db) {
            Ok(catalog) => catalog,
            Err(error) => {
                log::debug!(target: "agent", "Orca's session store is not read: {error}");
                return Snapshot {
                    stamp: None,
                    catalog: false,
                    views: previous.views.clone(),
                };
            }
        };
        let mut views = HashMap::new();
        let mut whole = true;
        for session in catalog.sessions.iter().filter(|s| s.listable()) {
            let open = session.last_turn.as_ref().is_some_and(|turn| turn.open);
            if !open && session.lease != Lease::Live {
                continue;
            }
            let Ok(waiting) = journal::waiting(&self.db, &session.id) else {
                // What it does is not known this time, and it is not taken
                // for idle: the prompts read last stay listed (Orca checks
                // an answer's revision itself), no turn is named, and the
                // store is read again at the next refresh.
                whole = false;
                views.insert(
                    session.id.clone(),
                    View {
                        state: SessionState::Unknown,
                        prompts: previous
                            .views
                            .get(&session.id)
                            .map(|view| view.prompts.clone())
                            .unwrap_or_default(),
                        turn: None,
                    },
                );
                continue;
            };
            let state = if !waiting.prompts.is_empty() {
                SessionState::WaitingApproval
            } else if open && session.lease == Lease::Live {
                SessionState::Running
            } else {
                session.persisted_state()
            };
            views.insert(
                session.id.clone(),
                View {
                    state,
                    prompts: waiting.prompts,
                    turn: waiting.turn,
                },
            );
        }
        Snapshot {
            stamp: stamp.filter(|_| whole),
            catalog: true,
            views,
        }
    }

    /// Finds the running Orca and reads it, bound to its launch.
    fn read(&self, host: &dyn Host) -> Status {
        let previous = self.status.lock().unwrap().clone();
        // The launch read last still answers: keep its link.
        if let Status::Live(link, snapshot) = &previous
            && link.call(host, &Request::status(), TIMEOUT).is_ok()
        {
            return Status::Live(link.clone(), self.snapshot(snapshot));
        }
        let config = rpc::Config {
            enabled: true,
            home: self.home.clone(),
        };
        match rpc::Link::open(&config, host) {
            Ok(link) => {
                // What was read under another launch or another runtime is
                // not carried over.
                let known = match &previous {
                    Status::Live(old, snapshot) if Serving::of(old).is(&link) => snapshot.clone(),
                    _ => Snapshot::default(),
                };
                Status::Live(Arc::new(link), self.snapshot(&known))
            }
            Err(error) => {
                log::debug!(target: "agent", "Orca's runtime: {error}");
                let served = match &previous {
                    Status::Gone(process) => Some(*process),
                    other => other.served(),
                };
                match served {
                    Some(process) if host.exited(process) => Status::Gone(process),
                    served => Status::Unreachable(served),
                }
            }
        }
    }

    /// One request to the instance a chat is bound to.
    fn operate(
        &self,
        at: &Serving,
        request: &Request,
        limit: Duration,
    ) -> Result<Value, CallError> {
        let Some((link, _)) = self.live(at) else {
            return Err(CallError::NotSent(
                "it is not running in the launch this session was read from".into(),
            ));
        };
        link.call(&Launch(at.process), request, limit)
    }

    /// A change, and what Orca made of it.
    fn change(&self, at: &Serving, request: &Request, limit: Duration) -> Result<Value, Error> {
        self.operate(at, request, limit)
            .and_then(rpc::outcome)
            .map_err(Error::from)
    }

    /// The Orca operation ids a send may have gone out under: the one this
    /// daemon holds, then the ones Orca's own record has for it.
    // Keep only the opaque operation ID in Muster's own state. Registration
    // precedes the write. After a crash only sendRecorded can prove receipt.
    fn operation_ids(
        &self,
        session: &str,
        mark: &str,
        reserve: Option<&str>,
    ) -> Result<Vec<String>, Error> {
        if self.offline {
            return store::operations(&self.db, session, mark);
        }
        let Some(root) = &self.operations else {
            return Err(Error::Io("missing operation directory".into()));
        };
        let failed = |e: std::io::Error| Error::Io(e.to_string());
        let path = root.join(mark);
        if let Some(id) = reserve {
            use std::io::Write;
            std::fs::create_dir_all(root).map_err(failed)?;
            match std::fs::File::create_new(&path) {
                Ok(mut file) => {
                    file.write_all(id.as_bytes())
                        .and_then(|()| file.sync_all())
                        .map_err(failed)?;
                    #[cfg(unix)]
                    std::fs::File::open(root)
                        .and_then(|d| d.sync_all())
                        .map_err(failed)?;
                    return Ok(vec![]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(failed(e)),
            }
        }
        let id = std::fs::read_to_string(path).map_err(failed)?;
        if !rpc::valid_operation_id(&id) || !id.ends_with(mark) {
            return Err(Error::Io("invalid operation binding".into()));
        }
        Ok(vec![id])
    }
    fn sent_as(&self, session: &str, operation: &str) -> Vec<String> {
        let mut ids = Vec::new();
        if let Some(row) = self
            .pending
            .lock()
            .unwrap()
            .get(session)
            .filter(|row| row.operation == operation)
        {
            ids.push(row.orca.clone());
        }
        let mark = hex::encode(send_mark(session, operation));
        for id in self.operation_ids(session, &mark, None).unwrap_or_default() {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }

    /// Read-only evidence that Orca recorded the message of a send. `false`
    /// is "not shown", never "not sent".
    fn lookup(&self, at: &Serving, session: &str, operation: &str) -> Result<bool, Error> {
        let shown = self.sent_as(session, operation).iter().any(|id| {
            Request::send_recorded(session, id)
                .ok()
                .and_then(|request| self.operate(at, &request, TIMEOUT).ok())
                .is_some_and(|result| recorded(&result))
        });
        if !shown {
            return Ok(false);
        }
        // A send found only in Orca's record (this daemon started since)
        // has no row to settle.
        if !self.settle(session, operation)? {
            self.confirmed
                .lock()
                .unwrap()
                .insert(session.into(), operation.into());
        }
        Ok(true)
    }

    /// The instance of Orca the link is read on. An error says why no chat
    /// can be created now; nothing was asked of Orca.
    pub fn serving(&self) -> Result<Serving, Error> {
        match &*self.status.lock().unwrap() {
            Status::Live(link, _) => Ok(Serving::of(link)),
            _ => Err(Error::Unavailable(crate::display!(
                agent_errors::ORCA_NOT_RUNNING_MAC_ORCA_VERSION
            ))),
        }
    }

    /// Starts a chat in the Orca workspace at `directory` with `text` as
    /// its first message, under Orca's default agent (ADR 0011, section
    /// 11). The two reads that choose the workspace and the agent create
    /// nothing. The launch is one request under one operation id: a reply
    /// that is lost is asked for again with that same request, which Orca
    /// answers from its record of the operation, and a second silence is
    /// an unknown outcome. Blocking.
    pub fn create(
        &self,
        at: Serving,
        operation: &str,
        directory: &str,
        text: &str,
    ) -> Result<Launched, Error> {
        self.create_as(at, operation, directory, text, None)
    }

    /// The agents a chat can be started under in the Orca workspace at
    /// `directory`. Two reads; nothing is created. Blocking.
    pub fn agents(&self, at: &Serving, directory: &str) -> Result<Vec<create::Offered>, Error> {
        let Some((link, _)) = self.live(at) else {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::ORCA_FAILED,
                why = "it is no longer running in the launch that was read"
            )));
        };
        let (_, installed) = Self::workspace(&link, &Launch(at.process), directory)?;
        Ok(installed.offered())
    }

    /// The workspace at `directory` and the agents installed for it.
    fn workspace(
        link: &rpc::Link,
        host: &Launch,
        directory: &str,
    ) -> Result<(create::Workspace, create::Installed), Error> {
        let shown = match link.call(host, &Request::worktree_show(directory)?, TIMEOUT) {
            Ok(shown) => shown,
            Err(CallError::Refused(refusal)) if refusal.code == "selector_not_found" => {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::ORCA_HAS_NO_WORKSPACE_AT_DIRECTORY
                )));
            }
            Err(CallError::Refused(refusal)) => {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::ORCA_WORKSPACE_LOOKUP_REFUSED,
                    code = refusal.code
                )));
            }
            Err(other) => return Err(unread(other)),
        };
        let workspace = create::workspace(&shown)?;
        let found = link
            .call(
                host,
                &Request::installed_agents(&workspace.id, workspace.host.as_deref())?,
                TIMEOUT,
            )
            .map_err(unread)?;
        let installed = create::installed(&found)?;
        Ok((workspace, installed))
    }

    /// [`Bridge::create`] under `agent` rather than Orca's default. The
    /// agent must be one Orca lists as installed and enabled for the
    /// workspace; no other agent is started in its place.
    pub fn create_as(
        &self,
        at: Serving,
        operation: &str,
        directory: &str,
        text: &str,
        agent: Option<&str>,
    ) -> Result<Launched, Error> {
        // The reads, the launch and its one repeat all go out on this link.
        let Some((link, _)) = self.live(&at) else {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::ORCA_NOT_CREATED,
                why = "it is no longer running in the launch that was read"
            )));
        };
        let host = Launch(at.process);
        let (workspace, installed) = Self::workspace(&link, &host, directory)?;
        let agent = installed.chosen(agent)?;
        let id = rpc::operation_id(now_ms(), mark("muster.orca.launch", directory, operation))?;
        let replay = link.host().offers(rpc::LAUNCH_REPLAY_REQUIRED);
        let request = Request::launch(&id, agent, &workspace.id, text, replay)?;
        let launch = || link.call(&host, &request, LAUNCH_TIMEOUT);
        let result = match launch() {
            // The first attempt may have created the chat, whatever the
            // second one met.
            Err(CallError::Unknown(_)) => launch().map_err(|error| {
                Error::UnknownOutcome(crate::display!(
                    agent_errors::ORCA_LAUNCH_UNCONFIRMED,
                    error = error
                ))
            })?,
            other => other?,
        };
        // A launch's result is not wrapped as a session mutation's is; a
        // shape that does not name a chat is an unknown outcome there.
        create::launched(&result)
    }

    /// Records a send Orca confirmed: the daemon's own record first, then
    /// this link's. `Ok(false)` when this link neither holds a send of this
    /// operation nor settled it already. A record that cannot be written
    /// keeps the send held, and the outcome is not "not sent": Orca has the
    /// message.
    fn settle(&self, session: &str, operation: &str) -> Result<bool, Error> {
        let confirmation = {
            let pending = self.pending.lock().unwrap();
            match pending.get(session) {
                Some(row) if row.operation == operation => row.confirmation.clone(),
                // Another caller that asked about the same send settled it.
                _ => {
                    let confirmed = self.confirmed.lock().unwrap();
                    return Ok(confirmed.get(session).is_some_and(|op| op == operation));
                }
            }
        };
        // Disk work, outside the lock.
        if let Some(confirm) = confirmation
            && let Err(error) = confirm()
        {
            return Err(Error::UnknownOutcome(crate::display!(
                agent_errors::ORCA_TOOK_RECORD_FAILED,
                error = error
            )));
        }
        let mut pending = self.pending.lock().unwrap();
        if pending
            .get(session)
            .is_some_and(|row| row.operation == operation)
        {
            pending.remove(session);
        }
        self.confirmed
            .lock()
            .unwrap()
            .insert(session.into(), operation.into());
        Ok(true)
    }

    /// Gives up the hold of a send that provably wrote nothing.
    fn release(&self, session: &str, operation: &str) {
        let mut pending = self.pending.lock().unwrap();
        if pending
            .get(session)
            .is_some_and(|row| row.operation == operation)
        {
            pending.remove(session);
        }
    }

    fn send(
        &self,
        at: &Serving,
        session: &str,
        operation: Option<String>,
        text: &str,
        confirmation: Option<crate::control_guard::Confirmation>,
    ) -> Result<(), Error> {
        // A send nobody named cannot be asked about later; it still gets
        // an id of its own.
        let operation = match operation {
            Some(operation) => operation,
            None => format!("unnamed-{}", fresh_id()?),
        };
        let id = rpc::operation_id(now_ms(), send_mark(session, &operation))?;
        // One unconfirmed send per chat. Whether one is held and taking
        // the hold are one step under the lock, so two sends cannot both
        // find the chat free.
        loop {
            let held = {
                let mut pending = self.pending.lock().unwrap();
                match pending.get(session) {
                    Some(held) => Some(held.operation.clone()),
                    None => {
                        if self.confirmed.lock().unwrap().get(session) == Some(&operation) {
                            return Ok(());
                        }
                        pending.insert(
                            session.to_owned(),
                            PendingSend {
                                operation: operation.clone(),
                                orca: id.clone(),
                                confirmation: confirmation.clone(),
                            },
                        );
                        None
                    }
                }
            };
            let Some(held) = held else { break };
            if !self.lookup(at, session, &held)? {
                return Err(Error::Unconfirmed {
                    operation: held,
                    message: crate::display!(agent_errors::PREVIOUS_ORCA_SEND_UNCONFIRMED),
                });
            }
            if held == operation {
                return Ok(());
            }
        }
        // The hold is taken. Every way out that wrote nothing gives it
        // back; every other keeps it.
        let Some((link, snapshot)) = self.live(at) else {
            self.release(session, &operation);
            return Err(CallError::NotSent(
                "it is not running in the launch this session was read from".into(),
            )
            .into());
        };
        // Without Orca's queue a message sent during a turn would steer
        // that turn, which is not what a send means here.
        let queue = link.host().offers(QUEUED_MESSAGES);
        if !queue && snapshot.state(session) != SessionState::Idle {
            self.release(session, &operation);
            return Err(Error::Unavailable(crate::display!(
                agent_errors::ORCA_VERSION_CANNOT_HOLD_MESSAGE_WHILE
            )));
        }
        let request = match Request::send(session, &id, text, queue) {
            Ok(request) => request,
            Err(error) => {
                self.release(session, &operation);
                return Err(error);
            }
        };
        // An earlier reservation of this operation, from a daemon that ran
        // before this one: a record is the send, and nothing is written a
        // second time. A record that cannot be read proves nothing either
        // way, so nothing is written then.
        let mark = hex::encode(send_mark(session, &operation));
        match self.operation_ids(session, &mark, Some(&id)) {
            Err(error) => {
                self.release(session, &operation);
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::ORCA_SEND_RECORD_UNREADABLE,
                    error = error
                )));
            }
            Ok(found) if !found.is_empty() => {
                return if self.lookup(at, session, &operation)? {
                    Ok(())
                } else {
                    Err(Error::UnknownOutcome(crate::display!(
                        agent_errors::ORCA_ALREADY_TOOK_SEND_WAITING_RECORD
                    )))
                };
            }
            Ok(_) => {}
        }
        let answer = link
            .call(&Launch(at.process), &request, SEND_TIMEOUT)
            .and_then(rpc::outcome);
        match answer {
            Ok(_) => {
                if self.settle(session, &operation)? {
                    Ok(())
                } else {
                    Err(Error::UnknownOutcome(crate::display!(
                        agent_errors::ORCA_TOOK_MESSAGE_BUT_SEND_RELEASED
                    )))
                }
            }
            Err(CallError::NotSent(why)) => {
                self.release(session, &operation);
                Err(CallError::NotSent(why).into())
            }
            Err(CallError::Refused(refusal)) if refusal.not_started() => {
                self.release(session, &operation);
                Err(refusal.into())
            }
            // No answer, an answer that cannot be read, or a refusal that
            // does not say nothing started: Orca is asked once whether it
            // has the message, and the send is never written again.
            Err(error) => {
                if self.lookup(at, session, &operation)? {
                    Ok(())
                } else {
                    Err(match error {
                        CallError::Refused(refusal) => refusal.into(),
                        _ => Error::UnknownOutcome(crate::display!(
                            agent_errors::WAITING_ORCA_RECORD_MESSAGE_NOT_SENT
                        )),
                    })
                }
            }
        }
    }
}

/// One Orca chat, driven through the runtime one app launch serves.
pub struct Chat {
    session: String,
    at: Serving,
    bridge: Arc<Bridge>,
}

impl Chat {
    fn new(session: String, at: Serving, bridge: Arc<Bridge>) -> Arc<Self> {
        Arc::new(Self {
            session,
            at,
            bridge,
        })
    }

    /// The waiting prompt an interaction id names, as it was last read.
    fn prompt(&self, interaction: &str) -> Result<Prompt, Error> {
        self.bridge
            .view(&self.at, &self.session)
            .and_then(|view| {
                view.prompts
                    .into_iter()
                    .find(|prompt| interaction_id(prompt) == interaction)
            })
            .ok_or_else(|| {
                Error::NotFound(crate::display!(
                    agent_errors::INTERACTION_MISSING,
                    interaction = interaction
                ))
            })
    }

    /// Runs one change off the runtime and reads its outcome.
    async fn change(&self, request: Request) -> Result<Value, Error> {
        let (bridge, at) = (self.bridge.clone(), self.at.clone());
        crate::control_guard::spawn_blocking(move || bridge.change(&at, &request, TIMEOUT))
            .await
            .map_err(|e| Error::UnknownOutcome(e.to_string().into()))?
    }

    /// Asks Orca for the chat's model and effort choices.
    async fn options(&self) -> Result<Value, CallError> {
        let request =
            Request::options(&self.session).map_err(|e| CallError::NotSent(e.to_string()))?;
        let (bridge, at) = (self.bridge.clone(), self.at.clone());
        tokio::task::spawn_blocking(move || bridge.operate(&at, &request, TIMEOUT))
            .await
            .map_err(|e| CallError::NotSent(e.to_string()))?
    }

    /// The chat's choices, read before anything is changed.
    async fn choices(&self) -> Result<Choices, Error> {
        options::parse(&self.options().await.map_err(unread)?)
    }

    /// The chat's choices, read again after a change; a failure is the
    /// reason alone, for the caller to say what was changed before it.
    async fn choices_again(&self) -> Result<Choices, String> {
        let result = self.options().await.map_err(|e| format!("Orca: {e}"))?;
        options::parse(&result).map_err(|error| match error {
            Error::Unavailable(why) => why.into(),
            other => other.to_string(),
        })
    }

    async fn set_option(&self, key: &str, value: &str) -> Result<(), Error> {
        let request = Request::set_option(&self.session, &fresh_id()?, key, value)?;
        self.change(request).await.map(|_| ())
    }
}

#[async_trait]
impl Controller for Chat {
    fn reports_delivery(&self) -> bool {
        // `rpc::Link::call` marks the attempt before every changing request.
        true
    }
    fn kind(&self) -> ControllerKind {
        ControllerKind::Plugin
    }
    fn session_id(&self) -> String {
        self.session.clone()
    }
    fn state(&self) -> SessionState {
        self.bridge
            .live(&self.at)
            .map_or(SessionState::Unknown, |(_, snapshot)| {
                snapshot.state(&self.session)
            })
    }
    fn process_identity(&self) -> ProcessIdentity {
        self.at.process
    }
    /// Ended also when the same launch serves another runtime: this
    /// controller's binding is void then, and the next refresh replaces it.
    fn process_state(&self) -> ProcessState {
        match &*self.bridge.status.lock().unwrap() {
            Status::Live(link, _) if self.at.is(link) => ProcessState::Running,
            Status::Live(..) => ProcessState::Ended,
            Status::Gone(process) if *process == self.at.process => ProcessState::Ended,
            _ => ProcessState::Unknown,
        }
    }
    fn pending(&self) -> Vec<PendingInteraction> {
        self.bridge
            .live(&self.at)
            .map(|(_, snapshot)| snapshot.interactions(&self.session))
            .unwrap_or_default()
    }

    async fn send(&self, text: &str) -> Result<(), Error> {
        let operation = crate::control_guard::current_operation().filter(|s| !s.is_empty());
        let confirmation = crate::control_guard::current_delivery().and_then(|d| d.confirmation());
        let (bridge, at, session, text) = (
            self.bridge.clone(),
            self.at.clone(),
            self.session.clone(),
            text.to_owned(),
        );
        crate::control_guard::spawn_blocking(move || {
            bridge.send(&at, &session, operation, &text, confirmation)
        })
        .await
        .map_err(|e| Error::UnknownOutcome(e.to_string().into()))?
    }

    async fn lookup_send(&self, operation: &str) -> Result<bool, Error> {
        let (bridge, at, session, operation) = (
            self.bridge.clone(),
            self.at.clone(),
            self.session.clone(),
            operation.to_owned(),
        );
        tokio::task::spawn_blocking(move || bridge.lookup(&at, &session, &operation))
            .await
            .map_err(|e| Error::Unavailable(e.to_string().into()))?
    }

    fn release_unconfirmed(&self, operation: &str) -> Result<(), Error> {
        // A hold is given up only after Orca was asked whether it has the
        // message.
        if self.bridge.lookup(&self.at, &self.session, operation)?
            || self
                .bridge
                .confirmed
                .lock()
                .unwrap()
                .get(&self.session)
                .is_some_and(|op| op == operation)
        {
            return Err(Error::Conflict(crate::display!(
                agent_errors::ORCA_ALREADY_RECORDED_ORIGINAL_MESSAGE
            )));
        }
        let mut pending = self.bridge.pending.lock().unwrap();
        match pending.get(&self.session) {
            Some(row) if row.operation == operation => {
                pending.remove(&self.session);
                Ok(())
            }
            Some(_) => Err(Error::Conflict(crate::display!(
                agent_errors::ANOTHER_ORCA_SEND_UNCONFIRMED
            ))),
            None => Ok(()),
        }
    }

    fn confirm_delivered(
        &self,
        operation: &str,
        persist: &crate::control_guard::Confirmation,
    ) -> Result<(), Error> {
        persist()?;
        let mut pending = self.bridge.pending.lock().unwrap();
        if pending
            .get(&self.session)
            .is_some_and(|row| row.operation == operation)
        {
            pending.remove(&self.session);
            self.bridge
                .confirmed
                .lock()
                .unwrap()
                .insert(self.session.clone(), operation.to_owned());
        }
        Ok(())
    }

    async fn respond(&self, interaction: &str, option: &str, answer: &str) -> Result<(), Error> {
        let prompt = self.prompt(interaction)?;
        if !prompt.approval {
            return Err(Error::Invalid(crate::display!(
                daemon_errors::USE_STRUCTURED_QUESTION_CARD
            )));
        }
        if !answer.is_empty() {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ORCA_APPROVAL_TAKES_NO_TEXT
            )));
        }
        // The card shows names; Orca is told the id of the one option that
        // carries the chosen name.
        let mut named = prompt
            .questions
            .first()
            .map(|card| card.options.as_slice())
            .unwrap_or_default()
            .iter()
            .filter(|candidate| option_name(candidate) == option);
        let chosen = match (named.next(), named.next()) {
            (Some(chosen), None) if !chosen.id.is_empty() => chosen,
            _ => {
                return Err(Error::Invalid(crate::display!(
                    agent_errors::OPTION_NOT_OFFERED_2
                )));
            }
        };
        let request = Request::respond_to_approval(
            &self.session,
            &fresh_id()?,
            &prompt.item_id,
            prompt.revision.max(0) as u64,
            &chosen.id,
        )?;
        self.change(request).await.map(|_| ())
    }

    async fn answer_questions(
        &self,
        interaction: &str,
        answers: &[QuestionAnswer],
    ) -> Result<(), Error> {
        let prompt = self.prompt(interaction)?;
        if prompt.approval {
            return Err(Error::Invalid(crate::display!(
                agent_errors::CHOOSE_ONE_APPROVAL_OPTIONS
            )));
        }
        let pending = self
            .pending()
            .into_iter()
            .find(|pending| pending.id == interaction)
            .ok_or_else(|| {
                Error::NotFound(crate::display!(
                    agent_errors::INTERACTION_MISSING,
                    interaction = interaction
                ))
            })?;
        let plans = crate::questions::validate(&pending, answers)?;
        let mut replies = Vec::new();
        for plan in plans {
            let given = answers
                .iter()
                .find(|answer| answer.question_id == plan.question.id)
                .ok_or_else(|| {
                    Error::Invalid(crate::display!(agent_errors::MISSING_QUESTION_ANSWER))
                })?;
            // An option Orca gave no id cannot be named back to it.
            if plan.question.id.is_empty() || given.option_ids.iter().any(String::is_empty) {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::QUESTION_CANNOT_ANSWERED_FROM_HERE_ANSWER
                )));
            }
            replies.push(rpc::Answer {
                question_id: plan.question.id,
                option_ids: given.option_ids.clone(),
                other: (!plan.text.is_empty()).then_some(plan.text),
            });
        }
        let request = Request::respond_to_question(
            &self.session,
            &fresh_id()?,
            &prompt.item_id,
            prompt.revision.max(0) as u64,
            &replies,
        )?;
        self.change(request).await.map(|_| ())
    }

    /// The choices come from Orca each time, and a choice is set by the
    /// value Orca listed under the name. Orca applies it to the next turn.
    async fn model_options(
        &self,
        set: Option<(&str, &str)>,
    ) -> Result<muster_proto::v1::AgentChatOptions, Error> {
        let mut choices = self.choices().await?;
        let (model, effort) = set.unwrap_or_default();
        if !model.is_empty() {
            let value = choices.model(model)?.to_owned();
            self.set_option(options::MODEL, &value).await?;
            // The efforts offered are those of the model now chosen.
            choices = match self.choices_again().await {
                Ok(choices) => choices,
                Err(why) if effort.is_empty() => {
                    return Err(Error::Unavailable(crate::display!(
                        agent_errors::MODEL_CHANGED_CHOICES_UNREAD,
                        why = why
                    )));
                }
                Err(why) => {
                    return Err(Error::Conflict(crate::display!(
                        agent_errors::MODEL_CHANGED_EFFORT_NOT_UNREAD,
                        why = why
                    )));
                }
            };
        }
        if !effort.is_empty() {
            let set = match choices.effort(effort) {
                Ok(value) => self.set_option(options::EFFORT, value).await,
                Err(error) => Err(error),
            };
            let changed = match set {
                Ok(()) if model.is_empty() => "The effort was changed",
                Ok(()) => "The model and the effort were changed",
                Err(error) if model.is_empty() => return Err(error),
                // The first of the two changes was made.
                Err(Error::UnknownOutcome(why)) => {
                    return Err(Error::UnknownOutcome(crate::display!(
                        agent_errors::MODEL_CHANGED_EFFORT_UNKNOWN,
                        why = why
                    )));
                }
                Err(Error::Invalid(why) | Error::Unavailable(why) | Error::Conflict(why)) => {
                    return Err(Error::Conflict(crate::display!(
                        agent_errors::MODEL_CHANGED_EFFORT_NOT,
                        why = why
                    )));
                }
                Err(error) => return Err(error),
            };
            choices = self.choices_again().await.map_err(|why| {
                Error::Unavailable(crate::display!(
                    agent_errors::CHANGED_CHOICES_UNREAD,
                    changed = changed,
                    why = why
                ))
            })?;
        }
        Ok(choices.shown(&self.session))
    }

    async fn queued_action(
        &self,
        interaction: &str,
        action: crate::queue::Action,
    ) -> Result<(), Error> {
        // The queue is read again: Orca is told the message id its store
        // has now, and a row that changed since it was shown is not found.
        let (bridge, session) = (self.bridge.clone(), self.session.clone());
        let rows = tokio::task::spawn_blocking(move || {
            if bridge.offline {
                source::queued(&bridge.db, &session)
            } else {
                bridge.cards(&session)
            }
        })
        .await
        .map_err(|e| Error::Unavailable(e.to_string().into()))??;
        let card = rows
            .into_iter()
            .find(|(_, row)| row.id == interaction)
            .map(|(card, _)| card)
            .ok_or_else(|| {
                Error::NotFound(crate::display!(
                    agent_errors::QUEUED_MESSAGE_CHANGED_ALREADY_SENT
                ))
            })?;
        let id = fresh_id()?;
        let request = match action {
            crate::queue::Action::SendNow => {
                Request::queued_message_send(&self.session, &id, &card.message_id)?
            }
            crate::queue::Action::Delete => {
                Request::queued_message_delete(&self.session, &id, &card.message_id)?
            }
        };
        let result = self.change(request).await?;
        if action == crate::queue::Action::SendNow {
            return Ok(());
        }
        match result["deleted"].as_bool() {
            Some(true) => Ok(()),
            Some(false) => Err(Error::Conflict(crate::display!(
                agent_errors::ORCA_NO_LONGER_HELD_MESSAGE_QUEUE
            ))),
            None => Err(Error::UnknownOutcome(crate::display!(
                agent_errors::ORCA_DID_NOT_SAY_WHETHER_MESSAGE
            ))),
        }
    }

    async fn interrupt(&self) -> Result<(), Error> {
        // The turn named is the one last read, so a turn that started
        // since is not the one stopped.
        let turn = self
            .bridge
            .view(&self.at, &self.session)
            .and_then(|view| view.turn)
            .filter(|turn| turn.state == "running")
            .ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::ORCA_SHOWS_NO_RUNNING_TURN_STOP
                ))
            })?;
        let request = Request::cancel(&self.session, &fresh_id()?, &turn.id)?;
        let result = self.change(request).await?;
        match result["cancelled"].as_bool() {
            Some(true) => Ok(()),
            Some(false) => Err(Error::Conflict(crate::display!(
                agent_errors::ORCA_HAD_NO_RUNNING_TURN_STOP
            ))),
            None => Err(Error::UnknownOutcome(crate::display!(
                agent_errors::ORCA_DID_NOT_SAY_WHETHER_TURN
            ))),
        }
    }

    async fn stop(&self) {}
}

impl crate::app_link::AppLink for Bridge {
    fn period(&self) -> Duration {
        PERIOD
    }
    fn refresh(self: Arc<Self>, agent: &AgentService, host: &dyn Host) {
        refresh(agent, &self, host);
    }
    fn as_any(self: Arc<Self>) -> Arc<dyn std::any::Any + Send + Sync> {
        self
    }
}

/// Starts Orca, hidden, when the read found none and Muster may start it
/// now (ADR 0011).
fn start_if_absent(bridge: &Bridge, status: &Status, host: &dyn Host) {
    let seen = match status {
        Status::Live(..) => start::Seen::Live,
        Status::Unreachable(Some(_)) => start::Seen::Process,
        Status::Unreachable(None) | Status::Gone(_) => start::Seen::Absent,
    };
    if !bridge.starter.after_read(seen, std::time::Instant::now()) {
        return;
    }
    if host.start_hidden(start::ARGS) {
        log::info!(target: "agent", "Orca was not running: started it in the background, hidden");
    } else {
        bridge.starter.not_started(std::time::Instant::now());
        log::info!(target: "agent", "Orca was not running: it could not be started");
    }
}

/// Reads Orca once and brings the service up to date: controllers for the
/// listed chats bound to the instance that serves the runtime, their state
/// and waiting prompts, and their detachment when that launch exits or
/// another replaces it. Blocking; the daemon runs it off its runtime.
pub fn refresh(agent: &AgentService, bridge: &Arc<Bridge>, host: &dyn Host) {
    let previous = bridge.status.lock().unwrap().clone();
    let mut status = bridge.read(host);
    let mut rows = vec![];
    let mut listed = None;
    if !bridge.offline
        && let Status::Live(link, snapshot) = &mut status
    {
        match bridge.load(link, snapshot) {
            Ok((found, agents)) => {
                rows = found;
                listed = Some(agents);
            }
            Err(_) => status = Status::Unreachable(Some(link.process())),
        }
    }
    *bridge.status.lock().unwrap() = status.clone();
    if !bridge.offline {
        bridge.publish(agent, rows, &status);
        start_if_absent(bridge, &status, host);
    }
    let events = agent.controller_events();
    let send = |session: &str, event: ControllerEvent| {
        let _ = events.try_send((session.to_string(), event));
    };
    // A launch that exited, or that another replaced, takes its controllers
    // with it, also when the runtime could not be read in between. What it
    // showed is resolved first, and all of it before the next launch's
    // controllers are attached: the service drops a detachment that names
    // another launch than the one attached, never one that names its own.
    let ended = match (previous.served(), &status) {
        (Some(old), Status::Live(link, _)) if old != link.process() => Some(old),
        (Some(old), Status::Gone(_)) => Some(old),
        _ => None,
    };
    if let Some(process) = ended {
        let shown = previous.shown(process);
        for (session, _) in agent
            .controllers_of(ControllerKind::Plugin)
            .iter()
            .filter(|(_, p)| *p == process)
        {
            for interaction in shown.map(|s| s.interactions(session)).unwrap_or_default() {
                let interaction = interaction.id;
                send(session, ControllerEvent::Resolved { interaction });
            }
            send(session, ControllerEvent::Detached { process });
        }
    }
    if let Status::Live(link, _) = &status {
        let at = Serving::of(link);
        for session in agent.list(Some(super::PROVIDER), 0) {
            let controller = Chat::new(session.id, at.clone(), bridge.clone());
            agent.attach_native(controller as Arc<dyn Controller>);
        }
        terminal::refresh(agent, bridge, link, &at, listed.as_ref(), &send);
    }
    terminal::prune_adopted(bridge, &status, host, &send);
    let mut launches = Vec::new();
    for process in [previous.process(), status.process()].into_iter().flatten() {
        if Some(process) != ended && !launches.contains(&process) {
            launches.push(process);
        }
    }
    let controllers = agent.controllers_of(ControllerKind::Plugin);
    let none = Snapshot::default();
    for process in launches {
        let (old, new) = (previous.shown(process), status.shown(process));
        if old == new {
            continue;
        }
        let (old, new) = (old.unwrap_or(&none), new.unwrap_or(&none));
        for (session, _) in controllers.iter().filter(|(_, p)| *p == process) {
            let (was, now) = (old.interactions(session), new.interactions(session));
            for interaction in now.iter().filter(|i| !was.iter().any(|w| w.id == i.id)) {
                send(session, ControllerEvent::Interaction(interaction.clone()));
            }
            for interaction in was.iter().filter(|w| !now.iter().any(|i| i.id == w.id)) {
                let interaction = interaction.id.clone();
                send(session, ControllerEvent::Resolved { interaction });
            }
            send(session, ControllerEvent::State(new.state(session)));
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::orca_ide::store::tests::{add_record, lease, record, settled, store as new_store};
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    const SESSION: &str = "0f3c9a52-6d0e-4f6e-9a55-3f0c1a2b3c4d";
    const STRUCTURED: &str = "agent-session.structured.v1";
    const RECORDED: &str = "agent-session.send-recorded.v1";
    const ANSWERS: &str = "agent-session.question-answers.v1";

    /// The daemon's host, as a test tells it: the socket's process is
    /// whoever the kernel says (this test process), and it is Orca.
    struct Machine;

    impl Host for Machine {
        fn verify(&self, pid: u32) -> Option<ProcessIdentity> {
            Some(ProcessIdentity { pid, start: 7 })
        }
        fn exited(&self, _: ProcessIdentity) -> bool {
            true
        }
        fn private_file(&self, _: &Path) -> bool {
            true
        }
        fn socket_peer(&self, socket: &std::os::unix::net::UnixStream) -> Option<u32> {
            crate::deepseek_app::peer_pid(socket)
        }
    }

    /// A host whose answers a test changes: the launch the socket's
    /// process belongs to, and whether a launch has exited.
    struct Mac {
        start: AtomicU64,
        exited: AtomicBool,
    }

    impl Mac {
        fn new() -> Self {
            Self {
                start: AtomicU64::new(7),
                exited: AtomicBool::new(false),
            }
        }
    }

    impl Host for Mac {
        fn verify(&self, pid: u32) -> Option<ProcessIdentity> {
            let start = self.start.load(Ordering::SeqCst);
            Some(ProcessIdentity { pid, start })
        }
        fn exited(&self, _: ProcessIdentity) -> bool {
            self.exited.load(Ordering::SeqCst)
        }
        fn private_file(&self, _: &Path) -> bool {
            true
        }
        fn socket_peer(&self, socket: &std::os::unix::net::UnixStream) -> Option<u32> {
            crate::deepseek_app::peer_pid(socket)
        }
    }

    type Script = Box<dyn Fn(&Value) -> Option<Value> + Send>;

    fn write_runtime(dir: &Path, id: &str) {
        let file = dir.join(rpc::RUNTIME_FILE);
        let socket = dir.join("o-1.sock");
        let runtime = json!({"runtimeId": id, "pid": std::process::id(),
            "startedAt": 1, "authToken": "synthetic-token",
            "transports": [{"kind": "unix", "endpoint": socket.to_str().unwrap()}]});
        std::fs::write(&file, runtime.to_string()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    /// A scripted Orca with a synthetic token, serving a synthetic store.
    /// The script answers every request but `status.get`; `None` closes
    /// the connection without a reply.
    struct Orca {
        dir: tempfile::TempDir,
        db: PathBuf,
        seen: Arc<Mutex<Vec<Value>>>,
        /// While set, every connection is closed unanswered.
        down: Arc<AtomicBool>,
        runtime: Arc<Mutex<String>>,
    }

    impl Orca {
        fn start(capabilities: &'static [&'static str], script: Script) -> Self {
            // A short directory name: a Unix socket path is bounded.
            let dir = tempfile::Builder::new().prefix("o").tempdir().unwrap();
            let listener = UnixListener::bind(dir.path().join("o-1.sock")).unwrap();
            write_runtime(dir.path(), "runtime-1");
            let db = new_store(dir.path());
            let seen = Arc::new(Mutex::new(Vec::new()));
            let down = Arc::new(AtomicBool::new(false));
            let runtime = Arc::new(Mutex::new("runtime-1".to_owned()));
            let (log, closed, serving) = (seen.clone(), down.clone(), runtime.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { return };
                    if closed.load(Ordering::SeqCst) {
                        continue;
                    }
                    let mut line = String::new();
                    if BufReader::new(&stream).read_line(&mut line).unwrap_or(0) == 0 {
                        continue;
                    }
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let id = serving.lock().unwrap().clone();
                    let result = if request["method"] == "status.get" {
                        Some(json!({"runtimeId": id, "runtimeProtocolVersion": 3,
                            "minCompatibleRuntimeClientVersion": 2, "graphStatus": "ready",
                            "appVersion": "1.4.278", "capabilities": capabilities}))
                    } else {
                        log.lock().unwrap().push(request.clone());
                        script(&request)
                    };
                    if let Some(result) = result {
                        let reply = json!({"id": request["id"], "ok": true, "result": result,
                            "_meta": {"runtimeId": id}});
                        let _ = stream.write_all(format!("{reply}\n").as_bytes());
                    }
                }
            });
            Self {
                dir,
                db,
                seen,
                down,
                runtime,
            }
        }

        /// Orca starts its runtime anew inside the same launch.
        fn serve_as(&self, id: &str) {
            *self.runtime.lock().unwrap() = id.to_owned();
            write_runtime(self.dir.path(), id);
        }

        /// The requests seen, without the status reads.
        fn methods(&self) -> Vec<String> {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .map(|request| request["method"].as_str().unwrap().to_owned())
                .collect()
        }

        fn sends(&self) -> usize {
            self.methods()
                .iter()
                .filter(|method| *method == "agentSession.send")
                .count()
        }

        fn params(&self, index: usize) -> Value {
            self.seen.lock().unwrap()[index]["params"].clone()
        }

        fn sql(&self, statement: &str) {
            rusqlite::Connection::open(&self.db)
                .unwrap()
                .execute(statement, [])
                .unwrap();
        }

        /// A chat with a live lease and an unsettled turn.
        fn running_chat(&self) {
            add_record(
                &self.db,
                SESSION,
                &record(
                    SESSION,
                    lease("live", true, false, 3),
                    json!({"state": "open", "at": 1_764_201_660_000_i64}),
                ),
            );
            self.item(
                "turn-1",
                1,
                1,
                json!({"kind": "turn", "turnId": "t-1", "state": "running"}),
            );
        }

        fn item(&self, id: &str, revision: i64, sequence: i64, body: Value) {
            let conn = rusqlite::Connection::open(&self.db).unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO journal_chat_state
                    (session_id, workspace_id, epoch, last_sequence)
                 VALUES (?1, 'ws-1', 'epoch-1', ?2)",
                rusqlite::params![SESSION, sequence],
            )
            .unwrap();
            let payload = json!({"itemId": id, "revision": revision, "sequence": sequence,
                "observedAt": 1_764_201_600_000_i64, "body": body});
            conn.execute(
                "INSERT OR REPLACE INTO journal_items
                    (session_id, epoch, item_id, ordinal, revision, sequence, sequence_index,
                     hidden, root, subagent_row, kind, payload_json)
                 VALUES (?1, 'epoch-1', ?2, ?3, ?4, ?3, 0, 0, 1, 0, ?5, ?6)",
                rusqlite::params![
                    SESSION,
                    id,
                    sequence,
                    revision,
                    body["kind"].as_str(),
                    payload.to_string()
                ],
            )
            .unwrap();
        }

        /// A link that was read once, and the controller of the chat.
        fn chat(&self) -> (Arc<Bridge>, Arc<Chat>) {
            let bridge = Bridge::new(self.dir.path().to_owned());
            read(&bridge, &Machine);
            let at = bridge.serving().expect("the scripted Orca is read");
            let chat = Chat::new(SESSION.into(), at, bridge.clone());
            (bridge, chat)
        }
    }

    /// One read of the link, as a refresh makes it.
    fn read(bridge: &Bridge, host: &dyn Host) {
        let status = bridge.read(host);
        *bridge.status.lock().unwrap() = status;
    }

    fn send(bridge: &Bridge, chat: &Chat, operation: &str) -> Result<(), Error> {
        bridge.send(&chat.at, SESSION, Some(operation.into()), "hello", None)
    }

    fn held(bridge: &Bridge) -> Option<String> {
        let pending = bridge.pending.lock().unwrap();
        pending.get(SESSION).map(|row| row.operation.clone())
    }

    fn refusal(code: &str) -> Value {
        json!({"ok": false, "refusal": {"code": code, "message": "refused"}})
    }

    fn accepted() -> Script {
        Box::new(|request| {
            Some(match request["method"].as_str().unwrap() {
                "agentSession.sendRecorded" => json!({"recorded": true}),
                "agentSession.cancel" => json!({"ok": true, "value": {"cancelled": true}}),
                _ => json!({"ok": true, "value": {}}),
            })
        })
    }

    fn approval() -> Value {
        json!({"kind": "approval", "title": "Run the tests", "toolName": "Bash",
            "options": [{"id": "allow-once", "label": "Allow"}, {"id": "deny", "label": "Deny"}],
            "resolution": {"state": "pending"}})
    }

    /// A host on which Orca is not running until Muster starts it: the
    /// runtime file is put back where Orca writes it.
    struct Closed {
        runtime: PathBuf,
        put_away: PathBuf,
        starts: Mutex<Vec<Vec<String>>>,
        /// Whether a launch brings Orca up; otherwise Launch Services
        /// refuses it, as for an Orca that is not installed.
        launches: bool,
    }

    impl Closed {
        fn new(orca: &Orca) -> Self {
            let runtime = orca.dir.path().join(rpc::RUNTIME_FILE);
            let put_away = orca.dir.path().join("closed");
            std::fs::rename(&runtime, &put_away).unwrap();
            Self {
                runtime,
                put_away,
                starts: Mutex::new(Vec::new()),
                launches: true,
            }
        }

        fn starts(&self) -> Vec<Vec<String>> {
            self.starts.lock().unwrap().clone()
        }
    }

    impl Host for Closed {
        fn verify(&self, pid: u32) -> Option<ProcessIdentity> {
            Some(ProcessIdentity { pid, start: 7 })
        }
        fn exited(&self, _: ProcessIdentity) -> bool {
            true
        }
        fn private_file(&self, _: &Path) -> bool {
            true
        }
        fn socket_peer(&self, socket: &std::os::unix::net::UnixStream) -> Option<u32> {
            crate::deepseek_app::peer_pid(socket)
        }
        fn start_hidden(&self, args: &[&str]) -> bool {
            self.starts
                .lock()
                .unwrap()
                .push(args.iter().map(|arg| (*arg).to_owned()).collect());
            self.launches && std::fs::rename(&self.put_away, &self.runtime).is_ok()
        }
    }

    fn orca_service(orca: &Orca) -> Arc<AgentService> {
        AgentService::start(crate::AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            orca: crate::orca_ide::Settings {
                home: Some(orca.dir.path().to_owned()),
            },
            ..Default::default()
        })
    }

    /// An Orca with no chats.
    fn empty_orca() -> Orca {
        Orca::start(
            &[STRUCTURED],
            Box::new(|r| (r["method"] == "agent.list").then(|| json!({"agents": []}))),
        )
    }

    /// Asks the bridge of `orca` for its runtime, starting Orca on `host`,
    /// while the link reads Orca as the daemon does.
    async fn serving_or_start(
        orca: &Orca,
        host: Arc<Closed>,
    ) -> (Arc<Bridge>, Result<Serving, Error>) {
        let service = orca_service(orca);
        let link = service
            .app_links()
            .into_iter()
            .find(|(p, _)| *p == super::super::PROVIDER)
            .unwrap()
            .1;
        let bridge = link.clone().as_any().downcast::<Bridge>().unwrap();
        link.clone().refresh(&service, &*host);
        assert!(matches!(bridge.serving(), Err(Error::Unavailable(_))));
        // Within the grace a login item or an update has, Muster starts
        // nothing on its own account.
        assert!(host.starts().is_empty());
        let stop = Arc::new(AtomicBool::new(false));
        let reads = {
            let stop = stop.clone();
            tokio::task::spawn_blocking(move || {
                while !stop.load(Ordering::SeqCst) {
                    link.clone().refresh(&service, &*host);
                    std::thread::sleep(Duration::from_millis(50));
                }
            })
        };
        let at = bridge.serving_or_start().await;
        stop.store(true, Ordering::SeqCst);
        reads.await.unwrap();
        (bridge, at)
    }

    #[tokio::test]
    async fn an_operation_starts_an_absent_orca_hidden_and_waits_for_it() {
        let orca = empty_orca();
        let host = Arc::new(Closed::new(&orca));
        let (bridge, at) = serving_or_start(&orca, host.clone()).await;
        assert_eq!(bridge.serving().unwrap(), at.unwrap());
        assert_eq!(host.starts(), [vec!["--orca-background-open".to_owned()]]);
    }

    #[tokio::test]
    async fn an_orca_that_cannot_be_started_is_refused_without_the_wait() {
        let orca = empty_orca();
        let host = Arc::new(Closed {
            launches: false,
            ..Closed::new(&orca)
        });
        let started = std::time::Instant::now();
        let (_, at) = serving_or_start(&orca, host.clone()).await;
        assert!(matches!(at, Err(Error::Unavailable(_))));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(host.starts().len(), 1);
    }

    #[tokio::test]
    async fn a_switched_off_start_refuses_at_once() {
        let orca = empty_orca();
        let host = Closed::new(&orca);
        let service = orca_service(&orca);
        let link = service
            .app_links()
            .into_iter()
            .find(|(p, _)| *p == super::super::PROVIDER)
            .unwrap()
            .1;
        let bridge = link.clone().as_any().downcast::<Bridge>().unwrap();
        bridge.starter().set_enabled(false);
        link.clone().refresh(&service, &host);
        let started = std::time::Instant::now();
        assert!(matches!(
            bridge.serving_or_start().await,
            Err(Error::Unavailable(_))
        ));
        assert!(started.elapsed() < start::WAIT);
        link.refresh(&service, &host);
        assert!(host.starts().is_empty());
    }

    #[tokio::test]
    async fn rpc_catalog_and_history_work_without_the_session_store() {
        let orca = Orca::start(
            &[STRUCTURED],
            Box::new(|r| match r["method"].as_str()? {
                "agent.list" => Some(json!({"agents":[
                    {"kind":"chat","orcaSessionId":SESSION,"hostId":"local","agent":"codex","state":"done","updatedAt":104000,"title":"Example"},
                    {"kind":"chat","orcaSessionId":"remote-session","hostId":"other","updatedAt":104000}
                ]})),
                "agentSession.history" => {
                    let older = r["params"]["direction"] == "before";
                    let i = if older { 1 } else { 2 };
                    Some(
                        json!({"ok":true,"page":{"sessionId":SESSION,"hasOlder":!older,"window":{"nextCursor":{"epoch":"one","sequence":1}},
                    "items":[{"itemId":format!("item-{i}"),"revision":1,"sequence":i,"body":{"kind":"message","role":"assistant","blocks":[{"type":"text","text":format!("reply {i}")}]}}]}}),
                    )
                }
                _ => None,
            }),
        );
        // No store schema to read. The only session comes from the runtime.
        std::fs::write(&orca.db, b"fixture without a database").unwrap();
        let config = crate::AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            orca: crate::orca_ide::Settings {
                home: Some(orca.dir.path().to_owned()),
            },
            ..Default::default()
        };
        let service = AgentService::start(config);
        let bridge = service
            .app_links()
            .into_iter()
            .find(|(p, _)| *p == super::super::PROVIDER)
            .unwrap()
            .1;
        bridge.clone().refresh(&service, &Machine);
        service.rescan().await;
        assert_eq!(service.list(Some(super::super::PROVIDER), 0).len(), 1);
        let (messages, _) = service.messages(SESSION, 10, None).await.unwrap();
        assert_eq!(
            messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["reply 1", "reply 2"]
        );
        orca.down.store(true, Ordering::SeqCst);
        bridge.refresh(&service, &Machine);
        assert!(service.session(SESSION).is_none());
        assert!(service.messages(SESSION, 10, None).await.is_err());
    }

    #[test]
    fn operation_reservation_survives_a_bridge_restart() {
        let temp = tempfile::tempdir().unwrap();
        let bridge = || {
            Bridge::configured(
                temp.path().into(),
                false,
                Some(temp.path().join("operations")),
            )
        };
        let tag = send_mark(SESSION, "attempt");
        let id = rpc::operation_id(now_ms(), tag).unwrap();
        let key = hex::encode(tag);
        assert!(
            bridge()
                .operation_ids(SESSION, &key, Some(&id))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            bridge().operation_ids(SESSION, &key, Some(&id)).unwrap(),
            vec![id.clone()]
        );
        assert_eq!(bridge().sent_as(SESSION, "attempt"), vec![id]);
        assert!(bridge().sent_as(SESSION, "different").is_empty());
    }

    #[test]
    fn a_read_shows_what_runs_and_what_waits() {
        let orca = Orca::start(&[STRUCTURED], accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        assert_eq!(chat.state(), SessionState::Running);
        assert!(chat.pending().is_empty());
        assert_eq!(chat.process_state(), ProcessState::Running);

        orca.item("approval-1", 2, 2, approval());
        read(&bridge, &Machine);
        assert_eq!(chat.state(), SessionState::WaitingApproval);
        let pending = chat.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, "orca-prompt:approval-1@2");
        assert_eq!(pending[0].kind, "approval");
        assert_eq!(pending[0].prompt, "Bash: Run the tests");
        assert_eq!(pending[0].options, ["Allow", "Deny"]);
        // Nothing but status reads reached Orca.
        assert!(orca.methods().is_empty());
    }

    #[tokio::test]
    async fn an_approval_is_answered_by_option_id_at_the_revision_read() {
        let orca = Orca::start(&[STRUCTURED], accepted());
        orca.running_chat();
        orca.item("approval-1", 2, 2, approval());
        let (_bridge, chat) = orca.chat();
        let id = "orca-prompt:approval-1@2";
        assert!(matches!(
            chat.respond(id, "Always", "").await,
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            chat.respond(id, "Allow", "because").await,
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            chat.respond("orca-prompt:approval-1@1", "Allow", "").await,
            Err(Error::NotFound(_))
        ));
        assert!(orca.methods().is_empty());

        chat.respond(id, "Allow", "").await.unwrap();
        assert_eq!(orca.methods(), ["agentSession.respondToApproval"]);
        let params = orca.params(0);
        assert_eq!(params["itemId"], "approval-1");
        assert_eq!(params["expectedRevision"], 2);
        assert_eq!(params["optionId"], "allow-once");
        assert_eq!(params["envelope"]["sessionId"], SESSION);
    }

    #[tokio::test]
    async fn a_refused_answer_says_why_and_is_not_repeated() {
        let orca = Orca::start(
            &[STRUCTURED],
            Box::new(|_| {
                Some(json!({"ok": false, "refusal": {
                    "code": "agent_session_already_resolved", "message": "resolved"}}))
            }),
        );
        orca.running_chat();
        orca.item("approval-1", 2, 2, approval());
        let (_bridge, chat) = orca.chat();
        assert!(matches!(
            chat.respond("orca-prompt:approval-1@2", "Deny", "").await,
            Err(Error::Conflict(_))
        ));
        assert_eq!(orca.methods().len(), 1);
    }

    #[tokio::test]
    async fn questions_are_answered_with_orcas_ids() {
        let orca = Orca::start(&[STRUCTURED, ANSWERS], accepted());
        orca.running_chat();
        orca.item(
            "question-1",
            1,
            2,
            json!({"kind": "question", "resolution": {"state": "pending"},
                "questions": [
                    {"id": "q-a", "header": "Endpoint", "question": "Which endpoint?",
                     "options": [{"id": "rpc", "label": "RPC"}, {"id": "http", "label": "HTTP"}]},
                    {"id": "q-b", "question": "Anything else?", "freeTextInput": {},
                     "options": [{"id": "no", "label": "No"}]}]}),
        );
        let (_bridge, chat) = orca.chat();
        let pending = chat.pending();
        assert_eq!(pending[0].kind, "question");
        assert_eq!(pending[0].questions.len(), 2);
        let id = pending[0].id.clone();
        assert!(matches!(
            chat.respond(&id, "RPC", "").await,
            Err(Error::Invalid(_))
        ));
        let answers = [
            QuestionAnswer {
                question_id: "q-a".into(),
                option_ids: vec!["http".into()],
                text: String::new(),
            },
            QuestionAnswer {
                question_id: "q-b".into(),
                option_ids: Vec::new(),
                text: "also the docs".into(),
            },
        ];
        chat.answer_questions(&id, &answers[..1]).await.unwrap_err();
        chat.answer_questions(&id, &answers).await.unwrap();
        assert_eq!(orca.methods(), ["agentSession.respondToQuestion"]);
        let params = orca.params(0);
        assert_eq!(params["itemId"], "question-1");
        assert_eq!(
            params["answers"],
            json!([{"questionId": "q-a", "optionIds": ["http"]},
                {"questionId": "q-b", "optionIds": [], "other": "also the docs"}])
        );
    }

    #[tokio::test]
    async fn an_interrupt_names_the_turn_last_read() {
        let orca = Orca::start(&[STRUCTURED], accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        chat.interrupt().await.unwrap();
        assert_eq!(orca.methods(), ["agentSession.cancel"]);
        assert_eq!(orca.params(0)["turnId"], "t-1");

        // A turn that settled is not stopped.
        orca.item(
            "turn-1",
            2,
            1,
            json!({"kind": "turn", "turnId": "t-1", "state": "completed"}),
        );
        read(&bridge, &Machine);
        assert!(matches!(chat.interrupt().await, Err(Error::Unavailable(_))));
        assert_eq!(orca.methods().len(), 1);
    }

    #[tokio::test]
    async fn a_send_is_queued_under_one_operation_id_and_confirmed() {
        let orca = Orca::start(&[STRUCTURED, QUEUED_MESSAGES, RECORDED], accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        chat.send("hello").await.unwrap();
        assert_eq!(orca.methods(), ["agentSession.send"]);
        let params = orca.params(0);
        assert_eq!(params["delivery"], "queue-if-active");
        assert_eq!(params["body"]["blocks"][0]["text"], "hello");
        assert!(rpc::valid_operation_id(
            params["envelope"]["clientOperationId"].as_str().unwrap()
        ));
        assert!(bridge.pending.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn without_orcas_queue_a_message_is_not_sent_into_a_running_turn() {
        let orca = Orca::start(&[STRUCTURED], accepted());
        orca.running_chat();
        let (_bridge, chat) = orca.chat();
        assert!(matches!(
            chat.send("hello").await,
            Err(Error::Unavailable(_))
        ));
        assert!(orca.methods().is_empty());
    }

    const SENDS: [&str; 3] = [STRUCTURED, QUEUED_MESSAGES, RECORDED];

    #[test]
    fn a_lost_reply_is_asked_about_and_never_sent_again() {
        // The send gets no reply; Orca then says it has no such message.
        let orca = Orca::start(
            &SENDS,
            Box::new(|request| match request["method"].as_str().unwrap() {
                "agentSession.send" => None,
                _ => Some(json!({"recorded": false})),
            }),
        );
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        assert!(matches!(
            send(&bridge, &chat, "op-1"),
            Err(Error::UnknownOutcome(_))
        ));
        assert_eq!(
            orca.methods(),
            ["agentSession.send", "agentSession.sendRecorded"]
        );
        let sent = orca.params(0)["envelope"]["clientOperationId"].clone();
        assert_eq!(orca.params(1)["clientMessageId"], sent);
        assert!(!bridge.lookup(&chat.at, SESSION, "op-1").unwrap());

        // The same operation again, and another one: neither is written.
        for operation in ["op-1", "op-2"] {
            assert!(matches!(
                send(&bridge, &chat, operation),
                Err(Error::Unconfirmed { .. })
            ));
        }
        assert_eq!(orca.sends(), 1);

        // An explicit release lets the next send through.
        chat.release_unconfirmed("op-1").unwrap();
        assert_eq!(held(&bridge), None);
    }

    #[test]
    fn a_recorded_message_confirms_the_send_without_a_second_write() {
        let orca = Orca::start(
            &SENDS,
            Box::new(|request| match request["method"].as_str().unwrap() {
                "agentSession.send" => None,
                _ => Some(json!({"recorded": true})),
            }),
        );
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        send(&bridge, &chat, "op-1").unwrap();
        // The same operation asked again is already done.
        send(&bridge, &chat, "op-1").unwrap();
        assert_eq!(
            orca.methods(),
            ["agentSession.send", "agentSession.sendRecorded"]
        );
        assert!(matches!(
            chat.release_unconfirmed("op-1"),
            Err(Error::Conflict(_))
        ));
    }

    #[test]
    fn an_answer_to_a_send_that_cannot_be_read_is_asked_about() {
        // Neither of the two shapes a session mutation answers with.
        let orca = Orca::start(
            &SENDS,
            Box::new(|request| match request["method"].as_str().unwrap() {
                "agentSession.send" => Some(json!({"accepted": 1})),
                _ => Some(json!({"recorded": false})),
            }),
        );
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        assert!(matches!(
            send(&bridge, &chat, "op-1"),
            Err(Error::UnknownOutcome(_))
        ));
        assert_eq!(
            orca.methods(),
            ["agentSession.send", "agentSession.sendRecorded"]
        );
        assert_eq!(held(&bridge).as_deref(), Some("op-1"));
    }

    #[tokio::test]
    async fn an_answer_that_cannot_be_read_is_not_taken_for_done() {
        let orca = Orca::start(&[STRUCTURED], Box::new(|_| Some(json!({}))));
        orca.running_chat();
        orca.item("approval-1", 2, 2, approval());
        let (_bridge, chat) = orca.chat();
        assert!(matches!(
            chat.respond("orca-prompt:approval-1@2", "Allow", "").await,
            Err(Error::UnknownOutcome(_))
        ));
        assert!(matches!(
            chat.interrupt().await,
            Err(Error::UnknownOutcome(_))
        ));
        assert_eq!(orca.methods().len(), 2);
    }

    #[test]
    fn only_a_refusal_known_to_start_nothing_frees_the_chat() {
        // Orca's generic failure says nothing about what it did.
        let orca = Orca::start(
            &SENDS,
            Box::new(|request| match request["method"].as_str().unwrap() {
                "agentSession.send" => Some(refusal("runtime_error")),
                _ => Some(json!({"recorded": false})),
            }),
        );
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        assert!(matches!(
            send(&bridge, &chat, "op-1"),
            Err(Error::UnknownOutcome(_))
        ));
        assert_eq!(
            orca.methods(),
            ["agentSession.send", "agentSession.sendRecorded"]
        );
        assert_eq!(held(&bridge).as_deref(), Some("op-1"));
        assert!(matches!(
            send(&bridge, &chat, "op-2"),
            Err(Error::Unconfirmed { .. })
        ));
        assert_eq!(orca.sends(), 1);

        // Orca refuses this one before it starts anything.
        let orca = Orca::start(
            &SENDS,
            Box::new(|_| Some(refusal("agent_session_operation_capacity"))),
        );
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        assert!(matches!(
            send(&bridge, &chat, "op-1"),
            Err(Error::Unavailable(_))
        ));
        assert_eq!(orca.methods(), ["agentSession.send"]);
        assert_eq!(held(&bridge), None);
    }

    #[tokio::test]
    async fn a_turn_orca_did_not_stop_is_not_reported_stopped() {
        let orca = Orca::start(
            &[STRUCTURED],
            Box::new(|_| Some(json!({"ok": true, "value": {"cancelled": false}}))),
        );
        orca.running_chat();
        let (_bridge, chat) = orca.chat();
        // Another turn started since the read; the one named is still the
        // one that was read.
        orca.item(
            "turn-2",
            1,
            2,
            json!({"kind": "turn", "turnId": "t-2", "state": "running"}),
        );
        assert!(matches!(chat.interrupt().await, Err(Error::Conflict(_))));
        assert_eq!(orca.params(0)["turnId"], "t-1");
    }

    #[tokio::test]
    async fn a_queued_message_is_sent_now_or_deleted_by_the_id_orca_gave_it() {
        use crate::queue::Action;
        let orca = Orca::start(
            &[STRUCTURED, QUEUED_MESSAGES],
            Box::new(|request| {
                Some(match request["method"].as_str().unwrap() {
                    "agentSession.queuedMessageDelete" => json!({"ok": true, "value": {
                        "deleted": request["params"]["messageId"] == "q-1",
                        "messageId": request["params"]["messageId"]}}),
                    _ => json!({"ok": true, "value": {}}),
                })
            }),
        );
        orca.running_chat();
        for (id, position) in [("q-1", 1), ("q-2", 2)] {
            orca.sql(&format!(
                "INSERT INTO journal_queue_cards
                    (session_id, epoch, message_id, revision, state, position, payload_json)
                 VALUES ('{SESSION}', 'epoch-1', '{id}', 1, 'waiting', {position},
                    '{{\"body\": \"message {id}\"}}')"
            ));
        }
        let (_bridge, chat) = orca.chat();
        let rows = source::queued(&orca.db, SESSION).unwrap();
        let (first, second) = (rows[0].1.id.clone(), rows[1].1.id.clone());

        chat.queued_action(&first, Action::SendNow).await.unwrap();
        chat.queued_action(&first, Action::Delete).await.unwrap();
        assert_eq!(
            orca.methods(),
            [
                "agentSession.queuedMessageSend",
                "agentSession.queuedMessageDelete"
            ]
        );
        assert_eq!(orca.params(0)["messageId"], "q-1");
        assert_eq!(orca.params(1)["messageId"], "q-1");
        // Orca no longer held this one.
        assert!(matches!(
            chat.queued_action(&second, Action::Delete).await,
            Err(Error::Conflict(_))
        ));

        // A row that was edited since it was shown is not acted on.
        orca.sql("UPDATE journal_queue_cards SET revision = 2 WHERE message_id = 'q-1'");
        assert!(matches!(
            chat.queued_action(&first, Action::SendNow).await,
            Err(Error::NotFound(_))
        ));
        assert_eq!(orca.methods().len(), 3);
    }

    /// A host that counts what it is asked.
    #[derive(Default)]
    struct Asked(AtomicU64);

    impl Host for Asked {
        fn verify(&self, pid: u32) -> Option<ProcessIdentity> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Some(ProcessIdentity { pid, start: 7 })
        }
        fn exited(&self, _: ProcessIdentity) -> bool {
            self.0.fetch_add(1, Ordering::SeqCst);
            false
        }
        fn private_file(&self, _: &Path) -> bool {
            self.0.fetch_add(1, Ordering::SeqCst);
            true
        }
        fn socket_peer(&self, socket: &std::os::unix::net::UnixStream) -> Option<u32> {
            self.0.fetch_add(1, Ordering::SeqCst);
            crate::deepseek_app::peer_pid(socket)
        }
    }

    /// Orca's control is always on (ADR 0011): the first read finds the
    /// runtime and a chat is driven, with nothing for an owner to turn on.
    #[tokio::test]
    async fn the_runtime_is_read_and_driven_without_an_owners_switch() {
        let orca = Orca::start(&[STRUCTURED], accepted());
        orca.running_chat();
        let bridge = Bridge::new(orca.dir.path().to_owned());
        let host = Asked::default();
        read(&bridge, &host);
        let at = bridge.serving().expect("Orca's runtime is read");
        let chat = Chat::new(SESSION.into(), at, bridge.clone());
        chat.interrupt().await.unwrap();
        assert!(host.0.load(Ordering::SeqCst) > 0);
        assert!(!orca.methods().is_empty());
    }

    fn model_choices() -> Script {
        Box::new(|request| {
            Some(match request["method"].as_str().unwrap() {
                "agentSession.options" => json!({"current": {"model": "model-a"},
                    "models": [
                        {"id": "model-a", "label": "Model A", "efforts": ["low"]},
                        {"id": "model-b", "label": "Model B",
                         "efforts": [{"id": "high", "label": "High"}]}]}),
                _ => json!({"ok": true, "value": {}}),
            })
        })
    }

    #[tokio::test]
    async fn a_model_and_an_effort_are_set_by_the_values_orca_listed() {
        let orca = Orca::start(&[STRUCTURED], model_choices());
        orca.running_chat();
        let (_bridge, chat) = orca.chat();
        let shown = chat.model_options(None).await.unwrap();
        assert_eq!(shown.session, SESSION);
        assert_eq!(shown.models.len(), 2);
        assert!(shown.models[0].selected);
        assert_eq!(shown.efforts[0].name, "low");
        assert_eq!(orca.methods(), ["agentSession.options"]);

        // A name Orca did not list changes nothing.
        assert!(matches!(
            chat.model_options(Some(("Model C", ""))).await,
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            chat.model_options(Some(("", "High"))).await,
            Err(Error::Invalid(_))
        ));
        assert!(!orca.methods().iter().any(|m| m == "agentSession.setOption"));

        let before = orca.methods().len();
        chat.model_options(Some(("Model B", ""))).await.unwrap();
        assert_eq!(
            orca.methods()[before..],
            [
                "agentSession.options",
                "agentSession.setOption",
                "agentSession.options"
            ]
        );
        let set = orca.params(before + 1);
        assert_eq!(
            (&set["key"], &set["value"]),
            (&json!("model"), &json!("model-b"))
        );

        let before = orca.methods().len();
        chat.model_options(Some(("", "low"))).await.unwrap();
        let set = orca.params(before + 1);
        assert_eq!(
            (&set["key"], &set["value"]),
            (&json!("effort"), &json!("low"))
        );
    }

    /// An Orca whose `agentSession.*` answers follow `answers` in order;
    /// past its end, and where it holds `None`, the connection closes.
    fn answering(answers: Vec<Option<Value>>) -> Script {
        let next = AtomicU64::new(0);
        Box::new(move |_| {
            let index = next.fetch_add(1, Ordering::SeqCst) as usize;
            answers.get(index).cloned().flatten()
        })
    }

    fn message(error: Error) -> String {
        match error {
            Error::Unavailable(why) | Error::Conflict(why) | Error::UnknownOutcome(why) => {
                why.into()
            }
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_failure_after_a_change_says_what_was_changed() {
        let listed = || {
            Some(json!({"current": {"model": "model-a"},
                "models": [{"id": "model-a", "efforts": ["low"]},
                    {"id": "model-b", "efforts": ["low"]}]}))
        };
        let set = || Some(json!({"ok": true, "value": {}}));
        let unread = || Some(json!({"options": []}));

        // The model is set and the choices cannot be read again.
        let orca = Orca::start(&[STRUCTURED], answering(vec![listed(), set(), unread()]));
        orca.running_chat();
        let error = orca.chat().1.model_options(Some(("model-b", ""))).await;
        assert!(matches!(error, Err(Error::Unavailable(_))));
        let why = message(error.unwrap_err());
        assert!(why.starts_with("The model was changed, but"), "{why}");
        assert!(!why.contains("nothing was changed"), "{why}");

        // The same with an effort asked for: it is never set.
        let orca = Orca::start(&[STRUCTURED], answering(vec![listed(), set(), None]));
        orca.running_chat();
        let error = orca.chat().1.model_options(Some(("model-b", "low"))).await;
        assert!(matches!(error, Err(Error::Conflict(_))));
        let why = message(error.unwrap_err());
        assert!(
            why.starts_with("The model was changed; the effort was not"),
            "{why}"
        );
        assert!(!why.contains("nothing was changed"), "{why}");
        assert_eq!(orca.methods().len(), 3);

        // The effort's change is not answered: unknown stays unknown and
        // still names the model.
        let orca = Orca::start(
            &[STRUCTURED],
            answering(vec![listed(), set(), listed(), None]),
        );
        orca.running_chat();
        let error = orca.chat().1.model_options(Some(("model-b", "low"))).await;
        assert!(matches!(error, Err(Error::UnknownOutcome(_))));
        assert!(message(error.unwrap_err()).starts_with("The model was changed; whether"));

        // Orca refuses the effort.
        let orca = Orca::start(
            &[STRUCTURED],
            answering(vec![
                listed(),
                set(),
                listed(),
                Some(refusal("invalid_argument")),
            ]),
        );
        orca.running_chat();
        let error = orca.chat().1.model_options(Some(("model-b", "low"))).await;
        assert!(
            message(error.unwrap_err()).starts_with("The model was changed; the effort was not")
        );

        // Both are set and the last read fails.
        let orca = Orca::start(
            &[STRUCTURED],
            answering(vec![listed(), set(), listed(), set(), unread()]),
        );
        orca.running_chat();
        let error = orca.chat().1.model_options(Some(("model-b", "low"))).await;
        assert!(matches!(error, Err(Error::Unavailable(_))));
        assert!(
            message(error.unwrap_err()).starts_with("The model and the effort were changed, but")
        );

        // Before any change, a failed read says nothing was changed.
        let orca = Orca::start(&[STRUCTURED], answering(vec![None]));
        orca.running_chat();
        let error = orca.chat().1.model_options(Some(("model-b", ""))).await;
        assert!(message(error.unwrap_err()).contains("nothing was changed"));
    }

    #[tokio::test]
    async fn model_choices_of_a_shape_not_read_are_not_offered() {
        let orca = Orca::start(&[STRUCTURED], Box::new(|_| Some(json!({"options": []}))));
        orca.running_chat();
        let (_bridge, chat) = orca.chat();
        assert!(matches!(
            chat.model_options(Some(("Model A", ""))).await,
            Err(Error::Unavailable(_))
        ));
        assert_eq!(orca.methods(), ["agentSession.options"]);
    }

    #[test]
    fn a_send_whose_record_cannot_be_written_stays_held() {
        let orca = Orca::start(&SENDS, accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        let writable = Arc::new(AtomicBool::new(false));
        let disk = writable.clone();
        let confirmation: crate::control_guard::Confirmation = Arc::new(move || {
            if disk.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err(Error::Unavailable("the ledger cannot be written".into()))
            }
        });
        let attempt = || {
            let (operation, confirmation) = (Some("op-1".to_owned()), Some(confirmation.clone()));
            bridge.send(&chat.at, SESSION, operation, "hello", confirmation)
        };
        // Orca took the message; the record of that did not get written.
        assert!(matches!(attempt(), Err(Error::UnknownOutcome(_))));
        assert_eq!(held(&bridge).as_deref(), Some("op-1"));
        assert!(matches!(attempt(), Err(Error::UnknownOutcome(_))));
        assert_eq!(held(&bridge).as_deref(), Some("op-1"));
        writable.store(true, Ordering::SeqCst);
        attempt().unwrap();
        assert_eq!(held(&bridge), None);
        assert_eq!(orca.sends(), 1);
    }

    #[test]
    fn a_send_released_while_orca_answers_is_not_reported_delivered() {
        type Hook = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;
        let hook = Hook::default();
        let during = hook.clone();
        let orca = Orca::start(
            &SENDS,
            Box::new(move |request| {
                if request["method"] == "agentSession.send"
                    && let Some(release) = &*during.lock().unwrap()
                {
                    release();
                }
                Some(json!({"ok": true, "value": {}}))
            }),
        );
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        let releasing = bridge.clone();
        *hook.lock().unwrap() = Some(Box::new(move || releasing.release(SESSION, "op-1")));
        assert!(matches!(
            send(&bridge, &chat, "op-1"),
            Err(Error::UnknownOutcome(_))
        ));
        assert!(bridge.confirmed.lock().unwrap().is_empty());
    }

    #[test]
    fn two_sends_at_once_write_one_message() {
        let orca = Orca::start(
            &SENDS,
            Box::new(|request| {
                Some(match request["method"].as_str().unwrap() {
                    "agentSession.send" => {
                        std::thread::sleep(Duration::from_millis(200));
                        json!({"ok": true, "value": {}})
                    }
                    _ => json!({"recorded": true}),
                })
            }),
        );
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        let gate = Arc::new(std::sync::Barrier::new(2));
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let (bridge, at, gate) = (bridge.clone(), chat.at.clone(), gate.clone());
                std::thread::spawn(move || {
                    gate.wait();
                    bridge.send(&at, SESSION, Some("op-1".into()), "hello", None)
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap().unwrap();
        }
        assert_eq!(orca.sends(), 1);
        assert_eq!(held(&bridge), None);
    }

    fn receipt(orca: &Orca, id: &str) {
        orca.sql(&format!(
            "INSERT INTO agent_session_command_receipts
                (operation_id, session_id, caller_key, method, fingerprint, status, accepted_at)
             VALUES ('{id}', '{SESSION}', 'caller', 'agentSession.send', 'f', 'pending', 1)"
        ));
    }

    #[test]
    fn a_send_is_found_again_through_orcas_own_record() {
        let orca = Orca::start(&[STRUCTURED, RECORDED], accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        // Nothing remembers the operation: no evidence, and no request.
        assert!(!bridge.lookup(&chat.at, SESSION, "op-9").unwrap());
        assert!(orca.methods().is_empty());

        // A daemon that restarted finds the id in Orca's receipts.
        let id = rpc::operation_id(1_764_201_600_000, send_mark(SESSION, "op-9")).unwrap();
        receipt(&orca, &id);
        assert!(bridge.lookup(&chat.at, SESSION, "op-9").unwrap());
        assert_eq!(orca.methods(), ["agentSession.sendRecorded"]);
        assert_eq!(orca.params(0)["clientMessageId"], id.as_str());
    }

    #[test]
    fn a_send_orca_took_before_a_restart_is_not_written_again() {
        let id = rpc::operation_id(1_764_201_600_000, send_mark(SESSION, "op-9")).unwrap();
        let (taken, shown) = (id.clone(), Arc::new(AtomicBool::new(false)));
        let recorded = shown.clone();
        let orca = Orca::start(
            &SENDS,
            Box::new(move |request| {
                Some(match request["method"].as_str().unwrap() {
                    "agentSession.sendRecorded" => json!({"recorded":
                        recorded.load(Ordering::SeqCst)
                            && request["params"]["clientMessageId"] == taken.as_str()}),
                    _ => json!({"ok": true, "value": {}}),
                })
            }),
        );
        orca.running_chat();
        receipt(&orca, &id);
        // This daemon holds nothing; Orca's ledger has the operation.
        let (bridge, chat) = orca.chat();
        assert!(matches!(
            send(&bridge, &chat, "op-9"),
            Err(Error::UnknownOutcome(_))
        ));
        assert_eq!(held(&bridge).as_deref(), Some("op-9"));
        shown.store(true, Ordering::SeqCst);
        send(&bridge, &chat, "op-9").unwrap();
        assert_eq!(held(&bridge), None);
        assert_eq!(orca.sends(), 0);
    }

    #[test]
    fn nothing_is_sent_while_orcas_record_of_sends_cannot_be_read() {
        let orca = Orca::start(&SENDS, accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        orca.sql("DROP TABLE agent_session_command_receipts");
        assert!(matches!(
            send(&bridge, &chat, "op-1"),
            Err(Error::Unavailable(_))
        ));
        assert!(orca.methods().is_empty());
        assert_eq!(held(&bridge), None);
    }

    #[tokio::test]
    async fn a_write_without_authority_is_marked_and_not_made() {
        use crate::control_guard;
        let orca = Orca::start(&SENDS, accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        let delivery = control_guard::Delivery::default();
        let refused = delivery
            .scope(control_guard::scope(Arc::new(|| false), async {
                send(&bridge, &chat, "op-1")
            }))
            .await;
        assert!(matches!(refused, Err(Error::Unavailable(_))));
        assert!(orca.methods().is_empty());
        assert_eq!(held(&bridge), None);
        // The attempt was marked before authority was checked.
        assert!(!delivery.not_started());

        let orca = Orca::start(&LAUNCH, creating(chat_started));
        let (bridge, chat) = orca.chat();
        let delivery = control_guard::Delivery::default();
        let refused = delivery
            .scope(control_guard::scope(Arc::new(|| false), async {
                bridge.create(chat.at.clone(), "op-1", "/Users/example/project", "hello")
            }))
            .await;
        assert!(matches!(refused, Err(Error::Unavailable(_))));
        assert_eq!(
            orca.methods(),
            ["worktree.show", "preflight.installedAgents"]
        );
        assert!(!delivery.not_started());
    }

    const LAUNCH: [&str; 4] = [
        "agent.launch.v2",
        "agent.launch.replay.v1",
        "agent.launch.surface.v1",
        "agent.launch.local-presentation.v1",
    ];

    /// An Orca with one workspace and two agents, whose launch answers
    /// what `launch` returns.
    fn creating(launch: fn() -> Option<Value>) -> Script {
        Box::new(move |request| match request["method"].as_str().unwrap() {
            "worktree.show" => Some(json!({"worktree": {"id": "ws-1", "hostId": "local"}})),
            "preflight.installedAgents" => Some(json!({"agents": ["codex", "claude"],
                "settings": {"defaultTuiAgent": "codex", "disabledTuiAgents": []}})),
            _ => launch(),
        })
    }

    fn chat_started() -> Option<Value> {
        Some(
            json!({"outcome": {"kind": "structured", "handle": "structworker_1",
                "sessionId": SESSION},
            "worktreeId": "ws-1",
            "prompt": {"delivery": "submit", "outcome": "journaled", "messageId": "m-1"}}),
        )
    }

    fn create(bridge: &Bridge, chat: &Chat) -> Result<Launched, Error> {
        bridge.create(chat.at.clone(), "op-1", "/Users/example/project", "hello")
    }

    #[test]
    fn a_chat_is_created_under_a_named_agent_only_if_orca_offers_it() {
        let orca = Orca::start(&LAUNCH, creating(chat_started));
        let (bridge, chat) = orca.chat();
        let offered: Vec<_> = bridge
            .agents(&chat.at, "/Users/example/project")
            .unwrap()
            .into_iter()
            .map(|agent| (agent.id, agent.default))
            .collect();
        assert_eq!(
            offered,
            [("codex".to_owned(), true), ("claude".to_owned(), false)]
        );
        let create = |agent| {
            bridge.create_as(
                chat.at.clone(),
                "op-1",
                "/Users/example/project",
                "hello",
                Some(agent),
            )
        };
        assert!(matches!(create("goose"), Err(Error::Unavailable(_))));
        assert!(!orca.methods().iter().any(|m| m == "agent.launch"));

        create("claude").unwrap();
        let methods = orca.methods();
        assert_eq!(methods.last().unwrap(), "agent.launch");
        let launch = serde_json::to_string(&orca.params(methods.len() - 1)).unwrap();
        assert!(launch.contains("\"claude\""), "{launch}");
        assert!(!launch.contains("\"codex\""), "{launch}");
    }

    #[test]
    fn orca_agent_and_dsh_use_the_named_rpc_agent() {
        for id in ["dsh", "orca", "orca-agent"] {
            let script: Script =
                Box::new(move |request| match request["method"].as_str().unwrap() {
                    "worktree.show" => Some(json!({"worktree":{"id":"ws-1"}})),
                    "preflight.installedAgents" => {
                        Some(json!({"agents":["codex",id],"settings":{"defaultTuiAgent":"codex"}}))
                    }
                    _ => chat_started(),
                });
            let orca = Orca::start(&LAUNCH, script);
            let (bridge, chat) = orca.chat();
            bridge
                .create_as(
                    chat.at.clone(),
                    "op-1",
                    "/Users/example/project",
                    "hello",
                    Some(id),
                )
                .unwrap();
            let params = orca.params(orca.methods().len() - 1);
            assert_eq!(params["agent"], id);
            assert_eq!(params["surface"], "chat");
        }
    }

    #[test]
    fn a_chat_is_created_in_the_workspace_under_orcas_default_agent() {
        let orca = Orca::start(&LAUNCH, creating(chat_started));
        let (bridge, chat) = orca.chat();
        assert_eq!(bridge.serving().unwrap(), chat.at);
        let launched = create(&bridge, &chat).unwrap();
        assert_eq!(launched.session_id, SESSION);
        assert_eq!(
            launched.first_message,
            create::FirstMessage::Journaled("m-1".into())
        );
        assert_eq!(
            orca.methods(),
            ["worktree.show", "preflight.installedAgents", "agent.launch"]
        );
        assert_eq!(orca.params(0)["worktree"], "path:/Users/example/project");
        assert_eq!(orca.params(1)["worktreeId"], "ws-1");
        let launch = orca.params(2);
        assert_eq!(launch["agent"], "codex");
        assert_eq!(launch["target"]["worktree"], "id:ws-1");
        assert_eq!(launch["surface"], "chat");
        assert_eq!(launch["presentation"], "background");
        assert_eq!(launch["prompt"]["text"], "hello");
    }

    #[test]
    fn a_launch_with_no_reply_is_asked_for_again_under_the_same_id_only() {
        let orca = Orca::start(&LAUNCH, creating(|| None));
        let (bridge, chat) = orca.chat();
        assert!(matches!(
            create(&bridge, &chat),
            Err(Error::UnknownOutcome(_))
        ));
        let methods = orca.methods();
        assert_eq!(methods[2..], ["agent.launch", "agent.launch"]);
        assert_eq!(orca.params(2), orca.params(3));
    }

    #[test]
    fn a_launch_answer_that_names_no_chat_is_an_unknown_outcome() {
        let orca = Orca::start(&LAUNCH, creating(|| Some(json!({"ok": true}))));
        let (bridge, chat) = orca.chat();
        assert!(matches!(
            create(&bridge, &chat),
            Err(Error::UnknownOutcome(_))
        ));
        assert_eq!(orca.methods().len(), 3);
    }

    #[test]
    fn a_creation_whose_reads_fail_created_nothing() {
        // A read that got no answer changed nothing, and says so.
        let orca = Orca::start(&LAUNCH, Box::new(|_| None));
        let (bridge, chat) = orca.chat();
        assert!(matches!(create(&bridge, &chat), Err(Error::Unavailable(_))));
        assert_eq!(orca.methods(), ["worktree.show"]);

        let orca = Orca::start(
            &LAUNCH,
            Box::new(|request| match request["method"].as_str().unwrap() {
                "worktree.show" => Some(json!({"worktree": {"id": "ws-1"}})),
                _ => None,
            }),
        );
        let (bridge, chat) = orca.chat();
        assert!(matches!(create(&bridge, &chat), Err(Error::Unavailable(_))));
        assert_eq!(
            orca.methods(),
            ["worktree.show", "preflight.installedAgents"]
        );
    }

    #[test]
    fn a_creation_orca_cannot_place_writes_nothing() {
        // No verified launch capability: the reads pass, the launch is
        // never written.
        let orca = Orca::start(&[STRUCTURED], creating(chat_started));
        let (bridge, chat) = orca.chat();
        assert!(matches!(create(&bridge, &chat), Err(Error::Unavailable(_))));
        assert_eq!(
            orca.methods(),
            ["worktree.show", "preflight.installedAgents"]
        );

        // Orca is set to start no agent.
        let blank = Orca::start(
            &LAUNCH,
            Box::new(|request| match request["method"].as_str().unwrap() {
                "worktree.show" => Some(json!({"worktree": {"id": "ws-1"}})),
                _ => Some(json!({"agents": ["codex"],
                    "settings": {"defaultTuiAgent": "blank"}})),
            }),
        );
        let (bridge, chat) = blank.chat();
        assert!(matches!(create(&bridge, &chat), Err(Error::Unavailable(_))));
        assert_eq!(blank.methods().len(), 2);

        // A link that was never read serves nothing.
        let unread = Bridge::new(blank.dir.path().to_owned());
        assert!(matches!(unread.serving(), Err(Error::Unavailable(_))));
    }

    #[test]
    fn a_chat_whose_prompts_cannot_be_read_is_not_taken_for_idle() {
        // No queue in this Orca: a send is only made into an idle chat.
        let orca = Orca::start(&[STRUCTURED, RECORDED], accepted());
        let idle = record(
            SESSION,
            lease("released", false, true, 1),
            settled("success"),
        );
        add_record(&orca.db, SESSION, &idle);
        let (bridge, chat) = orca.chat();
        assert_eq!(chat.state(), SessionState::Idle);

        // A turn starts, and what waits in it cannot be read.
        let running = record(
            SESSION,
            lease("live", true, false, 3),
            json!({"state": "open", "at": 1_764_201_660_000_i64}),
        );
        orca.sql(&format!(
            "UPDATE agent_session_records SET record_json = '{running}'"
        ));
        orca.sql("DROP TABLE journal_items");
        read(&bridge, &Machine);
        assert_eq!(chat.state(), SessionState::Unknown);
        assert!(matches!(
            send(&bridge, &chat, "op-1"),
            Err(Error::Unavailable(_))
        ));
        assert!(orca.methods().is_empty());
        // The store is read again at the next refresh, changed or not.
        let status = bridge.status.lock().unwrap();
        let Status::Live(_, snapshot) = &*status else {
            panic!("the scripted Orca is read");
        };
        assert_eq!(snapshot.stamp, None);
    }

    #[test]
    fn one_unreadable_chat_leaves_the_idle_ones_idle() {
        const OTHER: &str = "7a1d2c3b-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
        let orca = Orca::start(&[STRUCTURED, RECORDED], accepted());
        orca.running_chat();
        let idle = record(OTHER, lease("released", false, true, 1), settled("success"));
        add_record(&orca.db, OTHER, &idle);
        let (bridge, chat) = orca.chat();
        orca.sql("DROP TABLE journal_items");
        read(&bridge, &Machine);
        assert_eq!(chat.state(), SessionState::Unknown);
        let other = Chat::new(OTHER.into(), chat.at.clone(), bridge.clone());
        assert_eq!(other.state(), SessionState::Idle);
        bridge
            .send(&chat.at, OTHER, Some("op-1".into()), "hello", None)
            .unwrap();
        assert_eq!(orca.methods(), ["agentSession.send"]);
    }

    #[test]
    fn a_launch_that_is_gone_takes_nothing_more() {
        let orca = Orca::start(&SENDS, accepted());
        orca.running_chat();
        let mac = Mac::new();
        let bridge = Bridge::new(orca.dir.path().to_owned());
        read(&bridge, &mac);
        let chat = Chat::new(SESSION.into(), bridge.serving().unwrap(), bridge.clone());
        assert_eq!(chat.process_state(), ProcessState::Running);

        // The runtime stops answering while the launch is still there.
        orca.down.store(true, Ordering::SeqCst);
        for _ in 0..2 {
            read(&bridge, &mac);
            assert_eq!(chat.process_state(), ProcessState::Unknown);
            assert_eq!(chat.state(), SessionState::Unknown);
        }
        // Its exit is noticed although the runtime was not read in between.
        mac.exited.store(true, Ordering::SeqCst);
        read(&bridge, &mac);
        assert_eq!(chat.process_state(), ProcessState::Ended);
        assert_eq!(chat.state(), SessionState::Unknown);
        assert!(chat.pending().is_empty());
        assert!(matches!(
            send(&bridge, &chat, "op-1"),
            Err(Error::Unavailable(_))
        ));
        assert!(matches!(bridge.serving(), Err(Error::Unavailable(_))));
        assert!(orca.methods().is_empty());
        assert_eq!(held(&bridge), None);
    }

    #[test]
    fn another_runtime_in_the_same_launch_voids_the_chats_bound_to_the_old_one() {
        let orca = Orca::start(&SENDS, accepted());
        orca.running_chat();
        orca.item("approval-1", 2, 2, approval());
        let (bridge, chat) = orca.chat();
        assert_eq!(chat.pending().len(), 1);

        orca.serve_as("runtime-2");
        read(&bridge, &Machine);
        let now = bridge.serving().unwrap();
        assert_eq!(now.process, chat.at.process);
        assert_ne!(now, chat.at);
        // The old binding drives nothing, and the service replaces it.
        assert_eq!(chat.process_state(), ProcessState::Ended);
        assert_eq!(chat.state(), SessionState::Unknown);
        assert!(chat.pending().is_empty());
        assert!(matches!(
            send(&bridge, &chat, "op-1"),
            Err(Error::Unavailable(_))
        ));
        assert!(orca.methods().is_empty());
        // A chat bound to the runtime that serves now is driven.
        let chat = Chat::new(SESSION.into(), now, bridge.clone());
        assert_eq!(chat.process_state(), ProcessState::Running);
        assert_eq!(chat.pending().len(), 1);
        send(&bridge, &chat, "op-1").unwrap();
        assert_eq!(orca.sends(), 1);
    }

    /// A service that lists the scripted Orca's chats and nothing else.
    async fn service(orca: &Orca) -> Arc<AgentService> {
        let service = AgentService::start(crate::AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            offline_app_fixtures: true,
            orca: crate::orca_ide::Settings {
                home: Some(orca.dir.path().to_owned()),
            },
            ..Default::default()
        });
        service.rescan().await;
        service
    }

    /// The interaction events up to the first that `last` accepts:
    /// `(shown, id)`.
    async fn interactions(
        events: &mut tokio::sync::broadcast::Receiver<crate::Event>,
        last: impl Fn(&(bool, String)) -> bool,
    ) -> Vec<(bool, String)> {
        let mut seen = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let event = match events.recv().await.unwrap() {
                    crate::Event::Interaction(interaction) => (true, interaction.id),
                    crate::Event::InteractionResolved { interaction, .. } => (false, interaction),
                    _ => continue,
                };
                seen.push(event);
                if last(seen.last().unwrap()) {
                    break;
                }
            }
        })
        .await
        .expect("the service reports the interaction");
        seen
    }

    async fn attached(service: &AgentService, expected: &[ProcessIdentity]) {
        for _ in 0..500 {
            let now: Vec<_> = service
                .controllers_of(ControllerKind::Plugin)
                .into_iter()
                .map(|(_, process)| process)
                .collect();
            if now == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the controllers did not become {expected:?}");
    }

    const WAITING: &str = "orca-prompt:approval-1@2";

    #[tokio::test]
    async fn a_launch_that_exits_while_unreachable_takes_its_controllers_with_it() {
        let orca = Orca::start(&[STRUCTURED], accepted());
        orca.running_chat();
        orca.item("approval-1", 2, 2, approval());
        let service = service(&orca).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        let mac = Mac::new();
        let mut events = service.subscribe();

        refresh(&service, &bridge, &mac);
        let shown = interactions(&mut events, |(shown, _)| *shown).await;
        assert_eq!(shown, [(true, WAITING.to_owned())]);
        let launch = bridge.serving().unwrap().process;
        attached(&service, &[launch]).await;

        // Unreachable, the launch still there: nothing waits as far as is
        // known, and the controller stays.
        orca.down.store(true, Ordering::SeqCst);
        refresh(&service, &bridge, &mac);
        let hidden = interactions(&mut events, |(shown, _)| !*shown).await;
        assert_eq!(hidden, [(false, WAITING.to_owned())]);
        refresh(&service, &bridge, &mac);
        attached(&service, &[launch]).await;

        mac.exited.store(true, Ordering::SeqCst);
        refresh(&service, &bridge, &mac);
        attached(&service, &[]).await;
        assert!(orca.methods().is_empty());
    }

    #[tokio::test]
    async fn a_new_launch_resolves_what_the_old_one_showed_and_shows_its_own() {
        let orca = Orca::start(&[STRUCTURED], accepted());
        orca.running_chat();
        orca.item("approval-1", 2, 2, approval());
        let service = service(&orca).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        let mac = Mac::new();
        let mut events = service.subscribe();

        refresh(&service, &bridge, &mac);
        interactions(&mut events, |(shown, _)| *shown).await;
        let old = bridge.serving().unwrap().process;
        attached(&service, &[old]).await;

        // Another launch of Orca serves the same store.
        mac.start.store(8, Ordering::SeqCst);
        refresh(&service, &bridge, &mac);
        let new = bridge.serving().unwrap().process;
        assert_ne!(old, new);
        let seen = interactions(&mut events, |(shown, _)| *shown).await;
        assert_eq!(
            seen,
            [(false, WAITING.to_owned()), (true, WAITING.to_owned())]
        );
        attached(&service, &[new]).await;
        assert!(orca.methods().is_empty());
    }

    // -----------------------------------------------------------------
    // A Codex CLI in an Orca terminal (ADR 0011)

    const THREAD: &str = "0190f0c1-0000-7000-8000-00000000a0a1";
    const ORCA_AGENT: &str = "5b0c1d2e-0000-4000-8000-0000000000e1";
    const HANDLE: &str = "term_synthetic1";
    const PANE: &str = "tab-1:leaf-1";
    const PROMPT_CAPS: &[&str] = &[
        rpc::TERMINAL_PROMPT_DELIVERY,
        rpc::TERMINAL_AGENT_ID,
        rpc::REPLAY_ONLY_RETRY,
    ];

    /// What the scripted Orca shows of its terminals; a test changes it.
    #[derive(Clone)]
    struct Panes {
        /// The agent `agent.list` shows in the pane; `None` lists nothing.
        listed: Arc<Mutex<Option<&'static str>>>,
        /// The agent the pane runs when it is asked right before a send.
        runs: Arc<Mutex<&'static str>>,
        /// What `terminal.agentStatus` says.
        status: Arc<Mutex<&'static str>>,
        /// Whether `terminal.agentStatus` sees an agent in the pane.
        agent_running: Arc<AtomicBool>,
        /// The stages of a receipt; a replay of a key Orca never answered
        /// is refused as Orca refuses it.
        stages: Arc<Mutex<Vec<&'static str>>>,
        log: Arc<Mutex<Value>>,
        answered: Arc<Mutex<Vec<String>>>,
    }

    impl Panes {
        fn new() -> Self {
            Self {
                listed: Arc::new(Mutex::new(Some("done"))),
                runs: Arc::new(Mutex::new(ORCA_AGENT)),
                status: Arc::new(Mutex::new("idle")),
                agent_running: Arc::new(AtomicBool::new(true)),
                stages: Arc::new(Mutex::new(vec!["input_accepted", "turn_started"])),
                log: Arc::new(Mutex::new(Value::Null)),
                answered: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn script(&self) -> Script {
            let panes = self.clone();
            Box::new(move |request| {
                let params = &request["params"];
                Some(match request["method"].as_str().unwrap() {
                    "agent.list" => match *panes.listed.lock().unwrap() {
                        Some(state) => json!({"agents": [{
                            "orcaSessionId": ORCA_AGENT, "kind": "terminal", "agent": "codex",
                            "state": state, "worktreeId": "wt-1", "workspace": "repo",
                            "paneKey": PANE, "title": "codex", "updatedAt": 1}],
                            "truncated": false}),
                        None => json!({"agents": [], "truncated": false}),
                    },
                    "agent.read" => {
                        assert_eq!(params["id"], format!("orca_session_id:{ORCA_AGENT}"));
                        panes.log.lock().unwrap().clone()
                    }
                    "terminal.agentId" => {
                        assert_eq!(params["paneKey"], PANE);
                        let runs = *panes.runs.lock().unwrap();
                        json!({"orcaSessionId": format!("orca_session_id:{runs}")})
                    }
                    "terminal.resolvePane" => {
                        json!({"terminal": {"handle": HANDLE, "connected": true, "worktreeId": "wt-1"}})
                    }
                    "terminal.agentStatus" => json!({"agentStatus": {"handle": HANDLE,
                        "isRunningAgent": panes.agent_running.load(Ordering::SeqCst),
                        "status": *panes.status.lock().unwrap()}}),
                    "terminal.send" => {
                        let key = request["orchestrationRequestId"]
                            .as_str()
                            .unwrap()
                            .to_owned();
                        let replay = request["orchestrationContractVersion"] == 2;
                        let mut answered = panes.answered.lock().unwrap();
                        if replay && !answered.contains(&key) {
                            // The answer is a refusal: this harness writes
                            // every reply as a result, so the shape is
                            // checked by its absence of a receipt.
                            return Some(json!({}));
                        }
                        if !replay {
                            answered.push(key.clone());
                        }
                        let stages = panes.stages.lock().unwrap().clone();
                        json!({"send": {"handle": HANDLE, "accepted": true, "bytesWritten": 5,
                            "prompt": {"requestId": key, "stages": stages, "provider": "codex",
                                "submit":{"enteredAt":123},
                                "observation": "supported"}}})
                    }
                    other => panic!("unexpected {other}"),
                })
            })
        }
    }

    /// A Codex CLI thread, as the catalog lists it, and Orca's record that
    /// one of its terminal agents is that thread.
    fn codex_thread(orca: &Orca) -> tempfile::TempDir {
        let codex = tempfile::tempdir().unwrap();
        let day = codex.path().join("sessions/2026/12/01");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(
            day.join(format!("rollout-2026-12-01T09-00-00-{THREAD}.jsonl")),
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{THREAD}\",\"cwd\":\"/repo\",\"originator\":\"codex_cli_rs\",\"source\":\"cli\"}}}}\n"
            ),
        )
        .unwrap();
        let identities = crate::orca_ide::identity::tests::record(orca.dir.path());
        crate::orca_ide::identity::tests::link(&identities, ORCA_AGENT, "codex", THREAD, "local");
        codex
    }

    async fn codex_service(orca: &Orca, codex: &Path) -> Arc<AgentService> {
        let service = AgentService::start(crate::AgentConfig {
            codex_home: Some(codex.to_owned()),
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            offline_app_fixtures: true,
            orca: crate::orca_ide::Settings {
                home: Some(orca.dir.path().to_owned()),
            },
            ..Default::default()
        });
        service.rescan().await;
        service
    }

    fn plugin(service: &AgentService) -> bool {
        service
            .route(THREAD)
            .is_some_and(|route| route.route() == crate::route::Route::Plugin)
    }

    fn sent(orca: &Orca) -> Vec<Value> {
        orca.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request["method"] == "terminal.send")
            .cloned()
            .collect()
    }

    fn codex_log(entries: &[Value]) -> Value {
        json!({"orcaSessionId": ORCA_AGENT, "kind":"terminal", "agent":"codex",
            "source":"transcript","limited":false, "entries":entries})
    }

    #[tokio::test]
    async fn active_codex_prompt_and_replay_use_the_same_short_observation() {
        let panes = Panes::new();
        *panes.listed.lock().unwrap() = Some("working");
        *panes.status.lock().unwrap() = "working";
        *panes.stages.lock().unwrap() = vec!["input_accepted"];
        let log = codex_log(&[json!({"kind":"message","role":"user","text":"prior"})]);
        *panes.log.lock().unwrap() = log.clone();
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        refresh(&service, &bridge, &Mac::new());
        let at = bridge.serving().unwrap();

        let first = bridge.prompt(&at, THREAD, Some("active".into()), "steer", None);
        assert!(matches!(first, Err(Error::UnknownOutcome(_))));
        *panes.status.lock().unwrap() = "idle";
        *panes.listed.lock().unwrap() = Some("done");
        refresh(&service, &bridge, &Mac::new());
        assert!(!bridge.prompt_lookup(&at, THREAD, "active").unwrap());
        let sends = sent(&orca);
        assert_eq!(sends.len(), 2);
        assert_eq!(sends[0]["params"]["waitSubmitMs"], 500);
        assert_eq!(sends[1]["params"], sends[0]["params"]);
        assert_eq!(sends[1]["orchestrationContractVersion"], 2);
        assert_eq!(
            sends[1]["orchestrationRequestId"],
            sends[0]["orchestrationRequestId"]
        );

        *panes.stages.lock().unwrap() = vec!["input_accepted", "turn_started"];
        assert!(bridge.prompt_lookup(&at, THREAD, "active").unwrap());
        bridge
            .prompt(&at, THREAD, Some("idle".into()), "idle", None)
            .unwrap();
        *panes.listed.lock().unwrap() = Some("working");
        refresh(&service, &bridge, &Mac::new());
        bridge
            .prompt(&at, THREAD, Some("stale".into()), "stale", None)
            .unwrap();
        *panes.status.lock().unwrap() = "working";
        panes.log.lock().unwrap()["limited"] = json!(true);
        bridge
            .prompt(&at, THREAD, Some("limited".into()), "limited", None)
            .unwrap();
        let sends = sent(&orca);
        assert_eq!(sends.len(), 6);
        for frame in &sends[3..] {
            assert_eq!(frame["params"]["waitSubmitMs"], 8000);
        }
    }

    #[tokio::test]
    async fn late_terminal_confirmation_preserves_a_newer_receipt() {
        let panes = Panes::new();
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        refresh(&service, &bridge, &Mac::new());
        let at = bridge.serving().unwrap();
        // Model a second caller finishing the original confirmation and
        // sending the next prompt while the first ledger callback is busy.
        let confirm: crate::control_guard::Confirmation = {
            let owner = Arc::downgrade(&bridge);
            let at = at.clone();
            let first = AtomicBool::new(true);
            Arc::new(move || {
                if first.swap(false, Ordering::SeqCst) {
                    let bridge = owner.upgrade().unwrap();
                    assert!(bridge.prompt_lookup(&at, THREAD, "first")?);
                    bridge.prompt(&at, THREAD, Some("second".into()), "later", None)?;
                }
                Ok(())
            })
        };
        bridge
            .prompt(&at, THREAD, Some("first".into()), "early", Some(confirm))
            .unwrap();
        assert!(bridge.prompt_lookup(&at, THREAD, "second").unwrap());
        assert_eq!(panes.answered.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn idle_refresh_confirms_late_codex_history_without_a_viewer_or_replay() {
        let panes = Panes::new();
        *panes.listed.lock().unwrap() = Some("working");
        *panes.status.lock().unwrap() = "working";
        *panes.stages.lock().unwrap() = vec!["input_accepted"];
        let user = json!({"kind":"message","role":"user","text":"prior"});
        *panes.log.lock().unwrap() = codex_log(std::slice::from_ref(&user));
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        let mac = Mac::new();
        refresh(&service, &bridge, &mac);
        let at = bridge.serving().unwrap();
        let confirmed = Arc::new(Mutex::new(0));
        let count = confirmed.clone();
        let confirm: crate::control_guard::Confirmation = Arc::new(move || {
            *count.lock().unwrap() += 1;
            Ok(())
        });
        let send =
            |op: &str| bridge.prompt(&at, THREAD, Some(op.into()), op, Some(confirm.clone()));
        let reads = || orca.methods().iter().filter(|m| *m == "agent.read").count();
        assert!(matches!(send("late"), Err(Error::UnknownOutcome(_))));
        let before = reads();
        refresh(&service, &bridge, &mac);
        assert_eq!(reads(), before, "no polling the transcript during work");
        *panes.listed.lock().unwrap() = Some("done");
        refresh(&service, &bridge, &mac);
        assert_eq!(*confirmed.lock().unwrap(), 0);
        *panes.log.lock().unwrap() =
            codex_log(&[user, json!({"kind":"message","role":"user","text":"late"})]);
        refresh(&service, &bridge, &mac);
        assert_eq!(*confirmed.lock().unwrap(), 1);
        assert!(bridge.prompt_lookup(&at, THREAD, "late").unwrap());
        assert_eq!(reads(), before + 2);
        assert_eq!(sent(&orca).len(), 1);

        assert!(matches!(send("missing"), Err(Error::UnknownOutcome(_))));
        let before = reads();
        for _ in 0..5 {
            refresh(&service, &bridge, &mac);
        }
        assert_eq!(reads(), before + 2, "stop while the user entry is missing");
        assert_eq!(*confirmed.lock().unwrap(), 1);
        assert_eq!(sent(&orca).len(), 2);
    }

    #[tokio::test]
    async fn busy_codex_can_consume_a_prompt_without_starting_another_turn() {
        let panes = Panes::new();
        *panes.listed.lock().unwrap() = Some("working");
        *panes.status.lock().unwrap() = "working";
        *panes.stages.lock().unwrap() = vec!["input_accepted"];
        let user = json!({"kind":"message","role":"user","text":"hello"});
        let assistant = json!({"kind":"message","role":"assistant","text":"hello"});
        let prior = codex_log(std::slice::from_ref(&user));
        *panes.log.lock().unwrap() = prior.clone();
        let script = panes.script();
        let orca = Orca::start(
            PROMPT_CAPS,
            Box::new(move |req| {
                let mut response = script(req)?;
                if req["method"] == "terminal.send" && req["orchestrationContractVersion"] == 2 {
                    response["send"]["prompt"]["submit"] = Value::Null;
                }
                Some(response)
            }),
        );
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        refresh(&service, &bridge, &Mac::new());
        let at = bridge.serving().unwrap();
        let first = bridge.prompt(&at, THREAD, Some("op-1".into()), "hello", None);
        assert!(matches!(first, Err(Error::UnknownOutcome(_))), "{first:?}");
        let lookup = || bridge.prompt_lookup(&at, THREAD, "op-1").unwrap();
        let matched = codex_log(&[user.clone(), assistant.clone(), user.clone()]);
        for invalid in [
            prior,
            codex_log(&[user.clone(), assistant]),
            codex_log(&[user.clone(), user.clone(), user]),
            {
                let mut v = matched.clone();
                v["limited"] = json!(true);
                v
            },
            {
                let mut v = matched.clone();
                v["orcaSessionId"] = json!("other");
                v
            },
            {
                let mut v = matched.clone();
                v["entries"][0]["text"] = json!("changed");
                v
            },
            {
                let mut v = matched.clone();
                v["entries"][2]["text"] = json!("hello ");
                v
            },
        ] {
            *panes.log.lock().unwrap() = invalid;
            assert!(!lookup());
        }
        *panes.log.lock().unwrap() = matched;
        *panes.runs.lock().unwrap() = "different-session";
        assert!(!lookup(), "the original pane must still run this session");
        *panes.runs.lock().unwrap() = ORCA_AGENT;
        assert!(lookup(), "the next matching user input is visible in Orca");
        assert_eq!(panes.answered.lock().unwrap().len(), 1);
        assert_eq!(
            sent(&orca)
                .iter()
                .filter(|r| r.get("orchestrationContractVersion").is_none())
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn codex_requires_an_enter_receipt_even_when_the_text_matches() {
        for (busy, entered) in [(false, true), (false, false), (true, true), (true, false)] {
            let panes = Panes::new();
            if busy {
                *panes.listed.lock().unwrap() = Some("working");
                *panes.status.lock().unwrap() = "working";
            }
            *panes.stages.lock().unwrap() = vec!["input_accepted"];
            let prior = json!({"kind":"message","role":"user","text":"first"});
            *panes.log.lock().unwrap() = codex_log(std::slice::from_ref(&prior));
            let log = panes.log.clone();
            let script = panes.script();
            let orca = Orca::start(
                PROMPT_CAPS,
                Box::new(move |req| {
                    let mut response = script(req)?;
                    if req["method"] == "terminal.send" {
                        *log.lock().unwrap() = codex_log(&[
                            prior.clone(),
                            json!({"kind":"message","role":"user","text":"next"}),
                        ]);
                        if !entered {
                            response["send"]["prompt"]["submit"] = json!({"withheldFor":"dialog"});
                        }
                    }
                    Some(response)
                }),
            );
            let codex = codex_thread(&orca);
            let service = codex_service(&orca, codex.path()).await;
            let bridge = Bridge::new(orca.dir.path().to_owned());
            refresh(&service, &bridge, &Mac::new());
            let at = bridge.serving().unwrap();
            let result = bridge.prompt(&at, THREAD, Some("op".into()), "next", None);
            assert_eq!(result.is_ok(), entered, "{result:?}");
            assert_eq!(panes.answered.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn a_codex_cli_in_an_orca_terminal_takes_its_prompt_through_orca() {
        let panes = Panes::new();
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());

        // The link excludes desktop control even before the first runtime poll.
        assert!(plugin(&service));
        assert!(service.require_desktop_input(THREAD).is_err());
        refresh(&service, &bridge, &Mac::new());
        assert!(plugin(&service), "the terminal's thread goes through Orca");
        assert!(service.driven_by_plugin(THREAD));
        assert!(service.require_desktop_input(THREAD).is_ok());
        assert_eq!(service.session(THREAD).unwrap().state, "idle");

        service.send_to_plugin(THREAD, "hello").await.unwrap();
        assert_eq!(
            orca.methods(),
            [
                "agent.list",
                "agent.read",
                "terminal.agentId",
                "terminal.resolvePane",
                "terminal.agentStatus",
                "terminal.send"
            ]
        );
        let [send] = sent(&orca).try_into().unwrap();
        let params = &send["params"];
        assert_eq!(params["terminal"], HANDLE);
        assert_eq!(params["text"], "hello");
        assert_eq!(params["enter"], true);
        assert_eq!(params["agentPrompt"], true);
        assert_eq!(params["client"]["type"], "desktop");
        assert!(params.get("interrupt").is_none());
        assert!(params.get("requireAgentStatus").is_none());
        assert!(crate::viewer::is_uuid(
            send["orchestrationRequestId"].as_str().unwrap()
        ));
        assert!(send.get("orchestrationContractVersion").is_none());
        // Answers and stops stay in the terminal.
        let controller = service.controller(THREAD).unwrap();
        assert!(matches!(
            controller.interrupt().await,
            Err(Error::Unavailable(_))
        ));
    }

    #[tokio::test]
    async fn a_prompt_orca_did_not_see_start_is_held_and_its_receipt_asked_for_without_typing() {
        let panes = Panes::new();
        *panes.stages.lock().unwrap() = vec!["input_accepted"];
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        refresh(&service, &bridge, &Mac::new());
        let at = bridge.serving().unwrap();

        let first = bridge.prompt(&at, THREAD, Some("op-1".into()), "hello", None);
        assert!(matches!(first, Err(Error::UnknownOutcome(_))), "{first:?}");
        // The same operation again is a lookup, never a second prompt.
        let again = bridge.prompt(&at, THREAD, Some("op-1".into()), "hello", None);
        assert!(matches!(again, Err(Error::Unconfirmed { .. })), "{again:?}");
        // Another operation waits for the first one.
        let other = bridge.prompt(&at, THREAD, Some("op-2".into()), "next", None);
        assert!(
            matches!(other, Err(Error::Unconfirmed { ref operation, .. }) if operation == "op-1")
        );

        // The agent starts on it: the replay finds the receipt, the first
        // prompt is sent, and the next one goes out.
        *panes.stages.lock().unwrap() = vec!["input_accepted", "turn_started"];
        bridge
            .prompt(&at, THREAD, Some("op-2".into()), "next", None)
            .unwrap();
        let sends = sent(&orca);
        let typed: Vec<&Value> = sends
            .iter()
            .filter(|send| send.get("orchestrationContractVersion").is_none())
            .collect();
        assert_eq!(typed.len(), 2, "each prompt is typed once: {sends:?}");
        assert_eq!(typed[0]["params"]["text"], "hello");
        assert_eq!(typed[1]["params"]["text"], "next");
        assert_ne!(
            typed[0]["orchestrationRequestId"],
            typed[1]["orchestrationRequestId"]
        );
        let replays: Vec<&Value> = sends
            .iter()
            .filter(|send| send["orchestrationContractVersion"] == 2)
            .collect();
        assert!(!replays.is_empty());
        for replay in replays {
            assert_eq!(
                replay["orchestrationRequestId"],
                typed[0]["orchestrationRequestId"]
            );
            assert_eq!(replay["params"]["text"], "hello");
        }
        assert!(bridge.prompt_lookup(&at, THREAD, "op-2").unwrap());
    }

    #[tokio::test]
    async fn nothing_is_typed_into_a_pane_that_runs_another_agent_or_waits_for_an_approval() {
        let panes = Panes::new();
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        refresh(&service, &bridge, &Mac::new());
        let at = bridge.serving().unwrap();

        *panes.runs.lock().unwrap() = "0b5c1d2e-0000-4000-8000-0000000000f2";
        let other = bridge.prompt(&at, THREAD, Some("op-1".into()), "hello", None);
        assert!(matches!(other, Err(Error::Unavailable(_))), "{other:?}");

        *panes.runs.lock().unwrap() = ORCA_AGENT;
        *panes.status.lock().unwrap() = "permission";
        let waiting = bridge.prompt(&at, THREAD, Some("op-2".into()), "hello", None);
        assert!(matches!(waiting, Err(Error::Conflict(_))), "{waiting:?}");
        assert!(sent(&orca).is_empty());

        // Nothing was held: the next prompt goes out.
        *panes.status.lock().unwrap() = "working";
        bridge
            .prompt(&at, THREAD, Some("op-3".into()), "hello", None)
            .unwrap();
        assert_eq!(sent(&orca).len(), 1);
    }

    #[tokio::test]
    async fn an_orca_without_prompt_receipts_gets_nothing_typed() {
        let panes = Panes::new();
        let orca = Orca::start(&[rpc::TERMINAL_AGENT_ID], panes.script());
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        refresh(&service, &bridge, &Mac::new());

        let refused = service.send_to(THREAD, "hello").await;
        assert!(matches!(refused, Err(Error::Unavailable(_))), "{refused:?}");
        assert!(sent(&orca).is_empty());
    }

    #[tokio::test]
    async fn dsh_terminal_binds_exact_identity_and_sends_through_orca() {
        let panes = Panes::new();
        let script = panes.script();
        let orca = Orca::start(
            PROMPT_CAPS,
            Box::new(move |request| {
                let mut reply = script(request)?;
                if let Some(row) = reply.pointer_mut("/agents/0") {
                    row["agent"] = json!("dsh");
                }
                Some(reply)
            }),
        );
        let dir = tempfile::tempdir().unwrap();
        let session = format!("session-{THREAD}");
        let project = dir.path().join("sessions/example").join(&session);
        std::fs::create_dir_all(&project).unwrap();
        let header =
            json!({"type":"session","version":4,"id":session,"cwd":"/Users/example/project"});
        std::fs::write(project.join("session.v4.jsonl"), format!("{header}\n")).unwrap();
        let identities = crate::orca_ide::identity::tests::record(orca.dir.path());
        crate::orca_ide::identity::tests::link(&identities, ORCA_AGENT, "dsh", &session, "local");
        let service = AgentService::start(crate::AgentConfig {
            codex_home: None,
            orca_claude_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: Some(dir.path().to_owned()),
            offline_app_fixtures: true,
            orca: crate::orca_ide::Settings {
                home: Some(orca.dir.path().to_owned()),
            },
            ..Default::default()
        });
        service.rescan().await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        let mac = Mac::new();
        assert_ne!(service.session(&session).unwrap().process_state, "running");
        for (reported, expected) in [("done", "idle"), ("working", "running")] {
            *panes.listed.lock().unwrap() = Some(reported);
            refresh(&service, &bridge, &mac);
            let row = service.session(&session).unwrap();
            assert_eq!(row.process_state, "running");
            assert_eq!(row.state, expected);
        }
        assert!(service.orca_only(&session));
        service.send_to_plugin(&session, "hello").await.unwrap();
        assert_eq!(sent(&orca).len(), 1);
        *panes.listed.lock().unwrap() = None;
        refresh(&service, &bridge, &mac);
        attached(&service, &[]).await;
        assert_ne!(service.session(&session).unwrap().process_state, "running");
        assert!(service.require_desktop_input(&session).is_err());
    }

    #[tokio::test]
    async fn isolated_claude_uses_the_terminal_state_without_a_desktop_worker() {
        let panes = Panes::new();
        let script = panes.script();
        let orca = Orca::start(
            PROMPT_CAPS,
            Box::new(move |request| {
                let mut reply = script(request)?;
                if let Some(row) = reply.pointer_mut("/agents/0") {
                    row["agent"] = json!("claude");
                }
                Some(reply)
            }),
        );
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projects/example");
        std::fs::create_dir_all(&project).unwrap();
        let user =
            json!({"type":"user","entrypoint":"cli","message":{"role":"user","content":"hello"}});
        std::fs::write(project.join(format!("{THREAD}.jsonl")), format!("{user}\n")).unwrap();
        let identities = crate::orca_ide::identity::tests::record(orca.dir.path());
        crate::orca_ide::identity::tests::link(&identities, ORCA_AGENT, "claude", THREAD, "local");
        let service = AgentService::start(crate::AgentConfig {
            codex_home: None,
            orca_claude_home: Some(dir.path().to_owned()),
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            offline_app_fixtures: true,
            orca: crate::orca_ide::Settings {
                home: Some(orca.dir.path().to_owned()),
            },
            ..Default::default()
        });
        service.rescan().await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        let mac = Mac::new();
        assert_ne!(service.session(THREAD).unwrap().process_state, "running");
        for (reported, expected) in [("done", "idle"), ("working", "running")] {
            *panes.listed.lock().unwrap() = Some(reported);
            refresh(&service, &bridge, &mac);
            let row = service.session(THREAD).unwrap();
            assert_eq!(row.process_state, "running");
            assert_eq!(row.state, expected);
        }
        *panes.listed.lock().unwrap() = None;
        refresh(&service, &bridge, &mac);
        attached(&service, &[]).await;
        assert_ne!(service.session(THREAD).unwrap().process_state, "running");
        assert!(service.require_desktop_input(THREAD).is_err());
    }

    #[tokio::test]
    async fn isolated_codex_accepts_only_the_live_orca_controller() {
        let panes = Panes::new();
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let service = AgentService::start(crate::AgentConfig {
            codex_home: Some(orca.dir.path().join("desktop")),
            orca_codex_home: Some(codex.path().to_owned()),
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            offline_app_fixtures: true,
            orca: crate::orca_ide::Settings {
                home: Some(orca.dir.path().to_owned()),
            },
            ..Default::default()
        });
        service.rescan().await;
        assert!(service.session(THREAD).unwrap().muster_archivable);
        assert!(service.require_desktop_input(THREAD).is_err());
        let bridge = Bridge::new(orca.dir.path().to_owned());
        let mac = Mac::new();
        refresh(&service, &bridge, &mac);
        assert!(service.driven_by_plugin(THREAD));
        assert!(service.require_desktop_input(THREAD).is_ok());
        service.send_to_plugin(THREAD, "hello").await.unwrap();
        assert_eq!(sent(&orca).len(), 1);
        *panes.listed.lock().unwrap() = None;
        refresh(&service, &bridge, &mac);
        attached(&service, &[]).await;
        assert!(service.require_desktop_input(THREAD).is_err());
        assert!(service.send_to_plugin(THREAD, "late").await.is_err());
        assert_eq!(sent(&orca).len(), 1);
    }

    #[tokio::test]
    async fn a_closed_terminal_keeps_its_owner_without_a_desktop_fallback() {
        let panes = Panes::new();
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        let mac = Mac::new();
        refresh(&service, &bridge, &mac);
        assert!(plugin(&service));
        let launch = bridge.serving().unwrap().process;
        attached(&service, &[launch]).await;

        *panes.listed.lock().unwrap() = None;
        refresh(&service, &bridge, &mac);
        attached(&service, &[]).await;
        assert!(plugin(&service));
        assert!(service.require_desktop_input(THREAD).is_err());
        assert!(!service.driven_by_plugin(THREAD));
        assert!(service.send_to_plugin(THREAD, "late").await.is_err());
        assert!(sent(&orca).is_empty());
    }

    #[tokio::test]
    async fn terminal_link_outlives_restart_and_cannot_override_unconfirmed_input() {
        let panes = Panes::new();
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let service = codex_service(&orca, codex.path()).await;
        assert!(service.orca_only(THREAD));
        assert!(service.send_to(THREAD, "offline").await.is_err());
        assert!(orca.methods().is_empty());
        drop(service);
        let service = codex_service(&orca, codex.path()).await;
        assert!(service.orca_only(THREAD));
        assert!(!service.driven_by_plugin(THREAD));
        let bridge = Bridge::new(orca.dir.path().to_owned());
        refresh(&service, &bridge, &Mac::new());
        #[cfg(any(windows, target_os = "macos"))]
        {
            let guard = service.desktop_write_guard(THREAD);
            let origin = crate::unconfirmed::Origin::now("send");
            guard.arm(origin.clone(), None, None).unwrap();
            assert!(service.send_to_plugin(THREAD, "blocked").await.is_err());
            assert!(sent(&orca).is_empty());
            guard.release(&origin.token()).unwrap();
        }
        service.send_to_plugin(THREAD, "once").await.unwrap();
        assert_eq!(sent(&orca).len(), 1);
    }

    #[tokio::test]
    async fn a_late_local_link_excludes_desktop_even_before_a_runtime_poll() {
        use crate::orca_ide::identity;
        let panes = Panes::new();
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let codex = codex_thread(&orca);
        let db = identity::path(orca.dir.path());
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("DELETE FROM provider_links", []).unwrap();
        identity::tests::link(&db, "other", "claude", THREAD, "local");
        let service = codex_service(&orca, codex.path()).await;
        service.check_terminal_owner(THREAD).await.unwrap();
        assert!(!plugin(&service));
        struct Desktop;
        #[async_trait]
        impl Controller for Desktop {
            fn kind(&self) -> ControllerKind {
                ControllerKind::NativeApp
            }
            fn session_id(&self) -> String {
                THREAD.into()
            }
            fn state(&self) -> SessionState {
                SessionState::Idle
            }
            fn process_identity(&self) -> ProcessIdentity {
                ProcessIdentity { pid: 73, start: 7 }
            }
            fn process_state(&self) -> ProcessState {
                ProcessState::Running
            }
            fn pending(&self) -> Vec<PendingInteraction> {
                vec![]
            }
            async fn send(&self, _: &str) -> Result<(), Error> {
                panic!("unexpected desktop send")
            }
            async fn respond(&self, _: &str, _: &str, _: &str) -> Result<(), Error> {
                unreachable!()
            }
            async fn interrupt(&self) -> Result<(), Error> {
                unreachable!()
            }
            async fn stop(&self) {}
        }
        assert!(service.attach_native(Arc::new(Desktop)));
        assert!(service.retains_native_controller(THREAD));
        identity::tests::link(&db, ORCA_AGENT, "codex", THREAD, "local");
        service.check_terminal_owner(THREAD).await.unwrap();
        assert!(plugin(&service));
        assert!(service.require_desktop_input(THREAD).is_err());
        assert!(!service.retains_native_controller(THREAD));
        assert!(!service.attach_native(Arc::new(Desktop)));
        assert!(service.send_to(THREAD, "blocked").await.is_err());
        assert!(orca.methods().is_empty());
        let bridge = Bridge::new(orca.dir.path().to_owned());
        refresh(&service, &bridge, &Mac::new());
        assert!(service.driven_by_plugin(THREAD));
        identity::tests::link(&db, ORCA_AGENT, "codex", "another-thread", "local");
        assert!(service.send_to_plugin(THREAD, "ambiguous").await.is_err());
        assert!(sent(&orca).is_empty());
    }

    /// A Codex CLI in an Orca terminal that Orca's identity record does not
    /// name, its rollout, and an Orca that types into the pane as it is:
    /// each prompt typed is appended to the rollout when `records` is set,
    /// as the CLI would.
    struct Unnamed {
        panes: Panes,
        orca: Orca,
        _codex: tempfile::TempDir,
        service: Arc<AgentService>,
        bridge: Arc<Bridge>,
        mac: Mac,
        records: Arc<AtomicBool>,
        foreground: Arc<AtomicBool>,
    }

    async fn unnamed() -> Unnamed {
        let panes = Panes::new();
        *panes.listed.lock().unwrap() = None;
        *panes.stages.lock().unwrap() = vec![];
        panes.agent_running.store(false, Ordering::SeqCst);
        let records = Arc::new(AtomicBool::new(true));
        let rollout = Arc::new(Mutex::new(None::<PathBuf>));
        let script = panes.script();
        let orca = Orca::start(PROMPT_CAPS, {
            let (records, rollout) = (records.clone(), rollout.clone());
            Box::new(move |request| {
                if request["method"] == "terminal.send"
                    && request["orchestrationContractVersion"] != 2
                    && records.load(Ordering::SeqCst)
                    && let Some(path) = rollout.lock().unwrap().as_ref()
                {
                    let text = request["params"]["text"].as_str().unwrap();
                    let record = json!({"type":"response_item","payload":{"type":"message",
                        "role":"user","content":[{"type":"input_text","text":text}]}});
                    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
                    std::io::Write::write_all(&mut file, format!("{record}\n").as_bytes()).unwrap();
                }
                script(request)
            })
        });
        let codex = codex_thread(&orca);
        let db = crate::orca_ide::identity::path(orca.dir.path());
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute("DELETE FROM provider_links", [])
            .unwrap();
        *rollout.lock().unwrap() = Some(codex.path().join(format!(
            "sessions/2026/12/01/rollout-2026-12-01T09-00-00-{THREAD}.jsonl"
        )));
        let service = codex_service(&orca, codex.path()).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        let mac = Mac::new();
        refresh(&service, &bridge, &mac);
        let foreground = Arc::new(AtomicBool::new(true));
        let check = {
            let foreground = foreground.clone();
            Arc::new(move || {
                if foreground.load(Ordering::SeqCst) {
                    Ok(())
                } else {
                    Err("the CLI is not in the foreground of its Orca terminal".to_owned())
                }
            }) as PaneCheck
        };
        assert!(!plugin(&service));
        assert!(bridge.adopt(
            &service,
            THREAD,
            PaneProcess {
                pid: 4242,
                start: 9,
                pane: PANE.into(),
                worktree: "wt-1".into(),
            },
            check,
        ));
        Unnamed {
            panes,
            orca,
            _codex: codex,
            service,
            bridge,
            mac,
            records,
            foreground,
        }
    }

    #[tokio::test]
    async fn an_unnamed_cli_is_driven_through_its_pane_and_confirmed_by_its_rollout() {
        let t = unnamed().await;
        assert!(plugin(&t.service));
        assert!(!t.service.orca_only(THREAD));
        // Orca's own receipt shows no turn: the rollout confirms the send.
        t.service.send_to_plugin(THREAD, "hello").await.unwrap();
        let sent = sent(&t.orca);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["params"]["terminal"], HANDLE);
        assert_eq!(sent[0]["params"]["text"], "hello");
        // Orca's identity questions are never asked of a pane it does not
        // name.
        assert!(!t.orca.methods().iter().any(|m| m == "terminal.agentId"));
        // A refresh keeps the binding while the process runs.
        refresh(&t.service, &t.bridge, &t.mac);
        assert!(t.service.driven_by_plugin(THREAD));
    }

    #[tokio::test]
    async fn an_unnamed_cli_out_of_the_foreground_is_never_typed_into() {
        let t = unnamed().await;
        t.foreground.store(false, Ordering::SeqCst);
        let error = t.service.send_to_plugin(THREAD, "hello").await.unwrap_err();
        assert!(error.to_string().contains("foreground"), "{error}");
        assert!(sent(&t.orca).is_empty());
        // The binding is let go of; a later send finds the process again.
        assert!(!t.service.driven_by_plugin(THREAD));
    }

    #[tokio::test]
    async fn a_line_break_is_not_typed_raw_into_an_unnamed_cli() {
        let t = unnamed().await;
        assert!(t.service.send_to_plugin(THREAD, "one\ntwo").await.is_err());
        assert!(sent(&t.orca).is_empty());
        // Where Orca sees the agent, it takes the prompt as one.
        t.panes.agent_running.store(true, Ordering::SeqCst);
        t.service.send_to_plugin(THREAD, "one\ntwo").await.unwrap();
        assert_eq!(sent(&t.orca).len(), 1);
    }

    #[tokio::test]
    async fn an_unconfirmed_prompt_to_an_unnamed_cli_is_never_typed_again() {
        let t = unnamed().await;
        t.records.store(false, Ordering::SeqCst);
        let error = t.service.send_to_plugin(THREAD, "hello").await.unwrap_err();
        assert!(matches!(error, Error::UnknownOutcome(_)), "{error}");
        assert!(t.service.send_to_plugin(THREAD, "again").await.is_err());
        // Neither a second prompt nor a replay of the first reached Orca.
        assert_eq!(sent(&t.orca).len(), 1);
    }

    #[tokio::test]
    async fn an_unnamed_cli_that_exits_is_let_go_of() {
        let t = unnamed().await;
        t.mac.exited.store(true, Ordering::SeqCst);
        refresh(&t.service, &t.bridge, &t.mac);
        attached(&t.service, &[]).await;
        assert!(!plugin(&t.service));
        assert!(t.service.send_to_plugin(THREAD, "late").await.is_err());
        assert!(sent(&t.orca).is_empty());
    }

    #[tokio::test]
    async fn no_terminal_agent_is_asked_for_before_orca_identifies_one() {
        let panes = Panes::new();
        let orca = Orca::start(PROMPT_CAPS, panes.script());
        let service = service(&orca).await;
        let bridge = Bridge::new(orca.dir.path().to_owned());
        refresh(&service, &bridge, &Mac::new());
        assert!(orca.methods().is_empty());
    }
}
