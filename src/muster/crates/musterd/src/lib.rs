//! musterd (ARCHITECTURE §3.6): the device daemon. It owns the identity, the
//! roster copy, the link (muster-net Node), the local Unix socket that the
//! desktop app and muster-cli talk to, and the "muster" service that members
//! reach over the link. Every request goes through one handler with one
//! authorization step; the platform layer never decides.

pub mod agent_bridge;
mod agent_end_process;
mod authorized_keys;
mod ax_agent;
mod ax_backend;
mod ax_gateway;
#[cfg(target_os = "macos")]
mod ax_recovery;
mod blackout;
pub mod browser;
pub mod build_info;
pub mod cloud_http;
#[cfg(any(target_os = "macos", windows))]
pub mod codex_login;
mod composer_suggestion;
#[cfg(target_os = "macos")]
pub mod ghostty;
pub mod handler;
mod handoff;
pub mod l4forwarder;
mod llm;
pub mod locked_use;
pub mod log_upload;
pub mod multica;
#[cfg(target_os = "macos")]
mod navigation_restore;
pub mod network;
#[cfg(target_os = "macos")]
mod orca_pane;
mod presence;
mod price_refresh;
mod report;
mod retired;
mod send_report;
mod service_access;
pub mod voice;
pub mod web;

pub(crate) mod desk;
/// The `desk.v1` service's test surface (ADR 0017): the fake input
/// adapter and a handle that drives this Mac's side of the desk.
#[doc(hidden)]
pub mod desk_testing {
    pub use crate::desk::capture::CaptureView;
    pub use crate::desk::clip::{CLIP_ABORTED_CODE, CLIP_REFUSED_CODE, ClipView};
    pub use crate::desk::diagnostics::{Crossing, Diagnostics, Direction};
    pub use crate::desk::fake::{FakeAdapter, FakeDisplay, FakeHardware, FakePasteboard, Injected};
    pub use crate::desk::flowbar::{
        BUNDLE_ID as FLOWBAR_BUNDLE_ID, INPUT_HELPER as FLOWBAR_INPUT_HELPER, ProcessLister,
        RunningProcess, STOPPED_REASON as FLOWBAR_STOPPED_REASON,
    };
    pub use crate::desk::held::FILE as HELD_FILE;
    pub use crate::desk::service::{
        CLOSE_CODE, CaptureSnapshot, DeskHandle, DeskSnapshot, Diverted, PROTOCOL_CODE, PeerView,
        SourceView, UNBOUND_CODE, UNKNOWN_ROLE_CODE,
    };
}
mod desktop_session;
#[cfg(windows)]
pub use desktop_session::console_worker::run_console_worker;
mod diagnostics;
mod directories;
mod idle_compact;
mod inspection;
mod key_route;
mod orca_start;
#[cfg(target_os = "macos")]
mod standing_unlock;
// This Mac's interfaces for the desk lanes (ADR 0017).
#[cfg(target_os = "macos")]
mod lanes;
// Display brightness through the monitors helper (ADR 0017). It runs on
// macOS only. Every other target compiles its OS-free actor, phones
// included, and never starts it; ADR 0017 records why the phone builds do
// not cfg it out yet (desk-and-displays §2.3).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod monitors;
#[cfg(target_os = "macos")]
mod plugin_install;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Instant;

use muster_agent::display_text::Text;
use muster_agent::{AgentConfig, AgentService};
use muster_core::roster::{DeviceKind, Entry};
use muster_core::{DeviceId, Invite, SharedSigner};
use muster_net::magicsock::MagicOptions;
use muster_net::node::{Node, NodeConfig, RelayConfig, ServiceHandler};
use muster_net::pair::{Candidate, Verdict};
use muster_net::stream::Hello;
use muster_net::vnet::{Vnet, VnetConfig, VnetPlan};
use muster_net::{Build, SharedPolicy, SharedRoster};
use muster_rpc::Principal;
use muster_store::Store;
use muster_terminal::{Terminal, TerminalKind};
mod native_terminals;
#[cfg(windows)]
pub mod windows_terminal;
use quinn::{RecvStream, SendStream};
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;

pub use handler::MusterHandler;
pub use muster_platform::{DefaultPlatform, Platform};

pub const SERVICE: &str = "muster";
pub const SERVICE_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no network: create one or join by invite")]
    NoNetwork,
    #[error("invalid: {0}")]
    Invalid(Text),
    #[error("unauthorized: {0}")]
    Unauthorized(Text),
    #[error("not found: {0}")]
    NotFound(Text),
    #[error("unavailable: {0}")]
    Unavailable(Text),
    #[error("outcome unknown: {0}")]
    UnknownOutcome(Text),
    #[error("timeout: {0}")]
    Timeout(Text),
    #[error("conflict: {0}")]
    Conflict(Text),
    /// Not sent: an earlier write to the session has no provider receipt;
    /// `operation` names it for a release.
    #[error("conflict: {message}")]
    Unconfirmed { operation: String, message: Text },
    /// A desktop app is held by another operation; nothing was done.
    #[error("busy: {0}")]
    Busy(Text),
    #[error(transparent)]
    Net(#[from] muster_net::Error),
    #[error(transparent)]
    Core(#[from] muster_core::Error),
    #[error(transparent)]
    Store(#[from] muster_store::Error),
}

impl Error {
    /// The message as catalog text, without the kind prefix (the client
    /// has `code`), when the daemon named it (archived ADR 0412 slice 3b).
    pub fn named(&self) -> Option<muster_proto::v1::DisplayText> {
        match self {
            Error::Invalid(m)
            | Error::Unauthorized(m)
            | Error::NotFound(m)
            | Error::Unavailable(m)
            | Error::UnknownOutcome(m)
            | Error::Timeout(m)
            | Error::Conflict(m)
            | Error::Busy(m)
            | Error::Unconfirmed { message: m, .. } => m.display_text(),
            Error::NoNetwork | Error::Net(_) | Error::Core(_) | Error::Store(_) => None,
        }
    }

    /// The English as logs and released clients see it, with the named
    /// form for clients that render it.
    pub fn text(&self) -> Text {
        Text {
            english: self.to_string(),
            named: self.named().map(Box::new),
        }
    }
}

/// The source commit this daemon was built from, findable with `strings`
/// in an installed binary (see deploy/desktop/verify-release.sh).
pub const BUILD_STAMP: &str = concat!("MUSTER-BUILD-COMMIT:", env!("MUSTER_BUILD_COMMIT"));

#[derive(Clone)]
pub struct DaemonConfig {
    /// State directory: the store and the socket live here.
    pub dir: PathBuf,
    /// Resume the installed Windows identity without provisioning any state.
    #[cfg(windows)]
    pub resume_existing_device: Option<DeviceId>,
    pub socket: Option<PathBuf>,
    pub bind: SocketAddr,
    /// "host:port" (UDP) or "ws(s)://…"; remembered in the store once given.
    pub relay: Option<String>,
    /// Empty keeps the stored name (or the hostname on first start).
    pub name: String,
    pub kind: DeviceKind,
    /// The only kind this machine may be (ADR 0003): a release musterd on
    /// Linux is always a controlled-only `server`, whatever `kind`, the
    /// store or a join request says.
    pub fixed_kind: Option<DeviceKind>,
    pub allow_loopback: bool,
    pub agent: Option<AgentConfig>,
    /// Whether the agent service also lists the providers' cloud sessions
    /// (`muster_agent::cloud`) with the credentials their CLIs keep here.
    pub cloud: bool,
    pub terminal: Option<TerminalKind>,
    pub additional_terminals: Vec<TerminalKind>,
    pub vnet: bool,
    /// Serve the Unix socket (off when the app core embeds the daemon).
    pub listen: bool,
    /// This device's presence key (raw P-256 point), recorded in its roster
    /// entry so targets can verify presence proofs.
    pub presence_key: Option<muster_core::PublicKey>,
    /// Legacy managed key export to retire before serving requests.
    pub authorized_keys: Option<PathBuf>,
    /// How the identity is obtained; `None` uses muster-platform's choice for
    /// this machine (Secure Enclave on macOS, a stored software key elsewhere).
    pub signer: Option<SignerFactory>,
    /// The release version this device reports (settings, heartbeat). Empty
    /// = the installed package's, else the crate's; an app embedding the
    /// daemon passes its own.
    pub version: String,
    /// Where the hourly log upload goes (ADR 0022); `None` uploads nothing.
    /// Only the daemon binary sets it: tests and embedded daemons never upload.
    pub log_upload: Option<String>,
    /// Whether to check the published price catalog once a day (ADR 0013).
    /// Only the daemon binary sets it, like `log_upload`.
    pub price_refresh: bool,
    /// Where problem reports go (ADR 0022); `None` turns them off. Only the
    /// daemon binary sets it.
    pub report_url: Option<String>,
    /// Share keyboard and mouse with the macOS input adapter (ADR 0017): a
    /// macOS desktop that listens runs the `desk.v1` service with it and
    /// advertises `desk.v1`. Only the daemon binary sets it; tests and
    /// embedded daemons never start the input adapter.
    pub desk: bool,
}

pub type SignerFactory = Arc<dyn Fn(&Store) -> anyhow::Result<SharedSigner> + Send + Sync>;

impl std::fmt::Debug for DaemonConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DaemonConfig")
            .field("dir", &self.dir)
            .field("bind", &self.bind)
            .field("relay", &self.relay)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("vnet", &self.vnet)
            .field("listen", &self.listen)
            .field("cloud", &self.cloud)
            .field("version", &self.version)
            .field("log_upload", &self.log_upload)
            .field("price_refresh", &self.price_refresh)
            .field("report_url", &self.report_url)
            .field("desk", &self.desk)
            .finish()
    }
}

