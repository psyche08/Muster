//! Everything the core knows, owned by the reducer task alone.

use std::collections::{BTreeMap, HashMap, HashSet};

use muster_proto::app::{self, Screen};
use muster_proto::v1;
use muster_terminal::grid::Grid;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// A running watch (device, agent, terminal) that ends when its token does.
pub struct DesktopSession {
    pub pointer: Option<mpsc::Sender<v1::desktop_session_request::Action>>,
    pub held: std::collections::BTreeSet<u32>,
    pub keyboard: bool,
    pub mouse: bool,
    pub jpeg: Vec<u8>,
    pub opened_from: Screen,
    pub device: String,
    pub id: u64,
    pub status: String,
    pub takeover: Option<v1::DesktopTakeoverPrompt>,
    pub _watch: Watch,
}

pub struct Watch {
    pub token: CancellationToken,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

pub(crate) fn next_content_revision() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Default)]
pub struct Chat {
    pub load_trace: Option<crate::session_diagnostics::Trace>,
    pub content_revision: u64,
    pub cache_dirty: bool,
    pub device: String,
    pub cache_key: String,
    pub session: v1::AgentSession,
    pub messages: Vec<v1::AgentMessage>,
    /// First visible transcript ID; full history stays cached for offline paging.
    pub history_start: Option<String>,
    /// Last visible transcript ID while browsing; `None` reaches the latest.
    pub history_end: Option<String>,
    pub history_browsing: bool,
    pub(crate) timeline_index: std::cell::RefCell<crate::timeline::Index>,
    pub interactions: Vec<v1::PendingInteraction>,
    pub approval_refresh_attempted: bool,
    pub approval_refresh_pending: bool,
    pub has_earlier: bool,
    /// The history is an outline (ADR 0010): completed turns' work is one
    /// work record, loaded into `work` when its Worked group is expanded.
    pub outline: bool,
    /// Work records' records by work record ID.
    pub work: HashMap<String, Work>,
    pub sending: bool,
    pub responding_interaction: String,
    /// Interaction owning the current submission status (including a late RPC reply).
    pub response_interaction: String,
    pub response_error: String,
    pub response_unknown: bool,
    pub pending_draft_id: String,
    pub pending_turn_anchor: Option<String>,
    pub sent_draft_id: String,
    /// Suppress repeat informational notices until the send route changes.
    pub ipc_fallback_notice: String,
    /// The last send was refused behind an earlier unconfirmed one.
    pub unconfirmed: Option<app::UnconfirmedSend>,
    pub draft: app::ChatDraft,
    pub auto_translation: Option<bool>,
    pub loading: bool,
    pub load_error: String,
    pub watch: Option<Watch>,
    pub handoff: Option<u64>,
    pub handoff_previous_revision: String,
    pub handoff_anchor: Option<String>,
    /// Desktop chats: the model / effort choices, once read from the Mac.
    pub options: Option<v1::AgentChatOptions>,
    pub options_busy: bool,
    pub options_error: String,
    /// The options were read once without being asked for (ADR 0010).
    pub options_auto: bool,
    /// The composer's last recording and its transcript (ADR 0010).
    pub voice: app::ComposerVoiceView,
    pub side_request: Option<String>,
    pub completing: bool,
    pub completion: Option<(u64, String)>,
    pub completion_error: String,
}

/// The records of a completed turn's work, as far as this client has them.
#[derive(Clone, Debug, PartialEq)]
pub enum Work {
    Loading,
    /// `omitted` earlier records of a long span were not loaded.
    Loaded {
        records: Vec<v1::AgentMessage>,
        omitted: u32,
    },
    Failed(String),
}

/// Presentation paging is shared across shells; transport history is unchanged.
pub(crate) const CHAT_HISTORY_PAGE: usize = 200;
/// Turns a window shows, and adds when it grows; each step holds at most a page.
pub(crate) const CHAT_HISTORY_TURNS: usize = 10;
/// The most records a browsed window projects. Earlier and newer navigation
/// grow the window by a page, so the rows the reader was on stay in it; past
/// this limit the far end, which the reader moved away from, is dropped.
pub(crate) const CHAT_HISTORY_LIMIT: usize = 5 * CHAT_HISTORY_PAGE;

/// One send this client dispatched into a conversation, still unaccounted for
/// by that conversation's own records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedSend {
    pub user_confirmed: bool,
    pub op_id: String,
    pub text: String,
    /// Occurrences of this exact text already present when it was admitted. A
    /// repeated prompt is accounted for by its own later record, never by an
    /// older identical message that was already there.
    pub prior_messages: usize,
    pub turn_anchor: Option<String>,
    pub prior_queued: usize,
    /// Still being dispatched; no outcome has come back yet.
    pub sending: bool,
    /// The provider's own queue accounts for it: the running turn takes it next.
    pub queued: bool,
    /// The outcome itself was never learned (ADR 0005). Not a failure, and not
    /// a reason to send again.
    pub unknown: bool,
    /// The host refused it. The text stays so nothing the user wrote is lost.
    pub error: String,
}

