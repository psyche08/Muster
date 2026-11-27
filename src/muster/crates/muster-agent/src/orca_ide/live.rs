//! Orca's chats, driven while the app runs: the link the daemon reads on a
//! period and one controller per listed chat (ADR 0340).
//!
//! What waits for a person and what runs is read from the store; every
//! change goes through [`super::rpc`], bound to the launch of Orca the link
//! was checked on. Nothing is sent twice: an operation Orca may have
//! carried out is asked about, never repeated.
//!
//! The driver builds the link only while the route's switch is on. The
//! request and result shapes used here come from Orca 1.4.278's installed code and are
//! not confirmed on a running instance (ADR 0340, "To confirm on a running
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
use super::rpc::{self, CallError, Request};
use super::store::{self, Lease};
use crate::app_link::Host;
use crate::controller::{Controller, ControllerEvent, ProcessIdentity, ProcessState};
use crate::model::{ControllerKind, PendingInteraction, SessionState};
use crate::{AgentService, Error};

/// How often the daemon reads the link.
const PERIOD: Duration = Duration::from_secs(2);
/// How long Orca may stay silent on a read or an answer.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long Orca may stay silent on a send.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// How long Orca may stay silent while it starts a chat.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(60);

/// The prefix of an interaction id: `orca-prompt:<item id>@<revision>`.
const PROMPT: &str = "orca-prompt:";
/// Orca holds a message sent during a turn in its queue only when it
/// offers this.
const QUEUED_MESSAGES: &str = "agent-session.queued-messages.v2";

impl From<rpc::Refusal> for Error {
    fn from(refusal: rpc::Refusal) -> Self {
        if refusal.outcome_unknown() {
            Error::UnknownOutcome("Orca does not know what became of the request".into())
        } else if refusal.already_resolved() {
            Error::Conflict("This was already answered in Orca".into())
        } else if refusal.stale() {
            Error::Conflict("This changed in Orca since it was read; read it again".into())
        } else {
            Error::Unavailable(format!(
                "Orca refused ({}): {}",
                refusal.code, refusal.message
            ))
        }
    }
}

impl From<CallError> for Error {
    fn from(error: CallError) -> Self {
        match error {
            CallError::NotSent(why) => Error::Unavailable(format!("Orca: {why}; nothing was sent")),
            CallError::Unknown(why) => Error::UnknownOutcome(format!("Orca: {why}")),
            CallError::Refused(refusal) => refusal.into(),
        }
    }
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
            None if self.stamp.is_some() => SessionState::Idle,
            None => SessionState::Unknown,
        }
    }
}

#[derive(Clone)]
enum Status {
    /// Orca's runtime could not be read.
    Unreachable,
    Live(Arc<rpc::Link>, Snapshot),
    /// The launch that served it exited.
    Gone(ProcessIdentity),
}