impl DaemonConfig {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            #[cfg(windows)]
            resume_existing_device: None,
            socket: None,
            bind: "0.0.0.0:0".parse().unwrap(),
            relay: None,
            name: String::new(),
            kind: DeviceKind::Desktop,
            fixed_kind: None,
            allow_loopback: false,
            agent: Some(AgentConfig::default()),
            cloud: true,
            terminal: None,
            additional_terminals: Vec::new(),
            vnet: false,
            listen: true,
            presence_key: None,
            signer: None,
            authorized_keys: None,
            version: String::new(),
            log_upload: None,
            price_refresh: false,
            report_url: None,
            desk: false,
        }
    }

    pub fn socket_path(&self) -> PathBuf {
        self.socket
            .clone()
            .unwrap_or_else(|| self.dir.join("musterd.sock"))
    }
}

/// A joiner waiting for this admin's answer.
pub struct PendingJoin {
    pub candidate: Candidate,
    pub since: Instant,
    reply: Option<oneshot::Sender<Verdict>>,
}

#[cfg(all(test, target_os = "macos"))]
type PendingVnetOpen = JoinHandle<
    Result<
        (
            String,
            muster_platform::macos::nethelper::NetHelper,
            std::os::fd::OwnedFd,
        ),
        String,
    >,
>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VnetAttempt {
    Pending,
    Skipped,
    Up,
    OpenFailed(VnetPlan),
}

struct VnetStartup {
    task: JoinHandle<()>,
    done: tokio::sync::watch::Receiver<VnetAttempt>,
}

pub struct Daemon {
    translation_cache: llm::Cache,
    model_gateway: llm::gateway::Engine,
    cli_gateway: llm::managed::Host,
    desktop_slot: Arc<tokio::sync::Semaphore>,
    #[cfg(target_os = "macos")]
    desktop_idle: desktop_session::host::IdleHost,
    desktop_permissions: desktop_session::permissions::Permissions,
    /// Keyboard-and-mouse sharing: the desk lease generation (ADR 0017).
    desk: desk::Desk,
    #[cfg(any(windows, target_os = "macos"))]
    desktop_occupancy: Arc<desktop_session::occupancy::Occupancy>,
    #[cfg(any(target_vendor = "apple", target_env = "ohos", target_os = "linux"))]
    desktop_pointer: desktop_session::native::PointerSlot,
    #[cfg(any(
        windows,
        target_os = "linux",
        target_env = "ohos",
        target_vendor = "apple"
    ))]
    desktop_confirmation: desktop_session::confirmation::Confirmation,
    blackout: Option<blackout::Blackout>,
    /// This Mac's display brightness (ADR 0017): a Desktop that listens.
    monitors: Option<monitors::Monitors>,
    /// Holds the monitors helper stopped while the privacy cover is up. The
    /// async lock also takes cover requests one at a time.
    privacy_monitors: tokio::sync::Mutex<Option<monitors::CoverHold>>,
    /// Sleep, wake, lock and session signals on their own run-loop thread
    /// (ADR 0017), logged and fed to the monitors actor.
    #[cfg(target_os = "macos")]
    session_signals: Option<muster_platform::macos::session_signals::SessionSignals>,
    multica: multica::Manager,
    /// Display-only root-helper installation observation: 0 unavailable, 1 checking, 2 verified, 3 pending.
    plugin_setup: std::sync::atomic::AtomicU8,
    pub(crate) locked_use: Arc<locked_use::Owner>,
    /// One task's bounded scheduler grant (ADR 0004).
    pub(crate) scheduler: scheduler::Scheduler,
    /// Named local services' standing dispatch grants (ADR 0004).
    pub(crate) dispatch: dispatch::Dispatch,
    config: DaemonConfig,
    #[cfg(windows)]
    _identity_owner: Option<std::fs::File>,
    store: Arc<Store>,
    signer: SharedSigner,
    roster: SharedRoster,
    policy: SharedPolicy,
    node: Arc<Node>,
    network_config: tokio::sync::Mutex<()>,
    vnet_start: tokio::sync::Mutex<()>,
    vnet_startup: Mutex<Option<VnetStartup>>,
    #[cfg(all(test, windows))]
    injected_vnet_failure:
        Mutex<Option<tokio::sync::mpsc::UnboundedSender<oneshot::Sender<muster_net::Error>>>>,
    #[cfg(all(test, target_os = "macos"))]
    injected_vnet_open: Mutex<Option<PendingVnetOpen>>,
    closing: std::sync::atomic::AtomicBool,
    relay_text: RwLock<Option<String>>,
    name: RwLock<String>,
    kind: RwLock<DeviceKind>,
    pending: Mutex<HashMap<DeviceId, PendingJoin>>,
    invite: Mutex<Option<Invite>>,
    agent: Option<Arc<AgentService>>,
    terminal: Option<Arc<Terminal>>,
    additional_terminals: Vec<Arc<Terminal>>,
    #[cfg(any(unix, windows))]
    tmux: Arc<Terminal>,
    platform: Arc<dyn Platform>,
    vnet: Mutex<Option<Arc<Vnet>>>,
    /// The web window the policy asks for, if any (ADR 0024). Members' streams
    /// hold a reference while they are served; the last one to go closes its
    /// socket, so moving the window is: take it, then open the new one.
    pub(crate) web: tokio::sync::Mutex<Option<Arc<muster_web::Window>>>,
    #[cfg(target_os = "macos")]
    vnet_helper: Mutex<Option<muster_platform::macos::nethelper::NetHelper>>,
    /// Fires whenever roster, peers-of-interest or pending joins change.
    changed: broadcast::Sender<()>,
    started: Instant,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    /// The privacy cover (the app draws it; the daemon is the record).
    covered: std::sync::atomic::AtomicBool,
    /// One lock per desktop app, shared by every daemon of this user, so
    /// agent and chat operations never drive one app at the same time.
    /// `None` on a platform that drives no desktop apps.
    pub(crate) desktop_locks: Option<muster_agent::desktop_lock::DesktopLocks>,
    /// FIFO per provider on this host; different providers are independent.
    #[cfg(target_os = "macos")]
    navigation_returns: navigation_restore::Returns,
    pub(crate) desktop_tasks: desktop_tasks::DesktopTasks,
    pub(crate) handoffs: handoff::Transfers,
    pub(crate) agent_operations: crate::agent_bridge::ProviderQueues,
    /// The AX agent's captures, operation outcomes and gateway (ADR 0024).
    pub(crate) ax_agent: Arc<ax_agent::State>,
}

impl Daemon {
    pub async fn start(config: DaemonConfig) -> anyhow::Result<Arc<Self>> {
        Self::start_with(config, muster_platform::platform(), None).await
    }

