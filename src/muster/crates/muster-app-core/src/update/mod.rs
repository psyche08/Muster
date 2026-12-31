//! The reducer: intents and task results change the state; tasks do the
//! I/O and report back as messages. Nothing here touches the shell except
//! through effects.
//!
//! `intent` and `msg` below name every variant, so the compiler still checks
//! that each is handled; the handlers live with their domain: `network`,
//! `operations` (presence and Locked Use), `agents`, `desktop_chats`,
//! `files`, `terminals`, and `shell` (effect results and lifecycle).

use crate::daemon_text::Shown;
use std::sync::Arc;
use std::time::Duration;

use muster_core::locked_use::CancelReason;
use muster_i18n::t;
use muster_proto::Message as _;
use muster_proto::app::{self, Screen, intent::It};
use muster_proto::v1::{self, request::Req, response::Resp};
use muster_rpc::Client;
use muster_terminal::grid::Grid;
use muster_terminal::ssh;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::chat_hosts;
use crate::state::{
    Chat, ChatRetry, EffectKind, PendingPresence, SshCommand, State, Terminal, TerminalKind,
};
use crate::{Ctx, Error, Loop};

pub(crate) mod admitted;
mod agents;
mod app_update;
mod approval_cards;
mod ax_agent;
mod catalog;
mod cli;
pub(crate) mod code_runs;
pub(crate) mod desk;
mod desktop_chats;
pub(crate) mod desktop_session;
pub(crate) mod device_blackout;
mod end_process;
pub(crate) mod file_guard;
mod files;
pub(crate) mod handoff;
pub(crate) mod manual_locked_use;
pub(crate) mod menu_bar;
pub(crate) mod monitors;
pub(crate) mod multica;
pub(crate) mod native_create;
mod network;
pub(crate) mod new_session;
mod operations;
pub(crate) mod receiver;
mod remote_type;
pub(crate) mod report;
mod send_recovery;
mod settings;
mod shell;
mod side_chat;
pub(crate) mod terminal_history;
pub(crate) mod terminal_mouse;
pub(crate) mod terminal_paste;
mod terminals;
#[cfg(test)]
mod tests;
pub(crate) mod translation;
pub(crate) mod voice;

pub(crate) use agents::flush_chat_cache;
use agents::*;
use desktop_chats::*;
use files::*;
use network::*;
use operations::*;
use settings::open as open_settings;
use shell::*;
pub use shell::{effect_result, lifecycle};
use terminals::*;

