//! The desk engine (ADR 0017): one task that owns this Mac's seat, its
//! replica of the desk document, the input adapter and every `desk.v1` link
//! (desk-and-displays §4.2, §4.6, §5.4, §5.5).
//!
//! **Links.** Between two Macs there are two links, one per direction, each
//! opened by its source. On a link this Mac is either the target (`In`: the
//! peer opened it) or the source (`Out`). Each side sends its `Inventory`
//! after every `Hello`, the target its `Status`, and the side with the older
//! stamps receives the `DeskDoc`. One inbound slot per peer, keyed by
//! `link_nonce`: a new control `Hello` ends the old slot's admission first.
//!
//! **Admission.** The seat ([`Seat`]) answers each `Enter` on its link with
//! the facts of [`super::policy`]; an `Admit` opens the visitor's stream in
//! the target engine, which validates and injects its input through the
//! adapter ([`Adapter`]): in this task for the fake adapter, on the engine
//! thread for the macOS one (ADR 0017). Silence, a heartbeat of another
//! generation, a `Leave`, a `ReleaseAll`, a lost link or a revoke ends it,
//! and everything injected for the visitor is released. This Mac's session
//! (sleep, lock, console, screens, displays) comes from the session signals
//! and the adapter's displays ([`super::session`]).
//!
//! **Source.** This Mac's own keyboard and pointer (ADR 0017, S9 part 3).
//! The input adapter's source engine routes them over a view of the desk
//! this engine gives it ([`super::capture`]) and crosses at once; this
//! engine holds the protocol side (§5.4): the first event for another Mac
//! sends its `Enter` and waits at the edge with the events that follow
//! ([`Pending`]) until the `Admit`, which flushes them under the target's
//! generation; a `Release` from the source engine sends `ReleaseAll` and
//! `Leave`. Every exit this engine decides (a refusal, the `Enter` timeout
//! of 2 × RTT within 300 ms to 1 s, a revoke, silence, a lost link, a
//! stop) recalls the source engine from that Mac, and a refused or
//! unanswered Mac, or one whose link was lost under the crossing, is a wall
//! for a while: a push stops at its edge and never skips past it (§4.6
//! step 5). A late `Admit` is answered with `ReleaseAll` + `Leave`.
//! Whether capture is armed
//! follows the sharing policy ([`Sharing`]): the owner's switch, the run,
//! this Mac's availability and displays, its escapes (the chord stops the
//! run; the third interruption within 60 s turns sharing off, R87). The
//! test handle can still enter a Mac, send and leave on its own.
//!
//! **Sharing (ADR 0017).** The engine publishes whom this Mac shares
//! keyboard and mouse with, for the update deferral.
//!
//! **Document.** The replica merges each `DeskDoc` from a Mac this Mac holds
//! an entry for, publishes local writes (a re-arrange, an Apply, the chord,
//! Resume) to every link, and is persisted in kv `desk.doc` with the other
//! Macs' inventories, so a restarted daemon starts from the last document
//! (§5.9, §9). `Invite`s go out after an Add and are kept pending here,
//! granting nothing (§6.5).
//!
//! **Clipboard.** [`Clipboard`] (ADR 0017) runs the pasteboard helper and
//! the clip streams; the engine gives it each peer's [`Route`] (the
//! sender's gate) and [`FenceFacts`] (the receiver's), lets the helper read
//! copies only while some route allows one, ends every transfer when the
//! run stops or changes epoch, and binds clip streams to their control link
//! as it binds input streams.
//!
//! **Lanes (ADR 0017).** Every link has a carrier: PeerLink, or a desk lane
//! bound to one interface ([`super::binding`]). The engine tells muster-net
//! which Macs it wants lanes to and what it learned, follows the lanes'
//! events, dials each link over the carrier the pair needs, refuses a
//! control link over PeerLink when the pair is bound to a lane
//! (`INTERFACE_DOWN`), resets an input or clip stream on another carrier
//! than its link's, and moves a pair's idle links onto its Thunderbolt lane.
//! When a lane goes down its links close: the source comes home with
//! `INTERFACE_DOWN`, the target releases everything, and a bound pair waits
//! for its lane without using attempts.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use muster_core::DeviceId;
use muster_desk::admission::{
    Answer, Availability, EndCause, Ended, Enter, Facts, LocalUse, Occupancy, Path, Reason, Screen,
    Seat, SeatStatus,
};
use muster_desk::admission::{Conditions, Granted};
use muster_desk::arrange::Side;
use muster_desk::clipboard::{SendGate, helper_wanted};
use muster_desk::doc::InventoryPanel;
use muster_desk::doc::{AppliedTile, DocError, InventoryMerge, LayoutMerge, Stored};
use muster_desk::event::{DeskBody, DeskEvent, DeskPoint, Epoch, SourceTime};
use muster_desk::policy::{
    MacState, Member, PauseReason, ReadinessState, Sharing, SharingCommand, Suspension,
};
use muster_desk::rate::Enqueued;
use muster_desk::run::{RunError, RunMerge, RunReason, Transition, mint_epoch};
use muster_desk::shim::{Access, InputPermissions};
use muster_desk::source::{Escape, EscapeKind};
use muster_desk::validate::Gates;
use muster_desk::wire::{self, Features, Incoming, ProtocolErrors, Rights, StreamRole};
use muster_desk::{
    Delivery, DeskDoc, Inventory, Outgoing, Panel, Refusal, ReleaseTrigger, Replica, Stamp, Tile,
    Topology,
};
use muster_net::lane::{
    LaneBinding, LaneEvent, LaneInfo, LaneInterface, LaneKind, LaneState, LaneStatus, LaneWants,
    PeerWant,
};
use muster_proto::desk::v1 as proto;
use muster_proto::desk::v1::frame::F;
use muster_proto::v1;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use super::adapter::{self, Adapter, Messages};
use super::binding::{self, Carrier, Marks, Need, Via};
use super::capture::{self, CaptureAck, CaptureView, Holds, LocalSample, PeerFacts, Pending};
use super::clip::{ClipEvent, Clipboard, FenceFacts, Launcher, Route};
use super::diagnostics::{self, Crossing, Diagnostics, Direction};
use super::policy;
use super::service::{
    self, Adverts, CLOSE_CODE, CaptureSnapshot, Command, DeskSnapshot, EngineStatus, Event,
    Failure, InputOutbox, Lost, Outbox, PARK, PROTOCOL_CODE, PeerView, Pushed, SourceView, Stream,
    UNBOUND_CODE,
};
use super::session::Feed;
use super::store::{DeskStore, Invite, StoredDoc};
use crate::{Daemon, Error};

/// A visitor whose input this Mac has not seen for this long no longer
/// holds back an unattended update (desk-and-displays §5.5).
const OCCUPANT_IDLE: Duration = Duration::from_secs(5 * 60);
/// The engine's tick.
const TICK: Duration = Duration::from_millis(50);
/// How long a placement asked for here is watched after it is written
/// ([`PendingPlace`]).
const PLACE_GUARD: Duration = Duration::from_secs(2);
/// Heartbeats while admitted and idle. The source pauses while entering (§4.6).
const HEARTBEAT_BUSY: Duration = Duration::from_millis(250);
const HEARTBEAT_IDLE: Duration = Duration::from_secs(1);
/// The source returns Home after this much silence while it sends or
/// points. An `Enter` waits for its own timeout instead; one that times out
/// on a link silent this long counts as a lost link (ADR 0017).
const SOURCE_SILENCE: Duration = Duration::from_secs(1);
/// Either side closes a link after this much silence.
const LINK_SILENCE: Duration = Duration::from_secs(3);
/// The `Enter` timeout is twice the link's RTT, at least this...
const ENTER_TIMEOUT: Duration = Duration::from_millis(300);
/// ... and at most this, so an unanswered `Enter` on a slow path still ends
/// before the source's silence rules would (ADR 0017).
const ENTER_TIMEOUT_MAX: Duration = Duration::from_secs(1);
/// `Enter` per peer per second (§4.7).
const ENTERS_PER_SECOND: usize = 20;
/// Retired inbound nonces kept per peer, to close their streams at once.
const RETIRED: usize = 8;
/// Parked input streams per peer.
const PARKED: usize = 4;
/// `Invite` per peer (§4.7).
const INVITE_EVERY: Duration = Duration::from_secs(60);
/// `Inventory` and `DeskDoc` application per peer (§4.7).
const APPLY_EVERY: Duration = Duration::from_millis(100);
/// At most this many recalls are kept for the snapshot.
const RECALLS_KEPT: usize = 32;
/// The `stopped_reason` of sharing turned off by the third interruption
/// within 60 s (R87, desk-and-displays §5.9).
const INTERRUPTED_REASON: &str = "interrupted";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    /// The peer's link: this Mac is its target.
    In,
    /// This Mac's link: this Mac is its source.
    Out,
}

impl Dir {
    fn direction(self) -> Direction {
        match self {
            Dir::In => Direction::Inbound,
            Dir::Out => Direction::Outbound,
        }
    }
}

fn follows(daemon: &Daemon, peer: DeviceId) -> bool {
    let policy = daemon.policy().read().unwrap();
    policy.desk.follow_desk_locks && policy.desk.lock_source == Some(peer)
}

fn consume_lock(offered: &mut u64, received: u64) -> bool {
    if received == 0 || *offered != received {
        return false;
    }
    *offered = 0;
    true
}

struct Link {
    peer: DeviceId,
    dir: Dir,
    nonce: u64,
    /// The connection its control stream runs on; its input and clip
    /// streams must come on the same one (ADR 0017).
    carrier: Carrier,
    /// What the peer declared in its `Hello` on this link (§4.1).
    features: Features,
    // Outbound: challenge advertised by the receiver. Inbound: our offer.
    lock_token: u64,
    control: Arc<Outbox>,
    tasks: Vec<AbortHandle>,
    /// The bound input stream of an inbound link: its reader, and its send
    /// half, kept open while bound.
    input_in: Option<(AbortHandle, quinn::SendStream)>,
    /// The input outbox of an outbound link.
    input_out: Option<Arc<InputOutbox>>,
    heard: Instant,
    heartbeat_sent: Instant,
    heartbeat_seq: u64,
    sent: VecDeque<(u64, Instant)>,
    /// The peer's last heartbeat `seq`, echoed in this Mac's next one, and
    /// when it arrived: the echo carries how long it was held here.
    peer_seq: u64,
    peer_seq_at: Option<Instant>,
    /// The last round trip with the peer's hold left out (ADR 0017).
    rtt: Option<Duration>,
    /// The last round trip from a peer older than archived ADR 0449, which does not
    /// say how long it held the echo: up to a heartbeat interval too long.
    /// It only sets the `Enter` timeout, which before archived ADR 0449 it did
    /// alone; it is never shown.
    legacy_rtt: Option<Duration>,
    errors: ProtocolErrors,
    status_sent: Option<proto::Status>,
}

struct Parked {
    nonce: u64,
    /// `Input` or `Clip`.
    role: StreamRole,
    stream: Stream,
    /// The connection it came on.
    via: Via,
    until: Instant,
}

#[derive(Default)]
struct PeerState {
    inbound: Option<u64>,
    outbound: Option<u64>,
    retired: VecDeque<u64>,
    parked: Vec<Parked>,
    connecting: bool,
    attempts: u32,
    next_attempt: Option<Instant>,
    incompatible_until: Option<Instant>,
    /// Live control links; the replica's link for the peer changes when
    /// this drops to zero and rises again.
    live: u32,
    session: u64,
    status: Option<wire::PeerStatus>,
    enters: VecDeque<Instant>,
    errors: u32,
    /// The last invite kept from the peer, for the rate limit.
    invited: Option<(Instant, u64)>,
    /// The peer's `Inventory` and `DeskDoc` waiting for their turn.
    applying: Applying,
    /// The reason the peer's desk gate gave when it refused this Mac's
    /// latest attempt; cleared by a link or a failure of another kind (ADR
    /// 0017).
    refused: Option<Reason>,
}

/// One peer's `Inventory` and `DeskDoc` application (§4.7): at most one
/// turn every [`APPLY_EVERY`]. A frame that arrives before the peer's next
/// turn waits for it, and a later frame of its kind takes its place, so the
/// latest wins. A turn applies the waiting `Inventory` first, then the
/// waiting `DeskDoc`, the order a `Hello` sends them in, so a document is
/// never judged against displays older than the ones sent before it.
#[derive(Default)]
struct Applying {
    last: Option<Instant>,
    /// The latest inventory and the link session it came on.
    inventory: Option<(u64, Inventory)>,
    /// The latest document and the link it came on, which hears the answer.
    doc: Option<(u64, DeskDoc)>,
    /// Turns taken, for the tests.
    turns: u32,
}

/// What one turn applies.
type Turn = (Option<(u64, Inventory)>, Option<(u64, DeskDoc)>);

impl Applying {
    /// Keeps `next` unless the waiting inventory is newer: one from a later
    /// link session, or a higher `rev` on the same one (the replica would
    /// drop a lower one there as a duplicate anyway).
    fn offer_inventory(&mut self, session: u64, next: Inventory) {
        self.inventory = Some(match self.inventory.take() {
            Some((kept, waiting))
                if kept > session || (kept == session && waiting.rev > next.rev) =>
            {
                (kept, waiting)
            }
            _ => (session, next),
        });
    }

    /// Keeps the latest of each register: the layout with the higher layout
    /// stamp and the run with the higher run stamp, as the replica's merge
    /// of both would, so a document that arrived first on the peer's other
    /// link is not lost to an older one that arrives after it.
    fn offer_doc(&mut self, link: u64, next: DeskDoc) {
        let doc = match self.doc.take() {
            None => next,
            Some((_, mut kept)) => {
                if next.layout >= kept.layout {
                    kept.layout = next.layout;
                    kept.tiles = next.tiles;
                    kept.applied = next.applied;
                }
                if next.run.stamp >= kept.run.stamp {
                    kept.run = next.run;
                }
                kept
            }
        };
        self.doc = Some((link, doc));
    }

    /// The waiting frames, once the peer's turn has come.
    fn turn(&mut self, now: Instant) -> Option<Turn> {
        let waiting = self.inventory.is_some() || self.doc.is_some();
        let ready = self
            .last
            .is_none_or(|at| now.saturating_duration_since(at) >= APPLY_EVERY);
        if !waiting || !ready {
            return None;
        }
        self.last = Some(now);
        self.turns = self.turns.saturating_add(1);
        Some((self.inventory.take(), self.doc.take()))
    }
}

/// This Mac's own side of §5.4: Home, Entering(T, request), and Sending
/// or Pointing(T, generation).
enum Source {
    Home,
    Entering {
        target: DeviceId,
        link: u64,
        request: u64,
        deadline: Instant,
        /// When the crossing started and its `Enter` was queued.
        started_ns: u64,
        enter_ns: u64,
        reply: Option<oneshot::Sender<Result<u64, String>>>,
        /// The captured events waiting for the answer; `None` for a
        /// crossing the test handle started.
        pending: Option<Pending>,
        /// The `Enter` asked for a pointer-only admission (R92, R93).
        pointer_only: bool,
    },
    /// Sending, or Pointing when the target admitted pointer-only.
    Sending {
        target: DeviceId,
        link: u64,
        generation: u64,
        sequence: u64,
        pointer_only: bool,
        /// This Mac's capture crossed; the test handle's crossings did not.
        captured: bool,
    },
}

/// A crossing [`Engine::go_home`] ended.
#[derive(Clone, Copy, Debug)]
struct Left {
    target: DeviceId,
    /// It was still waiting for its answer.
    entering: bool,
    /// This Mac's capture had crossed: its source engine is recalled.
    captured: bool,
}

/// One captured output for a target, as [`Engine::capture_output`] takes
/// it.
enum Captured {
    Input(DeskEvent),
    Place(DeskPoint),
}

/// A placement this Mac's owner asked for a moment ago (ADR 0017). A Mac
/// that had not seen it yet may re-arrange the layout before it in the same
/// round; that layout wins on the author alone, and adopting it would undo
/// the placement after the command reported success. While it is watched,
/// such an adoption places again, once. A layout the owner wrote on
/// another Mac, an Apply or a placement, is never placed over.
#[derive(Clone, Debug)]
struct PendingPlace {
    device: DeviceId,
    side: Side,
    of: DeviceId,
    /// The layout revision the placement was written as.
    placed: Stamp,
    /// The applied layer held before the placement. An automatic
    /// re-arrange copies the applied layer of the layout it starts from;
    /// an Apply or a placement writes its own.
    before: Vec<AppliedTile>,
    until: Instant,
    /// It was placed again already.
    retried: bool,
}

impl PendingPlace {
    /// Whether the adopted layout `layout`, with applied layer `applied`,
    /// is a re-arrange written without seeing the placement: no newer than
    /// it (a Mac that saw it writes above it) and with the applied layer of
    /// the layout before it.
    fn unseen_rearrange(&self, layout: Stamp, applied: &[AppliedTile]) -> bool {
        layout.lamport <= self.placed.lamport && applied == self.before.as_slice()
    }
}

/// When the visitor's input was last seen here (ADR 0017).
struct VisitorInput {
    source: DeviceId,
    generation: u64,
    seen: Instant,
    /// How much older a test made it.
    aged: Duration,
}

pub(crate) struct Engine {
    daemon: Weak<Daemon>,
    me: DeviceId,
    tx: mpsc::Sender<Event>,
    adverts: Arc<Adverts>,
    origin: Instant,
    adapter: Adapter,
    /// This Mac's session signals (ADR 0017, §5.8).
    feed: Arc<Feed>,
    seat: Seat,
    replica: Replica,
    inventory: Inventory,
    links: HashMap<u64, Link>,
    peers: HashMap<DeviceId, PeerState>,
    next_link: u64,
    next_session: u64,
    source: Source,
    next_request: u64,
    last_local: Option<u64>,
    last_injected: Option<u64>,
    locks: muster_desk::policy::LockTogether,
    lock_edges: (u64, u64),
    lock_requested_at: Option<u64>,
    admit_delay: Duration,
    /// Peers whose PeerLink path a test reads as relayed.
    relayed: BTreeSet<DeviceId>,
    delayed: Vec<(Instant, u64, F)>,
    last_end: Option<EndCause>,
    last_revoke: Option<Reason>,
    /// Why this Mac's input last came home when this Mac did not cause it
    /// (`DeskStatus.end`, ADR 0017); cleared at the next admission.
    sent_home: Option<v1::DeskEnd>,
    diagnostics: Diagnostics,
    /// The document changed since it was last persisted.
    dirty: bool,
    /// Members whose last inventory changed since it was last persisted.
    unsaved: BTreeSet<DeviceId>,
    /// Invites to send, by peer, once this Mac's link to it is up.
    invites: HashMap<DeviceId, u64>,
    /// Whether this Mac shared at the last tick ([`super::shares`]), to
    /// see a pause.
    enabled: bool,
    /// The last status published to `daemon.changed`, without RTTs.
    published: Option<EngineStatus>,
    /// Clipboard sharing (ADR 0017).
    clip: Clipboard,
    /// The admitted visitor's last input (ADR 0017).
    visitor_input: Option<VisitorInput>,
    /// This Mac's capture (S9 part 3): whether it is wanted and armed (R87,
    /// R90, R96).
    sharing: Sharing,
    /// The epoch the adapter acknowledged arming for.
    armed: Option<Epoch>,
    /// Refusal holds and resume walls (§4.6).
    holds: Holds,
    /// The layout the view routes over: the one the crossing entered under
    /// while it lasts, otherwise the latest (§5.10).
    pinned: (Stamp, Topology),
    /// The view last given to the adapter; `None` while not armed.
    pushed: Option<CaptureView>,
    /// The Mac the source engine was recalled from, until it is seen
    /// leaving it or routing elsewhere: its outputs for that Mac are
    /// dropped meanwhile.
    recalling: Option<DeviceId>,
    /// The recalls sent, oldest first.
    recalls: VecDeque<(DeviceId, ReleaseTrigger)>,
    /// Captured events dropped after a recall or while pointing.
    capture_dropped: u64,
    /// The source time of the last captured input, for a placement.
    last_t: Option<SourceTime>,
    /// Secure Input is on (R133): this Mac's edges are solid in its source
    /// engine; reported, never a condition of its seat (R134).
    secure_input: bool,
    /// This Mac's own input holds a key or button (R151).
    local_holds: bool,
    /// This Mac as a sharing member at the last step.
    own: Option<Member>,
    /// The owner's switch and the run were both on at the last step.
    switched_on: bool,
    /// The next arm follows a start: interruptions count afresh (R87).
    fresh: bool,
    /// A target that admitted this Mac pointer-only without offering
    /// placement: a cursor target while this Mac points on it (§5.4).
    forced_cursor: Option<DeviceId>,
    /// A test's stand-in for a Remote host session on this Mac.
    remote_host: bool,
    /// A test's stand-in for Macs whose frames, or only whose `Status`
    /// frames, are lost on the way here while their links stay open.
    lost: BTreeMap<DeviceId, Lost>,
    /// A step of the sharing policy is due after this event.
    step_due: bool,
    /// The layout revision `Status` was last published under: a new one
    /// sends `Status` again on every inbound link (ADR 0017).
    status_layout: Stamp,
    /// The placement watched after this Mac wrote it (ADR 0017).
    placing: Option<PendingPlace>,
    /// muster-net's lane events (ADR 0017); `None` once they ended.
    lane_events: Option<broadcast::Receiver<LaneEvent>>,
    /// The Thunderbolt bindings learned in this run (ADR 0017).
    marks: Marks,
    /// What this Mac last told muster-net it wants of lanes.
    lane_wants: Option<LaneWants>,
    /// [`super::Desk::interface_writes`] as last seen: a write forgets the
    /// marks.
    interface_writes: u64,
}