    /// `signer` overrides the stored software identity (hardware keys on
    /// the desktops come in through here).
    pub async fn start_with(
        config: DaemonConfig,
        platform: Arc<dyn Platform>,
        signer: Option<SharedSigner>,
    ) -> anyhow::Result<Arc<Self>> {
        let mut config = config;
        if let Some(path) = &config.authorized_keys {
            authorized_keys::retire_export(path)?;
        }
        if config.version.trim().is_empty() {
            config.version = build_info::installed_version();
        }
        #[cfg(not(windows))]
        std::fs::create_dir_all(&config.dir)?;
        let database = config.dir.join("musterd.db");
        #[cfg(windows)]
        let (_identity_owner, database) = {
            use std::os::windows::fs::OpenOptionsExt;
            // All processes using the per-user TPM key share the same ownership
            // lock, including an existing standalone network-only installation.
            let resume = config.resume_existing_device.is_some();
            if resume {
                muster_platform::require_ordinary_user()?;
            }
            anyhow::ensure!(
                !resume || (signer.is_none() && config.signer.is_none()),
                "resuming requires the existing Windows TPM signer"
            );
            if !resume {
                std::fs::create_dir_all(&config.dir)?;
            }
            let root = std::path::PathBuf::from(
                std::env::var_os("LOCALAPPDATA")
                    .ok_or_else(|| anyhow::anyhow!("LOCALAPPDATA missing"))?,
            )
            .join("Muster");
            anyhow::ensure!(
                muster_platform::signer::SHARED_DEVICE_KEY || resume || config.dir != root,
                "a test build must not open the installed account profile"
            );
            if signer.is_none()
                && config.signer.is_none()
                && (resume || muster_platform::signer::SHARED_DEVICE_KEY)
            {
                let vnet = root.join("Vnet");
                if resume {
                    anyhow::ensure!(
                        config.dir == root && root.is_absolute(),
                        "resuming requires the installed account profile"
                    );
                } else {
                    std::fs::create_dir_all(&vnet)?;
                }
                let lock = std::fs::OpenOptions::new()
                    .create(!resume)
                    .write(true)
                    .truncate(false)
                    .share_mode(0)
                    .open(vnet.join("owner.lock"))
                    .map_err(|e| {
                        anyhow::anyhow!(
                            "cannot acquire Windows device identity ownership lock: {e}"
                        )
                    })?;
                let db = if config.dir == root {
                    vnet.join("node.sqlite3")
                } else {
                    database
                };
                (Some(lock), db)
            } else {
                (None, database)
            }
        };
        #[cfg(windows)]
        let existing = config
            .resume_existing_device
            .map(muster_platform::signer::existing_device_signer)
            .transpose()?;
        #[cfg(windows)]
        let store = Arc::new(match config.resume_existing_device {
            Some(id) => Store::open_enrolled(&database, id)?,
            None => Store::open(&database)?,
        });
        #[cfg(windows)]
        let signer = existing.or(signer);
        #[cfg(not(windows))]
        let store = Arc::new(Store::open(&database)?);
        let signer = match (signer, &config.signer) {
            (Some(signer), _) => signer,
            (None, Some(factory)) => factory(&store)?,
            (None, None) => muster_platform::signer::device_signer(&store)?,
        };
        let name = if config.name.is_empty() {
            match store.meta_string("device.name")? {
                Some(name) => name,
                None => hostname(),
            }
        } else {
            store.set_meta("device.name", config.name.as_bytes())?;
            config.name.clone()
        };
        let kind = match (config.fixed_kind, store.meta_string("device.kind")?) {
            (Some(fixed), stored) => {
                if stored.as_deref() != Some(kind_str(fixed)) {
                    store.set_meta("device.kind", kind_str(fixed).as_bytes())?;
                }
                fixed
            }
            (None, Some(kind)) if config.name.is_empty() => {
                parse_kind(&kind).unwrap_or(config.kind)
            }
            (None, _) => {
                store.set_meta("device.kind", kind_str(config.kind).as_bytes())?;
                config.kind
            }
        };
        let relay_text = match &config.relay {
            Some(relay) => {
                store.set_meta("relay", relay.as_bytes())?;
                Some(relay.clone())
            }
            None => {
                let relay = store.meta_string("relay")?;
                #[cfg(windows)]
                let relay = relay.or(store.meta_string("vnet.relay")?);
                relay
            }
        };
        let relay = parse_relay(relay_text.as_deref()).await;
        let roster: SharedRoster = Arc::new(RwLock::new(store.load_roster()?));
        #[cfg(windows)]
        if store.meta("policy")?.is_none() {
            store.set_policy(&muster_core::LocalPolicy {
                open_ports: Vec::new(),
                offer_agent: false,
                offer_terminal: false,
                ..Default::default()
            })?;
        }
        let mut stored_policy = store.policy()?;
        desk::note_stored_policy(&store, &stored_policy)?;
        desktop_session::permissions::migrate(
            &store,
            roster.read().unwrap().state(),
            signer.public_key().device_id(),
            &mut stored_policy,
        )?;
        let policy: SharedPolicy = Arc::new(RwLock::new(stored_policy));
        let node = Node::start(
            node_config(&config, relay, stored_push_token(&store)),
            signer.clone(),
            roster.clone(),
            policy.clone(),
        )
        .await?;
        let (changed, _) = broadcast::channel(64);
        // Claude Desktop's own suggestion is read before the fork (ADR 0007);
        // the reader needs the daemon, which exists only after the service.
        let mut desktop_first = None;
        let agent = config.agent.clone().map(|mut agent| {
            if let Some(fallback) = agent.predictor.take() {
                let first = Arc::new(composer_suggestion::DesktopFirst::new(fallback));
                agent.predictor =
                    Some(first.clone() as Arc<dyn muster_agent::prediction::Predictor>);
                desktop_first = Some(first);
            }
            agent.side_chat_db = Some(config.dir.join("side-chats.sqlite"));
            agent.history_cache = Some(config.dir.join("history-index"));
            agent.attachment_root = Some(config.dir.join("attachments"));
            agent.muster_archive = Some(config.dir.join("session-archive.json"));
            // Where a look at a desktop app that ended without an answer
            // keeps its shape, content-free and bounded (archived ADR 0343 D9).
            #[cfg(target_os = "macos")]
            muster_agent::ax_engine::ring::open(&config.dir.join("ax-ring"));
            if config.cloud && agent.cloud_http.is_none() {
                match cloud_http::Client::connect() {
                    Ok(http) => agent.cloud_http = Some(http),
                    Err(error) => log::warn!("cloud sessions off: no HTTPS client: {error}"),
                }
            }
            if agent.cli_runtime.is_none() {
                match muster_agent::cli::runtime::NativeRuntime::open(&config.dir.join("orca")) {
                    Ok(runtime) => agent.cli_runtime = Some(runtime),
                    Err(_) => log::warn!("Rust CLI session store unavailable"),
                }
            }

            AgentService::start(agent)
        });
        let terminal = config.terminal.clone().map(Terminal::new);
        let additional_terminals = config
            .additional_terminals
            .iter()
            .cloned()
            .map(Terminal::new)
            .collect();
        #[cfg(any(unix, windows))]
        let tmux = Arc::new(Terminal::Tmux(muster_terminal::tmux::TmuxService::new(
            config.dir.join("tmux.sock"),
        )));
        let locked_use = Arc::new(locked_use::Owner::new(platform.locked_use(&config.dir)));
        let desktop_locks = platform.accessibility().is_some().then(|| {
            muster_agent::desktop_lock::DesktopLocks::new(
                muster_paths::desktop_lock_dir()
                    .unwrap_or_else(|| config.dir.join("desktop-locks")),
            )
        });
        let scheduler = scheduler::Scheduler::load(&store);
        let dispatch = dispatch::Dispatch::load(&store);
        #[cfg(target_os = "macos")]
        let monitors = (config.listen && kind == DeviceKind::Desktop)
            .then(|| monitors::Monitors::start(store.clone()));
        #[cfg(not(target_os = "macos"))]
        let monitors: Option<monitors::Monitors> = None;
        #[cfg(target_os = "macos")]
        let blackout = if config.listen && kind == DeviceKind::Desktop {
            Some(blackout::Blackout::start(&store, monitors.clone())?)
        } else {
            None
        };
        #[cfg(not(target_os = "macos"))]
        let blackout = None;
        let desk_feed = Arc::new(desk::session::Feed::default());
        #[cfg(target_os = "macos")]
        let session_signals = if config.listen && kind == DeviceKind::Desktop {
            start_session_signals(monitors.clone(), desk_feed.clone())
        } else {
            None
        };
        let daemon = Arc::new(Self {
            desktop_slot: Arc::new(tokio::sync::Semaphore::new(1)),
            #[cfg(target_os = "macos")]
            desktop_idle: Default::default(),
            desktop_permissions: Default::default(),
            desk: desk::Desk::with_feed(desk_feed),
            #[cfg(any(windows, target_os = "macos"))]
            desktop_occupancy: Default::default(),
            #[cfg(any(target_vendor = "apple", target_env = "ohos", target_os = "linux"))]
            desktop_pointer: Default::default(),
            #[cfg(any(
                windows,
                target_os = "linux",
                target_env = "ohos",
                target_vendor = "apple"
            ))]
            desktop_confirmation: Default::default(),
            blackout,
            monitors,
            privacy_monitors: tokio::sync::Mutex::new(None),
            #[cfg(target_os = "macos")]
            session_signals,
            #[cfg(windows)]
            _identity_owner,
            locked_use,
            scheduler,
            dispatch,
            translation_cache: Default::default(),
            model_gateway: Default::default(),
            cli_gateway: Default::default(),
            multica: multica::Manager::new(&config.dir),
            config,
            store,
            signer,
            roster,
            policy,
            node,
            network_config: tokio::sync::Mutex::new(()),
            vnet_start: tokio::sync::Mutex::new(()),
            vnet_startup: Mutex::new(None),
            #[cfg(all(test, windows))]
            injected_vnet_failure: Mutex::new(None),
            #[cfg(all(test, target_os = "macos"))]
            injected_vnet_open: Mutex::new(None),
            closing: std::sync::atomic::AtomicBool::new(false),
            relay_text: RwLock::new(relay_text),
            name: RwLock::new(name),
            kind: RwLock::new(kind),
            pending: Mutex::new(HashMap::new()),
            invite: Mutex::new(None),
            agent,
            terminal,
            additional_terminals,
            #[cfg(any(unix, windows))]
            tmux,
            platform,
            vnet: Mutex::new(None),
            web: tokio::sync::Mutex::new(None),
            #[cfg(target_os = "macos")]
            vnet_helper: Mutex::new(None),
            changed,
            started: Instant::now(),
            tasks: Mutex::new(Vec::new()),
            covered: std::sync::atomic::AtomicBool::new(false),
            plugin_setup: std::sync::atomic::AtomicU8::new(0),
            desktop_locks,
            #[cfg(target_os = "macos")]
            navigation_returns: Default::default(),
            desktop_tasks: Default::default(),
            handoffs: Default::default(),
            agent_operations: crate::agent_bridge::ProviderQueues::default(),
            ax_agent: Default::default(),
        });
        // The owner's key route, before any request can reach a desktop app
        // (ADR 0006).
        key_route::apply(&daemon);
        let issuer = llm::managed::Issuer(Arc::downgrade(&daemon));
        if let Some(source) = daemon.agent().and_then(|a| a.cli_source().ok()) {
            let _ = source.runtime().broker.set(Arc::new(issuer.clone()));
        }
        let _ = daemon.multica.issuer.set(issuer);
        if let Some(first) = &desktop_first {
            first.attach(Arc::new(composer_suggestion::DaemonRead(Arc::downgrade(
                &daemon,
            ))));
        }
        if daemon.config.listen && cfg!(target_os = "macos") {
            // No bridge listener exists yet, so launchers from a previous bridge
            // process cannot belong to an active turn.
            daemon.multica.startup().await;
            let weak = Arc::downgrade(&daemon);
            let task = tokio::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    let Some(d) = weak.upgrade() else { break };
                    d.multica.maintain(&d.socket_path()).await;
                }
            });
            daemon.tasks.lock().unwrap().push(task);
        }
        let node = daemon.node();
        daemon.wire_node(&node);
        if daemon.config.listen {
            daemon.listen().await?;
            #[cfg(unix)]
            daemon
                .locked_use
                .listen(daemon.config.dir.join("locked-use.sock"))
                .await?;
        }
        #[cfg(target_os = "macos")]
        if daemon.config.listen {
            if let (Ok(executable), Some(home)) =
                (std::env::current_exe(), std::env::var_os("HOME"))
            {
                if plugin_install::eligible(
                    &executable,
                    &daemon.config.dir,
                    std::path::Path::new(&home),
                    std::env::var_os("MUSTER_DIR").is_some(),
                ) {
                    tokio::task::spawn_blocking(|| {
                        if let Err(error) = codex_login::migrate() {
                            log::warn!("Codex login migration skipped: {error}");
                        }
                    });
                    daemon
                        .plugin_setup
                        .store(1, std::sync::atomic::Ordering::Relaxed);
                    let task = tokio::spawn(plugin_install::run(Arc::downgrade(&daemon)));
                    daemon.tasks.lock().unwrap().push(task);
                }
            }
        }
        if daemon.config.vnet {
            daemon.maybe_start_vnet().await;
        }
        // The bundled addon runs only where its configuration is (ADR 0024).
        if daemon.kind() != DeviceKind::Phone
            && let Some(supervisor) = l4forwarder::Supervisor::for_daemon(&daemon.config.dir)
        {
            let task = tokio::spawn(supervisor.run());
            daemon.tasks.lock().unwrap().push(task);
        }
        if daemon.config.listen
            && let Some(url) = daemon.config.log_upload.clone()
            && let Some(task) = log_upload::spawn(&daemon, url)
        {
            daemon.tasks.lock().unwrap().push(task);
        }
        if daemon.config.price_refresh
            && let Some(task) = price_refresh::spawn(&daemon)
        {
            daemon.tasks.lock().unwrap().push(task);
        }
        retired::forget(&daemon, daemon.config.listen);
        // A window the owner opened earlier is open again after a restart; a
        // port it can no longer bind is logged, not fatal.
        if let Err(error) = daemon.sync_web_window().await {
            log::warn!("web window: {error}");
        }
        #[cfg(target_os = "macos")]
        daemon.start_desk_adapter().await;
        // Only a platform that drives desktop apps discovers their sessions.
        #[cfg(target_os = "macos")]
        if let Some(agent) = &daemon.agent
            && daemon.platform.accessibility().is_some()
        {
            let bridge = tokio::spawn(agent_bridge::native_apps(
                Arc::downgrade(&daemon),
                agent.clone(),
                daemon.agent_operations.clone(),
            ));
            daemon.tasks.lock().unwrap().push(bridge);
            orca_start::apply(&daemon);
            let plugin = tokio::spawn(agent_bridge::app_links(agent.clone()));
            daemon.tasks.lock().unwrap().push(plugin);
            let compact = tokio::spawn(idle_compact::run(Arc::downgrade(&daemon)));
            daemon.tasks.lock().unwrap().push(compact);
        }
        // Codex desktop approvals over the app-server IPC (ADR 0005). Only a
        // Mac answers approvals: a Windows host takes prompts and
        // question-card answers only, and a watcher there would show
        // approval cards nobody could answer.
        #[cfg(target_os = "macos")]
        if let Some(agent) = &daemon.agent
            && daemon.platform.accessibility().is_some()
        {
            agent.spawn_desktop_approvals(handler::codex_owner);
        }
        // The standing unlock needs only desktop control (ADR 0004).
        #[cfg(target_os = "macos")]
        if daemon.platform.accessibility().is_some() {
            let standing = tokio::spawn(standing_unlock::run(Arc::downgrade(&daemon)));
            daemon.tasks.lock().unwrap().push(standing);
        }
        log::info!(
            "musterd {} ({}) as {} [{}], socket {}; {BUILD_STAMP}",
            daemon.device_id().short(),
            daemon.signer.backend(),
            daemon.name(),
            kind_str(daemon.kind()),
            daemon.config.socket_path().display()
        );
        Ok(daemon)
    }

    fn wire_node(self: &Arc<Self>, node: &Arc<Node>) {
        node.set_handler(Arc::new(RemoteService {
            daemon: Arc::downgrade(self),
        }));
        let weak = Arc::downgrade(self);
        node.pairing()
            .set_approver(Arc::new(move |candidate: Candidate| {
                let (tx, rx) = oneshot::channel();
                if let Some(daemon) = weak.upgrade() {
                    let id = candidate.record.device_id;
                    daemon.pending.lock().unwrap().insert(
                        id,
                        PendingJoin {
                            candidate,
                            since: Instant::now(),
                            reply: Some(tx),
                        },
                    );
                    let _ = daemon.changed.send(());
                    log::info!("join request from {} awaits approval", id.short());
                }
                rx
            }));
        let weak = Arc::downgrade(self);
        let mut entries = node.subscribe_entries();
        let persist = tokio::spawn(async move {
            loop {
                match entries.recv().await {
                    Ok(entry) => {
                        let Some(daemon) = weak.upgrade() else { return };
                        daemon.persist(&[entry]);
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // Missed some: write the whole roster (idempotent).
                        let Some(daemon) = weak.upgrade() else { return };
                        let all: Vec<Entry> =
                            daemon.roster.read().unwrap().entries().cloned().collect();
                        daemon.persist(&all);
                    }
                    Err(_) => return,
                }
            }
        });
        self.tasks.lock().unwrap().push(persist);
    }

    pub(crate) fn persist(&self, entries: &[Entry]) {
        if let Err(error) = self.store.append_entries(entries) {
            log::error!("persist roster: {error}");
        }
        let _ = self.changed.send(());
        self.stop_stale_vnet();
    }

    async fn listen(self: &Arc<Self>) -> anyhow::Result<()> {
        let path = self.config.socket_path();
        #[cfg(unix)]
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        let listener = muster_local::Listener::bind(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        let handler: Arc<dyn muster_rpc::Handler> =
            Arc::new(MusterHandler::new(Arc::downgrade(self)));
        let accept = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        // File permissions are the first gate. Even a caller able to
                        // bypass them must use the daemon account for local authority.
                        #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
                        {
                            // SAFETY: geteuid takes no arguments.
                            let owner = unsafe { libc::geteuid() };
                            if !stream.peer_cred().is_ok_and(|cred| cred.uid() == owner) {
                                continue;
                            }
                        }
                        tokio::spawn(muster_rpc::serve(stream, Principal::Local, handler.clone()));
                    }
                    Err(error) => {
                        log::warn!("socket accept: {error}");
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                }
            }
        });
        self.tasks.lock().unwrap().push(accept);
        Ok(())
    }

    /// Replaces the transport on `relay` (a joiner learns it from the invite).
    /// Node, Vnet, service subscriptions, roster, policy and identity stay.
    pub async fn restart_node(self: &Arc<Self>, relay_text: &str) -> Result<(), Error> {
        let relay = parse_relay(Some(relay_text)).await;
        let _serial = self.network_config.lock().await;
        // Stable Node owns Vnet's one datagram receiver and the service handler.
        // Only its transport generation changes; no TUN/helper or tasks are duplicated.
        self.node().reconfigure_relay(relay).await?;
        *self.relay_text.write().unwrap() = Some(relay_text.to_string());
        self.store.set_meta("relay", relay_text.as_bytes())?;
        log::info!("relay configuration applied; existing Vnet/TUN binding retained");
        Ok(())
    }

    /// Remembers the platform's push token (kind 1 APNs, 2 FCM, 3 HarmonyOS)
    /// and hands it to the relay, so a member's traffic can wake this device
    /// while the app is in the background. An empty token clears it.
    pub fn set_push_token(&self, kind: u8, token: &[u8]) -> Result<(), Error> {
        if token.len() > 512 {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::PUSH_TOKEN_TOO_LONG
            )));
        }
        let mut stored = Vec::with_capacity(token.len() + 1);
        stored.push(kind);
        stored.extend_from_slice(token);
        self.store
            .set_meta(PUSH_TOKEN_KEY, if token.is_empty() { &[] } else { &stored })?;
        self.node().set_push_token(if token.is_empty() {
            None
        } else {
            Some((kind, token.to_vec()))
        });
        Ok(())
    }

    /// The platform reports a network change (interfaces, addresses,
    /// coming back from the background): re-register with the relay and
    /// re-probe every path.
    pub fn network_changed(&self) {
        self.node().network_changed();
    }

    /// The user asked to refresh: offline members get one more round of
    /// bounded attempts (muster_net::presence).
    pub fn refresh_presence(&self) {
        self.node().refresh_presence();
    }

    /// A phone's app went to the background or came back: failed dials
    /// while suspended say nothing about anyone.
    pub fn suspend(&self) {
        self.node().suspend();
    }

    pub fn resume(&self) {
        self.node().resume();
    }

    /// Brings up the TUN when this device holds a vip (needs the OS side:
    /// root on Linux, the NetHelper's fd on macOS).
    pub async fn maybe_start_vnet(self: &Arc<Self>) {
        let _ = self.observe_vnet_start(false).await;
    }

    fn vnet_plan(&self) -> Option<VnetPlan> {
        let roster = self.roster.read().unwrap();
        let state = roster.state();
        Some((
            state.active(&self.device_id())?.record.vip?,
            state.vnet_cidr?,
        ))
    }

    fn failed_vnet_plan(&self, startup: Option<&VnetStartup>) -> Option<VnetPlan> {
        if !cfg!(windows)
            || !self.config.vnet
            || self.closing.load(std::sync::atomic::Ordering::Relaxed)
        {
            return None;
        }
        let VnetAttempt::OpenFailed(plan) = *startup?.done.borrow() else {
            return None;
        };
        self.vnet_plan().filter(|current| *current == plan)
    }

    fn can_retry_vnet(&self) -> bool {
        self.failed_vnet_plan(self.vnet_startup.lock().unwrap().as_ref())
            .is_some()
    }

    async fn observe_vnet_start(self: &Arc<Self>, retry: bool) -> Result<(), Error> {
        let mut done = {
            let mut startup = self.vnet_startup.lock().unwrap();
            if self.closing.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::NODE_SHUTTING_DOWN
                )));
            }
            let expected = if retry {
                Some(self.failed_vnet_plan(startup.as_ref()).ok_or_else(|| {
                    Error::Unavailable(muster_agent::display!(
                        daemon_errors::NO_FAILED_VIRTUAL_ADAPTER_STARTUP_CURRENT
                    ))
                })?)
            } else {
                None
            };
            if startup.as_ref().is_none_or(|job| {
                *job.done.borrow() != VnetAttempt::Pending || job.task.is_finished()
            }) {
                let (completed, done) = tokio::sync::watch::channel(VnetAttempt::Pending);
                let daemon = self.clone();
                let task = tokio::spawn(async move {
                    let result = daemon.start_vnet(expected).await;
                    completed.send_replace(result);
                    let _ = daemon.changed.send(());
                });
                *startup = Some(VnetStartup { task, done });
                let _ = self.changed.send(());
            }
            startup.as_ref().unwrap().done.clone()
        };
        match tokio::time::timeout(
            std::time::Duration::from_secs(3),
            done.wait_for(|state| *state != VnetAttempt::Pending),
        )
        .await
        {
            Ok(Ok(outcome)) if retry && matches!(*outcome, VnetAttempt::OpenFailed(_)) => {
                Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::VIRTUAL_ADAPTER_NOT_STARTED
                )))
            }
            Ok(Ok(outcome)) if retry && *outcome == VnetAttempt::Skipped => {
                Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::LOCAL_VNET_COULD_NOT_START_REQUESTED
                )))
            }
            Ok(Err(_)) => Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::VIRTUAL_ADAPTER_STARTUP_STOPPED
            ))),
            Err(_) => {
                log::warn!(
                    "vnet helper open pending after 3s; single background task will complete startup"
                );
                Ok(())
            }
            Ok(Ok(_)) => Ok(()),
        }
    }

    async fn start_vnet(&self, expected: Option<VnetPlan>) -> VnetAttempt {
        let _start = self.vnet_start.lock().await;
        if self.closing.load(std::sync::atomic::Ordering::Relaxed)
            || self.vnet.lock().unwrap().is_some()
        {
            return VnetAttempt::Skipped;
        }
        let Some(plan) = self.vnet_plan() else {
            return VnetAttempt::Skipped;
        };
        if expected.is_some_and(|old| old != plan) {
            return VnetAttempt::Skipped;
        }
        #[allow(unused_mut)]
        let mut config = VnetConfig::default();
        #[cfg(windows)]
        {
            config.name = Some("MusterVnet".into());
            config.use_helper = true;
            config.require_service = self.config.resume_existing_device.is_some();
        }
        #[cfg(target_os = "macos")]
        let (helper, helper_address) = {
            use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};
            let address = plan.0.to_string();
            let mtu = config.mtu;
            // The worker owns this one open beyond the caller's observation
            // deadline. Detached blocking results own their fd even on shutdown.
            let open = || {
                tokio::task::spawn_blocking(move || {
                    let mut helper = muster_platform::macos::nethelper::NetHelper::connect()?;
                    let fd = helper.open(&address, i64::from(mtu))?;
                    // SAFETY: open() transfers the duplicated descriptor to us.
                    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
                    Ok::<_, String>((address, helper, fd))
                })
            };
            #[cfg(test)]
            let opened = self
                .injected_vnet_open
                .lock()
                .unwrap()
                .take()
                .unwrap_or_else(open);
            #[cfg(not(test))]
            let opened = open();
            let since = Instant::now();
            match opened.await {
                Ok(Ok((address, helper, fd))) => {
                    log::info!(
                        "vnet helper open completed after {:?} for {address}",
                        since.elapsed()
                    );
                    if self.closing.load(std::sync::atomic::Ordering::Relaxed) {
                        return VnetAttempt::Skipped;
                    }
                    config.existing_fd = Some(fd.into_raw_fd());
                    (helper, address)
                }
                result => {
                    log::warn!(
                        "vnet helper open failed after {:?}: {}",
                        since.elapsed(),
                        match result {
                            Ok(Err(error)) => error,
                            Err(error) => error.to_string(),
                            _ => unreachable!(),
                        }
                    );
                    return VnetAttempt::Skipped;
                }
            }
        };
        #[cfg(all(test, windows))]
        let result = {
            let injected = self.injected_vnet_failure.lock().unwrap().clone();
            match injected {
                Some(opens) => {
                    let (complete, failure) = oneshot::channel();
                    opens.send(complete).unwrap();
                    Err(failure.await.expect("fixture supplies an open failure"))
                }
                None => Vnet::start_for_plan(self.node(), config, Some(plan)).await,
            }
        };
        #[cfg(not(all(test, windows)))]
        let result = Vnet::start_for_plan(self.node(), config, Some(plan)).await;
        match result {
            Ok(vnet) => {
                let roster = self.roster.read().unwrap();
                let mut current = self.vnet.lock().unwrap();
                #[cfg(target_os = "macos")]
                let helper_matches = helper_address == vnet.address().to_string();
                #[cfg(not(target_os = "macos"))]
                let helper_matches = true;
                if self.closing.load(std::sync::atomic::Ordering::Relaxed)
                    || !helper_matches
                    || roster
                        .state()
                        .active(&self.device_id())
                        .and_then(|m| m.record.vip)
                        != Some(vnet.address())
                    || roster.state().vnet_cidr != Some(vnet.cidr())
                {
                    vnet.shutdown();
                    return VnetAttempt::Skipped;
                }
                #[cfg(target_os = "macos")]
                {
                    *self.vnet_helper.lock().unwrap() = Some(helper);
                }
                log::info!("vnet up at {}", vnet.address());
                *current = Some(vnet);
                return VnetAttempt::Up;
            }
            Err(error) => {
                log::warn!("vnet: {error}");
                if cfg!(windows) && matches!(error, muster_net::Error::Io(_)) {
                    return VnetAttempt::OpenFailed(plan);
                }
            }
        }
        VnetAttempt::Skipped
    }

    fn stop_vnet(&self) {
        let mut current = self.vnet.lock().unwrap();
        if let Some(vnet) = current.take() {
            vnet.shutdown();
        }
        #[cfg(target_os = "macos")]
        {
            self.vnet_helper.lock().unwrap().take();
        }
    }

    /// Do not keep serving a stale address after signed renumbering/removal.
    /// The maintenance operation explicitly requires a daemon restart.
    fn stop_stale_vnet(&self) {
        let stale = {
            let roster = self.roster.read().unwrap();
            let state = roster.state();
            self.vnet.lock().unwrap().as_ref().is_some_and(|vnet| {
                state.active(&self.device_id()).and_then(|m| m.record.vip) != Some(vnet.address())
                    || state.vnet_cidr != Some(vnet.cidr())
            })
        };
        if stale {
            self.stop_vnet();
            log::warn!("vnet address plan changed; restart daemon to apply the new interface");
        }
    }

    /// What this device runs: its release version and source commit.
    pub fn build(&self) -> Build {
        Build {
            version: self.config.version.clone(),
            commit: build_info::COMMIT.into(),
        }
    }

    pub fn node(&self) -> Arc<Node> {
        self.node.clone()
    }
    pub fn device_id(&self) -> DeviceId {
        self.signer.public_key().device_id()
    }
    pub fn signer(&self) -> &SharedSigner {
        &self.signer
    }
    pub fn store(&self) -> &Store {
        &self.store
    }
    pub fn roster(&self) -> &SharedRoster {
        &self.roster
    }
    pub fn policy(&self) -> &SharedPolicy {
        &self.policy
    }
    pub fn name(&self) -> String {
        self.roster()
            .read()
            .unwrap()
            .state()
            .active(&self.device_id())
            .map(|member| member.record.name.clone())
            .unwrap_or_else(|| self.name.read().unwrap().clone())
    }
    pub fn kind(&self) -> DeviceKind {
        *self.kind.read().unwrap()
    }
    pub fn covered(&self) -> bool {
        self.covered.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// This Mac's display brightness, on a Desktop that listens (ADR 0017).
    pub(crate) fn monitors(&self) -> Option<&monitors::Monitors> {
        self.monitors.as_ref()
    }

    /// Raises or lowers the privacy cover, then stops the monitors helper
    /// while it is up and lets it restart after it comes down (§7.4,
    /// ADR 0017).
    ///
    /// The cover is recorded first, in arrival order, so it gates access at
    /// once. The app draws it as a window and writes no gamma table, so it
    /// need not wait for the helper to exit. Requests then take the monitors
    /// hold one at a time, each matching it to the cover as it is by then,
    /// so the last request decides both.
    pub(crate) async fn set_privacy_cover(&self, on: bool) {
        self.set_cover(on);
        let Some(monitors) = &self.monitors else {
            return;
        };
        let mut hold = self.privacy_monitors.lock().await;
        if !self.covered() {
            hold.take();
        } else if hold.is_none() {
            *hold = Some(monitors.raise(monitors::Cover::Privacy).await);
        }
    }

    pub fn set_cover(&self, on: bool) {
        self.covered.store(on, std::sync::atomic::Ordering::Relaxed);
        log::info!("privacy cover {}", if on { "up" } else { "down" });
        let _ = self.changed.send(());
    }

    pub fn relay_text(&self) -> Option<String> {
        self.relay_text.read().unwrap().clone()
    }
    pub fn agent(&self) -> Option<&Arc<AgentService>> {
        self.agent.as_ref()
    }

    /// Work a daemon restart would interrupt, if any: the automatic updater
    /// waits for it to finish instead (ADR 0021). Console writes are drained
    /// by the update lease itself. Keyboard-and-mouse sharing extends the
    /// set (ADR 0017): this Mac's input is on another Mac, or a visitor's
    /// recent input is here.
    pub(crate) fn update_deferral(&self) -> Option<String> {
        #[cfg(any(windows, target_os = "macos"))]
        if self.desktop_occupancy.occupied() {
            return Some("a remote desktop session is open".into());
        }
        if let Some(peer) = self.desk.sharing_with() {
            return Some(muster_i18n::t!(
                desk::UPDATE_DEFERRED,
                mac = desk::member_name(self, &peer)
            ));
        }
        let turns = self.agent.as_ref().map_or(0, |a| a.cli_turns_running());
        (turns > 0).then(|| format!("{turns} CLI agent turn(s) running"))
    }
    pub fn terminal(&self) -> Option<&Arc<Terminal>> {
        self.terminal.as_ref()
    }
    pub(crate) fn terminals(&self) -> impl Iterator<Item = &Arc<Terminal>> {
        self.terminal.iter().chain(self.additional_terminals.iter())
    }
    pub fn platform(&self) -> &Arc<dyn Platform> {
        &self.platform
    }
    pub fn vnet(&self) -> Option<Arc<Vnet>> {
        self.vnet.lock().unwrap().clone()
    }
    /// Starts the `desk.v1` service with the fake input adapter in the desk
    /// engine's task (ADR 0017), after a running one has stopped. Tests
    /// only; only a ready adapter advertises `desk.v1`.
    #[doc(hidden)]
    pub async fn start_desk(
        self: &Arc<Self>,
        adapter: desk_testing::FakeAdapter,
    ) -> desk_testing::DeskHandle {
        desk::start_service(self, desk::adapter::Spec::Fake(adapter), None).await
    }

    /// [`Daemon::start_desk`] with clipboard sharing over `pasteboard`, a
    /// board in memory behind a stand-in for the pasteboard helper (ADR
    /// 0017). Without one this Mac never declares CLIP. Tests only.
    #[doc(hidden)]
    pub async fn start_desk_with_pasteboard(
        self: &Arc<Self>,
        adapter: desk_testing::FakeAdapter,
        pasteboard: desk_testing::FakePasteboard,
    ) -> desk_testing::DeskHandle {
        desk::start_service(
            self,
            desk::adapter::Spec::Fake(adapter),
            Some(pasteboard.launcher()),
        )
        .await
    }

    /// Starts the `desk.v1` service with the fake input adapter on an engine
    /// thread of the macOS adapter's kind (ADR 0017): the daemon's wiring,
    /// with no tap, no posted event and no permission. Tests only.
    #[cfg(target_os = "macos")]
    #[doc(hidden)]
    pub async fn start_desk_on_engine_thread(
        self: &Arc<Self>,
        adapter: desk_testing::FakeAdapter,
    ) -> desk_testing::DeskHandle {
        desk::start_service(self, desk::adapter::Spec::FakeThread(adapter), None).await
    }

    /// On a macOS desktop that listens and was asked to (the daemon
    /// binary): the will-sleep hook that releases injected input before the
    /// sleep is acknowledged, and the `desk.v1` service with the macOS input
    /// adapter (ADR 0017) and the bundle's pasteboard helper, so this Mac
    /// declares CLIP and shares its clipboard under the desk gates (ADR
    /// 0017).
    #[cfg(target_os = "macos")]
    async fn start_desk_adapter(self: &Arc<Self>) {
        if !(self.config.desk && self.config.listen && self.kind() == DeviceKind::Desktop) {
            return;
        }
        if let Some(signals) = &self.session_signals {
            let weak = Arc::downgrade(self);
            signals.add_will_sleep_hook(move || {
                if let Some(daemon) = weak.upgrade() {
                    desk::will_sleep(&daemon);
                }
            });
        }
        // Only this daemon looks at the real processes for Flowbar's
        // Universal Control helper.
        self.desk.set_processes(desk::flowbar::libproc());
        // Where desk lanes find this Mac's interfaces (ADR 0017). Nothing
        // is read until the desk wants a lane.
        self.node()
            .set_interface_source(Arc::new(lanes::MacInterfaces::default()));
        let pasteboard: Arc<dyn desk::clip::Launcher> = Arc::new(desk::clip::panel::PanelLauncher);
        desk::start_service(self, desk::adapter::Spec::Mac, Some(pasteboard)).await;
    }

    /// Stops the `desk.v1` service; this Mac stops advertising it.
    #[doc(hidden)]
    pub async fn stop_desk(&self) {
        desk::stop_service(self).await;
    }

    /// What the Flowbar guard lists running processes with (ADR 0017).
    /// Tests only: no test daemon looks at the real processes.
    #[doc(hidden)]
    pub fn set_desk_processes(&self, lister: Arc<dyn desk_testing::ProcessLister>) {
        self.desk.set_processes(lister);
    }

    pub fn subscribe_changes(&self) -> broadcast::Receiver<()> {
        self.changed.subscribe()
    }
    pub fn uptime_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
    pub fn socket_path(&self) -> PathBuf {
        self.config.socket_path()
    }
    /// This device's roster record as it should be added.
    pub fn own_record(&self) -> muster_core::roster::DeviceRecord {
        let mut record = muster_core::roster::DeviceRecord::new(
            self.signer.public_key(),
            self.name.read().unwrap().clone(),
            self.kind(),
        );
        record.presence_key = self.presence_candidate().ok().flatten();
        record
    }
    pub(crate) fn set_identity_labels(&self, name: &str, kind: DeviceKind) {
        if !name.is_empty() {
            *self.name.write().unwrap() = name.to_string();
            let _ = self.store.set_meta("device.name", name.as_bytes());
        }
        *self.kind.write().unwrap() = kind;
        let _ = self
            .store
            .set_meta("device.kind", kind_str(kind).as_bytes());
    }

    pub async fn shutdown(&self) {
        self.closing
            .store(true, std::sync::atomic::Ordering::Relaxed);
        // First, so that it relocks and uncovers while the rest stops: the
        // time until launchd kills the daemon is short (ADR 0004).
        let locked_use_by = std::time::Instant::now() + locked_use::STOP_LIMIT;
        self.locked_use.shutdown();
        self.cli_gateway.shutdown();
        desk::stop_service(self).await;
        let startup = self.vnet_startup.lock().unwrap().take();
        if let Some(startup) = startup {
            startup.task.abort();
            let _ = startup.task.await;
            log::info!("vnet startup observer stopped; late helper results cannot publish");
        }
        let _start = self.vnet_start.lock().await;
        let vnet = self.vnet.lock().unwrap().take();
        if let Some(vnet) = vnet {
            vnet.shutdown_and_wait().await;
        }
        #[cfg(target_os = "macos")]
        {
            self.vnet_helper.lock().unwrap().take();
            // Detached blocking results own/drop their fd and helper when XPC
            // completes; they can no longer publish into this daemon.
            #[cfg(test)]
            self.injected_vnet_open.lock().unwrap().take();
        }
        if let Some(agent) = &self.agent {
            if let Ok(cli) = agent.cli_source() {
                cli.shutdown();
            }
        }
        if let Some(blackout) = &self.blackout {
            blackout.stop().await;
        }
        #[cfg(target_os = "macos")]
        if let Some(signals) = &self.session_signals {
            signals.stop();
        }
        self.privacy_monitors.lock().await.take();
        if let Some(monitors) = &self.monitors {
            monitors.shutdown().await;
        }
        // Before the plugin's listener goes with the tasks below. An owner cut
        // off here leaves its watchdog's record, and with it a quarantine
        // that only a logout clears.
        if !self.locked_use.finished(locked_use_by).await {
            log::warn!(
                "Locked Use had not taken its cover down when the daemon stopped; log out and in to use it again"
            );
        }
        // Drop the listening endpoint before a replacement daemon binds the same name.
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap());
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = task.await;
        }
        #[cfg(windows)]
        if let Terminal::Tmux(service) = self.tmux.as_ref() {
            service.detach_clients().await;
        }
        self.node().shutdown().await;
        #[cfg(unix)]
        let _ = std::fs::remove_file(self.config.socket_path());
    }
}

