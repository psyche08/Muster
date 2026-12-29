//! muster-agent (ARCHITECTURE §3.6.2): the agent service behind musterd. Every
//! session has one viewer (its transcript on disk) and at most one
//! controller (the desktop Accessibility channel attached by musterd).
//! Desktop Chat-mode conversations (`desktop_chat`) have no transcript: the
//! platform reports what the app shows and the service keeps it.

pub mod app_link;
mod app_rpc;
pub mod attachments;
pub mod ax_agent;
pub mod ax_engine;
pub mod ax_recovery;
mod cache;
pub mod catalog;
mod changes;
pub mod chat_catalog;
pub mod claude;
pub mod claude_cards;
pub mod claude_identity;
pub mod claude_peer;
pub mod claude_runtime;
pub mod cli;
pub mod cloud;
pub mod codex;
#[cfg(target_os = "macos")]
pub mod codex_approvals;
pub mod codex_global_state;
mod codex_history;
#[cfg(target_os = "macos")]
pub mod codex_resume;
#[cfg(any(windows, target_os = "macos"))]
pub mod codex_writer;
pub mod controller;
pub mod deepseek;
pub mod deepseek_app;
pub mod desktop_chat;
pub mod desktop_lock;
mod discovery;
pub mod display_text;
pub mod files;
mod history_store;
pub mod idle_compact;
mod inline_image;
pub mod jsonl;
pub mod launch;
pub mod local_input;
pub mod local_path;
pub mod model;
mod muster_archive;
pub mod native_approval;
pub mod native_code_answer;
pub mod native_code_send;
pub mod native_identity;
pub mod native_key;
pub mod native_navigation;
pub mod native_options;
pub mod native_organization;
pub mod native_scan;
pub mod native_send;
pub mod native_sidebar;
pub mod native_step;
pub mod native_tree;
pub mod orca_ide;
pub mod organization;
pub mod owner_endpoint;
pub mod places;
pub mod plugin_control;
pub mod prediction;
pub mod price_catalog;
pub mod profile;
mod provider;
pub mod provider_quota;
pub mod questions;
pub mod queue;
pub mod receipt;
mod recency;
pub mod route;
mod search;
mod sections;
pub mod session_ref;
pub mod side_chat;
pub mod text;
pub mod transcript;
pub mod unconfirmed;
mod usage;
pub mod viewer;
pub mod voice;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::{broadcast, mpsc};

use crate::controller::{Controller, ControllerEvent, ProcessIdentity, ProcessState};
use crate::desktop_chat::{ChatApp, ChatKey, ChatLine, ChatTranscript};
pub use crate::model::{AgentMessage, AgentSession, PendingInteraction};
use crate::model::{ControllerKind, Message, MessageKind, Provider, Role, SessionState};
use crate::session_ref::{Domain, SessionRef};
use crate::viewer::{Discovered, Viewer};

mod config;
mod error;
mod event;
mod service;

pub use crate::config::AgentConfig;
pub use crate::error::Error;
pub use crate::event::Event;
#[cfg(target_os = "macos")]
pub use crate::service::EndDeps;

struct Open {
    history_index: muster_proto::history::Index,
    outline: muster_proto::outline::Outline,
    viewer: Option<Box<dyn Viewer>>,
    generation: Arc<()>,
    meta: model::SessionMeta,
    custom_title: bool,
    notice: String,
    /// The viewer's running turn as of its last read (ADR 0010).
    progress: Option<muster_proto::v1::TurnProgress>,
    messages: Vec<Message>,
    last_used: Instant,
    stat: (SystemTime, u64),
}

/// A desktop Chat-mode conversation as last seen on screen.
struct ChatEntry {
    app: ChatApp,
    key: ChatKey,
    title: String,
    transcript: ChatTranscript,
    updated_unix: u64,
}

const RUNTIME_FRESHNESS: Duration = Duration::from_secs(10);

struct RuntimeObservation {
    observed: Instant,
    activity: SessionState,
    process_state: ProcessState,
    /// The verified worker's launch (`ProcessIdentity::start`).
    start: u64,
    /// What Claude Code's registry said of the session's own worker; `None`
    /// for every other observation, a Codex worker's or a subagent's.
    claude: Option<ClaudeWorker>,
}

