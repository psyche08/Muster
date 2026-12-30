//! One handler for both principals. Authorization happens here, once, from
//! the roster and the local policy (§3.4); the services below it trust the
//! decision.

use std::future::Future;
use std::sync::{Arc, Weak};
use std::time::Duration;

use muster_agent::desktop_lock::LockKind;
use muster_agent::display_text::Text;
use muster_agent::model::Provider;
use muster_agent::session_ref::Domain;
use muster_core::{Decision, DeviceId, Permission, TargetState, authorize};
use muster_proto::v1::{self, error::Code, op_result::Status, request::Req, response::Resp};
use muster_rpc::{Context, EventSink, Handler, HandlerFuture, Principal, err};
use muster_store::Begin;

use crate::{Daemon, Error};

pub struct MusterHandler {
    daemon: Weak<Daemon>,
}

impl MusterHandler {
    pub fn new(daemon: Weak<Daemon>) -> Self {
        Self { daemon }
    }
}

/// Who may make a request.
enum Access {
    /// The desktop's own user only.
    LocalOnly,
    /// Any active member.
    Member,
    Need(Permission),
    /// The provider of the agent session the request names decides; it is
    /// looked up only after the caller holds Agents for some provider.
    AgentReceipt,
    AgentSession {
        control: bool,
    },
}

impl Access {
    /// Requests that act on the console and so wait out a Locked Use window.
    fn writes_console(&self, request: &Req) -> bool {
        // Folder listing and fixed host gateway calls need Agent control
        // but neither drives the console. Sending still has its own check.
        if matches!(request, Req::DirectoryList(_) | Req::Llm(_)) {
            return false;
        }
        matches!(
            self,
            Access::AgentSession { control: true }
                | Access::Need(Permission::Agent { control: true, .. })
                | Access::Need(Permission::Terminal { control: true } | Permission::Browser { .. })
        )
    }
}

fn access_for(req: &Req) -> Access {
    let agents = |control| {
        Access::Need(Permission::Agent {
            provider: None,
            control,
        })
    };
    match req {
        Req::Llm(r) if crate::llm::remote_use(r) => Access::Need(Permission::Agent {
            provider: Some(r.provider.clone()),
            control: true,
        }),
        Req::Multica(_)
        | Req::MulticaMutation(_)
        | Req::Ax(_)
        | Req::AxAgent(_)
        | Req::Llm(_)
        | Req::VoiceInput(_)
        | Req::Transcribe(_)
        | Req::AgentScheduler(_)
        | Req::AgentDispatch(_) => Access::LocalOnly,
        Req::MulticaService(r) if r.action == v1::multica_service_request::Action::Save as i32 => Access::LocalOnly,
        Req::MulticaService(_) => Access::Member,
        Req::MulticaBrowse(r) => Access::Need(Permission::Multica {
            workspace: (!r.workspace_id.is_empty()).then(|| r.workspace_id.clone()), control: false,
        }),
        Req::DevicePresence(r) if !r.public_key.is_empty() || !r.register_if_absent.is_empty() => Access::LocalOnly,
        Req::DevicePresence(_) | Req::DeviceInstallPresence(_) => Access::Member,
        Req::NetworkPresence(_) => Access::Need(Permission::NetworkAdmin),
        Req::BrowserSetup(r) => {
            if r.install {
                Access::LocalOnly
            } else {
                Access::Need(Permission::Browser { control: false })
            }
        }
        Req::BrowserCall(r) => crate::browser::parse(&r.json)
            .map(|r| Access::Need(crate::browser::permission(&r)))
            .unwrap_or(Access::LocalOnly),
        Req::DeviceInfo(_) | Req::DeviceWatch(_) | Req::NetworkStatus(_) => Access::Member,
        // Bounded, content-free files the daemon names; see `diagnostics`.
        Req::DiagnosticsUpload(_) => Access::Member,
        Req::NetworkCreate(_)
        | Req::NetworkJoin(_)
        | Req::DeviceSetRelay(_)
        | Req::DeviceRequestAccessibility(_)
        | Req::DeviceRequestAutomation(_)
        | Req::DeviceRequestScreenRecording(_)
        | Req::DeviceRequestInputMonitoring(_)
        | Req::DeviceDebug(_)
        | Req::DesktopSession(_)
        | Req::AuthorizeLoginKey(_)
        | Req::NetworkRetryVnet(_)
        | Req::PolicySet(_)
        | Req::NetworkRefresh(_)
        | Req::DesktopUpdateLease(_)
        // Desk grants are this Mac's owner's alone (ADR 0017).
        | Req::Desk(_)
        // This Mac's display brightness, for now (ADR 0017).
        | Req::Monitors(_)
        // A forward makes this machine reach into a member's loopback, so it
        // is the local owner's to ask for; the member decides its own side.
        | Req::ForwardOpen(_) => Access::LocalOnly,
        Req::DeviceSetCover(_) | Req::DeviceSetBlackout(_) => Access::Need(Permission::LockedControl),
        Req::LockedUsePrepare(_)
        | Req::LockedUseExecute(_)
        | Req::LockedUseCancel(_)
        | Req::LockedUseRenew(_)
        | Req::LockedUseExtend(_) => Access::Member,
        Req::NetworkInvite(_)
        | Req::NetworkPending(_)
        | Req::NetworkDecide(_)
        | Req::NetworkRemove(_)
        | Req::NetworkRename(_)
        | Req::NetworkSetScopes(_)
        | Req::NetworkReaddress(_)
        | Req::NetworkSetAccessMode(_)
        | Req::PolicyGet(_) => Access::Need(Permission::NetworkAdmin),
        Req::TerminalSessions(_)
        | Req::TerminalAttach(_)
        | Req::TerminalHistory(_)
        | Req::TerminalRuns(_) => Access::Need(Permission::Terminal { control: false }),
        Req::TerminalInput(_)
        | Req::AgentTerminal(_)
        | Req::TerminalRun(_)
        | Req::TerminalCreate(_)
        | Req::TerminalResize(_)
        | Req::TerminalClose(_) => Access::Need(Permission::Terminal { control: true }),
        // Listings name no session: every provider the caller holds, filtered
        // per session in `dispatch`.
        Req::GatewayOptions(v1::GatewayOptionsRequest{agent}) |
        Req::GatewayCliCreate(v1::GatewayCliCreateRequest{agent,..}) |
        Req::OrcaCreate(v1::OrcaCreateRequest{agent,..}) => muster_core::apps::native_cli_request(agent)
            .map(|cli| Access::Need(Permission::Agent {
                provider: Some(cli.provider.into()),
                control: true,
            }))
            .unwrap_or(Access::LocalOnly),
        // Choosing where a new session runs: whoever may create one in some
        // provider may see folder names, never their files (ADR 0020).
        Req::DirectoryList(_) => agents(true),
        // Whoever may read some agent session here; each chosen session is
        // checked against its provider in `dispatch` (ADR 0022).
        Req::ReportPrepare(_) | Req::ReportSubmit(_) => agents(false),
        // A desktop session in the provider's own app (ADR 0007).
        Req::AgentNativeCreate(r) => Access::Need(Permission::Agent {
            provider: Some(r.provider.clone()),
            control: true,
        }),
        Req::AgentList(r) if r.provider == muster_agent::desktop_chat::DOTS_PROVIDER => {
            Access::Need(Permission::Agent {
                provider: Some("codex".into()),
                control: false,
            })
        }
        Req::AgentList(r) if r.provider.is_empty() => agents(false),
        Req::AgentList(r) => Access::Need(Permission::Agent {
            provider: Some(r.provider.clone()),
            control: false,
        }),
        Req::AgentChats(r) => Access::Need(Permission::Agent {
            provider: Some(r.provider.clone()),
            control: r.full_history,
        }),
        Req::AgentChatOpen(r) => Access::Need(Permission::Agent {
            provider: Some(r.provider.clone()),
            control: true,
        }),
        Req::AgentWatch(r) if r.session.is_empty() => agents(false),
        Req::AgentWatch(_)
        | Req::AgentMessages(_)
        | Req::AgentFiles(_)
        | Req::AgentFile(_)
        | Req::AgentGit(_) => Access::AgentSession { control: false },
        Req::AgentSideQuestion(_) | Req::AgentHandoff(_) => Access::AgentSession { control: true },
        Req::AgentSendStatus(_) | Req::AgentConfirmDelivered(_) => Access::AgentReceipt,
        Req::AgentSend(_)
        | Req::AgentRespond(_)
        | Req::AgentInterrupt(_)
        | Req::AgentChatOptions(_)
        | Req::AgentChatSetOptions(_)
        | Req::AgentComplete(_)
        | Req::AgentOrganize(_)
        | Req::AgentInspect(_)
        | Req::AgentEndProcess(_) => Access::AgentSession { control: true },
    }
}

fn fail(error: Error) -> Resp {
    let code = match &error {
        Error::NoNetwork => Code::Unavailable,
        Error::Invalid(_) => Code::Invalid,
        Error::Unauthorized(_) => Code::Unauthorized,
        Error::NotFound(_) => Code::NotFound,
        Error::Unavailable(_) => Code::Unavailable,
        Error::Conflict(_) | Error::Unconfirmed { .. } | Error::UnknownOutcome(_) => Code::Conflict,
        Error::Busy(_) => Code::Busy,
        Error::Timeout(_) => Code::Timeout,
        Error::Net(muster_net::Error::Unauthorized(_)) => Code::Unauthorized,
        Error::Net(muster_net::Error::Timeout(_)) => Code::Timeout,
        Error::Net(_) => Code::Unavailable,
        Error::Core(_) => Code::Invalid,
        Error::Store(_) => Code::Unavailable,
    };
    let mut response = err(code, error.to_string());
    if let Resp::Error(e) = &mut response {
        e.text = error.named();
    }
    response
}

impl From<muster_agent::Error> for Error {
    fn from(error: muster_agent::Error) -> Self {
        match error {
            muster_agent::Error::NotFound(m) => Error::NotFound(m),
            muster_agent::Error::Invalid(m) => Error::Invalid(m),
            muster_agent::Error::Unavailable(m) => Error::Unavailable(m),
            muster_agent::Error::Conflict(m) => Error::Conflict(m),
            muster_agent::Error::UnknownOutcome(m) => Error::UnknownOutcome(m),
            muster_agent::Error::Unconfirmed { operation, message } => {
                Error::Unconfirmed { operation, message }
            }
            muster_agent::Error::Io(m) => Error::Unavailable(m.into()),
        }
    }
}

impl From<muster_terminal::Error> for Error {
    fn from(error: muster_terminal::Error) -> Self {
        match error {
            muster_terminal::Error::Unavailable(m) => Error::Unavailable(m.into()),
            muster_terminal::Error::NotFound(m) => Error::NotFound(m.into()),
            muster_terminal::Error::Protocol(m) => Error::Invalid(m.into()),
            muster_terminal::Error::Conflict(m) => Error::Conflict(m.into()),
        }
    }
}

/// A result whose message the client shows in its own language when the
/// daemon named it (`Text` from [`muster_agent::display!`] or an error).
pub(crate) fn op_result(
    status: Status,
    message: impl Into<Text>,
    result_id: impl Into<String>,
) -> Resp {
    let (message, text) = message.into().split();
    Resp::OpResult(v1::OpResult {
        status: status as i32,
        message,
        result_id: result_id.into(),
        text,
        ..Default::default()
    })
}

/// [`op_result`] with text the client renders in its own language.
fn op_result_keyed(status: Status, text: Text, result_id: impl Into<String>) -> Resp {
    op_result(status, text, result_id)
}

/// A rejected or undecidable result names what the person can do next when
/// an Accessibility failure ended the operation (archived ADR 0414 D5). The key is
/// taken only when that failure's error is the one the result reports.
fn with_recovery(
    mut result: Resp,
    delivery: Option<&muster_agent::control_guard::Delivery>,
) -> Resp {
    if let (Resp::OpResult(r), Some(delivery)) = (&mut result, delivery)
        && matches!(
            Status::try_from(r.status),
            Ok(Status::Rejected | Status::Unknown)
        )
        && let Some(recovery) = delivery.recovery_for(&r.message)
    {
        r.recovery = recovery.key().to_owned();
    }
    result
}

fn rejected(message: Text, unconfirmed: Option<String>) -> Resp {
    let mut result = op_result(Status::Rejected, message, "");
    if let (Resp::OpResult(r), Some(token)) = (&mut result, unconfirmed) {
        r.unconfirmed = token;
    }
    result
}

impl Handler for MusterHandler {
    fn forwarding_enrollment(&self) -> Vec<u8> {
        use muster_proto::Message;
        self.daemon
            .upgrade()
            .and_then(|daemon| daemon.export_presence())
            .map(|proof| proof.encode_to_vec())
            .unwrap_or_default()
    }
    /// The app addresses a member: open its "muster" service over the link.
    fn open_target(&self, target: &str) -> muster_rpc::TargetFuture<'_> {
        self.open_target_observed(target, None)
    }

    fn open_target_observed(
        &self,
        target: &str,
        observer: Option<muster_rpc::TimingObserver>,
    ) -> muster_rpc::TargetFuture<'_> {
        let daemon = self.daemon.upgrade();
        let target = target.to_string();
        Box::pin(async move {
            let Some(daemon) = daemon else {
                return Err(muster_rpc::Error::Closed);
            };
            if daemon.kind().controlled_only() {
                return Err(muster_rpc::Error::Protocol(
                    muster_agent::display!(daemon_errors::CONTROLLED_ONLY_LINUX_DEVICE_CANNOT_USE)
                        .to_string(),
                ));
            }
            let peer = muster_core::DeviceId::from_hex(&target)
                .map_err(|e| muster_rpc::Error::Protocol(format!("target: {e}")))?;
            let (send, recv) = daemon
                .node()
                .open_observed(
                    peer,
                    crate::SERVICE,
                    crate::SERVICE_VERSION,
                    observer.map(|observer| {
                        Arc::new(move |timing: muster_net::node::OpenTiming| {
                            use muster_net::node::OpenPhase;
                            observer(v1::RpcTiming {
                                phase: match timing.phase {
                                    OpenPhase::PoolReady => 1,
                                    OpenPhase::StreamAllocated => 2,
                                    OpenPhase::ServiceReady => 3,
                                },
                                elapsed_us: timing.elapsed_us,
                                reused_connection: timing.reused,
                                diagnostic_id: String::new(),
                            });
                        }) as muster_net::node::OpenObserver
                    }),
                )
                .await
                .map_err(|e| muster_rpc::Error::Io(e.to_string()))?;
            Ok(Box::new(tokio::io::join(recv, send)) as Box<dyn muster_rpc::Stream>)
        })
    }

    fn call(&self, ctx: Context, request: Req, events: EventSink) -> HandlerFuture<'_> {
        Box::pin(async move {
            let Some(daemon) = self.daemon.upgrade() else {
                return err(Code::Unavailable, "musterd is shutting down");
            };
            if let Principal::Remote(peer) = ctx.principal
                && !ctx.presence_enrollment.is_empty()
            {
                use muster_proto::Message;
                let result = v1::PresenceEnrollment::decode(ctx.presence_enrollment.as_slice())
                    .map_err(|error| Error::Invalid(error.to_string().into()))
                    .and_then(|proof| daemon.import_presence(peer, &proof));
                if let Err(error) = result {
                    return fail(error);
                }
            }
            if let Err(error) = ordinary_terminal_request(&daemon, &request).await {
                return fail(error);
            }
            // A row can be tapped before the first provider read completes.
            // Wait only for a visible startup label. Never delay a mutation
            // or use the label as proof for the session request below.
            if let Req::AgentWatch(watch) = &request
                && !watch.session.is_empty()
                && let Some(agent) = daemon.agent()
                && let Some(row) = agent.pending_catalog_label(&watch.session)
                && AgentVisibility::new(&daemon, &ctx).can_preview_label(&row)
            {
                wait_for_live_label(agent, &watch.session).await;
            }
            let access = access_for(&request);
            if let Err(error) = authorize_request(&daemon, &ctx, &request, &access) {
                return fail(error);
            }
            if matches!(ctx.principal, Principal::Remote(_))
                && matches!(access, Access::AgentSession { control: true })
                && let Ok((id, _)) = session_provider(&daemon, &request)
                && let Some((agent, binding)) = daemon
                    .agent()
                    .and_then(|a| a.cli_source().ok())
                    .and_then(|s| s.managed_binding(&id))
                && !crate::llm::managed::remote_control(&daemon, &agent, binding, &caller_key(&ctx))
                    .await
            {
                return fail(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::GATEWAY_SETTINGS
                )));
            }
            if let Req::AgentSend(send) = &request
                && let Some(agent) = daemon.agent()
                && let Err(error) = agent.check_send_target(&send.session)
            {
                return fail(error.into());
            }
            // This RPC only requests observation. The watch already carries a
            // cached pending card; even a locked host can answer without an unlock.
            if let Req::AgentInspect(r) = &request
                && let Some(agent) = daemon.agent()
                && agent.retains_native_controller(&r.session)
                && agent
                    .pending(&r.session)
                    .iter()
                    .any(|i| !i.optional && matches!(i.kind.as_str(), "approval" | "question"))
            {
                return Resp::DebugText(v1::DebugText {
                    text: "previously observed pending interaction".into(),
                });
            }
            if let Req::TerminalCreate(r) = &request
                && crate::native_terminals::source(&daemon, &r.source)
                    .is_ok_and(|t| t.source() == "ghostty")
                && daemon.platform().locked()
            {
                return err(
                    Code::LockedUseRequired,
                    "Ghostty must be created after an authorized unlock",
                );
            }
            // Creation has its own source-specific gate above. iTerm2 must
            // not enter an agent queue or require a Ghostty unlock.
            let queued_peer = match ctx.principal {
                Principal::Remote(peer)
                    if !matches!(request, Req::TerminalCreate(_))
                        && muster_proto::locked_use::operation(&request).is_some()
                        && !independent_session(&daemon, &request) =>
                {
                    Some(peer)
                }
                _ => None,
            };
            if let Some(peer) = queued_peer
                && !daemon
                    .locked_use
                    .wait_for_desktop_turn(&daemon, peer, &request)
                && let Some(result) = daemon
                    .locked_use
                    .enqueue(&daemon, peer, request.clone(), events.cancelled().clone())
                    .await
            {
                return result.unwrap_or_else(fail);
            }
            // A terminal whose screen only an unlocked console shows
            // (Ghostty): on a locked Mac only inside its requester's own
            // terminal session, which the console-write barrier below would
            // otherwise refuse.
            if let Principal::Remote(peer) = ctx.principal
                && matches!(
                    request,
                    Req::TerminalAttach(_)
                        | Req::TerminalInput(_)
                        | Req::TerminalHistory(_)
                        | Req::TerminalResize(_)
                        | Req::TerminalClose(_)
                )
                && !tmux_request(&request)
                && let Some(lease) = daemon.locked_use.manual_terminal_lease(peer)
            {
                return in_terminal_session(&daemon, &ctx, peer, lease, request, events)
                    .await
                    .unwrap_or_else(fail);
            }
            if let Principal::Remote(peer) = ctx.principal
                && let Some(session) = ghostty_session(&daemon, &request)
            {
                if let Some(lease) = daemon.locked_use.terminal_lease(peer, session) {
                    return match in_terminal_session(&daemon, &ctx, peer, lease, request, events)
                        .await
                    {
                        Ok(resp) => resp,
                        Err(error) => fail(error),
                    };
                }
                if daemon.locked_use.writes.clone().try_read_owned().is_err() {
                    return err(Code::Conflict, "a Locked Use transaction owns the console");
                }
                if daemon.platform().locked() {
                    return err(
                        Code::LockedUseRequired,
                        "Ghostty shows its terminals only on an unlocked Mac: open a terminal session",
                    );
                }
            }
            let locked_prepare = matches!(request, Req::LockedUsePrepare(_));
            let cancelled = events.cancelled().clone();
            let work = muster_agent::control_guard::WorkQueue::default();
            let needs_turn = matches!(&request, Req::DeviceDebug(r) if matches!(r.what.as_str(), "ax-chat-options" | "ax-chat-mode" | "ax-select-session"))
                || !matches!(request, Req::TerminalCreate(_))
                    && muster_proto::locked_use::operation(&request).is_some()
                    && !independent_session(&daemon, &request)
                    && !plugin_session(&daemon, &request);
            let turn = if needs_turn {
                let turn = tokio::select! {
                    biased;
                    _ = cancelled.cancelled() => return err(Code::Conflict, "Operation cancelled while queued"),
                    turn = work.scope(daemon.desktop_tasks.enter()) => turn,
                };
                if let Err(error) = authorize_request(&daemon, &ctx, &request, &access) {
                    return fail(error);
                }
                // The signed lease ahead of us may have become a standing
                // unlock while we waited. No operation has been dispatched.
                // Route through the same authenticated actor, never around it.
                if let Some(peer) = queued_peer
                    && daemon.locked_use.holds_standing()
                    && let Some(result) = daemon
                        .locked_use
                        .enqueue(&daemon, peer, request.clone(), cancelled.clone())
                        .await
                {
                    return result.unwrap_or_else(fail);
                }
                Some(turn)
            } else {
                None
            };
            // Serialize all writes against a temporary-unlock transaction.
            // A normal request cannot slip in while its console is unlocked.
            let _console_write = if (access.writes_console(&request)
                || matches!(request, Req::DeviceSetCover(_)))
                && !independent_session(&daemon, &request)
            {
                match daemon.locked_use.writes.clone().try_read_owned() {
                    Ok(guard) => Some(guard),
                    Err(_) => {
                        return err(Code::Conflict, "a Locked Use transaction owns the console");
                    }
                }
            } else {
                None
            };
            if matches!(ctx.principal, Principal::Remote(_))
                && daemon.platform().locked()
                && !matches!(request, Req::TerminalCreate(_))
                && muster_proto::locked_use::operation(&request).is_some()
                && !independent_session(&daemon, &request)
            {
                return err(
                    Code::LockedUseRequired,
                    "this native app requires a signed Locked Use operation",
                );
            }
            // Unlocked RPCs need the same OS-work lifetime as Locked Use.
            // Cancellation can drop the handler while a blocking AX call runs;
            // provider permits remain held until that work has actually drained.
            // A response can retire its own card before dispatch returns.
            // Resolve its session while live (also for interaction-only RPCs).
            // Publication still checks current ownership of that session.
            let response_session = if matches!(request, Req::AgentRespond(_)) {
                match native_session(&daemon, &request) {
                    Ok(session) => Some(session),
                    Err(error) => return fail(error),
                }
            } else {
                None
            };
            let publication_request = request.clone();
            let execute = Box::pin(work.scope(async {
                    match dispatch(&daemon, &ctx, request, events).await {
                        Ok(resp) => resp,
                        Err(error) => {
                            if locked_prepare {
                                log::warn!("Locked Use prepare rejected: requester={:?} rpc_id={} reason={error}",
                                    ctx.principal, ctx.id);
                            }
                            fail(error)
                        }
                    }
                }));
            let reply = match turn.as_ref() {
                Some(turn) => turn.run(execute).await,
                None => execute.await,
            };
            let ownership = match response_session {
                Some(session) => crate::multica::ownership::ordinary(&daemon, &session),
                None => ordinary_agent_request(&daemon, &publication_request),
            };
            if let Err(error) = ownership {
                return fail(error);
            }
            if let Err(error) = ordinary_terminal_request(&daemon, &publication_request).await {
                return fail(error);
            }
            reply
        })
    }
}

/// The Ghostty terminal a request reads or writes. Listing works without
/// a session: Ghostty's scripting answers on a locked Mac.
fn ghostty_session<'a>(daemon: &Daemon, request: &'a Req) -> Option<&'a str> {
    if tmux_request(request) {
        return None;
    }
    let id = match request {
        Req::TerminalAttach(r) => &r.session,
        Req::TerminalInput(r) => &r.session,
        Req::TerminalHistory(r) => &r.session,
        Req::TerminalResize(r) => &r.session,
        Req::TerminalClose(r) => &r.session,
        _ => return None,
    };
    crate::native_terminals::resolve(daemon, id)
        .ok()
        .filter(|(terminal, _)| terminal.source() == "ghostty")
        .map(|_| id.as_str())
}

/// A request of the open terminal session's requester. It holds the
/// session's I/O barrier, so the cover stays until it is done, and an
/// attach stream ends as soon as the session does.
async fn in_terminal_session(
    daemon: &Arc<Daemon>,
    ctx: &Context,
    peer: DeviceId,
    lease: crate::locked_use::TerminalLease,
    request: Req,
    events: EventSink,
) -> Result<Resp, Error> {
    let _io = lease.io().ok_or_else(|| {
        Error::Conflict(muster_agent::display!(
            daemon_errors::TERMINAL_SESSION_HAS_ENDED
        ))
    })?;
    if matches!(request, Req::TerminalInput(_)) {
        daemon.locked_use.terminal_input(peer);
    }
    let access = access_for(&request);
    let checked_request = request.clone();
    let work = dispatch(daemon, ctx, request, events);
    tokio::pin!(work);
    let mut check = tokio::time::interval(Duration::from_millis(200));
    loop {
        tokio::select! {
            result = &mut work => return result,
            _ = check.tick() => {
                authorize_request(daemon, ctx, &checked_request, &access)?;
                if !lease.live() {
                    return Err(Error::Unavailable(muster_agent::display!(daemon_errors::MAC_LOCKED_AGAIN_TERMINAL_SESSION_ENDED)));
                }
            }
        }
    }
}

fn authorize_request(
    daemon: &Daemon,
    ctx: &Context,
    request: &Req,
    access: &Access,
) -> Result<(), Error> {
    ordinary_agent_request(daemon, request)?;
    if let Req::MulticaBrowse(r) = request {
        return crate::multica::service::authorize(
            daemon,
            ctx,
            (!r.workspace_id.is_empty()).then_some(r.workspace_id.as_str()),
            false,
        );
    }
    let Principal::Remote(peer) = ctx.principal else {
        if matches!(request, Req::DeviceSetBlackout(_)) {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::BLACKOUT_REQUIRES_PAIRED_PHONE
            )));
        }
        return Ok(());
    };
    {
        let roster = daemon.roster().read().unwrap();
        let state = roster.state();
        let Some(member) = state.active(&peer) else {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::NOT_ACTIVE_MEMBER
            )));
        };
        // Linux devices are controlled only (ADR 0003): no request of theirs
        // is served here, not even the member-level ones.
        if member.record.kind.controlled_only() {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::CONTROLLED_ONLY_LINUX_DEVICE_CANNOT_USE
            )));
        }
        if matches!(request, Req::DeviceSetBlackout(_))
            && member.record.kind != muster_core::DeviceKind::Phone
        {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::BLACKOUT_REQUIRES_PAIRED_PHONE
            )));
        }
        if matches!(request, Req::NetworkInvite(_)) && !member.is_admin() {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::ONLY_ADMIN_CAN_INVITE
            )));
        }
        if matches!(access, Access::Need(Permission::NetworkAdmin)) && !member.is_admin() {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::PAIRED_ADMIN_ONLY
            )));
        }
        // Browser CDP works while the screen stays locked, and never turns into
        // an unlock lease. `locked.control` admits it on its own (ADR 0004).
        if matches!(request, Req::BrowserCall(_)) && daemon.platform().locked() {
            let policy = daemon.policy().read().unwrap();
            if !authorize(
                state,
                &peer,
                &Permission::LockedControl,
                &policy,
                &crate::desk::target(daemon, true),
            )
            .is_allow()
            {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::LOCKED_BROWSER_NEEDS_POLICY
                )));
            }
        }
    }
    let dot = match request {
        Req::AgentList(r) => r.provider == muster_agent::desktop_chat::DOTS_PROVIDER,
        Req::AgentChatOpen(r) => muster_agent::desktop_chat::dot_id(&r.chat).is_some(),
        _ if matches!(access, Access::AgentSession { .. } | Access::AgentReceipt) => {
            let (session, _) = session_provider(daemon, request)?;
            muster_agent::desktop_chat::dot_id(&session).is_some()
        }
        _ => false,
    };
    if dot {
        admit(
            daemon,
            ctx,
            &peer,
            request,
            &Permission::Chat {
                provider: Some("chatgpt".into()),
            },
        )?;
    }
    if let Some(agent) = tmux_agent(request) {
        let session = agent_of(daemon)?.session(agent).ok_or_else(|| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::AGENT_SESSION_NOT_FOUND
            ))
        })?;
        admit(
            daemon,
            ctx,
            &peer,
            request,
            &Permission::Agent {
                provider: Some(session.provider),
                control: false,
            },
        )?;
    }
    match access {
        Access::LocalOnly => Err(Error::Unauthorized(muster_agent::display!(
            daemon_errors::ONLY_DEVICE_OWN_USER_MAY_DO
        ))),
        Access::Member => Ok(()),
        Access::Need(permission) => admit(daemon, ctx, &peer, request, permission),
        Access::AgentReceipt => {
            let allowed = |provider| {
                authorize(
                    daemon.roster().read().unwrap().state(),
                    &peer,
                    &Permission::Agent {
                        provider,
                        control: true,
                    },
                    &daemon.policy().read().unwrap(),
                    &crate::desk::target(daemon, false),
                ) == Decision::Allow
            };
            // Do not reveal whether a session exists to members without Agent access.
            if !allowed(None) {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::SEND_RECEIPT_ACCESS_DENIED
                )));
            }
            let (_, provider) = session_provider(daemon, request)?;
            let provider = provider.ok_or_else(|| {
                Error::NotFound(muster_agent::display!(
                    daemon_errors::RECEIPT_SESSION_UNAVAILABLE
                ))
            })?;
            if allowed(Some(provider)) {
                Ok(())
            } else {
                Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::SEND_RECEIPT_ACCESS_DENIED
                )))
            }
        }
        Access::AgentSession { control } => {
            admit(
                daemon,
                ctx,
                &peer,
                request,
                &Permission::Agent {
                    provider: None,
                    control: *control,
                },
            )?;
            let for_provider = |provider: &str| Permission::Agent {
                provider: Some(provider.to_owned()),
                control: *control,
            };
            let (session, provider) = session_provider(daemon, request)?;
            match provider {
                Some(provider) => {
                    admit(daemon, ctx, &peer, request, &for_provider(&provider))?;
                    if matches!(request, Req::AgentSideQuestion(_)) {
                        let cli = muster_core::apps::native_cli_for_agent(&provider).ok_or_else(
                            || {
                                Error::Unauthorized(muster_agent::display!(
                                    daemon_errors::SIDE_QUESTION_REQUIRES_NATIVE_CLI_PROVIDER
                                ))
                            },
                        )?;
                        admit(daemon, ctx, &peer, request, &for_provider(cli.provider))?;
                    }
                    Ok(())
                }
                // No such session. A caller who could act on it whatever its
                // provider gets the service's own answer (a send is still
                // ledgered as rejected); anyone else only learns it is absent.
                None if muster_core::apps::agent_providers()
                    .into_iter()
                    .all(|p| admit(daemon, ctx, &peer, request, &for_provider(p)).is_ok()) =>
                {
                    Ok(())
                }
                None => Err(Error::NotFound(muster_agent::display!(
                    daemon_errors::AGENT_SESSION_MISSING,
                    session = session
                ))),
            }
        }
    }
}