impl Chat {
    /// Desktop Tab consumes ghost text. Reuse an answer only while its
    /// original transcript revision is visible, or use the host's current
    /// prediction without copying it into a longer-lived cache.
    pub(crate) fn suggestion(&self) -> &str {
        if self.session.read_only
            || matches!(self.session.state.as_str(), "running" | "waiting_approval")
        {
            return "";
        }
        self.completion
            .as_ref()
            .filter(|(turn, _)| *turn == self.content_revision)
            .map_or(&self.session.composer_suggestion, |(_, text)| text)
    }

    /// Every record this client holds: the outline and loaded work.
    pub(crate) fn records(&self) -> impl Iterator<Item = &v1::AgentMessage> {
        self.messages
            .iter()
            .chain(self.work.values().flat_map(|work| match work {
                Work::Loaded { records, .. } => records.as_slice(),
                _ => &[],
            }))
    }

    /// Where a window ending at `end` starts: ten turns back, at most a page.
    fn turns_before(&self, end: usize) -> usize {
        let floor = end.saturating_sub(CHAT_HISTORY_PAGE);
        let mut turns = 0;
        for i in (floor..end).rev() {
            if muster_proto::outline::starts_turn(&self.messages[i]) {
                turns += 1;
                if turns == CHAT_HISTORY_TURNS {
                    return i;
                }
            }
        }
        floor
    }

    /// Where a window that ended at `end` ends after ten more turns, at most a
    /// page later.
    fn turns_after(&self, end: usize) -> usize {
        let ceiling = (end + CHAT_HISTORY_PAGE).min(self.messages.len());
        let mut turns = 0;
        for (i, message) in self.messages.iter().enumerate().take(ceiling).skip(end + 1) {
            if muster_proto::outline::starts_turn(message) {
                turns += 1;
                if turns == CHAT_HISTORY_TURNS {
                    return i;
                }
            }
        }
        ceiling
    }

    pub(crate) fn history_start_index(&self) -> usize {
        let latest = self.turns_before(self.messages.len());
        if !self.history_browsing {
            return latest;
        }
        self.history_start
            .as_ref()
            .and_then(|id| self.messages.iter().position(|m| &m.id == id))
            .unwrap_or(latest)
    }

    pub(crate) fn visible_messages(&self) -> &[v1::AgentMessage] {
        &self.messages[self.history_start_index()..self.history_end_index()]
    }

    pub(crate) fn history_end_index(&self) -> usize {
        let (start, len) = (self.history_start_index(), self.messages.len());
        let end = self
            .history_end
            .as_ref()
            .filter(|_| self.history_browsing)
            .and_then(|id| self.messages.iter().position(|m| &m.id == id))
            .map_or(len, |i| i + 1);
        let end = if end > start {
            end
        } else {
            self.turns_after(start)
        };
        end.min(start + CHAT_HISTORY_LIMIT).min(len)
    }

    /// Browse `start..end`; an end at the latest record follows live output.
    fn show_history(&mut self, start: usize, end: usize) {
        self.history_browsing = true;
        self.history_start = self.messages.get(start).map(|m| m.id.clone());
        self.history_end = (end < self.messages.len())
            .then(|| end.checked_sub(1).and_then(|i| self.messages.get(i)))
            .flatten()
            .map(|m| m.id.clone());
        self.content_revision = next_content_revision();
    }
    pub(crate) fn restore_reading_page(&mut self, anchor: &str) -> bool {
        if anchor.is_empty() {
            return true;
        }
        let Some(index) = self.messages.iter().position(|m| m.id == anchor) else {
            return false;
        };
        let end = index + 1;
        self.show_history(self.turns_before(end), end);
        true
    }
    pub(crate) fn advance_history(&mut self, latest: bool) {
        if latest {
            self.history_browsing = false;
            self.history_end = None;
            self.reconcile_history_start();
            self.content_revision = next_content_revision();
            return;
        }
        if self.history_end_index() == self.messages.len() {
            return;
        }
        let end = self.turns_after(self.history_end_index());
        let start = self
            .history_start_index()
            .max(end.saturating_sub(CHAT_HISTORY_LIMIT));
        self.show_history(start, end);
    }
    pub(crate) fn reconcile_history_start(&mut self) {
        self.history_start = self
            .messages
            .get(self.history_start_index())
            .map(|m| m.id.clone());
    }

    /// The window's last ID when it ends before the latest record.
    pub(crate) fn history_end_id(&self) -> Option<String> {
        let end = self.history_end_index();
        (end < self.messages.len()).then(|| self.messages[end - 1].id.clone())
    }

    /// Show the records just loaded before every cached one above the window
    /// that ended at `end` (see `history_end_id`), keeping the rows the reader
    /// was on.
    pub(crate) fn show_earlier(&mut self, end: Option<String>) {
        let end = end
            .and_then(|id| self.messages.iter().position(|m| m.id == id))
            .map_or(self.messages.len(), |i| i + 1);
        self.show_history(0, end.min(CHAT_HISTORY_LIMIT));
    }

    /// Reveal already cached history without an RPC, including while offline.
    pub(crate) fn reveal_history(&mut self, all: bool) -> bool {
        let start = self.history_start_index();
        if start == 0 {
            return false;
        }
        let next = if all { 0 } else { self.turns_before(start) };
        let end = self.history_end_index().min(next + CHAT_HISTORY_LIMIT);
        self.show_history(next, end);
        true
    }
}