impl Status {
    fn process(&self) -> Option<ProcessIdentity> {
        match self {
            Status::Live(link, _) => Some(link.process()),
            _ => None,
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

/// Orca's live link.
pub struct Bridge {
    home: PathBuf,
    db: PathBuf,
    status: Mutex<Status>,
    /// The send of each chat that Orca has not confirmed.
    pending: Mutex<HashMap<String, PendingSend>>,
    /// The last confirmed send of each chat.
    confirmed: Mutex<HashMap<String, String>>,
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
    pub fn new(home: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            db: home.join(store::DB),
            home,
            status: Mutex::new(Status::Unreachable),
            pending: Mutex::new(HashMap::new()),
            confirmed: Mutex::new(HashMap::new()),
        })
    }

    fn live(&self, process: ProcessIdentity) -> Option<(Arc<rpc::Link>, Snapshot)> {
        match &*self.status.lock().unwrap() {
            Status::Live(link, snapshot) if link.process() == process => {
                Some((link.clone(), snapshot.clone()))
            }
            _ => None,
        }
    }

    fn view(&self, process: ProcessIdentity, session: &str) -> Option<View> {
        self.live(process)?.1.views.get(session).cloned()
    }

    /// Reads the chats that may be doing something. The store is read only
    /// when it changed since `previous`.
    fn snapshot(&self, previous: &Snapshot) -> Snapshot {
        let stamp = crate::catdesk::stamp(&self.db).ok();
        if stamp.is_some() && stamp == previous.stamp {
            return previous.clone();
        }
        let catalog = match store::sessions(&self.db) {
            Ok(catalog) => catalog,
            Err(error) => {
                log::debug!(target: "agent", "Orca's session store is not read: {error}");
                return Snapshot {
                    stamp: None,
                    views: previous.views.clone(),
                };
            }
        };
        let mut views = HashMap::new();
        for session in catalog.sessions.iter().filter(|s| s.listable()) {
            let open = session.last_turn.as_ref().is_some_and(|turn| turn.open);
            if !open && session.lease != Lease::Live {
                continue;
            }
            let Ok(waiting) = journal::waiting(&self.db, &session.id) else {
                // What it shows is not known this time.
                if let Some(view) = previous.views.get(&session.id) {
                    views.insert(session.id.clone(), view.clone());
                }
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
        Snapshot { stamp, views }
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
                let known = match &previous {
                    Status::Live(old, snapshot) if old.process() == link.process() => {
                        snapshot.clone()
                    }
                    _ => Snapshot::default(),
                };
                Status::Live(Arc::new(link), self.snapshot(&known))
            }
            Err(error) => {
                log::debug!(target: "agent", "Orca's runtime: {error}");
                let served = match &previous {
                    Status::Live(link, _) => Some(link.process()),
                    Status::Gone(process) => Some(*process),
                    Status::Unreachable => None,
                };
                match served {
                    Some(process) if host.exited(process) => Status::Gone(process),
                    _ => Status::Unreachable,
                }
            }
        }
    }

    /// One request to the launch `process`.
    fn operate(
        &self,
        process: ProcessIdentity,
        request: &Request,
        idle: Duration,
    ) -> Result<Value, CallError> {
        let Some((link, _)) = self.live(process) else {
            return Err(CallError::NotSent(
                "it is not running in the launch this session was read from".into(),
            ));
        };
        link.call(&Launch(process), request, idle)
    }

    /// A change, and what Orca made of it.
    fn change(
        &self,
        process: ProcessIdentity,
        request: &Request,
        idle: Duration,
    ) -> Result<Value, Error> {
        let result = self.operate(process, request, idle)?;
        rpc::outcome(result).map_err(Error::from)
    }

    /// The Orca operation id of a send, when this daemon or Orca's own
    /// record still knows it.
    fn sent_as(&self, session: &str, operation: &str) -> Option<String> {
        if let Some(row) = self
            .pending
            .lock()
            .unwrap()
            .get(session)
            .filter(|row| row.operation == operation)
        {
            return Some(row.orca.clone());
        }
        let mark = hex::encode(send_mark(session, operation));
        store::operation(&self.db, session, &mark).ok().flatten()
    }

    /// Read-only evidence that Orca recorded the message of a send. `false`
    /// is "not shown", never "not sent".
    fn lookup(
        &self,
        process: ProcessIdentity,
        session: &str,
        operation: &str,
    ) -> Result<bool, Error> {
        let Some(id) = self.sent_as(session, operation) else {
            return Ok(false);
        };
        let Ok(request) = Request::send_recorded(session, &id) else {
            return Ok(false);
        };
        let Ok(result) = self.operate(process, &request, TIMEOUT) else {
            return Ok(false);
        };
        if !rpc::outcome(result).is_ok_and(|value| value["recorded"] == true) {
            return Ok(false);
        }
        self.confirm_pending(session, operation)?;
        Ok(true)
    }

    /// The launch of Orca the link is read on. An error says why no chat
    /// can be created now; nothing was asked of Orca.
    pub fn serving(&self) -> Result<ProcessIdentity, Error> {
        self.status.lock().unwrap().process().ok_or_else(|| {
            Error::Unavailable(
                "Orca is not running on this Mac, or this Orca version is not verified".into(),
            )
        })
    }

    /// Starts a chat in the Orca workspace at `directory` with `text` as
    /// its first message, under Orca's default agent (ADR 0340, section
    /// 11). The two reads that choose the workspace and the agent create
    /// nothing. The launch is one request under one operation id: a reply
    /// that is lost is asked for again with that same request, which Orca
    /// answers from its record of the operation, and a second silence is
    /// an unknown outcome. Blocking.
    pub fn create(
        &self,
        process: ProcessIdentity,
        operation: &str,
        directory: &str,
        text: &str,
    ) -> Result<Launched, Error> {
        let Some((link, _)) = self.live(process) else {
            return Err(Error::Unavailable(
                "Orca is no longer running in the launch that was read; nothing was created".into(),
            ));
        };
        let host = Launch(process);
        let shown = match link.call(&host, &Request::worktree_show(directory)?, TIMEOUT) {
            Ok(shown) => shown,
            Err(CallError::Refused(refusal)) => {
                return Err(Error::Unavailable(format!(
                    "Orca has no workspace at this directory ({}); nothing was created",
                    refusal.code
                )));
            }
            Err(other) => return Err(other.into()),
        };
        let workspace = create::workspace(&shown)?;
        let found = link.call(
            &host,
            &Request::installed_agents(&workspace.id, workspace.host.as_deref())?,
            TIMEOUT,
        )?;
        let installed = create::installed(&found)?;
        let agent = installed.default_agent()?;
        let id = rpc::operation_id(now_ms(), mark("muster.orca.launch", directory, operation))?;
        let replay = link.host().offers(rpc::LAUNCH_REPLAY_REQUIRED);
        let request = Request::launch(&id, agent, &workspace.id, text, replay)?;
        crate::control_guard::check()?;
        let launch = || link.call(&host, &request, LAUNCH_TIMEOUT);
        let result = match launch() {
            // The first attempt may have created the chat, whatever the
            // second one met.
            Err(CallError::Unknown(_)) => launch().map_err(|error| {
                Error::UnknownOutcome(format!(
                    "Orca did not confirm the launch ({error}); it is not sent again"
                ))
            })?,
            other => other?,
        };
        create::launched(&rpc::outcome(result)?)
    }

    fn confirm_pending(&self, session: &str, operation: &str) -> Result<(), Error> {
        let mut pending = self.pending.lock().unwrap();
        if let Some(row) = pending
            .get(session)
            .filter(|row| row.operation == operation)
        {
            if let Some(confirm) = &row.confirmation {
                confirm()?;
            }
            pending.remove(session);
            self.confirmed
                .lock()
                .unwrap()
                .insert(session.into(), operation.into());
        }
        Ok(())
    }

    fn send(
        &self,
        process: ProcessIdentity,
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
        let old = self.pending.lock().unwrap().get(session).cloned();
        if let Some(old) = old {
            if !self.lookup(process, session, &old.operation)? {
                return Err(Error::Unconfirmed {
                    operation: old.operation,
                    message: "The previous Orca send is still unconfirmed".into(),
                });
            }
            if old.operation == operation {
                return Ok(());
            }
        }
        if self.confirmed.lock().unwrap().get(session) == Some(&operation) {
            return Ok(());
        }
        let Some((link, snapshot)) = self.live(process) else {
            return Err(CallError::NotSent(
                "it is not running in the launch this session was read from".into(),
            )
            .into());
        };
        // Without Orca's queue a message sent during a turn would steer
        // that turn, which is not what a send means here.
        let queue = link.host().offers(QUEUED_MESSAGES);
        if !queue && snapshot.state(session) != SessionState::Idle {
            return Err(Error::Unavailable(
                "This Orca version cannot hold a message while a turn runs; nothing was sent"
                    .into(),
            ));
        }
        crate::control_guard::check()?;
        let id = rpc::operation_id(now_ms(), send_mark(session, &operation))?;
        let request = Request::send(session, &id, text, queue)?;
        self.pending.lock().unwrap().insert(
            session.to_owned(),
            PendingSend {
                operation: operation.clone(),
                orca: id,
                confirmation,
            },
        );
        let refused = |refusal: rpc::Refusal| {
            if !refusal.outcome_unknown() {
                self.pending.lock().unwrap().remove(session);
            }
            Err(Error::from(refusal))
        };
        match link.call(&Launch(process), &request, SEND_TIMEOUT) {
            Ok(result) => match rpc::outcome(result) {
                Ok(_) => self.confirm_pending(session, &operation),
                Err(refusal) => refused(refusal),
            },
            Err(CallError::Refused(refusal)) => refused(refusal),
            Err(CallError::NotSent(why)) => {
                self.pending.lock().unwrap().remove(session);
                Err(CallError::NotSent(why).into())
            }
            Err(CallError::Unknown(_)) => {
                if self.lookup(process, session, &operation)? {
                    Ok(())
                } else {
                    Err(Error::UnknownOutcome(
                        "Waiting for Orca's record of the message; it is not sent again".into(),
                    ))
                }
            }
        }
    }
}

/// One Orca chat, driven through the runtime of one app launch.
pub struct Chat {
    session: String,
    process: ProcessIdentity,
    bridge: Arc<Bridge>,
}

impl Chat {
    fn new(session: String, process: ProcessIdentity, bridge: Arc<Bridge>) -> Arc<Self> {
        Arc::new(Self {
            session,
            process,
            bridge,
        })
    }