/// What tasks report back.
pub enum Msg {
    Handoff(Box<handoff::Completion>),
    DesktopFrame(u64, std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>),
    DesktopProgress(u64, v1::DesktopSessionProgress),
    DesktopFinished(u64, Result<(), Error>),
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    UpdateChecked(Result<Option<crate::desktop_update::Candidate>, String>),
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    UpdateDownloaded(Result<crate::desktop_update::Prepared, String>),
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    UpdateApplied(Result<(), String>),
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    UpdateLease(Result<crate::desktop_update::Lease, crate::desktop_update::LeaseError>),
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    UpdateTick(u64),
    /// Whether this PC takes test versions, after a change (ADR 0021).
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    TestUpdates(Result<bool, String>),
    /// The phone download page's published build (ADR 0021).
    AppUpdateChecked(Result<crate::app_update::Release, String>),
    BrowserStatus {
        device: String,
        result: Result<v1::BrowserStatus, Error>,
    },
    BrowserResult {
        device: String,
        result: Result<v1::OpResult, Error>,
    },
    ManualDevice(String, Result<v1::DeviceInfo, Error>),
    ManualDone(String, Result<(), Error>),
    Info(Result<v1::DeviceInfo, Error>),
    Network(v1::NetworkStatus),
    DeviceState(v1::DeviceState),
    Pending(Vec<v1::PendingJoin>),
    Policy(Result<v1::Policy, Error>),
    ReceiverCheck(u64, Result<v1::Policy, Error>),
    Invite(Result<v1::InviteText, Error>),
    JoinProgress(String, String),
    JoinDone(Result<v1::NetworkStatus, Error>),
    Done {
        what: &'static str,
        result: Result<Option<v1::NetworkStatus>, Error>,
    },
    /// A problem report prepared for review (ADR 0022).
    ReportPrepared {
        seq: u64,
        device: String,
        result: Result<v1::ReportPrepared, Error>,
    },
    /// A problem report filed, or why not (ADR 0022).
    ReportFiled {
        seq: u64,
        result: Result<v1::ReportFiled, Error>,
    },
    NewSessionPlaces {
        seq: u64,
        result: Result<new_session::SessionPlaces, Error>,
    },
    /// A folder listing for the new-session form (ADR 0020).
    NewSessionListed {
        seq: u64,
        device: String,
        result: Result<v1::DirectoryList, Error>,
    },
    OrcaCreated {
        auto_translation: Option<bool>,
        network: Option<String>,
        device: String,
        result: Result<v1::AgentSession, Error>,
    },
    /// The session a desktop creation made, as its Mac lists it.
    NativeCreated {
        network: Option<String>,
        device: String,
        result: Result<v1::AgentSession, Error>,
    },
    SideAnswer {
        token: String,
        device: String,
        origin: String,
        draft_id: String,
        draft: Option<app::ChatDraft>,
        result: Result<v1::AgentSession, Error>,
    },
    SendRecovered {
        device: String,
        key: String,
        pending: app::PendingAgentSend,
        result: Result<v1::OpResult, Error>,
    },
    OpDone {
        what: &'static str,
        device: String,
        locked_nonce: Option<Vec<u8>>,
        response_origin: Option<(String, String)>,
        result: Result<v1::OpResult, Error>,
    },
    RefreshApprovals {
        token: CancellationToken,
        device: String,
        session: String,
    },
    ApprovalsRefreshed {
        token: CancellationToken,
        device: String,
        session: String,
        error: Option<String>,
    },
    ChatControl {
        epoch: u64,
        device: String,
        provider: String,
        request: Req,
        reply: tokio::sync::oneshot::Sender<Result<Resp, Error>>,
    },
    ChatControlReply {
        device: String,
        id: String,
        nonce: Option<Vec<u8>>,
        result: Result<Resp, Error>,
    },
    LockedExpired(Vec<u8>),
    /// A background call with nothing to apply.
    Ignored,
    PresenceNeeded {
        response_origin: Option<(String, String)>,
        what: &'static str,
        device: String,
        call_id: u64,
        request: Box<Req>,
        message: Vec<u8>,
    },
    Multica(Result<v1::MulticaStatus, Error>),
    /// An AX agent request's answer, and after a failed change the
    /// settings as musterd then holds them.
    AxAgent(Result<v1::AxAgentStatus, Error>, Option<v1::AxAgentStatus>),
    /// Time to ask the file protection extension again (ADR 0023).
    FileGuardPoll,
    TranslationOutput(translation::output::Event),
    DeviceTranslation(
        app::DeviceTranslation,
        tokio::sync::oneshot::Sender<app::EffectResult>,
    ),
    Gateway(translation::Job, Result<v1::LlmReply, Error>),
    VoiceInput(Result<v1::VoiceInputStatus, Error>),
    Transcript {
        device: String,
        session: String,
        id: String,
        result: Result<String, Error>,
    },
    MulticaProgress(v1::MulticaInstallation),
    MulticaPage {
        generation: u64,
        result: Result<v1::MulticaPage, Error>,
    },
    DiagnosticsUploaded {
        name: String,
        result: Result<String, Error>,
    },
    AgentSearch {
        epoch: u64,
        device: String,
        result: Result<v1::AgentSessionPage, Error>,
    },
    Organized {
        key: String,
        /// Archived in the daemon's own catalog rather than the native app.
        muster: bool,
        result: Result<Resp, Error>,
    },
    CatalogMore {
        epoch: u64,
        device: String,
        display: String,
        group: v1::AgentCatalogGroup,
        result: Result<v1::AgentSessionPage, Error>,
    },
    Agents {
        epoch: u64,
        device: String,
        result: Result<v1::AgentSessionPage, Error>,
    },
    /// Sharing's status from the desk watch `epoch` (ADR 0017).
    Desk {
        epoch: u64,
        status: Box<v1::DeskStatus>,
    },
    /// The desk watch `epoch` ended, however it ended.
    DeskWatchEnded {
        epoch: u64,
    },
    /// Time to reopen the desk watch, if `retry` is still the pending one.
    DeskWatchRetry {
        retry: u64,
    },
    /// A desk write's answer; `quit` is a Pause Sharing and Quit id, or 0.
    DeskAnswer {
        op: &'static str,
        quit: u64,
        result: Result<Box<v1::DeskStatus>, Error>,
    },
    /// This Mac's displays from the monitors watch `epoch` (ADR 0017).
    Monitors {
        epoch: u64,
        status: Box<v1::MonitorsStatus>,
    },
    /// The monitors watch `epoch` ended, however it ended; `unavailable`
    /// when musterd controls no display brightness.
    MonitorsWatchEnded {
        epoch: u64,
        unavailable: bool,
    },
    /// Time to reopen the monitors watch, if `retry` is still the pending one.
    MonitorsWatchRetry {
        retry: u64,
    },
    /// A monitors request's answer, for the display `uuid` ("" for none).
    MonitorsAnswer {
        op: &'static str,
        uuid: String,
        result: Result<Box<v1::MonitorsStatus>, Error>,
    },
    /// An arrangement Apply's answer for draft `draft`; `conflict` when
    /// musterd refused it because the layout changed (archived ADR 0436 §10).
    DeskApplied {
        draft: u64,
        conflict: bool,
        result: Result<Box<v1::DeskStatus>, Error>,
    },
    MenuSubscriptions {
        epoch: u64,
        windows: Vec<app::SubscriptionWindow>,
    },
    /// The menu bar's ambient feed (ADR 0017): its own path, so a reload of
    /// the main list never drops it. `menu_epoch` names the feed watch.
    MenuCatalog {
        device: String,
        menu_epoch: u64,
        update: CatalogUpdate,
    },
    ChatCache {
        preview: bool,
        token: CancellationToken,
        device: String,
        session: String,
        provider: String,
        page: v1::AgentMessagePage,
    },
    Chat {
        token: CancellationToken,
        device: String,
        session: String,
        earlier: bool,
        reset: bool,
        /// The page came from a server that pages outlines (ADR 0010).
        outline: bool,
        result: Result<(Vec<v1::AgentMessage>, bool), Error>,
    },
    /// A work record's records, loaded when its Worked group was expanded.
    ChatWork {
        token: CancellationToken,
        device: String,
        session: String,
        work: String,
        result: Result<(Vec<v1::AgentMessage>, u32), Error>,
    },
    DesktopChats {
        load: u64,
        result: Result<PickedHost, Error>,
    },
    Dots {
        epoch: u64,
        device: String,
        rows: Vec<v1::AgentSession>,
    },
    DotOpened {
        view: u64,
        device: String,
        result: Box<Result<v1::AgentSession, Error>>,
    },
    DesktopChatOpened {
        view: u64,
        device: String,
        /// What to retry on another Mac if this one was busy.
        retry: Option<ChatRetry>,
        result: Result<v1::AgentSession, Error>,
    },
    Completion {
        device: String,
        session: String,
        turn: u64,
        result: Result<String, Error>,
    },
    ChatOptions {
        device: String,
        session: String,
        result: Result<v1::AgentChatOptions, Error>,
    },
    AgentLoadStarted {
        token: CancellationToken,
        device: String,
        session: String,
        trace: crate::session_diagnostics::Trace,
    },
    AgentStreamStarted {
        token: CancellationToken,
        device: String,
        session: String,
        provider: String,
    },
    MulticaTick,
    MulticaMutation {
        app_session: bool,
        workspace: String,
        query: v1::MulticaBrowseRequest,
        result: Result<v1::OpResult, Error>,
    },
    MulticaServices {
        epoch: u64,
        results: Vec<(String, String, Result<v1::MulticaService, Error>)>,
    },
    MulticaServiceSaved(Result<v1::MulticaService, Error>),
    AgentUnavailable {
        epoch: u64,
        device: String,
        sessions: Vec<String>,
    },
    AgentEvent {
        token: CancellationToken,
        device: String,
        session: String,
        event: Box<v1::agent_event::Ev>,
    },
    WatchEnded {
        what: &'static str,
        device: String,
        session: String,
        error: Option<String>,
    },
    Terminals {
        epoch: u64,
        device: String,
        result: Result<v1::TerminalSessionList, Error>,
    },
    CodeTick,
    CodeHistoryUnsupported(String),
    CodeStarted {
        prepared: Box<code_runs::Prepared>,
        auto_return: bool,
        result: Result<String, Error>,
    },
    CodeRuns {
        device: String,
        session: String,
        provider: String,
        result: Result<Vec<v1::TerminalRun>, Error>,
    },
    SessionTerminalReady {
        epoch: u64,
        device: String,
        agent: String,
        result: Result<String, Error>,
    },
    TerminalCreated {
        device: String,
        op_id: String,
        attach_managed: bool,
        result: Result<v1::TerminalSession, Error>,
    },
    TerminalFrame {
        attach: CancellationToken,
        device: String,
        session: String,
        frame: v1::TerminalFrame,
    },
    TerminalHistory {
        token: u64,
        result: Result<Vec<v1::TerminalLine>, Error>,
    },
    /// The locked Mac shows this terminal only inside a terminal session.
    TerminalLocked {
        device: String,
        session: String,
    },
    TerminalLeaseOpened {
        device: String,
        session: String,
    },
    TerminalLeaseEnded {
        device: String,
        session: String,
        error: String,
    },
    SshConnected {
        session: String,
        key_type: String,
        fingerprint: String,
    },
    SshOutput {
        session: String,
        bytes: Vec<u8>,
    },
    SshEnded {
        session: String,
        status: String,
    },
    Files {
        revision: u64,
        device: String,
        session: String,
        result: Result<v1::FileList, Error>,
    },
    File {
        revision: u64,
        device: String,
        session: String,
        path: String,
        result: Result<v1::FileContent, Error>,
    },
    Git {
        revision: u64,
        device: String,
        session: String,
        result: Result<v1::GitLog, Error>,
    },
}

