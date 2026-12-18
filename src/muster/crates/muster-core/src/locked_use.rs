//! Admission and lifecycle for a temporary, covered console operation or provider queue.
//!
//! This module does not unlock a console. The daemon must supply fresh OS
//! observations and authenticated plugin receipts, and execute `Directive`s.
//! In particular, a requested cover is not a confirmed cover, and a successful
//! authorization callback is not an observed OS unlock. See docs/LOCKED_USE.md.

use std::time::{Duration, Instant};

use rand::RngCore;

use crate::canonical::{Reader, Writer};
use crate::{Decision, DeviceId, Error, LocalPolicy, Permission, State, TargetState, authorize};

pub const DOMAIN: &str = "MUSTER-LOCKED-USE-V1";
pub const MIN_TTL: Duration = Duration::from_secs(5);
pub const MAX_TTL: Duration = Duration::from_secs(15);
pub const MAX_OBSERVATION_AGE: Duration = Duration::from_millis(250);
/// How long the cover may go unreported while the watchdog is alive and has
/// reported no loss. The watchdog owns the cover: it checks the cover's health
/// every loop, reports a lost cover explicitly, and locks the screen itself if
/// this process disappears. A gap in its reporting is therefore not evidence
/// of an uncovered display, only of a stalled sample, and every `CoverLost`
/// recorded on the owner's Macs was such a gap: a healthy report 250-462 ms
/// old, with the owner's own poll delayed in the same tick. Treating the first
/// one as proof aborted sends that nothing was wrong with. Nothing is admitted
/// while the cover is unreported; only an unreported cover that outlasts this
/// stops the transaction.
pub const MAX_COVER_QUIET: Duration = Duration::from_millis(1_000);
/// A terminal session ends after this long without terminal input, even
/// while its requester keeps renewing it.
pub const TERMINAL_IDLE: Duration = Duration::from_secs(600);
const MAX_TURN_BYTES: usize = 128;
/// How long a cover over a console Locked Use locked again waits for the OS
/// lock screen before it comes off anyway (ADR 0544).
pub const LOCK_SCREEN_WAIT: Duration = Duration::from_secs(2);

/// Whether the cover stays on after the gate released it: Locked Use locked
/// the console again in this transaction, the console reads locked, and the
/// OS lock screen is not on the display yet. The console reports locked
/// before the lock screen is drawn; a cover removed in between shows the
/// desktop (ADR 0544). A console that reads unlocked, a transaction that
/// never locked, or a wait of [`LOCK_SCREEN_WAIT`] releases it.
pub fn cover_waits_for_lock_screen(
    relocked: bool,
    screen: Screen,
    lock_screen_shown: bool,
    waited: Duration,
) -> bool {
    relocked && screen == Screen::Locked && !lock_screen_shown && waited < LOCK_SCREEN_WAIT
}

/// OS audit-session id, not an app's session identifier. A fast-user switch or
/// logout invalidates the lease even if the numeric user id stays the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Console {
    pub uid: u32,
    pub audit_session: u32,
}

/// Immutable, target-issued challenge. Since ADR 0120 nothing signs it: the
/// requester arms it on its granted `locked.control`, and the authenticated
/// transport principal must match `requester` when the arm arrives. The
/// signature field stays in the exchange for older clients and is ignored,
/// so `signing_message()` remains for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Challenge {
    epoch: [u8; 32],
    nonce: [u8; 32],
    network: [u8; 32],
    target: DeviceId,
    requester: DeviceId,
    console: Console,
    turn: String,
    operation: [u8; 32],
    ttl_ms: u64,
}

impl Challenge {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(1)
            .fixed(&self.epoch)
            .fixed(&self.nonce)
            .fixed(&self.network)
            .fixed(&self.target.0)
            .fixed(&self.requester.0)
            .u32(self.console.uid)
            .u32(self.console.audit_session)
            .str(&self.turn)
            .fixed(&self.operation)
            .u64(self.ttl_ms);
        w.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > 512 {
            return Err(reject("challenge too large"));
        }
        let mut r = Reader::new(bytes);
        if r.u8()? != 1 {
            return Err(reject("unsupported challenge version"));
        }
        let value = Self {
            epoch: r.fixed()?,
            nonce: r.fixed()?,
            network: r.fixed()?,
            target: DeviceId(r.fixed()?),
            requester: DeviceId(r.fixed()?),
            console: Console {
                uid: r.u32()?,
                audit_session: r.u32()?,
            },
            turn: r.str()?.to_owned(),
            operation: r.fixed()?,
            ttl_ms: r.u64()?,
        };
        r.finish()?;
        validate_turn(&value.turn)?;
        validate_console(value.console)?;
        validate_ttl(Duration::from_millis(value.ttl_ms))?;
        Ok(value)
    }

    pub fn signing_message(&self) -> Vec<u8> {
        let mut message = DOMAIN.as_bytes().to_vec();
        message.push(0);
        message.extend(self.encode());
        message
    }

    pub fn console(&self) -> Console {
        self.console
    }

    pub fn nonce(&self) -> &[u8; 32] {
        &self.nonce
    }

    pub fn turn(&self) -> &str {
        &self.turn
    }

    pub fn operation(&self) -> &[u8; 32] {
        &self.operation
    }

    /// Remote app-core validates against the authenticated target and pending
    /// operation before asking the platform to sign these bytes.
    pub fn signing_message_for(
        &self,
        network: &[u8; 32],
        target: DeviceId,
        requester: DeviceId,
        turn: &str,
        operation: &[u8; 32],
    ) -> Result<Vec<u8>, Error> {
        if &self.network != network
            || self.target != target
            || self.requester != requester
            || self.turn != turn
            || &self.operation != operation
        {
            return Err(reject(
                "challenge does not describe the requested operation",
            ));
        }
        Ok(self.signing_message())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Locked,
    Unlocked,
    Unknown,
}