    /// The waiting prompt an interaction id names, as it was last read.
    fn prompt(&self, interaction: &str) -> Result<Prompt, Error> {
        self.bridge
            .view(self.process, &self.session)
            .and_then(|view| {
                view.prompts
                    .into_iter()
                    .find(|prompt| interaction_id(prompt) == interaction)
            })
            .ok_or_else(|| Error::NotFound(format!("interaction {interaction}")))
    }

    /// Runs one change off the runtime and reads its outcome.
    async fn change(&self, request: Request) -> Result<Value, Error> {
        let (bridge, process) = (self.bridge.clone(), self.process);
        crate::control_guard::spawn_blocking(move || bridge.change(process, &request, TIMEOUT))
            .await
            .map_err(|e| Error::UnknownOutcome(e.to_string()))?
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
            .live(self.process)
            .map_or(SessionState::Unknown, |(_, snapshot)| {
                snapshot.state(&self.session)
            })
    }
    fn process_identity(&self) -> ProcessIdentity {
        self.process
    }
    fn process_state(&self) -> ProcessState {
        match &*self.bridge.status.lock().unwrap() {
            Status::Live(link, _) if link.process() == self.process => ProcessState::Running,
            Status::Live(..) => ProcessState::Ended,
            Status::Gone(process) if *process == self.process => ProcessState::Ended,
            _ => ProcessState::Unknown,
        }
    }
    fn pending(&self) -> Vec<PendingInteraction> {
        self.bridge
            .live(self.process)
            .map(|(_, snapshot)| snapshot.interactions(&self.session))
            .unwrap_or_default()
    }