/// Starts the session signals thread, which logs each signal (ADR 0017)
/// and feeds the monitors actor's quiet rules (ADR 0017). Without it musterd
/// runs on.
#[cfg(target_os = "macos")]
fn start_session_signals(
    monitors: Option<monitors::Monitors>,
    desk: Arc<desk::session::Feed>,
) -> Option<muster_platform::macos::session_signals::SessionSignals> {
    use muster_platform::macos::session_signals::SessionSignals;
    let sink = monitors.clone();
    let feed = desk.clone();
    let started = SessionSignals::start(move |signal| {
        log::info!("session signal: {}", signal.name());
        // The desk reads it before a will-sleep hook runs (ADR 0017).
        feed.signal(signal);
        if let Some(monitors) = &sink {
            monitors.session(signal);
        }
    });
    match started {
        Ok(signals) => {
            if let Some(now) = signals.current() {
                desk.observe(now);
                if let Some(monitors) = &monitors {
                    monitors.observed(now);
                }
                log::info!(
                    "session signals: watching; on console {}, login done {}, locked {}, screens asleep {}",
                    now.on_console,
                    now.login_done,
                    now.screen_locked,
                    now.screens_asleep
                );
            }
            Some(signals)
        }
        Err(error) => {
            log::warn!("session signals unavailable: {error}");
            None
        }
    }
}