async fn terminal_agent(daemon: &Daemon, session: &str) -> Result<Option<String>, Error> {
    if !session.starts_with("tmux-") {
        return Ok(None);
    }
    #[cfg(any(unix, windows))]
    {
        let muster_terminal::Terminal::Tmux(service) = daemon.tmux.as_ref() else {
            unreachable!()
        };
        return Ok(Some(service.agent_session(session).await?));
    }
    #[cfg(not(any(unix, windows)))]
    Err(Error::Unavailable(muster_agent::display!(
        daemon_errors::MANAGED_TERMINAL_UNAVAILABLE
    )))
}
async fn ordinary_terminal_request(daemon: &Daemon, request: &Req) -> Result<(), Error> {
    let session = match request {
        Req::TerminalAttach(r) => &r.session,
        Req::TerminalInput(r) => &r.session,
        Req::TerminalHistory(r) => &r.session,
        Req::TerminalResize(r) => &r.session,
        Req::TerminalClose(r) => &r.session,
        _ => return Ok(()),
    };
    if let Some(agent) = terminal_agent(daemon, session).await? {
        crate::multica::ownership::ordinary(daemon, &agent)?;
    }
    Ok(())
}

/// Ownership is checked for local callers too, before any provider action.
fn ordinary_agent_request(daemon: &Daemon, request: &Req) -> Result<(), Error> {
    let session = match request {
        Req::AgentHandoff(r) => r.session.clone(),
        Req::AgentSideQuestion(r) => r.session.clone(),
        Req::AgentWatch(r) if r.session.is_empty() => return Ok(()),
        Req::AgentSendStatus(_)
        | Req::AgentConfirmDelivered(_)
        | Req::AgentWatch(_)
        | Req::AgentMessages(_)
        | Req::AgentFiles(_)
        | Req::AgentFile(_)
        | Req::AgentGit(_)
        | Req::AgentChatOptions(_)
        | Req::AgentChatSetOptions(_)
        | Req::AgentSend(_)
        | Req::AgentRespond(_)
        | Req::AgentInterrupt(_)
        | Req::AgentComplete(_)
        | Req::AgentOrganize(_)
        | Req::AgentInspect(_)
        | Req::AgentEndProcess(_) => session_provider(daemon, request)?.0,
        Req::AgentChatOpen(r) if !r.chat.is_empty() => native_session(daemon, request)?,
        Req::AgentTerminal(r) => r.session.clone(),
        Req::TerminalRun(r) => r.session.clone(),
        Req::TerminalRuns(r) => r.session.clone(),
        Req::LockedUsePrepare(r) => {
            if let Some(inner) = r
                .operation
                .as_ref()
                .and_then(muster_proto::locked_use::request)
            {
                ordinary_agent_request(daemon, &inner)?;
            }
            return Ok(());
        }
        _ => return Ok(()),
    };
    crate::multica::ownership::ordinary(daemon, &session)
}

/// Whether a remote caller must attach a presence proof to `req` because
/// its permission is high-risk. Clients decide whether to ask for local
/// authentication from this same table, so the two cannot drift apart.
pub fn needs_presence(req: &Req) -> bool {
    matches!(access_for(req), Access::Need(permission) if permission.high_risk())
}

/// One `authorize` decision for a remote caller, verifying the presence
/// proof a high-risk permission asks for.
fn admit(
    daemon: &Daemon,
    ctx: &Context,
    peer: &DeviceId,
    request: &Req,
    permission: &Permission,
) -> Result<(), Error> {
    let target = crate::desk::target(daemon, daemon.platform().locked());
    let roster = daemon.roster().read().unwrap();
    let state = roster.state();
    let policy = daemon.policy().read().unwrap();
    match authorize(state, peer, permission, &policy, &target) {
        Decision::Allow => Ok(()),
        Decision::Deny(reason) => Err(Error::Unauthorized(
            format!("{permission}: {reason}").into(),
        )),
        Decision::NeedsPresence => {
            let Some(key) = state
                .active(peer)
                .and_then(|member| member.record.presence_key.as_ref())
            else {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::PRESENCE_KEY_MISSING,
                    permission = permission
                )));
            };
            if ctx.presence.is_empty() {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::PRESENCE_PROOF_REQUIRED,
                    permission = permission
                )));
            }
            key.verify(&ctx.presence_message(request), &ctx.presence)
                .map_err(|_| {
                    Error::Unauthorized(muster_agent::display!(
                        daemon_errors::PRESENCE_PROOF_INVALID,
                        permission = permission
                    ))
                })
        }
    }
}

/// The agent session a request names, and its provider if it exists.
fn session_provider(daemon: &Daemon, request: &Req) -> Result<(String, Option<String>), Error> {
    let session = match request {
        Req::AgentHandoff(r) => r.session.clone(),
        Req::AgentSideQuestion(r) => r.session.clone(),
        Req::AgentSendStatus(r) | Req::AgentConfirmDelivered(r) => r.session.clone(),
        Req::AgentWatch(r) => r.session.clone(),
        Req::AgentMessages(r) => r.session.clone(),
        Req::AgentFiles(r) => r.session.clone(),
        Req::AgentFile(r) => r.session.clone(),
        Req::AgentGit(r) => r.session.clone(),
        Req::AgentChatOptions(r) => r.session.clone(),
        Req::AgentChatSetOptions(r) => r.session.clone(),
        Req::AgentEndProcess(r) => r.session.clone(),
        Req::AgentSend(_)
        | Req::AgentRespond(_)
        | Req::AgentInterrupt(_)
        | Req::AgentComplete(_)
        | Req::AgentOrganize(_)
        | Req::AgentInspect(_) => native_session(daemon, request)?,
        _ => {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::NOT_AGENT_SESSION_REQUEST
            )));
        }
    };
    let provider = agent_of(daemon)?.session_provider(&session);
    Ok((session, provider))
}

async fn wait_for_live_label(agent: &muster_agent::AgentService, session: &str) {
    let mut events = agent.watch_events(true);
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        // Subscribe before checking again so a commit cannot be missed.
        while agent.pending_catalog_label(session).is_some() {
            if matches!(
                events.recv().await,
                Err(tokio::sync::broadcast::error::RecvError::Closed)
            ) {
                break;
            }
        }
    })
    .await;
}

/// What one pass of visibility checks over many sessions shares: Multica
/// ownership read once, and each provider's grant asked once (ADR 0009).
/// Make one for each pass: a later pass must read both again.
struct VisibilityPass {
    /// `None` when the store could not be read: nothing is shown.
    ownership: Option<crate::multica::ownership::Ownership>,
    grants: std::cell::RefCell<std::collections::HashMap<String, bool>>,
}

/// Which agent providers the caller may see. Asked again on every use, so a
/// narrowed grant reaches streams already open; the lock state stays the
/// one the request was admitted under.
struct AgentVisibility<'a> {
    daemon: &'a Daemon,
    peer: Option<DeviceId>,
    target: TargetState,
}

impl<'a> AgentVisibility<'a> {
    fn new(daemon: &'a Daemon, ctx: &Context) -> Self {
        Self {
            daemon,
            peer: match ctx.principal {
                Principal::Remote(peer) => Some(peer),
                _ => None,
            },
            target: crate::desk::target(daemon, daemon.platform().locked()),
        }
    }

    /// `None` asks whether any provider is still visible.
    fn allows(&self, provider: Option<&str>) -> bool {
        let Some(peer) = &self.peer else {
            return true;
        };
        let roster = self.daemon.roster().read().unwrap();
        let policy = self.daemon.policy().read().unwrap();
        authorize(
            roster.state(),
            peer,
            &Permission::Agent {
                provider: provider.map(str::to_owned),
                control: false,
            },
            &policy,
            &self.target,
        )
        .is_allow()
    }

    /// The checks of one pass over many sessions, read now.
    fn pass(&self) -> VisibilityPass {
        VisibilityPass {
            ownership: crate::multica::ownership::Ownership::read(self.daemon).ok(),
            grants: Default::default(),
        }
    }

    /// [`Self::allows`] for one provider, asked once in a pass.
    fn allowed(&self, pass: &VisibilityPass, provider: &str) -> bool {
        if let Some(&allowed) = pass.grants.borrow().get(provider) {
            return allowed;
        }
        let allowed = self.allows(Some(provider));
        pass.grants
            .borrow_mut()
            .insert(provider.to_owned(), allowed);
        allowed
    }

    fn session(&self, agent: &muster_agent::AgentService, session: &str) -> bool {
        self.session_in(&self.pass(), agent, session)
    }

    fn session_in(
        &self,
        pass: &VisibilityPass,
        agent: &muster_agent::AgentService,
        session: &str,
    ) -> bool {
        pass.ownership
            .as_ref()
            .is_some_and(|ownership| ownership.ordinary(self.daemon, session).is_ok())
            && (self.peer.is_none()
                || agent
                    .session_provider(session)
                    .is_some_and(|provider| self.allowed(pass, &provider)))
    }

    fn project(
        &self,
        agent: &muster_agent::AgentService,
        row: v1::AgentSession,
    ) -> Option<v1::AgentSession> {
        self.project_in(&self.pass(), agent, row)
    }

    fn project_in(
        &self,
        pass: &VisibilityPass,
        agent: &muster_agent::AgentService,
        mut row: v1::AgentSession,
    ) -> Option<v1::AgentSession> {
        if !self.session_in(pass, agent, &row.id) {
            return None;
        }
        let descendants = row.subagents.len() + row.subsessions.len();
        row.subagents = row
            .subagents
            .into_iter()
            .filter_map(|child| self.project_in(pass, agent, child))
            .collect();
        row.subsessions = row
            .subsessions
            .into_iter()
            .filter_map(|child| self.project_in(pass, agent, child))
            .collect();
        if descendants != row.subagents.len() + row.subsessions.len() {
            row.descendant_activity.clear();
        }
        if !row.parent_session_id.is_empty()
            && !self.session_in(pass, agent, &row.parent_session_id)
        {
            row.parent_session_id.clear();
            row.parent_title.clear();
        }
        Some(row)
    }

    fn sections(&self, agent: &muster_agent::AgentService) -> Vec<v1::AgentSection> {
        agent
            .sections()
            .into_iter()
            .filter(|s| self.allows(Some(&s.provider)))
            .collect()
    }
    fn snapshot(&self, agent: &muster_agent::AgentService) -> v1::AgentSessionPage {
        let snapshot = agent.catalog_snapshot();
        self.visible_page(agent, snapshot.sessions, snapshot.sections, &[])
    }

    fn can_preview_label(&self, row: &v1::AgentSession) -> bool {
        self.preview_allowed(&self.pass(), row)
    }

    fn preview_allowed(&self, pass: &VisibilityPass, row: &v1::AgentSession) -> bool {
        self.allowed(pass, &row.provider)
            && pass
                .ownership
                .as_ref()
                .is_some_and(|o| o.ordinary(self.daemon, &row.id).is_ok())
    }

    fn visible_page(
        &self,
        agent: &muster_agent::AgentService,
        sessions: impl IntoIterator<Item = v1::AgentSession>,
        sections: impl IntoIterator<Item = v1::AgentSection>,
        preview: &[v1::AgentSession],
    ) -> v1::AgentSessionPage {
        let pass = self.pass();
        let mut sessions: Vec<_> = sessions
            .into_iter()
            .filter_map(|s| self.project_in(&pass, agent, s))
            .collect();
        // Before discovery, the live provider lookup cannot answer. Filter
        // these display-only roots with the current provider grant and the
        // ownership store's deny-by-ID check, before grouping and counting.
        if !preview.is_empty() {
            for row in preview {
                if self.preview_allowed(&pass, row)
                    && !sessions.iter().any(|live| live.id == row.id)
                {
                    sessions.push(row.clone());
                }
            }
            sessions.sort_by_key(|s| std::cmp::Reverse(s.updated_unix));
        }
        v1::AgentSessionPage {
            sessions,
            sections: sections
                .into_iter()
                .filter(|s| self.allowed(&pass, &s.provider))
                .collect(),
            ..Default::default()
        }
    }

    /// A watching client's page, from the shared catalog, and that
    /// catalog's number.
    fn catalog_page(
        &self,
        agent: &muster_agent::AgentService,
        watch: &muster_agent::CatalogWatch,
        request: &v1::AgentWatchRequest,
        shown_sessions: &mut std::collections::BTreeSet<String>,
    ) -> Result<(u64, v1::AgentSessionPage, bool), Error> {
        let (generation, shared) = agent.watched_catalog(watch);
        let preview = if request.catalog_only {
            shared.preview.as_deref().unwrap_or_default()
        } else {
            &[]
        };
        let mut snapshot = self.visible_page(
            agent,
            shared.sessions.iter().cloned(),
            shared.sections.iter().cloned(),
            preview,
        );
        agent.merge_bound_transcripts(&mut snapshot.sessions);
        for row in &snapshot.sessions {
            session_ids(row, shown_sessions);
        }
        let page = if request.grouped {
            let page = if request.provider_pages {
                muster_agent::catalog::provider_page
            } else {
                muster_agent::catalog::page
            };
            page(
                snapshot.sessions,
                snapshot.sections,
                "",
                "",
                &request.visible_sessions,
            )?
        } else {
            let limit = if request.catalog_only && request.limit != 0 {
                request.limit.min(1000) as usize
            } else {
                200
            };
            snapshot.sessions.truncate(limit);
            snapshot
        };
        Ok((
            generation,
            page,
            request.catalog_only && shared.preview.is_some(),
        ))
    }

    /// Newest sessions first, as `AgentService::list` pages them, from the
    /// visible providers only. AgentList and search show no side chat; they
    /// are reached through their parent (ADR 0007).
    fn list(
        &self,
        agent: &muster_agent::AgentService,
        provider: Option<Provider>,
    ) -> Vec<v1::AgentSession> {
        // Filter every provider, including independent adapters, before limiting.
        let pass = self.pass();
        let mut sessions: Vec<_> = agent
            .list(provider, usize::MAX)
            .into_iter()
            .filter(muster_agent::catalog::listed)
            .filter_map(|session| self.project_in(&pass, agent, session))
            .collect();
        sessions.sort_by(|a, b| {
            b.updated_unix
                .cmp(&a.updated_unix)
                .then_with(|| a.id.cmp(&b.id))
        });
        sessions
    }
}

fn session_ids(row: &v1::AgentSession, ids: &mut std::collections::BTreeSet<String>) {
    ids.insert(row.id.clone());
    for child in row.subagents.iter().chain(&row.subsessions) {
        session_ids(child, ids);
    }
}

/// Runs an idempotent mutation under the ledger when it carries an op_id.
/// `tracked` operations run under Shared Rust delivery tracking: if they are
/// interrupted (Locked Use stop, RPC cancellation) before any submission
/// could have started, the ledger records them as rejected instead of
/// leaving an undecidable pending row. `subject` names the target in logs;
/// no request body is ever logged.
pub(crate) async fn ledgered<F>(
    daemon: &Daemon,
    op_id: &str,
    kind: &str,
    subject: &str,
    tracked: bool,
    body: &[u8],
    run: F,
) -> Result<Resp, Error>
where
    F: Future<Output = Result<String, Error>>,
{
    let result_subject = subject.to_owned();
    let subject: String = subject.chars().take(8).collect();
    let delivery = muster_agent::control_guard::current_delivery().unwrap_or_default();
    if op_id.is_empty() {
        let outcome = if tracked {
            delivery.scope(run).await
        } else {
            run.await
        };
        let category = crate::send_report::category(kind, outcome.as_ref().err());
        let result = match settle(outcome, tracked.then_some(&delivery)) {
            Settled::Applied(id) => op_result(Status::Applied, "", id),
            Settled::Rejected(message, unconfirmed) => {
                crate::send_report::record(daemon, category);
                rejected(message, unconfirmed)
            }
            Settled::Unknown(message) => op_result(Status::Unknown, message, ""),
        };
        let result = with_recovery(result, tracked.then_some(&delivery));
        log_outcome(kind, "-", &subject, &result);
        return Ok(result);
    }
    let ledger = daemon.store().ledger();
    let result = match ledger.begin(op_id, kind, body)? {
        Begin::Fresh => {
            delivery.set_operation(op_id);
            if tracked && kind == "agent.send" {
                let store = daemon.store.clone();
                let operation = op_id.to_owned();
                let hash = muster_store::Ledger::body_hash(body);
                let persist = move |id: &str| {
                    store
                        .ledger()
                        .confirm(&operation, "agent.send", &hash, id.as_bytes())
                        .map_err(|error| muster_agent::Error::Io(error.to_string()))
                };
                if let Some(app) = muster_agent::desktop_chat::app_of(&result_subject) {
                    delivery.set_chat_confirmation(Arc::new(move |resolved| {
                        use muster_agent::desktop_chat::{app_of, is_new_session};
                        if app_of(resolved) != Some(app)
                            || is_new_session(resolved)
                            || (!is_new_session(&result_subject) && resolved != result_subject)
                        {
                            return Err(muster_agent::Error::Conflict(muster_agent::display!(
                                daemon_errors::INVALID_RECEIPT
                            )));
                        }
                        persist(resolved)
                    }));
                } else {
                    #[cfg(target_os = "macos")]
                    {
                        use muster_proto::Message;
                        let store = daemon.store.clone();
                        let session = result_subject.clone();
                        let operation = op_id.to_owned();
                        if let Ok(original) = v1::AgentSendRequest::decode(body)
                            && original.attachments.is_empty()
                            && original.session == session
                            && original.op_id == operation
                        {
                            delivery.set_checkpoint(Arc::new(move |text, data| {
                                if muster_agent::native_send::composer_text(&original.text, false)?
                                    .trim_end()
                                    != text.trim_end()
                                {
                                    return Ok(());
                                }
                                store
                                    .ledger()
                                    .arm_send(&operation, &hash, &session, data)
                                    .map_err(|e| muster_agent::Error::Io(e.to_string()))
                            }));
                        }
                    }
                    delivery.set_confirmation(Arc::new(move || persist(&result_subject)));
                }
            }
            let mut interrupted = Interrupted {
                daemon,
                op_id,
                kind,
                subject: &subject,
                delivery: tracked.then(|| delivery.clone()),
                settled: false,
            };
            let outcome = if tracked {
                delivery.scope(run).await
            } else {
                run.await
            };
            interrupted.settled = true;
            let category = crate::send_report::category(kind, outcome.as_ref().err());
            let result = match settle(outcome, tracked.then_some(&delivery)) {
                Settled::Applied(id) => {
                    ledger.confirm(
                        op_id,
                        kind,
                        &muster_store::Ledger::body_hash(body),
                        id.as_bytes(),
                    )?;
                    op_result(Status::Applied, "", id)
                }
                // Stays pending: undecidable, never replayed for this op_id.
                Settled::Unknown(message) => op_result(Status::Unknown, message, ""),
                Settled::Rejected(message, unconfirmed) => {
                    ledger.reject(op_id, message.as_bytes())?;
                    crate::send_report::record(daemon, category);
                    rejected(message, unconfirmed)
                }
            };
            with_recovery(result, tracked.then_some(&delivery))
        }
        Begin::Duplicate(result) => {
            let text = result
                .map(|r| String::from_utf8_lossy(&r).into_owned())
                .unwrap_or_default();
            match ledger.status(op_id)?.as_deref() {
                Some("rejected") => op_result(Status::Rejected, text, ""),
                _ => op_result(Status::Duplicate, "", text),
            }
        }
        Begin::Conflict => op_result(Status::Rejected, "op_id reused with a different body", ""),
        Begin::Unknown => op_result(
            Status::Unknown,
            "outcome undecidable after a crash; not retried",
            "",
        ),
    };
    log_outcome(kind, op_id, &subject, &result);
    Ok(result)
}

enum Settled {
    Applied(String),
    /// Definitely not submitted; the requester may decide to send again.
    /// With the token of the unconfirmed earlier write that blocked it.
    Rejected(Text, Option<String>),
    /// A submission may have happened; the op stays undecidable.
    Unknown(Text),
}

/// One classification for every ledgered mutation, with or without op_id.
/// A tracked operation that never reached a delivery-capable press was not
/// sent, even when its controller reported an unknown outcome (e.g. an
/// earlier write to the same session is unconfirmed). Once a press may have
/// happened an unknown outcome is kept, never downgraded to "not sent".
fn settle(
    outcome: Result<String, Error>,
    delivery: Option<&muster_agent::control_guard::Delivery>,
) -> Settled {
    match outcome {
        Ok(id) => Settled::Applied(id),
        Err(Error::UnknownOutcome(message)) if delivery.is_some_and(|d| d.not_started()) => {
            Settled::Rejected(
                muster_agent::display_text::keyed_with(
                    muster_i18n::k::daemon_errors::NOT_SENT,
                    &[],
                    &[("message", message)],
                ),
                None,
            )
        }
        Err(Error::UnknownOutcome(message)) => Settled::Unknown(message),
        Err(error) => {
            let unconfirmed = match &error {
                Error::Unconfirmed { operation, .. } => Some(operation.clone()),
                _ => None,
            };
            Settled::Rejected(error.text(), unconfirmed)
        }
    }
}

/// The failure reason otherwise reaches only the requester and the ledger.
fn log_outcome(kind: &str, op_id: &str, subject: &str, result: &Resp) {
    let Resp::OpResult(r) = result else { return };
    let mut message: String = r.message.chars().take(240).collect();
    if !r.recovery.is_empty() {
        message = format!("{message} (recovery={})", r.recovery);
    }
    match Status::try_from(r.status) {
        Ok(Status::Applied) => log::info!("ledger {kind} op={op_id} target={subject}: applied"),
        Ok(Status::Duplicate) => {
            log::info!("ledger {kind} op={op_id} target={subject}: duplicate of applied result")
        }
        Ok(Status::Unknown) => {
            log::warn!("ledger {kind} op={op_id} target={subject}: outcome unknown: {message}")
        }
        _ => log::warn!("ledger {kind} op={op_id} target={subject}: rejected: {message}"),
    }
}

/// Settles a ledger row whose operation future was dropped mid-flight.
struct Interrupted<'a> {
    daemon: &'a Daemon,
    op_id: &'a str,
    kind: &'a str,
    subject: &'a str,
    delivery: Option<muster_agent::control_guard::Delivery>,
    settled: bool,
}
impl Drop for Interrupted<'_> {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let (kind, op_id, subject) = (self.kind, self.op_id, self.subject);
        if self.delivery.as_ref().is_some_and(|d| d.not_started()) {
            let message = format!("{INTERRUPTED_NOT_STARTED}; not sent");
            match self
                .daemon
                .store()
                .ledger()
                .reject(op_id, message.as_bytes())
            {
                Ok(()) => log::warn!(
                    "ledger {kind} op={op_id} target={subject}: interrupted before any submission; recorded as rejected"
                ),
                Err(error) => log::warn!(
                    "ledger {kind} op={op_id} target={subject}: interrupted before any submission; ledger update failed: {error}"
                ),
            }
        } else {
            log::warn!(
                "ledger {kind} op={op_id} target={subject}: interrupted after a possible submission; outcome unknown"
            );
        }
    }
}

pub(crate) const INTERRUPTED_NOT_STARTED: &str =
    "operation interrupted before any provider submission";

/// Partition local state by authenticated caller, never by a request field.
fn caller_key(ctx: &Context) -> String {
    match ctx.principal {
        Principal::Remote(peer) => hex::encode(peer.0),
        _ => "local".into(),
    }
}

pub(crate) fn gateway_authorized(d: &Daemon, agent: &str, caller: &str) -> bool {
    if matches!(caller, "local" | "multica") {
        return true;
    }
    let Ok(peer) = DeviceId::from_hex(caller) else {
        return false;
    };
    let Some(cli) = muster_core::apps::native_cli_for_agent(agent) else {
        return false;
    };
    let target = crate::desk::target(d, d.platform().locked());
    let roster = d.roster().read().unwrap();
    let state = roster.state();
    state
        .active(&peer)
        .is_some_and(|m| !m.record.kind.controlled_only())
        && authorize(
            state,
            &peer,
            &Permission::Agent {
                provider: Some(cli.provider.into()),
                control: true,
            },
            &d.policy().read().unwrap(),
            &target,
        )
        .is_allow()
}

async fn report_prepare(
    daemon: &Arc<Daemon>,
    ctx: &Context,
    request: v1::ReportPrepareRequest,
) -> Result<v1::ReportPrepared, Error> {
    if request.sessions.len() > crate::report::MAX_SESSIONS {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::TOO_MANY_SESSIONS,
            max = crate::report::MAX_SESSIONS
        )));
    }
    let visibility = AgentVisibility::new(daemon, ctx);
    let mut sessions = Vec::with_capacity(request.sessions.len());
    for id in &request.sessions {
        let agent = agent_of(daemon)?;
        let provider = agent.session_provider(id).ok_or_else(|| {
            Error::NotFound(muster_agent::display!(
                daemon_errors::SESSION_MISSING,
                session = id
            ))
        })?;
        if !visibility.allows(Some(&provider)) {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::AGENT_NOT_GRANTED,
                provider = provider
            )));
        }
        let page = agent
            .history_page(&v1::AgentMessagesRequest {
                session: id.clone(),
                tail: crate::report::SESSION_TAIL,
                ..Default::default()
            })
            .await?;
        sessions.push(crate::report::Session {
            provider,
            id: id.clone(),
            messages: page.messages,
        });
    }
    crate::report::prepare(
        daemon,
        caller_key(ctx),
        sessions,
        &request.description,
        request.logs,
    )
}

fn agent_of(daemon: &Daemon) -> Result<&Arc<muster_agent::AgentService>, Error> {
    daemon.agent().ok_or_else(|| {
        Error::Unavailable(muster_agent::display!(
            daemon_errors::AGENT_SERVICE_OFF_DEVICE
        ))
    })
}

fn tmux_agent(request: &Req) -> Option<&str> {
    match request {
        Req::AgentTerminal(r) => Some(&r.session),
        Req::TerminalRun(r) => Some(&r.session),
        Req::TerminalRuns(r) => Some(&r.session),
        _ => None,
    }
}
fn tmux_request(request: &Req) -> bool {
    match request {
        Req::AgentTerminal(_) | Req::TerminalRun(_) | Req::TerminalRuns(_) => true,
        Req::TerminalAttach(r) => r.session.starts_with("tmux-"),
        Req::TerminalInput(r) => r.session.starts_with("tmux-"),
        Req::TerminalResize(r) => r.session.starts_with("tmux-"),
        Req::TerminalHistory(r) => r.session.starts_with("tmux-"),
        Req::TerminalClose(r) => r.session.starts_with("tmux-"),
        _ => false,
    }
}
fn terminal_for<'a>(
    daemon: &'a Daemon,
    session: &'a str,
) -> Result<(&'a Arc<muster_terminal::Terminal>, &'a str), Error> {
    if session.starts_with("tmux-") {
        #[cfg(any(unix, windows))]
        {
            return Ok((&daemon.tmux, session));
        }
        #[cfg(not(any(unix, windows)))]
        {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::TMUX_REQUIRES_UNIX_HOST
            )));
        }
    }
    crate::native_terminals::resolve(daemon, session)
}

/// Where a forwarded connection goes on the member.
#[derive(Clone, Debug)]
enum Target {
    Port(u16),
    /// Its web window, by origin (ADR 0024).
    Window(String),
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Target::Port(port) => write!(f, "127.0.0.1:{port}"),
            Target::Window(origin) => write!(f, "the window onto {origin}"),
        }
    }
}

/// The member's refusal, as the browser reading the window will show it.
async fn refuse_reader(tcp: &mut tokio::net::TcpStream, why: &str) -> std::io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // Take the request off the socket first: closing one with unread bytes
    // resets it, and the reader would see a reset instead of the reason.
    let mut request = [0u8; 8192];
    let _ = tokio::time::timeout(Duration::from_millis(500), tcp.read(&mut request)).await;
    let body = format!("{why}\n");
    let head = format!(
        "HTTP/1.1 403 Forbidden\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    tcp.write_all(head.as_bytes()).await?;
    tcp.write_all(body.as_bytes()).await?;
    tcp.shutdown().await
}