#[derive(Default)]
pub struct TerminalInputQueue {
    pub modes: Option<v1::TerminalInputModes>,
    pub pending: Vec<u8>,
    pub in_flight: Option<String>,
    pub stopped: bool,
}

impl TerminalInputQueue {
    pub fn stop(&mut self) {
        self.pending.clear();
        self.in_flight = None;
        self.stopped = true;
    }
}

pub enum TerminalKind {
    /// An iTerm2 or PTY session on another device, frames over muster-rpc.
    /// The watch ends the attach stream when the terminal is dropped.
    Remote {
        _attach: Option<Watch>,
        /// A Locked Use terminal session keeping the locked Mac unlocked
        /// under its cover (Ghostty); dropping it ends the session.
        lease: Option<Watch>,
        /// A session was asked for this terminal: a second refusal is shown,
        /// not retried.
        leased: bool,
        input: TerminalInputQueue,
    },
    /// An in-app SSH session over a forward stream.
    Ssh {
        grid: Box<Grid>,
        input: mpsc::UnboundedSender<SshCommand>,
        _reader: Option<Watch>,
    },
}

impl Terminal {
    pub(crate) fn input_modes(&self) -> Option<v1::TerminalInputModes> {
        match &self.kind {
            TerminalKind::Remote { input, .. } => input.modes,
            TerminalKind::Ssh { grid, .. } => Some(grid.input_modes()),
        }
    }

    pub(crate) fn accepts_input(&self) -> bool {
        !self.ended
            && !self.history.open()
            && self.paste_review.is_none()
            && !matches!(&self.kind, TerminalKind::Remote { input, .. } if input.stopped)
    }

    /// Whether the shell's viewport sets this grid's size. An SSH session
    /// is ours, a PTY shell was spawned for us; an iTerm2 session is a
    /// window somebody is using on the device and keeps its own size.
    pub fn resizable(&self) -> bool {
        match self.kind {
            TerminalKind::Ssh { .. } => true,
            TerminalKind::Remote { .. } => matches!(self.source.as_str(), "pty" | "tmux"),
        }
    }
}

pub enum SshCommand {
    Write(Vec<u8>),
    Resize(u16, u16),
    Close,
}

#[derive(Default)]
pub struct SessionTerminalState {
    pub epoch: u64,
    pub busy: bool,
    pub active: bool,
    pub error: String,
}

pub struct Terminal {
    pub device: String,
    pub session: String,
    pub kind: TerminalKind,
    pub history: crate::update::terminal_history::History,
    pub paste_review: Option<app::TerminalPasteReview>,
    pub mouse: crate::update::terminal_mouse::Mouse,
    /// iterm2 | pty | ssh, as the device reported the session.
    pub source: String,
    pub cols: u32,
    pub rows: u32,
    pub lines: Vec<v1::TerminalLine>,
    pub cursor: (u32, u32),
    pub ended: bool,
    pub status: String,
    pub rev: u64,
    pub desktop_attach_command: String,
    pub iterm2_attach_command: String,
    pub native_sources: Vec<v1::TerminalSource>,
    /// The source application's appearance, from the latest full frame
    /// that carried one (ADR 0015). Display only.
    pub theme: Option<v1::TerminalTheme>,
    pub cursor_hidden: bool,
}

/// An intent that waits for local authentication.
pub struct PendingPresence {
    pub response_origin: Option<(String, String)>,
    pub action_id: String,
    pub call_id: u64,
    pub device: String,
    pub request: v1::request::Req,
    pub effect_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    ScanQr,
    Authenticate,
    /// OS identity check for one pending desktop lease, never an RPC signature.
    LockedUseAuth,
    /// Local authentication before dropping this desktop's privacy cover.
    Uncover,
    Other,
    DesktopHelper,
    /// Only desktops update themselves.
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
    PrepareUpdate,
    ActivateNetwork,
    /// macOS file protection (ADR 0023).
    FileGuard(crate::update::file_guard::Step),
    /// A recording for the OS's own speech recognizer (ADR 0010); its
    /// chat is in `State::voice_runtime`.
    Speech,
    Playback,
    Translation,
    /// The HarmonyOS installer link for a newer release (ADR 0021); its
    /// fallback page is in `State::app_update`.
    InstallUpdate,
}

/// A desktop-chat request that met a busy Mac, retried on the next one.
#[derive(Clone, Debug)]
pub enum ChatRetry {
    /// Open this conversation (empty: a new one; `desktop`: show it there).
    Open { chat: String, desktop: bool },
    /// Show the open chat through another Mac; its draft stays unsent.
    Move {
        session: Box<v1::AgentSession>,
        from: String,
    },
}

/// The platform and services a member last reported in a DeviceInfo poll
/// that succeeded (ADR 0005).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownHost {
    pub platform: String,
    pub services: Vec<String>,
}