// ------------------------------------------------------------- helpers

fn loop_message(msg: Msg) -> Loop {
    Loop::Msg(Box::new(msg))
}

fn spawn<F>(ctx: &Ctx, fut: F)
where
    F: std::future::Future<Output = Msg> + Send + 'static,
{
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        let msg = fut.await;
        let _ = tx.send(loop_message(msg));
    });
}

async fn unary(client: &Client, req: Req) -> Result<Resp, Error> {
    Ok(client.call(req).await?)
}

fn unexpected() -> Error {
    Error::Rpc("unexpected reply".into())
}

fn effect(state: &mut State, ctx: &Ctx, kind: EffectKind, ef: app::effect::Ef) -> u64 {
    let id = state.next_effect;
    state.next_effect += 1;
    state.effects.insert(id, kind);
    ctx.shell
        .on_effect(id, &app::Effect { ef: Some(ef) }.encode_to_vec());
    id
}

const WORK_DISPLAY: &str = "conversation-work-display";

pub(crate) fn default_merging() -> app::work_display::Merging {
    use app::work_display::Merge::SameType;
    app::work_display::Merging {
        commands: SameType as i32,
        searches: SameType as i32,
        reads: SameType as i32,
        tools: SameType as i32,
        ..Default::default()
    }
}

fn valid_merging(m: &app::work_display::Merging) -> bool {
    use app::work_display::Merge;
    [m.commands, m.searches, m.reads, m.tools]
        .into_iter()
        .all(|v| Merge::try_from(v).is_ok())
        && [m.reasoning, m.updates]
            .into_iter()
            .all(|v| Merge::try_from(v).is_ok_and(|v| v != Merge::SameType))
}

pub(crate) fn default_rows() -> app::work_display::Rows {
    use app::work_display::Presentation::*;
    app::work_display::Rows {
        prompts: Direct as i32,
        replies: Direct as i32,
        reasoning: Direct as i32,
        commands: Collapsed as i32,
        searches: Collapsed as i32,
        reads: Expanded as i32,
        tools: Collapsed as i32,
        merging: Some(default_merging()),
    }
}

fn valid_rows(r: &app::work_display::Rows) -> bool {
    use app::work_display::Presentation::*;
    [
        r.prompts(),
        r.replies(),
        r.reasoning(),
        r.commands(),
        r.searches(),
        r.reads(),
        r.tools(),
    ]
    .iter()
    .all(|v| matches!(v, Direct | Expanded | Collapsed))
}

pub(crate) fn default_work_display() -> app::WorkDisplay {
    app::WorkDisplay {
        rows: Some(default_rows()),
        groups: crate::merge_groups::defaults(),
        ..Default::default()
    }
}

fn valid_work_style(completed: bool, style: app::work_display::Style) -> bool {
    use app::work_display::Style::*;
    match style {
        LatestStep | StepList => !completed,
        OneLine | ChangesAndChecks => completed,
        ShowAll | CollapseCommands | FinalOnly | Issues => true,
    }
}

fn read_work_display(ctx: &Ctx) -> app::WorkDisplay {
    let defaults = default_work_display();
    let mut display = ctx
        .cache
        .get::<app::WorkDisplay>(WORK_DISPLAY)
        .unwrap_or_else(default_work_display);
    for (completed, value, default) in [
        (true, &mut display.worked, defaults.worked),
        (false, &mut display.working, defaults.working),
    ] {
        if !app::work_display::Style::try_from(*value).is_ok_and(|s| valid_work_style(completed, s))
        {
            *value = default;
        }
    }
    let mut rows = display.rows.filter(valid_rows).unwrap_or_else(default_rows);
    rows.merging = Some(
        rows.merging
            .filter(valid_merging)
            .unwrap_or_else(default_merging),
    );
    display.rows = Some(rows);
    crate::merge_groups::restore(&mut display);
    display
}

fn set_work_display(state: &mut State, ctx: &Ctx, edit: app::SetWorkDisplay) {
    let mut next = state.work_display.clone();
    if let Some(group) = edit.group {
        let preview = crate::merge_groups::edit(&mut next, group);
        if edit.preview || !preview.error.is_empty() {
            state.group_preview = Some(preview);
            return;
        }
        state.group_preview = None;
    } else if edit.preview {
        state.group_preview = None;
        return;
    } else if let Some(mut rows) = edit.rows {
        if !valid_rows(&rows)
            || rows.merging.is_some_and(|m| {
                !valid_merging(&m) || !crate::merge_groups::valid_targets(&next.groups, m)
            })
        {
            return;
        }
        rows.merging = rows
            .merging
            .or_else(|| next.rows.and_then(|saved| saved.merging));
        next.rows = Some(rows);
    } else {
        let Ok(style) = app::work_display::Style::try_from(edit.style) else {
            return;
        };
        if !valid_work_style(edit.completed, style) {
            return;
        }
        if edit.completed {
            next.set_worked(style);
        } else {
            next.set_working(style);
        }
    }
    if ctx.cache.put_durable(WORK_DISPLAY.into(), &next).is_err() {
        state.toast(t!(timeline::DISPLAY_NOT_SAVED), true);
    }
    state.work_display = next;
}