async fn dispatch(
    daemon: &Arc<Daemon>,
    ctx: &Context,
    request: Req,
    events: EventSink,
) -> Result<Resp, Error> {
    Ok(match request {
        Req::DevicePresence(r) => Resp::PresenceInfo(daemon.register_presence(r)?),
        Req::NetworkPresence(r) => Resp::PresenceInfo(daemon.enroll_presence(r).await?),
        Req::DeviceInstallPresence(r) => {
            daemon.import_presence(
                daemon.device_id(),
                &r.enrollment.ok_or_else(|| {
                    Error::Invalid(muster_agent::display!(
                        daemon_errors::MISSING_PRESENCE_ENROLLMENT
                    ))
                })?,
            )?;
            Resp::Ack(v1::Ack {})
        }
        // ------------------------------------------------------------ device
        Req::DesktopSession(r) => {
            let editing = matches!(
                r.action,
                Some(v1::desktop_session_request::Action::RememberAccess(_))
            );
            crate::desktop_session::run(daemon, r, events).await?;
            if editing {
                Resp::NetworkStatus(daemon.local_network_status())
            } else {
                Resp::Ack(v1::Ack {})
            }
        }
        Req::DesktopUpdateLease(r) => {
            // The automatic updater never interrupts work in progress; it
            // asks again a minute later (ADR 0021).
            if r.unattended
                && let Some(reason) = daemon.update_deferral()
            {
                return Err(Error::Busy(reason.into()));
            }
            daemon.locked_use.update_lease(events).await?
        }
        Req::LockedUsePrepare(r) => {
            let Principal::Remote(peer) = ctx.principal else {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::USE_ENROLLED_REMOTE_DEVICE_LOCKED_USE
                )));
            };
            daemon
                .locked_use
                .prepare(
                    daemon.clone(),
                    peer,
                    r.operation.ok_or_else(|| {
                        Error::Invalid(muster_agent::display!(daemon_errors::NO_OPERATION))
                    })?,
                )
                .await?
        }
        Req::LockedUseExecute(r) => {
            let Principal::Remote(peer) = ctx.principal else {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::REMOTE_MEMBER_REQUIRED
                )));
            };
            daemon
                .locked_use
                .execute(peer, r, events.cancelled().clone())
                .await?
        }
        Req::LockedUseCancel(r) => {
            let Principal::Remote(peer) = ctx.principal else {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::REMOTE_MEMBER_REQUIRED
                )));
            };
            let reason = muster_core::locked_use::CancelReason::parse(&r.reason);
            daemon.locked_use.cancel(peer, &r.nonce, reason).await?
        }
        Req::LockedUseRenew(r) => {
            let Principal::Remote(peer) = ctx.principal else {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::REMOTE_MEMBER_REQUIRED
                )));
            };
            daemon.locked_use.renew(peer, &r.nonce).await?
        }
        Req::LockedUseExtend(r) => {
            let Principal::Remote(peer) = ctx.principal else {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::REMOTE_MEMBER_REQUIRED
                )));
            };
            daemon.locked_use.extend(peer, r).await?
        }
        Req::MulticaMutation(r) => crate::multica::operations::mutate(daemon, r).await?,
        Req::MulticaService(r) => {
            Resp::MulticaService(crate::multica::service::configure(daemon, ctx, r).await?)
        }
        Req::MulticaBrowse(r) => {
            let policy = daemon.policy().read().unwrap().clone();
            let roster_before = daemon.roster().read().unwrap().state().clone();
            let allowed =
                matches!(ctx.principal, Principal::Remote(_)).then_some(&policy.multica_workspaces);
            let page = daemon.multica.browse_scoped(r.clone(), allowed).await?;
            crate::multica::service::authorize(
                daemon,
                ctx,
                (!page.workspace_id.is_empty()).then_some(page.workspace_id.as_str()),
                false,
            )?;
            if matches!(ctx.principal, Principal::Remote(_))
                && (*daemon.policy().read().unwrap() != policy
                    || daemon.roster().read().unwrap().state() != &roster_before)
            {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::MULTICA_SHARING_CHANGED_DURING_REQUEST_REFRESH
                )));
            }
            Resp::MulticaPage(page)
        }
        Req::Multica(r) => Resp::Multica(daemon.multica.request(r, &daemon.socket_path()).await?),
        Req::Ax(r) => Resp::Ax(Box::pin(crate::ax_agent::ax(daemon, r)).await?),
        Req::Llm(r) => Resp::Llm(Box::pin(crate::llm::request(daemon, r, caller_key(ctx))).await?),
        Req::AxAgent(r) => Resp::AxAgent(Box::pin(crate::ax_agent::request(daemon, r)).await?),
        Req::DirectoryList(r) => Resp::DirectoryList(crate::directories::list(r).await?),
        Req::ReportPrepare(r) => {
            Resp::ReportPrepared(Box::pin(report_prepare(daemon, ctx, r)).await?)
        }
        Req::ReportSubmit(r) => {
            Resp::ReportFiled(Box::pin(crate::report::submit(daemon, caller_key(ctx), &r)).await?)
        }
        Req::VoiceInput(r) => Resp::VoiceInput(Box::pin(crate::voice::request(daemon, r)).await?),
        Req::Transcribe(r) => {
            Resp::Transcript(Box::pin(crate::voice::transcribe(daemon, r)).await?)
        }
        Req::BrowserSetup(r) => {
            Resp::BrowserStatus(crate::browser::setup(daemon, r.install).await?)
        }
        Req::BrowserCall(r) => crate::browser::call(daemon, r).await?,
        Req::DeviceInfo(_) => Resp::DeviceInfo(daemon.device_info()),
        Req::DiagnosticsUpload(r) => {
            Resp::DiagnosticsSaved(crate::diagnostics::upload(daemon, ctx, r)?)
        }
        Req::DeviceWatch(_) => {
            let mut changes = daemon.subscribe_changes();
            let mut last_status = None;
            let mut last_policy = None;
            let mut last_device_state = None;
            loop {
                let status = daemon.network_status();
                if last_status.as_ref() != Some(&status) {
                    events
                        .send(v1::event::Ev::NetworkStatus(status.clone()))
                        .await?;
                    last_status = Some(status);
                }
                let policy = daemon.policy_view_for(ctx.principal);
                if last_policy.as_ref() != Some(&policy) {
                    events.send(v1::event::Ev::Policy(policy.clone())).await?;
                    last_policy = Some(policy);
                }
                if last_device_state
                    .is_none_or(|at: std::time::Instant| at.elapsed() >= Duration::from_secs(2))
                {
                    events
                        .send(v1::event::Ev::DeviceState(daemon.device_state()))
                        .await?;
                    last_device_state = Some(std::time::Instant::now());
                }
                tokio::select! {
                    _ = events.cancelled().cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                    r = changes.recv() => { if matches!(r, Err(tokio::sync::broadcast::error::RecvError::Closed)) { break; } }
                }
            }
            Resp::Ack(v1::Ack {})
        }

        // ----------------------------------------------------------- network
        Req::NetworkStatus(_) => Resp::NetworkStatus(match ctx.principal {
            Principal::Local => daemon.local_network_status(),
            Principal::Remote(_) => daemon.network_status(),
        }),
        Req::NetworkRetryVnet(_) => {
            daemon.observe_vnet_start(true).await?;
            Resp::Ack(v1::Ack {})
        }
        Req::NetworkRefresh(_) => {
            daemon.refresh_presence();
            Resp::NetworkStatus(daemon.network_status())
        }
        Req::NetworkReaddress(r) => {
            daemon.readdress_network(&r.vnet_cidr, &r.addresses)?;
            Resp::NetworkStatus(daemon.network_status())
        }
        Req::NetworkCreate(r) => {
            daemon.create_network(&r.name, &r.vnet_cidr).await?;
            Resp::NetworkStatus(daemon.network_status())
        }
        Req::NetworkInvite(r) => {
            let invite = daemon.make_invite(r.ttl_secs)?;
            Resp::InviteText(v1::InviteText {
                text: invite.encode(),
                expires_unix: invite.expires_unix,
            })
        }
        Req::NetworkJoin(r) => {
            let sink = events.clone();
            let (tx, mut rx) =
                tokio::sync::mpsc::unbounded_channel::<(v1::join_progress::Phase, String)>();
            let forward = tokio::spawn(async move {
                while let Some((phase, message)) = rx.recv().await {
                    let _ = sink
                        .send(v1::event::Ev::JoinProgress(v1::JoinProgress {
                            phase: phase as i32,
                            message,
                        }))
                        .await;
                }
            });
            let progress = move |phase, message| {
                let _ = tx.send((phase, message));
            };
            let outcome = daemon
                .join(&r.invite_text, &r.device_name, &r.device_kind, &progress)
                .await;
            drop(progress);
            let _ = forward.await;
            match outcome {
                Ok(()) => Resp::NetworkStatus(daemon.network_status()),
                Err(error) => {
                    events
                        .send(v1::event::Ev::JoinProgress(v1::JoinProgress {
                            phase: v1::join_progress::Phase::Failed as i32,
                            message: error.to_string(),
                        }))
                        .await?;
                    return Err(error);
                }
            }
        }
        Req::NetworkPending(_) => Resp::PendingJoins(daemon.pending_joins()),
        Req::NetworkDecide(r) => {
            daemon.decide(&r.device_id, r.approve, &r.scopes, &r.reason)?;
            Resp::Ack(v1::Ack {})
        }
        Req::NetworkRemove(r) => {
            daemon.remove_member(&r.device_id)?;
            Resp::NetworkStatus(daemon.network_status())
        }
        Req::NetworkRename(r) => {
            daemon.rename_member(&r.device_id, &r.name)?;
            Resp::NetworkStatus(daemon.network_status())
        }
        Req::NetworkSetScopes(r) => {
            daemon
                .set_scopes_checked(&r.device_id, &r.scopes, &r.role)
                .await?;
            Resp::NetworkStatus(daemon.network_status())
        }
        Req::DeviceSetBlackout(r) => {
            let mode = daemon.blackout.as_ref().ok_or_else(|| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::DISPLAY_BLACKOUT_UNAVAILABLE
                ))
            })?;
            mode.set(daemon.store(), r.on, daemon.platform().locked())?;
            Resp::Ack(v1::Ack {})
        }
        Req::DeviceSetCover(r) => {
            daemon.set_privacy_cover(r.on).await;
            Resp::DeviceInfo(daemon.device_info())
        }
        Req::AuthorizeLoginKey(r) => {
            crate::authorized_keys::authorize(daemon, &r.blob)?;
            Resp::Ack(v1::Ack {})
        }
        Req::DeviceDebug(r) => {
            let text = match r.what.as_str() {
                #[cfg(target_os = "macos")]
                "desktop-display-sample" => {
                    crate::desktop_session::host::display_sample(daemon).await?
                }
                "unlock-probe" | "unlock-key-probe" => daemon.locked_use.probe_unlock().await?,
                "locked-inspect" => {
                    return crate::inspection::inspect(daemon, &r.arg, events.cancelled()).await;
                }
                "ax-question" => agent_of(daemon)?.question_diagnostic(&r.arg)?,
                "idle-compact" => crate::idle_compact::debug(daemon, &r.arg)?,
                "orca-start" => crate::orca_start::debug(daemon, &r.arg)?,
                "key-route" => crate::key_route::debug(daemon, &r.arg)?,
                "ax-backend" => crate::ax_backend::debug(daemon, &r.arg)?,
                // The DDC requests this musterd sent lately (ADR 0017).
                "monitors-ddc-log" => {
                    let monitors = daemon.monitors().ok_or_else(|| {
                        Error::Unavailable(muster_agent::display!(
                            daemon_errors::DEVICE_DOES_NOT_CONTROL_DISPLAY_BRIGHTNESS
                        ))
                    })?;
                    let log = monitors.ddc_log().await;
                    log.iter().map(|entry| format!("{entry}\n")).collect()
                }
                // The reconnect musterd makes when no display is left
                // active: its state and latest events (ADR 0017).
                "monitors-recovery" => {
                    let monitors = daemon.monitors().ok_or_else(|| {
                        Error::Unavailable(muster_agent::display!(
                            daemon_errors::DEVICE_DOES_NOT_CONTROL_DISPLAY_BRIGHTNESS
                        ))
                    })?;
                    monitors.recovery_text().await
                }
                "ax-chat-options" => {
                    let _write =
                        daemon
                            .locked_use
                            .writes
                            .clone()
                            .try_read_owned()
                            .map_err(|_| {
                                Error::Conflict(muster_agent::display!(
                                    daemon_errors::LOCKED_USE_OWNS_CONSOLE
                                ))
                            })?;
                    let app = chat_app_named(&r.arg).ok_or_else(|| {
                        // i18n: command-line usage
                        Error::Invalid("usage: ax-chat-options <Claude|ChatGPT>".into())
                    })?;
                    let _app = crate::agent_bridge::hold(
                        daemon,
                        app.profile(),
                        LockKind::Chat,
                        "inspect options",
                    )
                    .await?;
                    let inspect =
                        crate::agent_bridge::inspect_chat_options(daemon.platform().as_ref(), app);
                    #[cfg(target_os = "macos")]
                    let inspect = crate::ax_recovery::guarded(
                        daemon,
                        app.profile().provider(),
                        "options",
                        "inspect_options",
                        inspect,
                    );
                    inspect.await?
                }
                "ax-chat-mode" => {
                    // Local diagnosis: `<Claude|ChatGPT> <chat|code>`. Like
                    // session selection it cannot navigate a locked or
                    // transaction-owned console.
                    let _write =
                        daemon
                            .locked_use
                            .writes
                            .clone()
                            .try_read_owned()
                            .map_err(|_| {
                                Error::Conflict(muster_agent::display!(
                                    daemon_errors::LOCKED_USE_OWNS_CONSOLE
                                ))
                            })?;
                    let mut words = r.arg.split_whitespace();
                    let app = words.next().and_then(chat_app_named).ok_or_else(|| {
                        // i18n: command-line usage
                        Error::Invalid("usage: ax-chat-mode <Claude|ChatGPT> <chat|code>".into())
                    })?;
                    let chat = match words.next() {
                        Some("chat") => true,
                        Some("code" | "codex") => false,
                        _ => {
                            // i18n: command-line usage
                            return Err(Error::Invalid(
                                "usage: ax-chat-mode <Claude|ChatGPT> <chat|code>".into(),
                            ));
                        }
                    };
                    let kind = if chat {
                        LockKind::Chat
                    } else {
                        LockKind::Agent
                    };
                    let _app =
                        crate::agent_bridge::hold(daemon, app.profile(), kind, "switch mode")
                            .await?;
                    let switch =
                        crate::agent_bridge::set_chat_mode(daemon.platform().as_ref(), app, chat);
                    #[cfg(target_os = "macos")]
                    let switch = crate::ax_recovery::guarded(
                        daemon,
                        app.profile().provider(),
                        "mode",
                        "switch_mode",
                        switch,
                    );
                    switch.await?;
                    format!(
                        "{} switched to {} mode",
                        r.arg.split_whitespace().next().unwrap_or(""),
                        if chat { "Chat" } else { "its other" }
                    )
                }
                "ax-select-session" => {
                    // Local diagnosis uses the production selection path, but
                    // cannot navigate a locked or transaction-owned console.
                    let _write =
                        daemon
                            .locked_use
                            .writes
                            .clone()
                            .try_read_owned()
                            .map_err(|_| {
                                Error::Conflict(muster_agent::display!(
                                    daemon_errors::LOCKED_USE_OWNS_CONSOLE
                                ))
                            })?;
                    if daemon.platform().locked() {
                        return Err(Error::Unavailable(muster_agent::display!(
                            daemon_errors::AX_SELECTION_NEEDS_UNLOCKED_CONSOLE
                        )));
                    }
                    let agent = agent_of(daemon)?;
                    let matches: Vec<_> = agent
                        .list(None, usize::MAX)
                        .into_iter()
                        .filter(|s| !r.arg.is_empty() && s.id.starts_with(&r.arg))
                        .collect();
                    if matches.len() != 1 {
                        return Err(Error::Invalid(muster_agent::display!(
                            daemon_errors::SESSION_PREFIX_MUST_IDENTIFY_EXACTLY_ONE
                        )));
                    }
                    let _app =
                        crate::agent_bridge::hold_session(daemon, agent, &matches[0].id, "select")
                            .await?;
                    let target = &matches[0];
                    let select =
                        muster_agent::native_navigation::restore::Navigation::with_window_scope(
                            crate::agent_bridge::ensure_native(
                                daemon,
                                agent.clone(),
                                &target.id,
                                false,
                            ),
                        );
                    #[cfg(target_os = "macos")]
                    let select = crate::ax_recovery::guarded(
                        daemon,
                        crate::agent_bridge::session_app(agent, &target.id)
                            .map_or("", |(app, _)| app.provider()),
                        &target.id,
                        "select",
                        select,
                    );
                    select.await?;
                    format!("AX selected {} ({})", matches[0].title, matches[0].id)
                }
                _ => daemon
                    .platform()
                    .debug(&r.what, &r.arg)
                    .map_err(|e| Error::Invalid(e.into()))?,
            };
            Resp::DebugText(v1::DebugText { text })
        }
        Req::DeviceRequestAutomation(_) => {
            #[cfg(target_os = "macos")]
            {
                let mut errors = Vec::new();
                for terminal in daemon.terminals() {
                    let source = terminal.source();
                    // Waits on the owner's answer, bounded (ADR 0018).
                    let permission = tokio::task::spawn_blocking(move || match source {
                        "ghostty" => muster_platform::macos::ghostty::request(),
                        "iterm2" => muster_platform::macos::automation::iterm_request(),
                        _ => "granted",
                    })
                    .await
                    .map_err(|e| Error::Unavailable(e.to_string().into()))?;
                    if permission != "granted" {
                        errors.push(format!("{source}: {permission}. Open the app and allow Automation in System Settings."));
                    } else if source == "iterm2" {
                        match tokio::time::timeout(Duration::from_secs(20), terminal.sessions()).await {
                            Ok(Ok(_)) => {},
                            _ => errors.push("iTerm2: enable Python API in Settings > General > Magic and approve the connection".into()),
                        }
                    }
                }
                if !errors.is_empty() {
                    return Err(Error::Unavailable(errors.join("\n").into()));
                }
            }
            #[cfg(not(target_os = "macos"))]
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::REQUIRES_MACOS
            )));
            #[cfg(target_os = "macos")]
            Resp::DeviceInfo(daemon.device_info())
        }
        Req::DeviceRequestAccessibility(_) => {
            let granted = daemon.platform().request_accessibility();
            log::info!("accessibility requested: {granted:?}");
            Resp::DeviceInfo(daemon.device_info())
        }
        // Input Monitoring for keyboard-and-mouse sharing is musterd's too
        // (ADR 0017, input-spec R102): the desk input adapter asks.
        Req::DeviceRequestInputMonitoring(_) => {
            #[cfg(target_os = "macos")]
            {
                let after = crate::desk::request_permission(
                    daemon,
                    muster_desk::shim::PermissionRequest::InputMonitoring,
                )
                .await?;
                log::info!("input monitoring requested: {:?}", after.input_monitoring);
                Resp::DeviceInfo(daemon.device_info())
            }
            #[cfg(not(target_os = "macos"))]
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::REQUIRES_MACOS
            )));
        }
        // The prompt belongs to musterd, not the app: Screen Recording is
        // granted per process, and musterd is the one that captures.
        Req::DeviceRequestScreenRecording(_) => {
            #[cfg(target_os = "macos")]
            {
                let granted =
                    tokio::task::spawn_blocking(muster_platform::macos::screen_recording::request)
                        .await
                        .map_err(|e| Error::Unavailable(e.to_string().into()))?;
                log::info!("screen recording requested: {granted}");
                Resp::DeviceInfo(daemon.device_info())
            }
            #[cfg(not(target_os = "macos"))]
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::REQUIRES_MACOS
            )));
        }
        Req::DeviceSetRelay(r) => {
            let relay = r.relay.trim();
            if relay.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::RELAY_REQUIRED
                )));
            }
            daemon.restart_node(relay).await?;
            Resp::DeviceInfo(daemon.device_info())
        }
        // A loopback port here standing for one on a member, or for that
        // member's web window. Every connection is its own stream, which the
        // member decides on its own side (ARCHITECTURE §3.5, ADR 0024); this
        // side only carries bytes.
        Req::ForwardOpen(r) => {
            if daemon.kind().controlled_only() {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::CONTROLLED_ONLY_LINUX_DEVICE_CANNOT_USE
                )));
            }
            let peer = muster_core::DeviceId::from_hex(&r.device).map_err(|error| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::DEVICE_ID_INVALID,
                    e = error
                ))
            })?;
            // Exactly one of the two: a port, or a window by its origin.
            let to = if r.window.is_empty() {
                Target::Port(
                    u16::try_from(r.port)
                        .ok()
                        .filter(|port| *port != 0)
                        .ok_or_else(|| {
                            Error::Invalid(muster_agent::display!(daemon_errors::PORT_NOT_PORT))
                        })?,
                )
            } else if r.port != 0 {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::FORWARD_PORT_WINDOW_NOT_BOTH
                )));
            } else {
                Target::Window(
                    r.window
                        .parse::<muster_web::Origin>()
                        .map_err(|error| Error::Invalid(error.to_string().into()))?
                        .to_string(),
                )
            };
            let local = u16::try_from(r.local_port).map_err(|_| {
                Error::Invalid(muster_agent::display!(daemon_errors::LOCAL_PORT_NOT_PORT))
            })?;
            let listener = tokio::net::TcpListener::bind(std::net::SocketAddr::from((
                std::net::Ipv4Addr::LOCALHOST,
                local,
            )))
            .await
            .map_err(|error| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::FORWARD_PORT_INVALID,
                    error = error
                ))
            })?;
            let bound = listener
                .local_addr()
                .map_err(|error| Error::Unavailable(error.to_string().into()))?
                .port();
            log::info!(
                "forward 127.0.0.1:{bound} stands for {to} on {}",
                peer.short()
            );
            events
                .send(v1::event::Ev::ForwardOpened(v1::ForwardOpened {
                    local_port: u32::from(bound),
                }))
                .await?;
            let node = daemon.node();
            let mut open = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    _ = events.cancelled().cancelled() => break,
                    accepted = listener.accept() => {
                        let Ok((mut tcp, _)) = accepted else { break };
                        let node = node.clone();
                        let to = to.clone();
                        open.spawn(async move {
                            let opened = match &to {
                                Target::Port(port) => {
                                    node.forward(peer, *port).await.map_err(|error| error.to_string())
                                }
                                Target::Window(origin) => crate::web::open(&node, peer, origin).await,
                            };
                            match opened {
                                Ok((send, recv)) => {
                                    let mut stream = tokio::io::join(recv, send);
                                    let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
                                }
                                Err(error) => {
                                    log::info!("forward to {to} on {}: {error}", peer.short());
                                    // A window's reader is a browser: tell it why
                                    // in its own terms instead of resetting.
                                    if matches!(to, Target::Window(_)) {
                                        let _ = refuse_reader(&mut tcp, &error).await;
                                    }
                                }
                            }
                        });
                    }
                    Some(_) = open.join_next(), if !open.is_empty() => {}
                }
            }
            Resp::Ack(v1::Ack {})
        }
        Req::NetworkSetAccessMode(r) => {
            daemon.set_network_access_mode(r.mode.parse()?).await?;
            Resp::NetworkStatus(daemon.network_status())
        }
        Req::PolicyGet(_) => Resp::Policy(daemon.policy_view_for(ctx.principal)),
        Req::Desk(r) => match r.op {
            Some(v1::desk_request::Op::Watch(true)) => {
                crate::desk::watch(daemon, &events).await?;
                Resp::Ack(v1::Ack {})
            }
            Some(v1::desk_request::Op::Watch(false)) => {
                Resp::Desk(crate::desk::full_status(daemon, true).await?)
            }
            Some(op) => {
                crate::desk::request(daemon, op).await?;
                Resp::Desk(crate::desk::full_status(daemon, true).await?)
            }
            None => {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::DESK_OPERATION_REQUIRED
                )));
            }
        },
        Req::Monitors(r) => {
            let monitors = daemon.monitors().ok_or_else(|| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::DEVICE_DOES_NOT_CONTROL_DISPLAY_BRIGHTNESS
                ))
            })?;
            match r.op {
                Some(v1::monitors_request::Op::Watch(true)) => {
                    monitors.watch(&events).await?;
                    Resp::Ack(v1::Ack {})
                }
                Some(op) => Resp::Monitors(monitors.request(op).await?),
                None => {
                    return Err(Error::Invalid(muster_agent::display!(
                        daemon_errors::MONITORS_OPERATION_REQUIRED
                    )));
                }
            }
        }
        Req::PolicySet(r) => {
            let Some(policy) = r.policy else {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::POLICY_REQUIRED
                )));
            };
            daemon.set_policy_if_current(&policy, r.expected.as_deref())?;
            // A window that cannot be opened is reported to whoever asked for
            // it, but the policy it was asked for stands.
            daemon.sync_web_window().await?;
            Resp::Policy(daemon.policy_view_for(ctx.principal))
        }

        // ---------------------------------------------------------- terminal
        Req::TerminalSessions(r) => {
            let query = Req::TerminalSessions(r);
            let check = || authorize_request(daemon, ctx, &query, &access_for(&query));
            let project = |mut list: v1::TerminalSessionList| {
                if authorize_request(
                    daemon,
                    ctx,
                    &query,
                    &Access::Need(Permission::Terminal { control: true }),
                )
                .is_err()
                {
                    list.sources.clear();
                }
                list
            };
            if !r.watch {
                let list = crate::native_terminals::list(daemon).await;
                check()?;
                return Ok(Resp::TerminalSessions(project(list)));
            }
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            let watch = crate::native_terminals::watch(daemon, tx);
            tokio::pin!(watch);
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            let mut finished = false;
            loop {
                tokio::select! {
                    _ = events.cancelled().cancelled() => break,
                    _ = tick.tick(), if matches!(ctx.principal, Principal::Remote(_)) => check()?,
                    _ = &mut watch, if !finished => finished = true,
                    next = rx.recv() => match next {
                        Some(list) => {
                            check()?;
                            events.send(v1::event::Ev::TerminalSessions(project(list))).await?;
                        }
                        None => break,
                    },
                }
            }
            Resp::Ack(v1::Ack {})
        }
        Req::TerminalAttach(r) => {
            let query = Req::TerminalAttach(r.clone());
            let check = || authorize_request(daemon, ctx, &query, &access_for(&query));
            let mut grant_tick = tokio::time::interval(Duration::from_secs(1));
            let owner_session = terminal_agent(daemon, &r.session).await?;
            let mut ownership_tick = tokio::time::interval(Duration::from_millis(250));
            let (terminal, raw) = terminal_for(daemon, &r.session)?;
            let terminal = terminal.clone();
            let session = raw.to_owned();
            let (tx, mut rx) = tokio::sync::mpsc::channel(64);
            let attach =
                tokio::spawn(async move { terminal.attach(&session, r.since_rev, tx).await });
            loop {
                tokio::select! {
                    _ = events.cancelled().cancelled() => break,
                    _ = grant_tick.tick(), if matches!(ctx.principal, Principal::Remote(_)) => check()?,
                    _ = ownership_tick.tick(), if owner_session.is_some() => {
                        crate::multica::ownership::ordinary(daemon, owner_session.as_deref().unwrap())?;
                    }
                    next = rx.recv() => match next {
                        Some(mut frame) => {
                            check()?;
                            if let Some(id) = &owner_session { crate::multica::ownership::ordinary(daemon, id)?; }
                            frame.session = r.session.clone();
                            if frame.full && !frame.desktop_attach_command.is_empty() {
                                frame.native_sources = crate::native_terminals::sources(daemon).into_iter()
                                    .filter(|s| matches!(s.source.as_str(), "iterm2" | "ghostty")).collect();
                            }
                            let ended = frame.ended;
                            events.send(v1::event::Ev::TerminalFrame(frame)).await?;
                            if ended { break; }
                        }
                        None => break,
                    }
                }
            }
            drop(rx);
            if let Ok(Err(error)) = attach.await {
                return Err(error.into());
            }
            Resp::Ack(v1::Ack {})
        }
        Req::TerminalInput(r) => {
            let (terminal, raw) = terminal_for(daemon, &r.session)?;
            let terminal = terminal.clone();
            let raw = raw.to_owned();
            let mut body = r.session.as_bytes().to_vec();
            body.push(0);
            body.extend_from_slice(&r.bytes);
            let subject = r.session.clone();
            ledgered(
                daemon,
                &r.op_id,
                "terminal.input",
                &subject,
                false,
                &body,
                async move {
                    terminal.input(&raw, &r.bytes).await?;
                    Ok(String::new())
                },
            )
            .await?
        }
        Req::TerminalRun(r) => {
            let agent = agent_of(daemon)?.session(&r.session).ok_or_else(|| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::AGENT_SESSION_NOT_FOUND
                ))
            })?;
            if agent.read_only || agent.mode == "chat" {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::SESSION_DOES_NOT_SUPPORT_COMMAND_EXECUTION
                )));
            }
            if r.op_id.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::RUN_REQUIRES_OPERATION_ID
                )));
            }
            #[cfg(unix)]
            {
                use muster_proto::Message as _;
                let muster_terminal::Terminal::Tmux(service) = daemon.tmux.as_ref() else {
                    unreachable!()
                };
                ledgered(
                    daemon,
                    &r.op_id,
                    "terminal.run",
                    &r.session,
                    false,
                    &r.encode_to_vec(),
                    async {
                        let mut delivered = Vec::new();
                        for run in service.run_list(&r.session).await? {
                            if daemon
                                .store()
                                .ledger()
                                .status(&muster_terminal::commands::return_id(&run.id))?
                                .as_deref()
                                == Some("applied")
                            {
                                delivered.push(run.id);
                            }
                        }
                        let owner = match ctx.principal {
                            Principal::Remote(id) => id,
                            _ => daemon.device_id(),
                        }
                        .to_string();
                        Ok(service
                            .start_run(&agent.cwd, &r, &delivered, &owner)
                            .await?)
                    },
                )
                .await?
            }
            #[cfg(not(unix))]
            {
                let _ = agent;
                return Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::TMUX_REQUIRES_UNIX_HOST
                )));
            }
        }
        Req::TerminalRuns(r) => {
            #[cfg(any(unix, windows))]
            {
                let muster_terminal::Terminal::Tmux(service) = daemon.tmux.as_ref() else {
                    unreachable!()
                };
                let mut runs = service.run_list(&r.session).await?;
                let agent = agent_of(daemon)?;
                // The final text may arrive before turn completion. Refresh the
                // CLI provider before allowing automatic result delivery.
                if muster_agent::cli::is_cli(&r.session) {
                    agent.cli_source()?.refresh(&r.session).await?;
                }
                let return_ready = agent
                    .session(&r.session)
                    .is_some_and(|s| s.state == "idle" && !s.read_only);
                for run in &mut runs {
                    run.return_ready = return_ready;
                    run.return_state = daemon
                        .store()
                        .ledger()
                        .status(&muster_terminal::commands::return_id(&run.id))?
                        .unwrap_or_default();
                }
                Resp::TerminalRuns(v1::TerminalRunList { runs })
            }
            #[cfg(not(any(unix, windows)))]
            {
                let _ = r;
                return Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::TMUX_REQUIRES_UNIX_HOST
                )));
            }
        }
        Req::AgentTerminal(r) => {
            if r.op_id.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::TERMINAL_ACTION_REQUIRES_OPERATION_ID
                )));
            }
            let agent = agent_of(daemon)?.session(&r.session).ok_or_else(|| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::AGENT_SESSION_NOT_FOUND
                ))
            })?;
            #[cfg(any(unix, windows))]
            {
                use muster_proto::Message as _;
                let muster_terminal::Terminal::Tmux(service) = daemon.tmux.as_ref() else {
                    unreachable!()
                };
                let body = r.encode_to_vec();
                ledgered(
                    daemon,
                    &r.op_id,
                    "agent.terminal",
                    &r.session,
                    false,
                    &body,
                    async { Ok(service.action(&r.session, &agent.cwd, r.action).await?) },
                )
                .await?
            }
            #[cfg(not(any(unix, windows)))]
            {
                let _ = agent;
                return Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::TMUX_REQUIRES_UNIX_HOST
                )));
            }
        }
        Req::TerminalCreate(r) => create_native_terminal(daemon, r).await?,
        Req::TerminalResize(r) => {
            let (terminal, raw) = terminal_for(daemon, &r.session)?;
            terminal.resize(raw, r.cols, r.rows).await?;
            Resp::Ack(v1::Ack {})
        }
        Req::TerminalClose(r) => {
            let (terminal, raw) = terminal_for(daemon, &r.session)?;
            terminal.close(raw).await?;
            Resp::Ack(v1::Ack {})
        }
        Req::TerminalHistory(r) => {
            let (terminal, raw) = terminal_for(daemon, &r.session)?;
            Resp::TerminalLines(v1::TerminalLines {
                lines: terminal.history(raw, r.lines).await?,
            })
        }

        // ------------------------------------------------------------- agent
        Req::AgentSideQuestion(r) => Box::pin(side_chat_operation(daemon, r)).await?,
        Req::AgentNativeCreate(r) => {
            let cancelled = events.cancelled().clone();
            muster_agent::control_guard::scope(
                Arc::new(move || !cancelled.is_cancelled()),
                crate::native_create::create(daemon, r),
            )
            .await?
        }
        // Local owner only; its operations take the console themselves.
        Req::AgentScheduler(r) => {
            crate::scheduler::call_cancellable(daemon, r, events.cancelled()).await?
        }
        // Local owner only, like the scheduler (ADR 0004).
        Req::AgentDispatch(r) => crate::dispatch::call(daemon, r).await?,
        Req::GatewayOptions(r) => {
            let cli = muster_core::apps::native_cli_request(&r.agent).ok_or_else(|| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::UNSUPPORTED_NATIVE_CLI_PROVIDER
                ))
            })?;
            agent_of(daemon)?.cli_source()?;
            Resp::GatewayOptions(
                crate::llm::managed::options(daemon, cli.agent, &caller_key(ctx)).await?,
            )
        }
        Req::GatewayCliCreate(mut r) => {
            use muster_proto::Message as _;
            let cli = muster_core::apps::native_cli_request(&r.agent).ok_or_else(|| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::UNSUPPORTED_NATIVE_CLI_PROVIDER
                ))
            })?;
            if r.op_id.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::CLI_CREATION_REQUIRES_OPERATION_ID
                )));
            }
            let source = agent_of(daemon)?.cli_source()?.clone();
            let caller = caller_key(ctx);
            r.agent = cli.agent.into();
            // Re-listing may issue a new handle for the same immutable version.
            let handle = std::mem::replace(&mut r.handle, caller.clone());
            let body = r.encode_to_vec();
            ledgered(
                daemon,
                &r.op_id,
                "gateway.create",
                cli.provider,
                false,
                &body,
                async {
                    let binding =
                        crate::llm::managed::bind(daemon, cli.agent, &caller, &handle, &r.version)
                            .await?;
                    let options = muster_agent::cli::runtime::CreateOptions {
                        permission_mode: r.permission_mode.clone(),
                        worktree: r.worktree.clone(),
                        binding: Some(binding),
                        ..Default::default()
                    };
                    source
                        .create_with(
                            &r.directory,
                            cli.agent,
                            &r.op_id,
                            &Default::default(),
                            &options,
                        )
                        .await
                        .map_err(Error::from)
                },
            )
            .await?
        }
        Req::OrcaCreate(mut r) => {
            if !r.retired_model.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::GATEWAY_SETTINGS
                )));
            }
            use muster_proto::Message as _;
            let cli = muster_core::apps::native_cli_request(&r.agent).ok_or_else(|| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::UNSUPPORTED_NATIVE_CLI_PROVIDER
                ))
            })?;
            r.agent = cli.agent.into();
            if r.op_id.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::CLI_CREATION_REQUIRES_OPERATION_ID
                )));
            }
            let source = agent_of(daemon)?.cli_source()?.clone();
            let body = r.encode_to_vec();
            ledgered(
                daemon,
                &r.op_id,
                "orca.create",
                cli.provider,
                false,
                &body,
                async {
                    let options = muster_agent::cli::runtime::CreateOptions {
                        permission_mode: r.permission_mode.clone(),
                        worktree: r.worktree.clone(),
                        trust: r.trust,
                        binding: None,
                        model: r.model.clone(),
                    };
                    source
                        .create_with(&r.directory, &r.agent, &r.op_id, &r.env, &options)
                        .await
                        .map_err(Error::from)
                },
            )
            .await?
        }
        Req::AgentList(r) if r.provider == muster_agent::desktop_chat::DOTS_PROVIDER => {
            let agent = agent_of(daemon)?.clone();
            let sessions = tokio::task::spawn_blocking(move || agent.local_dots())
                .await
                .map_err(|e| Error::Unavailable(e.to_string().into()))??;
            authorize_request(
                daemon,
                ctx,
                &Req::AgentList(r.clone()),
                &access_for(&Req::AgentList(r)),
            )?;
            Resp::AgentSessions(v1::AgentSessionPage {
                sessions,
                ..Default::default()
            })
        }
        Req::AgentList(r) => {
            let agent = agent_of(daemon)?;
            let native =
                r.provider == "orca" || muster_core::apps::native_cli(&r.provider).is_some();
            let matches_provider = |provider: &str| {
                r.provider.is_empty()
                    || r.provider == provider
                    || (r.provider == "orca" && muster_core::apps::native_cli(provider).is_some())
            };
            let provider = if r.provider.is_empty() || native {
                None
            } else {
                Some(Provider::parse(&r.provider).ok_or_else(|| {
                    Error::Invalid(muster_agent::display!(
                        daemon_errors::PROVIDER_MUST_BE_ONE_OF,
                        providers = muster_core::apps::agent_providers().join(", ")
                    ))
                })?)
            };
            if r.grouped && r.query.trim().is_empty() {
                let visible = AgentVisibility::new(daemon, ctx);
                let snapshot = visible.snapshot(agent);
                let mut sessions = snapshot
                    .sessions
                    .into_iter()
                    .filter(|s| matches_provider(&s.provider))
                    .collect();
                let sections = snapshot
                    .sections
                    .into_iter()
                    .filter(|s| matches_provider(&s.provider))
                    .collect();
                agent.merge_bound_transcripts(&mut sessions);
                let paginate = if r.provider_pages {
                    muster_agent::catalog::provider_page
                } else {
                    muster_agent::catalog::page
                };
                let mut page = paginate(sessions, sections, &r.group_key, &r.group_cursor, &[])?;
                page.notice = snapshot.notice;
                return Ok(Resp::AgentSessions(page));
            }
            let visible = AgentVisibility::new(daemon, ctx);
            let mut sessions = visible.list(agent, provider);
            sessions.retain(|s| matches_provider(&s.provider));
            let transcripts = agent.merge_bound_transcripts(&mut sessions);
            if !r.query.trim().is_empty() {
                let mut page = agent
                    .search(
                        &r.query,
                        &r.search_cursor,
                        sessions,
                        &transcripts,
                        if r.limit == 0 { 100 } else { r.limit as usize },
                    )
                    .await?;
                // Recheck narrowed grants after blocking transcript reads.
                let pass = visible.pass();
                page.sessions = page
                    .sessions
                    .into_iter()
                    .filter(|s| {
                        transcripts
                            .get(&s.id)
                            .is_none_or(|sdk| visible.session_in(&pass, agent, sdk))
                    })
                    .filter_map(|s| visible.project_in(&pass, agent, s))
                    .collect();
                return Ok(Resp::AgentSessions(page));
            }
            Resp::AgentSessions(v1::AgentSessionPage {
                sections: AgentVisibility::new(daemon, ctx)
                    .sections(agent)
                    .into_iter()
                    .filter(|s| matches_provider(&s.provider))
                    .collect(),
                sessions: sessions
                    .into_iter()
                    .take(if r.limit == 0 { 200 } else { r.limit as usize })
                    .collect(),
                ..Default::default()
            })
        }
        Req::AgentWatch(r) => {
            let agent = agent_of(daemon)?.clone();
            let visible = AgentVisibility::new(daemon, ctx);
            let mut rx = agent.watch_events(r.catalog_only || !r.session.is_empty());
            let mut ownership_tick = tokio::time::interval(Duration::from_millis(250));
            ownership_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut ownership_revision = daemon.store().multica_ownership_revision()?;
            let mut shown_sessions = std::collections::BTreeSet::new();
            let filter = r.session.clone();
            let catalog_only = r.catalog_only && filter.is_empty();
            // The watched session's provider, fixed for the stream's life.
            let mut provider = None;
            let mut _watch = None;
            let catalog_watch = agent.watch_catalog();
            let catalog_page =
                |shown: &mut _| visible.catalog_page(&agent, &catalog_watch, &r, shown);
            let catalog_grants = || {
                (catalog_only && visible.peer.is_some()).then(|| {
                    muster_core::apps::agent_providers()
                        .into_iter()
                        .filter(|provider| visible.allows(Some(provider)))
                        .collect::<Vec<_>>()
                })
            };
            let mut grants = catalog_grants();
            let mut last_page = None;
            // The shared catalog this client's page was last built from.
            let mut catalog_generation = 0;
            let mut waiting_for_discovery = false;
            // Current state first so the watcher starts from a known view.
            if filter.is_empty() {
                let (generation, page, preview) = catalog_page(&mut shown_sessions)?;
                catalog_generation = generation;
                waiting_for_discovery = preview;
                if catalog_only {
                    last_page = Some(page.clone());
                }
                // Only confirm after normal per-caller visibility and paging.
                // A stale digest or an older viewer receives the entire snapshot.
                if catalog_only
                    && r.catalog_digest.len() == 32
                    && muster_proto::history::catalog_digest(&page) == r.catalog_digest
                {
                    events
                        .send(v1::event::Ev::CatalogConfirmed(r.catalog_digest.clone()))
                        .await?;
                } else {
                    events
                        .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                            ev: Some(v1::agent_event::Ev::ListChanged(page)),
                        }))
                        .await?;
                }
            } else {
                // A single-session subscriber sees only this row and its
                // permitted children. Do not clone the whole catalog on entry.
                let session = agent.session(&filter).ok_or_else(|| {
                    Error::NotFound(muster_agent::display!(
                        daemon_errors::AGENT_SESSION_MISSING,
                        session = filter
                    ))
                })?;
                let session = visible.project(&agent, session).ok_or_else(|| {
                    Error::Unauthorized(muster_agent::display!(
                        daemon_errors::TASK_SESSION_UNAVAILABLE_AGENTS
                    ))
                })?;
                session_ids(&session, &mut shown_sessions);
                provider = Some(session.provider.clone());
                _watch = Some(agent.watch_session(&filter));
                let refresh = agent.clone();
                let refresh_id = filter.clone();
                tokio::spawn(async move {
                    refresh.refresh_session_metadata(&refresh_id).await;
                });
                events
                    .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                        ev: Some(v1::agent_event::Ev::State(session)),
                    }))
                    .await?;
                for interaction in agent.pending(&filter) {
                    events
                        .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                            ev: Some(v1::agent_event::Ev::Interaction(interaction)),
                        }))
                        .await?;
                }
            }
            const CATALOG_REFRESH_INTERVAL: Duration = Duration::from_secs(5);
            let mut next_refresh = tokio::time::Instant::now() + CATALOG_REFRESH_INTERVAL;
            // The first live page replaces startup labels immediately. Normal
            // list churn still shares one throttled catalog build.
            loop {
                let event = tokio::select! {
                    _ = events.cancelled().cancelled() => break,
                    _ = ownership_tick.tick() => {
                        let pass = visible.pass();
                        if !filter.is_empty() && !visible.session_in(&pass, &agent, &filter) {
                            events.send(v1::event::Ev::AgentEvent(v1::AgentEvent { ev: Some(v1::agent_event::Ev::Unavailable(v1::AgentUnavailable { sessions: vec![filter.clone()] })) })).await?;
                            return Err(Error::Unauthorized(muster_agent::display!(daemon_errors::SESSION_OWNERSHIP_ACCESS_CHANGED)));
                        }
                        let revision = match &pass.ownership {
                            Some(ownership) => ownership.revision(),
                            None => daemon.store().multica_ownership_revision()?,
                        };
                        if revision != ownership_revision {
                            ownership_revision = revision;
                            let removed: Vec<_> = shown_sessions.iter().filter(|id| !visible.session_in(&pass, &agent, id)).cloned().collect();
                            if !removed.is_empty() {
                                for id in &removed { shown_sessions.remove(id); }
                                events.send(v1::event::Ev::AgentEvent(v1::AgentEvent { ev: Some(v1::agent_event::Ev::Unavailable(v1::AgentUnavailable { sessions: removed })) })).await?;
                            }
                        } else {
                            let current_grants = catalog_grants();
                            // At most once a refresh interval (ADR 0009), and
                            // only once the shared catalog is newer than this
                            // page: some event came since.
                            let refresh_due = catalog_only
                                && (waiting_for_discovery || tokio::time::Instant::now() >= next_refresh)
                                && agent.watched_catalog(&catalog_watch).0 != catalog_generation;
                            if grants == current_grants && !refresh_due {
                                continue;
                            }
                            grants = current_grants;
                        }
                        muster_agent::Event::ListChanged
                    }
                    next = rx.recv() => match next {
                        // The shared catalog sees every event itself
                        // (`AgentService::watched_catalog`); the tick
                        // asks it whether one came.
                        Ok(muster_agent::Event::ListChanged | muster_agent::Event::State(_)) if catalog_only => {
                            continue;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) if catalog_only => {
                            // The next shared catalog also covers changes skipped in a burst.
                            continue;
                        }
                        Ok(event) => event,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                            // A watcher cannot know which sessions/messages it
                            // missed. End the stream so reconnect can subscribe
                            // again and reconcile a fresh history snapshot.
                            return Err(Error::Unavailable(muster_agent::display!(daemon_errors::EVENT_STREAM_MISSED, skipped = skipped)));
                        }
                        Err(_) => break,
                    }
                };
                // A grant narrowed since the watch opened ends it, or hides
                // the sessions of providers switched off.
                if !visible.allows(provider.as_deref())
                    || (!filter.is_empty() && !visible.session(&agent, &filter))
                {
                    if !filter.is_empty() {
                        events
                            .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                                ev: Some(v1::agent_event::Ev::Unavailable(v1::AgentUnavailable {
                                    sessions: vec![filter.clone()],
                                })),
                            }))
                            .await?;
                    }
                    return Err(Error::Unauthorized(muster_agent::display!(
                        daemon_errors::AGENTS_ACCESS_WITHDRAWN_WHILE_WATCHING
                    )));
                }
                if catalog_only {
                    if matches!(event, muster_agent::Event::ListChanged) {
                        let (generation, page, preview) = catalog_page(&mut shown_sessions)?;
                        catalog_generation = generation;
                        waiting_for_discovery = preview;
                        next_refresh = tokio::time::Instant::now() + CATALOG_REFRESH_INTERVAL;
                        if last_page.as_ref() != Some(&page) {
                            last_page = Some(page.clone());
                            events
                                .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                                    ev: Some(v1::agent_event::Ev::ListChanged(page)),
                                }))
                                .await?;
                        }
                    }
                    continue;
                }
                let shown = |session: &str| visible.session(&agent, session);
                let ev = match event {
                    muster_agent::Event::ListChanged if filter.is_empty() => {
                        v1::agent_event::Ev::ListChanged(catalog_page(&mut shown_sessions)?.1)
                    }
                    muster_agent::Event::ListChanged => match agent
                        .session(&filter)
                        .and_then(|s| visible.project(&agent, s))
                    {
                        Some(session) => {
                            session_ids(&session, &mut shown_sessions);
                            v1::agent_event::Ev::State(session)
                        }
                        None => continue,
                    },
                    muster_agent::Event::Message { session, message }
                        if (filter.is_empty() || session == filter) && shown(&session) =>
                    {
                        v1::agent_event::Ev::Message(*message)
                    }
                    muster_agent::Event::State(session)
                        if (filter.is_empty() || session.id == filter)
                            && visible.session(&agent, &session.id) =>
                    {
                        let Some(session) = visible.project(&agent, *session) else {
                            continue;
                        };
                        session_ids(&session, &mut shown_sessions);
                        v1::agent_event::Ev::State(session)
                    }
                    muster_agent::Event::Interaction(interaction)
                        if (filter.is_empty() || interaction.session == filter)
                            && shown(&interaction.session) =>
                    {
                        v1::agent_event::Ev::Interaction(interaction)
                    }
                    muster_agent::Event::InteractionResolved {
                        session,
                        interaction,
                    } if (filter.is_empty() || session == filter) && shown(&session) => {
                        v1::agent_event::Ev::InteractionResolved(interaction)
                    }
                    muster_agent::Event::Reset { session } if session == filter => {
                        // Message ids were renumbered: the watcher reloads.
                        return Err(Error::Unavailable(muster_agent::display!(
                            daemon_errors::DESKTOP_CHAT_HISTORY_CHANGED_RECONNECT_RELOAD
                        )));
                    }
                    _ => continue,
                };
                events
                    .send(v1::event::Ev::AgentEvent(v1::AgentEvent { ev: Some(ev) }))
                    .await?;
            }
            Resp::Ack(v1::Ack {})
        }
        Req::AgentConfirmDelivered(r) => {
            // Validate binding before touching a controller; missing rows are checked
            // atomically by the store callback. This path never acquires the console.
            send_status(daemon, &r)?;
            let host = daemon.clone();
            let original = r.clone();
            let persist: muster_agent::control_guard::Confirmation = Arc::new(move || {
                use muster_proto::Message;
                host.store()
                    .ledger()
                    .user_confirm_send(&original.op_id, &original.encode_to_vec())
                    .map_err(|e| muster_agent::Error::Conflict(e.to_string().into()))
            });
            agent_of(daemon)?.confirm_delivered(&r.session, &r.op_id, &persist)?;
            send_status(daemon, &r)?
        }
        Req::AgentSendStatus(r) => {
            // Validate the exact existing ledger row before consulting a local
            // plugin. This uses the unchanged read-only device RPC: no console,
            // controller creation or replay, including after daemon restart.
            let before = send_status(daemon, &r)?;
            if matches!(&before, Resp::OpResult(result) if result.status == Status::Unknown as i32)
                && matches!(
                    daemon.store().ledger().status(&r.op_id)?.as_deref(),
                    Some("pending" | "unknown")
                )
            {
                let confirmed = agent_of(daemon)?
                    .lookup_send(&r.session, &r.op_id)
                    .await
                    .unwrap_or(false);
                use muster_proto::Message;
                let hash = muster_store::Ledger::body_hash(&r.encode_to_vec());
                let restarted = if !confirmed
                    && let Some(position) = daemon
                        .store()
                        .ledger()
                        .restarted_send(&r.op_id, &hash, &r.session)?
                {
                    agent_of(daemon)?
                        .verify_send_checkpoint(&r.session, r.text.clone(), position)
                        .await
                } else {
                    false
                };
                let query = Req::AgentSendStatus(r.clone());
                authorize_request(daemon, ctx, &query, &access_for(&query))?;
                if restarted {
                    daemon
                        .store()
                        .ledger()
                        .confirm_restarted_send(&r.op_id, &hash, &r.session)?;
                } else if confirmed {
                    daemon.store().ledger().confirm(
                        &r.op_id,
                        "agent.send",
                        &muster_store::Ledger::body_hash(&r.encode_to_vec()),
                        r.session.as_bytes(),
                    )?;
                }
                send_status(daemon, &r)?
            } else {
                before
            }
        }
        Req::AgentHandoff(r) => Resp::AgentHandoff(crate::handoff::exchange(daemon, ctx, r)?),
        Req::AgentMessages(r) => match &r.image {
            Some(image) => Resp::FileContent(
                agent_of(daemon)?
                    .transcript_image(&r.session, image)
                    .await?,
            ),
            None => {
                let agent = agent_of(daemon)?;
                if r.allow_preview
                    && let Some(preview) = Box::pin(agent.history_preview(&r)).await
                {
                    if !AgentVisibility::new(daemon, ctx).session(agent, &r.session) {
                        return Err(Error::Unauthorized(muster_agent::display!(
                            daemon_errors::TASK_SESSION_UNAVAILABLE_AGENTS
                        )));
                    }
                    events
                        .send(v1::event::Ev::AgentHistoryPreview(preview))
                        .await?;
                }
                Resp::AgentMessages(agent.history_page(&r).await?)
            }
        },
        // End process (ADR 0008): no window and no Locked Use; a CLI
        // session also skipped the console reservation (independent).
        // Boxed for the same reason as the organize arm below.
        Req::AgentEndProcess(r) => Box::pin(crate::agent_end_process::run(daemon, r)).await?,
        Req::AgentOrganize(r) if muster_archive_request(daemon, &r) => {
            // Boxed: `dispatch` is polled on the app core's default-sized
            // worker stacks, and the organize future would enlarge every arm.
            Box::pin(muster_archive_operation(daemon, r)).await?
        }
        request @ (Req::AgentSend(_)
        | Req::AgentRespond(_)
        | Req::AgentInterrupt(_)
        | Req::AgentComplete(_)
        | Req::AgentOrganize(_)
        | Req::AgentInspect(_)) => {
            // Organization either used Muster's catalog above or needs the
            // desktop; only the other operations have CLI/cloud handlers.
            let session = native_session(daemon, &request);
            if !matches!(request, Req::AgentOrganize(_))
                && let Ok(id) = &session
            {
                match Domain::of(id) {
                    Domain::Cli => return cli_operation(daemon, request).await,
                    Domain::Cloud => return cloud_operation(daemon, request, id).await,
                    _ => {}
                }
            }
            let weak = Arc::downgrade(daemon);
            let context = ctx.clone();
            let original = request.clone();
            let allowed = Arc::new(move || {
                weak.upgrade().is_some_and(|d| {
                    authorize_request(&d, &context, &original, &access_for(&original)).is_ok()
                })
            });
            muster_agent::control_guard::scope(allowed, native_operation(daemon, request, session))
                .await?
        }
        request @ (Req::AgentChatOptions(_) | Req::AgentChatSetOptions(_))
            if native_session(daemon, &request).is_ok_and(|id| Domain::of(&id) == Domain::Cli) =>
        {
            Box::pin(cli_options(daemon, request)).await?
        }
        request @ (Req::AgentChats(_)
        | Req::AgentChatOpen(_)
        | Req::AgentChatOptions(_)
        | Req::AgentChatSetOptions(_)) => chat_control(daemon, request).await?,
        Req::AgentFiles(r) => Resp::FileList(agent_of(daemon)?.files(&r.session, &r.path).await?),
        Req::AgentFile(r) => Resp::FileContent(
            agent_of(daemon)?
                .file(&r.session, &r.path, r.max_bytes)
                .await?,
        ),
        Req::AgentGit(r) => Resp::GitLog(
            agent_of(daemon)?
                .git(&r.session, r.limit, &r.diff_commit)
                .await?,
        ),
    })
}