pub struct State {
    pub desktop_update: app::DesktopUpdateView,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub update_candidate: Option<crate::desktop_update::Candidate>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub update_prepared: Option<std::sync::Arc<crate::desktop_update::Prepared>>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub update_lease: Option<crate::desktop_update::Lease>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub auto_update: crate::desktop_update::auto::Schedule,
    pub desktop_restart_required: bool,
    /// This session saw Accessibility go from missing to granted: the one
    /// change that brings the setup page back by itself, to offer the
    /// restart (ADR 0018).
    pub desktop_accessibility_granted: bool,
    pub desktop_permissions: Option<[Option<bool>; 3]>,
    pub desktop_setup_dismissed: bool,
    pub desktop_setup_error: String,
    pub browser: app::BrowserView,
    pub manual_devices: HashMap<String, v1::DeviceInfo>,
    /// What each member last reported of itself. Unlike `manual_devices`,
    /// a failed poll or a reconnect keeps it; it goes only when the member
    /// leaves the network (`crate::render::host_services`).
    pub known_hosts: HashMap<String, KnownHost>,
    pub manual_busy: std::collections::HashSet<String>,
    /// Forced-mask requests the Mac has not reported yet: desired, sent at.
    pub blackout_pending: HashMap<String, (bool, std::time::Instant)>,
    pub manual_watches: HashMap<String, Watch>,
    pub locked_use_auth: Option<crate::locked_use_auth::Preference>,
    pub embedded: bool,
    pub self_id: String,
    /// What the shell was last told about the cover (desktops).
    pub cover_shown: Option<bool>,
    pub screen: Screen,
    pub stack: Vec<Screen>,
    pub toasts: Vec<app::Toast>,
    pub next_toast: u64,
    pub busy: u32,
    pub self_info: Option<v1::DeviceInfo>,
    pub network: Option<v1::NetworkStatus>,
    pub pending: Vec<v1::PendingJoin>,
    pub policy: Option<v1::Policy>,
    pub application_access_draft: Option<Vec<String>>,
    pub receiver_draft: Option<Box<crate::update::receiver::Draft>>,
    pub receiver_revision: u64,
    pub orca_separate_history: bool,
    pub selected: String,
    pub invite: Option<app::InviteView>,
    pub join: app::JoinView,
    pub agents: app::AgentsView,
    /// The one new-session form (ADR 0020).
    pub new_session: crate::update::new_session::NewSessionState,
    /// The open problem report (ADR 0022).
    pub report: Option<crate::update::report::ReportState>,
    /// Numbers every report request; it outlives the report, so an answer
    /// to a closed one is not taken for the next one's.
    pub report_seq: u64,
    pub agents_epoch: u64,
    pub dot_open_epoch: u64,
    pub agents_search_epoch: u64,
    pub agents_search: Option<Watch>,
    pub agents_search_sessions: Vec<v1::AgentSession>,
    pub agents_search_pending: usize,
    pub agents_search_cursors: HashMap<String, String>,
    pub agent_disclosures: HashMap<String, bool>,
    pub agent_catalog_groups: Vec<v1::AgentCatalogGroup>,
    pub agent_catalog_limits: HashMap<String, usize>,
    pub agent_catalog_pending: HashMap<String, usize>,
    pub agent_catalog_pages: Vec<(String, v1::AgentCatalogGroup, v1::AgentSessionPage)>,
    pub agent_organizing: std::collections::HashSet<String>,
    /// Catalog row keys with an End process in flight (ADR 0008).
    pub agent_ending: std::collections::HashSet<String>,
    pub catalog_watches: HashMap<String, Watch>,
    /// The menu bar (ADR 0017): its platform gate, what the shell reported
    /// about the status item, and the viewer's failed-turn watermark.
    pub menu: crate::update::menu_bar::Menu,
    /// The menu bar's ambient session feed: one catalog watch per reachable
    /// service device while the status item is shown on a macOS desktop. It
    /// ignores the main list's device filter and outlives Background; only
    /// hiding the item and `cancel_all` end it.
    pub menu_watches: HashMap<String, crate::update::menu_bar::FeedWatch>,
    /// What the feed last heard from each device, never pruned by the main
    /// list. An offline host keeps its last report until it leaves.
    pub menu_sessions: BTreeMap<String, Vec<v1::AgentSession>>,
    /// Numbers each feed watch; a message from a replaced watch is dropped.
    pub menu_epoch: u64,
    /// Sharing with the other Macs (ADR 0017): the desk watch on this Mac's
    /// daemon and what it last said. It outlives Background; only
    /// `cancel_all` ends it.
    pub desk: crate::update::desk::Desk,
    /// This Mac's displays (ADR 0017): the monitors watch on this Mac's
    /// daemon and what it last said. Like `desk`, only `cancel_all` ends it.
    pub monitors: crate::update::monitors::Monitors,
    /// The Settings page last asked for (archived ADR 0436 §9): one-shot, its id
    /// grows with each `OpenSettings`. Absent until the first.
    pub settings_section: Option<app::SettingsTarget>,
    pub agents_pending: HashSet<String>,
    pub multica: v1::MulticaStatus,
    pub multica_page: v1::MulticaPage,
    pub multica_query: v1::MulticaBrowseRequest,
    pub multica_generation: u64,
    pub multica_selected: String,
    pub multica_targets: HashMap<String, app::MulticaDevice>,
    pub multica_service: v1::MulticaService,
    pub multica_discovery: Option<Watch>,
    pub multica_probing: bool,
    pub multica_discovery_epoch: u64,
    pub multica_mutation_busy: bool,
    pub multica_mutation_message: String,
    pub multica_mutation_result: u64,
    pub multica_mutation_applied: bool,
    pub multica_mutation_uncertain: bool,
    /// The AX agent's settings as musterd last answered (archived ADR 0534 D5).
    /// Never holds a session token.
    pub ax_agent: v1::AxAgentStatus,
    /// Whether this run already asked musterd to fill the AX agent in
    /// from a local gateway (ADR 0024 §5): it asks at most once.
    pub ax_agent_gateway_asked: bool,
    pub file_guard: crate::update::file_guard::FileGuard,
    pub translation: crate::update::translation::Runtime,
    pub work_display: app::WorkDisplay,
    pub group_preview: Option<app::GroupPreview>,
    pub voice_input: v1::VoiceInputStatus,
    /// Whether `voice_input` was loaded, and the recordings the shell's
    /// own recognizer is working on (ADR 0010).
    pub voice_runtime: crate::update::voice::Runtime,
    /// Latest catalog failure per device, kept across sibling updates and retries.
    pub agents_errors: BTreeMap<String, String>,
    pub chat: Option<Chat>,
    /// Desktop Chat mode: one device's Claude or ChatGPT conversations.
    pub desktop_chats: app::DesktopChatsView,
    /// Bumped when the chat list is opened for another device/app; late
    /// open results of an earlier list are ignored.
    pub desktop_chats_view: u64,
    /// Bumped per catalog load; late catalogs are ignored.
    pub desktop_chats_load: u64,
    /// What to do once another Mac has been picked because the last one
    /// was busy (at most once per request).
    pub desktop_chat_retry: Option<ChatRetry>,
    pub terminals: app::TerminalsView,
    pub terminals_epoch: u64,
    pub terminals_pending: usize,
    pub terminal: Option<Terminal>,
    pub terminal_creation: Option<(String, Watch)>,
    pub session_terminal: SessionTerminalState,
    pub code: crate::update::code_runs::Workbench,
    pub files_revision: u64,
    pub files: Option<app::FilesView>,
    pub file_revision: u64,
    pub file: Option<app::FileView>,
    pub git_revision: u64,
    pub git: Option<app::GitView>,
    pub presence: Option<PendingPresence>,
    pub locked: Option<(String, Vec<u8>)>,
    pub effects: HashMap<u64, EffectKind>,
    pub alerts: crate::desktop_alerts::Pending,
    pub last_network_activation: Option<std::time::Instant>,
    pub next_effect: u64,
    pub next_op: u64,
    pub device_watch: Option<Watch>,
    pub desktop_preferences: crate::desktop_preferences::Preferences,
    /// The phone update reminder (ADR 0021); inert on desktops.
    pub app_update: crate::app_update::Reminder,
    pub remote_selected: String,
    pub desktop_session: Option<DesktopSession>,
    pub foreground: bool,
    pub send_recoveries: HashMap<String, Watch>,
    /// Sends this client dispatched, per conversation, kept until that
    /// conversation's own records account for them. A record is a reason to
    /// keep showing the text and to say what is known about it; it is never
    /// delivery evidence, and never permission to send anything again.
    pub admitted: HashMap<String, Vec<AdmittedSend>>,
    pub pending_drafts: HashMap<String, app::ChatDraft>,
    pub chat_call_epoch: u64,
    pub chat_calls: HashMap<
        String,
        tokio::sync::oneshot::Sender<Result<muster_proto::v1::response::Resp, crate::Error>>,
    >,
}