/// Members reach the same handler over a "muster" service stream.
struct RemoteService {
    daemon: Weak<Daemon>,
}

impl ServiceHandler for RemoteService {
    #[cfg(any(windows, target_os = "macos"))]
    fn remembered_desktop(&self, peer: DeviceId) -> Option<muster_net::remote_desktop::Sharing> {
        desktop_session::host::admit(&self.daemon.upgrade()?, peer)
    }
    fn handle(
        &self,
        _node: Arc<Node>,
        peer: DeviceId,
        hello: Hello,
        send: SendStream,
        recv: RecvStream,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        let daemon = self.daemon.clone();
        Box::pin(async move {
            // The web window has a service of its own rather than a port: a
            // member reaches it only through here, under the browser's scopes.
            if hello.service == web::SERVICE && hello.version == web::VERSION {
                if let Some(daemon) = daemon.upgrade() {
                    web::serve(&daemon, peer, send, recv).await;
                }
                return;
            }
            // Keyboard-and-mouse sharing (ADR 0017), while its service runs.
            // Without one the stream is dropped below, as an old peer does.
            if hello.service == muster_proto::DESK {
                if let Some(daemon) = daemon.upgrade() {
                    if let Some(desk) = daemon.desk.service() {
                        let carrier = desk::binding::Carrier::PeerLink;
                        desk.accept(&daemon, peer, hello.version, carrier, send, recv)
                            .await;
                        return;
                    }
                }
            }
            if hello.service != SERVICE || hello.version != SERVICE_VERSION {
                log::info!(
                    "{} asked for unknown service {}/{}",
                    peer.short(),
                    hello.service,
                    hello.version
                );
                return;
            }
            let handler: Arc<dyn muster_rpc::Handler> = Arc::new(MusterHandler::new(daemon));
            muster_rpc::serve(
                tokio::io::join(recv, send),
                Principal::Remote(peer),
                handler,
            )
            .await;
        })
    }