impl From<muster_rpc::Error> for Error {
    fn from(error: muster_rpc::Error) -> Self {
        Error::Unavailable(error.to_string().into())
    }
}

/// Internal dispatch after the console owner has admitted this exact request.
/// Ordinary callers reach it only while holding the shared write reservation.
async fn side_chat_operation(
    daemon: &Daemon,
    r: v1::AgentSideQuestionRequest,
) -> Result<Resp, Error> {
    use muster_proto::Message;
    if r.op_id.is_empty() {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::SIDE_CHAT_NEEDS_OPERATION_ID
        )));
    }
    let agent = agent_of(daemon)?;
    let body = r.encode_to_vec();
    let outcome = ledgered(
        daemon,
        &r.op_id,
        "agent.side_chat",
        &r.session,
        false,
        &body,
        async { Ok(agent.side_operation(&r)?) },
    )
    .await?;
    Ok(match outcome {
        Resp::OpResult(op) if matches!(op.status(), Status::Applied | Status::Duplicate) => {
            Resp::AgentSideAnswer(v1::AgentSideAnswer {
                session: Some(Box::new(agent.session(&op.result_id).ok_or_else(|| {
                    Error::NotFound(muster_agent::display!(daemon_errors::SIDE_CHAT))
                })?)),
            })
        }
        other => other,
    })
}

fn independent_session(daemon: &Daemon, request: &Req) -> bool {
    tmux_request(request)
        || native_session(daemon, request)
            .is_ok_and(|id| matches!(Domain::of(&id), Domain::Cli | Domain::Cloud))
        || muster_archive(daemon, request)
}
/// An archive Muster keeps in its own catalog (ADR 0004): it drives no native
/// window and writes no provider store, so Locked Use does not apply.
fn muster_archive(daemon: &Daemon, request: &Req) -> bool {
    matches!(request, Req::AgentOrganize(r) if muster_archive_request(daemon, r))
}
fn muster_archive_request(daemon: &Daemon, request: &v1::AgentOrganizeRequest) -> bool {
    agent_of(daemon).is_ok_and(|agent| agent.archives_in_muster(request))
}
async fn muster_archive_operation(
    daemon: &Arc<Daemon>,
    request: v1::AgentOrganizeRequest,
) -> Result<Resp, Error> {
    let agent = agent_of(daemon)?.clone();
    let body = muster_proto::Message::encode_to_vec(&request);
    let subject = request.session.clone();
    let op_id = request.op_id.clone();
    ledgered(
        daemon,
        &op_id,
        "agent.organize",
        &subject,
        true,
        &body,
        async move { Ok(agent.organize(request).await?) },
    )
    .await
}
async fn cli_operation(daemon: &Arc<Daemon>, request: Req) -> Result<Resp, Error> {
    use muster_agent::cli::Action;
    use muster_proto::Message as _;
    let source = agent_of(daemon)?.cli_source()?.clone();
    let (session, op, kind, body, action) = match request {
        Req::AgentSend(r) => {
            muster_proto::attachments::validate(&r.text, &r.attachments)
                .map_err(|e| Error::Invalid(e.into()))?;
            if !r.attachments.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::CLI_CURRENTLY_ACCEPTS_TEXT_ONLY_NOTHING
                )));
            }
            let body = r.encode_to_vec();
            (r.session, r.op_id, "agent.send", body, Action::Send(r.text))
        }
        Req::AgentInterrupt(r) => {
            let body = r.encode_to_vec();
            (
                r.session,
                r.op_id,
                "agent.interrupt",
                body,
                Action::Interrupt,
            )
        }
        Req::AgentRespond(r) => {
            if !r.answer.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::USE_STRUCTURED_QUESTION_CARD
                )));
            }
            let action = if !r.answers.is_empty() {
                Action::Answers {
                    interaction: r.interaction.clone(),
                    answers: r.answers.clone(),
                }
            } else {
                Action::Respond {
                    interaction: r.interaction.clone(),
                    option: r.option.clone(),
                }
            };
            let body = r.encode_to_vec();
            (r.session, r.op_id, "agent.respond", body, action)
        }
        _ => {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::CLI_DOES_NOT_OFFER_DESKTOP_INSPECTION
            )));
        }
    };
    if op.is_empty() {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::CLI_OPERATIONS_REQUIRE_OPERATION_ID
        )));
    }
    let target = session.clone();
    let operation = op.clone();
    ledgered(daemon, &op, kind, &session, false, &body, async move {
        source
            .operation(&target, &operation, action)
            .await
            .map_err(Error::from)
    })
    .await
}