impl State {
    /// Ignore a late completion from another operation while a lease is active.
    /// In particular, a cancelled lease's reply cannot clear a newer lease.
    pub fn finish_locked(&mut self, device: &str, nonce: Option<&[u8]>) -> bool {
        if let Some((target, active)) = &self.locked {
            if target != device || nonce != Some(active.as_slice()) {
                return false;
            }
            self.locked = None;
        }
        true
    }

    pub fn new(embedded: bool, self_id: Option<String>) -> Self {
        Self {
            send_recoveries: HashMap::new(),
            admitted: HashMap::new(),
            pending_drafts: HashMap::new(),
            chat_calls: HashMap::new(),
            chat_call_epoch: 0,
            desktop_update: app::DesktopUpdateView {
                supported: !embedded && cfg!(any(target_os = "macos", target_os = "windows")),
                status: "idle".into(),
                can_check: true,
                ..Default::default()
            },
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            update_candidate: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            update_prepared: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            update_lease: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            auto_update: Default::default(),
            desktop_restart_required: false,
            desktop_accessibility_granted: false,
            desktop_permissions: None,
            desktop_setup_dismissed: false,
            desktop_setup_error: String::new(),
            browser: app::BrowserView::default(),
            manual_devices: HashMap::new(),
            known_hosts: HashMap::new(),
            manual_busy: Default::default(),
            blackout_pending: HashMap::new(),
            manual_watches: HashMap::new(),
            locked_use_auth: None,
            embedded,
            self_id: self_id.unwrap_or_default(),
            cover_shown: None,
            screen: Screen::Onboarding,
            stack: Vec::new(),
            toasts: Vec::new(),
            next_toast: 1,
            busy: 0,
            self_info: None,
            network: None,
            pending: Vec::new(),
            policy: None,
            application_access_draft: None,
            receiver_draft: None,
            receiver_revision: 0,
            orca_separate_history: false,
            selected: String::new(),
            invite: None,
            join: app::JoinView {
                phase: "idle".into(),
                message: String::new(),
            },
            agents: app::AgentsView::default(),
            new_session: Default::default(),
            report: None,
            report_seq: 0,
            agents_epoch: 0,
            dot_open_epoch: 0,
            agents_search_epoch: 0,
            agents_search: None,
            agents_search_sessions: Vec::new(),
            agents_search_pending: 0,
            agents_search_cursors: HashMap::new(),
            agent_disclosures: HashMap::new(),
            agent_catalog_groups: Vec::new(),
            agent_catalog_limits: HashMap::new(),
            agent_catalog_pending: HashMap::new(),
            agent_catalog_pages: Vec::new(),
            agent_organizing: Default::default(),
            agent_ending: Default::default(),
            catalog_watches: HashMap::new(),
            menu: crate::update::menu_bar::Menu::new(embedded),
            menu_watches: HashMap::new(),
            menu_sessions: BTreeMap::new(),
            menu_epoch: 0,
            desk: Default::default(),
            monitors: Default::default(),
            settings_section: None,
            agents_pending: HashSet::new(),
            multica: v1::MulticaStatus::default(),
            multica_page: v1::MulticaPage::default(),
            multica_query: v1::MulticaBrowseRequest::default(),
            multica_generation: 0,
            multica_selected: String::new(),
            multica_targets: HashMap::new(),
            multica_service: v1::MulticaService::default(),
            multica_discovery: None,
            multica_probing: false,
            multica_discovery_epoch: 0,
            multica_mutation_busy: false,
            multica_mutation_message: String::new(),
            multica_mutation_result: 0,
            multica_mutation_applied: false,
            multica_mutation_uncertain: false,
            ax_agent: v1::AxAgentStatus::default(),
            ax_agent_gateway_asked: false,
            file_guard: Default::default(),
            translation: Default::default(),
            work_display: crate::update::default_work_display(),
            group_preview: None,
            voice_input: v1::VoiceInputStatus::default(),
            voice_runtime: Default::default(),
            agents_errors: BTreeMap::new(),
            chat: None,
            desktop_chats: app::DesktopChatsView::default(),
            desktop_chats_view: 0,
            desktop_chats_load: 0,
            desktop_chat_retry: None,
            terminals: app::TerminalsView::default(),
            terminals_epoch: 0,
            terminals_pending: 0,
            terminal: None,
            terminal_creation: None,
            session_terminal: SessionTerminalState::default(),
            code: Default::default(),
            files_revision: 0,
            files: None,
            file_revision: 0,
            file: None,
            git_revision: 0,
            git: None,
            presence: None,
            locked: None,
            effects: HashMap::new(),
            alerts: Default::default(),
            last_network_activation: None,
            next_effect: 1,
            next_op: 1,
            device_watch: None,
            desktop_preferences: Default::default(),
            app_update: Default::default(),
            remote_selected: String::new(),
            desktop_session: None,
            foreground: true,
        }
    }