impl Engine {
    pub(crate) fn new(
        daemon: &Arc<Daemon>,
        adapter: Adapter,
        feed: Arc<Feed>,
        tx: mpsc::Sender<Event>,
        adverts: Arc<Adverts>,
        launcher: Option<Arc<dyn Launcher>>,
    ) -> Engine {
        let me = daemon.device_id();
        let lock_edges = feed.lock_edges();
        let clip = Clipboard::new(launcher, tx.clone());
        let inventory = Inventory {
            rev: next_inventory_rev(daemon),
            panels: adapter.inventory_panels(),
        };
        // A restarted daemon starts from the last document and the other
        // Macs' last inventories (§5.9 "Restart and wake", §9).
        let kv = DeskStore::new(daemon.store());
        let mut replica = match kv.doc() {
            Ok(Some(stored)) => restore(me, &stored).unwrap_or_else(|error| {
                log::warn!("desk: the stored desk document was refused: {error}");
                Replica::new(me)
            }),
            Ok(None) => Replica::new(me),
            Err(error) => {
                log::warn!("desk: the stored desk document was not read: {error}");
                Replica::new(me)
            }
        };
        let candidates: Vec<DeviceId> = {
            let roster = daemon.roster().read().unwrap();
            roster
                .state()
                .active_members()
                .map(|m| m.record.device_id)
                .filter(|id| policy::roster_candidate(roster.state(), &me, id).is_ok())
                .collect()
        };
        for device in candidates {
            let cached = kv
                .inventory(&device)
                .ok()
                .flatten()
                .and_then(|i| wire::inventory_from_wire(&i).ok());
            if let Some(cached) = cached {
                if let Err(error) = replica.restore_cache(device, cached) {
                    log::debug!(
                        "desk: cached displays of {} refused: {error}",
                        device.short()
                    );
                }
            }
        }
        if let Err(error) = replica.set_own_inventory(inventory.clone()) {
            log::warn!("desk: this Mac's displays were refused: {error}");
        }
        let enabled = super::shares(daemon);
        let mut engine = Engine {
            daemon: Arc::downgrade(daemon),
            me,
            tx,
            adverts,
            origin: Instant::now(),
            adapter,
            feed,
            seat: Seat::new(me),
            replica,
            inventory,
            links: HashMap::new(),
            peers: HashMap::new(),
            next_link: 0,
            next_session: 0,
            source: Source::Home,
            next_request: 0,
            last_local: None,
            last_injected: None,
            locks: Default::default(),
            lock_edges,
            lock_requested_at: None,
            admit_delay: Duration::ZERO,
            relayed: BTreeSet::new(),
            delayed: Vec::new(),
            last_end: None,
            sent_home: None,
            last_revoke: None,
            diagnostics: Diagnostics::new(0, super::now_ms()),
            dirty: true,
            unsaved: BTreeSet::new(),
            invites: HashMap::new(),
            enabled,
            published: None,
            clip,
            visitor_input: None,
            sharing: Sharing::new(),
            armed: None,
            holds: Holds::default(),
            pinned: (Stamp::ZERO, Topology::default()),
            pushed: None,
            recalling: None,
            recalls: VecDeque::new(),
            capture_dropped: 0,
            last_t: None,
            secure_input: false,
            local_holds: false,
            own: None,
            switched_on: false,
            fresh: false,
            forced_cursor: None,
            remote_host: false,
            lost: BTreeMap::new(),
            step_due: true,
            status_layout: Stamp::ZERO,
            placing: None,
            lane_events: Some(daemon.node().subscribe_lanes()),
            marks: Marks::default(),
            lane_wants: None,
            interface_writes: daemon.desk.interface_writes(),
        };
        engine.refresh_members(daemon);
        engine.sync_lane_wants(daemon);
        engine.publish_run();
        engine
    }