/// A CLI session's model and effort (ADR 0010): the child's own catalog,
/// with no desktop, Accessibility or Locked Use involved. Reading may start
/// the child; a choice is journaled with the session.
async fn cli_options(daemon: &Arc<Daemon>, request: Req) -> Result<Resp, Error> {
    use muster_agent::route::{Availability, Capability};
    let agent = agent_of(daemon)?;
    let source = agent.cli_source()?.clone();
    let (session, set) = match &request {
        Req::AgentChatOptions(r) => (r.session.clone(), None),
        Req::AgentChatSetOptions(r) => {
            if r.model.is_empty() && r.effort.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::CHOOSE_MODEL_EFFORT
                )));
            }
            (r.session.clone(), Some((r.model.clone(), r.effort.clone())))
        }
        _ => {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::NOT_MODEL_OPTIONS_REQUEST
            )));
        }
    };
    let provider = source.session_provider(&session).ok_or_else(|| {
        Error::NotFound(muster_agent::display!(
            daemon_errors::CLI_SESSION_REFRESH_SESSION_LIST
        ))
    })?;
    let offered = muster_agent::route::capabilities(&provider, Domain::Cli)
        .map_or(Availability::Available, |set| {
            set.availability(Capability::ModelOptions)
        });
    if let Availability::Unsupported(what) = offered {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::CLI_DOES_NOT_OFFER,
            what = what
        )));
    }
    let options = source
        .model_options(
            &session,
            set.as_ref().map(|(m, e)| (m.as_str(), e.as_str())),
        )
        .await?;
    Ok(Resp::AgentChatOptions(options))
}

/// What a cloud session does not offer, by name: a prompt where the
/// profile withholds it, and always approvals, interrupts and inspection,
/// which stay with the provider's web app.
fn cloud_undeclared(cloud: &muster_agent::profile::Cloud, request: &Req) -> Option<&'static str> {
    let (offered, what) = match request {
        Req::AgentSend(_) => (cloud.capabilities.send, "sending prompts"),
        Req::AgentInterrupt(_) => (false, "interrupting a turn"),
        Req::AgentRespond(_) => (false, "answering prompts"),
        _ => (false, "inspection"),
    };
    (!offered).then_some(what)
}

/// An operation on a cloud session: the provider's API, with no desktop
/// app, Accessibility, desktop lock or Locked Use involved; the access
/// rules that admitted the request, the profile's cloud capabilities and
/// the idempotency ledger still apply.
async fn cloud_operation(daemon: &Arc<Daemon>, request: Req, session: &str) -> Result<Resp, Error> {
    let agent = agent_of(daemon)?.clone();
    let provider = agent.session_provider(session).ok_or_else(|| {
        Error::NotFound(muster_agent::display!(
            daemon_errors::SESSION_MISSING,
            session = session
        ))
    })?;
    let cloud = muster_agent::profile::cloud(&provider).ok_or_else(|| {
        Error::Unavailable(muster_agent::display!(
            daemon_errors::NO_CLOUD_SESSIONS,
            provider = provider
        ))
    })?;
    if let Some(what) = cloud_undeclared(cloud, &request) {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::APP_DOES_NOT_OFFER,
            app = cloud.label,
            what = what
        )));
    }
    let Req::AgentSend(r) = request else {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::TAKES_PROMPTS_ONLY,
            app = cloud.label
        )));
    };
    use muster_proto::Message as _;
    muster_proto::attachments::validate(&r.text, &r.attachments)
        .map_err(|e| Error::Invalid(e.into()))?;
    if !r.attachments.is_empty() {
        // Local file references mean nothing in the provider's cloud.
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::CLOUD_SESSIONS_TAKE_TEXT_ONLY_NOTHING
        )));
    }
    let body = r.encode_to_vec();
    let subject = r.session.clone();
    ledgered(
        daemon,
        &r.op_id,
        "agent.send",
        &subject,
        false,
        &body,
        async move {
            agent
                .send_to(&r.session, &r.text)
                .await
                .map_err(Error::from)
        },
    )
    .await
}

/// UI reads navigate the desktop too; the Locked Use owner calls this only
/// after its signed operation is active, on the same guarded OS worker.
async fn chat_control(daemon: &Arc<Daemon>, request: Req) -> Result<Resp, Error> {
    #[cfg(target_os = "macos")]
    let target = match &request {
        Req::AgentChats(r) if r.full_history => chat_app(&r.provider)
            .ok()
            .filter(|app| *app == muster_agent::desktop_chat::ChatApp::Claude)
            .map(|app| {
                (
                    app.profile().provider(),
                    "catalog".to_owned(),
                    "chat_history",
                )
            }),
        Req::AgentChatOpen(r) => chat_app(&r.provider).ok().map(|app| {
            (
                app.profile().provider(),
                if r.chat.is_empty() {
                    "new_chat".to_owned()
                } else {
                    r.chat.clone()
                },
                "chat_open",
            )
        }),
        Req::AgentChatOptions(r) => option_target(daemon, &r.session),
        Req::AgentChatSetOptions(r) => option_target(daemon, &r.session),
        _ => None,
    };
    let work = muster_agent::native_navigation::restore::Navigation::with_window_scope(
        chat_control_in_window(daemon, request),
    );
    #[cfg(target_os = "macos")]
    if let Some((provider, binding, operation)) = target {
        return Box::pin(crate::ax_recovery::guarded(
            daemon, provider, &binding, operation, work,
        ))
        .await;
    }
    work.await
}

#[cfg(target_os = "macos")]
fn option_target(daemon: &Daemon, session: &str) -> Option<(&'static str, String, &'static str)> {
    let (app, _) = crate::agent_bridge::session_app(daemon.agent()?, session)?;
    (!app.local_interface()).then(|| (app.provider(), session.to_owned(), "chat_options"))
}

async fn chat_control_in_window(daemon: &Arc<Daemon>, request: Req) -> Result<Resp, Error> {
    Ok(match request {
        Req::AgentChats(r) => {
            let agent = agent_of(daemon)?.clone();
            let app = chat_app(&r.provider)?;
            let _provider = if r.full_history && app != muster_agent::desktop_chat::ChatApp::ChatGpt
            {
                desktop_ready(daemon)?;
                crate::agent_bridge::hold(daemon, app.profile(), LockKind::Chat, "load history")
                    .await?
            } else {
                None
            };
            let cache_key = format!("desktop-chat-history-v1:{}", r.provider);
            let saved = daemon.store().meta(&cache_key)?;
            let mut cache = muster_agent::chat_catalog::HistoryCache::restore(saved.as_deref());
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let cached_ax = r.full_history && app == muster_agent::desktop_chat::ChatApp::Claude;
            let full_history = cached_ax && cache.needs_full(now);
            if full_history {
                cache.attempted(now);
                daemon.store().set_meta(
                    &cache_key,
                    &serde_json::to_vec(&cache)
                        .map_err(|e| Error::Unavailable(e.to_string().into()))?,
                )?;
            }
            let mut catalog = crate::agent_bridge::chat_catalog(
                daemon.platform().as_ref(),
                agent.clone(),
                app,
                full_history,
            )
            .await?;
            if cached_ax {
                cache.merge(&mut catalog, now);
                daemon.store().set_meta(
                    &cache_key,
                    &serde_json::to_vec(&cache)
                        .map_err(|e| Error::Unavailable(e.to_string().into()))?,
                )?;
            }
            drop(_provider);
            // What a client weighs when it picks a Mac for its chats.
            catalog.busy = crate::agent_bridge::holder(daemon, app.profile())
                .map(|h| h.kind.as_str().to_string())
                .unwrap_or_default();
            catalog.agent_working = agent.list(None, usize::MAX).iter().any(|s| {
                s.provider == app.provider().as_str() && s.mode != "chat" && s.state == "running"
            });
            Resp::AgentChats(catalog)
        }
        Req::AgentChatOpen(r) => {
            desktop_ready(daemon)?;
            let agent = agent_of(daemon)?.clone();
            let app = chat_app(&r.provider)?;
            let _app =
                crate::agent_bridge::hold(daemon, app.profile(), LockKind::Chat, "open").await?;
            let chat = (!r.chat.is_empty()).then_some(r.chat.as_str());
            let session = crate::agent_bridge::open_chat(
                daemon.platform().as_ref(),
                agent.clone(),
                app,
                chat,
            )
            .await?;
            Resp::AgentSession(
                agent
                    .session(&session)
                    .ok_or_else(|| Error::NotFound(session.clone().into()))?,
            )
        }
        Req::AgentChatOptions(r) => {
            Resp::AgentChatOptions(session_options(daemon, &r.session, None).await?)
        }
        Req::AgentChatSetOptions(r) => {
            if r.model.is_empty() && r.effort.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::CHOOSE_MODEL_EFFORT
                )));
            }
            Resp::AgentChatOptions(
                session_options(daemon, &r.session, Some((&r.model, &r.effort))).await?,
            )
        }
        _ => {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::NOT_CHAT_CONTROL_REQUEST
            )));
        }
    })
}

fn send_status(daemon: &Daemon, request: &v1::AgentSendRequest) -> Result<Resp, Error> {
    use muster_proto::Message;
    if request.op_id.is_empty() || request.session.is_empty() {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::RECEIPT_REQUIRES_ORIGINAL_OPERATION_SESSION
        )));
    }
    let outcome =
        daemon
            .store()
            .ledger()
            .outcome(&request.op_id, "agent.send", &request.encode_to_vec())?;
    Ok(match outcome {
        muster_store::Outcome::UserConfirmed => op_result_keyed(
            Status::UserConfirmed,
            muster_agent::display!(send::USER_CONFIRMED_NO_RECEIPT),
            request.session.clone(),
        ),
        muster_store::Outcome::Applied(id) => op_result(
            Status::Applied,
            "",
            String::from_utf8(id).map_err(|_| {
                Error::Unavailable(muster_agent::display!(daemon_errors::INVALID_RECEIPT))
            })?,
        ),
        muster_store::Outcome::Rejected(reason) => op_result(
            Status::Rejected,
            String::from_utf8_lossy(&reason).into_owned(),
            "",
        ),
        muster_store::Outcome::Conflict => {
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::RECEIPT_DOES_NOT_MATCH_ORIGINAL_SEND
            )));
        }
        muster_store::Outcome::Unknown => op_result(
            Status::Unknown,
            "Waiting for confirmation; the message will not be resent",
            "",
        ),
    })
}

pub(crate) async fn locked_operation(daemon: &Arc<Daemon>, request: Req) -> Result<Resp, Error> {
    if let Req::TerminalCreate(r) = request {
        validate_locked_terminal_creation(daemon, &r)?;
        return create_native_terminal(daemon, r).await;
    }
    // The console is this lease's: the creation looks for its receipt as
    // briefly as a scheduled one, then read-only after relock (ADR 0007).
    if let Req::AgentNativeCreate(r) = request {
        native_creation(daemon, &r)?;
        return crate::native_create::scheduled(
            daemon,
            r,
            crate::scheduler::IN_LEASE_RECEIPT,
            true,
        )
        .await;
    }

    let session = native_session(daemon, &request);
    native_operation(daemon, request, session).await
}

#[cfg(target_os = "macos")]
async fn quiet_before_send(
    agent: &muster_agent::AgentService,
    session: &str,
) -> Result<(), muster_agent::Error> {
    muster_agent::control_guard::wait_for_quiet(
        crate::agent_bridge::session_input_idle(agent, session),
        Duration::from_millis(250),
        Duration::from_secs(3),
    )
    .await
}

/// Whether an error from preparing an Accessibility send means
/// Accessibility could not reach the conversation before typing (ADR 0005).
#[cfg(target_os = "macos")]
fn accessibility_unreachable(error: &Error) -> bool {
    use muster_agent::route::AccessibilityFailure;
    accessibility_failure(error) == AccessibilityFailure::Unreachable
}

#[cfg(target_os = "macos")]
fn accessibility_failure(error: &Error) -> muster_agent::route::AccessibilityFailure {
    use muster_agent::route::AccessibilityFailure;
    match error {
        Error::Unavailable(_)
        | Error::NotFound(_)
        | Error::Busy(_)
        | Error::Timeout(_)
        | Error::Conflict(_) => AccessibilityFailure::Unreachable,
        _ => AccessibilityFailure::Other,
    }
}

/// Only Codex may fall back to app-server IPC after an unsubmitted AX
/// preparation failure. Claude stays in the original AX recovery scope.
#[cfg(target_os = "macos")]
async fn send_without_accessibility(
    agent: &Arc<muster_agent::AgentService>,
    session: &str,
    text: &str,
    accessibility: Error,
    fell_back: &std::sync::atomic::AtomicBool,
) -> Result<String, Error> {
    use muster_agent::control_guard;
    use std::sync::atomic::Ordering;
    let not_started = control_guard::current_delivery().is_some_and(|d| d.not_started());
    if !muster_agent::route::accessibility_send_falls_back(
        accessibility_failure(&accessibility),
        not_started,
    ) || control_guard::check().is_err()
    {
        return Err(accessibility);
    }
    match agent.desktop_writer(session, codex_owner).await {
        Ok((Some(writer), _)) => {
            log::info!(
                "Agent send target={session:?}: Accessibility could not reach the conversation, using desktop app-server IPC: {accessibility}"
            );
            fell_back.store(true, Ordering::Release);
            return Ok(writer.send(agent, session, text).await?);
        }
        Ok((None, issue)) => {
            log::info!(
                "Agent send target={session:?}: no desktop app-server IPC after Accessibility: {issue:?}"
            );
        }
        Err(error) => {
            log::info!(
                "Agent send target={session:?}: desktop app-server IPC refused after Accessibility: {error}"
            );
        }
    }
    Err(accessibility)
}

/// Types a message for a session an Orca terminal runs into that terminal
/// through Accessibility, after Orca's runtime did not answer before
/// anything was dispatched (ADR 0011). Same provider FIFO and ledger
/// entry; Shared Rust identifies the terminal and refuses anything
/// ambiguous, and the provider's transcript confirms the message.
#[cfg(target_os = "macos")]
async fn orca_ax_fallback(
    daemon: &Arc<Daemon>,
    agent: &Arc<muster_agent::AgentService>,
    session: &str,
    text: &str,
    mark: muster_agent::orca_ide::ax_fallback::Mark,
) -> Result<String, Error> {
    use muster_agent::orca_ide::ax_fallback;
    use muster_platform::macos::orca_terminal;
    let refused = |why: &str| {
        Error::Unavailable(muster_agent::display!(
            agent_errors::NOT_SENT_BECAUSE,
            why = why
        ))
    };
    if !crate::agent_bridge::drives_desktop(daemon.platform().as_ref()) {
        return Err(refused("This device has no desktop Accessibility control"));
    }
    if daemon.platform().locked() && !crate::locked_use::navigation_is_covered()? {
        return Err(refused(
            "This Mac is locked, so Muster cannot type into Orca",
        ));
    }
    let (pid, start) = mark.process();
    if !orca_terminal::processes().contains(&(pid, start)) {
        return Err(refused("Orca is no longer the process Muster last read"));
    }
    ax_fallback::typable(text)?;
    let (before, newest) = agent.transcript_before_typing(session).await?;
    ax_fallback::quiet_since(&mark, newest)?;
    log::info!("Orca runtime unreachable before dispatch, trying AX in its terminal");
    muster_agent::control_guard::wait_for_quiet(
        move || orca_terminal::input_idle(pid),
        Duration::from_millis(250),
        Duration::from_secs(3),
    )
    .await?;
    let typed = text.to_owned();
    muster_agent::control_guard::spawn_blocking(move || {
        let mut window = orca_terminal::OrcaWindow::open(pid);
        ax_fallback::deliver(&mut window, &mark, &typed)
    })
    .await
    .map_err(|e| Error::Unavailable(e.to_string().into()))??;
    agent.orca_ax_receipt(session, &before, text).await?;
    Ok(session.to_owned())
}

/// Bind the original request before touching a window. A duplicate must
/// neither prepare the UI nor run the submission closure (ADR 0005).
async fn prepared_send<F>(
    daemon: &Daemon,
    request: v1::AgentSendRequest,
    prepare: impl Future<Output = Result<(), Error>>,
    submit: impl FnOnce(v1::AgentSendRequest) -> F,
) -> Result<Resp, Error>
where
    F: Future<Output = Result<String, Error>>,
{
    use muster_proto::Message as _;
    muster_proto::attachments::validate(&request.text, &request.attachments)
        .map_err(|e| Error::Invalid(e.into()))?;
    if muster_agent::desktop_chat::app_of(&request.session).is_some()
        && !request.attachments.is_empty()
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::DESKTOP_CHATS_TAKE_TEXT_ONLY_NOTHING
        )));
    }
    let body = request.encode_to_vec();
    let op_id = request.op_id.clone();
    let subject = request.session.clone();
    ledgered(
        daemon,
        &op_id,
        "agent.send",
        &subject,
        true,
        &body,
        async move {
            #[cfg(target_os = "macos")]
            if let Some(operation) = daemon.store().ledger().pending_send(&request.session)?
                && operation != request.release_unconfirmed
                && let Some(agent) = daemon.agent()
            {
                let _ = agent.desktop_receipt(&request.session, &operation).await;
            }
            if let Some(operation) = daemon.store().ledger().pending_send(&request.session)?
                && request.release_unconfirmed != operation
            {
                return Err(Error::Unconfirmed {
                    message: muster_agent::display!(
                        agent_errors::EARLIER_WRITE_UNCONFIRMED,
                        earlier = operation.clone()
                    ),
                    operation,
                });
            }
            prepare.await?;
            submit(request).await
        },
    )
    .await
}

#[cfg(any(windows, target_os = "macos"))]
fn explain_native_send(response: &mut Resp, reason: Text) {
    let route = if cfg!(windows) { "UI Automation" } else { "AX" };
    explain_send_route(response, reason, route);
}