    /// Only a real missing -> granted transition requires a restart. Initial
    /// granted observations after relaunch must not create a restart loop.
    pub fn observe_desktop_permissions(&mut self, device: &v1::DeviceState) {
        if self.embedded {
            return;
        }
        let mut now = [
            match device.accessibility.as_str() {
                "granted" => Some(true),
                "missing" => Some(false),
                _ => None,
            },
            match device.locked_use_setup.as_str() {
                "ready" => Some(true),
                "needs_installation" => Some(false),
                _ => None,
            },
            match device.iterm2_automation.as_str() {
                "granted" => Some(true),
                "missing" => Some(false),
                _ => None,
            },
        ];
        if let Some(before) = self.desktop_permissions {
            let granted: Vec<bool> = before
                .iter()
                .zip(now)
                .map(|(old, new)| *old == Some(false) && new == Some(true))
                .collect();
            if granted.iter().any(|g| *g) {
                self.desktop_restart_required = true;
            }
            // Only Accessibility reopens a page the owner closed; the other
            // grants wait in it for when the owner opens it (ADR 0018).
            if granted[0] {
                self.desktop_accessibility_granted = true;
                self.desktop_setup_dismissed = false;
            }
            for (value, previous) in now.iter_mut().zip(before) {
                if value.is_none() {
                    *value = previous;
                }
            }
        }
        self.desktop_permissions = Some(now);
    }

    pub fn can_restart_desktop(&self) -> bool {
        self.can_update_unattended()
            && self
                .self_info
                .as_ref()
                .and_then(|i| i.state.as_ref())
                .is_some_and(|s| !s.locked)
    }