/// Facts from OS adapters and the daemon, never from a remote request or a
/// ViewModel. Cover/watchdog acknowledgements must belong to this nonce.
#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub at: Instant,
    pub screen: Screen,
    pub console: Option<Console>,
    pub input_generation: Option<u64>,
    pub cover_nonce: Option<[u8; 32]>,
    pub watchdog_nonce: Option<[u8; 32]>,
    pub connected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    /// Issued and waiting for the requester to arm its own challenge. The name
    /// is the protocol's; since ADR 0120 no signature is checked here.
    AwaitingSignature,
    Armed,
    Authorizing,
    AwaitingUnlock,
    Active,
    Relocking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Completed,
    Cancelled,
    Expired,
    AuthorizationChanged,
    ObservationLost,
    ConsoleChanged,
    LocalInput,
    Disconnected,
    CoverLost,
    WatchdogLost,
    UnexpectedScreenState,
    PluginDenied,
    /// A terminal session went `TERMINAL_IDLE` without input.
    Idle,
}

/// Why a requester withdrew its challenge. Diagnostic only: the target logs
/// it, and it never grants, denies or shortens anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelReason {
    /// The user cancelled on the requester.
    User,
    /// Presence (Face ID / Touch ID) failed or was cancelled.
    Authentication,
    /// The requester's own wait for the signature expired.
    Expired,
    /// Another authentication was already in progress.
    Busy,
    /// The requester app left the foreground.
    Background,
    /// The requester app is terminating.
    Terminating,
}

impl CancelReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Authentication => "authentication",
            Self::Expired => "expired",
            Self::Busy => "busy",
            Self::Background => "background",
            Self::Terminating => "terminating",
        }
    }
    /// Unknown or absent text from an older or foreign requester is `None`.
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::User,
            Self::Authentication,
            Self::Expired,
            Self::Busy,
            Self::Background,
            Self::Terminating,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == text)
    }
}

/// The adapter must keep applying LockAndKeepCovered until ReleaseCover.
/// A lock API returning success cannot acknowledge the resulting OS state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Directive {
    None,
    PrepareCoverAndWatchdog,
    WaitForUnlock,
    ReadyForAction,
    MonitorAction,
    LockAndKeepCovered(StopReason),
    ReleaseCover,
}

/// Supplied only after the authenticated plugin transaction has ended. A lost
/// socket, timeout or deactivation is *not* Denied: its result is unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginOutcome {
    Allowed,
    Denied,
}

struct Lease {
    challenge: Challenge,
    deadline: Instant,
    input_generation: u64,
    keys: Authorization,
    inspection: bool,
    /// The agent provider the operation drives; its grant is re-checked.
    /// Empty for a terminal session.
    provider: String,
    /// A terminal session: Terminal control instead of Agents, renewable
    /// while its requester signs each next window, ended by idleness.
    terminal: bool,
    device: bool,
    /// This Mac's own lease (ADR 0087): nobody signed it.
    unattended: bool,
    /// This Mac's own lease for one operation a task grant reserved (ADR
    /// 0097): nobody signed it either, and it is not an unattended one.
    scheduled: bool,
    /// The standing unlock (ADR 0511): this Mac's own device lease, kept
    /// until local input, that admits any member's operation on its own
    /// grants. Always `device` too.
    standing: bool,
    initial_screen: Screen,
    // A signed manual lease can cover an already unlocked console. This is
    // distinct from plugin consumption and carries its own relock obligation.
    covered_unlocked: bool,
    /// The renewal challenge issued and not yet signed, with its issue time.
    renewal: Option<(Challenge, Instant)>,
    last_input: Instant,
    last_observation: Instant,
    consumed: bool,
    consumed_at: Option<Instant>,
    plugin_outcome: Option<PluginOutcome>,
    saw_unlock: bool,
    action_taken: bool,
    provider_queue: Option<String>,
    relock_after: Option<Instant>,
    /// A fresh cover report carrying this lease's nonce has been observed.
    /// Until then a missing report is a cover that never came up.
    cover_seen: bool,
    /// Since when the cover has been unreported, while still required.
    cover_quiet_since: Option<Instant>,
    stop: Option<StopReason>,
}

/// One outstanding transaction per console. Not Clone/Serialize: restarting
/// creates a fresh random epoch and restores no authority. Runtime crash
/// recovery is the independent watchdog's responsibility.
pub struct Gate {
    target: DeviceId,
    epoch: [u8; 32],
    phase: Phase,
    lease: Option<Lease>,
    /// The first stop cause of the latest lease; it outlives the lease so the
    /// adapter can log why a transaction returned to Idle.
    last_stop: Option<StopReason>,
}

impl Gate {
    pub fn new(target: DeviceId) -> Result<Self, Error> {
        Ok(Self {
            target,
            epoch: random()?,
            phase: Phase::Idle,
            lease: None,
            last_stop: None,
        })
    }

