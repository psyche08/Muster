//! One owner for the console lease, surviving cancellation of its RPC caller.
//! Plugin callbacks enter a separate authenticated socket, never normal RPC.
//!
//! This file is the owner's API; `actor` is the task that holds one lease
//! from challenge to relock.

use crate::{Daemon, Error};
use muster_core::DeviceId;
use muster_core::locked_use::{
    Challenge, Directive, Gate, MAX_TTL, Observation, Phase, PluginOutcome, StopReason,
};
use muster_platform::locked_use::{ConsoleGuard, LockedUseOs, UnlockCheck};
use muster_proto::v1::{self, request::Req, response::Resp};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
#[cfg(unix)]
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{OwnedRwLockWriteGuard, RwLock, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

mod actor;
mod receipt;
use receipt::ReceiptWait;
#[cfg(test)]
mod tests;

#[cfg(any(target_os = "macos", test))]
pub(crate) use actor::navigation_is_covered;
use actor::*;

type Reply = oneshot::Sender<Result<Resp, Error>>;
#[derive(Clone)]
struct Current {
    desktop_turn: bool,
    receipt: Option<ReceiptWait>,
    tx: mpsc::Sender<Command>,
    scope: Option<(DeviceId, String)>,
    accepting: Arc<std::sync::atomic::AtomicBool>,
    terminal: Option<TerminalLease>,
    manual: Option<(DeviceId, Vec<u8>, Arc<std::sync::atomic::AtomicBool>)>,
    /// This Mac's own standing unlock (ADR 0004): any member queues on its
    /// own grants. Set from the start, or once a member's lease is kept.
    standing: Arc<std::sync::atomic::AtomicBool>,
}

/// A terminal session the console is kept unlocked for: which requester and
/// terminal, whether it is open now, and a barrier its terminal I/O holds
/// so the cover outlasts every read and write.
#[derive(Clone)]
pub struct TerminalLease {
    requester: DeviceId,
    session: String,
    live: Arc<std::sync::atomic::AtomicBool>,
    io: Arc<RwLock<()>>,
}

impl TerminalLease {
    pub fn live(&self) -> bool {
        self.live.load(std::sync::atomic::Ordering::SeqCst)
    }
    /// Held for one terminal read or write, or a whole attach stream. The
    /// owner releases the cover only once every holder has let go.
    pub fn io(&self) -> Option<tokio::sync::OwnedRwLockReadGuard<()>> {
        self.io
            .clone()
            .try_read_owned()
            .ok()
            .filter(|_| self.live())
    }
}
impl std::ops::Deref for Current {
    type Target = mpsc::Sender<Command>;
    fn deref(&self) -> &Self::Target {
        &self.tx
    }
}
/// What this Mac's own (unsigned) lease does once the console is unlocked.
pub(crate) enum LocalJob {
    /// `/compact` in one conversation (ADR 0004).
    Compact(String),
    /// One operation a task scheduler grant (ADR 0004) or a local dispatch
    /// grant (ADR 0004) reserved. The job names its grant.
    Scheduled { job: Box<crate::scheduler::Job> },
    /// The standing unlock (ADR 0004): nothing to run; the console stays
    /// unlocked under the cover for members' operations until local input.
    /// Only the macOS standing unlock starts it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Standing,
}

struct Queued {
    /// Who asked: the lease's own requester, or under a standing unlock any
    /// member, whose own grants admit the operation.
    peer: DeviceId,
    request: Req,
    reply: Reply,
    cancel: CancellationToken,
}
enum Command {
    Enqueue(Box<Queued>),
    Execute {
        peer: DeviceId,
        challenge: Box<Challenge>,
        signature: Vec<u8>,
        reply: Reply,
        cancel: CancellationToken,
    },
    Cancel {
        peer: DeviceId,
        nonce: [u8; 32],
        reason: Option<muster_core::locked_use::CancelReason>,
    },
    // The unlock plugin sends these two through `listen`, which is Unix only.
    #[cfg_attr(not(unix), allow(dead_code))]
    Consume {
        uid: u32,
        reply: oneshot::Sender<Option<[u8; 32]>>,
    },
    #[cfg_attr(not(unix), allow(dead_code))]
    Terminal {
        nonce: [u8; 32],
        allowed: bool,
    },
    /// A terminal session's next window, to be signed.
    Renew {
        peer: DeviceId,
        nonce: [u8; 32],
        reply: Reply,
    },
    /// The signed next window.
    Extend {
        peer: DeviceId,
        challenge: Box<Challenge>,
        signature: Vec<u8>,
        reply: Reply,
    },
    /// Terminal input in the session: it is not idle.
    Input {
        peer: DeviceId,
    },
    /// Arm this Mac's own unattended lease. Sent only by
    /// `Owner::unattended_compact` or `Owner::scheduled`, never by an RPC.
    Unattended {
        reply: Reply,
    },
    Shutdown,
    /// A Remote viewer is being admitted (ADR 0016) or a desktop update
    /// needs the console (ADR 0021): end the standing unlock once nothing
    /// runs under it. Sent only by `Owner::end_standing`.
    EndStanding {
        why: &'static str,
    },
}

pub struct Owner {
    last_relock: std::sync::Mutex<Option<Instant>>,
    pub(crate) writes: Arc<RwLock<()>>,
    current: std::sync::Mutex<Option<Current>>,
    /// The daemon is stopping: no lease opens any more. Read and set under
    /// `current`, so none can open behind the wait for the last one.
    closing: std::sync::atomic::AtomicBool,
    os: Option<Arc<dyn LockedUseOs>>,
}

/// How long a stopping daemon waits for Locked Use to relock the console and
/// take its cover down, from the start of the stop. launchd kills the job 5 s
/// after it asks it to stop, and a watchdog whose owner is gone leaves the
/// login in quarantine (ADR 0004), so this leaves the rest a second.
pub(crate) const STOP_LIMIT: Duration = Duration::from_secs(4);

impl Owner {
    pub fn new(os: Option<Arc<dyn LockedUseOs>>) -> Self {
        Self {
            writes: Arc::new(RwLock::new(())),
            last_relock: Default::default(),
            current: Default::default(),
            closing: Default::default(),
            os,
        }
    }

    /// Registers a lease as the live one and hands its owner's runtime back,
    /// unless the daemon is stopping. A refused runtime is closed in the
    /// background: dropping it here, inside another one, panics.
    fn open(
        &self,
        runtime: tokio::runtime::Runtime,
        lease: Current,
    ) -> Result<tokio::runtime::Runtime, Error> {
        let mut current = self.current.lock().unwrap();
        if self.closing.load(std::sync::atomic::Ordering::SeqCst) {
            runtime.shutdown_background();
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::LOCKED_USE_ENDED
            )));
        }
        *current = Some(lease);
        Ok(runtime)
    }

    fn record_relock(&self) {
        *self.last_relock.lock().unwrap() = Some(Instant::now());
    }

    pub(crate) fn recently_relocked(&self) -> bool {
        self.last_relock
            .lock()
            .unwrap()
            .is_some_and(|at| at.elapsed() < Duration::from_secs(10))
    }

    /// Whether a Locked Use window is open, from its challenge to its end.
    /// Never blocks: while another holder is changing the window it reads as
    /// open, so a caller that treats it as a cover fails closed (ADR 0017).
    pub(crate) fn active(&self) -> bool {
        match self.current.try_lock() {
            Ok(current) => current.is_some(),
            Err(_) => true,
        }
    }

    /// Display projection only. This nonce is not authority: cancellation
    /// always checks the authenticated transport peer against the live owner.
    pub fn manual_status(&self) -> (String, Vec<u8>, bool) {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|c| c.manual.as_ref())
            .map(|(peer, nonce, live)| {
                (
                    peer.to_hex(),
                    nonce.clone(),
                    live.load(std::sync::atomic::Ordering::SeqCst),
                )
            })
            .unwrap_or_default()
    }

    pub async fn prepare(
        self: &Arc<Self>,
        daemon: Arc<Daemon>,
        peer: DeviceId,
        operation: v1::LockedUseOperation,
    ) -> Result<Resp, Error> {
        if muster_proto::locked_use::request(&operation)
            .is_some_and(|r| !matches!(r, Req::TerminalCreate(_)))
        {
            return daemon
                .desktop_tasks
                .run(self.prepare_at_head(daemon.clone(), peer, operation))
                .await;
        }
        self.prepare_at_head(daemon, peer, operation).await
    }

    async fn prepare_at_head(
        self: &Arc<Self>,
        daemon: Arc<Daemon>,
        peer: DeviceId,
        operation: v1::LockedUseOperation,
    ) -> Result<Resp, Error> {
        let os = self.os.clone().ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::LOCKED_USE_UNSUPPORTED
            ))
        })?;
        let explicit_device = matches!(
            operation.operation,
            Some(v1::locked_use_operation::Operation::Device(_))
        );
        if explicit_device && os.observe().screen == muster_core::locked_use::Screen::Unlocked {
            // Covering an unlocked console uses no Accessibility API or plugin.
            // Gate still binds and verifies the console observation and proof.
            os.update_ready()
                .map_err(|e| Error::Unavailable(e.into()))?;
        } else {
            os.available().map_err(|e| Error::Unavailable(e.into()))?;
        }
        let write =
            self.writes.clone().try_write_owned().map_err(|_| {
                Error::Conflict(muster_agent::display!(daemon_errors::CONSOLE_BUSY))
            })?;
        let turn = muster_proto::locked_use::turn(&operation).ok_or_else(|| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::LOCKED_USE_NEEDS_BOUNDED_OPERATION
            ))
        })?;
        let digest = muster_proto::locked_use::digest(&operation);
        let request = muster_proto::locked_use::request(&operation);
        let manual = matches!(
            operation.operation,
            Some(v1::locked_use_operation::Operation::Device(_))
        );
        if manual && !operation.provider_queue.is_empty() {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::DEVICE_LEASE_CANNOT_NAME_PROVIDER_QUEUE
            )));
        }
        let terminal = match &operation.operation {
            Some(v1::locked_use_operation::Operation::Device(_)) => Some(TerminalLease {
                requester: peer,
                session: String::new(),
                live: Default::default(),
                io: Arc::new(RwLock::new(())),
            }),
            Some(v1::locked_use_operation::Operation::Terminal(lease)) => {
                // Only a terminal whose screen needs an unlocked console.
                if !crate::native_terminals::resolve(&daemon, &lease.session)
                    .is_ok_and(|(t, _)| t.source() == "ghostty")
                {
                    return Err(Error::Invalid(muster_agent::display!(
                        daemon_errors::MAC_TERMINALS_NEED_NO_LOCKED_USE
                    )));
                }
                if lease.session.is_empty() || !operation.provider_queue.is_empty() {
                    return Err(Error::Invalid(muster_agent::display!(
                        daemon_errors::TERMINAL_SESSION_NAMES_ONE_TERMINAL
                    )));
                }
                Some(TerminalLease {
                    requester: peer,
                    session: lease.session.clone(),
                    live: Default::default(),
                    io: Arc::new(RwLock::new(())),
                })
            }
            _ => None,
        };
        let Some(request) = request else {
            return self
                .prepare_terminal(daemon, os, write, peer, turn, digest, terminal, manual)
                .await;
        };
        let terminal_creation = matches!(&request, Req::TerminalCreate(_));
        let native_provider = if let Req::TerminalCreate(r) = &request {
            crate::handler::validate_locked_terminal_creation(&daemon, r)?;
            if !operation.provider_queue.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::TERMINAL_CREATION_CANNOT_AUTHORIZE_PROVIDER_QUEU
                )));
            }
            String::new()
        } else {
            crate::handler::require_native_operation(&daemon, &request)?
        };
        let provider = if operation.provider_queue.is_empty() {
            None
        } else {
            let actual = crate::handler::native_provider(&daemon, &request)?;
            if operation.provider_queue != actual {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::PROVIDER_QUEUE_DOES_NOT_MATCH_OPERATION
                )));
            }
            Some(actual)
        };
        let mut gate = Gate::new(daemon.device_id())?;
        let observed = observation(&*os, None, true);
        let issued_at = Instant::now();
        let issue = if matches!(request, Req::AgentInspect(_)) {
            if !operation.provider_queue.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::INSPECTION_CANNOT_AUTHORIZE_PROVIDER_QUEUE
                )));
            }
            Gate::issue_inspection
        } else {
            Gate::issue
        };
        let c = if terminal_creation {
            gate.issue_terminal(
                daemon.roster().read().unwrap().state(),
                &daemon.policy().read().unwrap(),
                peer,
                turn,
                digest,
                MAX_TTL,
                issued_at,
                observed,
            )?
        } else {
            issue(
                &mut gate,
                daemon.roster().read().unwrap().state(),
                &daemon.policy().read().unwrap(),
                peer,
                &native_provider,
                turn,
                digest,
                MAX_TTL,
                issued_at,
                observed,
            )?
        };
        if let Some(provider) = &provider {
            gate.bind_provider_queue(provider)?;
        }
        log::info!("Locked Use: challenge issued");
        let runtime = owner_runtime()?;
        let (tx, rx) = mpsc::channel(16);
        let runtime = self.open(
            runtime,
            Current {
                desktop_turn: crate::desktop_tasks::current().is_some(),
                receipt: ReceiptWait::new(&daemon, peer, &request),
                tx,
                scope: provider.clone().map(|p| (peer, p)),
                accepting: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                terminal: None,
                manual: None,
                standing: Arc::default(),
            },
        )?;
        self.spawn_owner(
            runtime,
            &daemon,
            os,
            gate,
            issued_at,
            c,
            peer,
            Some(request),
            digest,
            rx,
            write,
            provider,
            None,
            None,
        )
    }

    /// A terminal session: the first window unlocks the console like an
    /// operation, then the requester's signed renewals keep it open.
    #[allow(clippy::too_many_arguments)]
    async fn prepare_terminal(
        self: &Arc<Self>,
        daemon: Arc<Daemon>,
        os: Arc<dyn LockedUseOs>,
        write: OwnedRwLockWriteGuard<()>,
        peer: DeviceId,
        turn: &str,
        digest: [u8; 32],
        terminal: Option<TerminalLease>,
        manual: bool,
    ) -> Result<Resp, Error> {
        if terminal.is_none() && !manual {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::NO_OPERATION
            )));
        }
        let mut gate = Gate::new(daemon.device_id())?;
        let observed = observation(&*os, None, true);
        let issued_at = Instant::now();
        let issue = if manual {
            Gate::issue_device
        } else {
            Gate::issue_terminal
        };
        let c = issue(
            &mut gate,
            daemon.roster().read().unwrap().state(),
            &daemon.policy().read().unwrap(),
            peer,
            turn,
            digest,
            MAX_TTL,
            issued_at,
            observed,
        )?;
        log::info!("Locked Use: terminal session challenge issued");
        let runtime = owner_runtime()?;
        let (tx, rx) = mpsc::channel(16);
        let runtime = self.open(
            runtime,
            Current {
                desktop_turn: crate::desktop_tasks::current().is_some(),
                receipt: None,
                tx,
                scope: manual.then(|| (peer, String::new())),
                accepting: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                terminal: terminal.clone(),
                manual: manual.then(|| (peer, c.nonce().to_vec(), Arc::default())),
                standing: Arc::default(),
            },
        )?;
        self.spawn_owner(
            runtime, &daemon, os, gate, issued_at, c, peer, None, digest, rx, write, None,
            terminal, None,
        )
    }

    /// Idle compaction on a locked console (ADR 0004): this Mac's own lease
    /// for one `/compact` in one conversation, armed by its local switches
    /// instead of a requester's signature. The cover, watchdog, plugin
    /// consumption, observed unlock, local-input stop and confirmed relock
    /// are those of every Locked Use transaction.
    pub async fn unattended_compact(
        self: &Arc<Self>,
        daemon: Arc<Daemon>,
        provider: &str,
        session: &str,
    ) -> Result<Resp, Error> {
        use sha2::{Digest, Sha256};
        let os = self.os.clone().ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::LOCKED_USE_UNSUPPORTED
            ))
        })?;
        os.available().map_err(|e| Error::Unavailable(e.into()))?;
        let write =
            self.writes.clone().try_write_owned().map_err(|_| {
                Error::Conflict(muster_agent::display!(daemon_errors::CONSOLE_BUSY))
            })?;
        let me = daemon.device_id();
        let turn = format!(
            "idle-compact-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        let mut hash = Sha256::new();
        hash.update(b"MUSTER-IDLE-COMPACT-V1\0");
        hash.update(provider.as_bytes());
        hash.update([0]);
        hash.update(session.as_bytes());
        let digest: [u8; 32] = hash.finalize().into();
        let mut gate = Gate::new(me)?;
        let observed = observation(&*os, None, true);
        let issued_at = Instant::now();
        let c = gate.issue_unattended(
            daemon.roster().read().unwrap().state(),
            &daemon.policy().read().unwrap(),
            provider,
            &turn,
            digest,
            MAX_TTL,
            issued_at,
            observed,
        )?;
        log::info!("Locked Use: unattended idle-compaction lease issued");
        let runtime = owner_runtime()?;
        let (tx, rx) = mpsc::channel(16);
        let runtime = self.open(
            runtime,
            Current {
                desktop_turn: crate::desktop_tasks::current().is_some(),
                receipt: None,
                tx,
                scope: None,
                accepting: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                terminal: None,
                manual: None,
                standing: Arc::default(),
            },
        )?;
        self.spawn_owner(
            runtime,
            &daemon,
            os,
            gate,
            issued_at,
            c,
            me,
            None,
            digest,
            rx,
            write,
            None,
            None,
            Some(LocalJob::Compact(session.to_owned())),
        )?;
        self.ask(|reply| Command::Unattended { reply }).await
    }

    /// This Mac's own standing unlock (ADR 0004): unlock the console under
    /// the cover and keep it so, for members' operations, until local input
    /// ends it with a confirmed relock. Answers once the console is
    /// unlocked; the lease then holds by itself.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) async fn standing(self: &Arc<Self>, daemon: Arc<Daemon>) -> Result<Resp, Error> {
        use sha2::{Digest, Sha256};
        let os = self.os.clone().ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::LOCKED_USE_UNSUPPORTED
            ))
        })?;
        os.available().map_err(|e| Error::Unavailable(e.into()))?;
        let write =
            self.writes.clone().try_write_owned().map_err(|_| {
                Error::Conflict(muster_agent::display!(daemon_errors::CONSOLE_BUSY))
            })?;
        let me = daemon.device_id();
        let turn = format!(
            "standing-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        let mut hash = Sha256::new();
        hash.update(b"MUSTER-STANDING-UNLOCK-V1\0");
        hash.update(turn.as_bytes());
        let digest: [u8; 32] = hash.finalize().into();
        let mut gate = Gate::new(me)?;
        let observed = observation(&*os, None, true);
        let issued_at = Instant::now();
        let c = gate.issue_standing(
            daemon.roster().read().unwrap().state(),
            &daemon.policy().read().unwrap(),
            &turn,
            digest,
            issued_at,
            observed,
        )?;
        log::info!("Locked Use: standing unlock lease issued");
        let runtime = owner_runtime()?;
        let (tx, rx) = mpsc::channel(16);
        let runtime = self.open(
            runtime,
            Current {
                desktop_turn: false,
                receipt: None,
                tx,
                scope: Some((me, String::new())),
                accepting: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                terminal: None,
                manual: None,
                standing: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            },
        )?;
        self.spawn_owner(
            runtime,
            &daemon,
            os,
            gate,
            issued_at,
            c,
            me,
            None,
            digest,
            rx,
            write,
            None,
            None,
            Some(LocalJob::Standing),
        )?;
        self.ask(|reply| Command::Unattended { reply }).await
    }

    /// Whether this Mac holds its standing unlock now (ADR 0004).
    /// What Locked Use holds the console for, read in one step for a Remote
    /// viewer (ADR 0016): `None` when it holds nothing, `Some(true)` for the
    /// standing unlock and `Some(false)` for any other lease. Unlike
    /// [`Self::active`], contention waits instead of reading as a lease.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn holding(&self) -> Option<bool> {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.standing.load(std::sync::atomic::Ordering::SeqCst))
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn holds_standing(&self) -> bool {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|c| c.standing.load(std::sync::atomic::Ordering::SeqCst))
    }

    /// Ends this Mac's standing unlock for something that needs the console:
    /// a Remote viewer being admitted (ADR 0016), which must never see the
    /// desktop that is unlocked under the cover, or a desktop update (ADR
    /// 0021). The lease ends with its ordinary confirmed relock once the
    /// operations already running under it finish; it takes no new ones
    /// meanwhile. Any other lease is left alone. Returns whether a standing
    /// unlock was asked to end; asking again changes nothing.
    pub(crate) fn end_standing(&self, why: &'static str) -> bool {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .filter(|c| c.standing.load(std::sync::atomic::Ordering::SeqCst))
            .is_some_and(|c| c.tx.try_send(Command::EndStanding { why }).is_ok())
    }

    /// One operation of a task scheduler grant (ADR 0004) or a local
    /// dispatch grant (ADR 0004) on a locked console: this Mac's own lease,
    /// opened only by the grant's reservation,
    /// for exactly that operation. The lease, its cover, watchdog, input
    /// takeover, one plugin consumption and relock are those of every other
    /// Locked Use; nothing waits for the model inside it.
    pub(crate) async fn scheduled(
        self: &Arc<Self>,
        daemon: Arc<Daemon>,
        reservation: muster_core::scheduler_grant::Reservation,
        job: crate::scheduler::Job,
    ) -> Result<Resp, Error> {
        let os = self.os.clone().ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::LOCKED_USE_UNSUPPORTED
            ))
        })?;
        os.available().map_err(|e| Error::Unavailable(e.into()))?;
        // The job runs only for the grant that reserved it.
        if reservation.task_id() != job.holder().task_id() {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::RESERVATION_BELONGS_ANOTHER_GRANT
            )));
        }
        // Never preempt: another owner's lease keeps the console.
        let write =
            self.writes.clone().try_write_owned().map_err(|_| {
                Error::Conflict(muster_agent::display!(daemon_errors::CONSOLE_BUSY))
            })?;
        let me = daemon.device_id();
        let mut gate = Gate::new(me)?;
        let observed = observation(&*os, None, true);
        let issued_at = Instant::now();
        let c = gate.issue_scheduled(
            daemon.roster().read().unwrap().state(),
            &daemon.policy().read().unwrap(),
            &reservation,
            MAX_TTL,
            issued_at,
            observed,
        )?;
        log::info!(
            "Locked Use: scheduled lease issued op={:?} kind={}",
            reservation.op_id(),
            reservation.kind().as_str()
        );
        let runtime = owner_runtime()?;
        let (tx, rx) = mpsc::channel(16);
        let runtime = self.open(
            runtime,
            Current {
                desktop_turn: crate::desktop_tasks::current().is_some(),
                receipt: None,
                tx,
                scope: None,
                accepting: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                terminal: None,
                manual: None,
                standing: Arc::default(),
            },
        )?;
        let digest = reservation.digest();
        self.spawn_owner(
            runtime,
            &daemon,
            os,
            gate,
            issued_at,
            c,
            me,
            None,
            digest,
            rx,
            write,
            None,
            None,
            Some(LocalJob::Scheduled { job: Box::new(job) }),
        )?;
        self.ask(|reply| Command::Unattended { reply }).await
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_owner(
        self: &Arc<Self>,
        runtime: tokio::runtime::Runtime,
        daemon: &Arc<Daemon>,
        os: Arc<dyn LockedUseOs>,
        gate: Gate,
        issued_at: Instant,
        c: Challenge,
        peer: DeviceId,
        request: Option<Req>,
        digest: [u8; 32],
        rx: mpsc::Receiver<Command>,
        write: OwnedRwLockWriteGuard<()>,
        provider: Option<String>,
        terminal: Option<TerminalLease>,
        local: Option<LocalJob>,
    ) -> Result<Resp, Error> {
        let owner = self.clone();
        let weak = Arc::downgrade(daemon);
        let challenge = c.clone();
        let turn = crate::desktop_tasks::current();
        tokio::task::spawn_blocking(move || {
            let _turn = turn;
            runtime.block_on(async move {
                run(
                    owner.clone(),
                    weak,
                    os,
                    gate,
                    issued_at,
                    c,
                    peer,
                    request,
                    digest,
                    rx,
                    write,
                    muster_agent::control_guard::WorkQueue::default(),
                    provider,
                    terminal,
                    local,
                )
                .await;
            })
        });
        Ok(Resp::LockedUseChallenge(v1::LockedUseChallenge {
            challenge: challenge.encode(),
        }))
    }

    /// The caller's open terminal session for `session`, if there is one.
    pub fn manual_terminal_lease(&self, peer: DeviceId) -> Option<TerminalLease> {
        let current = self.current.lock().unwrap();
        let active = current.as_ref()?;
        active.manual.as_ref()?;
        active
            .terminal
            .clone()
            .filter(|t| t.requester == peer && t.live())
    }

    pub fn terminal_lease(&self, peer: DeviceId, session: &str) -> Option<TerminalLease> {
        let current = self.current.lock().unwrap();
        let active = current.as_ref()?;
        active.terminal.clone().filter(|t| {
            t.requester == peer && (active.manual.is_some() || t.session == session) && t.live()
        })
    }

    /// Terminal input in the caller's session keeps it from going idle.
    pub fn terminal_input(&self, peer: DeviceId) {
        if let Some(current) = self.current.lock().unwrap().as_ref() {
            let _ = current.try_send(Command::Input { peer });
        }
    }

    async fn ask(&self, command: impl FnOnce(Reply) -> Command) -> Result<Resp, Error> {
        let tx = self.current.lock().unwrap().clone().ok_or_else(|| {
            Error::Conflict(muster_agent::display!(daemon_errors::NO_LOCKED_USE_SESSION))
        })?;
        let (reply, result) = oneshot::channel();
        tx.send(command(reply)).await.map_err(|_| {
            Error::Conflict(muster_agent::display!(
                daemon_errors::LOCKED_USE_SESSION_ENDED
            ))
        })?;
        result.await.unwrap_or_else(|_| {
            Err(Error::Conflict(muster_agent::display!(
                daemon_errors::LOCKED_USE_SESSION_ENDED
            )))
        })
    }

    pub async fn renew(&self, peer: DeviceId, nonce: &[u8]) -> Result<Resp, Error> {
        let nonce = nonce.try_into().map_err(|_| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::NONCE_MUST_BE_32_BYTES
            ))
        })?;
        self.ask(|reply| Command::Renew { peer, nonce, reply })
            .await
    }

    pub async fn extend(
        &self,
        peer: DeviceId,
        r: v1::LockedUseExtendRequest,
    ) -> Result<Resp, Error> {
        let challenge = Box::new(Challenge::decode(&r.challenge)?);
        self.ask(|reply| Command::Extend {
            peer,
            challenge,
            signature: r.signature,
            reply,
        })
        .await
    }

    /// `muster debug unlock-probe`: the credential-free lock-screen Return
    /// with nothing armed, so the plugin cannot grant access.
    /// It shows whether Session Return reaches the authorization chain.
    pub async fn probe_unlock(&self) -> Result<String, Error> {
        let os = self.os.clone().ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::LOCKED_USE_UNSUPPORTED
            ))
        })?;
        let _write =
            self.writes.clone().try_write_owned().map_err(|_| {
                Error::Conflict(muster_agent::display!(daemon_errors::CONSOLE_BUSY))
            })?;
        let before = os.observe();
        if before.screen != muster_core::locked_use::Screen::Locked
            || before.console.is_none()
            || before.input_generation.is_none()
        {
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::PROBE_REQUIRES_KNOWN_LOCKED_CONSOLE
            )));
        }
        let started = Instant::now();
        let check = unlock_check(
            os.clone(),
            before.console,
            before.input_generation,
            started + Duration::from_secs(4),
            CancellationToken::new(),
        );
        tokio::time::timeout(Duration::from_secs(4), os.request_unlock(check))
            .await
            .map_err(|_| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::LOCK_SCREEN_PROBE_TIMED_OUT
                ))
            })?
            .map_err(|e| Error::Unavailable(e.into()))?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let after = os.observe();
        Ok(format!(
            "Session Return submitted after {} ms; screen={:?} input_before={:?} input_after={:?}; submission is not unlock evidence",
            started.elapsed().as_millis(),
            after.screen,
            before.input_generation,
            after.input_generation
        ))
    }

    /// The local updater holds this stream across the platform stop callback.
    /// A queued writer blocks new console writes while existing work drains.
    pub async fn update_lease(&self, events: muster_rpc::EventSink) -> Result<Resp, Error> {
        let _write = self
            .update_permit(events.cancelled(), MAX_TTL + Duration::from_secs(3))
            .await?;
        log::info!("Desktop update: console operations drained; replacement lease held");
        events
            .send(v1::event::Ev::DesktopUpdateReady(v1::Ack {}))
            .await
            .map_err(|e| Error::Unavailable(e.to_string().into()))?;
        events.cancelled().cancelled().await;
        log::info!("Desktop update: replacement lease released");
        Ok(Resp::Ack(v1::Ack {}))
    }

    async fn update_permit(
        &self,
        cancel: &CancellationToken,
        timeout: Duration,
    ) -> Result<OwnedRwLockWriteGuard<()>, Error> {
        // The standing unlock has no end of its own: with nobody at the Mac it
        // would refuse the update until someone touched it. Asked again while
        // waiting, because a member's lease can still be kept as one.
        let drained = async {
            let write = self.writes.clone().write_owned();
            tokio::pin!(write);
            let mut ask = tokio::time::interval(Duration::from_millis(250));
            loop {
                tokio::select! {
                    biased;
                    write = &mut write => return write,
                    _ = ask.tick() => {
                        self.end_standing("a desktop update");
                    }
                }
            }
        };
        let write = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(Error::Conflict(muster_agent::display!(daemon_errors::UPDATE_CANCELLED_BEFORE_DRAIN))),
            result = tokio::time::timeout(timeout, drained) =>
                result.map_err(|_| Error::Conflict(muster_agent::display!(daemon_errors::MAC_PROTECTION_UNFINISHED)))?,
        };
        if let Some(os) = &self.os {
            os.update_ready()
                .map_err(|e| Error::Unavailable(e.into()))?;
        }
        Ok(write)
    }

    /// The daemon is stopping: end the live lease and open no other.
    /// [`Self::finished`] waits for the end.
    pub fn shutdown(&self) {
        let current = self.current.lock().unwrap();
        self.closing
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(tx) = current.as_ref() {
            let _ = tx.try_send(Command::Shutdown);
        }
    }

    /// Waits until the lease [`Self::shutdown`] ended has relocked the
    /// console, taken its cover down and removed the watchdog's record, or
    /// until `deadline`. Returns whether it has. The daemon must stay alive
    /// and keep its plugin listener meanwhile: an owner without them cannot
    /// confirm the end and leaves the login in quarantine (ADR 0004).
    pub(crate) async fn finished(&self, deadline: Instant) -> bool {
        loop {
            let Some(lease) = self.current.lock().unwrap().clone() else {
                return true;
            };
            if Instant::now() >= deadline {
                return false;
            }
            // Again, in case the lease's mailbox was full the first time.
            let _ = lease.tx.try_send(Command::Shutdown);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Route before ordinary console-write admission, even during temporary
    /// unlock. Only the same authenticated requester and signed provider enter.
    /// Enqueue and the owner's empty-queue close share `current` as a barrier.
    pub(crate) fn wait_for_desktop_turn(
        &self,
        daemon: &Daemon,
        peer: DeviceId,
        request: &Req,
    ) -> bool {
        let active = self.current.lock().unwrap().clone();
        let Some(active) = active.filter(|a| a.desktop_turn) else {
            return false;
        };
        daemon.desktop_tasks.has_waiters()
            || !active.accepting.load(std::sync::atomic::Ordering::SeqCst)
            || !active.scope.is_some_and(|(owner, provider)| {
                owner == peer
                    && crate::handler::native_provider(daemon, request).is_ok_and(|p| provider == p)
            })
    }

    pub async fn enqueue(
        &self,
        daemon: &Arc<Daemon>,
        peer: DeviceId,
        request: Req,
        cancel: CancellationToken,
    ) -> Option<Result<Resp, Error>> {
        let receipt = ReceiptWait::new(daemon, peer, &request);
        let receipt_cancel = cancel.clone();
        let closing_same_requester = self.current.lock().unwrap().as_ref().is_some_and(|active| {
            active
                .scope
                .as_ref()
                .is_some_and(|(requester, _)| *requester == peer)
                && !active.accepting.load(std::sync::atomic::Ordering::SeqCst)
        });
        if closing_same_requester {
            // Nothing has been admitted yet. Let a normally finishing owner
            // drain, then use ordinary admission (and fresh Presence if locked).
            // Never retry an accepted operation or release a quarantined owner.
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Some(Err(Error::Conflict(muster_agent::display!(daemon_errors::OPERATION_CANCELLED_BEFORE_ADMISSION)))),
                result = tokio::time::timeout(Duration::from_secs(2), self.writes.clone().read_owned()) => {
                    drop(result);
                }
            }
        }
        let result = {
            let current = self.current.lock().unwrap();
            let active = current.as_ref()?;
            let (reply, result) = oneshot::channel();
            let admitted = (|| {
                // A standing unlock queues any member, whatever the lease
                // was first opened for (ADR 0004).
                let standing = active.standing.load(std::sync::atomic::Ordering::SeqCst);
                let owner = active
                    .scope
                    .clone()
                    .or_else(|| standing.then(|| (peer, String::new())));
                let Some((requester, provider)) = &owner else {
                    return Err(Error::Conflict(muster_agent::display!(
                        daemon_errors::LOCKED_USE_AUTHORIZES_ONE_OPERATION_ONLY
                    )));
                };
                if *requester != peer && !standing {
                    log::warn!(
                        "Locked Use enqueue rejected: foreign requester={peer} owner={requester}; operation not started"
                    );
                    return Err(Error::Conflict(muster_agent::display!(
                        daemon_errors::ANOTHER_REQUESTER_OWNS_LOCKED_USE_CONSOLE
                    )));
                }
                if !active.accepting.load(std::sync::atomic::Ordering::SeqCst) {
                    log::warn!(
                        "Locked Use enqueue rejected: owner is relocking; operation not started"
                    );
                    return Err(Error::Conflict(muster_agent::display!(
                        daemon_errors::PREVIOUS_LOCKED_USE_STILL_RELOCKING_OPERATION
                    )));
                }
                crate::handler::require_native_operation(daemon, &request)?;
                if active.manual.is_none()
                    && !standing
                    && crate::handler::native_provider(daemon, &request)? != *provider
                {
                    return Err(Error::Conflict(muster_agent::display!(
                        daemon_errors::ANOTHER_PROVIDER_OWNS_LOCKED_USE_CONSOLE
                    )));
                }
                let operation = muster_proto::locked_use::operation(&request)
                    .filter(|o| muster_proto::locked_use::turn(o).is_some())
                    .ok_or_else(|| {
                        Error::Invalid(muster_agent::display!(
                            daemon_errors::QUEUED_OPERATION_NEEDS_BOUNDS
                        ))
                    })?;
                drop(operation);
                log::info!(
                    "Locked Use reuse admission: requester={peer} manual={} standing={standing} provider={provider}",
                    active.manual.is_some()
                );
                active
                    .try_send(Command::Enqueue(Box::new(Queued {
                        peer,
                        request,
                        reply,
                        cancel,
                    })))
                    .map_err(|_| {
                        Error::Conflict(muster_agent::display!(
                            daemon_errors::LOCKED_USE_QUEUE_FULL_CLOSING_OPERATION
                        ))
                    })
            })();
            if let Err(error) = admitted {
                return Some(Err(error));
            }
            result
        };
        let result = result.await.unwrap_or_else(|_| {
            Ok(unknown_result(
                "Locked Use owner stopped before the request receipt; check before retrying".into(),
            ))
        });
        Some(match receipt {
            Some(receipt) => receipt.settle(result, receipt_cancel).await,
            None => result,
        })
    }

    pub async fn execute(
        &self,
        peer: DeviceId,
        r: v1::LockedUseExecuteRequest,
        cancel: CancellationToken,
    ) -> Result<Resp, Error> {
        let challenge = Challenge::decode(&r.challenge)?;
        let tx = self.current.lock().unwrap().clone().ok_or_else(|| {
            Error::Conflict(muster_agent::display!(
                daemon_errors::NO_LOCKED_USE_CHALLENGE
            ))
        })?;
        let receipt = tx
            .receipt
            .clone()
            .filter(|receipt| receipt.peer_matches(peer));
        let receipt_cancel = cancel.clone();
        let (reply, result) = oneshot::channel();
        tx.send(Command::Execute {
            peer,
            challenge: Box::new(challenge),
            signature: r.signature,
            reply,
            cancel,
        })
        .await
        .map_err(|_| {
            Error::Unavailable(muster_agent::display!(daemon_errors::CONSOLE_OWNER_STOPPED))
        })?;
        let result = result.await.unwrap_or_else(|_| {
            Ok(unknown_result(
                "Locked Use owner stopped before the request receipt; check before retrying".into(),
            ))
        });
        match receipt {
            Some(receipt) => receipt.settle(result, receipt_cancel).await,
            None => result,
        }
    }

    pub async fn cancel(
        &self,
        peer: DeviceId,
        bytes: &[u8],
        reason: Option<muster_core::locked_use::CancelReason>,
    ) -> Result<Resp, Error> {
        let nonce = bytes.try_into().map_err(|_| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::NONCE_MUST_BE_32_BYTES
            ))
        })?;
        let tx = self.current.lock().unwrap().clone();
        if let Some(tx) = tx {
            let _ = tx
                .send(Command::Cancel {
                    peer,
                    nonce,
                    reason,
                })
                .await;
        }
        Ok(Resp::Ack(v1::Ack {}))
    }

    #[cfg(unix)]
    pub async fn listen(self: &Arc<Self>, path: std::path::PathBuf) -> anyhow::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let Some(os) = self.os.clone() else {
            return Ok(());
        };
        if path.exists() {
            // Refuse a second daemon; never steal a live plugin endpoint.
            anyhow::ensure!(
                std::os::unix::net::UnixStream::connect(&path).is_err(),
                "plugin socket is already served"
            );
            std::fs::remove_file(&path)?;
        }
        let listener = tokio::net::UnixListener::bind(path)?;
        std::fs::set_permissions(
            listener.local_addr()?.as_pathname().unwrap(),
            std::fs::Permissions::from_mode(0o600),
        )?;
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let Some(owner) = weak.upgrade() else { break };
                let Ok(raw) = stream.into_std() else { continue };
                if !os.plugin_peer(&raw) {
                    continue;
                }
                let Ok(mut stream) = tokio::net::UnixStream::from_std(raw) else {
                    continue;
                };
                let tx = owner.current.lock().unwrap().clone();
                tokio::spawn(async move {
                    // Fixed 9-byte request: "MLU1", verb, authorization UID (BE).
                    let Some(tx) = tx else { return };
                    let mut hello = [0; 9];
                    if !matches!(
                        tokio::time::timeout(Duration::from_secs(1), stream.read_exact(&mut hello))
                            .await,
                        Ok(Ok(_))
                    ) {
                        return;
                    }
                    if &hello[..5] != b"MLU1C" {
                        return;
                    }
                    let uid = u32::from_be_bytes(hello[5..9].try_into().unwrap());
                    let (reply, result) = oneshot::channel();
                    if tx.send(Command::Consume { uid, reply }).await.is_err() {
                        return;
                    }
                    let Ok(Ok(Some(nonce))) =
                        tokio::time::timeout(Duration::from_secs(1), result).await
                    else {
                        return;
                    };
                    if stream.write_all(&nonce).await.is_err() {
                        return;
                    }
                    // The connection stays held by this exact mechanism until
                    // its terminal. EOF/timeout is ambiguous, never a denial.
                    let mut terminal = [0; 33];
                    if !matches!(
                        tokio::time::timeout(
                            Duration::from_secs(30),
                            stream.read_exact(&mut terminal)
                        )
                        .await,
                        Ok(Ok(_))
                    ) {
                        return;
                    }
                    if terminal[1..] == nonce && matches!(terminal[0], b'A' | b'D') {
                        let _ = tx
                            .send(Command::Terminal {
                                nonce,
                                allowed: terminal[0] == b'A',
                            })
                            .await;
                    }
                });
            }
        });
        Ok(())
    }
}