    /// A desk lane carries `desk.v1` only, and only while the desk service
    /// runs (ADR 0017); muster-net refuses anything else on it.
    fn accepts_lane(&self, _peer: DeviceId, hello: &Hello) -> bool {
        hello.service == muster_proto::DESK
            && self
                .daemon
                .upgrade()
                .is_some_and(|daemon| daemon.desk.service().is_some())
    }

    fn handle_lane(
        &self,
        _node: Arc<Node>,
        lane: muster_net::lane::LaneInfo,
        hello: Hello,
        send: SendStream,
        recv: RecvStream,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        let daemon = self.daemon.clone();
        Box::pin(async move {
            let Some(daemon) = daemon.upgrade() else {
                return;
            };
            if hello.service != muster_proto::DESK {
                return;
            }
            // The service stopped since the lane took the stream: dropped,
            // as on PeerLink.
            if let Some(desk) = daemon.desk.service() {
                let peer = lane.peer;
                let carrier = desk::binding::Carrier::Lane(lane);
                desk.accept(&daemon, peer, hello.version, carrier, send, recv)
                    .await;
            }
        })
    }
}

const PUSH_TOKEN_KEY: &str = "push.token";

/// `[kind][token…]` as stored by `Daemon::set_push_token`.
fn stored_push_token(store: &Store) -> Option<(u8, Vec<u8>)> {
    let bytes = store.meta(PUSH_TOKEN_KEY).ok().flatten()?;
    let (kind, token) = bytes.split_first()?;
    (!token.is_empty()).then(|| (*kind, token.to_vec()))
}