/// A Claude desktop worker as its registration and the process probe
/// described it. Only this can offer End process on an app session
/// (ADR 0008), and only as a hint: the End itself reads it all again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ClaudeWorker {
    /// An interactive worker on its own peer socket.
    interactive: bool,
    /// When it last turned idle, in unix seconds; `None` unless idle.
    idle_since: Option<u64>,
    /// Whether all its children are git's fsmonitor wrapper.
    quiet_children: Option<bool>,
    /// That nothing else holds the session: no prompt or question waits for
    /// the person, no desktop write is unconfirmed, and no other app owns
    /// it. Read only for a worker that is otherwise [`Self::ready`].
    unheld: bool,
}

impl ClaudeWorker {
    /// How long a worker must have been idle before End process is offered.
    const IDLE_FOR: u64 = 600;

    /// Whether the worker itself could be ended at `now` (unix seconds).
    fn ready(&self, now: u64) -> bool {
        self.interactive
            && self.quiet_children == Some(true)
            && self
                .idle_since
                .is_some_and(|since| now >= since.saturating_add(Self::IDLE_FOR))
    }

    fn endable(&self, now: u64) -> bool {
        self.ready(now) && self.unheld
    }
}

/// A cloud session as last listed, and its transcript once someone read it.
struct CloudEntry {
    provider: Provider,
    remote: cloud::RemoteSession,
    /// Serialized read state; `None` until the first successful fetch.
    transcript: Arc<tokio::sync::Mutex<Option<cloud::Transcript>>>,
    opened: bool,
    messages: Vec<Message>,
    last_used: Option<Instant>,
    /// The last read's failure, logged once.
    error: Option<String>,
}

/// A single committed native catalog, before caller visibility filtering.
pub struct CatalogSnapshot {
    /// Some until the first discovery commits, even if the cache was empty.
    /// Display-only roots never participate in session lookup or control.
    pub preview: Option<Vec<AgentSession>>,
    pub sessions: Vec<AgentSession>,
    pub sections: Vec<muster_proto::v1::AgentSection>,
    pub notices: Vec<(String, String)>,
}

/// The catalog the pages of every watching client are built from, built
/// once for all of them (`AgentService::watched_catalog`, ADR 0009).
#[derive(Default)]
struct CatalogFeed {
    /// Open [`CatalogWatch`]es.
    watchers: usize,
    /// The service's events, received only while some client watches: a
    /// receiver nobody reads would keep the last 1,024 events alive.
    events: Option<WatchEvents>,
    /// A catalog event came since `current` was built.
    dirty: bool,
    current: Option<Arc<CatalogSnapshot>>,
    /// Never goes back, so a number from before an idle spell never matches.
    generation: u64,
}

/// A client watching the catalog (`AgentService::watch_catalog`). While one
/// is open the shared catalog follows the service's events; when the last
/// one closes it lets go of them and of its last build.
pub struct CatalogWatch(Arc<AgentService>);

impl Drop for CatalogWatch {
    fn drop(&mut self) {
        let mut feed = self.0.catalog_feed.lock().unwrap();
        feed.watchers -= 1;
        if feed.watchers == 0 {
            feed.events = None;
            feed.current = None;
        }
    }
}

struct Inner {
    rpc: HashMap<String, app_rpc::Reader>,
    sides: Option<side_chat::journal::Store>,
    metadata_generation: u64,
    sections: sections::Catalog,
    catalog: HashMap<String, Discovered>,
    startup: Option<Vec<service::startup::Row>>,
    open: HashMap<String, Open>,
    controllers: HashMap<String, Arc<dyn Controller>>,
    orca_owners: orca_ide::identity::Owners,
    interactions: HashMap<String, String>,
    exited: HashSet<String>,
    runtime: HashMap<String, RuntimeObservation>,
    chats: HashMap<String, ChatEntry>,
    queued: HashMap<String, Vec<PendingInteraction>>,
    /// The providers' cloud sessions, by service id (`cloud:<provider>:…`).
    cloud: HashMap<String, CloudEntry>,
    watching: HashMap<String, usize>,
    /// The suggested next message after a Codex session's newest completed
    /// turn, by session.
    predictions: HashMap<String, Prediction>,
}

/// A suggestion for one completed turn; `text` is `None` while it is asked
/// for or when there is none.
struct Prediction {
    turn: String,
    /// `None` while asked; then the provider's answer or failure class.
    outcome: Option<Result<Option<String>, prediction::Failure>>,
}