    pub(crate) async fn run(mut self, mut rx: mpsc::Receiver<Event>, cancel: CancellationToken) {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut messages = self.adapter.take_messages();
        let mut lanes = self.lane_events.take();
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                lane = next_lane(&mut lanes) => {
                    let Some(daemon) = self.daemon.upgrade() else { break };
                    match lane {
                        Ok(event) => self.lane_event(&daemon, event),
                        // Events were missed: everything is looked at again.
                        Err(broadcast::error::RecvError::Lagged(_)) => self.lanes_changed(&daemon),
                        Err(broadcast::error::RecvError::Closed) => lanes = None,
                    }
                    if self.step_due {
                        self.sharing_step(&daemon);
                    }
                }
                event = rx.recv() => match event {
                    Some(event) => {
                        let Some(daemon) = self.daemon.upgrade() else { break };
                        self.event(&daemon, event);
                        if self.step_due {
                            self.sharing_step(&daemon);
                        }
                    }
                    None => break,
                },
                Some(message) = next_message(&mut messages) => {
                    // `select!` takes no cfg on a branch. Off macOS no engine
                    // thread runs, and the message type has no value.
                    #[cfg(target_os = "macos")]
                    {
                        let Some(daemon) = self.daemon.upgrade() else { break };
                        self.adapter_message(&daemon, message);
                        self.sharing_step(&daemon);
                    }
                    #[cfg(not(target_os = "macos"))]
                    match message {}
                }
                _ = tick.tick() => {
                    let Some(daemon) = self.daemon.upgrade() else { break };
                    self.tick(&daemon);
                }
            }
        }
        self.shutdown();
        // No lane is wanted without the desk (ADR 0017).
        if let Some(daemon) = self.daemon.upgrade() {
            daemon.node().set_lane_wants(LaneWants::default());
        }
        // The engine thread destroys its handle before the service ends
        // (R144).
        self.adapter.stop().await;
        // The desk service or musterd stops: the pasteboard helper ends
        // before the engine does.
        self.clip.shutdown().await;
        log::info!("desk service stopped");
    }

    fn now_ns(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    fn shutdown(&mut self) {
        self.clip.abort_all();
        if let Some(ended) = self.seat.revoke(Reason::Stopped) {
            self.ended(ended);
        }
        self.go_home(Reason::Stopped, true);
        if self.armed.is_some() {
            self.capture_disarm(ReleaseTrigger::DeskStopped, true);
        }
        self.adapter
            .release_all_streams(ReleaseTrigger::DeskStopped);
        let ids: Vec<u64> = self.links.keys().copied().collect();
        for id in ids {
            self.close_link(id, CLOSE_CODE, "the desk service stopped");
        }
        for peer in self.peers.values_mut() {
            for parked in peer.parked.drain(..) {
                parked.stream.reset(UNBOUND_CODE);
            }
        }
        if let Some(daemon) = self.daemon.upgrade() {
            self.persist(&daemon);
            daemon.desk.set_run_active(false);
            daemon.desk.set_sharing(None);
        }
    }

    fn event(&mut self, daemon: &Arc<Daemon>, event: Event) {
        // Input batches are the hot path; the frames among the incoming
        // that change the view ask for a step themselves.
        if !matches!(event, Event::Incoming { .. }) {
            self.step_due = true;
        }
        match event {
            Event::Inbound {
                peer,
                hello,
                stream,
                carrier,
            } => match hello.role {
                StreamRole::Control => self.inbound_control(daemon, peer, hello, stream, carrier),
                StreamRole::Input | StreamRole::Clip => {
                    self.inbound_input(peer, hello, stream, carrier.via())
                }
            },
            Event::LinkUp {
                peer,
                hello,
                stream,
                carrier,
            } => self.link_up(daemon, peer, hello, stream, carrier),
            Event::LinkFailed { peer, failure } => self.link_failed(peer, failure),
            Event::InputOpened { link, send, recv } => {
                let Some(entry) = self.links.get_mut(&link) else {
                    return;
                };
                let outbox = Arc::new(InputOutbox::default());
                entry.input_out = Some(outbox.clone());
                let tx = self.tx.clone();
                entry.tasks.push(
                    tokio::spawn(service::write_input(outbox, send, link, tx.clone()))
                        .abort_handle(),
                );
                entry.tasks.push(
                    tokio::spawn(service::watch_end(recv, link, StreamRole::Input, tx))
                        .abort_handle(),
                );
            }
            Event::InputFailed { link } => {
                self.close_link(link, CLOSE_CODE, "its input stream did not open")
            }
            Event::Incoming { link, incoming } => self.incoming(daemon, link, incoming),
            Event::StreamError { link, role, error } => {
                log::debug!("desk: link {link} {role:?} stream: {error}");
                self.protocol_error(link, &error);
            }
            Event::StreamEnded { link, role } => {
                // A closed input stream reopens the whole link (§4.2).
                self.close_link(link, CLOSE_CODE, &format!("its {role:?} stream ended"))
            }
            Event::Clip(event) => self.clip_event(daemon, event),
            Event::Command(command) => self.command(daemon, command),
        }
    }

    // -----------------------------------------------------------------------
    // Links
    // -----------------------------------------------------------------------

    fn hello(&self, role: StreamRole, nonce: u64) -> wire::Hello {
        wire::Hello {
            version: wire::VERSION,
            role,
            link_nonce: nonce,
            inventory_rev: self.inventory.rev,
            layout: self.replica.layout_stamp(),
            run: self.replica.run().run().stamp,
            features: self.clip.features().with(Features::LOCK),
        }
    }

    fn new_link(
        &mut self,
        peer: DeviceId,
        dir: Dir,
        theirs: &wire::Hello,
        send: quinn::SendStream,
        carrier: Carrier,
    ) -> u64 {
        self.next_link += 1;
        let id = self.next_link;
        // Either side's control frames go before input and clips (§4.2).
        let _ = send.set_priority(service::CONTROL_PRIORITY);
        let control = Arc::new(Outbox::default());
        let writer = tokio::spawn(service::write_control(
            control.clone(),
            send,
            id,
            self.tx.clone(),
        ));
        let now = Instant::now();
        self.links.insert(
            id,
            Link {
                peer,
                dir,
                nonce: theirs.link_nonce,
                carrier,
                features: theirs.features,
                lock_token: 0,
                control,
                tasks: vec![writer.abort_handle()],
                input_in: None,
                input_out: None,
                heard: now,
                // The first heartbeat leaves at the next tick, so the RTT is
                // known a round trip and a peer interval after link-up.
                heartbeat_sent: now.checked_sub(HEARTBEAT_IDLE).unwrap_or(now),
                heartbeat_seq: 0,
                sent: VecDeque::new(),
                peer_seq: 0,
                peer_seq_at: None,
                rtt: None,
                legacy_rtt: None,
                errors: ProtocolErrors::default(),
                status_sent: None,
            },
        );
        let state = self.peers.entry(peer).or_default();
        state.live += 1;
        if state.live == 1 {
            self.next_session += 1;
            state.session = self.next_session;
            self.replica.link_up(peer, state.session);
        }
        id
    }

    fn start_reader(
        &mut self,
        id: u64,
        role: StreamRole,
        stream_recv: quinn::RecvStream,
        reader: wire::Reader,
    ) {
        let task = tokio::spawn(service::read_loop(
            stream_recv,
            reader,
            id,
            role,
            self.tx.clone(),
        ));
        if let Some(link) = self.links.get_mut(&id) {
            link.tasks.push(task.abort_handle());
        } else {
            task.abort();
        }
    }

    /// A gated `Hello{CONTROL}` from `peer` on `carrier`: this Mac becomes
    /// its target. A pair bound to a lane takes no control link over
    /// PeerLink: the gate answers `Refuse{INTERFACE_DOWN}` (ADR 0017).
    fn inbound_control(
        &mut self,
        daemon: &Arc<Daemon>,
        peer: DeviceId,
        hello: wire::Hello,
        stream: Stream,
        carrier: Carrier,
    ) {
        if !carrier.on_lane() && self.lane_required(daemon, &peer) {
            log::info!(
                "desk: refused {}'s link over PeerLink: the pair is bound to its lane",
                peer.short()
            );
            tokio::spawn(async move {
                let mut stream = stream;
                service::refuse(&mut stream.send, Reason::InterfaceDown).await;
                let _ = stream.send.finish();
            });
            return;
        }
        let old = self.peers.get(&peer).and_then(|p| p.inbound);
        if let Some(old) = old {
            if self
                .links
                .get(&old)
                .is_some_and(|l| l.nonce == hello.link_nonce)
            {
                log::info!("desk: {} opened a second control stream", peer.short());
                stream.reset(PROTOCOL_CODE);
                return;
            }
            // Slot replacement (§4.6): the old link's admission ends first.
            self.close_link(old, CLOSE_CODE, "replaced by a new link");
        }
        let via = carrier.via();
        let lane = match &carrier {
            Carrier::Lane(lane) => Some(lane.clone()),
            Carrier::PeerLink => None,
        };
        let Stream { send, recv, reader } = stream;
        let id = self.new_link(peer, Dir::In, &hello, send, carrier);
        self.peers.entry(peer).or_default().inbound = Some(id);
        // The reply goes out only now that the slot is registered (§4.2).
        let reply = self.hello(StreamRole::Control, hello.link_nonce);
        self.push(id, F::Hello(wire::hello_to_wire(&reply)));
        self.after_hello(id, &hello);
        self.start_reader(id, StreamRole::Control, recv, reader);
        let parked: Vec<Parked> = match self.peers.get_mut(&peer) {
            Some(state) => {
                let (bound, rest) = state
                    .parked
                    .drain(..)
                    .partition(|p| p.nonce == hello.link_nonce);
                state.parked = rest;
                bound
            }
            None => Vec::new(),
        };
        for parked in parked {
            if parked.via == via {
                self.bind_stream(id, parked.role, parked.stream);
            } else {
                // Another carrier than its link's (ADR 0017).
                parked.stream.reset(UNBOUND_CODE);
            }
        }
        log::info!("desk: {} linked to this Mac", peer.short());
        // Its `Hello` shows it speaks `desk.v1` now. A mark from a stream it
        // took and dropped (a peer whose daemon was stopping its desk
        // service, say) no longer holds this Mac's own link back for
        // `INCOMPATIBLE_FOR`; the dial follows on the next tick.
        if let Some(state) = self.peers.get_mut(&peer) {
            if state.incompatible_until.take().is_some() {
                log::info!("desk: {} speaks desk.v1 again", peer.short());
                state.attempts = 0;
                state.next_attempt = None;
            }
        }
        if let Some(lane) = lane {
            self.learn(daemon, peer, &lane);
        }
    }

    /// An input or clip stream from `peer` that came on `via`: it binds to
    /// the peer's control slot of its `link_nonce` only on that link's own
    /// carrier (ADR 0017).
    fn inbound_input(&mut self, peer: DeviceId, hello: wire::Hello, stream: Stream, via: Via) {
        if hello.role == StreamRole::Clip {
            self.clip.stream_opened();
            if !self.clip.features().has(Features::CLIP) {
                // A clip stream to a Mac that never declared CLIP (§4.1).
                stream.reset(UNBOUND_CODE);
                return;
            }
        }
        let state = self.peers.entry(peer).or_default();
        let slot = state.inbound.filter(|id| {
            self.links
                .get(id)
                .is_some_and(|l| l.nonce == hello.link_nonce)
        });
        if let Some(id) = slot {
            if self.links.get(&id).is_some_and(|l| l.carrier.via() == via) {
                self.bind_stream(id, hello.role, stream);
            } else {
                log::info!(
                    "desk: {} opened a {:?} stream on another carrier than its link's",
                    peer.short(),
                    hello.role
                );
                stream.reset(UNBOUND_CODE);
            }
            return;
        }
        if state.retired.contains(&hello.link_nonce) {
            // A nonce older than the current slot is closed at once.
            stream.reset(UNBOUND_CODE);
            return;
        }
        if state.parked.len() >= PARKED {
            let oldest = state.parked.remove(0);
            oldest.stream.reset(UNBOUND_CODE);
        }
        state.parked.push(Parked {
            nonce: hello.link_nonce,
            role: hello.role,
            stream,
            via,
            until: Instant::now() + PARK,
        });
    }

    fn bind_stream(&mut self, id: u64, role: StreamRole, stream: Stream) {
        match role {
            StreamRole::Clip => self.bind_clip(id, stream),
            _ => self.bind_input(id, stream),
        }
    }

    /// A clip stream for inbound link `id`. Only a peer that declared CLIP
    /// on that link sends one (§4.1).
    fn bind_clip(&mut self, id: u64, stream: Stream) {
        match self.links.get(&id) {
            Some(link) if link.features.has(Features::CLIP) => {
                let (peer, lane) = (link.peer, link.carrier.on_lane());
                self.clip.bind(id, peer, lane, stream);
            }
            _ => stream.reset(UNBOUND_CODE),
        }
    }

    fn bind_input(&mut self, id: u64, stream: Stream) {
        let Stream { send, recv, reader } = stream;
        let task = tokio::spawn(service::read_loop(
            recv,
            reader,
            id,
            StreamRole::Input,
            self.tx.clone(),
        ));
        match self.links.get_mut(&id) {
            Some(link) => {
                if let Some((old, _)) = link.input_in.replace((task.abort_handle(), send)) {
                    old.abort();
                }
            }
            None => task.abort(),
        }
    }

    fn link_up(
        &mut self,
        daemon: &Arc<Daemon>,
        peer: DeviceId,
        hello: wire::Hello,
        stream: Stream,
        carrier: Carrier,
    ) {
        let state = self.peers.entry(peer).or_default();
        state.connecting = false;
        if state.outbound.is_some() {
            stream.reset(CLOSE_CODE);
            return;
        }
        state.attempts = 0;
        state.incompatible_until = None;
        state.refused = None;
        let via = carrier.via();
        let lane = match &carrier {
            Carrier::Lane(lane) => Some(lane.clone()),
            Carrier::PeerLink => None,
        };
        let Stream { send, recv, reader } = stream;
        let id = self.new_link(peer, Dir::Out, &hello, send, carrier);
        self.peers.entry(peer).or_default().outbound = Some(id);
        self.after_hello(id, &hello);
        self.send_invite(peer);
        self.start_reader(id, StreamRole::Control, recv, reader);
        // The input stream opens only after the `Hello` reply (§4.2).
        let input = self.hello(StreamRole::Input, hello.link_nonce);
        let task = tokio::spawn(service::open_input(
            daemon.node(),
            peer,
            id,
            via,
            input,
            self.tx.clone(),
        ));
        if let Some(link) = self.links.get_mut(&id) {
            link.tasks.push(task.abort_handle());
        }
        match lane {
            Some(lane) => {
                log::info!("desk: linked to {} over {}", peer.short(), lane.interface);
                self.learn(daemon, peer, &lane);
            }
            None => log::info!("desk: linked to {}", peer.short()),
        }
    }

    fn link_failed(&mut self, peer: DeviceId, failure: Failure) {
        let now = Instant::now();
        let state = self.peers.entry(peer).or_default();
        state.connecting = false;
        // The latest attempt's refusal, for status: a peer bound to its lane
        // refuses this Mac's link over PeerLink with `INTERFACE_DOWN` (ADR
        // 0017). A later failure of another kind ends what it said.
        state.refused = match failure {
            Failure::Refused(reason) => Some(reason),
            _ => None,
        };
        if failure == Failure::Incompatible {
            log::info!(
                "desk: {} took desk.v1 and dropped it; it needs a newer Muster",
                peer.short()
            );
            state.incompatible_until = Some(now + service::INCOMPATIBLE_FOR);
        }
        state.next_attempt = Some(now + backoff(state.attempts));
        state.attempts = state.attempts.saturating_add(1);
    }

    /// What each side sends after a `Hello` (§4.6 step 4).
    fn after_hello(&mut self, id: u64, theirs: &wire::Hello) {
        self.push(id, F::Inventory(wire::inventory_to_wire(&self.inventory)));
        let run = self.replica.run().run().stamp;
        if theirs.layout < self.replica.layout_stamp() || theirs.run < run {
            self.push(id, F::Doc(wire::doc_to_wire(&self.replica.doc())));
        }
        // The target's `Status` follows from the next tick.
    }

    /// Closes link `id` without waiting for its writer: a writer that is
    /// stuck, a peer that stopped reading or answering, or one that broke
    /// the protocol gets no more frames, and the control stream is reset at
    /// once, even in the middle of a write.
    fn abort_link(&mut self, id: u64, code: u32, why: &str) {
        if let Some(link) = self.links.get(&id) {
            link.control.abort(code);
        }
        self.close_link(id, code, why);
    }

    /// Closes link `id` in order: its writer sends what is queued, then
    /// finishes the control stream (resets it for any code but
    /// [`CLOSE_CODE`]).
    fn close_link(&mut self, id: u64, code: u32, why: &str) {
        // A link whose lane ended went down with it (ADR 0017), whether its
        // stream's end or the lane's event came first.
        let interruption = match self.links.get(&id).map(|l| &l.carrier) {
            Some(Carrier::Lane(lane)) if !self.lane_up(lane) => Reason::InterfaceDown,
            _ => Reason::Interrupted,
        };
        self.close_link_as(id, code, why, interruption);
    }

    /// Whether `lane` is still up: muster-net lists no lane whose
    /// connection closed, so a stream that ended with its lane finds it
    /// gone.
    fn lane_up(&self, lane: &LaneInfo) -> bool {
        self.daemon.upgrade().is_none_or(|daemon| {
            daemon
                .node()
                .lanes_up()
                .iter()
                .any(|up| up.stable_id == lane.stable_id)
        })
    }

    /// [`Engine::close_link`], with the reason a crossing or an admission
    /// the link carried ends with: `INTERRUPTED`, or `INTERFACE_DOWN` when
    /// its lane went down (ADR 0017). Neither counts as an interruption of
    /// this Mac's capture (R87).
    fn close_link_as(&mut self, id: u64, code: u32, why: &str, interruption: Reason) {
        let Some(link) = self.links.remove(&id) else {
            return;
        };
        log::info!(
            "desk: {} link with {} closed: {why}",
            if link.dir == Dir::In {
                "inbound"
            } else {
                "outbound"
            },
            link.peer.short()
        );
        link.control.close(code);
        // No transfer survives its link (§6.7).
        self.clip.abort_link(id);
        // The writer finishes what is queued, unless the link was aborted;
        // the rest stops now.
        for task in link.tasks.iter().skip(1) {
            task.abort();
        }
        if let Some((reader, mut send)) = link.input_in {
            reader.abort();
            let _ = send.reset(quinn::VarInt::from_u32(code));
        }
        if let Some(input) = &link.input_out {
            input.close(code);
        }
        let now = Instant::now();
        let state = self.peers.entry(link.peer).or_default();
        state.live = state.live.saturating_sub(1);
        let session = state.session;
        let gone = state.live == 0;
        match link.dir {
            Dir::In => {
                if state.inbound == Some(id) {
                    state.inbound = None;
                }
                state.retired.push_back(link.nonce);
                while state.retired.len() > RETIRED {
                    state.retired.pop_front();
                }
            }
            Dir::Out => {
                if state.outbound == Some(id) {
                    state.outbound = None;
                }
                state.status = None;
                state.next_attempt = Some(now + backoff(state.attempts));
                state.attempts = state.attempts.saturating_add(1);
            }
        }
        if gone {
            self.replica.link_down(link.peer, session);
        }
        match link.dir {
            // No admission survives its link (§4.6 step 1).
            Dir::In => {
                if let Some(ended) = self.seat.link_ended(&link.peer, id) {
                    self.ended_as(ended, interruption);
                }
            }
            // The source returns Home (step 2) and its capture is recalled.
            // The Mac it was on is a wall until its link and `Status`
            // return (step 5): the push stops at its edge instead of
            // skipping past it to the next Mac, and once it is back the
            // person still pushing into it crosses again, under a new
            // generation.
            Dir::Out => {
                self.step_due = true;
                if self.source_link() == Some(id) {
                    let now_ns = self.now_ns();
                    self.diagnostics.history(
                        link.peer,
                        Direction::Outbound,
                        now_ns,
                        v1::DeskHistoryKind::Interruption,
                        interruption,
                    );
                    if let Some(left) = self.go_home(interruption, false) {
                        self.holds.link_lost(left.target, now);
                        if left.captured {
                            self.capture_recall(left.target, ReleaseTrigger::PeerLost);
                        }
                    }
                }
            }
        }
    }

    fn push(&mut self, id: u64, frame: F) {
        let Some(link) = self.links.get(&id) else {
            return;
        };
        if link.control.push(frame) == Pushed::Full {
            let (peer, dir) = (link.peer, link.dir);
            self.diagnostics
                .dropped(peer, dir.direction(), v1::DeskDropBucket::ControlFull);
            self.abort_link(id, CLOSE_CODE, "its control queue is full");
        }
    }

    fn protocol_error(&mut self, id: u64, error: &wire::WireError) {
        if !error.is_protocol_error() {
            return;
        }
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        let close = link.errors.record(error);
        let (peer, dir) = (link.peer, link.dir);
        self.diagnostics
            .dropped(peer, dir.direction(), v1::DeskDropBucket::ProtocolError);
        if let Some(state) = self.peers.get_mut(&peer) {
            state.errors = state.errors.saturating_add(1);
        }
        if close {
            log::warn!("desk: {} sent too many malformed frames", peer.short());
            self.abort_link(id, PROTOCOL_CODE, "protocol errors");
        }
    }

    // -----------------------------------------------------------------------
    // Lanes (ADR 0017)
    // -----------------------------------------------------------------------

    /// This Mac's binding as its owner chose it; `auto` for anything this
    /// build does not read.
    fn binding(daemon: &Daemon) -> LaneBinding {
        let policy = daemon.policy().read().unwrap();
        LaneBinding::parse(policy.desk.interface_choice()).unwrap_or_default()
    }

    /// The Macs this Mac wants desk lanes to: the desk candidates it holds
    /// an entry for, the ones it opens links to.
    fn lane_peers(&self, daemon: &Daemon) -> BTreeSet<DeviceId> {
        let roster = daemon.roster().read().unwrap();
        let policy = daemon.policy().read().unwrap();
        policy
            .desk
            .grants
            .keys()
            .copied()
            .filter(|peer| policy::roster_candidate(roster.state(), &self.me, peer).is_ok())
            .collect()
    }

    /// What the pair's links need now, and the lane status it was read
    /// from.
    fn need(&self, daemon: &Daemon, peer: &DeviceId) -> (Need, LaneStatus) {
        let status = daemon.node().lane_status(peer);
        let need = binding::need(&Self::binding(daemon), &status, self.marks.learned(peer));
        (need, status)
    }

    /// The pair is bound to its lane: a control link or an `Enter` over
    /// PeerLink is refused with `INTERFACE_DOWN`. Only for a Mac this Mac
    /// holds an entry for: anyone else is no member here anyway.
    fn lane_required(&self, daemon: &Daemon, peer: &DeviceId) -> bool {
        let entry = policy::entry(&daemon.policy().read().unwrap(), peer);
        entry && self.need(daemon, peer).0 == Need::Lane
    }

    /// A desk control link with `peer` completed its `Hello` over `lane`:
    /// under `auto` a Thunderbolt lane teaches the pair its binding, strict
    /// from now on. A bare lane handshake never does.
    fn learn(&mut self, daemon: &Arc<Daemon>, peer: DeviceId, lane: &LaneInfo) {
        if !binding::learns(&Self::binding(daemon), lane) {
            return;
        }
        let token = daemon.node().lane_status(&peer).peer_run_token;
        if self.marks.learn(peer, token) {
            log::info!(
                "desk: learned Thunderbolt with {} on {}",
                peer.short(),
                lane.interface
            );
            self.sync_lane_wants(daemon);
            self.step_due = true;
        }
    }

    /// Tells muster-net which Macs this Mac wants lanes to, its binding and
    /// what it learned, when that changed. A Mac no longer wanted loses its
    /// mark.
    fn sync_lane_wants(&mut self, daemon: &Arc<Daemon>) {
        let peers = self.lane_peers(daemon);
        if self.marks.retain(|peer| peers.contains(peer)) {
            log::info!("desk: learned bindings of Macs no longer on the desk forgotten");
        }
        let wants = LaneWants {
            binding: Self::binding(daemon),
            peers: peers
                .into_iter()
                .map(|peer| {
                    let learned = self.marks.learned(&peer);
                    (peer, PeerWant { learned })
                })
                .collect(),
        };
        if self.lane_wants.as_ref() != Some(&wants) {
            daemon.node().set_lane_wants(wants.clone());
            self.lane_wants = Some(wants);
        }
    }

    fn lane_event(&mut self, daemon: &Arc<Daemon>, event: LaneEvent) {
        self.step_due = true;
        match event {
            LaneEvent::Up(lane) => {
                log::info!(
                    "desk: lane up with {} on {}",
                    lane.peer.short(),
                    lane.interface
                );
                // The pair is usable again at once: no backoff is left over
                // from waiting for its lane.
                if let Some(state) = self.peers.get_mut(&lane.peer) {
                    state.attempts = 0;
                    state.next_attempt = None;
                }
                self.lanes_tick(daemon);
                self.connect_due(daemon, Instant::now());
            }
            LaneEvent::Down { lane, cause } => {
                log::info!(
                    "desk: lane down with {} on {} ({cause:?})",
                    lane.peer.short(),
                    lane.interface
                );
                self.lane_down(&lane);
            }
            LaneEvent::Offer(peer) => self.offer_changed(daemon, peer),
            LaneEvent::Interfaces => {}
        }
    }

    /// Lane events were missed: every mark and link is looked at again.
    fn lanes_changed(&mut self, daemon: &Arc<Daemon>) {
        self.step_due = true;
        let marked: Vec<DeviceId> = self.marks.peers().copied().collect();
        for peer in marked {
            self.offer_changed(daemon, peer);
        }
        self.lanes_tick(daemon);
    }

    /// A lane went down: every link it carried closes. A crossing on it
    /// comes home and an admission on it ends, both with `INTERFACE_DOWN`;
    /// neither counts toward the interruption limit (R87).
    fn lane_down(&mut self, lane: &LaneInfo) {
        let carried: Vec<u64> = self
            .links
            .iter()
            .filter(|(_, l)| {
                matches!(&l.carrier, Carrier::Lane(on)
                    if on.peer == lane.peer && on.stable_id == lane.stable_id)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in carried {
            self.close_link_as(
                id,
                CLOSE_CODE,
                "its desk lane went down",
                Reason::InterfaceDown,
            );
        }
        // A pair that is not bound links again at once; a bound one waits
        // for its lane without using attempts ([`Engine::connect_due`]).
        if let Some(state) = self.peers.get_mut(&lane.peer) {
            state.attempts = 0;
            state.next_attempt = None;
        }
    }

    /// The peer's offer changed: a mark it no longer holds under another run
    /// token is forgotten (it restarted, or its owner wrote
    /// `--interface`), and so is one with a peer that says `peerlink`: its
    /// owner chose PeerLink, or it no longer wants this Mac on its desk.
    fn offer_changed(&mut self, daemon: &Arc<Daemon>, peer: DeviceId) {
        let status = daemon.node().lane_status(&peer);
        let forgot = if status.peer_binding == Some(LaneBinding::PeerLink) {
            self.marks.forget(&peer)
        } else {
            self.marks
                .offer(&peer, status.peer_learned, status.peer_run_token)
        };
        if forgot {
            log::info!(
                "desk: {} forgot its Thunderbolt binding with this Mac; so does this Mac",
                peer.short()
            );
            self.sync_lane_wants(daemon);
        }
    }

    /// Each tick: an `--interface` write on this Mac forgets every mark,
    /// and once muster-net hears that this Mac learned nothing, a new run
    /// token tells the peers to forget theirs; muster-net hears what this
    /// Mac wants; a link on a lane that is gone,
    /// or over PeerLink while the pair is bound to a lane that is down,
    /// closes with `INTERFACE_DOWN`; and this Mac's link over PeerLink moves
    /// onto the pair's lane once neither this Mac's crossing nor a visit
    /// from the peer is on it. A link over PeerLink to this Mac is the
    /// peer's to move.
    fn lanes_tick(&mut self, daemon: &Arc<Daemon>) {
        let writes = daemon.desk.interface_writes();
        if writes != self.interface_writes {
            self.interface_writes = writes;
            if self.marks.forget_all() {
                log::info!("desk: --interface written: learned bindings forgotten");
            }
            // In this order: an offer under the new token that still said
            // "learned" would let a peer keep its mark.
            self.sync_lane_wants(daemon);
            daemon.node().renew_lane_token();
        }
        self.sync_lane_wants(daemon);
        if self.links.is_empty() {
            return;
        }
        let up: BTreeSet<usize> = daemon
            .node()
            .lanes_up()
            .iter()
            .map(|lane| lane.stable_id)
            .collect();
        let busy: BTreeSet<DeviceId> = self
            .source_target()
            .into_iter()
            .chain(self.seat.visitor().map(|v| v.source()))
            .collect();
        let peers: BTreeSet<DeviceId> = self.links.values().map(|l| l.peer).collect();
        let mut close: Vec<(u64, &'static str, Reason)> = Vec::new();
        let mut moving = Vec::new();
        for peer in peers {
            let (need, status) = self.need(daemon, &peer);
            let lane_up = status.lane.is_some();
            for (id, link) in self.links.iter().filter(|(_, l)| l.peer == peer) {
                match &link.carrier {
                    Carrier::Lane(lane) if !up.contains(&lane.stable_id) => {
                        close.push((*id, "its desk lane is down", Reason::InterfaceDown));
                    }
                    Carrier::Lane(_) => {}
                    Carrier::PeerLink if need == Need::Lane && !lane_up => close.push((
                        *id,
                        "the pair is bound to its desk lane, which is down",
                        Reason::InterfaceDown,
                    )),
                    Carrier::PeerLink
                        if link.dir == Dir::Out
                            && need.wants_lane()
                            && lane_up
                            && !busy.contains(&peer) =>
                    {
                        close.push((*id, "moving onto the desk lane", Reason::Interrupted));
                        moving.push(peer);
                    }
                    Carrier::PeerLink => {}
                }
            }
        }
        for (id, why, reason) in close {
            self.close_link_as(id, CLOSE_CODE, why, reason);
        }
        // The move is not a failure: the link is dialed again at once.
        for peer in moving {
            if let Some(state) = self.peers.get_mut(&peer) {
                state.attempts = 0;
                state.next_attempt = None;
            }
        }
    }

    /// `DeskPeerStatus.lane` for `peer`.
    fn lane_view(&self, daemon: &Daemon, peer: &DeviceId) -> v1::DeskLane {
        let (need, status) = self.need(daemon, peer);
        let required = binding::required(need, &status);
        v1::DeskLane {
            binding: Self::binding(daemon).to_string(),
            learned: self.marks.learned(peer),
            state: lane_state(binding::shown(required, status.state)) as i32,
            interface: status.interface.clone().unwrap_or_default(),
            kind: status
                .kind
                .map_or(v1::DeskInterfaceKind::Unknown, interface_kind) as i32,
            remote: status
                .lane
                .as_ref()
                .map(|lane| lane.remote.to_string())
                .unwrap_or_default(),
            peer_interface: status.peer_interface.clone().unwrap_or_default(),
            peer_binding: status
                .peer_binding
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            rtt_us: status.rtt.map_or(0, micros),
            required,
        }
    }

    // -----------------------------------------------------------------------
    // Frames
    // -----------------------------------------------------------------------

    fn incoming(&mut self, daemon: &Arc<Daemon>, id: u64, incoming: Incoming) {
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        let lost = self.lost.get(&link.peer).copied();
        if lost == Some(Lost::Everything) {
            return;
        }
        link.heard = Instant::now();
        let (peer, dir) = (link.peer, link.dir);
        if lost == Some(Lost::Status) && matches!(incoming, Incoming::Frame(F::Status(_))) {
            return;
        }
        match incoming {
            Incoming::Hello(_) => {}
            Incoming::Ignored { first } => {
                self.diagnostics
                    .dropped(peer, dir.direction(), v1::DeskDropBucket::UnknownFrame);
                if first {
                    log::info!("desk: ignored an unknown frame from {}", peer.short());
                }
            }
            Incoming::Input(batch) if dir == Dir::In => self.target_input(daemon, id, peer, batch),
            Incoming::Input(_) => {}
            Incoming::Frame(frame) => self.frame(daemon, id, peer, dir, frame),
        }
    }

    fn frame(&mut self, daemon: &Arc<Daemon>, id: u64, peer: DeviceId, dir: Dir, frame: F) {
        match (dir, frame) {
            (_, F::Heartbeat(heartbeat)) => self.heartbeat(id, peer, dir, heartbeat),
            (_, F::Inventory(inventory)) => self.inventory(daemon, id, peer, inventory),
            (_, F::Doc(doc)) => self.doc(daemon, id, peer, doc),
            (Dir::Out, F::Status(status)) => {
                if let Some(link) = self.links.get_mut(&id) {
                    link.lock_token = status.lock_token;
                }
                self.peers.entry(peer).or_default().status = Some(wire::status_from_wire(&status));
                // Its seat said what it is now (§4.6): a hold over it lifts,
                // and a placement it never offered ends once this Mac no
                // longer points on it.
                self.holds.status(&peer);
                let pointing = matches!(
                    self.source,
                    Source::Sending { target, pointer_only: true, .. } if target == peer
                );
                if self.forced_cursor == Some(peer) && !pointing {
                    self.forced_cursor = None;
                }
                self.step_due = true;
            }
            (Dir::In, F::Enter(enter)) => self.target_enter(daemon, id, peer, enter),
            (Dir::In, F::ReleaseAll(release)) => {
                let reason = reason(release.reason);
                if let Some(ended) = self.seat.release_all(&peer, id, release.generation, reason) {
                    self.ended(ended);
                }
            }
            (Dir::In, F::Leave(leave)) => {
                let reason = reason(leave.reason);
                if let Some(ended) = self.seat.leave(&peer, id, leave.generation, reason) {
                    self.ended(ended);
                }
            }
            (Dir::Out, F::Admit(admit)) => self.source_admitted(id, peer, admit),
            (Dir::Out, F::Refuse(refuse)) => self.source_refused(id, peer, refuse),
            (Dir::Out, F::Revoke(revoke)) => self.source_revoked(id, peer, revoke),
            (Dir::In, F::Invite(invite)) => self.invited(daemon, peer, invite),
            (Dir::In, F::Lock(request)) => self.receive_lock(daemon, id, peer, request.id),
            (dir, frame) => log::debug!(
                "desk: {} sent {} on its {dir:?} link",
                peer.short(),
                frame_name(&frame)
            ),
        }
    }

    fn heartbeat(&mut self, id: u64, peer: DeviceId, dir: Dir, heartbeat: proto::Heartbeat) {
        let now = Instant::now();
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        link.peer_seq = heartbeat.seq;
        link.peer_seq_at = Some(now);
        if heartbeat.echo != 0 {
            if let Some(at) = link.sent.iter().position(|(seq, _)| *seq == heartbeat.echo) {
                let elapsed = now.saturating_duration_since(link.sent[at].1);
                link.sent.drain(..=at);
                match rtt_sample(elapsed, heartbeat.echo_held_us) {
                    Some(rtt) => {
                        link.rtt = Some(rtt);
                        let rtt_us = u64::try_from(rtt.as_micros()).unwrap_or(u64::MAX);
                        self.diagnostics.rtt(peer, dir.direction(), rtt_us);
                    }
                    None if heartbeat.echo_held_us.is_none() => link.legacy_rtt = Some(elapsed),
                    // A hold longer than the round trip: no sample.
                    None => {}
                }
            }
        }
        if dir == Dir::In {
            let now_ns = self.now_ns();
            if let Some(ended) = self.seat.heartbeat(&peer, id, heartbeat.generation, now_ns) {
                self.ended(ended);
            }
        }
    }

    /// An `Inventory` from `peer`: authoritative about the connection peer
    /// only, whatever the frame says (§4.8). A malformed one is a protocol
    /// error at once; a valid one waits for the peer's turn (§4.7).
    fn inventory(
        &mut self,
        daemon: &Arc<Daemon>,
        id: u64,
        peer: DeviceId,
        inventory: proto::Inventory,
    ) {
        let inventory = match wire::inventory_from_wire(&inventory) {
            Ok(inventory) => inventory,
            Err(error) => {
                self.protocol_error(id, &error);
                return;
            }
        };
        let state = self.peers.entry(peer).or_default();
        let session = state.session;
        state.applying.offer_inventory(session, inventory);
        self.apply_turn(daemon, peer, Instant::now());
    }

    /// A `DeskDoc` from `peer`: only from a Mac this Mac holds an entry for
    /// (§4.1); stamps never say who sent it. Like an `Inventory` it waits
    /// for the peer's turn (§4.7).
    fn doc(&mut self, daemon: &Arc<Daemon>, id: u64, peer: DeviceId, doc: proto::DeskDoc) {
        if !self.doc_allowed(daemon, id, peer) {
            return;
        }
        let doc = match wire::doc_from_wire(&doc) {
            Ok(doc) => doc,
            Err(error) => {
                self.protocol_error(id, &error);
                return;
            }
        };
        self.peers
            .entry(peer)
            .or_default()
            .applying
            .offer_doc(id, doc);
        self.apply_turn(daemon, peer, Instant::now());
    }

    /// Whether a document from `peer` counts here; one that does not is
    /// dropped and counted (`DOC_WITHOUT_ENTRY`).
    fn doc_allowed(&mut self, daemon: &Arc<Daemon>, id: u64, peer: DeviceId) -> bool {
        if policy::entry(&daemon.policy().read().unwrap(), &peer) {
            return true;
        }
        let dir = self.links.get(&id).map_or(Dir::In, |l| l.dir);
        self.diagnostics
            .dropped(peer, dir.direction(), v1::DeskDropBucket::DocWithoutEntry);
        log::debug!(
            "desk: ignored a desk document from {}: no entry here",
            peer.short()
        );
        false
    }

    /// Applies what `peer` sent if its turn has come (§4.7).
    fn apply_turn(&mut self, daemon: &Arc<Daemon>, peer: DeviceId, now: Instant) {
        let Some((inventory, doc)) = self
            .peers
            .get_mut(&peer)
            .and_then(|state| state.applying.turn(now))
        else {
            return;
        };
        if let Some((session, inventory)) = inventory {
            self.apply_inventory(daemon, peer, session, inventory);
        }
        if let Some((id, doc)) = doc {
            // The entry may have gone while the document waited.
            if self.doc_allowed(daemon, id, peer) {
                self.apply_doc(id, peer, doc);
            }
        }
    }

    /// Every peer whose turn came while its frames waited.
    fn apply_waiting(&mut self, daemon: &Arc<Daemon>, now: Instant) {
        let waiting: Vec<DeviceId> = self
            .peers
            .iter()
            .filter(|(_, state)| state.applying.inventory.is_some() || state.applying.doc.is_some())
            .map(|(peer, _)| *peer)
            .collect();
        for peer in waiting {
            self.apply_turn(daemon, peer, now);
        }
    }

    fn apply_inventory(
        &mut self,
        daemon: &Arc<Daemon>,
        peer: DeviceId,
        session: u64,
        inventory: Inventory,
    ) {
        match self.replica.receive_inventory(peer, session, inventory) {
            Ok(InventoryMerge::Applied) => {
                // Kept for the peer's tiles while it is disconnected (§9),
                // written with the next tick.
                self.unsaved.insert(peer);
                let entry = policy::entry(&daemon.policy().read().unwrap(), &peer);
                if entry && !self.placed(&peer) {
                    self.rearrange();
                }
            }
            Ok(InventoryMerge::Duplicate | InventoryMerge::OtherLink) => {}
            Err(error) => log::debug!("desk: inventory of {} not kept: {error}", peer.short()),
        }
    }

    /// Whether the layout places every display `peer` last reported.
    fn placed(&self, peer: &DeviceId) -> bool {
        let want = self
            .replica
            .cached_inventory(peer)
            .map_or(0, |i| i.panels.len());
        let have = self
            .replica
            .topology()
            .panels
            .iter()
            .filter(|p| p.device == *peer)
            .count();
        want == have
    }

    /// Merges a document from `peer` that came on link `id`: an older one is
    /// answered there, a newer one forwarded to every other peer.
    fn apply_doc(&mut self, id: u64, peer: DeviceId, doc: DeskDoc) {
        let received = match self.replica.receive(peer, doc) {
            Ok(received) => received,
            Err(error) => {
                log::debug!(
                    "desk: desk document of {} not merged: {error}",
                    peer.short()
                );
                return;
            }
        };
        let mut forward = false;
        let mut answer = false;
        match received.run {
            RunMerge::Adopted(transition) => {
                forward = true;
                self.run_changed(transition, Reason::Stopped);
            }
            RunMerge::Older => answer = true,
            RunMerge::Same => {}
        }
        let adopted = received.layout == LayoutMerge::Adopted;
        match received.layout {
            LayoutMerge::Adopted => forward = true,
            LayoutMerge::Older => answer = true,
            LayoutMerge::Same | LayoutMerge::Rejected(_) => {}
        }
        // The adopted layout as the placement guard judges it, before a
        // re-arrange below can write over it.
        let guarded = (adopted && self.placing.is_some()).then(|| {
            let doc = self.replica.doc();
            (doc.layout, doc.applied)
        });
        if answer {
            self.push(id, F::Doc(wire::doc_to_wire(&self.replica.doc())));
        }
        if forward {
            self.broadcast_doc(Some(peer));
        }
        if self.replica.rearrange_due() {
            self.rearrange();
        }
        if let Some((layout, applied)) = guarded {
            self.keep_placement(layout, &applied);
        }
    }

    /// After a layout from a peer was adopted (`layout`, with the applied
    /// layer `applied`): if it is a re-arrange written without seeing the
    /// placement this Mac wrote a moment ago, and it undid that placement,
    /// places again, once (ADR 0017). The new layout is above both, so
    /// every Mac adopts it. Any other layout that moves the placed Mac was
    /// written after the placement, or is the owner's own Apply or
    /// placement on another Mac, and last-writer-wins stands: placing over
    /// it would undo a command that reported success there.
    fn keep_placement(&mut self, layout: Stamp, applied: &[AppliedTile]) {
        let Some(pending) = self.placing.take() else {
            return;
        };
        if pending.until <= Instant::now() {
            return;
        }
        let (device, side, of) = (pending.device, pending.side, pending.of);
        if self.replica.placement_holds(device, side, of) {
            self.placing = Some(pending);
            return;
        }
        if !pending.unseen_rearrange(layout, applied) {
            log::info!(
                "desk: a newer layout moved {} from {side:?} of {}; it was written after \
                 the placement or is the owner's own arrangement, so it stands",
                device.short(),
                of.short()
            );
            return;
        }
        if pending.retried {
            log::info!(
                "desk: a newer layout undid the placement of {} {side:?} of {} again; \
                 run the placement again to restore it",
                device.short(),
                of.short()
            );
            return;
        }
        match self.replica.place(device, side, of) {
            Ok((doc, slid)) => {
                log::info!(
                    "desk: a newer layout undid the placement of {} {side:?} of {}; \
                     placed again (slid {slid} points)",
                    device.short(),
                    of.short()
                );
                self.broadcast_doc(None);
                self.placing = Some(PendingPlace {
                    placed: doc.layout,
                    retried: true,
                    ..pending
                });
            }
            Err(error) => log::info!(
                "desk: the placement of {} {side:?} of {} was undone and cannot be \
                 restored: {error}",
                device.short(),
                of.short()
            ),
        }
    }

    fn rearrange(&mut self) {
        match self.replica.rearrange() {
            Ok(_) => self.broadcast_doc(None),
            Err(error) => log::debug!("desk: re-arrange not written: {error}"),
        }
    }

    /// Sends the document to every linked peer but `except`, once each,
    /// and persists it with the next tick: every change of the document is
    /// published.
    fn broadcast_doc(&mut self, except: Option<DeviceId>) {
        self.dirty = true;
        let doc = wire::doc_to_wire(&self.replica.doc());
        let targets: Vec<u64> = self
            .peers
            .iter()
            .filter(|(peer, _)| Some(**peer) != except)
            .filter_map(|(_, state)| state.outbound.or(state.inbound))
            .collect();
        for id in targets {
            self.push(id, F::Doc(doc.clone()));
        }
    }

    /// The run register changed: a stop or a new epoch ends every stream
    /// (§5.9).
    fn run_changed(&mut self, transition: Transition, reason: Reason) {
        self.publish_run();
        let now_ns = self.now_ns();
        self.step_due = true;
        if transition.stopped() {
            self.diagnostics
                .history_all(now_ns, v1::DeskHistoryKind::Stop, reason);
        } else if transition.started() {
            self.diagnostics
                .history_all(now_ns, v1::DeskHistoryKind::Resume, Reason::None);
        }
        if transition.ends_streams() {
            // The chord, a received stop and a new epoch end every transfer
            // both ways at once; the helper ends at the next tick (§5.9).
            self.clip.abort_all();
            if let Some(ended) = self.seat.revoke(reason) {
                self.ended(ended);
            }
            self.adapter
                .release_all_streams(ReleaseTrigger::DeskStopped);
            if let Some(left) = self.go_home(reason, true) {
                if left.captured {
                    self.capture_recall(left.target, ReleaseTrigger::DeskStopped);
                }
            }
        }
    }

    fn publish_run(&self) {
        if let Some(daemon) = self.daemon.upgrade() {
            daemon.desk.set_run_active(self.replica.run().active());
        }
    }

    // -----------------------------------------------------------------------
    // Target
    // -----------------------------------------------------------------------

    /// This Mac's own use of its keyboard and mouse at home (§5.6): the
    /// last input the test handle or the source engine reported, and
    /// whether a key or button is held (R151).
    fn local_use(&self) -> Option<LocalUse> {
        if !matches!(self.source, Source::Home) {
            // While this Mac sends, its input does not occupy its seat.
            return None;
        }
        self.last_local.map(|last_input_ns| LocalUse {
            last_input_ns,
            holds: self.local_holds,
        })
    }

    /// The source engine's sample of this Mac's own use (R151): its input
    /// last routed home `age_ns` ago on the engine's clock, converted to
    /// this engine's, never earlier than the last one known.
    fn local_sample(&mut self, sample: LocalSample) {
        if let Some(age_ns) = sample.age_ns {
            let at = self.now_ns().saturating_sub(age_ns);
            self.last_local = Some(self.last_local.map_or(at, |last| last.max(at)));
        }
        self.local_holds = sample.holds;
    }

    /// This Mac's state for the seat (§5.8): the adapter's readiness, and
    /// the session from the signals and the adapter's displays.
    fn conditions(&self, daemon: &Daemon, run_active: bool) -> Conditions {
        let mut conditions = policy::conditions(
            daemon,
            self.adapter.readiness(),
            self.adapter.session(&self.feed),
            run_active,
        );
        conditions.remote_host |= self.remote_host;
        conditions
    }

    /// [`Self::conditions`] and `peer`'s grants from one reading, for a
    /// check that weighs one against the other ([`policy::admission`]).
    fn admission(
        &self,
        daemon: &Daemon,
        run_active: bool,
        peer: &DeviceId,
    ) -> (Conditions, Granted) {
        let (mut conditions, granted) = policy::admission(
            daemon,
            self.adapter.readiness(),
            self.adapter.session(&self.feed),
            run_active,
            peer,
        );
        conditions.remote_host |= self.remote_host;
        (conditions, granted)
    }

    fn own_panels(&self) -> Vec<Panel> {
        self.replica
            .topology()
            .panels
            .into_iter()
            .filter(|p| p.device == self.me)
            .collect()
    }

    fn target_enter(&mut self, daemon: &Arc<Daemon>, id: u64, peer: DeviceId, enter: proto::Enter) {
        let now = Instant::now();
        let enter = match wire::enter_from_wire(&enter) {
            Ok(enter) => enter,
            Err(error) => {
                self.protocol_error(id, &error);
                return;
            }
        };
        let now_ns = self.now_ns();
        let local = self.local_use();
        let state = self.peers.entry(peer).or_default();
        state
            .enters
            .retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(1));
        let link_current = state.inbound == Some(id);
        if state.enters.len() >= ENTERS_PER_SECOND {
            self.diagnostics.dropped(
                peer,
                Direction::Inbound,
                v1::DeskDropBucket::EnterRateLimited,
            );
            let occupancy = self.seat.occupancy(local, now_ns);
            let refused = Answer::Refuse {
                request: enter.request,
                reason: Reason::RateLimited,
                occupancy,
            };
            self.push(id, wire::answer_to_wire(&refused));
            return;
        }
        state.enters.push_back(now);
        let run_active = self.replica.run().active();
        let (conditions, granted) = self.admission(daemon, run_active, &peer);
        let candidate = {
            let roster = daemon.roster().read().unwrap();
            policy::roster_candidate(roster.state(), &self.me, &peer).is_ok()
        };
        let (entry, allow_relay) = {
            let policy = daemon.policy().read().unwrap();
            (policy::entry(&policy, &peer), policy.desk.allow_relay)
        };
        let topology = self.replica.topology();
        let on_lane = self.links.get(&id).is_some_and(|l| l.carrier.on_lane());
        let lane_required = self.lane_required(daemon, &peer);
        let facts = Facts {
            peer,
            link: id,
            link_current,
            candidate,
            entry,
            path: self.path(daemon, &peer),
            allow_relay,
            lane_required,
            on_lane,
            run_epoch: self.replica.run().epoch(),
            layout: self.replica.layout_stamp(),
            topology: &topology,
            granted,
            conditions: &conditions,
            local,
            now_ns,
        };
        let decision = self.seat.enter(&facts, &enter);
        if let Some(replaced) = decision.replaced {
            self.ended(replaced);
        }
        let answer = open_admitted(
            &mut self.seat,
            &mut self.adapter,
            &peer,
            (enter.epoch, enter.at),
            decision.answer,
            local,
            now_ns,
        );
        let frame = wire::answer_to_wire(&answer);
        match answer {
            Answer::Admit { generation, .. } => {
                log::info!("desk: admitted {} (generation {generation})", peer.short());
                self.visitor_input = Some(VisitorInput {
                    source: peer,
                    generation,
                    seen: now,
                    aged: Duration::ZERO,
                });
                if self.admit_delay.is_zero() {
                    self.push(id, frame);
                } else {
                    self.delayed.push((now + self.admit_delay, id, frame));
                }
            }
            Answer::Refuse { reason, .. } => {
                log::info!("desk: refused {}: {reason:?}", peer.short());
                self.push(id, frame);
                // A source refused under an older layout revision holds
                // this Mac off until it hears a `Status`. The one the new
                // revision sent may have left before this `Enter` came, so
                // the next tick sends one after the `Refuse` (ADR 0017).
                if reason == Reason::StaleGeometry && enter.layout != self.replica.layout_stamp() {
                    if let Some(link) = self.links.get_mut(&id) {
                        link.status_sent = None;
                    }
                }
            }
        }
    }

    fn target_input(&mut self, daemon: &Arc<Daemon>, id: u64, peer: DeviceId, batch: wire::Batch) {
        let now_ns = self.now_ns();
        let fresh = self.seat.input(&peer, id, batch.generation, now_ns);
        if fresh {
            // Input, not the heartbeats that keep a parked pointer here.
            self.visitor_input = Some(VisitorInput {
                source: peer,
                generation: batch.generation,
                seen: Instant::now(),
                aged: Duration::ZERO,
            });
        }
        let run_active = self.replica.run().active();
        let (conditions, granted) = self.admission(daemon, run_active, &peer);
        let in_desk = {
            let roster = daemon.roster().read().unwrap();
            policy::roster_candidate(roster.state(), &self.me, &peer).is_ok()
        } && policy::entry(&daemon.policy().read().unwrap(), &peer);
        let session = &conditions.session;
        let gates = Gates {
            authenticated: true,
            source_in_desk: in_desk,
            input_granted: granted.input,
            console_unlocked: !conditions.locked() && !session.suspended(Suspension::Session),
            displays_awake: !session.suspended(Suspension::Sleep)
                && !session.suspended(Suspension::Screens)
                && !session.suspended(Suspension::Displays),
            no_locked_use: !session.locked_use(),
            keyboard_allowed: true,
        };
        let visitor = self
            .seat
            .visitor()
            .filter(|v| fresh && v.source() == peer)
            .map(|v| v.panels().to_vec());
        let panels = visitor.clone().unwrap_or_else(|| self.own_panels());
        if visitor.is_some() {
            let first = batch.events.iter().find_map(|e| e.as_ref().ok());
            if let Some((first, _)) = first {
                let motion = batch.events.iter().any(|e| {
                    matches!(
                        e,
                        Ok((
                            DeskEvent {
                                body: DeskBody::Motion { .. },
                                ..
                            },
                            _
                        ))
                    )
                });
                self.diagnostics
                    .batch(peer, now_ns, batch.generation, first.t_source.0, motion);
            }
        }
        for event in batch.events {
            // A conversion failure is counted by the codec, never a protocol
            // error (§4.2).
            let Ok((event, size)) = event else {
                continue;
            };
            let screen = match (&visitor, self.seat.visitor()) {
                (Some(_), Some(v)) => v.screen(&event.body),
                // Not the admitted stream: validation drops it.
                _ => Screen::Inject,
            };
            match screen {
                Screen::Inject => {
                    let received = self
                        .adapter
                        .receive(&peer, gates, &panels, event, size, now_ns);
                    if fresh && received.is_ok() {
                        self.last_injected = Some(now_ns);
                    }
                    if fresh && matches!(received, Err(Refusal::Dropped(_))) {
                        self.diagnostics.dropped(
                            peer,
                            Direction::Inbound,
                            v1::DeskDropBucket::InputRefused,
                        );
                    }
                }
                Screen::Pointer => {
                    if let Some(at) = event.body.at() {
                        self.adapter
                            .place(&peer, &panels, at, conditions.accepts_placement());
                    }
                }
                Screen::Ignore => {}
                Screen::Violation => {
                    if let Some(ended) = self.seat.revoke(Reason::Locked) {
                        self.ended(ended);
                    }
                    break;
                }
            }
        }
    }

    /// The Mac this Mac shares keyboard and mouse with now (§5.5): the Mac
    /// it sends to, or a visitor whose input was seen here in the last
    /// [`OCCUPANT_IDLE`]. A visitor that holds a key or button is one of
    /// them: its source sends `Held` at least every 250 ms while anything
    /// is held, and this Mac releases what it holds after 1 s without
    /// input (R120). A pointer parked here, kept only by heartbeats, is
    /// not.
    fn sharing_with(&self, now: Instant) -> Option<DeviceId> {
        if let Source::Sending { target, .. } = self.source {
            return Some(target);
        }
        let visitor = self.seat.visitor()?;
        let input = self.visitor_input.as_ref()?;
        let idle = now.saturating_duration_since(input.seen) + input.aged;
        (input.source == visitor.source()
            && input.generation == visitor.generation()
            && idle < OCCUPANT_IDLE)
            .then_some(input.source)
    }

    /// An admission ended: release what the visitor holds and tell it when
    /// this Mac ended it.
    fn ended(&mut self, ended: Ended) {
        self.ended_as(ended, Reason::Interrupted);
    }

    /// [`Engine::ended`], with the reason history records when the link
    /// ended under the admission: `INTERRUPTED`, or `INTERFACE_DOWN` when
    /// its lane went down (ADR 0017).
    fn ended_as(&mut self, ended: Ended, interruption: Reason) {
        let trigger = match ended.cause {
            EndCause::Left(_) | EndCause::ReleasedAll(_) => ReleaseTrigger::Returned,
            EndCause::StaleHeartbeat | EndCause::Replaced => ReleaseTrigger::GenerationChanged,
            EndCause::LinkEnded => ReleaseTrigger::PeerLost,
            EndCause::Revoked(Reason::Silence) => ReleaseTrigger::KeepaliveExpired,
            EndCause::Revoked(Reason::LocalInput | Reason::Released) => ReleaseTrigger::TakenBack,
            EndCause::Revoked(Reason::Paused | Reason::Stopped | Reason::Chord) => {
                ReleaseTrigger::DeskStopped
            }
            EndCause::Revoked(Reason::RemoteControlled) => ReleaseTrigger::RemoteControlled,
            EndCause::Revoked(Reason::SecureInput) => ReleaseTrigger::SecureInput,
            EndCause::Revoked(Reason::DisplayChanged) => ReleaseTrigger::DisplaysChanged,
            EndCause::Revoked(_) => ReleaseTrigger::Suspended,
        };
        self.adapter.close_stream(&ended.source, trigger);
        self.last_end = Some(ended.cause);
        let now_ns = self.now_ns();
        match ended.cause {
            EndCause::Revoked(reason) => self.diagnostics.history(
                ended.source,
                Direction::Inbound,
                now_ns,
                v1::DeskHistoryKind::Revoke,
                reason,
            ),
            EndCause::LinkEnded => self.diagnostics.history(
                ended.source,
                Direction::Inbound,
                now_ns,
                v1::DeskHistoryKind::Interruption,
                interruption,
            ),
            _ => {}
        }
        log::info!(
            "desk: {} left this Mac (generation {}, {:?})",
            ended.source.short(),
            ended.generation,
            ended.cause
        );
        if let Some(revoke) = wire::revoke_to_wire(&ended) {
            self.push(ended.link, F::Revoke(revoke));
        }
    }

    /// This Mac's `Status` to each peer linked to it, when it changed.
    fn publish_status(&mut self, daemon: &Arc<Daemon>, status: &SeatStatus) {
        let allow_relay = daemon.policy().read().unwrap().desk.allow_relay;
        let run_active = self.replica.run().active();
        let locked = status.reasons.contains(&Reason::Locked);
        let inbound: Vec<(u64, DeviceId)> = self
            .links
            .iter()
            .filter(|(_, l)| l.dir == Dir::In)
            .map(|(id, l)| (*id, l.peer))
            .collect();
        for (id, peer) in inbound {
            let granted = policy::grants(daemon, &peer, locked, run_active);
            let rights = Rights {
                input: granted.input,
                clipboard: policy::clipboard(daemon, &peer, locked, run_active),
                displays: false,
                relay: allow_relay,
            };
            let mut wire = wire::status_to_wire(status, rights);
            let offer = granted.input
                && status.reasons.is_empty()
                && follows(daemon, peer)
                && self.path(daemon, &peer) == Path::Direct;
            let Some(link) = self.links.get_mut(&id) else {
                continue;
            };
            if offer && link.features.has(Features::LOCK) {
                if link.lock_token == 0 {
                    link.lock_token = rand::random::<u64>() | 1;
                }
            } else {
                link.lock_token = 0;
            }
            wire.lock_token = link.lock_token;
            if link.status_sent.as_ref() != Some(&wire) {
                link.status_sent = Some(wire.clone());
                self.push(id, F::Status(wire));
            }
        }
    }

    // -----------------------------------------------------------------------
    // Source
    // -----------------------------------------------------------------------

    fn source_link(&self) -> Option<u64> {
        match self.source {
            Source::Home => None,
            Source::Entering { link, .. } | Source::Sending { link, .. } => Some(link),
        }
    }

    /// The Mac this Mac's crossing is entering or on.
    fn source_target(&self) -> Option<DeviceId> {
        match self.source {
            Source::Home => None,
            Source::Entering { target, .. } | Source::Sending { target, .. } => Some(target),
        }
    }

    /// Every exit of the source; it sends `ReleaseAll` and `Leave` first
    /// when `notify` (§5.4). A crossing still waiting for its answer is
    /// recorded as timed out (`Silence` past its deadline) or abandoned,
    /// and the events waiting with it are dropped. Returns the crossing
    /// that ended, if there was one.
    fn go_home(&mut self, why: Reason, notify: bool) -> Option<Left> {
        let now = Instant::now();
        self.step_due = true;
        match std::mem::replace(&mut self.source, Source::Home) {
            Source::Home => None,
            Source::Entering {
                target,
                deadline,
                started_ns,
                enter_ns,
                reply,
                pending,
                ..
            } => {
                let result = if why == Reason::Silence && deadline <= now {
                    v1::DeskCrossingResult::TimedOut
                } else {
                    v1::DeskCrossingResult::Abandoned
                };
                let now_ns = self.now_ns();
                self.diagnostics.crossing(
                    target,
                    now_ns,
                    Crossing {
                        started_ns,
                        enter_ns,
                        result,
                        reason: None,
                        generation: 0,
                    },
                );
                if let Some(reply) = reply {
                    let _ = reply.send(Err(format!("{why:?}")));
                }
                Some(Left {
                    target,
                    entering: true,
                    captured: pending.is_some(),
                })
            }
            Source::Sending {
                target,
                link,
                generation,
                sequence,
                captured,
                ..
            } => {
                if notify {
                    self.release_and_leave(link, generation, sequence + 1, why);
                }
                if self.forced_cursor == Some(target) {
                    self.forced_cursor = None;
                }
                if !own_doing(why) {
                    // Wall-clock time: the app expires the row against its
                    // own clock, and the engine's monotonic clock stops
                    // while the Mac sleeps (archived ADR 0436 §3).
                    self.sent_home = Some(v1::DeskEnd {
                        device_id: target.to_hex(),
                        reason: diagnostics::reason_code(why),
                        at_unix_ms: super::now_ms(),
                    });
                }
                Some(Left {
                    target,
                    entering: false,
                    captured,
                })
            }
        }
    }

    fn release_and_leave(&mut self, link: u64, generation: u64, sequence: u64, why: Reason) {
        let reason = wire::reason_to_wire(why);
        self.push(
            link,
            F::ReleaseAll(proto::ReleaseAll {
                generation,
                sequence,
                reason,
            }),
        );
        self.push(
            link,
            F::Leave(proto::Leave {
                generation,
                sequence,
                reason,
            }),
        );
    }

    /// The test handle's crossing into `target`; `reply` hears the
    /// generation, or why not.
    fn source_enter(
        &mut self,
        target: DeviceId,
        reply: Option<oneshot::Sender<Result<u64, String>>>,
    ) {
        let refuse = |reply: Option<oneshot::Sender<Result<u64, String>>>, why: &str| {
            if let Some(reply) = reply {
                let _ = reply.send(Err(why.into()));
            }
        };
        let Some(link) = self.peers.get(&target).and_then(|p| p.outbound) else {
            refuse(reply, "no link");
            return;
        };
        let Some(panel) = self
            .replica
            .topology()
            .panels
            .into_iter()
            .find(|p| p.device == target)
        else {
            refuse(reply, "not on the desk");
            return;
        };
        // Entering the same Mac again replaces this Mac's admission there;
        // another Mac is left first.
        if let Source::Sending {
            target: current,
            link: old,
            generation,
            sequence,
            ..
        } = self.source
        {
            if current != target {
                self.release_and_leave(old, generation, sequence + 1, Reason::None);
            }
        }
        if matches!(self.source, Source::Entering { .. }) {
            self.go_home(Reason::None, false);
        }
        self.source = Source::Home;
        let at = DeskPoint {
            x: panel.frame.x + panel.frame.width / 2.0,
            y: panel.frame.y + panel.frame.height / 2.0,
        };
        let layout = self.replica.layout_stamp();
        self.begin_enter(target, link, at, layout, false, None, reply);
    }

    /// Sends the `Enter` of a crossing into `target` over `link` and waits
    /// for the answer until its timeout ([`enter_timeout`], §4.6).
    #[allow(clippy::too_many_arguments)]
    fn begin_enter(
        &mut self,
        target: DeviceId,
        link: u64,
        at: DeskPoint,
        layout: Stamp,
        pointer_only: bool,
        pending: Option<Pending>,
        reply: Option<oneshot::Sender<Result<u64, String>>>,
    ) {
        let started_ns = self.now_ns();
        self.next_request += 1;
        let request = self.next_request;
        let enter = Enter {
            request,
            epoch: self.replica.run().epoch(),
            layout,
            at,
            pointer_only,
        };
        let rtt = self.links.get(&link).and_then(|l| l.rtt.or(l.legacy_rtt));
        self.push(link, F::Enter(wire::enter_to_wire(&enter)));
        self.source = Source::Entering {
            target,
            link,
            request,
            deadline: Instant::now() + enter_timeout(rtt),
            started_ns,
            enter_ns: self.now_ns(),
            reply,
            pending,
            pointer_only,
        };
        self.step_due = true;
    }

    fn source_admitted(&mut self, id: u64, peer: DeviceId, admit: proto::Admit) {
        let now_ns = self.now_ns();
        let pending = matches!(
            self.source,
            Source::Entering { link, request, .. } if link == id && request == admit.request
        );
        if !pending {
            // A late `Admit`, or one for an older request: free the seat at
            // once (§4.6).
            log::info!(
                "desk: {} admitted request {} too late; leaving",
                peer.short(),
                admit.request
            );
            self.diagnostics.crossing(
                peer,
                now_ns,
                Crossing {
                    started_ns: now_ns,
                    enter_ns: now_ns,
                    result: v1::DeskCrossingResult::LateAdmit,
                    reason: None,
                    generation: admit.generation,
                },
            );
            self.release_and_leave(id, admit.generation, 1, Reason::None);
            return;
        }
        let Source::Entering {
            started_ns,
            enter_ns,
            reply,
            pending,
            pointer_only: asked,
            ..
        } = std::mem::replace(&mut self.source, Source::Home)
        else {
            return;
        };
        self.step_due = true;
        // A locked Mac points wherever it is admitted (R93).
        let pointer_only = admit.pointer_only || asked;
        self.source = Source::Sending {
            target: peer,
            link: id,
            generation: admit.generation,
            sequence: 0,
            pointer_only,
            captured: pending.is_some(),
        };
        self.sent_home = None;
        self.diagnostics.crossing(
            peer,
            now_ns,
            Crossing {
                started_ns,
                enter_ns,
                result: v1::DeskCrossingResult::Admitted,
                reason: None,
                generation: admit.generation,
            },
        );
        if let Some(reply) = reply {
            let _ = reply.send(Ok(admit.generation));
        }
        let Some(pending) = pending else {
            return;
        };
        // Pointing on a Mac the view did not make a cursor target: it is
        // one while this Mac points on it, so the source engine places the
        // cursor rather than moving it (§5.4).
        let cursor = self.pushed.as_ref().is_some_and(|v| v.cursor_target(&peer));
        if pointer_only && !cursor {
            self.forced_cursor = Some(peer);
        }
        // The events that waited at the edge, under the target's generation
        // (§5.4, R14).
        let fallback = self.last_t.unwrap_or(SourceTime(now_ns));
        let (events, dropped) = pending.admit(
            admit.generation,
            self.replica.run().epoch(),
            pointer_only,
            fallback,
        );
        self.capture_dropped = self.capture_dropped.saturating_add(dropped);
        self.capture_push(peer, events);
    }

    fn source_refused(&mut self, id: u64, peer: DeviceId, refuse: proto::Refuse) {
        let pending = matches!(
            self.source,
            Source::Entering { link, request, .. } if link == id && request == refuse.request
        );
        if !pending {
            return;
        }
        let why = reason(refuse.reason);
        if let Source::Entering {
            started_ns,
            enter_ns,
            reply,
            pending,
            ..
        } = std::mem::replace(&mut self.source, Source::Home)
        {
            self.step_due = true;
            let now_ns = self.now_ns();
            self.diagnostics.crossing(
                peer,
                now_ns,
                Crossing {
                    started_ns,
                    enter_ns,
                    result: v1::DeskCrossingResult::Refused,
                    reason: Some(why),
                    generation: 0,
                },
            );
            if let Some(reply) = reply {
                let _ = reply.send(Err(format!("{why:?}")));
            }
            // The source engine comes back, and the Mac is a wall for a
            // while (bridge 4.10).
            if pending.is_some() {
                self.holds.refused(peer, Instant::now());
                self.capture_recall(peer, ReleaseTrigger::TakenBack);
            }
        }
    }

    fn source_revoked(&mut self, id: u64, peer: DeviceId, revoke: proto::Revoke) {
        let current = matches!(
            self.source,
            Source::Sending { link, generation, .. } if link == id && generation == revoke.generation
        );
        if current {
            let why = reason(revoke.reason);
            self.last_revoke = Some(why);
            let left = self.go_home(why, false);
            let now_ns = self.now_ns();
            self.diagnostics.history(
                peer,
                Direction::Outbound,
                now_ns,
                v1::DeskHistoryKind::Revoke,
                why,
            );
            log::info!("desk: sent back home: {why:?}");
            if left.is_some_and(|l| l.captured) {
                self.capture_recall(peer, ReleaseTrigger::TakenBack);
            }
        }
    }

    /// The test handle's events for the Mac it is on.
    fn source_send(&mut self, epoch: Option<Epoch>, bodies: Vec<DeskBody>) -> bool {
        let Source::Sending {
            target,
            link,
            generation,
            sequence,
            ..
        } = self.source
        else {
            return false;
        };
        let Some(outbox) = self.links.get(&link).and_then(|l| l.input_out.clone()) else {
            return false;
        };
        let epoch = epoch.unwrap_or_else(|| self.replica.run().epoch());
        // The source's engine clock in nanoseconds (R13).
        let t_source = SourceTime(self.now_ns());
        let mut next = sequence;
        let mut fits = true;
        for body in bodies {
            next += 1;
            let event = DeskEvent {
                epoch,
                generation,
                sequence: next,
                t_source,
                body,
            };
            if outbox.push(event).is_err() {
                fits = false;
                break;
            }
        }
        if let Source::Sending { sequence, .. } = &mut self.source {
            *sequence = next;
        }
        if !fits {
            // A discrete event that does not fit: release and go Home
            // (§4.7).
            self.diagnostics.dropped(
                target,
                Direction::Outbound,
                v1::DeskDropBucket::InputOverloaded,
            );
            self.go_home(Reason::Overloaded, true);
        }
        fits
    }

    // -----------------------------------------------------------------------
    // This Mac's capture (ADR 0017, S9 part 3)
    // -----------------------------------------------------------------------

    /// What this Mac's source engine emitted, in its order (bridge 4).
    /// Events, placements and releases count only while the desk is shared
    /// and the adapter armed for the run.
    fn capture_output(&mut self, daemon: &Arc<Daemon>, output: Outgoing) {
        self.step_due = true;
        let armed = self.armed.is_some() && self.armed == self.sharing.active();
        match output {
            Outgoing::Escape(escape) => self.capture_escape(daemon, escape),
            // This Mac's own hardware took it back from a visitor (R8 item
            // 1, §5.6 rule 1); the engine thread closed its stream. Its own
            // input is home by then, even when the `Ended` comes before the
            // release of the Mac it came back from.
            Outgoing::Ended { source, device } => {
                let visiting = self.seat.visitor().is_some_and(|v| v.source() == source);
                if device == self.me && visiting {
                    if let Some(ended) = self.seat.revoke(Reason::LocalInput) {
                        self.ended(ended);
                    }
                }
            }
            // The engine thread re-reads the displays and reports them.
            Outgoing::DisplaysChanged => {}
            Outgoing::Input { target, event } if armed => {
                self.last_t = Some(event.t_source);
                self.capture_event(target, Captured::Input(event));
            }
            Outgoing::Place { target, at } if armed => {
                self.capture_event(target, Captured::Place(at));
            }
            Outgoing::Release { target, .. } if armed => self.capture_release(target),
            Outgoing::Input { .. } | Outgoing::Place { .. } | Outgoing::Release { .. } => {}
        }
    }

    /// A captured event or placement for `target` (bridge 4.1-4.4, 4.6,
    /// 4.7).
    fn capture_event(&mut self, target: DeviceId, item: Captured) {
        // Events that route home are re-injected on the engine thread
        // (R107).
        if target == self.me {
            return;
        }
        // The source engine was recalled from `target` and has not left it
        // yet: nothing is buffered for it.
        if self.recalling == Some(target) {
            self.capture_dropped = self.capture_dropped.saturating_add(1);
            return;
        }
        // Routing to another Mac, it has left the one it was recalled from.
        self.end_recall();
        // The source engine releases a Mac before it enters the next; if
        // that was not seen, this event stands for it.
        if let Some(current) = self.source_target() {
            if current != target {
                self.capture_release(current);
            }
        }
        match &mut self.source {
            Source::Home => self.capture_enter(target, item),
            Source::Entering {
                pending: Some(pending),
                ..
            } => {
                let enqueued = match item {
                    Captured::Input(event) => pending.input(event),
                    Captured::Place(at) => pending.place(at),
                };
                // A discrete event that does not fit (R32).
                if enqueued == Enqueued::Reset {
                    self.overloaded(target);
                }
            }
            // The test handle's crossing: nothing captured goes with it.
            Source::Entering { .. } => {
                self.capture_dropped = self.capture_dropped.saturating_add(1);
            }
            Source::Sending { .. } => self.capture_send(target, item),
        }
    }

    /// The first event for `target` while Home: its `Enter`, the event
    /// waiting at the edge (bridge 4.1). Without a link and an input
    /// stream the source engine comes back and the Mac is a wall for a
    /// while.
    fn capture_enter(&mut self, target: DeviceId, item: Captured) {
        let at = match &item {
            Captured::Input(event) => event.body.at(),
            Captured::Place(at) => Some(*at),
        }
        .or_else(|| {
            self.pinned
                .1
                .panels
                .iter()
                .find(|p| p.device == target)
                .map(|p| DeskPoint {
                    x: p.frame.x + p.frame.width / 2.0,
                    y: p.frame.y + p.frame.height / 2.0,
                })
        });
        let link = self
            .peers
            .get(&target)
            .and_then(|p| p.outbound)
            .filter(|id| self.links.get(id).is_some_and(|l| l.input_out.is_some()));
        let (Some(at), Some(link)) = (at, link) else {
            log::info!("desk: {} cannot be entered now", target.short());
            self.holds.refused(target, Instant::now());
            self.capture_recall(target, ReleaseTrigger::PeerLost);
            return;
        };
        let pointer_only = self
            .pushed
            .as_ref()
            .is_some_and(|v| v.cursor_target(&target) || v.pointer_source(&self.me));
        let mut pending = Pending::new(self.replica.run().epoch());
        match item {
            Captured::Input(event) => pending.input(event),
            Captured::Place(at) => pending.place(at),
        };
        let layout = self.pinned.0;
        self.begin_enter(target, link, at, layout, pointer_only, Some(pending), None);
    }

    /// One captured event or placement for the Mac this Mac sends to or
    /// points on, under its generation and the next sequence (bridge 4.4).
    fn capture_send(&mut self, target: DeviceId, item: Captured) {
        let Source::Sending {
            generation,
            sequence,
            pointer_only,
            ..
        } = self.source
        else {
            return;
        };
        let mut event = match item {
            Captured::Input(event) => event,
            Captured::Place(at) => DeskEvent {
                epoch: Epoch::default(),
                generation: 0,
                sequence: 0,
                t_source: self.last_t.unwrap_or(SourceTime(self.now_ns())),
                body: DeskBody::Motion {
                    at,
                    delta: muster_desk::Delta::ZERO,
                },
            },
        };
        // Pointing carries plain motion only (R92).
        if pointer_only && !matches!(event.body, DeskBody::Motion { .. }) {
            self.capture_dropped = self.capture_dropped.saturating_add(1);
            return;
        }
        event.epoch = self.replica.run().epoch();
        event.generation = generation;
        event.sequence = sequence + 1;
        self.capture_push(target, vec![event]);
    }

    /// Puts `events`, stamped for the admission, on the crossing's input
    /// stream. A discrete event that does not fit sends the target
    /// `ReleaseAll` and `Leave` and recalls the source engine (R32, §4.7).
    fn capture_push(&mut self, target: DeviceId, events: Vec<DeskEvent>) {
        let Source::Sending { link, sequence, .. } = self.source else {
            return;
        };
        let outbox = self.links.get(&link).and_then(|l| l.input_out.clone());
        let mut last = sequence;
        let mut fits = outbox.is_some();
        if let Some(outbox) = outbox {
            for event in events {
                let next = event.sequence;
                if outbox.push(event).is_err() {
                    fits = false;
                    break;
                }
                last = next;
            }
        }
        if let Source::Sending { sequence, .. } = &mut self.source {
            *sequence = last;
        }
        if !fits {
            self.overloaded(target);
        }
    }

    /// The crossing into `target` overflowed its bound (R32): Home with
    /// `OVERLOADED`, and the source engine is recalled.
    fn overloaded(&mut self, target: DeviceId) {
        self.diagnostics.dropped(
            target,
            Direction::Outbound,
            v1::DeskDropBucket::InputOverloaded,
        );
        self.go_home(Reason::Overloaded, true);
        self.capture_recall(target, ReleaseTrigger::StreamReset);
    }

    /// The source engine left `target` (bridge 4.5): it moved on, came
    /// home, was disarmed, or answered a recall. A Mac it is on hears
    /// `ReleaseAll` and `Leave`, with `SECURE_INPUT` while Secure Input is
    /// on; a crossing still entering is abandoned, and a late `Admit` is
    /// answered as one.
    fn capture_release(&mut self, target: DeviceId) {
        if self.recalling == Some(target) {
            self.end_recall();
        }
        let why = if self.secure_input {
            Reason::SecureInput
        } else {
            Reason::None
        };
        match self.source {
            Source::Sending { target: on, .. } if on == target => {
                self.go_home(why, true);
            }
            Source::Entering { target: on, .. } if on == target => {
                self.go_home(Reason::None, false);
            }
            _ => {}
        }
    }

    /// The source comes home from a Mac this Mac no longer shares with, or
    /// no longer holds an entry for (ADR 0017): a share turned off stops
    /// both directions within the same tick budget, as the seat's recheck
    /// revokes that Mac's visit here. The Mac is told `GRANT_REVOKED` with
    /// its `ReleaseAll` and `Leave`, the captured source engine is
    /// recalled, and the capture walls the Mac from then on.
    fn leave_unshared(&mut self, daemon: &Daemon) {
        let Some(target) = self.source_target() else {
            return;
        };
        if policy::shared(&daemon.policy().read().unwrap(), &target) {
            return;
        }
        log::info!(
            "desk: this Mac no longer shares with {}: coming home",
            target.short()
        );
        // This Mac's own share turned off: nothing new for the app to
        // report. An earlier end stays: a source only entering was never
        // admitted, and the admission of a sending one already cleared it.
        let kept = self.sent_home.clone();
        let left = self.go_home(Reason::GrantRevoked, true);
        self.sent_home = kept;
        if let Some(left) = left {
            if left.captured {
                self.capture_recall(left.target, ReleaseTrigger::TakenBack);
            }
        }
    }

    /// Takes the source engine back from `target` with `trigger`, if it is
    /// still there (bridge 4.10); its outputs for `target` are dropped
    /// until it is seen leaving or routing elsewhere.
    fn capture_recall(&mut self, target: DeviceId, trigger: ReleaseTrigger) {
        self.recalling = Some(target);
        if self.recalls.len() >= RECALLS_KEPT {
            self.recalls.pop_front();
        }
        self.recalls.push_back((target, trigger));
        self.adapter.recall(&target, trigger);
        self.step_due = true;
    }

    /// The source engine was seen leaving the Mac it was recalled from, or
    /// routing elsewhere, or capture was disarmed: it is recalled no more.
    /// A recall still waiting for room on the engine thread is dropped, or
    /// it would undo a later crossing into that Mac.
    fn end_recall(&mut self) {
        if let Some(target) = self.recalling.take() {
            self.adapter.forget_recall(&target);
        }
    }

    /// An escape: local control was restored on this Mac (R87, R90). The
    /// sharing policy decides what it means, whatever the source engine
    /// suggested: the chord stops the run on every Mac; the third
    /// interruption within 60 s turns sharing off with `stopped_reason`
    /// "interrupted" (§5.9).
    fn capture_escape(&mut self, daemon: &Arc<Daemon>, escape: Escape) {
        let now_ns = self.now_ns();
        let wanted = self.sharing.wanted();
        let commands = self.sharing.on_escape(&escape, now_ns);
        self.run_sharing(daemon, commands);
        if let EscapeKind::Chord(_) = escape.kind {
            self.chord();
        }
        let repeated = self
            .sharing
            .last_pause()
            .is_some_and(|p| matches!(p.reason, PauseReason::RepeatedInterruptions(_)));
        if wanted && !self.sharing.wanted() && repeated {
            interrupted_off(daemon);
        }
    }

    /// The release chord (R90): the run stops on every Mac and stays
    /// stopped until Resume.
    fn chord(&mut self) -> bool {
        match self.replica.chord() {
            Ok(_) => {
                self.broadcast_doc(None);
                self.run_changed(
                    Transition {
                        was_active: true,
                        active: false,
                        epoch_changed: false,
                    },
                    Reason::Chord,
                );
                true
            }
            Err(error) => {
                log::warn!("desk: chord not written: {error}");
                false
            }
        }
    }

    /// This Mac's own hardware took it back (§5.6 rule 1): while its own
    /// input is home, a visitor is revoked with `LOCAL_INPUT`.
    fn local_takeover(&mut self) {
        if matches!(self.source, Source::Home) {
            if let Some(ended) = self.seat.revoke(Reason::LocalInput) {
                self.ended(ended);
            }
        }
    }

    /// One step of this Mac's sharing (bridge 3, 6): the pinned layout and
    /// the holds, this Mac's own state, the owner's switch and the run,
    /// re-arming, and the view, given to the adapter when it changed.
    fn sharing_step(&mut self, daemon: &Arc<Daemon>) {
        self.step_due = false;
        let now = Instant::now();
        let now_ns = self.now_ns();
        let run_active = self.replica.run().active();
        let epoch = self.replica.run().epoch();
        if matches!(self.source, Source::Home) {
            self.pinned = (self.replica.layout_stamp(), self.replica.topology());
        }
        self.holds.basis(self.replica.layout_stamp(), epoch);
        self.holds.expire(now);
        let conditions = self.conditions(daemon, run_active);
        let mut commands = Vec::new();

        // This Mac's own availability and readiness (R91, R143). Other
        // Macs' changes only change the view: the policy's desk-wide
        // pauses are not this Mac's to take.
        let own = capture::own_member(self.me, &conditions);
        if let Some(before) = self.own.replace(own) {
            if before != own {
                commands.extend(match conditions.adapter {
                    ReadinessState::Failed(failure) if before.ready => {
                        self.sharing.adapter_failed(failure, now_ns)
                    }
                    _ => self.sharing.availability_changed(now_ns),
                });
            }
        }
        // The owner's switch and the run register (R90).
        let on = conditions.enabled && run_active;
        if on != self.switched_on {
            self.switched_on = on;
            if on {
                self.fresh = true;
                let members = self.view(daemon, &conditions, now).members;
                commands.extend(self.sharing.start(&members, || epoch));
            } else if self.sharing.wanted() || self.sharing.active().is_some() {
                let reason = if conditions.enabled {
                    PauseReason::Chord
                } else {
                    PauseReason::Owner
                };
                commands.extend(self.sharing.pause(reason, false, now_ns));
            }
        }
        // A desk armed under another run re-arms under this one.
        if self.sharing.active().is_some_and(|active| active != epoch) {
            commands.extend(self.sharing.pause(PauseReason::Availability, true, now_ns));
        }
        self.run_sharing(daemon, commands);
        if !self.sharing.wanted() && self.armed.is_none() {
            return;
        }
        let mut view = self.view(daemon, &conditions, now);
        let commands = self.sharing.resume_if_ready(&view.members, || epoch);
        if !commands.is_empty() {
            self.run_sharing(daemon, commands);
            view = self.view(daemon, &conditions, now);
        }
        if self.armed.is_some() && self.pushed.as_ref() != Some(&view) {
            self.adapter.set_view(&view);
            self.pushed = Some(view);
        }
    }

    fn run_sharing(&mut self, daemon: &Arc<Daemon>, commands: Vec<SharingCommand>) {
        for command in commands {
            match command {
                SharingCommand::Arm { epoch } => self.capture_arm(daemon, epoch),
                SharingCommand::Disarm { trigger } => {
                    let stop_tap = !self.sharing.wanted();
                    self.capture_disarm(trigger, stop_tap);
                }
                // Desk-wide dimming arrives with S12.
                SharingCommand::RestoreDimming => {}
            }
        }
    }

    /// Arms this Mac's capture for `epoch` (bridge 6.2): only while sharing
    /// is on, the run active, the adapter ready and this Mac available or
    /// pointer-only, and never while Flowbar's Universal Control is
    /// connected (D2, §14 item 16), which turns sharing off instead.
    fn capture_arm(&mut self, daemon: &Arc<Daemon>, epoch: Epoch) {
        let now = Instant::now();
        let run_active = self.replica.run().active();
        let conditions = self.conditions(daemon, run_active);
        let own = capture::own_member(self.me, &conditions);
        if !(conditions.enabled && run_active && own.ready && own.state != MacState::Unavailable) {
            log::debug!("desk: capture not armed: this Mac cannot share now");
            return;
        }
        // Once per arm: listing the processes is quick, and an arm is rare.
        let processes = daemon.desk.processes();
        if super::flowbar::universal_control_live(&processes.named(super::flowbar::INPUT_HELPER)) {
            log::warn!("desk: Flowbar's Universal Control is connected; capture not armed");
            super::flowbar::found(daemon, true);
            return;
        }
        let fresh = std::mem::take(&mut self.fresh);
        let view = self.view(daemon, &conditions, now);
        if let Some(ack) = self.adapter.capture_arm(epoch, &view, fresh) {
            self.capture_ack(ack);
        }
        if self.armed.is_some() {
            self.pushed = Some(view);
        }
    }

    /// Disarms this Mac's capture (bridge 6.2): a crossing it made comes
    /// home and is released on its target (R96).
    fn capture_disarm(&mut self, trigger: ReleaseTrigger, stop_tap: bool) {
        let captured = matches!(
            self.source,
            Source::Entering {
                pending: Some(_),
                ..
            } | Source::Sending { captured: true, .. }
        );
        if captured {
            let why = if self.secure_input {
                Reason::SecureInput
            } else {
                Reason::None
            };
            self.go_home(why, true);
        }
        self.end_recall();
        self.pushed = None;
        // Capture is off from the request on: what the source engine
        // emits until the engine thread runs the disarm no longer counts
        // (R96), and an arm the disarm overtook is answered to nobody.
        if self.armed.take().is_some() {
            log::info!("desk: this Mac's capture is disarmed");
        }
        if let Some(ack) = self.adapter.capture_disarm(trigger, stop_tap) {
            self.capture_ack(ack);
        }
    }

    fn capture_ack(&mut self, ack: CaptureAck) {
        match ack {
            CaptureAck::Armed { epoch } => {
                log::info!("desk: this Mac's capture is armed");
                self.armed = Some(epoch);
            }
            CaptureAck::NotArmed { caps } => {
                log::info!("desk: this Mac's capture is not armed: it cannot send ({caps:?})");
                self.armed = None;
            }
            // `capture_disarm` already took it.
            CaptureAck::Disarmed => log::debug!("desk: the source engine is disarmed"),
        }
    }

    /// The view of the desk for this Mac's source engine (bridge 3) over
    /// the pinned layout.
    fn view(&self, daemon: &Daemon, conditions: &Conditions, now: Instant) -> CaptureView {
        let (stamp, topology) = &self.pinned;
        let devices: BTreeSet<DeviceId> = topology
            .panels
            .iter()
            .map(|p| p.device)
            .filter(|d| *d != self.me)
            .collect();
        let candidates: BTreeSet<DeviceId> = {
            let roster = daemon.roster().read().unwrap();
            devices
                .iter()
                .copied()
                .filter(|d| policy::roster_candidate(roster.state(), &self.me, d).is_ok())
                .collect()
        };
        // Only a Mac this Mac shares with counts (ADR 0017): one whose share
        // is off is a wall from the next crossing, as it cannot come here.
        let entries: BTreeSet<DeviceId> = {
            let policy = daemon.policy().read().unwrap();
            devices
                .iter()
                .copied()
                .filter(|d| policy::shared(&policy, d))
                .collect()
        };
        let admitted = match self.source {
            Source::Sending { target, .. } => Some(target),
            _ => None,
        };
        let peers: Vec<PeerFacts> = devices
            .iter()
            .map(|device| {
                let state = self.peers.get(device);
                let outbound = state
                    .and_then(|s| s.outbound)
                    .and_then(|l| self.links.get(&l));
                let linked_out = outbound.is_some();
                let status = state.and_then(|s| s.status.clone());
                // Only a linked Mac has a path; one that does not allow a
                // relayed path must be reached directly (§14 item 9). A
                // desk lane is never relayed (ADR 0017).
                let relay_ok = !linked_out
                    || outbound.is_some_and(|l| l.carrier.on_lane())
                    || status.as_ref().is_none_or(|s| s.rights.relay)
                    || self.path(daemon, device) == Path::Direct;
                PeerFacts {
                    device: *device,
                    entry: entries.contains(device),
                    candidate: candidates.contains(device),
                    incompatible: state
                        .and_then(|s| s.incompatible_until)
                        .is_some_and(|until| now < until),
                    linked_out,
                    status,
                    relay_ok,
                    admitted_here: admitted == Some(*device),
                    pointing_here: self.forced_cursor == Some(*device),
                }
            })
            .collect();
        capture::classify(
            self.me,
            topology,
            *stamp,
            conditions,
            &peers,
            &self.holds,
            self.source_target(),
            now,
        )
    }

    // -----------------------------------------------------------------------
    // Tick
    // -----------------------------------------------------------------------

    fn lock_tick(&mut self, daemon: &Daemon, conditions: &Conditions, now: u64) {
        let (edge, power) = self.feed.lock_edges();
        if power != self.lock_edges.1 {
            self.locks.power_changed(now);
        }
        let sleeping = conditions.session.suspended(Suspension::Sleep);
        let publish = conditions.locked()
            && conditions.enabled
            && conditions.run_active
            && !conditions.covered
            && !conditions.blackout
            && !conditions.remote_controlled()
            && !conditions.session.locked_use()
            && !daemon.locked_use.recently_relocked()
            && follows(daemon, self.me);
        if edge != self.lock_edges.0 && publish {
            let idle = self
                .last_local
                .max(self.last_injected)
                .map_or(u64::MAX, |t| now.saturating_sub(t));
            self.locks.screen_did_lock(now, idle);
        }
        self.lock_edges = (edge, power);
        if self
            .locks
            .poll(now, sleeping, publish, !self.links.is_empty())
            != Some(true)
        {
            return;
        }
        let targets: Vec<_> = self
            .links
            .iter()
            .filter_map(|(&id, link)| {
                (link.dir == Dir::Out
                    && link.features.has(Features::LOCK)
                    && link.lock_token != 0
                    && self.path(daemon, &link.peer) == Path::Direct
                    && policy::grants(daemon, &link.peer, false, conditions.run_active).input)
                    .then_some((id, link.lock_token))
            })
            .collect();
        for (id, token) in targets {
            self.push(id, F::Lock(proto::LockRequest { id: token }));
        }
    }

    fn receive_lock(&mut self, daemon: &Daemon, id: u64, peer: DeviceId, token: u64) {
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        if !link.features.has(Features::LOCK) || !consume_lock(&mut link.lock_token, token) {
            return;
        }
        let now = self.now_ns();
        let (conditions, granted) = self.admission(daemon, self.replica.run().active(), &peer);
        if !granted.input
            || !conditions.reasons().is_empty()
            || !follows(daemon, peer)
            || self.path(daemon, &peer) != Path::Direct
            || self
                .lock_requested_at
                .is_some_and(|at| now.saturating_sub(at) < 5_000_000_000)
            || !self
                .locks
                .lock_requested(now, peer, conditions.locked(), true)
        {
            return;
        }
        self.lock_requested_at = Some(now);
        // The production session feed is attached only to Spec::Mac. Never
        // invoke a physical OS lock from either fake adapter.
        #[cfg(target_os = "macos")]
        if Arc::ptr_eq(&self.feed, &daemon.desk.feed())
            && !muster_platform::macos::locked_use::lock_now()
        {
            self.locks.lock_failed(peer);
        }
    }

    fn tick(&mut self, daemon: &Arc<Daemon>) {
        let now = Instant::now();
        let now_ns = self.now_ns();
        self.refresh_members(daemon);

        let due: Vec<(u64, F)> = {
            let (due, later) = self
                .delayed
                .drain(..)
                .partition::<Vec<_>, _>(|(at, _, _)| *at <= now);
            self.delayed = later;
            due.into_iter().map(|(_, id, frame)| (id, frame)).collect()
        };
        for (id, frame) in due {
            self.push(id, frame);
        }

        // Inventories and documents whose peer's turn has come (§4.7).
        self.apply_waiting(daemon, now);

        for state in self.peers.values_mut() {
            let (expired, waiting) = state
                .parked
                .drain(..)
                .partition::<Vec<_>, _>(|p| p.until <= now);
            state.parked = waiting;
            for parked in expired {
                parked.stream.reset(UNBOUND_CODE);
            }
        }

        // The target: silence, keepalive, this Mac's state, its `Status`.
        if let Some(ended) = self.seat.tick(now_ns) {
            self.ended(ended);
        }
        let run_active = self.replica.run().active();
        let enabled = super::shares(daemon);
        self.adapter.tick(now_ns, enabled);
        // This Mac's own use while it shares (R151).
        if self.sharing.wanted() {
            if let Some(sample) = self.adapter.sample_local_use() {
                self.local_sample(sample);
            }
        }
        // The visitor's grant and this Mac's conditions from one reading: a
        // switch turned off between two readings would revoke the visit
        // with GRANT_REVOKED instead of PAUSED.
        let conditions = match self.seat.visitor().map(|v| v.source()) {
            Some(source) => {
                let (conditions, granted) = self.admission(daemon, run_active, &source);
                if let Some(ended) = self.seat.recheck(&conditions, granted) {
                    self.ended(ended);
                }
                conditions
            }
            None => self.conditions(daemon, run_active),
        };
        let status = self.seat.status(&conditions, self.local_use(), now_ns);
        // A new layout revision sends `Status` again on every inbound link,
        // even unchanged: a source that this Mac refused for stale geometry
        // a moment ago holds it off until a `Status` arrives, and can now
        // cross under the revision both hold (ADR 0017).
        let layout = self.replica.layout_stamp();
        if layout != self.status_layout {
            self.status_layout = layout;
            for link in self.links.values_mut().filter(|l| l.dir == Dir::In) {
                link.status_sent = None;
            }
        }
        self.publish_status(daemon, &status);
        self.lock_tick(daemon, &conditions, now_ns);
        if self.placing.as_ref().is_some_and(|p| p.until <= now) {
            self.placing = None;
        }
        if self.enabled && !conditions.enabled {
            self.diagnostics
                .history_all(now_ns, v1::DeskHistoryKind::Pause, Reason::Paused);
        }
        self.enabled = conditions.enabled;
        self.clip_tick(daemon, conditions.locked(), now);

        // The source: the `Enter` timeout (treated as a `Refuse`, §4.6),
        // silence, Pause ([`source_exit`]). A captured crossing that timed
        // out or went silent recalls the source engine (bridge 4.10); a Mac
        // that never answered is a wall for a while, and one whose link
        // went silent is a wall until it links again and sends its `Status`
        // first (§4.6 step 5), as if the link had closed: its link and its
        // last `Status`, which may still show it free, stay until the link
        // times out. A pause disarms the capture.
        let home = match &self.source {
            Source::Entering { deadline, link, .. } => source_exit(
                Some(*deadline),
                self.links.get(link).map(|l| l.heard),
                conditions.enabled,
                now,
            ),
            Source::Sending { link, .. } => source_exit(
                None,
                self.links.get(link).map(|l| l.heard),
                conditions.enabled,
                now,
            ),
            Source::Home => None,
        };
        if let Some((why, link_silent)) = home {
            if let Some(left) = self.go_home(why, true) {
                if left.captured && why == Reason::Silence {
                    if link_silent {
                        self.holds.link_lost(left.target, now);
                    } else if left.entering {
                        self.holds.timed_out(left.target, now);
                    }
                    self.capture_recall(left.target, ReleaseTrigger::PeerLost);
                }
            }
        }
        self.leave_unshared(daemon);

        self.tick_links(now);
        if self.replica.rearrange_due() {
            self.rearrange();
        }
        self.lanes_tick(daemon);
        self.connect_due(daemon, now);
        self.sharing_step(daemon);
        self.publish_run();
        daemon.desk.set_sharing(self.sharing_with(Instant::now()));
        self.persist(daemon);
        self.publish_changes(daemon);
    }

    /// Writes the members' inventories that changed to kv
    /// `desk.inventory.<device>`, and the document to kv `desk.doc` if it
    /// changed (§9).
    fn persist(&mut self, daemon: &Arc<Daemon>) {
        if !self.unsaved.is_empty() {
            let edit = daemon.desk.edit();
            let kv = DeskStore::new(daemon.store());
            for peer in std::mem::take(&mut self.unsaved) {
                let Some(latest) = self.replica.cached_inventory(&peer) else {
                    continue;
                };
                if let Err(error) = kv.put_inventory(&edit, &peer, &wire::inventory_to_wire(latest))
                {
                    log::warn!("desk: displays of {} not persisted: {error}", peer.short());
                }
            }
        }
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let Stored {
            doc,
            own_basis,
            run_delivery,
        } = self.replica.stored();
        let record = StoredDoc {
            doc: wire::doc_to_wire(&doc),
            own_basis: own_basis.as_ref().map(wire::inventory_to_wire),
            run_delivery: match run_delivery {
                Delivery::Here => "here".into(),
                Delivery::Peer(peer) => peer.to_hex(),
                Delivery::Unknown => "unknown".into(),
            },
        };
        let edit = daemon.desk.edit();
        if let Err(error) = DeskStore::new(daemon.store()).put_doc(&edit, &record) {
            log::warn!("desk: the desk document was not persisted: {error}");
        }
    }

    /// Tells `DeskRequest.watch` when the engine's half of the status
    /// changed. Round-trip times alone do not count.
    fn publish_changes(&mut self, daemon: &Arc<Daemon>) {
        let mut status = self.status(daemon, false);
        for peer in &mut status.peers {
            peer.rtt_us = 0;
            if let Some(lane) = &mut peer.lane {
                lane.rtt_us = 0;
            }
        }
        if self.published.as_ref() != Some(&status) {
            self.published = Some(status);
            let _ = daemon.changed.send(());
        }
    }

    fn refresh_members(&mut self, daemon: &Arc<Daemon>) {
        let members: Vec<DeviceId> = {
            let roster = daemon.roster().read().unwrap();
            roster
                .state()
                .active_members()
                .map(|m| m.record.device_id)
                .filter(|id| policy::roster_candidate(roster.state(), &self.me, id).is_ok())
                .collect()
        };
        let entries: Vec<DeviceId> = daemon
            .policy()
            .read()
            .unwrap()
            .desk
            .grants
            .keys()
            .copied()
            .collect();
        if self
            .replica
            .members()
            .iter()
            .copied()
            .ne(members.iter().copied().collect::<BTreeSet<_>>())
        {
            self.replica.set_members(members.iter().copied());
        }
        if self
            .replica
            .entries()
            .iter()
            .copied()
            .ne(entries.iter().copied().collect::<BTreeSet<_>>())
        {
            self.replica.set_entries(entries.iter().copied());
        }
        // An invite waits only for a Mac this Mac still holds an entry for.
        self.invites.retain(|peer, _| entries.contains(peer));
        // A peer that left the roster, or this Mac's entry for it, loses
        // its links.
        let stale: Vec<u64> = self
            .links
            .iter()
            .filter(|(_, l)| {
                !members.contains(&l.peer) || (l.dir == Dir::Out && !entries.contains(&l.peer))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.close_link(id, CLOSE_CODE, "no longer a desk candidate or entry");
        }
    }

    fn tick_links(&mut self, now: Instant) {
        let source = match self.source {
            Source::Home | Source::Entering { .. } => None,
            Source::Sending {
                link, generation, ..
            } => Some((link, generation)),
        };
        let visitor = self.seat.visitor().map(|v| (v.link(), v.generation()));
        let mut close = Vec::new();
        for (id, link) in &mut self.links {
            if now.saturating_duration_since(link.heard) > LINK_SILENCE {
                close.push((*id, "silent for 3 s"));
                continue;
            }
            if link.control.blocked(now) || link.input_out.as_ref().is_some_and(|i| i.blocked(now))
            {
                self.diagnostics.dropped(
                    link.peer,
                    link.dir.direction(),
                    v1::DeskDropBucket::ControlBlocked,
                );
                close.push((*id, "blocked for over 1 s"));
                continue;
            }
            let busy = match link.dir {
                Dir::In => visitor.filter(|(l, _)| l == id),
                // Never queue generation zero behind Enter. The first
                // admitted input on its separate stream can overtake that
                // heartbeat, which would then release a valid admission.
                Dir::Out if matches!(self.source, Source::Entering { link, .. } if link == *id) => {
                    continue;
                }
                Dir::Out => source.filter(|(l, _)| l == id),
            };
            let interval = if busy.is_some() {
                HEARTBEAT_BUSY
            } else {
                HEARTBEAT_IDLE
            };
            if now.saturating_duration_since(link.heartbeat_sent) < interval {
                continue;
            }
            link.heartbeat_seq += 1;
            link.heartbeat_sent = now;
            // The clock at the push itself, for the round trip and the hold
            // alike: the tick's own work before this is not the path's.
            let pushed = Instant::now();
            link.sent.push_back((link.heartbeat_seq, pushed));
            while link.sent.len() > 16 {
                link.sent.pop_front();
            }
            // How long the peer's last `seq` waited here, so the peer can
            // leave it out of its round trip (ADR 0017).
            let echo_held_us = match link.peer_seq_at {
                Some(at) if link.peer_seq != 0 => {
                    Some(micros(pushed.saturating_duration_since(at)))
                }
                _ => None,
            };
            let heartbeat = proto::Heartbeat {
                seq: link.heartbeat_seq,
                echo: link.peer_seq,
                rtt_us: link.rtt.map_or(0, micros),
                generation: busy.map_or(0, |(_, generation)| generation),
                echo_held_us,
            };
            if link.control.push(F::Heartbeat(heartbeat)) == Pushed::Full {
                close.push((*id, "its control queue is full"));
            }
        }
        // A silent peer reads nothing either, and a blocked or full queue
        // will not drain: none of them waits for its writer.
        for (id, why) in close {
            self.abort_link(id, CLOSE_CODE, why);
        }
    }

    /// Opens this Mac's link to every candidate it holds an entry for, over
    /// the carrier the pair needs (ADR 0017). A pair bound to a lane that is
    /// down is not dialed and uses no attempt: it links once the lane is up.
    fn connect_due(&mut self, daemon: &Arc<Daemon>, now: Instant) {
        let entries: Vec<DeviceId> = {
            let roster = daemon.roster().read().unwrap();
            let policy = daemon.policy().read().unwrap();
            policy
                .desk
                .grants
                .keys()
                .copied()
                // A grant can arrive after refresh_members, including
                // between ticks on a lane-up event. Do not solicit the
                // first inventory until the arranger includes this peer.
                .filter(|peer| self.replica.entries().contains(peer))
                .filter(|peer| policy::roster_candidate(roster.state(), &self.me, peer).is_ok())
                .collect()
        };
        for peer in entries {
            let state = self.peers.entry(peer).or_default();
            if state.outbound.is_some()
                || state.connecting
                || state.incompatible_until.is_some_and(|until| now < until)
                || state.next_attempt.is_some_and(|at| now < at)
            {
                continue;
            }
            let (need, status) = self.need(daemon, &peer);
            let lane = need.wants_lane() && status.lane.is_some();
            if need == Need::Lane && !lane {
                continue;
            }
            let state = self.peers.entry(peer).or_default();
            state.connecting = true;
            let nonce = rand::random::<u64>() | 1;
            let hello = self.hello(StreamRole::Control, nonce);
            tokio::spawn(service::connect(
                self.daemon.clone(),
                self.adverts.clone(),
                peer,
                hello,
                lane,
                self.tx.clone(),
            ));
        }
    }

    // -----------------------------------------------------------------------
    // The owner's requests and the tests
    // -----------------------------------------------------------------------

    fn command(&mut self, daemon: &Arc<Daemon>, command: Command) {
        match command {
            Command::Snapshot(reply) => {
                let _ = reply.send(self.snapshot());
            }
            Command::Status { diagnostics, reply } => {
                let _ = reply.send(self.status(daemon, diagnostics));
            }
            Command::Enter { target, reply } => self.source_enter(target, Some(reply)),
            Command::Send {
                epoch,
                bodies,
                reply,
            } => {
                let _ = reply.send(self.source_send(epoch, bodies));
            }
            Command::Leave(reply) => {
                self.go_home(Reason::None, true);
                let _ = reply.send(());
            }
            Command::LocalInput(reply) => {
                self.last_local = Some(self.now_ns());
                // Own hardware wins while this Mac is Home (§5.6).
                self.local_takeover();
                let _ = reply.send(());
            }
            Command::Chord(reply) => {
                let _ = reply.send(self.chord());
            }
            Command::Resume(reply) => {
                let _ = reply.send(self.resume_desk(daemon));
            }
            Command::Release(reply) => {
                // Take Back (§5.6 rule 7): sharing stays on.
                let released = match self.seat.take_back() {
                    Some(ended) => {
                        log::info!("desk: took this Mac back from {}", ended.source.short());
                        self.ended(ended);
                        true
                    }
                    None => false,
                };
                let _ = reply.send(released);
            }
            Command::ApplyLayout {
                tiles,
                base,
                force,
                reply,
            } => {
                let _ = reply.send(self.apply_layout(&tiles, base, force));
            }
            Command::Place {
                device,
                side,
                of,
                reply,
            } => {
                let _ = reply.send(self.place(device, side, of));
            }
            Command::ResetDiagnostics(reply) => {
                let now_ns = self.now_ns();
                self.diagnostics.reset(now_ns, super::now_ms());
                let _ = reply.send(());
            }
            Command::Invite { peer, reply } => {
                self.invites.insert(peer, rand::random::<u64>() | 1);
                self.send_invite(peer);
                let _ = reply.send(());
            }
            Command::SetDisplays(displays, reply) => {
                if let Some(panels) = self.adapter.set_displays(displays) {
                    self.displays_changed(daemon, panels);
                }
                let _ = reply.send(());
            }
            Command::AdmitDelay(delay, reply) => {
                self.admit_delay = delay;
                let _ = reply.send(());
            }
            Command::ClipChunkDelay(delay, reply) => {
                self.clip.set_chunk_delay(delay);
                let _ = reply.send(());
            }
            Command::Relayed(peer, on, reply) => {
                if on {
                    self.relayed.insert(peer);
                } else {
                    self.relayed.remove(&peer);
                }
                let _ = reply.send(());
            }
            Command::IdleVisitor(by, reply) => {
                if let Some(input) = self.visitor_input.as_mut() {
                    input.aged += by;
                }
                let _ = reply.send(());
            }
            Command::Capture(outputs, reply) => {
                for output in outputs {
                    self.capture_output(daemon, output);
                }
                let _ = reply.send(());
            }
            Command::SecureInput(on, reply) => {
                self.set_secure_input(on);
                let _ = reply.send(());
            }
            Command::RemoteHost(on, reply) => {
                self.remote_host = on;
                let _ = reply.send(());
            }
            Command::Lose(peer, lost, reply) => {
                if lost != Lost::Nothing {
                    self.lost.insert(peer, lost);
                } else if self.lost.remove(&peer).is_some() {
                    // What was lost, its `Status` among it, is not sent
                    // again on these links: the peer links again.
                    let links: Vec<u64> = self
                        .links
                        .iter()
                        .filter(|(_, link)| link.peer == peer)
                        .map(|(id, _)| *id)
                        .collect();
                    for id in links {
                        self.abort_link(id, CLOSE_CODE, "its frames were lost");
                    }
                }
                let _ = reply.send(());
            }
        }
    }

    /// `DeskRequest.resume`: the desk runs again in a new epoch. Offered on
    /// every Mac whose sharing is on (§5.9).
    fn resume_desk(&mut self, daemon: &Arc<Daemon>) -> Result<(), Error> {
        if !super::shares(daemon) {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::SHARING_OFF_MAC
            )));
        }
        let before = *self.replica.run().run();
        match self.replica.resume(mint_epoch(rand::random())) {
            Ok(_) => {
                self.broadcast_doc(None);
                self.run_changed(
                    Transition {
                        was_active: before.active,
                        active: true,
                        epoch_changed: true,
                    },
                    Reason::None,
                );
                Ok(())
            }
            Err(RunError::AlreadyActive) => Err(Error::Conflict(muster_agent::display!(
                daemon_errors::DESK_ALREADY_RUNNING
            ))),
            Err(error) => Err(Error::Invalid(muster_agent::display!(
                daemon_errors::RESUME_NOT_WRITTEN,
                error = format!("{:?}", error)
            ))),
        }
    }

    /// `DeskRequest.apply_layout` (§5.10). A stream already admitted keeps
    /// the layout it entered under (the seat pinned it).
    fn apply_layout(
        &mut self,
        tiles: &[Tile],
        base: Option<Stamp>,
        force: bool,
    ) -> Result<(), Error> {
        if let Some(base) = base {
            if !force && base != self.replica.layout_stamp() {
                return Err(Error::Conflict(muster_agent::display!(
                    daemon_errors::LAYOUT_CHANGED_SINCE_ARRANGEMENT_DRAWN
                )));
            }
        }
        match self.replica.apply_layout(tiles) {
            Ok(_) => {
                log::info!("desk: applied a layout of {} displays", tiles.len());
                self.broadcast_doc(None);
                // The owner's newer arrangement replaces a placement still
                // watched (ADR 0017).
                self.placing = None;
                Ok(())
            }
            Err(DocError::NotSynced(device)) => Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::DISPLAYS_NOT_KNOWN,
                device = device.short()
            ))),
            Err(error) => Err(Error::Invalid(muster_agent::display!(
                daemon_errors::LAYOUT_REFUSED,
                error = error
            ))),
        }
    }

    /// The owner's placement: `device` on `side` of `of`, written as an
    /// Apply and published (ADR 0017). It is watched for a while
    /// ([`PendingPlace`]).
    fn place(&mut self, device: DeviceId, side: Side, of: DeviceId) -> Result<(), Error> {
        let before = self.replica.doc().applied;
        match self.replica.place(device, side, of) {
            Ok((doc, slid)) => {
                log::info!(
                    "desk: placed {} {side:?} of {} (slid {slid} points)",
                    device.short(),
                    of.short()
                );
                self.broadcast_doc(None);
                self.placing = Some(PendingPlace {
                    device,
                    side,
                    of,
                    placed: doc.layout,
                    before,
                    until: Instant::now() + PLACE_GUARD,
                    retried: false,
                });
                Ok(())
            }
            Err(DocError::NotSynced(device)) => Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::DISPLAYS_NOT_KNOWN,
                device = device.short()
            ))),
            Err(error) => Err(Error::Invalid(muster_agent::display!(
                daemon_errors::PLACEMENT_REFUSED,
                error = error
            ))),
        }
    }

    /// Sends `peer` the invite waiting for it, if this Mac's link to it is
    /// up (§6.5 step 1).
    fn send_invite(&mut self, peer: DeviceId) {
        let Some(&id) = self.invites.get(&peer) else {
            return;
        };
        let Some(link) = self.peers.get(&peer).and_then(|p| p.outbound) else {
            return;
        };
        self.invites.remove(&peer);
        self.push(link, F::Invite(proto::Invite { id }));
        log::info!("desk: invited {}", peer.short());
    }

    /// An `Invite` from `peer`, which the gate made a candidate; no entry
    /// here is needed. Kept pending, one per peer and at most one a minute;
    /// it grants nothing (§4.7, §6.5).
    fn invited(&mut self, daemon: &Arc<Daemon>, peer: DeviceId, invite: proto::Invite) {
        let now = Instant::now();
        if policy::entry(&daemon.policy().read().unwrap(), &peer) {
            // This Mac's owner already added it: nothing to answer.
            self.diagnostics
                .dropped(peer, Direction::Inbound, v1::DeskDropBucket::Invite);
            return;
        }
        let state = self.peers.entry(peer).or_default();
        if state.invited.is_some_and(|(_, id)| id == invite.id) {
            return;
        }
        if state
            .invited
            .is_some_and(|(at, _)| now.saturating_duration_since(at) < INVITE_EVERY)
        {
            self.diagnostics
                .dropped(peer, Direction::Inbound, v1::DeskDropBucket::Invite);
            log::debug!("desk: dropped another invite from {}", peer.short());
            return;
        }
        state.invited = Some((now, invite.id));
        let kept = {
            let edit = daemon.desk.edit();
            DeskStore::new(daemon.store()).put_invite(
                &edit,
                peer,
                Invite {
                    id: invite.id,
                    received_unix_ms: super::now_ms(),
                },
            )
        };
        match kept {
            Ok(()) => {
                log::info!("desk: {} asks to be added", peer.short());
                let _ = daemon.changed.send(());
            }
            Err(error) => log::warn!("desk: invite of {} not kept: {error}", peer.short()),
        }
    }

    /// Secure Input at this Mac (R133): a reason in `DeskStatus`, and the
    /// reason of the release that follows it.
    fn set_secure_input(&mut self, on: bool) {
        if self.secure_input != on {
            log::info!("desk: Secure Input is {}", if on { "on" } else { "off" });
            self.step_due = true;
        }
        self.secure_input = on;
    }

    /// What the engine thread reported (ADR 0017): this Mac's displays; a
    /// stream it could not open or seat, which ends the admission it was
    /// opened for; what this Mac's source engine emitted and how an arm or
    /// disarm went (S9 part 3); a sample of this Mac's own use; Secure
    /// Input.
    #[cfg(target_os = "macos")]
    fn adapter_message(&mut self, daemon: &Arc<Daemon>, message: adapter::Message) {
        match self.adapter.message(message) {
            Some(adapter::Effect::Panels(panels)) => self.displays_changed(daemon, panels),
            Some(adapter::Effect::Capture(output)) => self.capture_output(daemon, output),
            Some(adapter::Effect::CaptureAck(ack)) => self.capture_ack(ack),
            Some(adapter::Effect::LocalUse(sample)) => self.local_sample(sample),
            Some(adapter::Effect::SecureInput(on)) => self.set_secure_input(on),
            Some(adapter::Effect::SeatRefused { source, generation }) => {
                let current = self
                    .seat
                    .visitor()
                    .is_some_and(|v| v.source() == source && v.generation() == generation);
                if current {
                    log::info!(
                        "desk: this Mac's own input holds it; {} sent home",
                        source.short()
                    );
                    if let Some(ended) = self.seat.revoke(Reason::LocalInput) {
                        self.ended(ended);
                    }
                }
            }
            Some(adapter::Effect::OpenFailed {
                source,
                generation,
                refusal,
            }) => {
                let current = self
                    .seat
                    .visitor()
                    .is_some_and(|v| v.source() == source && v.generation() == generation);
                if current {
                    log::warn!(
                        "desk: stream of {} not opened ({refusal:?}); revoked",
                        source.short()
                    );
                    let reason = match refusal {
                        Refusal::TooManyStreams => Reason::Busy,
                        _ => Reason::AdapterDown,
                    };
                    if let Some(ended) = self.seat.revoke(reason) {
                        self.ended(ended);
                    }
                }
            }
            None => {}
        }
    }

    /// This Mac's displays changed: a new inventory to every link at once
    /// (§4.6 step 4) and a re-arrange. A change in the usable display set,
    /// any display added, removed, moved or resized in this Mac's own
    /// coordinates, also ends every stream that touches this Mac before a
    /// point computed from the old geometry is used again (R73, §5.7): the
    /// visitor is revoked with `DISPLAY_CHANGED`, and this Mac's own input
    /// comes home from another Mac, releasing what it held there.
    fn displays_changed(&mut self, daemon: &Arc<Daemon>, panels: Vec<InventoryPanel>) {
        let before = geometry(&self.inventory);
        self.inventory = Inventory {
            rev: next_inventory_rev(daemon),
            panels,
        };
        if let Err(error) = self.replica.set_own_inventory(self.inventory.clone()) {
            log::warn!("desk: this Mac's displays were refused: {error}");
        }
        let frame = wire::inventory_to_wire(&self.inventory);
        let ids: Vec<u64> = self.links.keys().copied().collect();
        for id in ids {
            self.push(id, F::Inventory(frame.clone()));
        }
        if geometry(&self.inventory) != before {
            if let Some(ended) = self.seat.revoke(Reason::DisplayChanged) {
                self.ended(ended);
            }
            if !matches!(self.source, Source::Home) {
                log::info!("desk: this Mac's displays changed; back home");
                self.go_home(Reason::DisplayChanged, true);
            }
            // The capture re-arms over the new displays (R73).
            let commands = self.sharing.displays_changed(self.now_ns());
            self.run_sharing(daemon, commands);
        }
        self.dirty = true;
        if self.replica.rearrange_due() {
            self.rearrange();
        }
    }

    /// The engine's half of `DeskStatus` (§4.4).
    fn status(&self, daemon: &Arc<Daemon>, with_diagnostics: bool) -> EngineStatus {
        let run_active = self.replica.run().active();
        let conditions = self.conditions(daemon, run_active);
        let reasons = conditions.reasons();
        // Only the interruption limit (R87, `stopped_reason`
        // "interrupted") is INTERRUPTED, the mode menu-bar-ui §3.6 shows as
        // repeated interruptions with "Turn On Again". The Flowbar guard's
        // stop (ADR 0017) is PAUSED with `stopped_reason` "flowbar": turning
        // sharing on is refused until Universal Control is disconnected in
        // Flowbar, so the panel must not offer it as a plain retry. So is
        // its hold of sharing on by default (ADR 0017), which ends by
        // itself.
        let (enabled, interrupted, entries) = {
            let policy = daemon.policy().read().unwrap();
            (
                policy.desk.shares(daemon.desk.held()),
                policy.desk.stopped_reason.as_deref() == Some(INTERRUPTED_REASON),
                policy.desk.grants.keys().copied().collect::<BTreeSet<_>>(),
            )
        };
        let visitor = self.seat.visitor();
        // A visitor here outranks this Mac's own input on another Mac: both
        // hold at once while this Mac sends during a visit (R145), and the
        // visit is what the person at this Mac must notice (menu-bar-ui
        // §2.3, desk-and-displays §8.2).
        let mode = if !enabled {
            if interrupted {
                v1::DeskMode::Interrupted
            } else {
                v1::DeskMode::Paused
            }
        } else if !run_active {
            v1::DeskMode::Stopped
        } else if let Some(visitor) = visitor {
            if visitor.pointer_only() {
                v1::DeskMode::ReceivingPointer
            } else {
                v1::DeskMode::Receiving
            }
        } else if let Source::Sending { pointer_only, .. } = self.source {
            if pointer_only {
                v1::DeskMode::Pointing
            } else {
                v1::DeskMode::Sending
            }
        } else if !reasons.is_empty() {
            v1::DeskMode::Unavailable
        } else {
            v1::DeskMode::Ready
        };
        let now = Instant::now();
        let known: BTreeSet<DeviceId> = self
            .peers
            .keys()
            .copied()
            .chain(entries.iter().copied())
            .collect();
        let peers = known
            .into_iter()
            .map(|peer| {
                let state = self.peers.get(&peer);
                let link = |id: Option<u64>| id.and_then(|id| self.links.get(&id));
                let outbound = link(state.and_then(|s| s.outbound));
                let inbound = link(state.and_then(|s| s.inbound));
                let rtt = outbound
                    .and_then(|l| l.rtt)
                    .or_else(|| inbound.and_then(|l| l.rtt));
                let status = state.and_then(|s| s.status.as_ref());
                let lane = self.lane_view(daemon, &peer);
                // A pair bound to its lane while the lane is down, or one
                // whose gate refused this Mac's link for that, is
                // unavailable with `INTERFACE_DOWN` (ADR 0017), whatever its
                // last `Status` said.
                let interface_down = outbound.is_none()
                    && entries.contains(&peer)
                    && ((lane.required && lane.state != v1::DeskLaneState::Up as i32)
                        || state.and_then(|s| s.refused) == Some(Reason::InterfaceDown));
                let mut reasons: Vec<i32> = status.map_or_else(Vec::new, |s| {
                    s.reasons
                        .iter()
                        .map(|r| diagnostics::reason_code(*r))
                        .collect()
                });
                if interface_down {
                    reasons.retain(|r| *r != diagnostics::reason_code(Reason::InterfaceDown));
                    reasons.insert(0, diagnostics::reason_code(Reason::InterfaceDown));
                }
                v1::DeskPeerStatus {
                    device_id: peer.to_hex(),
                    entry: entries.contains(&peer),
                    linked_out: outbound.is_some(),
                    linked_in: inbound.is_some(),
                    incompatible: state
                        .and_then(|s| s.incompatible_until)
                        .is_some_and(|until| now < until),
                    availability: if interface_down {
                        v1::DeskAvailability::Unavailable
                    } else {
                        status.map_or(v1::DeskAvailability::Unknown, |s| {
                            availability(s.availability)
                        })
                    } as i32,
                    reasons,
                    occupancy: status.map_or(v1::DeskOccupancy::Free, |s| occupancy(s.occupancy))
                        as i32,
                    rights_for_you: status.map(|s| v1::DeskRights {
                        input: s.rights.input,
                        clipboard: s.rights.clipboard,
                        displays: s.rights.displays,
                        relay: s.rights.relay,
                    }),
                    accepts_placement: status.is_some_and(|s| s.accepts_placement),
                    path: if outbound.is_some() || inbound.is_some() {
                        path(self.path(daemon, &peer))
                    } else {
                        v1::DeskPath::Unknown
                    } as i32,
                    rtt_us: rtt.map_or(0, micros),
                    lane: Some(lane),
                }
            })
            .collect();
        let doc = self.replica.doc();
        // A display's native rectangle, built-in flag and name, from the
        // newest inventory known for its Mac (ADR 0017).
        let native = |device: &DeviceId, uuid: &str| {
            let inventory = if *device == self.me {
                Some(&self.inventory)
            } else {
                self.replica.cached_inventory(device)
            };
            inventory.and_then(|i| i.panels.iter().find(|p| p.uuid == uuid))
        };
        let run = self.replica.run();
        // Secure Input is reported, never a condition of this Mac's seat
        // or its `Status`, and leaves the mode as it is (R133, R134).
        let secure_input = self.secure_input.then_some(Reason::SecureInput);
        EngineStatus {
            mode,
            reasons: reasons
                .iter()
                .copied()
                .chain(secure_input)
                .map(diagnostics::reason_code)
                .collect(),
            peers,
            doc: Some(v1::DeskDocSummary {
                layout: Some(stamp(&doc.layout)),
                tiles: doc
                    .tiles
                    .iter()
                    .map(|t| {
                        let panel = native(&t.device, &t.uuid);
                        v1::DeskTile {
                            device_id: t.device.to_hex(),
                            uuid: t.uuid.clone(),
                            frame: Some(rect(&t.frame)),
                            local: panel.map(|p| rect(&p.local)),
                            built_in: panel.is_some_and(|p| p.built_in),
                            name: panel.map(|p| p.name.clone()).unwrap_or_default(),
                        }
                    })
                    .collect(),
                applied: doc
                    .applied
                    .iter()
                    .map(|t| {
                        let panel = native(&t.device, &t.uuid);
                        v1::DeskTile {
                            device_id: t.device.to_hex(),
                            uuid: t.uuid.clone(),
                            frame: Some(rect(&t.frame)),
                            local: Some(rect(&t.local)),
                            built_in: panel.is_some_and(|p| p.built_in),
                            name: panel.map(|p| p.name.clone()).unwrap_or_default(),
                        }
                    })
                    .collect(),
                run: Some(v1::DeskRun {
                    stamp: Some(stamp(&doc.run.stamp)),
                    active: doc.run.active,
                    epoch: hex(&doc.run.epoch.0),
                    reason: match doc.run.reason {
                        RunReason::None => 0,
                        RunReason::Chord => diagnostics::reason_code(Reason::Chord),
                        RunReason::Other(code) => i32::try_from(code).unwrap_or(0),
                    },
                    delivered_by: match run.delivered_by() {
                        Delivery::Peer(peer) => peer.to_hex(),
                        Delivery::Here | Delivery::Unknown => String::new(),
                    },
                }),
                offline: self
                    .replica
                    .disconnected()
                    .iter()
                    .map(DeviceId::to_hex)
                    .collect(),
            }),
            permissions: self
                .adapter
                .permissions()
                .map(|(read, restart_required)| permissions(&read, restart_required)),
            diagnostics: with_diagnostics.then(|| {
                self.diagnostics.report_carried(
                    |peer| path(self.path(daemon, peer)),
                    |peer, direction| self.carrier_name(peer, direction),
                )
            }),
            interfaces: daemon
                .node()
                .lane_interfaces()
                .iter()
                .map(desk_interface)
                .collect(),
            sending_to: match self.source {
                Source::Sending { target, .. } => target.to_hex(),
                Source::Home | Source::Entering { .. } => String::new(),
            },
            visitor: visitor.map(|v| v.source().to_hex()).unwrap_or_default(),
            end: self.sent_home.clone(),
        }
    }

    /// The carrier of the link with `peer` in `direction` now: "peerlink",
    /// or its desk lane's interface; "" while none is up (ADR 0017).
    fn carrier_name(&self, peer: &DeviceId, direction: Direction) -> String {
        let state = self.peers.get(peer);
        let id = match direction {
            Direction::Inbound => state.and_then(|s| s.inbound),
            Direction::Outbound => state.and_then(|s| s.outbound),
        };
        id.and_then(|id| self.links.get(&id))
            .map(|l| l.carrier.name())
            .unwrap_or_default()
    }

    fn snapshot(&self) -> DeskSnapshot {
        let now = Instant::now();
        let source = match self.source {
            Source::Home => SourceView::Home,
            Source::Entering { target, .. } => SourceView::Entering(target),
            Source::Sending {
                target,
                generation,
                pointer_only: false,
                ..
            } => SourceView::Sending { target, generation },
            Source::Sending {
                target,
                generation,
                pointer_only: true,
                ..
            } => SourceView::Pointing { target, generation },
        };
        let mut peers: Vec<PeerView> = self
            .peers
            .iter()
            .map(|(id, state)| {
                let inbound = state.inbound.and_then(|l| self.links.get(&l));
                let outbound = state.outbound.and_then(|l| self.links.get(&l));
                PeerView {
                    id: *id,
                    inbound: inbound.is_some(),
                    inbound_input: inbound.is_some_and(|l| l.input_in.is_some()),
                    outbound: outbound.is_some(),
                    outbound_input: outbound.is_some_and(|l| l.input_out.is_some()),
                    incompatible: state.incompatible_until.is_some_and(|until| now < until),
                    protocol_errors: state.errors,
                    status: state.status.as_ref().map(|s| s.reasons.clone()),
                    inventory_rev: self.replica.cached_inventory(id).map(|i| i.rev),
                    turns: state.applying.turns,
                    clip: outbound.is_some_and(|l| l.features.has(Features::CLIP)),
                    inbound_nonce: inbound.map(|l| l.nonce),
                    inbound_carrier: inbound.map(|l| l.carrier.name()),
                    outbound_carrier: outbound.map(|l| l.carrier.name()),
                    learned: self.marks.learned(id),
                }
            })
            .collect();
        peers.sort_by_key(|p| p.id);
        DeskSnapshot {
            lock_followers: self
                .links
                .values()
                .filter(|l| l.dir == Dir::Out && l.lock_token != 0)
                .map(|l| l.peer)
                .collect(),
            lock_history: self.locks.history().copied().collect(),
            layout: self.replica.layout_stamp(),
            panels: self.replica.topology().panels,
            run_active: self.replica.run().active(),
            epoch: self.replica.run().epoch(),
            visitor: self.seat.visitor().map(|v| (v.source(), v.generation())),
            seat_generation: self.seat.generation(),
            last_end: self.last_end,
            source,
            last_revoke: self.last_revoke,
            peers,
            parked: self.peers.values().map(|p| p.parked.len()).sum(),
            clip: self.clip.view(),
            capture: CaptureSnapshot {
                armed: self.armed,
                view: self.pushed.clone(),
                recalls: self.recalls.iter().copied().collect(),
                dropped: self.capture_dropped,
                resume_walls: self.holds.resume_walls(Instant::now()),
            },
        }
    }

    // -----------------------------------------------------------------------
    // Clipboard (ADR 0017)
    // -----------------------------------------------------------------------

    fn clip_event(&mut self, daemon: &Arc<Daemon>, event: ClipEvent) {
        let now = Instant::now();
        match event {
            ClipEvent::Frame { stream, frame } => {
                let Some(peer) = self.clip.stream_peer(stream) else {
                    return;
                };
                let facts = self.fence_facts(daemon, &peer, self.locked(daemon));
                if let Some((link, error)) = self.clip.frame(stream, frame, &facts) {
                    self.protocol_error(link, &error);
                }
            }
            ClipEvent::Failed { stream, error } => {
                if let Some(link) = self.clip.failed(stream, &error) {
                    self.protocol_error(link, &error);
                }
            }
            ClipEvent::Ended { stream } => self.clip.ended(stream),
            ClipEvent::Sent { peer, id, outcome } => {
                let routes = self.clip_routes(daemon, self.locked(daemon));
                let epoch = self.replica.run().epoch();
                self.clip
                    .sent(peer, id, outcome, routes.get(&peer), epoch, &daemon.node());
            }
            event => {
                if let Some(copied) = self.clip.event(event, now) {
                    let routes = self.clip_routes(daemon, self.locked(daemon));
                    let epoch = self.replica.run().epoch();
                    self.clip.offer(copied, &routes, epoch, &daemon.node());
                }
            }
        }
    }

    fn locked(&self, daemon: &Arc<Daemon>) -> bool {
        self.conditions(daemon, self.replica.run().active())
            .locked()
    }

    /// The helper runs only while this Mac takes part and shares with some
    /// Mac it added (desk-and-displays §3, ADR 0017); a pause, a stop or
    /// the last shared Mac gone ends it and every transfer. It reads a copy
    /// only while some peer could take it now (§6.3). Each transfer's gate
    /// is checked again (§6.3, §6.7).
    fn clip_tick(&mut self, daemon: &Arc<Daemon>, locked: bool, now: Instant) {
        let run_active = self.replica.run().active();
        let wanted = {
            let policy = daemon.policy().read().unwrap();
            let desk = &policy.desk;
            helper_wanted(
                desk.shares(daemon.desk.held()),
                run_active,
                desk.stopped_reason.is_some(),
                desk.shares_with_any(),
            )
        };
        self.clip.want(wanted, now);
        if !wanted || !self.clip.features().has(Features::CLIP) {
            return;
        }
        let routes = self.clip_routes(daemon, locked);
        // With this Mac locked or covered, or no peer available, no copy
        // could be sent: none is read.
        self.clip
            .set_reading(routes.values().any(|route| route.allowed));
        if !self.clip.busy() {
            return;
        }
        self.clip.recheck_sending(&routes);
        let facts: HashMap<DeviceId, FenceFacts> = self
            .clip
            .receiving_peers()
            .into_iter()
            .map(|peer| (peer, self.fence_facts(daemon, &peer, locked)))
            .collect();
        self.clip.recheck_receiving(&facts, now);
    }

    /// The sender's half of the gate for each peer this Mac has a link to
    /// (§6.3): this Mac takes part and is neither locked nor covered, it
    /// shares with the peer, and the peer declared CLIP and last said it is
    /// `AVAILABLE` and shares back; over a relayed PeerLink path the peer
    /// also admits over one (ADR 0017).
    fn clip_routes(&self, daemon: &Arc<Daemon>, locked: bool) -> HashMap<DeviceId, Route> {
        let run_active = self.replica.run().active();
        let covered = super::covered(daemon);
        let (enabled, stopped) = {
            let policy = daemon.policy().read().unwrap();
            (
                policy.desk.shares(daemon.desk.held()),
                policy.desk.stopped_reason.is_some(),
            )
        };
        let mut routes = HashMap::new();
        for (peer, state) in &self.peers {
            let Some((id, link)) = state
                .outbound
                .and_then(|id| self.links.get(&id).map(|link| (id, link)))
            else {
                continue;
            };
            let gate = SendGate {
                enabled,
                run_active,
                stopped,
                locked,
                covered,
                granted: policy::clipboard(daemon, peer, locked, run_active),
                peer_features: link.features,
                peer: state.status.as_ref(),
                relayed: !link.carrier.on_lane() && self.path(daemon, peer) != Path::Direct,
            };
            routes.insert(
                *peer,
                Route {
                    link: id,
                    via: link.carrier.via(),
                    hello: self.hello(StreamRole::Clip, link.nonce),
                    allowed: gate.allows(),
                },
            );
        }
        routes
    }

    /// The receiver's half of the gate for `peer` (§6.3). Whether its
    /// stream came over a lane is the stream's own (ADR 0017).
    fn fence_facts(&self, daemon: &Arc<Daemon>, peer: &DeviceId, locked: bool) -> FenceFacts {
        let run = *self.replica.run().run();
        FenceFacts {
            authorized: policy::clipboard(daemon, peer, locked, run.active),
            run,
            peer: self.peers.get(peer).and_then(|state| state.status.clone()),
            relayed: self.path(daemon, peer) != Path::Direct,
            allow_relay: daemon.policy().read().unwrap().desk.allow_relay,
        }
    }

    /// This Mac's PeerLink path to `peer` (§14 item 9), or a relayed one
    /// while a test says so.
    fn path(&self, daemon: &Daemon, peer: &DeviceId) -> Path {
        if self.relayed.contains(peer) {
            Path::Relay
        } else {
            policy::path(daemon, peer)
        }
    }
}