fn observation(
    os: &dyn LockedUseOs,
    guard: Option<&mut Box<dyn ConsoleGuard>>,
    connected: bool,
) -> Observation {
    let s = os.observe();
    // Ack fields are filled by the owner with its nonce, never caller bytes.
    let _ = guard;
    Observation {
        at: s.at,
        screen: s.screen,
        console: s.console,
        input_generation: s.input_generation,
        cover_nonce: None,
        watchdog_nonce: None,
        connected,
    }
}

// The baseline is the observation already admitted by the owner, not a new
// snapshot taken when an independently scheduled OS task eventually starts.
fn unlock_check(
    os: Arc<dyn LockedUseOs>,
    console: Option<muster_core::locked_use::Console>,
    input: Option<u64>,
    deadline: Instant,
    cancel: CancellationToken,
) -> UnlockCheck {
    Arc::new(move || {
        if cancel.is_cancelled() || Instant::now() >= deadline {
            return Err("lock-screen submission cancelled or expired".into());
        }
        let sample = os.observe();
        if console.is_none()
            || input.is_none()
            || sample.console != console
            || sample.input_generation != input
            || sample.screen != muster_core::locked_use::Screen::Locked
        {
            return Err("console, lock state or local input changed before submission".into());
        }
        if cancel.is_cancelled() || Instant::now() >= deadline {
            return Err("lock-screen submission cancelled or expired".into());
        }
        Ok(())
    })
}

// Catalog scans and AX observers can block the main Tokio executor. The
// safety owner needs its own timer driver, not just another task on that pool.
fn owner_runtime() -> Result<tokio::runtime::Runtime, Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::LOCKED_USE_OWNER_START_FAILED,
                e = e
            ))
        })
}

fn unknown_result(message: muster_agent::display_text::Text) -> Resp {
    let (message, text) = message.split();
    Resp::OpResult(v1::OpResult {
        status: v1::op_result::Status::Unknown as i32,
        message,
        text,
        ..Default::default()
    })
}