impl Prediction {
    fn text(&self) -> Option<&str> {
        match &self.outcome {
            Some(Ok(Some(text))) => Some(text),
            _ => None,
        }
    }
    /// `AgentSession.composer_suggestion_state` (ADR 0010).
    fn state(&self) -> String {
        match &self.outcome {
            None => "pending".into(),
            Some(Ok(Some(_))) => "ready".into(),
            Some(Ok(None)) => "empty".into(),
            Some(Err(class)) => format!("unavailable:{class}"),
        }
    }
}

/// Keeps a transcript alive only while an authorized RPC watch is open.
pub struct SessionWatch {
    service: Arc<AgentService>,
    session: String,
}

impl Drop for SessionWatch {
    fn drop(&mut self) {
        let mut inner = self.service.inner.lock().unwrap();
        if let Some(count) = inner.watching.get_mut(&self.session) {
            *count -= 1;
            if *count == 0 {
                inner.watching.remove(&self.session);
            }
        }
        if let Some(open) = inner.open.get_mut(&self.session) {
            open.last_used = Instant::now();
        }
        if let Some(entry) = inner.cloud.get_mut(&self.session) {
            entry.last_used = Some(Instant::now());
        }
    }
}

/// A catalog or filtered watch does not consume every open transcript.
/// Drop the scope marker before its receiver so a transition can only
/// temporarily overstate demand.
pub struct WatchEvents {
    _scoped: Option<Arc<()>>,
    receiver: broadcast::Receiver<Event>,
}

impl WatchEvents {
    pub async fn recv(&mut self) -> Result<Event, broadcast::error::RecvError> {
        self.receiver.recv().await
    }
}

pub struct AgentService {
    scoped_receivers: Arc<()>,
    runtime: tokio::runtime::Handle,
    config: AgentConfig,
    queue_reader: Mutex<queue::Reader>,
    activity_reader: Mutex<recency::ActivityReader>,
    pending_readers: questions::PendingReaders,
    history_warming: Mutex<HashSet<String>>,
    #[cfg(any(windows, target_os = "macos"))]
    desktop_writes: Mutex<HashMap<String, Arc<unconfirmed::WriteGuard>>>,
    /// The children that run a turn Muster continued in a thread while its
    /// desktop app is closed, by session (ADR 0005).
    #[cfg(target_os = "macos")]
    resumed_turns: Mutex<HashMap<String, Arc<cli::runtime::process::Process>>>,
    /// One End process of a desktop app's worker at a time (ADR 0008): a
    /// second End of the same worker waits for the first, then reads it
    /// again rather than signalling it twice.
    #[cfg(target_os = "macos")]
    ending: tokio::sync::Mutex<()>,
    /// Codex desktop approvals answered over IPC (ADR 0005).
    #[cfg(target_os = "macos")]
    desktop_approvals: codex_approvals::DesktopApprovals,
    open_locks: Mutex<HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
    chatgpt_catalog: Mutex<chat_catalog::LocalCatalog>,
    inner: Mutex<Inner>,
    catalog_feed: Mutex<CatalogFeed>,
    events: broadcast::Sender<Event>,
    controller_events: mpsc::Sender<(String, ControllerEvent)>,
    /// One source per provider whose profile declares cloud sessions.
    cloud: Vec<Arc<cloud::Source>>,
    /// Wakes the cloud loop after a send or a newly opened session watch.
    cloud_wake: tokio::sync::Notify,
    #[cfg(target_os = "macos")]
    discovery_wake: tokio::sync::Notify,
    /// The catalog scans' rows, and what the drivers keep between scans.
    sources: Arc<Mutex<discovery::Sources>>,
    scan_lock: tokio::sync::Mutex<()>,
    metadata_lock: tokio::sync::Mutex<()>,
    cli: Option<Arc<cli::Source>>,
    /// DeepSeek Harness's Muster plugin, when the app's home is known.
    /// The apps driven through an interface of their own, each with its link.
    links: Vec<(Provider, Arc<dyn app_link::AppLink>)>,
    /// Sessions whose suggestion may be due; `None` without a predictor.
    predict: Option<mpsc::UnboundedSender<String>>,
    archive: Arc<muster_archive::Archive>,
}

pub mod control_guard;

/// Every mutating controller call passes here, so the ledger knows whether a
/// submission could have started (see control_guard::Delivery).
fn entered(controller: Arc<dyn Controller>) -> Arc<dyn Controller> {
    control_guard::delivery_enter(controller.reports_delivery());
    controller
}

pub mod native_runtime;

#[cfg(test)]
mod polling_regressions;