/// The third interruption within 60 s (R87): sharing turns off until the
/// owner turns it on again, with `stopped_reason` "interrupted", which the
/// panel shows as repeated interruptions (§5.9).
fn interrupted_off(daemon: &Daemon) {
    let edit = daemon.desk.edit();
    // Sticky whatever the owner chose, a default included (ADR 0017).
    let written = super::write(daemon, |desk| Ok(desk.stop(INTERRUPTED_REASON)));
    drop(edit);
    match written {
        Ok(true) => {
            log::warn!("desk: input capture stopped three times within a minute; sharing is off");
            let _ = daemon.changed.send(());
        }
        Ok(false) => {}
        Err(error) => log::warn!("desk: sharing not turned off after interruptions: {error}"),
    }
}

/// Opens the stream of a visitor the seat admitted in the target engine,
/// for the `Enter`'s epoch and at its desk point (an engine thread seats it
/// there, R149). If the engine cannot take it, the admission ends before
/// the source hears of it, and the source is refused instead: an `Admit`
/// with no stream behind it would drop every event the source sends and
/// hold the seat until its silence ran out.
fn open_admitted(
    seat: &mut Seat,
    adapter: &mut Adapter,
    peer: &DeviceId,
    (epoch, at): (Epoch, DeskPoint),
    answer: Answer,
    local: Option<LocalUse>,
    now_ns: u64,
) -> Answer {
    let Answer::Admit {
        request,
        generation,
        ..
    } = answer
    else {
        return answer;
    };
    let Err(refusal) = adapter.open_stream(peer, epoch, generation, at, now_ns) else {
        return answer;
    };
    let reason = match refusal {
        Refusal::TooManyStreams => Reason::Busy,
        _ => Reason::AdapterDown,
    };
    log::warn!(
        "desk: stream of {} not opened ({refusal:?}); refused",
        peer.short()
    );
    // Nothing was opened for it, so nothing is released, and the source,
    // which never learned the generation, is sent no `Revoke`.
    let _ = seat.revoke(reason);
    Answer::Refuse {
        request,
        reason,
        occupancy: seat.occupancy(local, now_ns),
    }
}