    async fn send(&self, text: &str) -> Result<(), Error> {
        let operation = crate::control_guard::current_operation().filter(|s| !s.is_empty());
        let confirmation = crate::control_guard::current_delivery().and_then(|d| d.confirmation());
        let (bridge, process, session, text) = (
            self.bridge.clone(),
            self.process,
            self.session.clone(),
            text.to_owned(),
        );
        crate::control_guard::spawn_blocking(move || {
            bridge.send(process, &session, operation, &text, confirmation)
        })
        .await
        .map_err(|e| Error::UnknownOutcome(e.to_string()))?
    }

    async fn lookup_send(&self, operation: &str) -> Result<bool, Error> {
        let (bridge, process, session, operation) = (
            self.bridge.clone(),
            self.process,
            self.session.clone(),
            operation.to_owned(),
        );
        tokio::task::spawn_blocking(move || bridge.lookup(process, &session, &operation))
            .await
            .map_err(|e| Error::Unavailable(e.to_string()))?
    }

    fn release_unconfirmed(&self, operation: &str) -> Result<(), Error> {
        if self.bridge.lookup(self.process, &self.session, operation)?
            || self
                .bridge
                .confirmed
                .lock()
                .unwrap()
                .get(&self.session)
                .is_some_and(|op| op == operation)
        {
            return Err(Error::Conflict(
                "Orca already recorded the original message".into(),
            ));
        }
        let mut pending = self.bridge.pending.lock().unwrap();
        match pending.get(&self.session) {
            Some(row) if row.operation == operation => {
                pending.remove(&self.session);
                Ok(())
            }
            Some(_) => Err(Error::Conflict("Another Orca send is unconfirmed".into())),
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
            return Err(Error::Invalid("Use the structured question card".into()));
        }
        if !answer.is_empty() {
            return Err(Error::Invalid("An Orca approval takes no text".into()));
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
            _ => return Err(Error::Invalid("This option is not offered".into())),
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
            return Err(Error::Invalid(
                "Choose one of the approval's options".into(),
            ));
        }
        let pending = self
            .pending()
            .into_iter()
            .find(|pending| pending.id == interaction)
            .ok_or_else(|| Error::NotFound(format!("interaction {interaction}")))?;
        let plans = crate::questions::validate(&pending, answers)?;
        let mut replies = Vec::new();
        for plan in plans {
            let given = answers
                .iter()
                .find(|answer| answer.question_id == plan.question.id)
                .ok_or_else(|| Error::Invalid("Missing question answer".into()))?;
            // An option Orca gave no id cannot be named back to it.
            if plan.question.id.is_empty() || given.option_ids.iter().any(String::is_empty) {
                return Err(Error::Unavailable(
                    "This question cannot be answered from here; answer it in Orca".into(),
                ));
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

    async fn interrupt(&self) -> Result<(), Error> {
        // The turn named is the one last read, so a turn that started
        // since is not the one stopped.
        let turn = self
            .bridge
            .view(self.process, &self.session)
            .and_then(|view| view.turn)
            .filter(|turn| turn.state == "running")
            .ok_or_else(|| Error::Unavailable("Orca shows no running turn to stop".into()))?;
        let request = Request::cancel(&self.session, &fresh_id()?, &turn.id)?;
        let result = self.change(request).await?;
        if result["cancelled"] == false {
            return Err(Error::Conflict(
                "Orca had no running turn to stop by the time it was asked".into(),
            ));
        }
        Ok(())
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

/// Reads Orca once and brings the service up to date: controllers for the
/// listed chats bound to the launch that serves the runtime, their state
/// and waiting prompts, and their detachment when that launch exits or
/// another replaces it. Blocking; the daemon runs it off its runtime.
pub fn refresh(agent: &AgentService, bridge: &Arc<Bridge>, host: &dyn Host) {
    let previous = bridge.status.lock().unwrap().clone();
    let status = bridge.read(host);
    *bridge.status.lock().unwrap() = status.clone();
    let events = agent.controller_events();
    let send = |session: &str, event: ControllerEvent| {
        let _ = events.try_send((session.to_string(), event));
    };
    if let Some(process) = status.process() {
        for session in agent.list(Some(super::PROVIDER), 0) {
            let controller = Chat::new(session.id, process, bridge.clone());
            agent.attach_native(controller as Arc<dyn Controller>);
        }
    }
    let mut launches = Vec::new();
    for process in [previous.process(), status.process()].into_iter().flatten() {
        if !launches.contains(&process) {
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
    // A launch that exited, or that another replaced, takes its
    // controllers with it.
    let ended = match (previous.process(), &status) {
        (Some(old), Status::Live(link, _)) if old != link.process() => Some(old),
        (Some(old), Status::Gone(_)) => Some(old),
        _ => None,
    };
    if let Some(process) = ended {
        for (session, _) in controllers.iter().filter(|(_, p)| *p == process) {
            send(session, ControllerEvent::Detached { process });
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::orca_ide::store::tests::{add_record, lease, record, store as new_store};
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::path::Path;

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

    type Script = Box<dyn Fn(&Value) -> Option<Value> + Send>;

    /// A scripted Orca with a synthetic token, serving a synthetic store.
    /// The script answers every request but `status.get`; `None` closes
    /// the connection without a reply.
    struct Orca {
        dir: tempfile::TempDir,
        db: PathBuf,
        seen: Arc<Mutex<Vec<Value>>>,
    }

    impl Orca {
        fn start(capabilities: &'static [&'static str], script: Script) -> Self {
            // A short directory name: a Unix socket path is bounded.
            let dir = tempfile::Builder::new().prefix("o").tempdir().unwrap();
            let socket = dir.path().join("o-1.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let file = dir.path().join(rpc::RUNTIME_FILE);
            let runtime = json!({"runtimeId": "runtime-1", "pid": std::process::id(),
                "startedAt": 1, "authToken": "synthetic-token",
                "transports": [{"kind": "unix", "endpoint": socket.to_str().unwrap()}]});
            std::fs::write(&file, runtime.to_string()).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
            let db = new_store(dir.path());
            let seen = Arc::new(Mutex::new(Vec::new()));
            let log = seen.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { return };
                    let mut line = String::new();
                    if BufReader::new(&stream).read_line(&mut line).unwrap_or(0) == 0 {
                        continue;
                    }
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let result = if request["method"] == "status.get" {
                        Some(
                            json!({"runtimeId": "runtime-1", "runtimeProtocolVersion": 3,
                            "minCompatibleRuntimeClientVersion": 2, "graphStatus": "ready",
                            "appVersion": "1.4.278", "capabilities": capabilities}),
                        )
                    } else {
                        log.lock().unwrap().push(request.clone());
                        script(&request)
                    };
                    if let Some(result) = result {
                        let reply = json!({"id": request["id"], "ok": true, "result": result,
                            "_meta": {"runtimeId": "runtime-1"}});
                        let _ = stream.write_all(format!("{reply}\n").as_bytes());
                    }
                }
            });
            Self { dir, db, seen }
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

        fn params(&self, index: usize) -> Value {
            self.seen.lock().unwrap()[index]["params"].clone()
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

        /// The link after one read, and the controller of the chat.
        fn chat(&self) -> (Arc<Bridge>, Arc<Chat>) {
            let bridge = Bridge::new(self.dir.path().to_owned());
            let status = bridge.read(&Machine);
            let process = status.process().expect("the scripted Orca is read");
            *bridge.status.lock().unwrap() = status;
            let chat = Chat::new(SESSION.into(), process, bridge.clone());
            (bridge, chat)
        }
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

    #[test]
    fn a_read_shows_what_runs_and_what_waits() {
        let orca = Orca::start(&[STRUCTURED], accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        assert_eq!(chat.state(), SessionState::Running);
        assert!(chat.pending().is_empty());
        assert_eq!(chat.process_state(), ProcessState::Running);

        orca.item("approval-1", 2, 2, approval());
        let status = bridge.read(&Machine);
        *bridge.status.lock().unwrap() = status;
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
        let status = bridge.read(&Machine);
        *bridge.status.lock().unwrap() = status;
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

    #[test]
    fn a_lost_reply_is_asked_about_and_never_sent_again() {
        // The send gets no reply; Orca then says it has no such message.
        let orca = Orca::start(
            &[STRUCTURED, QUEUED_MESSAGES, RECORDED],
            Box::new(|request| match request["method"].as_str().unwrap() {
                "agentSession.send" => None,
                _ => Some(json!({"recorded": false})),
            }),
        );
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        let process = chat.process;
        let first = bridge.send(process, SESSION, Some("op-1".into()), "hello", None);
        assert!(matches!(first, Err(Error::UnknownOutcome(_))));
        assert_eq!(
            orca.methods(),
            ["agentSession.send", "agentSession.sendRecorded"]
        );
        let sent = orca.params(0)["envelope"]["clientOperationId"].clone();
        assert_eq!(orca.params(1)["clientMessageId"], sent);
        assert!(!bridge.lookup(process, SESSION, "op-1").unwrap());

        // The same operation again, and another one: neither is written.
        for operation in ["op-1", "op-2"] {
            let again = bridge.send(process, SESSION, Some(operation.into()), "hello", None);
            assert!(matches!(again, Err(Error::Unconfirmed { .. })));
        }
        assert_eq!(
            orca.methods()
                .iter()
                .filter(|m| *m == "agentSession.send")
                .count(),
            1
        );

        // An explicit release lets the next send through.
        chat.release_unconfirmed("op-1").unwrap();
        assert!(bridge.pending.lock().unwrap().is_empty());
    }

    #[test]
    fn a_recorded_message_confirms_the_send_without_a_second_write() {
        let orca = Orca::start(
            &[STRUCTURED, QUEUED_MESSAGES, RECORDED],
            Box::new(|request| match request["method"].as_str().unwrap() {
                "agentSession.send" => None,
                _ => Some(json!({"recorded": true})),
            }),
        );
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        let process = chat.process;
        bridge
            .send(process, SESSION, Some("op-1".into()), "hello", None)
            .unwrap();
        // The same operation asked again is already done.
        bridge
            .send(process, SESSION, Some("op-1".into()), "hello", None)
            .unwrap();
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
    fn a_send_is_found_again_through_orcas_own_record() {
        let orca = Orca::start(&[STRUCTURED, RECORDED], accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        // Nothing remembers the operation: no evidence, and no request.
        assert!(!bridge.lookup(chat.process, SESSION, "op-9").unwrap());
        assert!(orca.methods().is_empty());

        // A daemon that restarted finds the id in Orca's receipts.
        let id = rpc::operation_id(1_764_201_600_000, send_mark(SESSION, "op-9")).unwrap();
        rusqlite::Connection::open(&orca.db)
            .unwrap()
            .execute(
                "INSERT INTO agent_session_command_receipts
                    (operation_id, session_id, caller_key, method, fingerprint, status, accepted_at)
                 VALUES (?1, ?2, 'caller', 'agentSession.send', 'f', 'accepted', 1)",
                [id.as_str(), SESSION],
            )
            .unwrap();
        assert!(bridge.lookup(chat.process, SESSION, "op-9").unwrap());
        assert_eq!(orca.methods(), ["agentSession.sendRecorded"]);
        assert_eq!(orca.params(0)["clientMessageId"], id.as_str());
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

    #[test]
    fn a_chat_is_created_in_the_workspace_under_orcas_default_agent() {
        let orca = Orca::start(&LAUNCH, creating(chat_started));
        let (bridge, chat) = orca.chat();
        assert_eq!(bridge.serving().unwrap(), chat.process);
        let launched = bridge
            .create(chat.process, "op-1", "/Users/example/project", "hello")
            .unwrap();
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
        let lost = bridge.create(chat.process, "op-1", "/Users/example/project", "hello");
        assert!(matches!(lost, Err(Error::UnknownOutcome(_))));
        let methods = orca.methods();
        assert_eq!(methods[2..], ["agent.launch", "agent.launch"]);
        assert_eq!(orca.params(2), orca.params(3));
    }

    #[test]
    fn a_creation_orca_cannot_place_writes_nothing() {
        // No verified launch capability: the reads pass, the launch is
        // never written.
        let orca = Orca::start(&[STRUCTURED], creating(chat_started));
        let (bridge, chat) = orca.chat();
        let refused = bridge.create(chat.process, "op-1", "/Users/example/project", "hello");
        assert!(matches!(refused, Err(Error::Unavailable(_))));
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
        let refused = bridge.create(chat.process, "op-1", "/Users/example/project", "hello");
        assert!(matches!(refused, Err(Error::Unavailable(_))));
        assert_eq!(blank.methods().len(), 2);

        // A link that was never read serves nothing.
        let unread = Bridge::new(blank.dir.path().to_owned());
        assert!(matches!(unread.serving(), Err(Error::Unavailable(_))));
    }

    #[test]
    fn a_launch_that_is_gone_takes_nothing_more() {
        let orca = Orca::start(&[STRUCTURED], accepted());
        orca.running_chat();
        let (bridge, chat) = orca.chat();
        let other = ProcessIdentity { pid: 1, start: 1 };
        assert!(matches!(
            bridge.operate(other, &Request::status(), TIMEOUT),
            Err(CallError::NotSent(_))
        ));
        *bridge.status.lock().unwrap() = Status::Gone(chat.process);
        assert_eq!(chat.process_state(), ProcessState::Ended);
        assert_eq!(chat.state(), SessionState::Unknown);
        assert!(chat.pending().is_empty());
    }
}