    /// The restart guards without the screen-lock condition: an unattended
    /// update may restart Muster behind a locked screen, never under the
    /// privacy cover or during a send, terminal or Locked Use.
    pub fn can_update_unattended(&self) -> bool {
        !self.embedded
            && self.desktop_session.is_none()
            && !self.file_guard.has_unsaved_document()
            && self.busy == 0
            && self.presence.is_none()
            && self.locked.is_none()
            && self.terminal.is_none()
            && !self
                .chat
                .as_ref()
                .is_some_and(|c| c.sending || !c.responding_interaction.is_empty())
            && self
                .self_info
                .as_ref()
                .and_then(|i| i.state.as_ref())
                .is_some_and(|s| !s.covered)
    }

    pub fn has_network(&self) -> bool {
        self.network.as_ref().is_some_and(|n| n.has_network)
    }

    pub fn can_invite(&self) -> bool {
        self.network.as_ref().is_some_and(|n| {
            n.has_network && n.members.iter().any(|m| m.is_self && m.role == "admin")
        })
    }

    pub fn is_self(&self, device: &str) -> bool {
        device.is_empty() || device == self.self_id
    }

    /// A member the daemon reports offline (the relay's word) or
    /// unreachable (its bounded reconnects failed): not polled, and its
    /// sessions are not shown. Its cached sessions stay on disk.
    pub fn offline(&self, device: &str) -> bool {
        self.network.as_ref().is_some_and(|n| {
            n.members
                .iter()
                .any(|m| m.device_id == device && member_offline(m))
        })
    }

    /// Desktops and servers worth asking: not known to be offline.
    pub fn reachable_service_devices(&self) -> Vec<v1::MemberView> {
        self.service_devices()
            .into_iter()
            .filter(|m| !member_offline(m))
            .collect()
    }