/// The next engine-thread message; never, without an engine thread.
async fn next_message(messages: &mut Option<Messages>) -> Option<adapter::Message> {
    match messages {
        Some(messages) => messages.recv().await,
        None => std::future::pending().await,
    }
}

/// The next lane event; pending forever once the events ended.
async fn next_lane(
    lanes: &mut Option<broadcast::Receiver<LaneEvent>>,
) -> Result<LaneEvent, broadcast::error::RecvError> {
    match lanes {
        Some(lanes) => lanes.recv().await,
        None => std::future::pending().await,
    }
}

/// A duration in whole microseconds, saturating at `u32::MAX`.
fn micros(duration: Duration) -> u32 {
    u32::try_from(duration.as_micros()).unwrap_or(u32::MAX)
}

/// One round trip from a heartbeat echo (ADR 0017): `elapsed` from sending
/// the echoed `seq` to hearing its echo, less the `held_us` the peer says
/// the `seq` waited there. None when the peer did not say, as a peer older
/// than ADR 0017 does not, or when its hold is longer than the round trip.
fn rtt_sample(elapsed: Duration, held_us: Option<u32>) -> Option<Duration> {
    elapsed.checked_sub(Duration::from_micros(u64::from(held_us?)))
}

/// How long an `Enter` waits for its answer: twice the link's RTT, within
/// [`ENTER_TIMEOUT`] and [`ENTER_TIMEOUT_MAX`] (§4.6, ADR 0017).
fn enter_timeout(rtt: Option<Duration>) -> Duration {
    rtt.unwrap_or_default()
        .saturating_mul(2)
        .clamp(ENTER_TIMEOUT, ENTER_TIMEOUT_MAX)
}