    /// Why the latest transaction stopped, if it has. Diagnostic only.
    pub fn last_stop(&self) -> Option<StopReason> {
        self.last_stop
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The caller hashes the canonical *entire* operation, including provider,
    /// agent session, op_id and payload. No prompt content belongs in this type.
    /// `provider` is the agent provider of the operation's session: the
    /// requester must hold Agents for it as well as `locked.control`.
    #[allow(clippy::too_many_arguments)]
    pub fn issue(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        requester: DeviceId,
        provider: &str,
        turn: &str,
        operation: [u8; 32],
        ttl: Duration,
        now: Instant,
        observation: Observation,
    ) -> Result<Challenge, Error> {
        self.issue_with_proof(
            state,
            policy,
            requester,
            Scope::Agent {
                provider,
                inspection: false,
            },
            turn,
            operation,
            ttl,
            now,
            observation,
        )
    }

    /// Explicit host-maintained device cover, independent of Accessibility.
    #[allow(clippy::too_many_arguments)]
    pub fn issue_device(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        requester: DeviceId,
        turn: &str,
        operation: [u8; 32],
        ttl: Duration,
        now: Instant,
        observation: Observation,
    ) -> Result<Challenge, Error> {
        self.issue_with_proof(
            state,
            policy,
            requester,
            Scope::Device,
            turn,
            operation,
            ttl,
            now,
            observation,
        )
    }

    pub fn is_device(&self) -> bool {
        self.lease.as_ref().is_some_and(|l| l.device)
    }

    /// Only the explicit signed device scope, or this Mac's own standing
    /// unlock (ADR 0511), authorizes host renewal. Ordinary operations and
    /// terminals can never become persistent this way.
    pub fn maintain_device(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Result<Instant, Error> {
        if !self.is_device()
            || self.phase != Phase::Active
            || !self.lease.as_ref().unwrap().action_taken
        {
            return Err(reject("no active manual device lease"));
        }
        self.check(state, policy, now, observation, true)?;
        if observation.screen != Screen::Unlocked {
            self.stop(StopReason::UnexpectedScreenState, now);
            return Err(reject("console is locked"));
        }
        let deadline = now + MAX_TTL;
        self.lease.as_mut().unwrap().deadline = deadline;
        Ok(deadline)
    }

    /// A terminal session: the requester holds `locked.control` and Terminal
    /// control. The first window unlocks the console like any operation; it
    /// then stays Active only while the requester signs each `renewal`, and
    /// ends after `TERMINAL_IDLE` without input.
    #[allow(clippy::too_many_arguments)]
    pub fn issue_terminal(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        requester: DeviceId,
        turn: &str,
        operation: [u8; 32],
        ttl: Duration,
        now: Instant,
        observation: Observation,
    ) -> Result<Challenge, Error> {
        self.issue_with_proof(
            state,
            policy,
            requester,
            Scope::Terminal,
            turn,
            operation,
            ttl,
            now,
            observation,
        )
    }

    /// A signed read-only inspection may use an enrolled device key. The issuer
    /// must bind an inspection-only operation; this lease can never grant a queue.
    #[allow(clippy::too_many_arguments)]
    pub fn issue_inspection(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        requester: DeviceId,
        provider: &str,
        turn: &str,
        operation: [u8; 32],
        ttl: Duration,
        now: Instant,
        observation: Observation,
    ) -> Result<Challenge, Error> {
        self.issue_with_proof(
            state,
            policy,
            requester,
            Scope::Agent {
                provider,
                inspection: true,
            },
            turn,
            operation,
            ttl,
            now,
            observation,
        )
    }

    /// This Mac's own lease for one unattended operation in one provider's app
    /// (ADR 0087). Nobody signs it: `arm_unattended` admits it on this Mac's
    /// local switches alone. Every other rule is unchanged: a freshly observed
    /// locked console, one plugin consumption, an observed unlock, the cover,
    /// the watchdog, local input, the deadline and a confirmed relock. No key
    /// can arm it, and it never binds a provider queue.
    #[allow(clippy::too_many_arguments)]
    pub fn issue_unattended(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        provider: &str,
        turn: &str,
        operation: [u8; 32],
        ttl: Duration,
        now: Instant,
        observation: Observation,
    ) -> Result<Challenge, Error> {
        self.issue_with_proof(
            state,
            policy,
            self.target,
            Scope::Unattended { provider },
            turn,
            operation,
            ttl,
            now,
            observation,
        )
    }

    pub fn is_unattended(&self) -> bool {
        self.lease.as_ref().is_some_and(|l| l.unattended)
    }

    /// This Mac's own standing unlock (ADR 0511): a device lease nobody
    /// signs, admitted on this Mac's local switches alone (`allow_locked_control`
    /// and the standing unlock turned on). It keeps every other rule of a
    /// device lease: a freshly observed locked console, one plugin
    /// consumption, an observed unlock, the cover, the watchdog, and local
    /// input or any failed check ending it with a confirmed relock. Its
    /// deadline is only ever extended by `maintain_device`.
    pub fn issue_standing(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        turn: &str,
        operation: [u8; 32],
        now: Instant,
        observation: Observation,
    ) -> Result<Challenge, Error> {
        if observation.screen != Screen::Locked {
            return Err(reject("a standing unlock starts on a locked console"));
        }
        self.issue_with_proof(
            state,
            policy,
            self.target,
            Scope::Standing,
            turn,
            operation,
            MAX_TTL,
            now,
            observation,
        )
    }

    pub fn is_standing(&self) -> bool {
        self.lease.as_ref().is_some_and(|l| l.standing)
    }

    /// Arms the outstanding standing lease in place of a signature, after
    /// the same live checks `arm` makes.
    pub fn arm_standing(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Result<Directive, Error> {
        if self.phase != Phase::AwaitingSignature || !self.is_standing() {
            return Err(reject("no standing lease to arm"));
        }
        self.arm_local(state, policy, now, observation)
    }

    /// Keeps an active lease, once its own operations are done, as this
    /// Mac's standing unlock instead of relocking (ADR 0511): only with the
    /// standing unlock on, only after its own operation was taken, and never
    /// for a terminal session, which ends on its own terms. From here the lease is
    /// this Mac's own: its member's grant no longer holds it up, and any
    /// member's operation is admitted on that member's own grants.
    pub fn keep_standing(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Result<(), Error> {
        let lease = self
            .lease
            .as_ref()
            .ok_or_else(|| reject("no transaction"))?;
        if self.phase != Phase::Active
            || lease.standing
            || lease.terminal
            || !lease.action_taken
            || observation.screen != Screen::Unlocked
            || !crate::policy::StandingUnlock::active_in(policy)
        {
            return Err(reject("this lease cannot become a standing unlock"));
        }
        let keys = authorization(state, policy, self.target, self.target, Scope::Standing)?;
        let lease = self.lease.as_mut().unwrap();
        lease.standing = true;
        lease.device = true;
        lease.keys = keys;
        lease.provider_queue = None;
        lease.deadline = now + MAX_TTL;
        // A failed check stops the lease, which then relocks as before.
        self.check(state, policy, now, observation, true)
    }

    /// This Mac's own lease for one operation its task scheduler grant
    /// reserved (ADR 0097). Only a `Reservation` opens it: its provider, op_id
    /// (the turn) and digest come from the grant, so no other operation can
    /// be taken under it. Like an unattended lease it is admitted on this
    /// Mac's local switches, keeps every other Locked Use rule, can never be
    /// armed by a key and never binds a provider queue.
    pub fn issue_scheduled(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        reservation: &crate::scheduler_grant::Reservation,
        ttl: Duration,
        now: Instant,
        observation: Observation,
    ) -> Result<Challenge, Error> {
        self.issue_with_proof(
            state,
            policy,
            self.target,
            Scope::Scheduled {
                provider: reservation.provider(),
            },
            reservation.op_id(),
            reservation.digest(),
            ttl,
            now,
            observation,
        )
    }

    pub fn is_scheduled(&self) -> bool {
        self.lease.as_ref().is_some_and(|l| l.scheduled)
    }

    /// Arms the outstanding scheduled lease in place of a signature, after
    /// the same live checks `arm` makes.
    pub fn arm_scheduled(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Result<Directive, Error> {
        if self.phase != Phase::AwaitingSignature || !self.is_scheduled() {
            return Err(reject("no scheduled lease to arm"));
        }
        self.arm_local(state, policy, now, observation)
    }

    /// Arms the outstanding unattended lease in place of a signature, after
    /// the same live checks `arm` makes.
    pub fn arm_unattended(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Result<Directive, Error> {
        if self.phase != Phase::AwaitingSignature || !self.is_unattended() {
            return Err(reject("no unattended lease to arm"));
        }
        self.arm_local(state, policy, now, observation)
    }

    fn arm_local(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Result<Directive, Error> {
        self.check(state, policy, now, observation, false)?;
        if observation.screen != self.lease.as_ref().unwrap().initial_screen {
            self.stop(StopReason::UnexpectedScreenState, now);
            return Err(reject("console was unlocked outside this transaction"));
        }
        self.phase = Phase::Armed;
        Ok(Directive::PrepareCoverAndWatchdog)
    }

    #[allow(clippy::too_many_arguments)]
    fn issue_with_proof(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        requester: DeviceId,
        scope: Scope,
        turn: &str,
        operation: [u8; 32],
        ttl: Duration,
        now: Instant,
        observation: Observation,
    ) -> Result<Challenge, Error> {
        if self.phase != Phase::Idle {
            return Err(reject("another console transaction is outstanding"));
        }
        validate_turn(turn)?;
        validate_ttl(ttl)?;
        let keys = authorization(state, policy, self.target, requester, scope)?;
        let (provider, inspection, terminal, device, unattended) = match scope {
            Scope::Agent {
                provider,
                inspection,
            } => (provider, inspection, false, false, false),
            Scope::Terminal => ("", false, true, false, false),
            Scope::Device | Scope::Standing => ("", false, false, true, false),
            Scope::Unattended { provider } => (provider, false, false, false, true),
            Scope::Scheduled { provider } => (provider, false, false, false, false),
        };
        let scheduled = matches!(scope, Scope::Scheduled { .. });
        let standing = matches!(scope, Scope::Standing);
        if !fresh(now, observation.at)
            || (observation.screen != Screen::Locked
                && !(device && observation.screen == Screen::Unlocked))
        {
            return Err(reject("a freshly observed locked console is required"));
        }
        let console = observation.console.ok_or_else(|| reject("no console"))?;
        validate_console(console)?;
        let input_generation = observation
            .input_generation
            .ok_or_else(|| reject("no local input observation"))?;
        if !observation.connected {
            return Err(reject("requester is disconnected"));
        }
        let challenge = Challenge {
            epoch: self.epoch,
            nonce: random()?,
            network: state.network_id.ok_or_else(|| reject("no network"))?.0,
            target: self.target,
            requester,
            console,
            turn: turn.to_owned(),
            operation,
            ttl_ms: ttl.as_millis() as u64,
        };
        self.last_stop = None;
        self.lease = Some(Lease {
            challenge: challenge.clone(),
            deadline: now + ttl,
            input_generation,
            keys,
            inspection,
            provider: provider.to_owned(),
            terminal,
            device,
            unattended,
            scheduled,
            standing,
            initial_screen: observation.screen,
            covered_unlocked: false,
            renewal: None,
            last_input: now,
            last_observation: observation.at,
            consumed: false,
            consumed_at: None,
            plugin_outcome: None,
            saw_unlock: false,
            action_taken: false,
            provider_queue: None,
            relock_after: None,
            cover_seen: false,
            cover_quiet_since: None,
            stop: None,
        });
        self.phase = Phase::AwaitingSignature;
        Ok(challenge)
    }

    /// Select the provider queue scope while issuing, before anyone signs.
    /// The issuer must include this exact scope in the operation digest that
    /// the requester independently validates. It cannot widen an armed lease.
    pub fn bind_provider_queue(&mut self, provider: &str) -> Result<(), Error> {
        if self.phase != Phase::AwaitingSignature || crate::apps::app(provider).is_none() {
            return Err(reject("invalid provider queue scope or already armed"));
        }
        let lease = self.lease.as_mut().ok_or_else(|| reject("no challenge"))?;
        if lease.inspection || lease.terminal || lease.device || lease.unattended || lease.scheduled
        {
            return Err(reject(
                "read-only inspection cannot authorize a provider queue",
            ));
        }
        if lease.provider != provider {
            return Err(reject("queue scope differs from the authorized provider"));
        }
        if lease.provider_queue.is_some() {
            return Err(reject("provider queue scope already bound"));
        }
        lease.provider_queue = Some(provider.to_owned());
        Ok(())
    }

    /// Verifies possession of an enrolled operation key and the live transport
    /// principal. A replay from a different connection/device/target cannot arm
    /// this gate. All signed fields must match the target's outstanding nonce.
    #[allow(clippy::too_many_arguments)]
    pub fn arm(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        requester: DeviceId,
        challenge: &Challenge,
        signature: &[u8],
        now: Instant,
        observation: Observation,
    ) -> Result<Directive, Error> {
        let lease = self.lease.as_ref().ok_or_else(|| reject("no challenge"))?;
        if self.phase != Phase::AwaitingSignature
            || lease.challenge != *challenge
            || requester != challenge.requester
        {
            return Err(reject("challenge or principal mismatch"));
        }
        if signature.len() > 80 {
            return Err(reject("signature too large"));
        }
        // ADR 0120: a remote member's `locked.control` is the authorization,
        // and the challenge and requester checked above bind this step to one
        // request. This Mac's own leases keep their separate admission paths:
        // `arm_unattended` and `arm_scheduled` are the only ways in, and they
        // used to be protected by a signature check that no longer runs here.
        if lease.keys == Authorization::OwnMachine {
            return Err(reject("this Mac's own lease is not armed by a requester"));
        }
        self.check(state, policy, now, observation, false)?;
        if observation.screen != self.lease.as_ref().unwrap().initial_screen {
            self.stop(StopReason::UnexpectedScreenState, now);
            return Err(reject("console was unlocked outside this transaction"));
        }
        self.phase = Phase::Armed;
        Ok(Directive::PrepareCoverAndWatchdog)
    }

    /// Called only for an authenticated OS plugin invocation after validating
    /// its peer credentials/code identity and its authorization context. The
    /// nonce is burned before the adapter may return Allow. &mut serializes
    /// competing invocations; the daemon must hold the gate under one lock.
    #[allow(clippy::too_many_arguments)]
    pub fn consume(
        &mut self,
        nonce: &[u8; 32],
        console: Console,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Result<(), Error> {
        let lease = self.lease.as_ref().ok_or_else(|| reject("no challenge"))?;
        if self.phase != Phase::Armed
            || &lease.challenge.nonce != nonce
            || lease.challenge.console != console
        {
            return Err(reject("plugin invocation does not match armed challenge"));
        }
        self.check(state, policy, now, observation, true)?;
        if observation.screen != Screen::Locked {
            self.stop(StopReason::UnexpectedScreenState, now);
            return Err(reject("console is already unlocked"));
        }
        self.lease.as_mut().unwrap().consumed = true;
        self.lease.as_mut().unwrap().consumed_at = Some(now);
        self.phase = Phase::Authorizing;
        Ok(())
    }

    /// Correlates the exact plugin transaction, including a late receipt while
    /// relocking. Failure/timeout never silently returns the gate to Idle.
    pub fn plugin_finished(
        &mut self,
        nonce: &[u8; 32],
        outcome: PluginOutcome,
        now: Instant,
    ) -> Result<(), Error> {
        let lease = self
            .lease
            .as_mut()
            .ok_or_else(|| reject("no transaction"))?;
        if !lease.consumed
            || &lease.challenge.nonce != nonce
            || lease.plugin_outcome.is_some()
            || now < lease.last_observation
        {
            return Err(reject("unexpected or duplicate plugin terminal"));
        }
        lease.plugin_outcome = Some(outcome);
        // A prior locked observation cannot prove cleanup of this terminal.
        lease.relock_after = Some(now);
        if self.phase == Phase::Relocking {
            return Ok(());
        }
        if outcome == PluginOutcome::Denied {
            self.stop(StopReason::PluginDenied, now);
        } else if now >= lease.deadline {
            self.stop(StopReason::Expired, now);
        } else {
            self.phase = Phase::AwaitingUnlock;
        }
        Ok(())
    }

    /// Historical OS evidence from this transaction's private watchdog pipe.
    /// This can settle cleanup, but never authorizes an action or substitutes
    /// for a fresh live observation. The watchdog may see and relock an unlock
    /// between two owner polls.
    pub fn witnessed_unlock(
        &mut self,
        nonce: &[u8; 32],
        observed: Observation,
        now: Instant,
    ) -> Result<(), Error> {
        let lease = self
            .lease
            .as_mut()
            .ok_or_else(|| reject("no transaction"))?;
        if nonce != lease.challenge.nonce()
            || observed.console != Some(lease.challenge.console())
            || observed.input_generation != Some(lease.input_generation)
            || observed.screen != Screen::Unlocked
            || observed.at > now
            || !lease.consumed_at.is_some_and(|at| observed.at >= at)
        {
            return Err(reject("invalid watchdog unlock witness"));
        }
        lease.saw_unlock = true;
        lease.relock_after = Some(
            lease
                .relock_after
                .map_or(observed.at, |at| at.max(observed.at)),
        );
        Ok(())
    }

    /// Poll with fresh observations, and immediately before every OS mutation.
    /// The watchdog must independently lock on loss of this polling process.
    pub fn poll(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Directive {
        if self.phase == Phase::Idle {
            return Directive::None;
        }
        if self.phase != Phase::Relocking {
            let require_cover = matches!(
                self.phase,
                Phase::Authorizing | Phase::AwaitingUnlock | Phase::Active
            );
            let _ = self.check(state, policy, now, observation, require_cover);
        }
        if self.phase == Phase::Armed
            && self
                .lease
                .as_ref()
                .is_some_and(|l| l.device && l.initial_screen == Screen::Unlocked)
            && observation.screen == Screen::Unlocked
            && observation.cover_nonce == self.lease.as_ref().map(|l| l.challenge.nonce)
            && observation.watchdog_nonce == self.lease.as_ref().map(|l| l.challenge.nonce)
            && self.check(state, policy, now, observation, true).is_ok()
        {
            self.lease.as_mut().unwrap().covered_unlocked = true;
            self.phase = Phase::Active;
        }
        let lease = self.lease.as_mut().unwrap();
        let fresh_sample = fresh(now, observation.at)
            && observation.at >= lease.last_observation
            && observation.console == Some(lease.challenge.console);
        if fresh_sample {
            lease.last_observation = observation.at;
            if lease.consumed && observation.screen == Screen::Unlocked {
                lease.saw_unlock = true;
                if self.phase == Phase::Relocking {
                    lease.relock_after = Some(observation.at);
                }
            }
        }
        if self.phase == Phase::Relocking {
            // Until consume succeeds there is no OS authorization in flight.
            // An unsigned challenge must never force a locally unlocked user
            // back to the lock screen. Withdraw and remove only our own cover.
            if !lease.consumed && !lease.covered_unlocked {
                self.lease = None;
                self.phase = Phase::Idle;
                return Directive::ReleaseCover;
            }
            // A consumed Allow can land *after* cancellation or a locked
            // sample. Require its terminal, an observed unlock, then a newer
            // locked sample; otherwise keep trying to lock under the cover.
            let settled = lease.covered_unlocked
                || !lease.consumed
                || lease.plugin_outcome == Some(PluginOutcome::Denied)
                || (lease.plugin_outcome == Some(PluginOutcome::Allowed) && lease.saw_unlock);
            if settled
                && fresh_sample
                && observation.screen == Screen::Locked
                && lease
                    .relock_after
                    .is_some_and(|after| observation.at > after)
            {
                self.lease = None;
                self.phase = Phase::Idle;
                return Directive::ReleaseCover;
            }
            return Directive::LockAndKeepCovered(lease.stop.unwrap());
        }
        if self.phase == Phase::AwaitingUnlock
            && observation.screen == Screen::Unlocked
            && lease
                .relock_after
                .is_some_and(|terminal| observation.at > terminal)
        {
            self.phase = Phase::Active;
        } else if (self.phase == Phase::Active && observation.screen != Screen::Unlocked)
            || (matches!(self.phase, Phase::AwaitingSignature | Phase::Armed)
                && observation.screen != lease.initial_screen)
        {
            let relock_required = lease.consumed || lease.covered_unlocked;
            self.stop(StopReason::UnexpectedScreenState, now);
            if !relock_required {
                self.lease = None;
                self.phase = Phase::Idle;
                return Directive::ReleaseCover;
            }
            return Directive::LockAndKeepCovered(StopReason::UnexpectedScreenState);
        }
        // While the cover is unreported nothing new is admitted: no operation
        // starts, no queued operation is dispatched, and an interrupt waits.
        // Work already in flight continues under the watchdog, which locks the
        // screen itself the moment the cover is actually lost.
        let quiet = self.cover_quiet();
        match self.phase {
            Phase::Active if quiet => Directive::WaitForUnlock,
            Phase::Active if self.lease.as_ref().unwrap().action_taken => Directive::MonitorAction,
            Phase::Active => Directive::ReadyForAction,
            Phase::Armed => Directive::PrepareCoverAndWatchdog,
            Phase::Authorizing | Phase::AwaitingUnlock => Directive::WaitForUnlock,
            _ => Directive::None,
        }
    }

    /// Single-use admission for the bound operation. A transport retry must
    /// use the operation ledger, not execute again under the same grant.
    #[allow(clippy::too_many_arguments)]
    pub fn take_action(
        &mut self,
        requester: DeviceId,
        turn: &str,
        operation: &[u8; 32],
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Result<(), Error> {
        let lease = self
            .lease
            .as_ref()
            .ok_or_else(|| reject("no transaction"))?;
        if lease.action_taken
            || lease.challenge.requester != requester
            || lease.challenge.turn != turn
            || &lease.challenge.operation != operation
        {
            return Err(reject("operation mismatch or already executed"));
        }
        if self.poll(state, policy, now, observation) != Directive::ReadyForAction {
            return Err(reject("console operation is not admitted"));
        }
        self.lease.as_mut().unwrap().action_taken = true;
        Ok(())
    }

    /// Admit another independently ledgered operation inside a signed provider
    /// scope. The transport peer, live policy, cover and original deadline still
    /// apply. This never renews the lease or admits another provider.
    pub fn take_queued_action(
        &mut self,
        requester: DeviceId,
        provider: &str,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        observation: Observation,
    ) -> Result<(), Error> {
        let lease = self
            .lease
            .as_ref()
            .ok_or_else(|| reject("no transaction"))?;
        // A standing unlock is this Mac's own: any member may queue on its
        // own grants, which are checked below (ADR 0511).
        if (lease.challenge.requester != requester && !lease.standing)
            || !lease.action_taken
            || (!lease.device && lease.provider_queue.as_deref() != Some(provider))
        {
            return Err(reject("requester or provider queue scope mismatch"));
        }
        if self.poll(state, policy, now, observation) != Directive::MonitorAction {
            return Err(reject("provider queue is no longer active"));
        }
        authorization(
            state,
            policy,
            self.target,
            requester,
            Scope::Agent {
                provider,
                inspection: false,
            },
        )?;
        Ok(())
    }

    /// A terminal session's next window: a fresh nonce bound to the same
    /// requester, console, turn and operation, signed like the first. Only
    /// while Active; it replaces a renewal not yet signed and extends nothing
    /// by itself.
    pub fn renewal(&mut self, requester: DeviceId, now: Instant) -> Result<Challenge, Error> {
        let lease = self
            .lease
            .as_mut()
            .ok_or_else(|| reject("no transaction"))?;
        if !lease.terminal
            || self.phase != Phase::Active
            || lease.challenge.requester != requester
            || lease.stop.is_some()
            || now >= lease.deadline
        {
            return Err(reject("no active terminal session for this requester"));
        }
        let challenge = Challenge {
            nonce: random()?,
            ttl_ms: MAX_TTL.as_millis() as u64,
            ..lease.challenge.clone()
        };
        lease.renewal = Some((challenge.clone(), now));
        Ok(challenge)
    }

    /// Extends a terminal session to the signed renewal's own deadline (its
    /// issue time plus its TTL), never further, after the same live checks
    /// as an action: membership, grants, console, local input, cover and
    /// watchdog. Returns the new deadline.
    #[allow(clippy::too_many_arguments)]
    pub fn renew(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        requester: DeviceId,
        challenge: &Challenge,
        signature: &[u8],
        now: Instant,
        observation: Observation,
    ) -> Result<Instant, Error> {
        let lease = self
            .lease
            .as_ref()
            .ok_or_else(|| reject("no transaction"))?;
        let Some((pending, issued)) = lease.renewal.clone() else {
            return Err(reject("no renewal outstanding"));
        };
        if self.phase != Phase::Active || pending != *challenge || requester != challenge.requester
        {
            return Err(reject("renewal or principal mismatch"));
        }
        if signature.len() > 80 {
            return Err(reject("signature too large"));
        }
        // ADR 0120: the renewal is bound by its own outstanding challenge.
        if lease.keys == Authorization::OwnMachine {
            return Err(reject("this Mac's own lease is not renewed by a requester"));
        }
        self.check(state, policy, now, observation, true)?;
        if observation.screen != Screen::Unlocked {
            self.stop(StopReason::UnexpectedScreenState, now);
            return Err(reject("console is no longer unlocked"));
        }
        let lease = self.lease.as_mut().unwrap();
        lease.renewal = None;
        lease.deadline = lease
            .deadline
            .max(issued + Duration::from_millis(challenge.ttl_ms));
        Ok(lease.deadline)
    }

    /// Whether the newest observation carried no fresh cover report. The
    /// transaction is held, not stopped, for `MAX_COVER_QUIET`.
    pub fn cover_quiet(&self) -> bool {
        self.lease
            .as_ref()
            .is_some_and(|lease| lease.cover_quiet_since.is_some())
    }

    /// Terminal input from the session's requester: it keeps the session
    /// from going idle. Nothing else does.
    pub fn note_input(&mut self, requester: DeviceId, now: Instant) {
        if let Some(lease) = self.lease.as_mut()
            && lease.terminal
            && lease.challenge.requester == requester
            && lease.stop.is_none()
        {
            lease.last_input = lease.last_input.max(now);
        }
    }

    /// Called on completion, cancellation, socket loss, or adapter failure.
    /// Cleanup retains the first cause and cannot extend the deadline.
    pub fn stop(&mut self, reason: StopReason, now: Instant) -> Directive {
        let Some(lease) = self.lease.as_mut() else {
            return Directive::None;
        };
        if lease.stop.is_none() {
            lease.stop = Some(reason);
            lease.relock_after = Some(now);
            self.last_stop = Some(reason);
        }
        self.phase = Phase::Relocking;
        Directive::LockAndKeepCovered(lease.stop.unwrap())
    }

    fn check(
        &mut self,
        state: &State,
        policy: &LocalPolicy,
        now: Instant,
        o: Observation,
        require_cover: bool,
    ) -> Result<(), Error> {
        let lease = self.lease.as_mut().unwrap();
        let scope = if lease.standing {
            Scope::Standing
        } else if lease.device {
            Scope::Device
        } else if lease.terminal {
            Scope::Terminal
        } else if lease.unattended {
            Scope::Unattended {
                provider: &lease.provider,
            }
        } else if lease.scheduled {
            Scope::Scheduled {
                provider: &lease.provider,
            }
        } else {
            Scope::Agent {
                provider: &lease.provider,
                inspection: lease.inspection,
            }
        };
        // A cover report that is merely older than one observation window is
        // not a lost cover. Record how long it has been quiet and keep the
        // transaction while a live watchdog reports no loss; `cover_quiet`
        // withholds every admission meanwhile.
        let cover_quiet_too_long = if !require_cover {
            lease.cover_quiet_since = None;
            false
        } else if o.cover_nonce == Some(lease.challenge.nonce) {
            lease.cover_seen = true;
            lease.cover_quiet_since = None;
            false
        } else {
            let since = *lease.cover_quiet_since.get_or_insert(now);
            !lease.cover_seen || now.saturating_duration_since(since) >= MAX_COVER_QUIET
        };
        let reason = if now >= lease.deadline {
            Some(StopReason::Expired)
        } else if lease.terminal && now >= lease.last_input + TERMINAL_IDLE {
            Some(StopReason::Idle)
        } else if state.network_id.map(|id| id.0) != Some(lease.challenge.network)
            || authorization(state, policy, self.target, lease.challenge.requester, scope)
                .map_or(true, |keys| keys != lease.keys)
        {
            Some(StopReason::AuthorizationChanged)
        } else if !fresh(now, o.at)
            || o.at < lease.last_observation
            || o.screen == Screen::Unknown
            || o.input_generation.is_none()
        {
            Some(StopReason::ObservationLost)
        } else if o.console != Some(lease.challenge.console) {
            Some(StopReason::ConsoleChanged)
        } else if o.input_generation != Some(lease.input_generation) {
            Some(StopReason::LocalInput)
        } else if !o.connected {
            Some(StopReason::Disconnected)
        } else if require_cover && o.watchdog_nonce != Some(lease.challenge.nonce) {
            // The watchdog process is the cover's owner and witness. Losing it
            // is a real loss, and it is checked before a quiet cover so the
            // tolerance below can never apply without a live witness.
            Some(StopReason::WatchdogLost)
        } else if require_cover && cover_quiet_too_long {
            Some(StopReason::CoverLost)
        } else {
            None
        };
        if let Some(reason) = reason {
            self.stop(reason, now);
            Err(reject("console lease no longer valid"))
        } else {
            lease.last_observation = o.at;
            Ok(())
        }
    }
}

/// What authorizes a lease, re-derived on every gate tick so that losing it
/// stops a live transaction (ADR 0120).
#[derive(Clone, PartialEq, Eq)]
enum Authorization {
    /// A remote member's `locked.control`, granted by the network admin when
    /// the device joined. No per-operation signature: that grant is the
    /// decision, and the requesting device has already authenticated its own
    /// user. The challenge still binds the operation to one request and one
    /// principal.
    Scope,
    /// This Mac's own lease (ADR 0087, ADR 0097). There is no requester to
    /// authorize, and its own admission path is the only way in.
    OwnMachine,
}

/// What a lease authorizes beyond `locked.control`.
#[derive(Clone, Copy)]
enum Scope<'a> {
    /// Agents control for one provider's session; `inspection` reads only.
    Agent {
        provider: &'a str,
        inspection: bool,
    },
    /// Terminal control: a session kept unlocked for one terminal.
    Terminal,
    Device,
    /// This Mac's own unattended operation in one provider's app.
    Unattended {
        provider: &'a str,
    },
    /// This Mac's own operation reserved by its task scheduler grant.
    Scheduled {
        provider: &'a str,
    },
    /// This Mac's own standing unlock (ADR 0511).
    Standing,
}

fn authorization(
    state: &State,
    policy: &LocalPolicy,
    target: DeviceId,
    requester: DeviceId,
    scope: Scope,
) -> Result<Authorization, Error> {
    if let Scope::Unattended { provider } | Scope::Scheduled { provider } = scope {
        return unattended(state, policy, target, requester, provider);
    }
    if let Scope::Standing = scope {
        return standing(state, policy, target, requester);
    }
    if target == requester || state.active(&target).is_none() {
        return Err(reject("target is not an active remote member"));
    }
    let locked = TargetState {
        locked: true,
        ..TargetState::default()
    };
    // A read-only inspection answers to the same grant as a write: ADR 0120
    // removed the separate key rule that distinguished them.
    let control = match scope {
        Scope::Agent { provider, .. } => Some(Permission::Agent {
            provider: Some(provider.to_owned()),
            control: true,
        }),
        Scope::Terminal => Some(Permission::Terminal { control: true }),
        Scope::Device | Scope::Unattended { .. } | Scope::Scheduled { .. } | Scope::Standing => {
            None
        }
    };
    if !authorize(
        state,
        &requester,
        &Permission::LockedControl,
        policy,
        &locked,
    )
    .is_allow()
        || control.as_ref().is_some_and(|control| {
            authorize(state, &requester, control, policy, &locked) != Decision::Allow
        })
    {
        return Err(reject(match scope {
            Scope::Agent { .. } => "locked.control and Agents for this provider are required",
            Scope::Terminal => "locked.control and Terminal control are required",
            Scope::Device
            | Scope::Unattended { .. }
            | Scope::Scheduled { .. }
            | Scope::Standing => "locked.control is required",
        }));
    }
    // ADR 0120: no enrolled key is looked up. The admin granted the scope when
    // this member joined, and that grant is re-checked on every gate tick.
    state
        .active(&requester)
        .ok_or_else(|| reject("inactive requester"))?;
    Ok(Authorization::Scope)
}

/// An unattended lease has no requester to authorize: only this Mac, while
/// it is an active member, allows Locked Use and offers agents, and lets the
/// controller drive this provider's app. No key is enrolled for it.
fn unattended(
    state: &State,
    policy: &LocalPolicy,
    target: DeviceId,
    requester: DeviceId,
    provider: &str,
) -> Result<Authorization, Error> {
    if requester != target || state.active(&target).is_none() {
        return Err(reject(
            "an unattended lease belongs to this active Mac alone",
        ));
    }
    let app = crate::apps::app(provider).ok_or_else(|| reject("unknown provider app"))?;
    if !policy.allow_locked_control || !policy.offer_agent || !policy.allows_app(app.bundle_id) {
        return Err(reject(
            "this Mac does not allow unattended Locked Use of this app",
        ));
    }
    Ok(Authorization::OwnMachine)
}

/// A standing unlock has no requester to authorize: only this Mac, while it
/// is an active member, allows Locked Use and has the standing unlock on.
/// A lease kept standing after a member's operation is checked the same way.
fn standing(
    state: &State,
    policy: &LocalPolicy,
    target: DeviceId,
    requester: DeviceId,
) -> Result<Authorization, Error> {
    if state.active(&target).is_none()
        || (requester != target && state.active(&requester).is_none())
    {
        return Err(reject("a standing unlock belongs to this active Mac"));
    }
    if !crate::policy::StandingUnlock::active_in(policy) {
        return Err(reject("this Mac does not keep a standing unlock"));
    }
    Ok(Authorization::OwnMachine)
}

fn random() -> Result<[u8; 32], Error> {
    let mut value = [0; 32];
    rand::rngs::OsRng
        .try_fill_bytes(&mut value)
        .map_err(|_| reject("OS random source unavailable"))?;
    Ok(value)
}

fn fresh(now: Instant, at: Instant) -> bool {
    now.checked_duration_since(at)
        .is_some_and(|age| age <= MAX_OBSERVATION_AGE)
}

fn validate_turn(turn: &str) -> Result<(), Error> {
    if turn.is_empty()
        || turn.len() > MAX_TURN_BYTES
        || !turn
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
    {
        return Err(reject("invalid turn id"));
    }
    Ok(())
}

fn validate_console(console: Console) -> Result<(), Error> {
    if console.uid == 0 || console.audit_session == 0 || console.audit_session == u32::MAX {
        return Err(reject("invalid console identity"));
    }
    Ok(())
}

fn validate_ttl(ttl: Duration) -> Result<(), Error> {
    if !(MIN_TTL..=MAX_TTL).contains(&ttl) || ttl.subsec_nanos() % 1_000_000 != 0 {
        return Err(reject("TTL must be 5000..15000 whole milliseconds"));
    }
    Ok(())
}

fn reject(message: &str) -> Error {
    Error::Rejected(format!("locked use: {message}"))
}