/// Names the route a prompt took instead of its first one, and why, in
/// the result the sender sees. A duplicate keeps its earlier words.
#[cfg(any(windows, target_os = "macos"))]
fn explain_send_route(response: &mut Resp, reason: Text, route: &str) {
    use muster_agent::display_text::{k, keyed_with};
    let Resp::OpResult(r) = response else { return };
    let args = [("route", route.to_owned())];
    let text = match Status::try_from(r.status) {
        Ok(Status::Applied) => keyed_with(k::agents::IPC_AX, &args, &[("reason", reason)]),
        Ok(Status::Rejected | Status::Unknown) if r.unconfirmed.is_empty() => {
            let error = Text {
                english: r.message.clone(),
                named: r.text.clone().map(Box::new),
            };
            keyed_with(
                k::agents::IPC_AX_ERROR,
                &args,
                &[("reason", reason), ("error", error)],
            )
        }
        _ => return,
    };
    (r.message, r.text) = text.split();
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn desktop_ipc_fallback_preserves_delivery_and_recovery() {
    use muster_agent::codex_writer::IpcIssue;
    for status in [
        Status::Applied,
        Status::Rejected,
        Status::Unknown,
        Status::Duplicate,
    ] {
        let mut response = op_result(status, "original", "session");
        if let Resp::OpResult(r) = &mut response {
            r.recovery = "show_window".into();
        }
        explain_native_send(&mut response, IpcIssue::NotLoaded.reason());
        let Resp::OpResult(r) = response else {
            panic!()
        };
        assert_eq!(r.status, status as i32);
        assert_eq!(r.recovery, "show_window");
        assert_eq!(r.result_id, "session");
        assert_eq!(r.message.contains("IPC"), status != Status::Duplicate);
        assert_eq!(r.message.contains("original"), status != Status::Applied);
    }
}

/// The Codex app-server serving the desktop: the opt-in relay's child or
/// the managed daemon, checked before any RPC (ADR 0005).
#[cfg(windows)]
pub(crate) fn codex_owner(pid: u32) -> bool {
    crate::desktop_session::console_worker::codex_owner(pid)
}
#[cfg(target_os = "macos")]
pub(crate) fn codex_owner(pid: u32) -> bool {
    let verified = muster_platform::macos::codesign::process_satisfies(
        pid,
        &format!(
            "anchor apple generic and identifier \"codex\" and certificate leaf[subject.OU] = \"{}\"",
            muster_core::apps::CODEX.team_id
        ),
    );
    if !verified {
        name_refused_codex_peer(pid);
    }
    verified
}

/// Names a Codex IPC peer that failed the identity check, once per
/// process, at warn: a `codex app-server` that is not the desktop's, such
/// as a stale daemon whose executable an upgrade deleted, can keep the
/// managed endpoint's socket. Sends then use Accessibility, and the send
/// log says only `reason=Identity`. Logging only.
#[cfg(target_os = "macos")]
fn name_refused_codex_peer(pid: u32) {
    use muster_platform::macos::{codesign, procs};
    static NAMED: std::sync::Mutex<RefusedPeers> =
        std::sync::Mutex::new(RefusedPeers(std::collections::VecDeque::new()));
    let start = codesign::process_start(pid);
    if !NAMED.lock().unwrap().first((pid, start)) {
        return;
    }
    let path = procs::executable(pid);
    let alive = start.is_some() && codesign::process_start(pid) == start;
    log::warn!(
        "Codex desktop IPC peer pid={pid} executable={} failed the identity check; \
         its endpoint is not used while this process holds the socket",
        refused_peer_executable(path.as_deref(), alive)
    );
}

/// The refused Codex IPC peers already named, by pid and launch.
#[cfg(target_os = "macos")]
struct RefusedPeers(std::collections::VecDeque<(u32, Option<u64>)>);

#[cfg(target_os = "macos")]
impl RefusedPeers {
    const KEPT: usize = 16;

    /// Whether `peer` is named for the first time; the oldest of
    /// [`Self::KEPT`] is forgotten.
    fn first(&mut self, peer: (u32, Option<u64>)) -> bool {
        if self.0.contains(&peer) {
            return false;
        }
        if self.0.len() == Self::KEPT {
            self.0.pop_front();
        }
        self.0.push_back(peer);
        true
    }
}

/// What the log says of a refused peer's executable: the file it runs,
/// or that the file is gone while the process still runs.
#[cfg(target_os = "macos")]
fn refused_peer_executable(path: Option<&std::path::Path>, alive: bool) -> String {
    match (path, alive) {
        (Some(path), _) => path.display().to_string(),
        (None, true) => "gone (deleted or replaced since it started)".into(),
        (None, false) => "unknown (the process exited)".into(),
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn names_each_refused_codex_peer_once() {
    let mut named = RefusedPeers(Default::default());
    assert!(named.first((7, Some(1))));
    assert!(!named.first((7, Some(1))));
    // The same pid in a later launch is another peer.
    assert!(named.first((7, Some(2))));
    assert!(named.first((8, None)));
    assert!(!named.first((8, None)));
    for pid in 100..100 + RefusedPeers::KEPT as u32 {
        assert!(named.first((pid, Some(1))));
    }
    assert_eq!(named.0.len(), RefusedPeers::KEPT);
    assert!(named.first((7, Some(1))));
    let path = std::path::Path::new("/opt/example/bin/codex");
    assert_eq!(
        refused_peer_executable(Some(path), true),
        "/opt/example/bin/codex"
    );
    assert!(refused_peer_executable(None, true).starts_with("gone"));
    assert!(refused_peer_executable(None, false).starts_with("unknown"));
}

async fn native_operation(
    daemon: &Arc<Daemon>,
    request: Req,
    session: Result<String, Error>,
) -> Result<Resp, Error> {
    if let Ok(id) = &session
        && let Some(agent) = daemon.agent()
    {
        agent.check_terminal_owner(id).await?;
        // A CLI in an Orca terminal that Orca's record does not name is
        // found by its process instead (ADR 0011).
        #[cfg(target_os = "macos")]
        crate::orca_pane::adopt(agent, id).await;
    }
    // A session driven through its app's plugin (DeepSeek Harness, ADR
    // 0012) needs no Accessibility, input quiet or navigation; the queue,
    // the desktop lock, Locked Use and the ledger apply as to any session.
    let route = session
        .as_ref()
        .ok()
        .and_then(|id| daemon.agent()?.route(id));
    let plugin = route
        .as_ref()
        .is_some_and(|r| r.route() == muster_agent::route::Route::Plugin);
    // Peer delivery needs the desktop grant but never drives Accessibility.
    // Resolve the writer first for sends. Keep the OS prerequisite before
    // any native navigation, ledger or attachment writes.
    let require_accessibility = || {
        if daemon.platform().accessibility() == Some(false) {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::ACCESSIBILITY_NOT_GRANTED_RETRY,
                daemon = daemon.name()
            )));
        }
        Ok(())
    };
    if !plugin && !matches!(&request, Req::AgentSend(_)) {
        require_accessibility()?;
    }
    if matches!(
        request,
        Req::AgentChats(_)
            | Req::AgentChatOpen(_)
            | Req::AgentChatOptions(_)
            | Req::AgentChatSetOptions(_)
    ) {
        return chat_control(daemon, request).await;
    }
    let agent = agent_of(daemon)?;
    let session = session?;
    let app = route.and_then(|r| muster_agent::profile::app(&r.provider));
    require_capability(app, &session, &request)?;
    agent.require_desktop_input(&session)?;
    if plugin && !agent.has_controller(&session) {
        return Err(Error::Unavailable(
            no_local_interface(agent, &session).into(),
        ));
    }
    let what = match &request {
        Req::AgentOrganize(_) => "organize",
        Req::AgentSend(_) => "send",
        Req::AgentRespond(_) => "respond",
        Req::AgentInspect(_) => "inspect",
        Req::AgentComplete(_) => "complete",
        _ => "interrupt",
    };
    let op_id = match &request {
        Req::AgentOrganize(r) => r.op_id.as_str(),
        Req::AgentSend(r) => r.op_id.as_str(),
        Req::AgentRespond(r) => r.op_id.as_str(),
        Req::AgentInterrupt(r) => r.op_id.as_str(),
        _ => "",
    }
    .to_owned();
    let preparation_started = std::time::Instant::now();
    // A Codex desktop approval the app-server asked Muster too is answered
    // over IPC: no window, navigation or Accessibility (ADR 0005). Only a
    // Mac answers approvals; a Windows host takes prompts and question-card
    // answers only.
    #[cfg(target_os = "macos")]
    let ipc_answer = matches!(&request, Req::AgentRespond(r)
        if r.answers.is_empty() && agent.answers_over_ipc(&session, &r.interaction));
    #[cfg(not(target_os = "macos"))]
    let ipc_answer = false;
    log::info!("Agent {what} op={op_id:?} target={session:?}: waiting for provider queue");
    // FIFO for this provider, including navigation, input and its receipt.
    let held = if plugin && matches!(&request, Req::AgentSend(_)) {
        crate::agent_bridge::hold_plugin_prompt(daemon, agent, &session).await
    } else if matches!(&request, Req::AgentSend(_)) {
        // The foreground window is checked once the send is known to drive
        // the app (below), never for a peer or IPC delivery (ADR 0005).
        crate::agent_bridge::hold_send(daemon, agent, &session).await
    } else if ipc_answer {
        crate::agent_bridge::hold_without_window(daemon, agent, &session, what).await
    } else {
        crate::agent_bridge::hold_session(daemon, agent, &session, what).await
    };
    let _app = match held.inspect_err(|error| {
        log::warn!("Agent {what} op={op_id:?} target={session:?}: native preparation failed before ledger phase=provider_queue elapsed_ms={}: {error}", preparation_started.elapsed().as_millis());
    }) {
        Ok(guard) => guard,
        Err(error @ Error::Timeout(_)) => {
            return Ok(op_result(Status::Rejected, error.to_string(), ""));
        }
        Err(error) => return Err(error),
    };
    log::info!(
        "Agent {what} op={op_id:?} target={session:?}: route selection started queue_ms={}",
        preparation_started.elapsed().as_millis()
    );
    // A host change while this request waited must never transfer an
    // already prepared operation to a different writer.
    if !plugin {
        agent.check_terminal_owner(&session).await?;
        if agent.orca_only(&session) {
            return Err(Error::Conflict(muster_agent::display!(
                agent_errors::SELECTED_SESSION_CHANGED_UNOBSERVABLE
            )));
        }
    }
    // A prompt to a running desktop app takes Accessibility first; the
    // app's own channels carry it only when Accessibility could not reach
    // the conversation (ADR 0005). Nothing here starts the app.
    #[cfg(target_os = "macos")]
    let codex_channel = crate::agent_bridge::session_app(agent, &session)
        .is_some_and(|(app, _)| muster_agent::route::allows_desktop_ipc(app.provider()));
    #[cfg(target_os = "macos")]
    let ax_first = !plugin
        && matches!(&request, Req::AgentSend(_))
        && muster_agent::route::send_takes_accessibility_first(
            daemon.platform().accessibility(),
            crate::agent_bridge::session_app_running(agent, &session),
        );
    #[cfg(windows)]
    let ax_first = false;
    #[cfg(windows)]
    let codex_channel = true;
    #[cfg(any(windows, target_os = "macos"))]
    let (writer, ipc_issue) = if !plugin
        && codex_channel
        && !ax_first
        && matches!(&request, Req::AgentSend(_))
        && daemon.platform().accessibility() == Some(true)
    {
        agent.desktop_writer(&session, codex_owner).await?
    } else {
        (None, None)
    };
    #[cfg(any(windows, target_os = "macos"))]
    if writer.is_some() {
        log::info!("Agent send op={op_id:?} selected desktop app-server IPC");
    }
    // A Codex thread whose app is closed and that no other process has
    // open continues in Muster's own app-server child, with the same
    // queue, ledger and write guard (ADR 0005). Its refusals are recorded
    // like the app's: a duplicate of an earlier operation gets that
    // operation's outcome, not a new refusal.
    #[cfg(target_os = "macos")]
    let (resumed, refused) = if !plugin
        && codex_channel
        && writer.is_none()
        && matches!(&request, Req::AgentSend(_))
        && crate::agent_bridge::drives_desktop(daemon.platform().as_ref())
    {
        match crate::agent_bridge::closed_app_thread(agent, &session).await {
            Ok(thread) => (thread, None),
            Err(error) => (None, Some(error)),
        }
    } else {
        (None, None)
    };
    #[cfg(target_os = "macos")]
    let resuming = resumed.is_some() || refused.is_some();
    #[cfg(not(target_os = "macos"))]
    let resuming = false;
    #[cfg(target_os = "macos")]
    let native = !plugin && writer.is_none() && !resuming && !ipc_answer;
    #[cfg(windows)]
    let native = !plugin && writer.is_none();
    #[cfg(not(any(windows, target_os = "macos")))]
    let native = !plugin;
    // Why Accessibility could not prepare a prompt it was to carry first,
    // for the app's own channel inside the same ledger entry (ADR 0005).
    #[cfg(target_os = "macos")]
    let ax_failed = &std::sync::Mutex::new(None::<Error>);
    #[cfg(target_os = "macos")]
    let ax_fell_back = &std::sync::atomic::AtomicBool::new(false);
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut native = native;
    if native && matches!(&request, Req::AgentSend(_)) {
        require_accessibility()?;
        if let Some((app, _)) = crate::agent_bridge::session_app(agent, &session)
            && let Err(error) = crate::agent_bridge::quiet_window(daemon, app).await
        {
            log::warn!(
                "Agent {what} op={op_id:?} target={session:?}: native preparation failed before ledger phase=foreground_window elapsed_ms={}: {error}",
                preparation_started.elapsed().as_millis()
            );
            #[cfg(target_os = "macos")]
            if codex_channel && ax_first && accessibility_unreachable(&error) {
                *ax_failed.lock().unwrap() = Some(error);
                native = false;
            } else {
                return Err(error);
            }
            #[cfg(not(target_os = "macos"))]
            return Err(error);
        }
    }
    #[cfg(target_os = "macos")]
    let app = native
        .then(|| crate::agent_bridge::session_app(agent, &session))
        .flatten()
        .map(|(app, _)| app);
    #[cfg(target_os = "macos")]
    let destination = session.clone();
    #[cfg(target_os = "macos")]
    let ownership = Arc::new(_app);
    use crate::agent_bridge::NativePreparation;
    let action = match &request {
        Req::AgentSend(_) => NativePreparation::Send,
        Req::AgentRespond(r) if !r.answers.is_empty() => NativePreparation::Answer,
        Req::AgentInspect(_) => NativePreparation::Inspect,
        _ => NativePreparation::Other,
    };
    // Keep the nested AX walk and submission futures off the Locked Use
    // worker stack, including when the provider has a native fallback.
    let prepare = Box::pin(async {
        #[cfg(target_os = "macos")]
        if let Some(error) = refused {
            return Err(error);
        }
        let accessibility = async {
            #[cfg(target_os = "macos")]
            if matches!(action, NativePreparation::Send)
                && native
                && crate::agent_bridge::drives_desktop(daemon.platform().as_ref())
            {
                quiet_before_send(agent, &session).await.inspect_err(|error| {
                    log::warn!("Agent {what} op={op_id:?} target={session:?}: native preparation failed phase=quiet_input elapsed_ms={}: {error}", preparation_started.elapsed().as_millis());
                })?;
            }
            if native {
                crate::agent_bridge::prepare_native_request(daemon, agent.clone(), &session, action)
                .await
                .inspect_err(|error| {
                    log::warn!("Agent {what} op={op_id:?} target={session:?}: native preparation failed phase=window elapsed_ms={}: {error}", preparation_started.elapsed().as_millis());
                })?;
            }
            Ok::<(), Error>(())
        };
        let prepared = accessibility.await;
        // Accessibility typed nothing yet: the submission decides whether
        // the app's own channel carries the prompt (ADR 0005).
        #[cfg(target_os = "macos")]
        let prepared = match prepared {
            Err(error) if codex_channel && ax_first && accessibility_unreachable(&error) => {
                *ax_failed.lock().unwrap() = Some(error);
                Ok(())
            }
            prepared => prepared,
        };
        prepared?;
        let route = if native {
            "native"
        } else if plugin {
            "plugin"
        } else if resuming {
            "resume"
        } else {
            "IPC"
        };
        log::info!(
            "Agent {what} op={op_id:?} target={session:?}: {route} preparation ready elapsed_ms={}",
            preparation_started.elapsed().as_millis()
        );
        Ok::<(), Error>(())
    });
    let operation = async {
        if let Req::AgentSend(r) = request {
            let agent = agent.clone();
            let root = daemon.config.dir.join("attachments");
            // Only fresh ledger entries poll this operation's preparation.
            #[cfg(any(windows, target_os = "macos"))]
            let mut prepared_native = false;
            #[cfg(any(windows, target_os = "macos"))]
            let prepare = async {
                prepared_native = native;
                prepare.await
            };
            #[cfg(target_os = "macos")]
            let orca_fallback = Arc::new(std::sync::atomic::AtomicBool::new(false));
            #[cfg(target_os = "macos")]
            let orca_fallen_back = orca_fallback.clone();
            let response = Box::pin(prepared_send(daemon, r, prepare, |r| async move {
                let upload_session = r.session.clone();
                let text = tokio::task::spawn_blocking(move || {
                    muster_agent::attachments::prepare_for_session(
                        &root,
                        &upload_session,
                        &r.text,
                        &r.attachments,
                    )
                })
                .await
                .map_err(|e| Error::Unavailable(e.to_string().into()))??;
                // The user checked the Mac: the earlier write never arrived.
                if !r.release_unconfirmed.is_empty() {
                    let guarded = daemon.store().ledger().pending_send(&r.session)?.is_some();
                    let agent = agent.clone();
                    let session = r.session.clone();
                    let operation = r.release_unconfirmed.clone();
                    muster_agent::control_guard::spawn_blocking(move || {
                        agent.release_unconfirmed(&session, &operation)
                    })
                    .await
                    .map_err(|e| Error::Unavailable(e.to_string().into()))??;
                    if guarded
                        && !daemon
                            .store()
                            .ledger()
                            .release_send(&r.session, &r.release_unconfirmed)?
                    {
                        return Err(Error::Conflict(muster_agent::display!(
                            agent_errors::NOT_SENT_EARLIER_SEND_DID_REACH
                        )));
                    }
                }
                if plugin {
                    let sent = agent.send_to_plugin(&r.session, &text).await;
                    // Once, only when Orca's runtime did not answer before
                    // anything was dispatched (ADR 0011).
                    #[cfg(target_os = "macos")]
                    if sent.is_err()
                        && muster_agent::control_guard::current_delivery()
                            .is_some_and(|d| d.not_started())
                        && let Some(mark) = agent.orca_ax_fallback(&r.session)
                    {
                        orca_fallen_back.store(true, std::sync::atomic::Ordering::Release);
                        let mark = mark?;
                        require_accessibility()?;
                        return crate::ax_recovery::guarded(
                            daemon,
                            "orca-ide",
                            &r.session,
                            "orca_terminal",
                            orca_ax_fallback(daemon, &agent, &r.session, &text, mark),
                        )
                        .await;
                    }
                    return Ok(sent?);
                }
                #[cfg(any(windows, target_os = "macos"))]
                if let Some(writer) = writer {
                    return Ok(writer.send(&agent, &r.session, &text).await?);
                }
                #[cfg(target_os = "macos")]
                if let Some(thread) = resumed {
                    return Ok(thread.send(&agent, &text, None).await?);
                }
                #[cfg(target_os = "macos")]
                let failed = ax_failed.lock().unwrap().take();
                #[cfg(target_os = "macos")]
                if let Some(error) = failed {
                    return send_without_accessibility(
                        &agent,
                        &r.session,
                        &text,
                        error,
                        ax_fell_back,
                    )
                    .await;
                }
                // A new desktop chat answers with the conversation it became.
                Ok(agent.send_to(&r.session, &text).await?)
            }))
            .await?;
            #[cfg(any(windows, target_os = "macos"))]
            if prepared_native && let Some(reason) = ipc_issue {
                let mut response = response;
                explain_native_send(&mut response, reason.reason());
                return Ok(response);
            }
            // Accessibility could not reach the conversation: the prompt
            // went, or was refused, through the app's own channel (ADR 0005).
            #[cfg(target_os = "macos")]
            if ax_fell_back.load(std::sync::atomic::Ordering::Acquire) {
                let mut response = response;
                explain_send_route(
                    &mut response,
                    muster_agent::display!(agents::AX_UNREACHABLE),
                    "IPC",
                );
                return Ok(response);
            }
            // Orca's runtime did not answer: the message went, or was
            // refused, through Accessibility (ADR 0011).
            #[cfg(target_os = "macos")]
            if orca_fallback.load(std::sync::atomic::Ordering::Acquire) {
                let mut response = response;
                explain_native_send(
                    &mut response,
                    muster_agent::display!(agents::ORCA_RUNTIME_UNREACHABLE),
                );
                return Ok(response);
            }
            return Ok(response);
        }
        prepare.await?;
        Ok(match request {
            Req::AgentOrganize(r) => {
                let agent = agent.clone();
                let body = muster_proto::Message::encode_to_vec(&r);
                let subject = r.session.clone();
                let op_id = r.op_id.clone();
                ledgered(
                    daemon,
                    &op_id,
                    "agent.organize",
                    &subject,
                    true,
                    &body,
                    async move { Ok(agent.organize(r).await?) },
                )
                .await?
            }
            Req::AgentComplete(r) => Resp::AgentCompletion(v1::AgentCompletion {
                text: agent.complete(&r.session).await?,
                session: r.session,
            }),
            Req::AgentInspect(r) => {
                // Observe before the covered read completes, not on a later poll
                // that may run only after the console has relocked.
                agent.refresh_interactions(&r.session).await?;
                let agent = agent.clone();
                let text = muster_agent::control_guard::spawn_blocking(move || {
                    agent.question_diagnostic(&r.session)
                })
                .await
                .map_err(|e| Error::Unavailable(e.to_string().into()))??;
                Resp::DebugText(v1::DebugText { text })
            }
            Req::AgentRespond(r) => {
                let agent = agent_of(daemon)?.clone();
                let body = muster_proto::Message::encode_to_vec(&r);
                let subject = if r.session.is_empty() {
                    r.interaction.clone()
                } else {
                    r.session.clone()
                };
                let question_count = r.answers.len();
                let mut response = ledgered(
                    daemon,
                    &r.op_id,
                    "agent.respond",
                    &subject,
                    true,
                    &body,
                    async move {
                        if !r.answers.is_empty() {
                            if r.session.is_empty() {
                                return Err(crate::Error::Invalid(muster_agent::display!(
                                    daemon_errors::QUESTION_ANSWERS_REQUIRE_SESSION
                                )));
                            }
                            agent
                                .answer_questions(&r.session, &r.interaction, &r.answers)
                                .await?;
                        } else if r.session.is_empty() {
                            agent.respond(&r.interaction, &r.option, &r.answer).await?;
                        } else {
                            agent
                                .respond_in_session(
                                    &r.session,
                                    &r.interaction,
                                    &r.option,
                                    &r.answer,
                                )
                                .await?;
                        }
                        Ok(r.interaction)
                    },
                )
                .await?;
                if question_count > 0
                    && let Resp::OpResult(result) = &mut response
                    && matches!(
                        Status::try_from(result.status),
                        Ok(Status::Applied | Status::Duplicate)
                    )
                {
                    (result.message, result.text) =
                        muster_agent::display!(agents::QUESTIONS_ANSWERED, count = question_count)
                            .split();
                }
                response
            }
            Req::AgentInterrupt(r) => {
                let agent = agent_of(daemon)?.clone();
                let body = r.session.clone().into_bytes();
                let subject = r.session.clone();
                ledgered(
                    daemon,
                    &r.op_id,
                    "agent.interrupt",
                    &subject,
                    true,
                    &body,
                    async move {
                        agent.interrupt(&r.session).await?;
                        Ok(r.session)
                    },
                )
                .await?
            }
            _ => {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::NOT_LOCKED_AGENT_OPERATION
                )));
            }
        })
    };
    #[cfg(target_os = "macos")]
    if let Some(app) = app {
        use muster_agent::ax_recovery::Purpose;
        let purpose = if what == "send" {
            Purpose::Send
        } else {
            Purpose::Single
        };
        let run = crate::ax_recovery::task(
            Arc::downgrade(daemon),
            app.provider(),
            &destination,
            purpose,
        );
        let result = crate::navigation_restore::run(
            daemon,
            app,
            Some(&destination),
            crate::locked_use::navigation_is_covered()?,
            ownership,
            if what == "inspect" && app.provider() == "claude" {
                agent.inspection_navigation(&destination)
            } else {
                Default::default()
            },
            run.clone().scope(operation),
        )
        .await;
        let status = match &result {
            Ok(Resp::OpResult(r)) => {
                Status::try_from(r.status).map_or("unknown", |s| s.as_str_name())
            }
            Ok(_) => "ok",
            Err(_) => "error",
        };
        let failed = match &result {
            Ok(Resp::OpResult(r)) => matches!(
                Status::try_from(r.status),
                Ok(Status::Rejected | Status::Unknown)
            ),
            Ok(_) => false,
            Err(_) => true,
        };
        let unknown_send = run.submission()
            && matches!(&result,
            Ok(Resp::OpResult(r)) if r.status == Status::Unknown as i32);
        if failed && (!run.used() || unknown_send) {
            // No safe, more specific tool applied. Check the original
            // operation only. Never resubmit from a terminal error.
            use muster_agent::ax_recovery::{Stage, Tool, request};
            if run
                .clone()
                .scope(request(app.provider(), &destination, Stage::Receipt, 0))
                .await
                == Some(Tool::Verify)
            {
                if what == "send" {
                    let guard = agent.desktop_write_guard(&destination);
                    guard.reconcile();
                    log::info!("ax_recovery verify send_pending={}", guard.is_unconfirmed());
                } else {
                    let observed = agent.refresh_interactions(&destination).await.is_ok();
                    log::info!("ax_recovery verify observation={observed}");
                }
            }
        }
        if run.used() || failed {
            log::info!(
                "ax_recovery operation={what} op={op_id:?} attempted={} outcome={status}",
                run.used()
            );
        }
        return result;
    }
    operation.await
}

/// Why a session of an app driven through its local interface has no
/// controller. An app that serves the interface itself (`[runtime]`) is
/// named from its profile; DeepSeek Harness's wording is its own. A
/// Windows host refuses the same way, so the words name no platform.
fn no_local_interface(agent: &muster_agent::AgentService, session: &str) -> String {
    let own = agent
        .session(session)
        .and_then(|info| muster_agent::profile::app(&info.provider))
        .filter(|app| app.runtime.is_some());
    match own {
        Some(app) => format!(
            "{} is not running on this device, or its version is not one Muster supports. Nothing was sent.",
            app.app.agent_label
        ),
        None => "DeepSeek Harness is not running with Muster's plugin on this device; install it (deploy/deepseek-harness) and restart the app. Nothing was sent.".into(),
    }
}

/// Whether this build's Accessibility adapter controls desktop agent
/// sessions beyond a prompt, which its DeviceInfo advertises as
/// `muster_proto::APP_CONTROL` (ADR 0005). A Windows build's Codex adapter
/// sends and answers question cards, and does nothing else: it advertises
/// `muster_proto::APP_QUESTIONS` instead (ADR 0005). On a platform without
/// a desktop adapter only a controller attached in-process drives a
/// session, and its own checks decide, as before.
pub(crate) const APP_CONTROL: bool = !cfg!(windows);

/// The services of this build's DeviceInfo that its own host limit reads.
pub(crate) const HOST_SERVICES: &[&str] = if APP_CONTROL {
    &[muster_proto::APP_CONTROL]
} else {
    &[muster_proto::APP_QUESTIONS]
};

/// Refuses, before any queue or ledger entry, what this host's own adapter
/// does not implement for the session: on a Windows host, everything but a
/// prompt to a desktop agent session, and the answers to a Codex thread's
/// question cards. Clients hide the same controls
/// (`muster_agent::route::host_limit`).
fn require_host_adapter(
    app: &muster_agent::profile::App,
    session: &str,
    request: &Req,
) -> Result<(), Error> {
    require_host_adapter_on(app, session, request, std::env::consts::OS, HOST_SERVICES)
}

/// [`require_host_adapter`] on a host of `platform` that advertises
/// `services`.
fn require_host_adapter_on(
    app: &muster_agent::profile::App,
    session: &str,
    request: &Req,
    platform: &str,
    services: &[&str],
) -> Result<(), Error> {
    use muster_agent::route::Capability;
    match capability_of(request).or(match request {
        Req::AgentInspect(_) | Req::AgentComplete(_) => Some(Capability::Inspect),
        _ => None,
    }) {
        Some(capability) => host_offers_on(app, session, capability, platform, services),
        None => Ok(()),
    }
}

/// [`require_host_adapter`] for one capability.
fn host_offers(
    app: &muster_agent::profile::App,
    session: &str,
    capability: muster_agent::route::Capability,
) -> Result<(), Error> {
    host_offers_on(
        app,
        session,
        capability,
        std::env::consts::OS,
        HOST_SERVICES,
    )
}

/// [`host_offers`] on a host of `platform` that advertises `services`.
fn host_offers_on(
    app: &muster_agent::profile::App,
    session: &str,
    capability: muster_agent::route::Capability,
    platform: &str,
    services: &[&str],
) -> Result<(), Error> {
    let domain = muster_agent::session_ref::Domain::of(session);
    let limit = muster_agent::route::host_limit(app.app.provider, domain, platform, services);
    if limit.offers(capability) {
        return Ok(());
    }
    Err(Error::Unavailable(
        if limit.offers(muster_agent::route::Capability::Questions) {
            muster_agent::display!(
                daemon_errors::WINDOWS_TAKES_PROMPTS_AND_ANSWERS_ONLY,
                app = app.app.agent_label,
                what = capability.what()
            )
        } else {
            muster_agent::display!(
                daemon_errors::WINDOWS_TAKES_PROMPTS_ONLY,
                app = app.app.agent_label,
                what = capability.what()
            )
        },
    ))
}

/// Rejects an operation the session's app does not declare in its profile
/// (`[capabilities]`, ARCHITECTURE §3.6.4), or that this host's adapter
/// does not implement ([`require_host_adapter`]), before any queue, lock,
/// unlock or ledger entry. A declared operation still passes every engine
/// check, and so does a session with no profile to consult (one the catalog
/// does not list, driven by a controller attached in-process): the engine's
/// own checks decide those.
pub(crate) fn require_capability(
    app: Option<&muster_agent::profile::App>,
    session: &str,
    request: &Req,
) -> Result<(), Error> {
    let Some(app) = app else {
        return Ok(());
    };
    require_host_adapter(app, session, request)?;
    match undeclared(&app.capabilities, request) {
        None => Ok(()),
        Some(what) => Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::APP_DOES_NOT_OFFER,
            app = app.app.agent_label,
            what = what
        ))),
    }
}

/// What `request` needs that `caps` does not declare, if anything: a send,
/// an interrupt, a question-card answer (`answers`), a queued message
/// (`queued:` interactions) or an ordinary prompt answer.
fn undeclared(caps: &muster_agent::profile::Capabilities, request: &Req) -> Option<&'static str> {
    use muster_agent::route::{Availability, CapabilitySet};
    match CapabilitySet::declared(caps).availability(capability_of(request)?) {
        Availability::Available => None,
        Availability::Unsupported(what) => Some(what),
    }
}

/// The capability a request needs of its session; `None` for a request
/// that needs none an app could withhold.
fn capability_of(request: &Req) -> Option<muster_agent::route::Capability> {
    use muster_agent::route::Capability;
    Some(match request {
        Req::AgentChatOptions(_) | Req::AgentChatSetOptions(_) => Capability::ModelOptions,
        Req::AgentOrganize(_) => Capability::Organize,
        Req::AgentSend(_) => Capability::Send,
        Req::AgentInterrupt(_) => Capability::Interrupt,
        Req::AgentEndProcess(_) => Capability::EndProcess,
        Req::AgentRespond(r) if !r.answers.is_empty() => Capability::Questions,
        Req::AgentRespond(r) if r.interaction.starts_with("queued:") => Capability::Queue,
        Req::AgentRespond(_) => Capability::Respond,
        _ => return None,
    })
}

/// Model and effort choices exist only where the app's profile declares
/// them.
async fn session_options(
    daemon: &Daemon,
    session: &str,
    set: Option<(&str, &str)>,
) -> Result<v1::AgentChatOptions, Error> {
    let agent = agent_of(daemon)?.clone();
    // A session driven through its app's own interface is asked there:
    // no window is opened or read, so neither Accessibility nor an
    // unlocked console is needed for it.
    let plugin = agent
        .route(session)
        .is_some_and(|route| route.route() == muster_agent::route::Route::Plugin);
    if !plugin {
        desktop_ready(daemon)?;
    }
    let chat = muster_agent::desktop_chat::app_of(session);
    let app = if let Some(chat) = chat {
        chat.profile()
    } else {
        let target = agent
            .session(session)
            .ok_or_else(|| Error::NotFound(session.into()))?;
        if target.read_only || target.mode == "cloud" {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::SESSION_CANNOT_CHANGE_MODEL_EFFORT
            )));
        }
        muster_agent::profile::app(&target.provider).ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::PROVIDER_OFFERS_NO_MODEL_EFFORT_CHOICES
            ))
        })?
    };
    if !app.capabilities.model_options {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::PROVIDER_OFFERS_NO_MODEL_EFFORT_CHOICES
        )));
    }
    host_offers(app, session, muster_agent::route::Capability::ModelOptions)?;
    let _guard =
        crate::agent_bridge::hold_session(daemon, &agent, session, "model and effort").await?;
    if let Some(chat) = chat {
        return crate::agent_bridge::chat_options(
            daemon.platform().as_ref(),
            agent,
            chat,
            session,
            set,
        )
        .await;
    }
    if plugin {
        if !agent.has_controller(session) {
            return Err(Error::Unavailable(
                no_local_interface(&agent, session).into(),
            ));
        }
    } else {
        crate::agent_bridge::ensure_native(daemon, agent.clone(), session, false).await?;
    }
    Ok(agent.model_options(session, set).await?)
}

/// Desktop chat navigation needs Accessibility and an unlocked console.
fn desktop_ready(daemon: &Daemon) -> Result<(), Error> {
    if daemon.platform().accessibility() == Some(false) {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::ACCESSIBILITY_NOT_GRANTED,
            daemon = daemon.name()
        )));
    }
    if daemon.platform().locked() {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::LOCKED_DESKTOP_CHATS,
            daemon = daemon.name()
        )));
    }
    Ok(())
}

fn chat_app(provider: &str) -> Result<muster_agent::desktop_chat::ChatApp, Error> {
    muster_agent::desktop_chat::ChatApp::from_provider(provider).ok_or_else(|| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::PROVIDER_MUST_HAVE_CHAT_MODE,
            providers = muster_agent::desktop_chat::ChatApp::ALL
                .map(|app| app.provider().as_str())
                .join(", ")
        ))
    })
}

/// For local diagnostics: a desktop app with a Chat mode, by any name a
/// person types for it (`Claude`, `ChatGPT`, `codex`).
fn chat_app_named(name: &str) -> Option<muster_agent::desktop_chat::ChatApp> {
    muster_core::apps::chat_app(name)
        .and_then(|app| muster_agent::desktop_chat::ChatApp::from_provider(app.provider))
}

pub(crate) fn native_provider(daemon: &Daemon, request: &Req) -> Result<String, Error> {
    if let Req::AgentNativeCreate(r) = request {
        return native_creation(daemon, r);
    }
    let direct = match request {
        Req::AgentChats(r) => Some(r.provider.as_str()),
        Req::AgentChatOpen(r) => Some(r.provider.as_str()),
        _ => None,
    };
    if let Some(provider) = direct {
        return Ok(chat_app(provider)?.provider().as_str().into());
    }
    let session = native_session(daemon, request)?;
    if let Some(app) = muster_agent::desktop_chat::app_of(&session) {
        return Ok(app.provider().as_str().into());
    }
    let provider = agent_of(daemon)?
        .session(&session)
        .ok_or_else(|| Error::NotFound(session.into()))?
        .provider;
    if muster_core::apps::app(&provider).is_none() {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::UNSUPPORTED_NATIVE_PROVIDER
        )));
    }
    Ok(provider)
}

/// Whether the request acts on a session its app's plugin drives rather
/// than its windows (DeepSeek Harness); the app's driver says so.
fn plugin_session(daemon: &Daemon, request: &Req) -> bool {
    let Ok(session) = native_session(daemon, request) else {
        return false;
    };
    agent_of(daemon)
        .ok()
        .and_then(|agent| agent.route(&session))
        .is_some_and(|route| route.route() == muster_agent::route::Route::Plugin)
}

pub(crate) fn native_session(daemon: &Daemon, request: &Req) -> Result<String, Error> {
    let agent = agent_of(daemon)?;
    match request {
        Req::AgentChats(r) => Ok(muster_agent::desktop_chat::new_session_id(chat_app(
            &r.provider,
        )?)),
        Req::AgentChatOpen(r) => {
            let app = chat_app(&r.provider)?;
            if r.chat.is_empty() {
                Ok(muster_agent::desktop_chat::new_session_id(app))
            } else if muster_agent::desktop_chat::app_of(&r.chat) == Some(app) {
                Ok(r.chat.clone())
            } else {
                Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::CONVERSATION_DOES_NOT_BELONG_PROVIDER
                )))
            }
        }
        Req::AgentChatOptions(r) => Ok(r.session.clone()),
        Req::AgentChatSetOptions(r) => Ok(r.session.clone()),
        Req::AgentOrganize(r) => Ok(r.session.clone()),
        Req::AgentSend(r) => Ok(r.session.clone()),
        Req::AgentInspect(r) => Ok(r.session.clone()),
        Req::AgentComplete(r) => Ok(r.session.clone()),
        Req::AgentInterrupt(r) => Ok(r.session.clone()),
        Req::AgentEndProcess(r) => Ok(r.session.clone()),
        Req::AgentRespond(r) if !r.session.is_empty() => {
            if !agent
                .pending(&r.session)
                .iter()
                .any(|i| i.id == r.interaction)
            {
                return Err(Error::NotFound(muster_agent::display!(
                    daemon_errors::INTERACTION_NO_LONGER_PENDING_SESSION
                )));
            }
            Ok(r.session.clone())
        }
        Req::AgentRespond(r) => agent
            .list(None, 0)
            .iter()
            .find(|session| {
                agent
                    .pending(&session.id)
                    .iter()
                    .any(|i| i.id == r.interaction)
            })
            .map(|s| s.id.clone())
            .ok_or_else(|| {
                Error::NotFound(muster_agent::display!(
                    daemon_errors::INTERACTION_NO_LONGER_PENDING
                ))
            }),
        _ => Err(Error::Invalid(muster_agent::display!(
            daemon_errors::ONLY_NATIVE_AGENT_OPERATIONS_SUPPORT_LOCKED
        ))),
    }
}

/// Checks a Locked Use operation targets a native desktop app this device
/// allows, and returns the agent provider of its session.
pub(crate) fn require_native_operation(daemon: &Daemon, request: &Req) -> Result<String, Error> {
    if let Req::AgentNativeCreate(r) = request {
        return native_creation(daemon, r);
    }
    if matches!(request, Req::AgentRespond(r) if r.session.is_empty()) {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::LOCKED_USE_APPROVALS_REQUIRE_EXPLICIT_SESSION
        )));
    }
    let session = native_session(daemon, request)?;
    crate::multica::ownership::ordinary(daemon, &session)?;
    let provider = native_provider(daemon, request)?;
    let info = agent_of(daemon)?.session(&session);
    let bundle = muster_core::apps::app(&provider)
        .ok_or_else(|| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::PROVIDER_HAS_NO_SUPPORTED_NATIVE_APP
            ))
        })?
        .bundle_id;
    if !daemon.policy().read().unwrap().allows_app(bundle) {
        return Err(Error::Unauthorized(muster_agent::display!(
            daemon_errors::NATIVE_APP_NOT_DEVICE_ALLOWLIST
        )));
    }
    if info.as_ref().is_some_and(|info| {
        info.read_only || !matches!(info.controller.as_str(), "native_app" | "plugin" | "none")
    }) {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::LOCKED_USE_ONLY_CONTROLS_NATIVE_DESKTOP
        )));
    }
    // Before any unlock: a session no desktop app shows has no input channel.
    agent_of(daemon)?.require_desktop_input(&session)?;
    let app = info
        .as_ref()
        .and_then(|row| muster_agent::profile::app(&row.provider));
    require_capability(app, &session, request)?;
    Ok(provider)
}

/// Checks a desktop session creation can run here before any unlock: a
/// well-formed request, an existing directory and an allowlisted app.
/// Returns its provider. No session exists yet, so nothing else is checked.
fn native_creation(daemon: &Daemon, r: &v1::AgentNativeCreateRequest) -> Result<String, Error> {
    crate::native_create::validate(r)?;
    if r.op_id.len() > 128 {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::OPERATION_ID_TOO_LONG
        )));
    }
    let bundle = muster_core::apps::app(&r.provider)
        .ok_or_else(|| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::PROVIDER_HAS_NO_SUPPORTED_NATIVE_APP
            ))
        })?
        .bundle_id;
    if !daemon.policy().read().unwrap().allows_app(bundle) {
        return Err(Error::Unauthorized(muster_agent::display!(
            daemon_errors::NATIVE_APP_NOT_DEVICE_ALLOWLIST
        )));
    }
    if !std::fs::metadata(&r.directory).is_ok_and(|m| m.is_dir()) {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::NATIVE_DIRECTORY_MUST_EXISTING_DIRECTORY
        )));
    }
    Ok(r.provider.clone())
}