/// Why the source returns Home at `now`, if it does, and whether its link
/// counts as lost (§4.6, ADR 0017). `deadline` is the pending `Enter`'s;
/// None while Sending or Pointing. `heard` is the last time anything came on
/// the link, None once the link is gone.
///
/// - Sending or Pointing, the source goes Home after [`SOURCE_SILENCE`]:
///   the link is lost.
/// - An `Enter` waits for its deadline alone. Before its `Admit` the target
///   heartbeats only every second, so the gap since it was last heard
///   passes a second for a moment each second, and the silence rule would
///   end an `Enter` pending then as a lost link. At the deadline the
///   `Enter` times out; the link counts as lost only if it has been silent
///   for [`SOURCE_SILENCE`] by then. A link that closes ends it at once
///   (`close_link`).
/// - Otherwise a pause on this Mac sends it Home.
fn source_exit(
    deadline: Option<Instant>,
    heard: Option<Instant>,
    enabled: bool,
    now: Instant,
) -> Option<(Reason, bool)> {
    let silent = heard.is_none_or(|heard| now.saturating_duration_since(heard) > SOURCE_SILENCE);
    match deadline {
        Some(_) if heard.is_none() => Some((Reason::Silence, true)),
        Some(deadline) if deadline <= now => Some((Reason::Silence, silent)),
        None if silent => Some((Reason::Silence, true)),
        _ if !enabled => Some((Reason::Paused, false)),
        _ => None,
    }
}