fn node_config(
    config: &DaemonConfig,
    relay: RelayConfig,
    push_token: Option<(u8, Vec<u8>)>,
) -> NodeConfig {
    NodeConfig {
        bind: config.bind,
        relay,
        options: MagicOptions {
            // A phone reaches its members through the relay only, on one
            // relay carrier at a time (no hole punching, no probes).
            relay_only: config.kind == DeviceKind::Phone,
            mobile: config.kind == DeviceKind::Phone,
            allow_loopback: config.allow_loopback,
            extra_candidates: Vec::new(),
            push_token,
        },
        datagrams: config.vnet,
        build: Build {
            version: config.version.clone(),
            commit: build_info::COMMIT.into(),
        },
    }
}

/// Public host:port always uses certificate-verified QUIC + TLS.
/// Explicit loopback transports remain available for local development tests.
pub async fn parse_relay(text: Option<&str>) -> RelayConfig {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return RelayConfig::None;
    };
    // Before 2026-09-28 a relay could be a `wss://host` WebSocket. That
    // carrier is gone; the same host serves the secure relay on 9443, the one
    // public relay port (ARCHITECTURE D13), so a remembered address keeps
    // working instead of failing to start the link.
    if let Some(host) = retired_websocket_host(text) {
        log::warn!("relay {text}: WebSocket relays are retired; using {host}:9443");
        return RelayConfig::Secure(format!("{host}:9443"));
    }
    if let Ok(addr) = text.parse::<SocketAddr>()
        && addr.ip().is_loopback()
    {
        return RelayConfig::Udp(addr);
    }
    // The socket owner resolves via DoH and refreshes after failures/TTL;
    // a failed lookup must remain a retryable configuration, not `None`.
    RelayConfig::Secure(text.to_string())
}

/// The host of a retired `wss://host[:port][/path]` relay address.
fn retired_websocket_host(text: &str) -> Option<&str> {
    let authority = text.strip_prefix("wss://")?.split(['/', '?', '#']).next()?;
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => host,
        _ => authority,
    };
    (!host.is_empty()).then_some(host)
}

/// The machine's name for a device that was given none: gethostname(2)
/// without a `.local` suffix (macOS under launchd has neither
/// /etc/hostname nor $HOSTNAME), then the file and the variable.
#[cfg(windows)]
fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "device".into())
}

#[cfg(unix)]
fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: buf is a valid, writable buffer of the stated length.
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
    let from_syscall = if ok {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).trim().to_string()
    } else {
        String::new()
    };
    Some(from_syscall)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches(".local").to_string())
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "device".into())
}

pub fn parse_kind(text: &str) -> Option<DeviceKind> {
    match text.trim().to_ascii_lowercase().as_str() {
        "desktop" | "mac" | "pc" => Some(DeviceKind::Desktop),
        "phone" | "ios" | "android" | "harmony" => Some(DeviceKind::Phone),
        "server" | "linux" => Some(DeviceKind::Server),
        _ => None,
    }
}

pub fn kind_str(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Desktop => "desktop",
        DeviceKind::Phone => "phone",
        DeviceKind::Server => "server",
    }
}

#[cfg(test)]
mod relay_text_tests {
    use super::*;