/// The bound request runs once after authorization; OS work stays in its work queue.
async fn create_native_terminal(
    daemon: &Arc<Daemon>,
    r: v1::TerminalCreateRequest,
) -> Result<Resp, Error> {
    use muster_proto::Message as _;
    if crate::native_terminals::source(daemon, &r.source)?.source() == "ghostty"
        && daemon.platform().locked()
    {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::GHOSTTY_CREATION_REQUIRES_AUTHORIZED_UNLOCK_BEFO
        )));
    }
    let terminal = crate::native_terminals::source(daemon, &r.source)?;
    let profile = (!r.profile.is_empty()).then_some(r.profile.as_str());
    let tab = matches!(r.source.as_str(), "iterm2/tab" | "ghostty/tab");
    if (terminal.source() == "tmux" || tab)
        && (profile.is_some()
            || r.background
            || !r.managed_session.is_empty()
            || r.op_id.is_empty())
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::INVALID_SHELL_CREATION
        )));
    }
    #[cfg(windows)]
    if terminal.source() == "windows-terminal"
        && (!terminal.available()
            || profile.is_some()
            || r.background
            || !r.managed_session.is_empty())
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::WINDOWS_TERMINAL_LAUNCH
        )));
    }
    #[cfg(windows)]
    let distro = if r.source.starts_with("wsl/") {
        Some(crate::windows_terminal::resolve_wsl(&r)?)
    } else {
        None
    };
    let command: Option<String> = if r.managed_session.is_empty() {
        None
    } else {
        #[cfg(unix)]
        {
            let muster_terminal::Terminal::Tmux(service) = daemon.tmux.as_ref() else {
                unreachable!()
            };
            Some(service.native_command(&r.managed_session).await?)
        }
        #[cfg(not(unix))]
        {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::TMUX_REQUIRES_UNIX
            )));
        }
    };
    // New clients supply operation IDs. Preserve legacy creation, but
    // managed launches always require a ledger to prevent replay.
    if r.op_id.is_empty() && (!r.source.is_empty() || command.is_some()) {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::NATIVE_TERMINAL_CREATION_REQUIRES_OPERATION_ID
        )));
    }
    let create = async {
        if tab {
            if !terminal.available() {
                return Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::TERMINAL_WINDOW_REQUIRED
                )));
            }
        } else {
            crate::native_terminals::prepare(terminal).await?;
        }
        muster_agent::control_guard::check()?;
        let iterm = match terminal.as_ref() {
            muster_terminal::Terminal::Iterm2(service) => Some(service.connection().await?),
            _ => None,
        };
        let window_id = match &iterm {
            Some(connection) if tab => Some(connection.current_window_id().await?),
            _ => None,
        };
        muster_agent::control_guard::check()?;
        muster_agent::control_guard::delivery_attempt();
        let session = match (iterm, command.as_deref()) {
            (None, None)
                if tab && let muster_terminal::Terminal::Ghostty(service) = terminal.as_ref() =>
            {
                service.create_tab().await
            }
            (Some(connection), command) => {
                connection
                    .create_in_window(profile, r.background, command, window_id)
                    .await
            }
            (None, Some(command)) => {
                terminal
                    .create_command(profile, r.background, command)
                    .await
            }
            #[cfg(windows)]
            (None, None)
                if let (muster_terminal::Terminal::Pty(pty), Some(name)) =
                    (terminal.as_ref(), &distro) =>
            {
                pty.create_wsl(name).await
            }
            (None, None) => terminal.create(profile, r.background).await,
        }
        .map_err(|error| {
            Error::UnknownOutcome(muster_agent::display!(
                daemon_errors::NATIVE_CREATION_MAYBE_REACHED,
                error = error
            ))
        })?;
        if session.id.is_empty() {
            return Err(Error::UnknownOutcome(muster_agent::display!(
                daemon_errors::NATIVE_APPLICATION_RETURNED_NO_SESSION_ID
            )));
        }
        Ok::<_, Error>(crate::native_terminals::qualify(session, terminal.source()))
    };
    Ok(if r.op_id.is_empty() {
        Resp::TerminalSession(create.await?)
    } else {
        let body = r.encode_to_vec();
        let result = ledgered(
            daemon,
            &r.op_id,
            "terminal.create",
            terminal.source(),
            false,
            &body,
            async { Ok(create.await?.id) },
        )
        .await?;
        match result {
            Resp::OpResult(result) if matches!(result.status, 0 | 1) => {
                Resp::TerminalSession(v1::TerminalSession {
                    id: result.result_id,
                    source: terminal.source().into(),
                    ..Default::default()
                })
            }
            other => other,
        }
    })
}

/// Only an exact Ghostty creation may use the terminal-scoped one-shot unlock.
pub(crate) fn validate_locked_terminal_creation(
    daemon: &Daemon,
    request: &v1::TerminalCreateRequest,
) -> Result<(), Error> {
    if request.op_id.is_empty()
        || request.op_id.len() > 128
        || crate::native_terminals::source(daemon, &request.source)?.source() != "ghostty"
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::LOCKED_TERMINAL_CREATION_REQUIRES_GHOSTTY_OPERAT
        )));
    }
    Ok(())
}

pub(crate) fn locked_operation_permission(
    daemon: &Daemon,
    request: &Req,
) -> Result<Permission, Error> {
    if let Req::TerminalCreate(r) = request {
        validate_locked_terminal_creation(daemon, r)?;
        Ok(Permission::Terminal { control: true })
    } else {
        Ok(Permission::Agent {
            provider: Some(require_native_operation(daemon, request)?),
            control: true,
        })
    }
}

#[cfg(test)]
mod chat_receipt_tests {
    use super::*;
    use muster_agent::control_guard;
    use muster_proto::Message;

    #[tokio::test]
    async fn late_chat_receipt_binds_original_operation_without_repeating_the_press() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::DaemonConfig::new(dir.path());
        config.listen = false;
        config.cloud = false;
        config.agent = None;
        config.terminal = None;
        config.bind = "127.0.0.1:0".parse().unwrap();
        let daemon = Daemon::start_with(
            config,
            Arc::new(crate::DefaultPlatform),
            Some(Arc::new(muster_core::SoftSigner::generate())),
        )
        .await
        .unwrap();
        let mut req = v1::AgentSendRequest {
            session: "claude-chat-new".into(),
            op_id: "chat-receipt".into(),
            text: "synthetic prompt".into(),
            ..Default::default()
        };
        let body = req.encode_to_vec();
        let delivery = control_guard::Delivery::default();
        let mut presses = 0;
        let submit = || async {
            control_guard::delivery_enter(true);
            control_guard::delivery_attempt();
            Err(Error::UnknownOutcome("delayed".into()))
        };
        for _ in 0..2 {
            let result = delivery
                .scope(ledgered(
                    &daemon,
                    &req.op_id,
                    "agent.send",
                    &req.session,
                    true,
                    &body,
                    async {
                        presses += 1;
                        submit().await
                    },
                ))
                .await
                .unwrap();
            assert!(matches!(result, Resp::OpResult(r) if r.status == Status::Unknown as i32));
        }
        let confirm = delivery.chat_confirmation().unwrap();
        assert!(confirm("codex-chat-another").is_err());
        assert!(confirm(&req.session).is_err());
        assert!(matches!(send_status(&daemon, &req).unwrap(),
            Resp::OpResult(r) if r.status == Status::Unknown as i32));
        let id = "claude-chat-00000000-0000-4000-8000-000000000123";
        confirm(id).unwrap();
        confirm(id).unwrap();
        assert!(matches!(send_status(&daemon, &req).unwrap(),
            Resp::OpResult(r) if r.status == Status::Applied as i32 && r.result_id == id));
        let result = ledgered(
            &daemon,
            &req.op_id,
            "agent.send",
            &req.session,
            true,
            &body,
            async {
                presses += 1;
                submit().await
            },
        )
        .await
        .unwrap();
        assert!(
            matches!(result, Resp::OpResult(r) if r.status == Status::Duplicate as i32 && r.result_id == id)
        );
        assert_eq!(presses, 1);
        req.text.push('!');
        assert!(send_status(&daemon, &req).is_err());
        daemon.shutdown().await;
    }
}

#[cfg(test)]
mod setup_permission_tests {
    use super::*;
    #[tokio::test]
    async fn secondary_ghostty_ids_still_require_the_console_lease() {
        struct Fixture;
        impl muster_terminal::ghostty::GhosttyOs for Fixture {
            fn running(&self) -> bool {
                false
            }
            fn terminals(
                &self,
            ) -> Result<Vec<muster_terminal::ghostty::Listed>, muster_terminal::Error> {
                unreachable!()
            }
            fn perform(&self, _: &str, _: &str) -> Result<(), muster_terminal::Error> {
                unreachable!()
            }
            fn open(
                &self,
                _: &str,
            ) -> Result<Box<dyn muster_terminal::ghostty::Surface>, muster_terminal::Error>
            {
                unreachable!()
            }
            fn create(&self) -> Result<String, muster_terminal::Error> {
                unreachable!()
            }
            fn close(&self, _: &str) -> Result<(), muster_terminal::Error> {
                unreachable!()
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::DaemonConfig::new(dir.path());
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        config.terminal = Some(muster_terminal::TerminalKind::Iterm2(
            muster_terminal::TerminalConfig::default(),
        ));
        config.additional_terminals = vec![muster_terminal::TerminalKind::Ghostty(
            muster_terminal::GhosttyPlatform(Arc::new(Fixture)),
        )];
        let daemon = Daemon::start_with(config, Arc::new(crate::DefaultPlatform), None)
            .await
            .unwrap();
        let request = Req::TerminalAttach(v1::TerminalAttachRequest {
            session: "ghostty:opaque:one".into(),
            since_rev: 0,
        });
        assert_eq!(
            ghostty_session(&daemon, &request),
            Some("ghostty:opaque:one")
        );
        for id in ["iterm2:opaque:one", "legacy:iterm-id", "tmux-owned"] {
            let request = Req::TerminalAttach(v1::TerminalAttachRequest {
                session: id.into(),
                since_rev: 0,
            });
            assert_eq!(ghostty_session(&daemon, &request), None);
        }
        let (host, raw) = terminal_for(&daemon, "legacy:iterm-id").unwrap();
        assert_eq!(host.source(), "iterm2");
        assert_eq!(raw, "legacy:iterm-id");
        assert_eq!(
            terminal_for(&daemon, "ghostty:opaque:one").unwrap().1,
            "opaque:one"
        );
        assert!(terminal_for(&daemon, "ghostty:").is_err());
        daemon.shutdown().await;
    }

    #[tokio::test]
    async fn uncataloged_session_routes_and_native_error_precedence() {
        struct MissingAccessibility;
        impl crate::Platform for MissingAccessibility {
            fn accessibility(&self) -> Option<bool> {
                Some(false)
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::DaemonConfig::new(dir.path());
        config.listen = false;
        config.cloud = false;
        config.agent = Some(muster_agent::AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            ..Default::default()
        });
        let daemon = Daemon::start_with(
            config,
            Arc::new(MissingAccessibility),
            Some(Arc::new(muster_core::SoftSigner::generate())),
        )
        .await
        .unwrap();

        for (id, independent) in [
            ("orca:00ff:0a0b", true),
            ("codex-cli:00ff:0a0b", true),
            ("cloud:claude:missing", true),
            ("cloud:claude:bad/id", false),
            ("missing-desktop-session", false),
        ] {
            let request = Req::AgentInspect(v1::AgentInspectRequest {
                session: id.into(),
                ..Default::default()
            });
            assert!(daemon.agent().unwrap().route(id).is_none());
            assert_eq!(independent_session(&daemon, &request), independent, "{id}");
        }

        let request = Req::AgentRespond(v1::AgentRespondRequest {
            session: "missing-desktop-session".into(),
            interaction: "missing-interaction".into(),
            ..Default::default()
        });
        assert!(matches!(
            native_session(&daemon, &request),
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            locked_operation(&daemon, request).await,
            Err(Error::Unavailable(detail)) if detail.contains("Accessibility is not granted")
        ));
        daemon.shutdown().await;
    }

    #[test]
    fn llm_use_needs_provider_control_but_settings_never_leave_the_host() {
        use v1::llm_request::Action;
        let request = |action: Action| v1::LlmRequest {
            provider: "codex".into(),
            action: action as i32,
            ..Default::default()
        };
        for action in [
            Action::Services,
            Action::TranslateDraft,
            Action::TranslateToChinese,
            Action::TranslateToEnglish,
            Action::TranslateDraftToChinese,
            Action::Speak,
            Action::Transcribe,
        ] {
            let req = Req::Llm(request(action));
            let access = access_for(&req);
            assert!(!access.writes_console(&req));
            assert!(
                matches!(access, Access::Need(Permission::Agent {provider:Some(p),control:true}) if p=="codex")
            );
        }
        for r in [
            request(Action::Get),
            request(Action::Clear),
            request(Action::Save),
            request(Action::SaveRoutes),
            request(Action::SaveCliRoutes),
            request(Action::ProviderLogin),
            request(Action::DiscoverModels),
            request(Action::TestRoute),
            request(Action::ClearDiagnostics),
            request(Action::Translate),
            v1::LlmRequest {
                action: 999,
                ..request(Action::Speak)
            },
            v1::LlmRequest {
                provider: String::new(),
                ..request(Action::Speak)
            },
            v1::LlmRequest {
                config: Some(Default::default()),
                ..request(Action::Speak)
            },
            v1::LlmRequest {
                keys: [("client".into(), "ignored".into())].into(),
                ..request(Action::Speak)
            },
        ] {
            assert!(matches!(access_for(&Req::Llm(r)), Access::LocalOnly));
        }
    }

    #[test]
    fn windows_vnet_retry_is_local_only() {
        assert!(matches!(
            access_for(&Req::NetworkRetryVnet(v1::NetworkRetryVnetRequest {})),
            Access::LocalOnly
        ));
    }

    #[test]
    fn automation_prompt_is_local_only() {
        assert!(matches!(
            access_for(&Req::DeviceRequestAutomation(
                v1::DeviceRequestAutomationRequest {}
            )),
            Access::LocalOnly
        ));
    }

    /// ADR 0010: voice input's settings and the owner's speech-to-text key
    /// serve only the local owner; no member reads, sets or spends them.
    #[test]
    fn voice_input_is_local_only() {
        assert!(matches!(
            access_for(&Req::Llm(Default::default())),
            Access::LocalOnly
        ));
        assert!(matches!(
            access_for(&Req::VoiceInput(v1::VoiceInputRequest::default())),
            Access::LocalOnly
        ));
        assert!(matches!(
            access_for(&Req::Transcribe(v1::TranscribeRequest::default())),
            Access::LocalOnly
        ));
    }

    /// A permission prompt appears on this Mac's own screen, so no member may
    /// raise one; Screen Recording and Input Monitoring are no different
    /// from Accessibility here.
    #[test]
    fn screen_recording_prompt_is_local_only() {
        assert!(matches!(
            access_for(&Req::DeviceRequestScreenRecording(
                v1::DeviceRequestScreenRecordingRequest {}
            )),
            Access::LocalOnly
        ));
        assert!(matches!(
            access_for(&Req::DeviceRequestInputMonitoring(
                v1::DeviceRequestInputMonitoringRequest {}
            )),
            Access::LocalOnly
        ));
    }

    /// Every admin request needs a presence proof, readdressing included;
    /// ordinary member requests do not.
    #[test]
    fn presence_follows_high_risk_permissions() {
        assert!(needs_presence(&Req::NetworkReaddress(
            v1::NetworkReaddressRequest::default()
        )));
        // ADR 0004: administering the network is the one that still asks.
        // A `locked.control` request does not.
        assert!(!needs_presence(&Req::DeviceSetCover(
            v1::DeviceSetCoverRequest::default()
        )));
        assert!(!needs_presence(&Req::DeviceInfo(v1::DeviceInfoRequest {})));
        assert!(!needs_presence(&Req::AgentList(
            v1::AgentListRequest::default()
        )));
    }

    /// A cloud session takes a prompt only where its profile says so, and
    /// never an approval, an interrupt or an inspection: those stay with
    /// the provider's web app. Only cloud ids route to the cloud path.
    #[test]
    fn cloud_sessions_take_prompts_only_where_the_profile_says() {
        let claude = muster_agent::profile::cloud("claude").unwrap();
        let codex = muster_agent::profile::cloud("codex").unwrap();
        let send = Req::AgentSend(v1::AgentSendRequest::default());
        let interrupt = Req::AgentInterrupt(v1::AgentInterruptRequest::default());
        let respond = Req::AgentRespond(v1::AgentRespondRequest::default());
        let inspect = Req::AgentInspect(v1::AgentInspectRequest::default());
        assert_eq!(cloud_undeclared(claude, &send), None);
        assert_eq!(cloud_undeclared(codex, &send), Some("sending prompts"));
        for cloud in [claude, codex] {
            assert_eq!(
                cloud_undeclared(cloud, &interrupt),
                Some("interrupting a turn")
            );
            assert_eq!(cloud_undeclared(cloud, &respond), Some("answering prompts"));
            assert_eq!(cloud_undeclared(cloud, &inspect), Some("inspection"));
        }
        assert!(muster_agent::cloud::is_cloud("cloud:claude:session_1"));
        assert!(!muster_agent::cloud::is_cloud(
            "01a0e659-2de9-7f63-b80b-3b53fc7754e0"
        ));
    }

    /// The roster's agent provider scopes name exactly the providers the
    /// agent service reports on sessions.
    #[test]
    fn agent_provider_scopes_match_the_agent_service() {
        assert_eq!(
            Provider::all()
                .map(|p| p.as_str())
                .chain(muster_core::apps::NATIVE_CLIS.iter().map(|c| c.provider))
                .collect::<Vec<_>>(),
            muster_core::apps::agent_providers()
        );
    }

    /// An operation is refused by name when the app's profile does not
    /// declare it: a profile without a queue or question cards is refused
    /// both, while the Codex profile declares both. Inspection is never
    /// gated.
    /// The answer the handler gave before it read the capability set, for
    /// every app and every request an app can withhold: the admission
    /// checks beside Locked Use still refuse exactly what they refused.
    #[test]
    fn undeclared_answers_what_the_profile_match_answered() {
        fn before(
            caps: &muster_agent::profile::Capabilities,
            request: &Req,
        ) -> Option<&'static str> {
            let (offered, what) = match request {
                Req::AgentChatOptions(_) | Req::AgentChatSetOptions(_) => {
                    (caps.model_options, "model or effort choices")
                }
                Req::AgentOrganize(_) => (caps.organization, "native organization"),
                Req::AgentSend(_) => (caps.send, "sending prompts"),
                Req::AgentInterrupt(_) => (caps.interrupt, "interrupting a turn"),
                Req::AgentRespond(r) if !r.answers.is_empty() => (caps.questions, "question cards"),
                Req::AgentRespond(r) if r.interaction.starts_with("queued:") => {
                    (caps.queue, "queued messages")
                }
                Req::AgentRespond(_) => (caps.respond, "answering prompts"),
                Req::AgentEndProcess(_) => (caps.end_process, "ending its process"),
                _ => (true, ""),
            };
            (!offered).then_some(what)
        }
        let respond = |interaction: &str, answers: usize| {
            Req::AgentRespond(v1::AgentRespondRequest {
                interaction: interaction.into(),
                session: "s".into(),
                answers: vec![v1::QuestionAnswer::default(); answers],
                ..Default::default()
            })
        };
        let requests = [
            Req::AgentChatOptions(Default::default()),
            Req::AgentChatSetOptions(Default::default()),
            Req::AgentOrganize(Default::default()),
            Req::AgentSend(Default::default()),
            Req::AgentInterrupt(Default::default()),
            respond("question:1", 2),
            respond("queued:1", 2),
            respond("queued:1", 0),
            respond("approval:1", 0),
            Req::AgentInspect(Default::default()),
            Req::AgentEndProcess(Default::default()),
        ];
        let none = muster_agent::profile::Capabilities {
            send: false,
            respond: false,
            interrupt: false,
            questions: false,
            queue: false,
            files: false,
            chat: false,
            model_options: false,
            organization: false,
            end_process: false,
        };
        let declared = muster_agent::profile::APPS
            .iter()
            .map(|app| &app.capabilities)
            .chain([&none]);
        for caps in declared {
            for request in &requests {
                assert_eq!(undeclared(caps, request), before(caps, request));
            }
        }
    }

    /// An app is on the plugin route exactly when its profile records a
    /// local interface the app serves: Muster's plugin inside it, or a
    /// runtime of its own.
    #[test]
    fn the_plugin_route_is_the_profile_with_a_local_interface() {
        use muster_agent::route::Route;
        for app in muster_agent::profile::APPS.iter() {
            assert_eq!(
                Route::of_app(app.provider()) == Route::Plugin,
                app.plugin.is_some() || app.runtime.is_some(),
                "{}",
                app.provider()
            );
        }
        assert_ne!(Route::of_app("unknown"), Route::Plugin);
    }

    /// The local control switch also applies to the Orca profile.
    #[test]
    fn orca_defaults_on_and_declares_its_operations() {
        use muster_agent::profile::ORCA_IDE_APP;
        let mut policy = muster_core::LocalPolicy::default();
        assert!(policy.allows_app(ORCA_IDE_APP.app.bundle_id));
        policy.ax_allowlist.clear();
        assert!(!policy.allows_app(ORCA_IDE_APP.app.bundle_id));
        let caps = &ORCA_IDE_APP.capabilities;
        let respond = |interaction: &str, answers: usize| {
            Req::AgentRespond(v1::AgentRespondRequest {
                interaction: interaction.into(),
                session: "s".into(),
                answers: vec![v1::QuestionAnswer::default(); answers],
                ..Default::default()
            })
        };
        for request in [
            Req::AgentSend(v1::AgentSendRequest::default()),
            Req::AgentInterrupt(v1::AgentInterruptRequest::default()),
            Req::AgentChatOptions(v1::AgentChatOptionsRequest::default()),
            respond("approval:1", 0),
            respond("question:1", 2),
            respond("queued:1", 0),
        ] {
            assert_eq!(undeclared(caps, &request), None, "{request:?}");
        }
    }

    #[test]
    fn undeclared_capabilities_are_named() {
        use muster_agent::profile::{CODEX_APP, DEEPSEEK_APP};
        let respond = |interaction: &str, answers: usize| {
            Req::AgentRespond(v1::AgentRespondRequest {
                interaction: interaction.into(),
                session: "s".into(),
                answers: vec![v1::QuestionAnswer::default(); answers],
                ..Default::default()
            })
        };
        let send = Req::AgentSend(v1::AgentSendRequest::default());
        let interrupt = Req::AgentInterrupt(v1::AgentInterruptRequest::default());
        let inspect = Req::AgentInspect(v1::AgentInspectRequest::default());
        // A profile that drives prompts, answers and interrupts but declares
        // neither queued messages nor question cards.
        let plain = &muster_agent::profile::Capabilities {
            send: true,
            respond: true,
            interrupt: true,
            questions: false,
            queue: false,
            files: false,
            chat: false,
            model_options: false,
            organization: false,
            end_process: false,
        };
        assert_eq!(
            undeclared(plain, &respond("queued:1", 0)),
            Some("queued messages")
        );
        assert_eq!(
            undeclared(plain, &respond("question:1", 2)),
            Some("question cards")
        );
        assert_eq!(undeclared(plain, &respond("approval:1", 0)), None);
        assert_eq!(undeclared(plain, &send), None);
        assert_eq!(undeclared(plain, &interrupt), None);
        assert_eq!(undeclared(plain, &inspect), None);
        let codex = &CODEX_APP.capabilities;
        for request in [
            respond("queued:1", 0),
            respond("question:1", 2),
            send,
            interrupt,
        ] {
            assert_eq!(undeclared(codex, &request), None);
        }
        let none = muster_agent::profile::Capabilities {
            send: false,
            respond: false,
            interrupt: false,
            questions: false,
            queue: false,
            files: false,
            chat: false,
            model_options: false,
            organization: false,
            end_process: false,
        };
        assert_eq!(
            undeclared(&none, &Req::AgentSend(v1::AgentSendRequest::default())),
            Some("sending prompts")
        );
        assert_eq!(
            undeclared(
                &none,
                &Req::AgentInterrupt(v1::AgentInterruptRequest::default())
            ),
            Some("interrupting a turn")
        );
        assert_eq!(
            undeclared(&none, &respond("approval:1", 0)),
            Some("answering prompts")
        );
        // DeepSeek Harness is driven through its plugin: prompts,
        // interrupts, approvals and question cards; never queued messages
        // or model choices, which stay with the app.
        let deepseek = &DEEPSEEK_APP.capabilities;
        for request in [
            Req::AgentSend(v1::AgentSendRequest::default()),
            Req::AgentInterrupt(v1::AgentInterruptRequest::default()),
            respond("dsh-approval:a1", 0),
            respond("dsh-question:q1", 1),
            Req::AgentInspect(v1::AgentInspectRequest::default()),
        ] {
            assert_eq!(undeclared(deepseek, &request), None);
        }
        assert_eq!(
            undeclared(deepseek, &respond("queued:1", 0)),
            Some("queued messages")
        );
        assert_eq!(
            undeclared(deepseek, &Req::AgentChatOptions(Default::default())),
            Some("model or effort choices")
        );
    }
    #[test]
    fn agent_terminals_require_control_and_only_owned_ids_route_to_tmux() {
        for request in [
            Req::TerminalRun(v1::TerminalRunRequest::default()),
            Req::AgentTerminal(v1::AgentTerminalRequest::default()),
        ] {
            assert!(matches!(
                access_for(&request),
                Access::Need(Permission::Terminal { control: true })
            ));
            assert!(tmux_request(&request));
            assert!(tmux_agent(&request).is_some());
        }
        let read = Req::TerminalRuns(v1::TerminalRunsRequest::default());
        assert!(matches!(
            access_for(&read),
            Access::Need(Permission::Terminal { control: false })
        ));
        assert!(tmux_request(&read));
        assert!(tmux_agent(&read).is_some());
        let request = Req::AgentTerminal(v1::AgentTerminalRequest::default());
        assert!(matches!(
            access_for(&request),
            Access::Need(Permission::Terminal { control: true })
        ));
        assert!(tmux_request(&request));
        for (session, owned) in [
            ("tmux-123-1", true),
            ("pty-1", false),
            ("ghostty-window", false),
        ] {
            let request = Req::TerminalInput(v1::TerminalInputRequest {
                session: session.into(),
                ..Default::default()
            });
            assert_eq!(tmux_request(&request), owned);
            assert!(matches!(
                access_for(&request),
                Access::Need(Permission::Terminal { control: true })
            ));
        }
    }
}

#[cfg(test)]
mod native_create_access_tests {
    use super::*;
    #[test]
    fn directory_list_requires_control_without_writing_the_console() {
        let request = Req::DirectoryList(v1::DirectoryListRequest {
            places: true,
            ..Default::default()
        });
        let access = access_for(&request);
        assert!(matches!(
            access,
            Access::Need(Permission::Agent {
                provider: None,
                control: true
            })
        ));
        assert!(!access.writes_console(&request));
        assert!(muster_proto::locked_use::operation(&request).is_none());
    }

    #[test]
    fn desktop_creation_needs_control_of_its_provider() {
        let request = Req::AgentNativeCreate(v1::AgentNativeCreateRequest {
            provider: "claude".into(),
            ..Default::default()
        });
        let access = access_for(&request);
        assert!(matches!(
            access,
            Access::Need(Permission::Agent {
                provider: Some(ref provider),
                control: true,
            }) if provider == "claude"
        ));
        // It acts on the console, so it waits out a Locked Use window.
        assert!(access.writes_console(&request));
    }
}

#[cfg(test)]
mod host_adapter_tests {
    use super::*;
    use muster_agent::route::Capability;

    /// Only a Windows build refuses, before any queue, what its Codex
    /// adapter does not implement; it advertises the question service in
    /// place of the control service, and every other build advertises the
    /// control service and refuses nothing here (ADR 0005).
    #[test]
    fn only_a_windows_build_limits_desktop_sessions_to_prompts() {
        let app = muster_agent::profile::app("codex").unwrap();
        let thread = "10000000-0000-4000-8000-000000000001";
        for capability in Capability::ALL {
            assert_eq!(
                host_offers(app, thread, capability).is_ok(),
                !cfg!(windows)
                    || matches!(
                        capability,
                        Capability::Send | Capability::Files | Capability::Questions
                    ),
                "{capability:?}"
            );
            // A Chat-mode conversation goes through Chat mode's adapter.
            assert!(host_offers(app, "codex-chat-example", capability).is_ok());
        }
        let interrupt = Req::AgentInterrupt(v1::AgentInterruptRequest {
            session: thread.into(),
            ..Default::default()
        });
        assert_eq!(
            require_host_adapter(app, thread, &interrupt).is_ok(),
            !cfg!(windows)
        );
        assert_eq!(APP_CONTROL, !cfg!(windows));
        assert_eq!(
            HOST_SERVICES,
            if cfg!(windows) {
                &[muster_proto::APP_QUESTIONS][..]
            } else {
                &[muster_proto::APP_CONTROL][..]
            }
        );
    }

    /// The Windows refusal itself, run on every build platform: a Windows
    /// host that does not advertise the control service refuses everything
    /// but a prompt and files to a desktop agent session, naming the
    /// operation; a prompt, a Chat-mode conversation, a Windows host that
    /// advertises the service, and any other platform pass. A Windows host
    /// that advertises the question service also takes a Codex thread's
    /// answers, and says so when it refuses the rest (ADR 0005).
    #[test]
    fn a_windows_host_refuses_all_but_a_prompt_and_says_what() {
        let app = muster_agent::profile::app("codex").unwrap();
        let thread = "10000000-0000-4000-8000-000000000001";
        let respond = |interaction: &str, answers: Vec<v1::QuestionAnswer>| {
            Req::AgentRespond(v1::AgentRespondRequest {
                session: thread.into(),
                interaction: interaction.into(),
                option: "allow".into(),
                answers,
                ..Default::default()
            })
        };
        let refused = [
            (
                Req::AgentInterrupt(v1::AgentInterruptRequest {
                    session: thread.into(),
                    ..Default::default()
                }),
                Capability::Interrupt,
            ),
            (respond("approval-1", Vec::new()), Capability::Respond),
            (respond("queued:000:a", Vec::new()), Capability::Queue),
            (
                respond("question-1", vec![v1::QuestionAnswer::default()]),
                Capability::Questions,
            ),
            (
                Req::AgentInspect(v1::AgentInspectRequest {
                    session: thread.into(),
                    ..Default::default()
                }),
                Capability::Inspect,
            ),
            (
                Req::AgentComplete(v1::AgentCompleteRequest {
                    session: thread.into(),
                    ..Default::default()
                }),
                Capability::Inspect,
            ),
            (
                Req::AgentChatOptions(v1::AgentChatOptionsRequest {
                    session: thread.into(),
                    ..Default::default()
                }),
                Capability::ModelOptions,
            ),
            (
                Req::AgentChatSetOptions(v1::AgentChatSetOptionsRequest {
                    session: thread.into(),
                    model: "example-model".into(),
                    ..Default::default()
                }),
                Capability::ModelOptions,
            ),
            (
                Req::AgentOrganize(v1::AgentOrganizeRequest {
                    session: thread.into(),
                    ..Default::default()
                }),
                Capability::Organize,
            ),
            (
                Req::AgentEndProcess(v1::AgentEndProcessRequest {
                    session: thread.into(),
                    ..Default::default()
                }),
                Capability::EndProcess,
            ),
        ];
        let message = |capability: Capability| {
            format!(
                "Codex desktop sessions on this Windows PC take prompts only; Muster does not offer {} here",
                capability.what()
            )
        };
        for (request, capability) in &refused {
            match require_host_adapter_on(app, thread, request, "windows", &[]) {
                Err(Error::Unavailable(text)) => {
                    assert_eq!(text, message(*capability), "{capability:?}")
                }
                other => panic!("{capability:?}: {other:?}"),
            }
            // A Windows build that implements more opts in by advertising
            // the service; other platforms were never limited.
            for (platform, services) in [
                ("windows", &[muster_proto::APP_CONTROL][..]),
                ("macos", &[][..]),
                ("linux", &[][..]),
            ] {
                assert!(
                    require_host_adapter_on(app, thread, request, platform, services).is_ok(),
                    "{platform} {capability:?}"
                );
            }
            // Chat mode goes through its own adapter.
            assert!(
                require_host_adapter_on(app, "codex-chat-example", request, "windows", &[]).is_ok()
            );
        }
        // Model options are also checked where they are read.
        match host_offers_on(app, thread, Capability::ModelOptions, "windows", &[]) {
            Err(Error::Unavailable(text)) => assert_eq!(text, message(Capability::ModelOptions)),
            other => panic!("model options: {other:?}"),
        }
        // The prompt and the session's files pass.
        let send = Req::AgentSend(v1::AgentSendRequest {
            session: thread.into(),
            text: "Synthetic prompt".into(),
            ..Default::default()
        });
        assert!(require_host_adapter_on(app, thread, &send, "windows", &[]).is_ok());
        for capability in [Capability::Send, Capability::Files] {
            assert!(host_offers_on(app, thread, capability, "windows", &[]).is_ok());
        }
        // A host that answers question cards takes a Codex thread's
        // answers and still refuses the rest, saying what it does take.
        let questions = &[muster_proto::APP_QUESTIONS][..];
        let answers_too = |capability: Capability| {
            format!(
                "Codex desktop sessions on this Windows PC take prompts and answers to question cards only; Muster does not offer {} here",
                capability.what()
            )
        };
        for (request, capability) in &refused {
            let result = require_host_adapter_on(app, thread, request, "windows", questions);
            match (capability, result) {
                (Capability::Questions, Ok(())) => {}
                (_, Err(Error::Unavailable(text))) => {
                    assert_eq!(text, answers_too(*capability), "{capability:?}")
                }
                (_, other) => panic!("{capability:?}: {other:?}"),
            }
        }
        assert!(require_host_adapter_on(app, thread, &send, "windows", questions).is_ok());
        // Claude's desktop threads do not answer through this host.
        let claude = muster_agent::profile::app("claude").unwrap();
        match host_offers_on(claude, thread, Capability::Questions, "windows", questions) {
            Err(Error::Unavailable(text)) => assert!(text.contains("take prompts only"), "{text}"),
            other => panic!("claude questions: {other:?}"),
        }
    }
}

/// End process in the handler (ADR 0008): who may ask, which sessions skip
/// the console reservation, and what is refused before the ledger.
#[cfg(test)]
mod end_process_tests {
    use super::*;
    use muster_agent::route::Capability;

    const DESKTOP: &str = "11111111-1111-4111-8111-111111111111";
    const CLI: &str = "codex-cli:00ff:0a0b";

    fn end(session: &str, op_id: &str) -> v1::AgentEndProcessRequest {
        v1::AgentEndProcessRequest {
            op_id: op_id.into(),
            session: session.into(),
        }
    }

    async fn daemon(dir: &std::path::Path) -> Arc<Daemon> {
        let mut config = crate::DaemonConfig::new(dir.join("state"));
        config.listen = false;
        config.cloud = false;
        config.terminal = None;
        config.bind = "127.0.0.1:0".parse().unwrap();
        config.agent = Some(muster_agent::AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            ..Default::default()
        });
        Daemon::start_with(
            config,
            Arc::new(crate::DefaultPlatform),
            Some(Arc::new(muster_core::SoftSigner::generate())),
        )
        .await
        .unwrap()
    }

    /// Ending a session's process is control of that session, as an
    /// interrupt is; it drives no window, so it is no Locked Use operation
    /// and needs no presence proof. Only a profile that declares it offers
    /// it: Claude's does, Codex's does not.
    #[test]
    fn end_process_is_session_control_and_never_a_locked_use_operation() {
        let request = Req::AgentEndProcess(end(DESKTOP, "op"));
        let access = access_for(&request);
        assert!(matches!(access, Access::AgentSession { control: true }));
        assert!(access.writes_console(&request));
        assert!(!needs_presence(&request));
        assert!(muster_proto::locked_use::operation(&request).is_none());
        assert_eq!(capability_of(&request), Some(Capability::EndProcess));
        let declared = |provider| &muster_agent::profile::app(provider).unwrap().capabilities;
        assert_eq!(undeclared(declared("claude"), &request), None);
        assert_eq!(
            undeclared(declared("codex"), &request),
            Some("ending its process")
        );
    }

    /// A CLI child, like a cloud session, is independent of the console;
    /// a desktop app's session is not. Without an op_id nothing runs, and
    /// a session kind End does not cover is refused before the ledger.
    #[tokio::test]
    async fn only_cli_and_cloud_sessions_skip_the_console_and_others_are_refused_unledgered() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path()).await;
        let side = format!("btw:{DESKTOP}:{}", "a".repeat(32));
        for (id, independent) in [
            (CLI, true),
            ("orca:00ff:0a0b", true),
            ("cloud:claude:session_01Abc-9", true),
            (DESKTOP, false),
            ("claude-chat-example", false),
            (side.as_str(), false),
        ] {
            let request = Req::AgentEndProcess(end(id, "op"));
            assert_eq!(native_session(&daemon, &request).unwrap(), id);
            assert_eq!(independent_session(&daemon, &request), independent, "{id}");
        }
        for id in [CLI, DESKTOP] {
            let result = crate::agent_end_process::run(&daemon, end(id, "")).await;
            assert!(
                matches!(&result, Err(Error::Invalid(text)) if text.contains("operation ID")),
                "{id}: {result:?}"
            );
        }
        for (n, id) in [
            "claude-chat-example",
            "cloud:claude:session_01Abc-9",
            side.as_str(),
        ]
        .into_iter()
        .enumerate()
        {
            let op = format!("end-{n}");
            let result = crate::agent_end_process::run(&daemon, end(id, &op)).await;
            assert!(
                matches!(&result, Err(Error::Unavailable(text)) if text.contains("no process Muster can end")),
                "{id}: {result:?}"
            );
            assert_eq!(daemon.store().ledger().status(&op).unwrap(), None, "{id}");
        }
        // Only a Mac ends a desktop app's worker, and only for a session it
        // lists; neither refusal reaches the ledger or signals anything.
        let result = crate::agent_end_process::run(&daemon, end(DESKTOP, "end-desktop")).await;
        #[cfg(target_os = "macos")]
        assert!(matches!(&result, Err(Error::NotFound(_))), "{result:?}");
        #[cfg(not(target_os = "macos"))]
        assert!(
            matches!(&result, Err(Error::Unavailable(text)) if text.contains("no process Muster can end")),
            "{result:?}"
        );
        assert_eq!(daemon.store().ledger().status("end-desktop").unwrap(), None);
        daemon.shutdown().await;
    }

    /// A Codex desktop session in ChatGPT on a Mac, as [`desktop_daemon`]
    /// discovers it.
    #[cfg(target_os = "macos")]
    const CODEX_DESKTOP: &str = "01a0e659-2de9-7f63-b80b-3b53fc7754e0";

    /// A daemon that knows a Codex desktop session ([`CODEX_DESKTOP`]) and
    /// a Claude desktop one ([`DESKTOP`]) with no worker registered for it.
    /// Both homes are temporary; nothing reads the real Claude registry,
    /// and the default platform takes no cross-daemon desktop lock.
    #[cfg(target_os = "macos")]
    async fn desktop_daemon(dir: &std::path::Path) -> Arc<Daemon> {
        let codex = CODEX_DESKTOP;
        let day = dir.join("codex/sessions/2026/11/06");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(
            day.join(format!("rollout-2026-11-06T10-00-00-{codex}.jsonl")),
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{codex}\",\"cwd\":\"/repo\"}}}}\n"
            ),
        )
        .unwrap();
        let project = dir.join("claude/projects/-repo");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join(format!("{DESKTOP}.jsonl")),
            format!(
                "{{\"type\":\"user\",\"uuid\":\"u-1\",\"sessionId\":\"{DESKTOP}\",\"cwd\":\"/repo\",\"entrypoint\":\"claude-desktop\",\"message\":{{\"role\":\"user\",\"content\":\"Example task\"}}}}\n"
            ),
        )
        .unwrap();
        let mut config = crate::DaemonConfig::new(dir.join("state"));
        config.listen = false;
        config.cloud = false;
        config.terminal = None;
        config.bind = "127.0.0.1:0".parse().unwrap();
        config.agent = Some(muster_agent::AgentConfig {
            codex_home: Some(dir.join("codex")),
            claude_home: Some(dir.join("claude")),
            claude_desktop: None,
            deepseek_home: None,
            ..Default::default()
        });
        let daemon = Daemon::start_with(
            config,
            Arc::new(crate::DefaultPlatform),
            Some(Arc::new(muster_core::SoftSigner::generate())),
        )
        .await
        .unwrap();
        let agent = daemon.agent().unwrap().clone();
        agent.rescan().await;
        assert_eq!(agent.session_provider(codex).as_deref(), Some("codex"));
        assert_eq!(agent.session_provider(DESKTOP).as_deref(), Some("claude"));
        daemon
    }

    /// On a Mac, End of a desktop session follows its app's profile. Codex
    /// does not declare it, so it is refused before the ledger. Claude
    /// does: with no worker registered for the session, nothing is running
    /// and nothing is signalled.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_desktop_session_is_ended_only_where_its_profile_declares_it() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = desktop_daemon(dir.path()).await;
        let codex = CODEX_DESKTOP;
        let result = crate::agent_end_process::run(&daemon, end(codex, "end-codex")).await;
        assert!(
            matches!(&result, Err(Error::Unavailable(text)) if text.contains("ending its process")),
            "{result:?}"
        );
        assert_eq!(daemon.store().ledger().status("end-codex").unwrap(), None);

        let result = crate::agent_end_process::run(&daemon, end(DESKTOP, "end-claude")).await;
        assert!(
            matches!(&result, Ok(Resp::OpResult(r)) if r.result_id == "not_running"),
            "{result:?}"
        );
        assert!(
            daemon
                .store()
                .ledger()
                .status("end-claude")
                .unwrap()
                .is_some()
        );
        daemon.shutdown().await;
    }

    /// End of a Claude desktop session takes its turn in Claude's provider
    /// queue, as a send does: it waits while a send holds the queue and
    /// reaches the ledger only after the send. A queue that stays busy past
    /// the wait refuses End as it refuses a send, rejected and unledgered.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_desktop_end_waits_for_a_send_in_the_provider_queue() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = desktop_daemon(dir.path()).await;
        let agent = daemon.agent().unwrap().clone();

        let send = crate::agent_bridge::hold_send(&daemon, &agent, DESKTOP)
            .await
            .unwrap()
            .expect("Claude has a provider queue");
        let ending = tokio::spawn({
            let daemon = daemon.clone();
            async move { crate::agent_end_process::run(&daemon, end(DESKTOP, "end-queued")).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!ending.is_finished(), "End waits for the send");
        assert_eq!(daemon.store().ledger().status("end-queued").unwrap(), None);
        drop(send);
        let result = tokio::time::timeout(Duration::from_secs(10), ending)
            .await
            .expect("End goes once the send is done")
            .unwrap();
        assert!(
            matches!(&result, Ok(Resp::OpResult(r)) if r.result_id == "not_running"),
            "{result:?}"
        );
        assert!(
            daemon
                .store()
                .ledger()
                .status("end-queued")
                .unwrap()
                .is_some()
        );

        let send = crate::agent_bridge::hold_send(&daemon, &agent, DESKTOP)
            .await
            .unwrap();
        // The queue's 30 s wait passes on the paused clock.
        tokio::time::pause();
        let result = crate::agent_end_process::run(&daemon, end(DESKTOP, "end-timed-out")).await;
        tokio::time::resume();
        match &result {
            Ok(Resp::OpResult(r)) => {
                assert_eq!(r.status, Status::Rejected as i32, "{r:?}");
                assert!(r.message.contains("queue timed out"), "{r:?}");
                assert!(r.result_id.is_empty(), "{r:?}");
            }
            other => panic!("a rejected result, as for a send: {other:?}"),
        }
        assert_eq!(
            daemon.store().ledger().status("end-timed-out").unwrap(),
            None
        );
        drop(send);
        daemon.shutdown().await;
    }

    /// A session a Multica task owns is refused before End, for the
    /// desktop's own user too, as every other control of it is.
    #[tokio::test]
    async fn a_multica_task_session_is_refused_before_end() {
        use muster_store::multica::{NativeSession, Reservation, Task};
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path()).await;
        let device = daemon.device_id().to_string();
        daemon
            .store()
            .multica_reserve(&Reservation {
                task: Task {
                    device: device.clone(),
                    service: "test-service".into(),
                    workspace: "test-workspace".into(),
                    task: "test-task".into(),
                },
                run: "run-1".into(),
                role: "executor".into(),
                profile: "desktop".into(),
                generation: 1,
                native: NativeSession {
                    device,
                    provider: "codex-cli".into(),
                    store: "test-store".into(),
                    session: CLI.into(),
                },
                canonical_cwd: dir.path().to_str().unwrap().into(),
                requester: "local-test-owner".into(),
                operation: "reserve-1".into(),
                provider_request: "native-1".into(),
            })
            .unwrap();
        let local = Context::local();
        let owned = Req::AgentEndProcess(end(CLI, "end-owned"));
        assert!(matches!(
            ordinary_agent_request(&daemon, &owned),
            Err(Error::Unauthorized(_))
        ));
        assert!(matches!(
            authorize_request(&daemon, &local, &owned, &access_for(&owned)),
            Err(Error::Unauthorized(_))
        ));
        let ordinary = Req::AgentEndProcess(end("codex-cli:00ff:0b0c", "end-ordinary"));
        assert!(ordinary_agent_request(&daemon, &ordinary).is_ok());
        assert!(authorize_request(&daemon, &local, &ordinary, &access_for(&ordinary)).is_ok());
        daemon.shutdown().await;
    }

    /// While a Locked Use transaction owns the console, End of a desktop
    /// app's session waits it out (Conflict), and End of a CLI session,
    /// which needs no console, goes ahead (here to find no such session).
    /// The daemon future is sized for the 8 MiB runtime thread in `main.rs`.
    #[test]
    fn an_app_session_waits_out_a_locked_use_transaction_and_a_cli_session_does_not() {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(8 << 20)
            .enable_all()
            .build()
            .unwrap()
            .block_on(Box::pin(async {
                let dir = tempfile::tempdir().unwrap();
                let daemon = daemon(dir.path()).await;
                let (a, b) = tokio::io::duplex(1 << 20);
                tokio::spawn(muster_rpc::serve(
                    b,
                    Principal::Local,
                    Arc::new(MusterHandler::new(Arc::downgrade(&daemon))),
                ));
                let client = muster_rpc::Client::new(a);
                let call =
                    |session: &str, op: &str| client.call(Req::AgentEndProcess(end(session, op)));
                let held = daemon.locked_use.writes.clone().write_owned().await;
                match call(DESKTOP, "end-desktop").await {
                    Err(muster_rpc::Error::Remote { code, message, .. }) => {
                        assert_eq!(code, Code::Conflict, "{message}");
                        assert!(message.contains("Locked Use transaction"), "{message}");
                    }
                    other => panic!("a desktop session waits for the console: {other:?}"),
                }
                match call(CLI, "end-cli").await {
                    Err(muster_rpc::Error::Remote { code, message, .. }) => {
                        assert_eq!(code, Code::NotFound, "{message}");
                        assert!(!message.contains("Locked Use"), "{message}");
                    }
                    other => panic!("this daemon has no such CLI session: {other:?}"),
                }
                drop(held);
                match call(DESKTOP, "end-desktop-again").await {
                    Err(muster_rpc::Error::Remote { code, message, .. }) => {
                        assert_ne!(code, Code::Conflict, "{message}")
                    }
                    other => panic!("this daemon has no such session: {other:?}"),
                }
                daemon.shutdown().await;
            }));
    }
}