/// The reconnect backoff: 1, 2, 4, then 8 s (§4.6).
fn backoff(attempts: u32) -> Duration {
    Duration::from_secs(1 << attempts.min(3))
}

/// A lane state as `DeskLaneState` (ADR 0017).
fn lane_state(state: LaneState) -> v1::DeskLaneState {
    match state {
        LaneState::Up => v1::DeskLaneState::Up,
        LaneState::Connecting => v1::DeskLaneState::Connecting,
        LaneState::Down => v1::DeskLaneState::Down,
        LaneState::PeerDown => v1::DeskLaneState::PeerDown,
        LaneState::Unreachable => v1::DeskLaneState::Unreachable,
        LaneState::Blocked => v1::DeskLaneState::Blocked,
        LaneState::Unsupported => v1::DeskLaneState::Unsupported,
        LaneState::NotUsed => v1::DeskLaneState::NotUsed,
    }
}

fn interface_kind(kind: LaneKind) -> v1::DeskInterfaceKind {
    match kind {
        LaneKind::Thunderbolt => v1::DeskInterfaceKind::Thunderbolt,
        LaneKind::Wifi => v1::DeskInterfaceKind::Wifi,
        LaneKind::Ethernet => v1::DeskInterfaceKind::Ethernet,
        LaneKind::Other => v1::DeskInterfaceKind::Other,
    }
}

