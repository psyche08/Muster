//! End process (ADR 0008): stops the idle process that serves one session
//! right now. The conversation is kept, and the next prompt starts a
//! process for it again (ADR 0008).
//!
//! Every End is ledgered under [`KIND`] and needs an `op_id`, so a retry of
//! the same request answers from the ledger and never signals twice. The
//! handler has already admitted the request (`Access::AgentSession` with
//! control) and refused a Multica task's session. End is not a Locked Use
//! operation: it drives no window.
//!
//! - A CLI child Muster owns: its runtime refuses while a turn runs or a
//!   prompt waits, never starts a child, and stops the child's group.
//! - A desktop app's session: [`desktop_worker`].
//! - A chat, a cloud session or a side chat: no process of its own that
//!   Muster could end.
use std::future::Future;
use std::sync::Arc;

use muster_agent::route::{Availability, Capability};
use muster_agent::session_ref::Domain;
use muster_proto::Message as _;
use muster_proto::v1::{self, response::Resp};

use crate::{Daemon, Error};

/// The ledger kind of every End process.
pub(crate) const KIND: &str = "agent.end_process";

/// Ends the process serving `request.session`. The result is an `OpResult`
/// whose `result_id` says what happened: `stopped` or `not_running`.
pub(crate) async fn run(
    daemon: &Arc<Daemon>,
    request: v1::AgentEndProcessRequest,
) -> Result<Resp, Error> {
    if request.op_id.is_empty() {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::END_PROCESS_NEEDS_OPERATION_ID
        )));
    }
    match Domain::of(&request.session) {
        Domain::Cli => cli_child(daemon, request).await,
        Domain::App => desktop_worker(daemon, request).await,
        Domain::Chat | Domain::Cloud | Domain::SideChat => Err(not_offered()),
    }
}

/// What End answers for a session it does not cover.
pub(crate) fn not_offered() -> Error {
    Error::Unavailable(muster_agent::display!(
        daemon_errors::END_PROCESS_NOT_OFFERED
    ))
}

/// A CLI child Muster owns, stopped by the CLI runtime under its
/// `mutations` lock, as every other CLI operation is.
async fn cli_child(
    daemon: &Arc<Daemon>,
    request: v1::AgentEndProcessRequest,
) -> Result<Resp, Error> {
    let agent = daemon.agent().ok_or_else(|| {
        Error::Unavailable(muster_agent::display!(
            daemon_errors::AGENT_SERVICE_OFF_DEVICE
        ))
    })?;
    let source = agent.cli_source()?.clone();
    let provider = source.session_provider(&request.session).ok_or_else(|| {
        Error::NotFound(muster_agent::display!(
            daemon_errors::CLI_SESSION_REFRESH_SESSION_LIST
        ))
    })?;
    if let Some(Availability::Unsupported(what)) =
        muster_agent::route::capabilities(&provider, Domain::Cli)
            .map(|set| set.availability(Capability::EndProcess))
    {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::CLI_DOES_NOT_OFFER,
            what = what
        )));
    }
    let (session, op_id) = (request.session.clone(), request.op_id.clone());
    ledgered(daemon, &request, async move {
        source
            .operation(&session, &op_id, muster_agent::cli::Action::EndProcess)
            .await
            .map_err(Error::from)
    })
    .await
}

/// A desktop app's agent session on a Mac: only an idle Claude desktop
/// worker, where the app's profile declares `end_process` (ADR 0008). The
/// session's capability is checked first ([`require_capability`]), before
/// the ledger. End then takes the app's provider queue and desktop lock,
/// as Muster's sends, answers, interrupts and idle compaction of that app
/// do, and holds them until the worker has exited or the wait ran out, so
/// none of them reaches the worker between End's checks and its signal.
/// A queue that stays busy refuses End as it refuses a send, before the
/// ledger. Then, under [`ledgered`], the agent service re-verifies the
/// worker from the live registry and the kernel, twice, right before one
/// SIGTERM to its pid. A worker that has not exited in time answers
/// `Error::UnknownOutcome`, which the ledger keeps undecided. No
/// Accessibility, window navigation or `control_guard` is involved.
///
/// [`require_capability`]: crate::handler::require_capability
#[cfg(target_os = "macos")]
async fn desktop_worker(
    daemon: &Arc<Daemon>,
    request: v1::AgentEndProcessRequest,
) -> Result<Resp, Error> {
    let agent = daemon.agent().cloned().ok_or_else(|| {
        Error::Unavailable(muster_agent::display!(
            daemon_errors::AGENT_SERVICE_OFF_DEVICE
        ))
    })?;
    let missing = || {
        Error::NotFound(muster_agent::display!(
            daemon_errors::SESSION_MISSING,
            session = request.session
        ))
    };
    let route = agent.route(&request.session).ok_or_else(missing)?;
    let app = route.app.ok_or_else(not_offered)?;
    crate::handler::require_capability(
        Some(app),
        &request.session,
        &v1::request::Req::AgentEndProcess(request.clone()),
    )?;
    // The same FIFO and cross-daemon lock a send takes, without looking at
    // the app's window: End never touches it.
    let _app = match crate::agent_bridge::hold_without_window(
        daemon,
        &agent,
        &request.session,
        "end process",
    )
    .await
    {
        Ok(Some(guard)) => guard,
        // No app to take turns in is no session End can serialize with.
        Ok(None) => return Err(missing()),
        Err(error @ Error::Timeout(_)) => {
            return Ok(crate::handler::op_result(
                v1::op_result::Status::Rejected,
                error.to_string(),
                "",
            ));
        }
        Err(error) => return Err(error),
    };
    let session = request.session.clone();
    ledgered(daemon, &request, async move {
        agent
            .end_desktop_process(&session, &end_deps())
            .await
            .map(|ended| ended.result_id().to_owned())
            .map_err(Error::from)
    })
    .await
}

/// Only a Mac ends a desktop app's worker.
#[cfg(not(target_os = "macos"))]
async fn desktop_worker(
    _daemon: &Arc<Daemon>,
    _request: v1::AgentEndProcessRequest,
) -> Result<Resp, Error> {
    Err(not_offered())
}

/// The real operating system calls for [`desktop_worker`].
#[cfg(target_os = "macos")]
fn end_deps() -> muster_agent::EndDeps {
    use muster_platform::macos::{codesign, terminate};
    muster_agent::EndDeps {
        worker: Arc::new(codesign::claude_desktop_worker),
        children_quiet: Arc::new(terminate::worker_children_quiet),
        signal: Arc::new(terminate::terminate_worker),
        alive: Arc::new(terminate::alive),
        now: Arc::new(muster_agent::model::now_unix),
    }
}

/// Runs `end` once for the request's `op_id` (ADR 0008). It answers the
/// `result_id`; a repeat of the same request answers DUPLICATE with the
/// first result and does not run `end` again.
async fn ledgered<F>(
    daemon: &Arc<Daemon>,
    request: &v1::AgentEndProcessRequest,
    end: F,
) -> Result<Resp, Error>
where
    F: Future<Output = Result<String, Error>>,
{
    let body = request.encode_to_vec();
    crate::handler::ledgered(
        daemon,
        &request.op_id,
        KIND,
        &request.session,
        false,
        &body,
        end,
    )
    .await
}