#[cfg(test)]
mod desktop_send_tests {
    use super::*;

    #[tokio::test]
    async fn unavailable_window_is_a_durable_rejection_and_cannot_be_replayed() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::DaemonConfig::new(dir.path());
        config.listen = false;
        config.cloud = false;
        config.agent = None;
        config.bind = "127.0.0.1:0".parse().unwrap();
        let daemon = Daemon::start_with(
            config,
            Arc::new(crate::DefaultPlatform),
            Some(Arc::new(muster_core::SoftSigner::generate())),
        )
        .await
        .unwrap();
        let mut request = v1::AgentSendRequest {
            op_id: "window-test".into(),
            session: "desktop-thread".into(),
            text: "fixture".into(),
            ..Default::default()
        };
        let status = |reply| {
            let Resp::OpResult(result) = reply else {
                panic!("missing operation result")
            };
            assert!(result.unconfirmed.is_empty());
            assert_eq!(result.status, Status::Rejected as i32);
            assert!(result.message.contains("window unavailable"));
        };
        let no_send = |_| async { panic!("preparation failure must not submit") };
        status(
            prepared_send(
                &daemon,
                request.clone(),
                async { Err(Error::Unavailable("window unavailable".into())) },
                no_send,
            )
            .await
            .unwrap(),
        );
        // The initial reply may be lost. Recover only this body, even if
        // a window has since become available.
        status(send_status(&daemon, &request).unwrap());
        status(
            prepared_send(
                &daemon,
                request.clone(),
                async { panic!("duplicate request prepared the window") },
                no_send,
            )
            .await
            .unwrap(),
        );
        request.text.push('!');
        assert!(matches!(
            send_status(&daemon, &request),
            Err(Error::Conflict(_))
        ));
        request.op_id = "no-receipt".into();
        let Resp::OpResult(missing) = send_status(&daemon, &request).unwrap() else {
            panic!()
        };
        assert_eq!(missing.status, Status::Unknown as i32);
        daemon.shutdown().await;
    }
}

#[cfg(test)]
mod interrupt_settle_tests {
    use super::*;
    use muster_agent::ax_engine::failure::{CANNOT_COMPLETE, INVALID_ELEMENT, classify_status};
    use muster_agent::control_guard::{self, Delivery};

    /// The ledger outcome of a Stop press that returned `code` after
    /// `elapsed_ms`, under the macOS adapter's delivery timeout.
    async fn stop_press(delivery: &Delivery, code: i32, elapsed_ms: u64) -> Settled {
        let timeout = Duration::from_millis(1500);
        let outcome = delivery
            .scope(async move {
                control_guard::delivery_enter(true);
                control_guard::check()?;
                control_guard::delivery_attempt();
                let failure = classify_status(
                    "stop_press",
                    code,
                    Duration::from_millis(elapsed_ms),
                    timeout,
                    true,
                )
                .expect("an error status");
                Err::<String, _>(Error::from(failure.into_error("synthetic Stop failure")))
            })
            .await;
        settle(outcome, Some(delivery))
    }

    /// ADR 0006: a Stop whose press errored after the delivery attempt may
    /// have fired. It must stay undecided, never be reported as not sent,
    /// or a retry could stop the next turn.
    #[tokio::test]
    async fn a_stop_press_that_errored_after_delivery_is_unknown_not_rejected() {
        for elapsed in [3, 1500] {
            assert!(
                matches!(
                    stop_press(&Delivery::default(), CANNOT_COMPLETE, elapsed).await,
                    Settled::Unknown(_)
                ),
                "{elapsed} ms"
            );
        }
        // The mapping it replaces: "AX press failed" after the attempt.
        let old = Delivery::default();
        let outcome = old
            .scope(async {
                control_guard::delivery_enter(true);
                control_guard::delivery_attempt();
                Err::<String, _>(Error::Unavailable("AX press failed (-25204)".into()))
            })
            .await;
        assert!(matches!(settle(outcome, Some(&old)), Settled::Rejected(..)));
    }

    /// A press the system refused because the element was gone reached no
    /// control, so it was not sent.
    #[tokio::test]
    async fn a_stop_press_on_a_vanished_element_was_not_sent() {
        assert!(matches!(
            stop_press(&Delivery::default(), INVALID_ELEMENT, 1).await,
            Settled::Rejected(..)
        ));
    }

    /// The result `ledgered` returns for `settled`, without a ledger.
    fn result_of(settled: Settled, delivery: &Delivery) -> v1::OpResult {
        let result = match settled {
            Settled::Applied(id) => op_result(Status::Applied, "", id),
            Settled::Rejected(message, unconfirmed) => rejected(message, unconfirmed),
            Settled::Unknown(message) => op_result(Status::Unknown, message, ""),
        };
        match with_recovery(result, Some(delivery)) {
            Resp::OpResult(r) => r,
            _ => unreachable!("an op result"),
        }
    }

    /// archived ADR 0414 D5: the result names the recovery of the Accessibility
    /// failure that ended the operation, and nothing for other errors.
    #[tokio::test]
    async fn a_failed_press_carries_its_recovery_key() {
        let unknown = Delivery::default();
        let settled = stop_press(&unknown, CANNOT_COMPLETE, 3).await;
        let r = result_of(settled, &unknown);
        assert_eq!(r.status, Status::Unknown as i32);
        assert_eq!(r.recovery, "check_app_before_retry");

        let vanished = Delivery::default();
        let settled = stop_press(&vanished, INVALID_ELEMENT, 1).await;
        let r = result_of(settled, &vanished);
        assert_eq!(r.status, Status::Rejected as i32);
        assert_eq!(r.recovery, "retry");

        let other = Delivery::default();
        let outcome = other
            .scope(async {
                control_guard::delivery_enter(true);
                Err::<String, _>(Error::Unavailable("no window".into()))
            })
            .await;
        let r = result_of(settle(outcome, Some(&other)), &other);
        assert_eq!(r.status, Status::Rejected as i32);
        assert!(r.recovery.is_empty());

        let applied = Delivery::default();
        let r = result_of(Settled::Applied("m".into()), &applied);
        assert!(r.recovery.is_empty());
    }
}

#[cfg(test)]
mod named_error_tests {
    use super::*;

    /// A refusal keeps its English for logs and released clients and sends
    /// its message by name, without the kind, for the client to show in its
    /// own language (archived ADR 0412 slice 3b).
    #[test]
    fn a_refusal_carries_its_message_by_name() {
        let error = Error::Invalid(muster_agent::display!(daemon_errors::EMPTY_TERMINAL_ID));
        assert_eq!(error.to_string(), "invalid: Empty terminal ID");
        let Resp::Error(sent) = fail(error) else {
            panic!("a refusal is an error response");
        };
        assert_eq!(sent.message, "invalid: Empty terminal ID");
        assert_eq!(
            muster_agent::display_text::rendered(sent.text.as_ref()),
            Some(muster_i18n::t!(daemon_errors::EMPTY_TERMINAL_ID).to_string())
        );
        let Resp::Error(plain) = fail(Error::Invalid("from a lower crate".into())) else {
            panic!("a refusal is an error response");
        };
        assert_eq!(plain.text, None);
    }

    /// An agent-service error keeps its name through musterd's error.
    #[test]
    fn an_agent_refusal_reaches_the_client_by_name() {
        let error = Error::from(muster_agent::Error::NotFound(muster_agent::display!(
            agent_errors::CLAUDE_SESSION_NOT_FOUND
        )));
        let Resp::Error(sent) = fail(error) else {
            panic!("a refusal is an error response");
        };
        assert_eq!(sent.message, "not found: Claude session not found");
        assert_eq!(
            muster_agent::display_text::rendered(sent.text.as_ref()),
            Some(muster_i18n::t!(agent_errors::CLAUDE_SESSION_NOT_FOUND).to_string())
        );
    }

    #[test]
    fn an_unsent_request_names_its_reason() {
        let unsent = muster_agent::control_guard::Delivery::default();
        let Settled::Rejected(text, None) = settle(
            Err(Error::UnknownOutcome(muster_agent::display!(
                daemon_errors::NODE_SHUTTING_DOWN
            ))),
            Some(&unsent),
        ) else {
            panic!("a request that reached no provider was not sent");
        };
        assert_eq!(
            text.english,
            "Node is shutting down; this request reached no provider submission and was not sent"
        );
        assert_eq!(
            muster_agent::display_text::shown(text.named.as_deref(), &text.english),
            muster_i18n::t!(
                daemon_errors::NOT_SENT,
                message = muster_i18n::t!(daemon_errors::NODE_SHUTTING_DOWN)
            )
        );
    }
}

#[cfg(test)]
mod catalog_startup_tests {
    use super::*;

    #[tokio::test]
    async fn startup_titles_require_current_grants_and_unclaimed_identity() {
        use muster_store::multica::{NativeSession, Reservation, Task};
        let tmp = tempfile::tempdir().unwrap();
        let mut config = crate::DaemonConfig::new(tmp.path().join("state"));
        config.listen = false;
        config.cloud = false;
        config.terminal = None;
        config.bind = "127.0.0.1:0".parse().unwrap();
        config.agent = Some(muster_agent::AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            ..Default::default()
        });
        let daemon = Daemon::start_with(
            config,
            Arc::new(crate::DefaultPlatform),
            Some(Arc::new(muster_core::SoftSigner::generate())),
        )
        .await
        .unwrap();
        let agent = daemon.agent().unwrap();
        let id = "11111111-1111-4111-8111-111111111111";
        let preview = [v1::AgentSession {
            id: id.into(),
            provider: "codex".into(),
            read_only: true,
            title: "Saved label".into(),
            ..Default::default()
        }];
        let page = |ctx: &Context| {
            AgentVisibility::new(&daemon, ctx)
                .visible_page(agent, [], [], &preview)
                .sessions
        };
        let local = Context::local();
        assert_eq!(page(&local), preview);
        let unknown = Context {
            principal: Principal::Remote(DeviceId([7; 32])),
            ..Context::local()
        };
        assert!(page(&unknown).is_empty());
        let device = daemon.device_id().to_string();
        daemon
            .store()
            .multica_reserve(&Reservation {
                task: Task {
                    device: device.clone(),
                    service: "test-service".into(),
                    workspace: "test-workspace".into(),
                    task: "test-task".into(),
                },
                run: "run-1".into(),
                role: "executor".into(),
                profile: "desktop".into(),
                generation: 1,
                native: NativeSession {
                    device,
                    provider: "codex".into(),
                    store: "test-store".into(),
                    session: id.into(),
                },
                canonical_cwd: tmp.path().to_str().unwrap().into(),
                requester: "local-test-owner".into(),
                operation: "reserve-1".into(),
                provider_request: "native-1".into(),
            })
            .unwrap();
        assert!(agent.session_provider(id).is_none());
        assert!(
            page(&local).is_empty(),
            "a new task owner must hide a stored label immediately"
        );
    }
    #[tokio::test]
    async fn tapping_a_saved_root_waits_for_live_discovery() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = muster_agent::AgentConfig {
            history_cache: Some(tmp.path().join("cache")),
            claude_home: Some(tmp.path().join("claude")),
            codex_home: None,
            deepseek_home: None,
            claude_desktop: None,
            offline_app_fixtures: true,
            ..Default::default()
        };
        let dir = tmp.path().join("claude/projects/-test");
        std::fs::create_dir_all(&dir).unwrap();
        let id = "11111111-1111-4111-8111-111111111111";
        std::fs::write(
            dir.join(format!("{id}.jsonl")),
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"sample\"}}\n",
        )
        .unwrap();
        let cold = muster_agent::AgentService::start(cfg.clone());
        cold.rescan().await;
        let warm = muster_agent::AgentService::start(cfg);
        assert!(warm.pending_catalog_label(id).unwrap().read_only);
        assert!(warm.session_provider(id).is_none());
        wait_for_live_label(&warm, id).await;
        assert!(warm.pending_catalog_label(id).is_none());
        assert_eq!(warm.session_provider(id).as_deref(), Some("claude"));
        assert!(!warm.session(id).unwrap().read_only);
    }
}