    pub fn service_devices(&self) -> Vec<v1::MemberView> {
        self.network
            .as_ref()
            .map(|n| {
                n.members
                    .iter()
                    .filter(|m| matches!(m.kind.as_str(), "desktop" | "server"))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The device the agent/terminal screens act on.
    pub fn target(&self) -> String {
        if self.selected.is_empty() {
            self.self_id.clone()
        } else {
            self.selected.clone()
        }
    }

    /// This desktop's cover, as its daemon reports it.
    pub fn covered(&self) -> bool {
        self.self_info
            .as_ref()
            .and_then(|i| i.state.as_ref())
            .is_some_and(|s| s.covered)
    }

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        let id = self.next_toast;
        self.next_toast += 1;
        self.toasts.push(app::Toast {
            id: id.to_string(),
            text: text.into(),
            error,
        });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
    }

    pub fn detach_session_terminal(&mut self) {
        self.terminal_creation = None;
        self.session_terminal.epoch += 1;
        self.session_terminal.busy = false;
        self.session_terminal.error.clear();
        if self.session_terminal.active {
            self.terminal = None;
        }
        self.session_terminal.active = false;
    }

    pub fn go(&mut self, screen: Screen) {
        if screen != Screen::Chat {
            self.detach_session_terminal();
        }
        let screen = if screen == Screen::Home {
            Screen::Agents
        } else {
            screen
        };
        if self.screen != screen {
            self.application_access_draft = None;
            self.terminal_creation = None;
            self.stack.push(self.screen);
            if self.stack.len() > 16 {
                self.stack.remove(0);
            }
            self.screen = screen;
        }
    }

    pub fn can_go_back(&self) -> bool {
        !matches!(
            self.screen,
            Screen::Onboarding
                | Screen::Home
                | Screen::Agents
                | Screen::Terminals
                | Screen::Remote
                | Screen::DesktopChats
                | Screen::Multica
        )
    }

    /// The native navigation stack stops at the current workspace root.
    /// Includes Back's fallback root and normalizes the legacy Home screen.
    pub fn navigation_path(&self) -> Vec<i32> {
        let mut path = vec![self.screen as i32];
        if !self.can_go_back() {
            return path;
        }
        for screen in self.stack.iter().rev().copied() {
            let screen = if screen == Screen::Home {
                Screen::Agents
            } else {
                screen
            };
            path.push(screen as i32);
            if matches!(
                screen,
                Screen::Onboarding
                    | Screen::Agents
                    | Screen::Terminals
                    | Screen::Remote
                    | Screen::DesktopChats
                    | Screen::Multica
            ) {
                path.reverse();
                return path;
            }
        }
        path.push(if self.has_network() {
            Screen::Agents
        } else {
            Screen::Onboarding
        } as i32);
        path.reverse();
        path
    }

    /// The tab the screen belongs to: the nearest root below it.
    pub fn workspace(&self) -> Screen {
        std::iter::once(self.screen)
            .chain(self.stack.iter().rev().copied())
            .find(|s| {
                matches!(
                    s,
                    Screen::Multica
                        | Screen::Remote
                        | Screen::DesktopChats
                        | Screen::Agents
                        | Screen::Terminals
                        | Screen::Home
                )
            })
            .map(|s| if s == Screen::Home { Screen::Agents } else { s })
            .unwrap_or(Screen::Agents)
    }

    /// Whether `screen` is shown or lies under the shown screen.
    pub fn on_path(&self, screen: Screen) -> bool {
        self.screen == screen || self.stack.contains(&screen)
    }

    pub fn back(&mut self) {
        self.detach_session_terminal();
        if !self.can_go_back() {
            return;
        }
        self.application_access_draft = None;
        if self.screen == Screen::File && self.file.as_ref().is_some_and(|f| f.transcript_image) {
            self.file = None;
        }
        match self.stack.pop() {
            Some(previous) => {
                self.screen = if previous == Screen::Home {
                    Screen::Agents
                } else {
                    previous
                }
            }
            None => {
                self.screen = if self.has_network() {
                    Screen::Agents
                } else {
                    Screen::Onboarding
                }
            }
        }
    }

    pub fn op_id(&mut self) -> String {
        let n = self.next_op;
        self.next_op += 1;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("app-{nanos}-{n}")
    }

    pub fn new_watch(&self) -> (Watch, CancellationToken) {
        let token = CancellationToken::new();
        (
            Watch {
                token: token.clone(),
            },
            token,
        )
    }

    /// The device and session the open chat acts on.
    pub fn chat_target(&self) -> Option<(String, String)> {
        self.chat
            .as_ref()
            .map(|chat| (chat.device.clone(), chat.session.id.clone()))
    }

    pub fn cancel_all(&mut self) {
        self.translation = Default::default();
        self.desktop_session = None;
        self.detach_session_terminal();
        self.manual_watches.clear();
        self.catalog_watches.clear();
        self.menu_watches.clear();
        self.desk.stop();
        self.monitors.stop();
        self.terminal_creation = None;
        self.device_watch = None;
        self.chat = None;
        self.terminal = None;
        self.files = None;
        self.file = None;
        self.git = None;
    }
}

#[cfg(test)]
mod locked_tests {
    use super::*;

    #[test]
    fn late_completion_preserves_new_lease_and_its_expiry_cancellation() {
        let mut state = State::new(true, None);
        state.locked = Some(("mac".into(), vec![2; 32]));
        assert!(!state.finish_locked("mac", Some(&[1; 32])));
        assert!(!state.finish_locked("mac", None));
        assert!(!state.finish_locked("another-mac", Some(&[2; 32])));
        assert_eq!(state.locked.as_ref().unwrap().1, vec![2; 32]);
        assert!(state.finish_locked("mac", Some(&[2; 32])));
        assert!(state.locked.is_none());
    }
}

#[cfg(test)]
mod desktop_restart_tests {
    use super::*;
    #[test]
    fn authorization_transition_requires_restart_but_initial_grants_do_not() {
        let mut state = State::new(false, None);
        let mut device = v1::DeviceState {
            accessibility: "granted".into(),
            locked_use_setup: "checking".into(),
            ..Default::default()
        };
        state.observe_desktop_permissions(&device);
        device.locked_use_setup = "ready".into();
        state.observe_desktop_permissions(&device);
        assert!(!state.desktop_restart_required);
        device.accessibility = "missing".into();
        state.observe_desktop_permissions(&device);
        device.accessibility = "".into(); // temporary unknown must not erase missing
        state.observe_desktop_permissions(&device);
        state.desktop_setup_dismissed = true;
        device.accessibility = "granted".into();
        state.observe_desktop_permissions(&device);
        assert!(state.desktop_restart_required);
        assert!(state.desktop_accessibility_granted);
        assert!(!state.desktop_setup_dismissed);
        let mut relaunched = State::new(false, None);
        relaunched.observe_desktop_permissions(&device);
        assert!(!relaunched.desktop_restart_required);
        assert!(!relaunched.desktop_accessibility_granted);
    }

    /// Another grant landing still asks for a restart, but leaves a page
    /// the owner closed closed: Accessibility is already granted.
    #[test]
    fn only_an_accessibility_grant_reopens_the_setup_page() {
        let mut state = State::new(false, None);
        let mut device = v1::DeviceState {
            accessibility: "granted".into(),
            locked_use_setup: "needs_installation".into(),
            iterm2_automation: "missing".into(),
            ..Default::default()
        };
        state.observe_desktop_permissions(&device);
        state.desktop_setup_dismissed = true;
        device.locked_use_setup = "ready".into();
        device.iterm2_automation = "granted".into();
        state.observe_desktop_permissions(&device);
        assert!(state.desktop_restart_required);
        assert!(!state.desktop_accessibility_granted);
        assert!(state.desktop_setup_dismissed);
    }
    #[test]
    fn restart_is_blocked_during_locked_use_or_operations() {
        let mut state = State::new(false, None);
        state.self_info = Some(v1::DeviceInfo {
            state: Some(v1::DeviceState::default()),
            ..Default::default()
        });
        assert!(state.can_restart_desktop());
        state.busy = 1;
        assert!(!state.can_restart_desktop());
        state.busy = 0;
        state.locked = Some(("local".into(), vec![1]));
        assert!(!state.can_restart_desktop());
    }
}

/// Offline or unreachable per the daemon's presence (muster_net::presence).
pub fn member_offline(member: &v1::MemberView) -> bool {
    matches!(member.presence.as_str(), "offline" | "unreachable")
}