    #[cfg(windows)]
    async fn windows_retry_fixture(vnet: bool) -> (tempfile::TempDir, Arc<Daemon>) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = DaemonConfig::new(dir.path());
        config.agent = None;
        config.cloud = false;
        config.listen = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        config.vnet = vnet;
        let signer = Arc::new(muster_core::SoftSigner::generate());
        let daemon = Daemon::start_with(config, Arc::new(DefaultPlatform), Some(signer))
            .await
            .unwrap();
        (dir, daemon)
    }

    /// A new PC shares neither until its owner turns them on.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_new_windows_host_offers_no_agents_or_terminals() {
        let (_dir, daemon) = windows_retry_fixture(false).await;
        {
            let policy = daemon.policy().read().unwrap();
            assert!(!policy.offer_agent && !policy.offer_terminal);
            assert!(policy.open_ports.is_empty() && !policy.allow_locked_control);
        }
        daemon.shutdown().await;
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_vnet_retry_disabled_for_an_isolated_node() {
        let (_dir, daemon) = windows_retry_fixture(false).await;
        let (opens, mut requests) = tokio::sync::mpsc::unbounded_channel();
        *daemon.injected_vnet_failure.lock().unwrap() = Some(opens);
        daemon
            .create_network("isolated fixture", "10.92.0.0/24")
            .await
            .unwrap();
        assert!(!daemon.device_state().can_retry_vnet);
        assert!(daemon.observe_vnet_start(true).await.is_err());
        assert!(requests.try_recv().is_err());
        daemon.shutdown().await;
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_vnet_retry_requires_the_failed_current_plan() {
        let (_dir, daemon) = windows_retry_fixture(true).await;
        let (opens, mut requests) = tokio::sync::mpsc::unbounded_channel();
        *daemon.injected_vnet_failure.lock().unwrap() = Some(opens);
        assert!(!daemon.device_state().can_retry_vnet);
        assert!(daemon.observe_vnet_start(true).await.is_err());

        let fixture = daemon.clone();
        let create = tokio::spawn(async move {
            fixture
                .create_network("retry fixture", "10.92.0.0/24")
                .await
        });
        let cancelled = || muster_net::Error::Io("fixture declined adapter open".into());
        tokio::time::timeout(std::time::Duration::from_secs(5), requests.recv())
            .await
            .unwrap()
            .unwrap()
            .send(cancelled())
            .unwrap();
        create.await.unwrap().unwrap();
        let identity = daemon.device_id();
        assert!(daemon.device_state().can_retry_vnet);
        assert!(!daemon.device_state().vnet_up);

        use muster_proto::v1::{self, error::Code, request::Req, response::Resp};
        use muster_rpc::{Client, Principal};
        let client = |principal| {
            let (caller, endpoint) = tokio::io::duplex(65536);
            let handler = Arc::new(MusterHandler::new(Arc::downgrade(&daemon)));
            tokio::spawn(muster_rpc::serve(endpoint, principal, handler));
            Client::new(caller)
        };
        let request = || Req::NetworkRetryVnet(v1::NetworkRetryVnetRequest {});
        let remote = client(Principal::Remote(identity));
        assert!(matches!(
            remote.call(request()).await,
            Err(muster_rpc::Error::Remote {
                code: Code::Unauthorized,
                ..
            })
        ));
        let local = client(Principal::Local);
        assert!(matches!(
            local
                .call(Req::NetworkRefresh(v1::NetworkRefreshRequest {}))
                .await,
            Ok(Resp::NetworkStatus(_))
        ));
        assert!(requests.try_recv().is_err());
        let caller = local.clone();
        let retry = tokio::spawn(async move { caller.call(request()).await });
        let pending = tokio::time::timeout(std::time::Duration::from_secs(5), requests.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(!daemon.device_state().can_retry_vnet);
        assert!(matches!(
            local.call(request()).await,
            Err(muster_rpc::Error::Remote {
                code: Code::Unavailable,
                ..
            })
        ));
        assert!(requests.try_recv().is_err());
        // The observer can finish while Windows still owns the open.
        assert!(matches!(retry.await.unwrap(), Ok(Resp::Ack(_))));
        assert!(!daemon.device_state().can_retry_vnet);
        let mut changes = daemon.subscribe_changes();
        pending.send(cancelled()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while !daemon.device_state().can_retry_vnet {
                changes.recv().await.unwrap();
            }
        })
        .await
        .unwrap();
        assert_eq!(daemon.device_id(), identity);

        let mapping = [(identity.to_hex(), "10.93.0.1".into())].into();
        daemon.readdress_network("10.93.0.0/24", &mapping).unwrap();
        assert!(!daemon.device_state().can_retry_vnet);
        assert!(daemon.observe_vnet_start(true).await.is_err());
        assert!(requests.try_recv().is_err());
        daemon.shutdown().await;
    }

    #[cfg(target_os = "macos")]
    async fn delayed_helper_daemon() -> (tempfile::TempDir, Arc<Daemon>) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = DaemonConfig::new(dir.path());
        config.agent = None;
        config.cloud = false;
        config.listen = false;
        config.vnet = true;
        let daemon = Daemon::start_with(config, Arc::new(DefaultPlatform), None)
            .await
            .unwrap();
        // Populate the roster without create_network's automatic helper open.
        // The first actual start must use only the injected mock descriptor.
        let entry = muster_core::roster::Author {
            roster: &daemon.roster.read().unwrap(),
            signer: daemon.signer.as_ref(),
        }
        .genesis(
            "helper-lifecycle-test",
            ("10.92.0.0".parse().unwrap(), 24),
            daemon.own_record(),
        )
        .unwrap();
        daemon.node().publish(entry).unwrap();
        (dir, daemon)
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn delayed_helper_completion_is_consumed_without_another_start_request() {
        let (_dir, daemon) = delayed_helper_daemon().await;
        let (release, blocked) = tokio::sync::oneshot::channel::<()>();
        *daemon.injected_vnet_open.lock().unwrap() = Some(tokio::spawn(async move {
            let _ = blocked.await;
            Err("injected delayed helper failure".to_string())
        }));
        daemon.maybe_start_vnet().await;
        let original = daemon
            .vnet_startup
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .task
            .id();
        // Concurrent observations time out but cannot create a second XPC open.
        tokio::join!(daemon.maybe_start_vnet(), daemon.maybe_start_vnet());
        let mut done = {
            let startup = daemon.vnet_startup.lock().unwrap();
            let startup = startup.as_ref().unwrap();
            assert_eq!(startup.task.id(), original);
            assert_eq!(*startup.done.borrow(), VnetAttempt::Pending);
            startup.done.clone()
        };
        release.send(()).unwrap();
        // No more maybe_start_vnet call: the existing worker must consume it.
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            done.wait_for(|state| *state != VnetAttempt::Pending),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(daemon.injected_vnet_open.lock().unwrap().is_none());
        assert!(daemon.vnet().is_none());
        assert!(daemon.vnet_helper.lock().unwrap().is_none());
        daemon.shutdown().await;
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn delayed_helper_success_publishes_vnet_and_shutdown_closes_descriptor() {
        use std::os::fd::OwnedFd;
        let _ = env_logger::builder().is_test(true).try_init();
        let (_dir, daemon) = delayed_helper_daemon().await;
        let address = daemon.device_state().vip;
        let (device, kernel) = std::os::unix::net::UnixDatagram::pair().unwrap();
        let fd: OwnedFd = device.into();
        // Connect allocates an XPC client only. No helper operation, root TUN,
        // system route or network policy is requested by this injected result.
        let helper = muster_platform::macos::nethelper::NetHelper::connect().unwrap();
        let (release, blocked) = tokio::sync::oneshot::channel::<()>();
        *daemon.injected_vnet_open.lock().unwrap() = Some(tokio::spawn(async move {
            let _ = blocked.await;
            Ok((address, helper, fd))
        }));
        daemon.maybe_start_vnet().await;
        assert!(daemon.vnet().is_none());
        let mut done = daemon
            .vnet_startup
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .done
            .clone();
        release.send(()).unwrap();
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            done.wait_for(|state| *state != VnetAttempt::Pending),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(daemon.vnet().is_some());
        assert!(daemon.vnet_helper.lock().unwrap().is_some());
        daemon.shutdown().await;
        assert!(daemon.vnet().is_none());
        assert!(daemon.vnet_helper.lock().unwrap().is_none());
        assert!(kernel.send(&[0]).is_err(), "mock TUN descriptor leaked");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn shutdown_cancels_startup_without_waiting_for_blocking_helper() {
        let (_dir, daemon) = delayed_helper_daemon().await;
        let (release, blocked) = tokio::sync::oneshot::channel::<()>();
        let address = daemon.device_state().vip;
        let (device, kernel) = std::os::unix::net::UnixDatagram::pair().unwrap();
        let fd: std::os::fd::OwnedFd = device.into();
        let helper = muster_platform::macos::nethelper::NetHelper::connect().unwrap();
        let (finished, dropped) = tokio::sync::oneshot::channel();
        *daemon.injected_vnet_open.lock().unwrap() = Some(tokio::spawn(async move {
            let _ = blocked.await;
            let _ = finished.send(());
            Ok((address, helper, fd))
        }));
        daemon.maybe_start_vnet().await;
        tokio::time::timeout(std::time::Duration::from_secs(1), daemon.shutdown())
            .await
            .unwrap();
        assert!(daemon.vnet_startup.lock().unwrap().is_none());
        release.send(()).unwrap();
        dropped.await.unwrap();
        assert!(
            kernel.send(&[0]).is_err(),
            "late helper result leaked its descriptor"
        );
        daemon.maybe_start_vnet().await;
        assert!(daemon.vnet_startup.lock().unwrap().is_none());
        assert!(daemon.vnet().is_none());
        assert!(daemon.vnet_helper.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn a_remembered_websocket_relay_becomes_the_secure_relay_on_its_host() {
        for text in [
            "wss://relay.example.org",
            "wss://relay.example.org/",
            "wss://relay.example.org:443/relay",
        ] {
            assert!(
                matches!(parse_relay(Some(text)).await, RelayConfig::Secure(a) if a == "relay.example.org:9443"),
                "{text}"
            );
        }
        assert!(matches!(
            parse_relay(Some("relay.example.org:9443")).await,
            RelayConfig::Secure(a) if a == "relay.example.org:9443"
        ));
        assert!(matches!(
            parse_relay(Some("127.0.0.1:9443")).await,
            RelayConfig::Udp(_)
        ));
        assert!(matches!(parse_relay(Some("  ")).await, RelayConfig::None));
    }
}

mod desktop_tasks;
mod dispatch;
mod native_create;
mod scheduler;