/// One of this Mac's lane interfaces as `DeskStatus.interfaces` shows it.
fn desk_interface(interface: &LaneInterface) -> v1::DeskInterface {
    v1::DeskInterface {
        name: interface.name.clone(),
        kind: interface_kind(interface.kind) as i32,
        up: interface.up,
        lane_port: interface.port.map_or(0, u32::from),
    }
}

fn reason(code: i32) -> Reason {
    wire::reason_from_wire(code).unwrap_or(Reason::None)
}

/// This Mac's usable display set as R73 compares it: each display's UUID
/// and its rectangle in this Mac's own coordinates.
fn geometry(inventory: &Inventory) -> Vec<(String, muster_desk::Rect)> {
    let mut panels: Vec<(String, muster_desk::Rect)> = inventory
        .panels
        .iter()
        .map(|p| (p.uuid.clone(), p.local))
        .collect();
    panels.sort_by(|a, b| a.0.cmp(&b.0));
    panels
}

/// Bumps the persisted `Inventory.rev` counter (§4.6, §9).
fn next_inventory_rev(daemon: &Daemon) -> u64 {
    let edit = daemon.desk.edit();
    DeskStore::new(daemon.store())
        .next_inventory_rev(&edit)
        .unwrap_or_else(|error| {
            log::warn!("desk: inventory counter not persisted: {error}");
            1
        })
}

/// The replica from kv `desk.doc`, through the bounds a received document
/// is held to.
fn restore(me: DeviceId, stored: &StoredDoc) -> Result<Replica, String> {
    let doc = wire::doc_from_wire(&stored.doc).map_err(|e| e.to_string())?;
    let own_basis = stored
        .own_basis
        .as_ref()
        .map(wire::inventory_from_wire)
        .transpose()
        .map_err(|e| e.to_string())?;
    let run_delivery = match stored.run_delivery.as_str() {
        "here" => Delivery::Here,
        text => DeviceId::from_hex(text).map_or(Delivery::Unknown, Delivery::Peer),
    };
    Replica::restore(
        me,
        Stored {
            doc,
            own_basis,
            run_delivery,
        },
    )
    .map_err(|e| e.to_string())
}

fn access(access: Access) -> v1::DeskAccess {
    match access {
        Access::Granted => v1::DeskAccess::Granted,
        Access::Denied => v1::DeskAccess::Denied,
        Access::NotDetermined => v1::DeskAccess::NotDetermined,
    }
}

/// `DeskStatus.permissions` (R104).
fn permissions(read: &InputPermissions, restart_required: bool) -> v1::DeskPermissions {
    v1::DeskPermissions {
        accessibility: access(read.accessibility) as i32,
        input_monitoring: access(read.input_monitoring) as i32,
        listen_event: access(read.listen_event) as i32,
        post_event: access(read.post_event) as i32,
        restart_required,
        holder_path: holder_path().to_owned(),
    }
}

/// musterd's own path: the program System Settings lists for the grants
/// (ADR 0017). Read once.
fn holder_path() -> &'static str {
    static PATH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    })
}

/// A crossing that came home for `why` was this Mac's own doing, so
/// `DeskStatus.end` does not report it (ADR 0017): a Leave or the
/// capture's release, a pause, a stop or Secure Input. This Mac's own
/// share turned off is cleared where it happens.
fn own_doing(why: Reason) -> bool {
    matches!(
        why,
        Reason::None | Reason::Paused | Reason::Stopped | Reason::SecureInput
    )
}

fn availability(availability: Availability) -> v1::DeskAvailability {
    match availability {
        Availability::Available => v1::DeskAvailability::Available,
        Availability::PointerOnly => v1::DeskAvailability::PointerOnly,
        Availability::Unavailable => v1::DeskAvailability::Unavailable,
    }
}

fn occupancy(occupancy: Occupancy) -> v1::DeskOccupancy {
    match occupancy {
        Occupancy::Free => v1::DeskOccupancy::Free,
        Occupancy::LocalActive => v1::DeskOccupancy::LocalActive,
        Occupancy::Remote => v1::DeskOccupancy::Remote,
    }
}

fn path(path: Path) -> v1::DeskPath {
    match path {
        Path::Direct => v1::DeskPath::Direct,
        Path::Relay => v1::DeskPath::Relay,
    }
}

fn stamp(stamp: &Stamp) -> v1::DeskStamp {
    v1::DeskStamp {
        lamport: stamp.lamport,
        author: stamp.author.to_hex(),
    }
}

fn rect(rect: &muster_desk::Rect) -> v1::DeskRect {
    v1::DeskRect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn frame_name(frame: &F) -> &'static str {
    match frame {
        F::Hello(_) => "Hello",
        F::Heartbeat(_) => "Heartbeat",
        F::Inventory(_) => "Inventory",
        F::Doc(_) => "DeskDoc",
        F::Status(_) => "Status",
        F::Enter(_) => "Enter",
        F::Admit(_) => "Admit",
        F::Refuse(_) => "Refuse",
        F::Input(_) => "InputBatch",
        F::ReleaseAll(_) => "ReleaseAll",
        F::Leave(_) => "Leave",
        F::Revoke(_) => "Revoke",
        F::Lock(_) => "LockRequest",
        F::Invite(_) => "Invite",
        F::ClipHeader(_) => "ClipHeader",
        F::ClipChunk(_) => "ClipChunk",
    }
}

#[cfg(test)]
mod tests {
    use muster_desk::admission::Granted;
    use muster_desk::target::MAX_STREAMS;
    use muster_desk::{Rect, Topology};

    use super::*;
    use crate::desk::fake::{FakeAdapter, FakeDisplay};

    const MAC_A: DeviceId = DeviceId([1; 32]);
    const MAC_B: DeviceId = DeviceId([2; 32]);

    #[test]
    fn reconnect_backoff_doubles_to_eight_seconds() {
        let delays: Vec<u64> = (0..6).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(delays, vec![1, 2, 4, 8, 8, 8]);
    }

    /// A round trip leaves out how long the peer held the echoed `seq`
    /// (ADR 0017); a peer that does not say gives no sample, and neither
    /// does a hold longer than the round trip.
    #[test]
    fn rtt_sample_leaves_out_the_peers_hold() {
        let ms = Duration::from_millis;
        assert_eq!(rtt_sample(ms(1_003), Some(1_000_000)), Some(ms(3)));
        assert_eq!(
            rtt_sample(ms(250), Some(249_400)),
            Some(Duration::from_micros(600))
        );
        assert_eq!(rtt_sample(ms(18), Some(0)), Some(ms(18)));
        assert_eq!(rtt_sample(ms(5), Some(5_000)), Some(Duration::ZERO));
        assert_eq!(rtt_sample(ms(5), Some(5_001)), None);
        assert_eq!(rtt_sample(ms(5), Some(u32::MAX)), None);
        assert_eq!(rtt_sample(ms(1_003), None), None);
    }

    /// The placement guard places again only over a re-arrange written
    /// without seeing the placement: no newer than it, and with the applied
    /// layer held before it. A layout written above it, or another Mac's
    /// Apply or placement at the same time, stands (ADR 0017).
    #[test]
    fn placement_guard_judges_only_unseen_rearranges() {
        let tile = |device: DeviceId, uuid: &str, x: f64| AppliedTile {
            device,
            uuid: uuid.to_owned(),
            frame: Rect::new(x, 0.0, 1000.0, 700.0),
            local: Rect::new(0.0, 0.0, 1000.0, 700.0),
        };
        let before = vec![
            tile(MAC_A, "A-display", 0.0),
            tile(MAC_B, "B-display", 1000.0),
        ];
        let theirs = vec![
            tile(MAC_A, "A-display", 0.0),
            tile(MAC_B, "B-display", -1000.0),
        ];
        let stamp = |lamport: u64, author: DeviceId| Stamp { lamport, author };
        let pending = PendingPlace {
            device: MAC_B,
            side: Side::Above,
            of: MAC_A,
            placed: stamp(7, MAC_A),
            before: before.clone(),
            until: Instant::now(),
            retried: false,
        };
        // A re-arrange of the layout before it, in the same round.
        assert!(pending.unseen_rearrange(stamp(7, MAC_B), &before));
        // Written above it: its writer saw it, or wrote after it.
        assert!(!pending.unseen_rearrange(stamp(8, MAC_B), &before));
        assert!(!pending.unseen_rearrange(stamp(8, MAC_B), &theirs));
        // Mac-B's owner's Apply or placement at the same time.
        assert!(!pending.unseen_rearrange(stamp(7, MAC_B), &theirs));
        assert!(!pending.unseen_rearrange(stamp(7, MAC_B), &[]));
    }

    /// An `Enter` waits twice the RTT, at least 300 ms and at most 1 s;
    /// with no RTT yet, 300 ms.
    #[test]
    fn enter_timeout_is_twice_the_rtt_within_bounds() {
        let ms = Duration::from_millis;
        assert_eq!(enter_timeout(None), ms(300));
        assert_eq!(enter_timeout(Some(Duration::ZERO)), ms(300));
        assert_eq!(enter_timeout(Some(ms(18))), ms(300));
        assert_eq!(enter_timeout(Some(ms(150))), ms(300));
        assert_eq!(enter_timeout(Some(ms(400))), ms(800));
        assert_eq!(enter_timeout(Some(ms(500))), ms(1_000));
        assert_eq!(enter_timeout(Some(Duration::from_secs(2))), ms(1_000));
        assert_eq!(enter_timeout(Some(Duration::MAX)), ms(1_000));
    }

    /// An `Enter` is ended by its deadline alone, and classified by the
    /// link's silence then; Sending or Pointing, silence ends the crossing;
    /// a pause ends either (§4.6, ADR 0017).
    #[test]
    fn source_exit_entering_waits_for_its_deadline() {
        let now = Instant::now() + Duration::from_secs(60);
        let ago = |ms: u64| Some(now - Duration::from_millis(ms));
        let later = Some(now + Duration::from_millis(100));
        let due = Some(now);
        let silence = Some((Reason::Silence, false));
        let lost = Some((Reason::Silence, true));
        let paused = Some((Reason::Paused, false));

        // Entering: a gap of over a second before the deadline is no exit.
        assert_eq!(source_exit(later, ago(1_050), true, now), None);
        assert_eq!(source_exit(later, ago(2_900), true, now), None);
        assert_eq!(source_exit(later, ago(10), false, now), paused);
        assert_eq!(source_exit(later, ago(1_050), false, now), paused);
        // At the deadline it times out, as a lost link once silent for 1 s.
        assert_eq!(source_exit(due, ago(50), true, now), silence);
        assert_eq!(source_exit(due, ago(1_000), true, now), silence);
        assert_eq!(source_exit(due, ago(1_001), true, now), lost);
        assert_eq!(source_exit(due, ago(50), false, now), silence);
        // A link that is gone is lost at once.
        assert_eq!(source_exit(later, None, true, now), lost);

        // Sending or Pointing: silence for over 1 s, then a pause.
        assert_eq!(source_exit(None, ago(1_000), true, now), None);
        assert_eq!(source_exit(None, ago(1_001), true, now), lost);
        assert_eq!(source_exit(None, ago(1_001), false, now), lost);
        assert_eq!(source_exit(None, ago(10), false, now), paused);
        assert_eq!(source_exit(None, None, true, now), lost);
    }

    /// An admission whose stream the target engine cannot open ends at
    /// once, and the source is refused instead of admitted: the seat is
    /// free for the next Mac, and nothing was injected.
    #[test]
    fn admission_without_a_stream_is_refused() {
        let display = FakeDisplay::new("A-display", 1000.0, 700.0);
        let shim = FakeAdapter::ready(vec![display.clone()]);
        let log = shim.log();
        let dir = tempfile::tempdir().unwrap();
        let mut adapter = Adapter::local(MAC_A, dir.path(), shim);
        let topology = Topology::new(vec![Panel {
            id: Panel::id_for(&MAC_A, &display.uuid),
            device: MAC_A,
            name: String::new(),
            local: display.bounds,
            frame: Rect::new(0.0, 0.0, 1000.0, 700.0),
        }]);
        let conditions = Conditions {
            adapter: adapter.readiness(),
            enabled: true,
            run_active: true,
            ..Conditions::default()
        };
        let facts = Facts {
            peer: MAC_B,
            link: 7,
            link_current: true,
            candidate: true,
            entry: true,
            path: Path::Direct,
            allow_relay: false,
            lane_required: false,
            on_lane: false,
            run_epoch: Epoch([0; 16]),
            layout: Stamp::ZERO,
            topology: &topology,
            granted: Granted {
                input: true,
                pointer_placement: false,
            },
            conditions: &conditions,
            local: None,
            now_ns: 1,
        };
        let enter = Enter {
            request: 9,
            epoch: Epoch([0; 16]),
            layout: Stamp::ZERO,
            at: DeskPoint { x: 10.0, y: 10.0 },
            pointer_only: false,
        };
        // The target engine already holds as many streams as it takes.
        for n in 0..MAX_STREAMS {
            let other = DeviceId([u8::try_from(n + 10).unwrap(); 32]);
            adapter
                .open_stream(&other, Epoch([0; 16]), 1, DeskPoint::default(), 1)
                .unwrap();
        }
        let mut seat = Seat::new(MAC_A);
        let decision = seat.enter(&facts, &enter);
        assert!(matches!(decision.answer, Answer::Admit { .. }));
        let answer = open_admitted(
            &mut seat,
            &mut adapter,
            &MAC_B,
            (enter.epoch, enter.at),
            decision.answer,
            None,
            1,
        );
        assert_eq!(
            answer,
            Answer::Refuse {
                request: 9,
                reason: Reason::Busy,
                occupancy: Occupancy::Free,
            }
        );
        assert!(seat.visitor().is_none());
        assert!(log.lock().unwrap().is_empty());

        // With room in the target engine the same Enter is admitted, and
        // its stream is open.
        let mut adapter = Adapter::local(MAC_A, dir.path(), FakeAdapter::ready(vec![display]));
        let decision = seat.enter(&facts, &enter);
        let answer = open_admitted(
            &mut seat,
            &mut adapter,
            &MAC_B,
            (enter.epoch, enter.at),
            decision.answer,
            None,
            1,
        );
        assert_eq!(answer, decision.answer);
        assert!(matches!(answer, Answer::Admit { .. }));
        assert_eq!(seat.visitor().map(|v| v.source()), Some(MAC_B));
    }
}

#[test]
fn lock_challenge_is_single_use_and_link_bound() {
    let mut offered = 17;
    assert!(!consume_lock(&mut offered, 0));
    assert!(!consume_lock(&mut offered, 18));
    assert!(consume_lock(&mut offered, 17));
    assert!(!consume_lock(&mut offered, 17));
}