pub fn init(state: &mut State, ctx: &Ctx) {
    #[cfg(target_os = "macos")]
    if !state.embedded && ctx.shell.file_guard_documents_only() {
        state.file_guard = file_guard::FileGuard::documents();
    }
    #[cfg(any(target_os = "macos", windows))]
    network::init_desktop_updates(state, ctx);
    state.work_display = read_work_display(ctx);
    state.translation.preferences = ctx.cache.get(translation::PREFERENCES).unwrap_or_default();
    activate_network(state, ctx);
    load_basics(state, ctx);
    multica::request(state, ctx, v1::MulticaRequest::default());
    multica::start_discovery(state, ctx);
    ax_agent::request(state, ctx, v1::AxAgentRequest::default());
    translation::configure(state, ctx, None, None);
    voice::request(state, ctx, v1::VoiceInputRequest::default());
    app_update::launch(state, ctx);
}

// ------------------------------------------------------------- intents

pub fn intent(state: &mut State, ctx: &Ctx, intent: app::Intent) {
    let Some(mut it) = intent.it else { return };
    if let It::ComposerAction(snapshot) = it {
        let Some(action) = snapshot.action.and_then(|a| a.it) else {
            return;
        };
        if matches!(action, It::ComposerAction(_)) {
            return;
        }
        if matches!(&action, It::SideChatAction(a) if a.end)
            && !side_chat::confirmed_child_is_open(state, snapshot.draft.as_ref())
        {
            return;
        }
        if let It::AgentHandoff(handoff) = action {
            if let Some(draft) = snapshot.draft {
                handoff::start(state, ctx, handoff, draft);
            }
            return;
        }
        // A recording belongs to the conversation it was made in; the open one
        // may have changed since the shell last drew it.
        if matches!(action, It::VoiceTranscribe(_))
            && let Some(draft) = &snapshot.draft
            && state.chat.as_ref().is_none_or(|c| c.draft.key != draft.key)
        {
            return;
        }
        let durable = crate::drafts::saves_before(&action);
        if durable || matches!(action, It::AgentSend(_)) {
            if let Some(draft) = snapshot.draft {
                if !capture_composer(state, ctx, draft, durable) {
                    return;
                }
            }
        }
        it = action;
    }
    if crate::drafts::saves_before(&it) {
        state.chat_call_epoch += 1;
        if !state.chat_calls.is_empty() {
            cancel_locked(state, ctx, CancelReason::User);
        }
    }
    match it {
        It::SessionViewApplied(ack) => {
            if let Some(trace) = state.chat.as_ref().and_then(|c| c.load_trace.as_ref()) {
                trace.native(&ack);
            }
        }
        It::AgentHandoff(_) => {} // A current composer snapshot is required.
        It::ComposerAction(_) => unreachable!("nested composer action rejected"),
        It::OpenBrowser(open) => network::intent_open_browser(state, ctx, open),
        It::BrowserSetup(r) => browser_setup(state, ctx, r.install),
        It::BrowserRun(r) => network::intent_browser_run(state, ctx, r),
        It::MulticaSelect(request) => multica::select(state, ctx, request.device_id),
        It::MulticaService(request) => multica::service_request(state, ctx, request),
        It::MulticaBrowse(request) => multica::browse(state, ctx, request),
        It::MulticaMutation(request) => multica::mutate(state, ctx, request),
        It::MulticaMutationAcknowledge(ack) => {
            if ack && !state.multica_mutation_busy {
                state.multica_mutation_uncertain = false;
                state.multica_mutation_message.clear();
            }
        }
        It::Multica(request) => multica::request(state, ctx, request),
        It::AxAgent(request) => ax_agent::request(state, ctx, request),
        It::FileGuard(action) => file_guard::intent(state, ctx, action),
        // Display only: every later render uses it (ADR 0018).
        It::SetLocale(tag) => muster_i18n::set_locale(muster_i18n::Locale::from_tag(&tag)),
        It::GatewaySettings(edit) => translation::configure(state, ctx, Some(edit), None),
        It::TranslationPreferences(prefs) => translation::preferences(state, ctx, prefs),
        It::TranslationPreferenceChange(edit) => translation::change_preference(state, ctx, edit),
        It::TranslationAction(action) => translation::action(state, ctx, action),
        It::SetWorkDisplay(edit) => set_work_display(state, ctx, edit),
        It::VoiceInput(request) => voice::request(state, ctx, request),
        It::VoiceTranscribe(t) => voice::transcribe(state, ctx, t),
        It::Refresh(_) => intent_refresh(state, ctx),
        It::Navigate(n) => intent_navigate(state, ctx, n),
        It::UploadDiagnostics(u) => network::intent_upload_diagnostics(state, ctx, u),
        It::Dismiss(d) => state.toasts.retain(|t| t.id != d.toast_id),
        It::CreateNetwork(c) => network::intent_create_network(state, ctx, c),
        It::ShowInvite(i) => network::intent_show_invite(state, ctx, i),
        It::JoinNetwork(j) => network::intent_join_network(state, ctx, j),
        It::DecideJoin(d) => network::intent_decide_join(state, ctx, d),
        It::RemoveDevice(r) => network::intent_remove_device(state, ctx, r),
        It::RenameDevice(r) => {
            network::admin_request(state, ctx, "rename", String::new(), Req::NetworkRename(r))
        }
        It::SetMemberPresence(r) => network::admin_request(
            state,
            ctx,
            "Presence enrollment", // i18n: operation id (network::msg_done matches it)
            String::new(),
            Req::NetworkPresence(r),
        ),
        It::SetScopes(s) => network::intent_set_scopes(state, ctx, s),
        It::SetNetworkAccessMode(r) => network::intent_set_network_access_mode(state, ctx, r),
        It::EditApplicationAccess(edit) => network::edit_application_access(state, edit),
        It::SetOrcaSeparateHistory(enabled) => {
            #[cfg(target_os = "macos")]
            if !state.embedded
                && state.screen == app::Screen::Settings
                && let Some(home) = std::env::home_dir()
            {
                network::orca_history(state, &home, enabled);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = enabled;
        }
        It::SetPolicy(p) => network::intent_set_policy(state, ctx, p),
        It::Receiver(action) => receiver::action(state, ctx, action),
        It::SelectDevice(s) => network::intent_select_device(state, s),
        It::SetDeviceLockedUse(r) => manual_locked_use::set(state, ctx, r),
        It::CancelLockedUse(_) => {
            if state.locked.is_some() {
                cancel_locked(state, ctx, CancelReason::User);
            }
        }
        It::OrcaCreate(o) => cli::create(state, ctx, o, None),
        It::NativeCreate(c) => native_create::create(state, ctx, c),
        It::NewSessionSelect(s) => new_session::select(state, ctx, s),
        It::NewSessionBrowse(b) => new_session::browse(state, ctx, b),
        It::NewSessionCreate(c) => new_session::create(state, ctx, c),
        It::Report(a) => report::action(state, ctx, a),
        It::AppUpdateAction(a) => app_update::action(state, ctx, a),
        It::MenuPanel(p) => menu_bar::panel(state, ctx, p),
        It::MenuAction(a) => menu_bar::action(state, ctx, a),
        It::Desk(d) => desk::intent(state, ctx, d),
        It::OpenSettings(o) => {
            if let Some(preference) = state.locked_use_auth.as_mut() {
                preference.refresh();
            }
            open_settings(state, ctx, o)
        }
        It::Monitors(m) => monitors::intent(state, ctx, m),
        It::AgentCatalogAction(a) => catalog::intent(state, ctx, a),
        It::AgentOrganize(a) => catalog::organize(state, ctx, a),
        It::OpenAgents(o) => agents::intent_open_agents(state, ctx, o),
        It::OpenAgent(o) => agents::intent_open_agent(state, ctx, o),
        It::OpenDesktopChats(o) => open_desktop_chats(state, ctx, o.provider),
        It::DesktopChatOpen(o) => desktop_chat_open(state, ctx, o.chat, o.desktop, false),
        It::ChatOptionsLoad(_) => chat_options(state, ctx, None),
        It::SideChatAction(a) => side_chat::action(
            state,
            ctx,
            if a.end {
                v1::agent_side_question_request::Action::End
            } else {
                v1::agent_side_question_request::Action::Create
            },
            "",
            "",
            None,
        ),
        It::ComposerComplete(_) => desktop_chats::complete(state, ctx),
        It::ChatSetOptions(o) => desktop_chats::intent_chat_set_options(state, ctx, o),
        It::AgentSend(s) => agents::intent_agent_send(state, ctx, s),
        It::ResolveAgentSend(r) => send_recovery::resolve(state, ctx, r),
        It::AgentRespond(r) => agents::intent_agent_respond(state, ctx, r),
        It::AgentInterrupt(_) => agents::intent_agent_interrupt(state, ctx),
        It::AgentEndProcess(a) => end_process::intent(state, ctx, a),
        It::AgentLoadEarlier(load) => agents::intent_agent_load_earlier(state, ctx, load),
        It::AgentLoadWork(load) => agents::intent_agent_load_work(state, ctx, &load.block),
        It::OpenTerminals(r) => terminals::intent_open_terminals(state, ctx, r),
        It::OpenTerminal(o) => terminals::intent_open_terminal(state, ctx, o),
        It::TerminalKey(k) => terminals::intent_terminal_key(state, ctx, k),
        It::TerminalText(t) => terminal_input(state, ctx, t.text.into_bytes()),
        It::TerminalCommit(t) => terminal_paste::commit(state, ctx, t),
        It::TerminalPaste(p) => terminals::intent_terminal_paste(state, ctx, p),
        It::TerminalPasteAction(a) => terminal_paste::action(state, ctx, a),
        It::TerminalMouse(a) => terminal_mouse::action(state, ctx, a),
        It::TerminalHistory(a) => terminal_history::action(state, ctx, a),
        It::CodeAction(a) => code_runs::action(state, ctx, a),
        It::SessionTerminalAction(a) => terminals::session_terminal_action(state, ctx, a),
        It::TerminalCreate(c) => terminals::intent_terminal_create(state, ctx, c),
        It::TerminalResize(r) => terminals::intent_terminal_resize(state, ctx, r),
        It::OpenFiles(o) => open_files(state, ctx, o.path),
        It::OpenFile(o) => match o.image {
            Some(image) => files::open_image(state, ctx, image, o.preview),
            None => open_file(state, ctx, o.path),
        },
        It::OpenChange(o) => open_change(state, o),
        It::OpenFileLink(o) => files::intent_open_file_link(state, ctx, o),
        It::OpenGit(o) => open_git(state, ctx, o.diff_commit),
        It::SetBlackout(c) => device_blackout::set(state, ctx, c),
        It::SetRequireLockedUseAuth(required) => {
            if let Some(pref) = &mut state.locked_use_auth
                && let Err(error) = pref.set(required)
            {
                state.toast(
                    t!(update::LOCKED_USE_PREFERENCE_NOT_SAVED, error = error),
                    true,
                );
            }
        }
        It::SetCover(c) => network::intent_set_cover(state, ctx, c),
        It::DesktopUpdateAction(action) => {
            network::intent_desktop_update_action(state, ctx, action)
        }
        It::SetDesktopStreamSettings(settings) => {
            if state.screen == Screen::Remote && state.desktop_session.is_none() {
                if let Err(e) = state.desktop_preferences.save(settings) {
                    state.toast(e.shown(), true);
                }
            }
        }
        It::OpenRemote(selection) => {
            if state.desktop_session.is_none()
                && !selection.device_id.is_empty()
                && crate::render::remote_workspace(state)
                    .devices
                    .iter()
                    .any(|d| d.device_id == selection.device_id)
            {
                state.remote_selected = selection.device_id;
            }
            intent_navigate(
                state,
                ctx,
                app::Navigate {
                    screen: Screen::Remote as i32,
                    ..Default::default()
                },
            );
        }
        It::DesktopSession(request) => desktop_session::start(state, ctx, request),
        It::RemoteType(request) => remote_type::intent(state, request),
        It::EndDesktopSession(device) => {
            if state
                .desktop_session
                .as_ref()
                .is_some_and(|s| s.device == device)
            {
                state.desktop_session = None;
            }
        }
        It::DesktopSetupAction(action) => network::intent_desktop_setup_action(state, ctx, action),
        It::RequestAccessibility(_) => network::intent_request_accessibility(state, ctx),
        It::RequestScreenRecording(_) => network::intent_request_screen_recording(state, ctx),
        It::RequestTerminalAuthorization(_) => {
            network::intent_request_terminal_authorization(state, ctx)
        }
        It::SetRelay(r) => network::intent_set_relay(state, ctx, r),
        It::SetPushToken(t) => network::intent_set_push_token(state, ctx, t),
        It::OpenSsh(o) => open_ssh(state, ctx, o),
        It::CloseTerminal(_) => terminals::intent_close_terminal(state),
    }
}

fn intent_refresh(state: &mut State, ctx: &Ctx) {
    // An explicit refresh is the user's word: members found offline get one
    // more round of bounded attempts.
    if ctx.backend.is_embedded() {
        ctx.backend.refresh_presence();
    } else {
        let local = ctx.backend.local();
        spawn(ctx, async move {
            match unary(&local, Req::NetworkRefresh(v1::NetworkRefreshRequest {})).await {
                Ok(Resp::NetworkStatus(status)) => Msg::Network(status),
                // An older daemon: the regular reload still runs.
                _ => Msg::Ignored,
            }
        });
    }
    load_basics(state, ctx);
    match state.screen {
        Screen::Home | Screen::Agents => open_agents(state, ctx),
        Screen::Terminals => open_terminals(state, ctx),
        _ if state.workspace() == Screen::DesktopChats => load_desktop_chats(state, ctx),
        _ => {}
    }
}

fn intent_navigate(state: &mut State, ctx: &Ctx, n: app::Navigate) {
    if n.back {
        if n.back_count > 0 {
            let path = state.navigation_path();
            if n.expected_path != path || n.back_count as usize >= path.len() {
                return;
            }
        }
        for _ in 0..n.back_count.max(1) {
            state.back();
        }
        shell::release_hidden(state, ctx);
        if matches!(state.screen, Screen::Home | Screen::Agents) {
            open_agents(state, ctx);
        }
        if state.screen == Screen::DesktopChats {
            load_desktop_chats(state, ctx);
        }
    } else if let Ok(screen) = Screen::try_from(n.screen) {
        if screen == Screen::Invite && !state.can_invite() {
            state.toast(t!(update::ONLY_ADMIN_CAN_INVITE), true);
            return;
        }
        if screen == Screen::Multica && !multica::view(state).visible {
            return;
        }
        if screen == Screen::Multica {
            multica::browse(state, ctx, state.multica_query.clone());
        }
        if screen == Screen::Settings || screen == Screen::Multica {
            multica::request(state, ctx, v1::MulticaRequest::default());
        }
        if screen == Screen::Settings {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            network::refresh_test_updates(state);
            ax_agent::request(state, ctx, v1::AxAgentRequest::default());
            translation::configure(state, ctx, None, None);
            voice::request(state, ctx, v1::VoiceInputRequest::default());
        }
        if screen == Screen::DesktopChats {
            open_desktop_chats(state, ctx, String::new());
        } else {
            state.go(screen);
        }
    }
}

// ------------------------------------------------------------- messages

pub fn msg(state: &mut State, ctx: &Ctx, msg: Msg) {
    match msg {
        Msg::CodeTick => code_runs::poll(state, ctx, false),
        Msg::CodeHistoryUnsupported(scope) => {
            state.code.polling.remove(&scope);
        }
        Msg::CodeStarted {
            prepared,
            auto_return,
            result,
        } => code_runs::started(state, ctx, *prepared, auto_return, result),
        Msg::CodeRuns {
            device,
            session,
            provider,
            result,
        } => code_runs::received(state, ctx, device, session, provider, result),
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        Msg::UpdateChecked(result) => network::msg_update_checked(state, ctx, result),
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        Msg::UpdateDownloaded(result) => network::msg_update_downloaded(state, ctx, result),
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        Msg::UpdateTick(generation) => network::msg_update_tick(state, ctx, generation),
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        Msg::TestUpdates(result) => network::msg_test_updates(state, ctx, result),
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        Msg::UpdateLease(result) => network::msg_update_lease(state, ctx, result),
        Msg::AppUpdateChecked(result) => app_update::checked(state, result),
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        Msg::UpdateApplied(result) => network::msg_update_applied(state, ctx, result),
        Msg::Info(result) => {
            menu_bar::observe_info(state, &result);
            let answered = result.is_ok();
            network::msg_info(state, ctx, result);
            if answered {
                desk::daemon_answered(state, ctx);
                monitors::daemon_answered(state, ctx);
            }
        }
        Msg::Network(status) => {
            // Only this device's daemon reports the network status.
            menu_bar::daemon_answered(state);
            network::msg_network(state, ctx, status);
            // Reachability decides which hosts the menu bar feed watches.
            menu_bar::sync(state, ctx);
        }
        Msg::DeviceState(s) => {
            menu_bar::daemon_answered(state);
            network::msg_device_state(state, ctx, s)
        }
        Msg::Pending(p) => network::msg_pending(state, ctx, p),
        Msg::BrowserStatus { device, result } => network::msg_browser_status(state, device, result),
        Msg::BrowserResult { device, result } => network::msg_browser_result(state, device, result),
        Msg::Policy(Ok(policy)) => {
            // Sharing is written through DeskRequest, not the Access page:
            // a change to it alone keeps an open allowlist draft (ADR 0017).
            let access = |p: &v1::Policy| v1::Policy {
                desk: None,
                ..p.clone()
            };
            if state.policy.as_ref().map(access) != Some(access(&policy)) {
                state.application_access_draft = None;
            }
            state.policy = Some(policy);
        }
        Msg::Policy(Err(error)) => log::debug!("policy: {error}"),
        Msg::ReceiverCheck(revision, result) => receiver::checked(state, ctx, revision, result),
        Msg::Invite(result) => network::msg_invite(state, result),
        Msg::JoinProgress(phase, message) => state.join = app::JoinView { phase, message },
        Msg::JoinDone(result) => network::msg_join_done(state, ctx, result),
        Msg::ManualDevice(id, result) => {
            match result {
                Ok(info) => {
                    // A late answer for a member that has left is not kept.
                    let member = state
                        .network
                        .iter()
                        .flat_map(|n| &n.members)
                        .any(|m| !m.is_self && m.device_id == id);
                    if member {
                        state.known_hosts.insert(
                            id.clone(),
                            crate::state::KnownHost {
                                platform: info.platform.clone(),
                                services: info.services.clone(),
                            },
                        );
                    }
                    state.manual_devices.insert(id.clone(), info);
                }
                // What the host last said of itself stays known
                // (`known_hosts`): a reconnect does not change its platform.
                Err(_) => {
                    state.manual_devices.remove(&id);
                }
            }
            device_blackout::observed(state, &id);
        }
        Msg::ManualDone(id, result) => {
            state.manual_busy.remove(&id);
            if let Err(error) = result {
                state.toast(t!(operations::LOCKED_USE_FAILED, error = error), true);
            }
        }
        Msg::DesktopFrame(id, frame) => {
            if let Some(s) = state.desktop_session.as_mut().filter(|s| s.id == id) {
                if let Some(bytes) = frame.lock().unwrap().take() {
                    s.jpeg = bytes;
                }
            }
        }
        Msg::DesktopProgress(id, phase) => desktop_session::progress(state, id, phase),
        Msg::DesktopFinished(id, result) => desktop_session::finish(state, id, result),
        Msg::Done { what, result } => network::msg_done(state, ctx, what, result),
        Msg::SendRecovered {
            device,
            key,
            pending,
            result,
        } => send_recovery::recovered(state, ctx, device, key, pending, result),
        Msg::OpDone {
            what,
            device,
            locked_nonce,
            response_origin,
            result,
        } => operations::msg_op_done(
            state,
            ctx,
            what,
            device,
            locked_nonce,
            response_origin,
            result,
        ),
        Msg::LockedExpired(nonce) => operations::msg_locked_expired(state, ctx, nonce),
        Msg::Ignored => {}
        Msg::RefreshApprovals {
            token,
            device,
            session,
        } => approval_cards::refresh(state, ctx, token, device, session),
        Msg::ApprovalsRefreshed {
            token,
            device,
            session,
            error,
        } => approval_cards::finished(state, ctx, token, device, session, error),
        Msg::ChatControl {
            epoch,
            device,
            provider,
            mut request,
            reply,
        } => {
            if epoch != state.chat_call_epoch || !state.foreground || reply.is_closed() {
                let _ = reply.send(Err(Error::Unavailable(
                    t!(operations::CHAT_LOADING_CANCELLED).into(),
                )));
            } else {
                let id = state.op_id();
                match &mut request {
                    Req::AgentChats(r) => r.op_id = id.clone(),
                    Req::AgentChatOpen(r) => r.op_id = id.clone(),
                    Req::AgentChatOptions(r) => r.op_id = id.clone(),
                    Req::AgentComplete(r) => r.op_id = id.clone(),
                    Req::AgentInspect(r) => r.op_id = id.clone(),
                    Req::AgentChatSetOptions(r) => r.op_id = id.clone(),
                    Req::AgentOrganize(r) => r.op_id = id.clone(),
                    _ => {
                        let _ = reply.send(Err(unexpected()));
                        return;
                    }
                }
                state.chat_calls.retain(|_, reply| !reply.is_closed());
                state.chat_calls.insert(id.clone(), reply);
                op_request_from(state, ctx, "chat", device, request, Some((provider, id)));
            }
        }
        Msg::ChatControlReply {
            device,
            id,
            nonce,
            result,
        } => {
            let current = nonce.is_none() || state.finish_locked(&device, nonce.as_deref());
            if let Some(reply) = state.chat_calls.remove(&id) {
                let _ = reply.send(if current {
                    result
                } else {
                    Err(Error::Unavailable(
                        t!(operations::CHAT_LOADING_CANCELLED).into(),
                    ))
                });
            }
        }
        Msg::PresenceNeeded {
            response_origin,
            what,
            device,
            call_id,
            request,
            message,
        } => operations::msg_presence_needed(
            state,
            ctx,
            response_origin,
            what,
            device,
            call_id,
            request,
            message,
        ),
        Msg::MulticaPage { generation, result } => multica::apply_page(state, generation, result),
        Msg::Multica(result) => multica::apply_result(state, result),
        Msg::AxAgent(result, now) => {
            ax_agent::apply_result(state, result, now);
            ax_agent::fill_from_gateway(state, ctx);
        }
        Msg::FileGuardPoll => file_guard::poll(state, ctx),
        Msg::DeviceTranslation(request, reply) => {
            if !reply.is_closed() && state.translation.preferences.on_device {
                let id = effect(
                    state,
                    ctx,
                    EffectKind::Translation,
                    app::effect::Ef::TranslateOnDevice(request),
                );
                state.translation.device_requests.insert(id, reply);
            }
        }
        Msg::TranslationOutput(event) => translation::output::receive(state, event),
        Msg::Gateway(job, result) => translation::finish(state, ctx, job, result),
        Msg::VoiceInput(result) => voice::apply_result(state, result),
        Msg::Transcript {
            device,
            session,
            id,
            result,
        } => voice::apply_transcript(state, device, session, id, result),
        Msg::MulticaProgress(progress) => {
            if state.multica.busy {
                state.multica.installation = Some(progress);
            }
        }
        Msg::DiagnosticsUploaded { name, result } => {
            network::msg_diagnostics_uploaded(state, name, result)
        }
        Msg::AgentSearch {
            epoch,
            device,
            result,
        } => catalog::result(state, epoch, device, result),
        Msg::Organized {
            key,
            muster,
            result,
        } => catalog::organized(state, ctx, key, muster, result),
        Msg::CatalogMore {
            epoch,
            device,
            display,
            group,
            result,
        } => catalog::more_result(state, ctx, epoch, device, display, group, result),
        Msg::Dots {
            epoch,
            device,
            rows,
        } => {
            if epoch == state.agents_epoch && !state.offline(&device) {
                state
                    .agents
                    .sessions
                    .retain(|s| s.device_id != device || !muster_agent::desktop_chat::is_dot(s));
                state.agents.sessions.extend(rows);
            }
        }
        Msg::DotOpened {
            view,
            device,
            result,
        } => {
            if view == state.dot_open_epoch
                && state.workspace() == Screen::Agents
                && state.target() == device
            {
                match *result {
                    Ok(session) => agents::show_chat(state, ctx, device, session),
                    Err(error) => state.toast(error.to_string(), true),
                }
            }
        }
        Msg::Agents {
            epoch,
            device,
            result,
        } => agents::msg_agents(state, ctx, epoch, device, result),
        Msg::MenuSubscriptions { epoch, windows } => {
            if state.menu.panel_open && state.menu.focus_id == epoch {
                state.menu.windows = windows;
            }
        }
        Msg::MenuCatalog {
            device,
            menu_epoch,
            update,
        } => menu_bar::msg_catalog(state, ctx, device, menu_epoch, update),
        Msg::Desk { epoch, status } => desk::msg_status(state, epoch, *status),
        Msg::DeskWatchEnded { epoch } => desk::watch_ended(state, ctx, epoch),
        Msg::DeskWatchRetry { retry } => desk::retry(state, ctx, retry),
        Msg::DeskAnswer { op, quit, result } => desk::msg_answer(state, op, quit, result),
        Msg::Monitors { epoch, status } => monitors::msg_status(state, epoch, *status),
        Msg::MonitorsWatchEnded { epoch, unavailable } => {
            monitors::watch_ended(state, ctx, epoch, unavailable)
        }
        Msg::MonitorsWatchRetry { retry } => monitors::retry(state, ctx, retry),
        Msg::MonitorsAnswer { op, uuid, result } => monitors::msg_answer(state, op, uuid, result),
        Msg::DeskApplied {
            draft,
            conflict,
            result,
        } => desk::applied(state, draft, conflict, result),
        Msg::Chat {
            token,
            device,
            session,
            earlier,
            reset,
            outline,
            result,
        } => agents::msg_chat(
            state, token, device, session, earlier, reset, outline, result,
        ),
        Msg::ChatWork {
            token,
            device,
            session,
            work,
            result,
        } => agents::msg_chat_work(state, token, &device, &session, work, result),
        Msg::SideAnswer {
            token,
            device,
            origin,
            draft_id,
            draft,
            result,
        } => side_chat::answer(state, ctx, &token, device, origin, draft_id, draft, result),
        Msg::Completion {
            device,
            session,
            turn,
            result,
        } => desktop_chats::msg_completion(state, device, session, turn, result),
        Msg::ChatOptions {
            device,
            session,
            result,
        } => desktop_chats::msg_chat_options(state, device, session, result),
        Msg::DesktopChats { load, result } => {
            desktop_chats::msg_desktop_chats(state, ctx, load, result)
        }
        Msg::DesktopChatOpened {
            view,
            device,
            retry,
            result,
        } => desktop_chats::msg_desktop_chat_opened(state, ctx, view, device, retry, result),
        Msg::AgentLoadStarted {
            token,
            device,
            session,
            trace,
        } => agents::msg_agent_load_started(state, token, &device, &session, trace),
        Msg::AgentStreamStarted {
            token,
            device,
            session,
            provider,
        } => agents::msg_agent_stream_started(state, token, &device, &session, &provider),
        Msg::Handoff(done) => handoff::finish(state, ctx, *done),
        Msg::ChatCache {
            preview,
            token,
            device,
            session,
            provider,
            page,
        } => {
            if state
                .chat
                .as_ref()
                .is_some_and(|c| c.session.provider == provider)
            {
                agents::msg_chat_cache(state, token, &device, &session, page, preview);
            }
        }
        Msg::MulticaTick => multica::discover(state, ctx),
        Msg::MulticaMutation {
            app_session,
            workspace,
            query,
            result,
        } => multica::mutation_result(state, ctx, workspace, query, app_session, result),
        Msg::MulticaServices { epoch, results } => {
            if epoch == state.multica_discovery_epoch && state.foreground {
                multica::apply_services(state, ctx, results);
            }
        }
        Msg::MulticaServiceSaved(result) => match result {
            Ok(service) => {
                state.multica_service = service;
                multica::discover(state, ctx);
            }
            Err(error) => state.toast(error.shown(), true),
        },
        Msg::AgentUnavailable {
            epoch,
            device,
            sessions,
        } => {
            if epoch == state.agents_epoch {
                agents::remove_unavailable(state, ctx, &device, &sessions);
            }
        }
        Msg::AgentEvent {
            token,
            device,
            session,
            event,
        } => agents::msg_agent_event(state, ctx, token, device, session, *event),
        Msg::WatchEnded {
            what,
            device,
            session,
            error,
        } => agents::msg_watch_ended(state, what, device, session, error),
        Msg::Terminals {
            epoch,
            device,
            result,
        } => terminals::msg_terminals(state, epoch, device, result),
        Msg::ReportPrepared {
            seq,
            device,
            result,
        } => report::prepared(state, seq, device, result),
        Msg::ReportFiled { seq, result } => report::filed(state, seq, result),
        Msg::NewSessionPlaces { seq, result } => new_session::refreshed(state, seq, result),
        Msg::NewSessionListed {
            seq,
            device,
            result,
        } => new_session::listed(state, seq, device, result),
        Msg::OrcaCreated {
            auto_translation,
            network,
            device,
            result,
        } => {
            if state.network.as_ref().map(|n| n.network_id.clone()) != network {
                return;
            }
            state.agents.creating = false;
            match result {
                Ok(session) => {
                    translation::created(
                        state,
                        ctx,
                        &device,
                        &session.provider,
                        &session.id,
                        auto_translation,
                        None,
                    );
                    agents::show_chat(state, ctx, device, session)
                }
                Err(error) => state.toast(error.shown(), true),
            }
        }
        Msg::NativeCreated {
            network,
            device,
            result,
        } => native_create::opened(state, ctx, network, device, result),
        Msg::SessionTerminalReady {
            epoch,
            device,
            agent,
            result,
        } => terminals::session_terminal_ready(state, ctx, epoch, device, agent, result),
        Msg::TerminalCreated {
            device,
            op_id,
            attach_managed,
            result,
        } => terminals::msg_terminal_created(state, ctx, device, op_id, attach_managed, result),
        Msg::TerminalFrame {
            attach,
            device,
            session,
            frame,
        } => {
            if !attach.is_cancelled() {
                terminals::msg_terminal_frame(state, device, session, frame);
            }
        }
        Msg::TerminalHistory { token, result } => terminal_history::finish(state, token, result),
        Msg::TerminalLocked { device, session } => {
            terminals::msg_terminal_locked(state, ctx, device, session)
        }
        Msg::TerminalLeaseOpened { device, session } => {
            terminals::msg_terminal_lease_opened(state, ctx, device, session)
        }
        Msg::TerminalLeaseEnded {
            device,
            session,
            error,
        } => terminals::msg_terminal_lease_ended(state, device, session, error),
        Msg::SshConnected {
            session,
            key_type,
            fingerprint,
        } => terminals::msg_ssh_connected(state, session, key_type, fingerprint),
        Msg::SshOutput { session, bytes } => terminals::msg_ssh_output(state, session, bytes),
        Msg::Files {
            revision,
            device,
            session,
            result,
        } => files::msg_files(state, revision, device, session, result),
        Msg::File {
            revision,
            device,
            session,
            path,
            result,
        } => files::msg_file(state, revision, device, session, path, result),
        Msg::Git {
            revision,
            device,
            session,
            result,
        } => files::msg_git(state, revision, device, session, result),
        Msg::SshEnded { session, status } => terminals::msg_ssh_ended(state, session, status),
    }
}
