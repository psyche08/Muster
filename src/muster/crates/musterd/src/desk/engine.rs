//! The desk engine (ADR 0428): one task that owns this Mac's seat, its
//! replica of the desk document, the target engine and the input adapter,
//! and every `desk.v1` link (desk-and-displays §4.2, §4.6, §5.4, §5.5).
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
//! adapter ([`Shim`]). Silence, a heartbeat of another generation, a
//! `Leave`, a `ReleaseAll`, a lost link or a revoke ends it, and everything
//! injected for the visitor is released.
//!
//! **Source.** This Mac's own side is kept minimal until the adapter's
//! capture is wired (S9): enter a Mac, send events, leave. It keeps every
//! rule of the link: the `Enter` timeout of max(300 ms, 2 × RTT), the
//! `ReleaseAll` + `Leave` answer to a late `Admit`, Home on silence, and
//! after a lost link a new `Enter` to the Mac it was on and to no other
//! (§4.6 step 5).
//!
//! **Document.** The replica merges each `DeskDoc` from a Mac this Mac holds
//! an entry for, publishes local writes (a re-arrange, an Apply, the chord,
//! Resume) to every link, and is persisted in kv `desk.doc` with the other
//! Macs' inventories, so a restarted daemon starts from the last document
//! (§5.9, §9). `Invite`s go out after an Add and are kept pending here,
//! granting nothing (§6.5).
//!
//! **Clipboard.** [`Clipboard`] (ADR 0431) runs the pasteboard helper and
//! the clip streams; the engine gives it each peer's [`Route`] (the
//! sender's gate) and [`FenceFacts`] (the receiver's), lets the helper read
//! copies only while some route allows one, ends every transfer when the
//! run stops or changes epoch, and binds clip streams to their control link
//! as it binds input streams.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use muster_core::DeviceId;
use muster_desk::admission::{
    Answer, Availability, EndCause, Ended, Enter, Facts, LocalUse, Occupancy, Path, Reason, Screen,
    Seat, SeatStatus,
};
use muster_desk::clipboard::{SendGate, helper_wanted};
use muster_desk::doc::{DocError, InventoryMerge, LayoutMerge, Stored};
use muster_desk::event::{DeskBody, DeskEvent, DeskPoint, Epoch, SourceTime};
use muster_desk::policy::ReadinessState;
use muster_desk::run::{RunError, RunMerge, RunReason, Transition, mint_epoch};
use muster_desk::validate::Gates;
use muster_desk::wire::{self, Features, Incoming, ProtocolErrors, Rights, StreamRole};
use muster_desk::{
    Delivery, DeskDoc, Inventory, Panel, Refusal, ReleaseTrigger, Replica, Shim, Stamp,
    TargetConfig, TargetEngine, Tile,
};
use muster_proto::desk::v1 as proto;
use muster_proto::desk::v1::frame::F;
use muster_proto::v1;
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use super::clip::{ClipEvent, Clipboard, FenceFacts, Launcher, Route};
use super::diagnostics::{self, Crossing, Diagnostics, Direction};
use super::fake::{FakeAdapter, FakeDisplay};
use super::policy;
use super::service::{
    self, Adverts, CLOSE_CODE, Command, DeskSnapshot, EngineStatus, Event, Failure, InputOutbox,
    Outbox, PARK, PROTOCOL_CODE, PeerView, Pushed, SourceView, Stream, UNBOUND_CODE,
};
use super::store::{DeskStore, Invite, StoredDoc};
use crate::{Daemon, Error};

/// The engine's tick.
const TICK: Duration = Duration::from_millis(50);
/// Heartbeats while a stream is admitted or entering on the link, and
/// otherwise (§4.6).
const HEARTBEAT_BUSY: Duration = Duration::from_millis(250);
const HEARTBEAT_IDLE: Duration = Duration::from_secs(1);
/// The source returns Home after this much silence while it sends.
const SOURCE_SILENCE: Duration = Duration::from_secs(1);
/// Either side closes a link after this much silence.
const LINK_SILENCE: Duration = Duration::from_secs(3);
/// The shortest `Enter` timeout; twice the link's RTT when longer.
const ENTER_TIMEOUT: Duration = Duration::from_millis(300);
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
/// How long after a lost link this Mac goes back to the Mac it was on, once
/// the link returns (§4.6 step 5). Until the adapter's capture tells
/// whether the person still pushes into that Mac's tile (S9), this window
/// stands in for it.
const RESUME_WINDOW: Duration = Duration::from_secs(10);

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

struct Link {
    peer: DeviceId,
    dir: Dir,
    nonce: u64,
    /// What the peer declared in its `Hello` on this link (§4.1).
    features: Features,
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
    peer_seq: u64,
    rtt: Option<Duration>,
    errors: ProtocolErrors,
    status_sent: Option<proto::Status>,
}

struct Parked {
    nonce: u64,
    /// `Input` or `Clip`.
    role: StreamRole,
    stream: Stream,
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
    },
    Sending {
        target: DeviceId,
        link: u64,
        generation: u64,
        sequence: u64,
    },
}

pub(crate) struct Engine {
    daemon: Weak<Daemon>,
    me: DeviceId,
    tx: mpsc::Sender<Event>,
    adverts: Arc<Adverts>,
    origin: Instant,
    adapter: FakeAdapter,
    seat: Seat,
    replica: Replica,
    target: TargetEngine,
    inventory: Inventory,
    links: HashMap<u64, Link>,
    peers: HashMap<DeviceId, PeerState>,
    next_link: u64,
    next_session: u64,
    source: Source,
    next_request: u64,
    last_local: Option<u64>,
    admit_delay: Duration,
    delayed: Vec<(Instant, u64, F)>,
    last_end: Option<EndCause>,
    last_revoke: Option<Reason>,
    diagnostics: Diagnostics,
    /// The document changed since it was last persisted.
    dirty: bool,
    /// Members whose last inventory changed since it was last persisted.
    unsaved: BTreeSet<DeviceId>,
    /// The Mac this Mac was sending to when its link was lost, and until
    /// when to go back to it (§4.6 step 5).
    resume: Option<(DeviceId, Instant)>,
    /// Invites to send, by peer, once this Mac's link to it is up.
    invites: HashMap<DeviceId, u64>,
    /// `DeskPolicy.enabled` at the last tick, to see a pause.
    enabled: bool,
    /// The last status published to `daemon.changed`, without RTTs.
    published: Option<EngineStatus>,
    /// Clipboard sharing (ADR 0431).
    clip: Clipboard,
}

impl Engine {
    pub(crate) fn new(
        daemon: &Arc<Daemon>,
        adapter: FakeAdapter,
        tx: mpsc::Sender<Event>,
        adverts: Arc<Adverts>,
        launcher: Option<Arc<dyn Launcher>>,
    ) -> Engine {
        let me = daemon.device_id();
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
        let enabled = daemon.policy().read().unwrap().desk.enabled;
        let mut engine = Engine {
            daemon: Arc::downgrade(daemon),
            me,
            tx,
            adverts,
            origin: Instant::now(),
            adapter,
            seat: Seat::new(me),
            replica,
            target: TargetEngine::new(me, TargetConfig::default()),
            inventory,
            links: HashMap::new(),
            peers: HashMap::new(),
            next_link: 0,
            next_session: 0,
            source: Source::Home,
            next_request: 0,
            last_local: None,
            admit_delay: Duration::ZERO,
            delayed: Vec::new(),
            last_end: None,
            last_revoke: None,
            diagnostics: Diagnostics::new(0, super::now_ms()),
            dirty: true,
            unsaved: BTreeSet::new(),
            resume: None,
            invites: HashMap::new(),
            enabled,
            published: None,
            clip,
        };
        engine.refresh_members(daemon);
        engine.publish_run();
        engine
    }

    pub(crate) async fn run(mut self, mut rx: mpsc::Receiver<Event>, cancel: CancellationToken) {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                event = rx.recv() => match event {
                    Some(event) => {
                        let Some(daemon) = self.daemon.upgrade() else { break };
                        self.event(&daemon, event);
                    }
                    None => break,
                },
                _ = tick.tick() => {
                    let Some(daemon) = self.daemon.upgrade() else { break };
                    self.tick(&daemon);
                }
            }
        }
        self.shutdown();
        // The desk service or musterd stops: the pasteboard helper ends
        // before the engine does.
        self.clip.shutdown().await;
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
        self.target
            .release_all_streams(&mut self.adapter, ReleaseTrigger::DeskStopped);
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
        }
        log::info!("desk service stopped");
    }

    fn event(&mut self, daemon: &Arc<Daemon>, event: Event) {
        match event {
            Event::Inbound {
                peer,
                hello,
                stream,
            } => match hello.role {
                StreamRole::Control => self.inbound_control(peer, hello, stream),
                StreamRole::Input | StreamRole::Clip => self.inbound_input(peer, hello, stream),
            },
            Event::LinkUp {
                peer,
                hello,
                stream,
            } => self.link_up(daemon, peer, hello, stream),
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
            features: self.clip.features(),
        }
    }

    fn new_link(
        &mut self,
        peer: DeviceId,
        dir: Dir,
        theirs: &wire::Hello,
        send: quinn::SendStream,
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
                features: theirs.features,
                control,
                tasks: vec![writer.abort_handle()],
                input_in: None,
                input_out: None,
                heard: now,
                heartbeat_sent: now,
                heartbeat_seq: 0,
                sent: VecDeque::new(),
                peer_seq: 0,
                rtt: None,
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

    /// A gated `Hello{CONTROL}` from `peer`: this Mac becomes its target.
    fn inbound_control(&mut self, peer: DeviceId, hello: wire::Hello, stream: Stream) {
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
        let Stream { send, recv, reader } = stream;
        let id = self.new_link(peer, Dir::In, &hello, send);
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
            self.bind_stream(id, parked.role, parked.stream);
        }
        log::info!("desk: {} linked to this Mac", peer.short());
    }

    /// An input or clip stream from `peer`.
    fn inbound_input(&mut self, peer: DeviceId, hello: wire::Hello, stream: Stream) {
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
            self.bind_stream(id, hello.role, stream);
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
                let peer = link.peer;
                self.clip.bind(id, peer, stream);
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
    ) {
        let state = self.peers.entry(peer).or_default();
        state.connecting = false;
        if state.outbound.is_some() {
            stream.reset(CLOSE_CODE);
            return;
        }
        state.attempts = 0;
        state.incompatible_until = None;
        let Stream { send, recv, reader } = stream;
        let id = self.new_link(peer, Dir::Out, &hello, send);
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
            input,
            self.tx.clone(),
        ));
        if let Some(link) = self.links.get_mut(&id) {
            link.tasks.push(task.abort_handle());
        }
        log::info!("desk: linked to {}", peer.short());
    }

    fn link_failed(&mut self, peer: DeviceId, failure: Failure) {
        let now = Instant::now();
        let state = self.peers.entry(peer).or_default();
        state.connecting = false;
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
                    self.ended(ended);
                }
            }
            // The source returns Home (step 2), and goes back to the same
            // Mac once the link returns (step 5).
            Dir::Out => {
                if self.source_link() == Some(id) {
                    if let Source::Sending { target, .. } = self.source {
                        self.resume = Some((target, now + RESUME_WINDOW));
                    }
                    let now_ns = self.now_ns();
                    self.diagnostics.history(
                        link.peer,
                        Direction::Outbound,
                        now_ns,
                        v1::DeskHistoryKind::Interruption,
                        Reason::Interrupted,
                    );
                    self.go_home(Reason::Interrupted, false);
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
    // Frames
    // -----------------------------------------------------------------------

    fn incoming(&mut self, daemon: &Arc<Daemon>, id: u64, incoming: Incoming) {
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        link.heard = Instant::now();
        let (peer, dir) = (link.peer, link.dir);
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
                self.peers.entry(peer).or_default().status = Some(wire::status_from_wire(&status));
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
            // Lock-together is S10's.
            (_, F::Lock(_)) => {}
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
        if heartbeat.echo != 0 {
            if let Some(at) = link.sent.iter().position(|(seq, _)| *seq == heartbeat.echo) {
                let rtt = now.saturating_duration_since(link.sent[at].1);
                link.rtt = Some(rtt);
                link.sent.drain(..=at);
                let rtt_us = u64::try_from(rtt.as_micros()).unwrap_or(u64::MAX);
                self.diagnostics.rtt(peer, dir.direction(), rtt_us);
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
        match received.layout {
            LayoutMerge::Adopted => forward = true,
            LayoutMerge::Older => answer = true,
            LayoutMerge::Same | LayoutMerge::Rejected(_) => {}
        }
        if answer {
            self.push(id, F::Doc(wire::doc_to_wire(&self.replica.doc())));
        }
        if forward {
            self.broadcast_doc(Some(peer));
        }
        if self.replica.rearrange_due() {
            self.rearrange();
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
        if transition.stopped() {
            self.resume = None;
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
            self.target
                .release_all_streams(&mut self.adapter, ReleaseTrigger::DeskStopped);
            self.go_home(reason, true);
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

    fn local_use(&self) -> Option<LocalUse> {
        if !matches!(self.source, Source::Home) {
            // While this Mac sends, its input does not occupy its seat.
            return None;
        }
        self.last_local.map(|last_input_ns| LocalUse {
            last_input_ns,
            holds: false,
        })
    }

    fn readiness(&self) -> ReadinessState {
        self.adapter.readiness()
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
        let conditions = policy::conditions(daemon, self.readiness(), run_active);
        let granted = policy::grants(daemon, &peer, conditions.locked(), run_active);
        let candidate = {
            let roster = daemon.roster().read().unwrap();
            policy::roster_candidate(roster.state(), &self.me, &peer).is_ok()
        };
        let (entry, allow_relay) = {
            let policy = daemon.policy().read().unwrap();
            (policy::entry(&policy, &peer), policy.desk.allow_relay)
        };
        let topology = self.replica.topology();
        let facts = Facts {
            peer,
            link: id,
            link_current,
            candidate,
            entry,
            path: policy::path(daemon, &peer),
            allow_relay,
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
            &mut self.target,
            &mut self.adapter,
            &peer,
            enter.epoch,
            decision.answer,
            local,
            now_ns,
        );
        let frame = wire::answer_to_wire(&answer);
        match answer {
            Answer::Admit { generation, .. } => {
                log::info!("desk: admitted {} (generation {generation})", peer.short());
                if self.admit_delay.is_zero() {
                    self.push(id, frame);
                } else {
                    self.delayed.push((now + self.admit_delay, id, frame));
                }
            }
            Answer::Refuse { reason, .. } => {
                log::info!("desk: refused {}: {reason:?}", peer.short());
                self.push(id, frame);
            }
        }
    }

    fn target_input(&mut self, daemon: &Arc<Daemon>, id: u64, peer: DeviceId, batch: wire::Batch) {
        let now_ns = self.now_ns();
        let fresh = self.seat.input(&peer, id, batch.generation, now_ns);
        let run_active = self.replica.run().active();
        let conditions = policy::conditions(daemon, self.readiness(), run_active);
        let granted = policy::grants(daemon, &peer, conditions.locked(), run_active);
        let in_desk = {
            let roster = daemon.roster().read().unwrap();
            policy::roster_candidate(roster.state(), &self.me, &peer).is_ok()
        } && policy::entry(&daemon.policy().read().unwrap(), &peer);
        let gates = Gates {
            authenticated: true,
            source_in_desk: in_desk,
            input_granted: granted.input,
            console_unlocked: !conditions.locked(),
            displays_awake: true,
            no_locked_use: !conditions.session.locked_use(),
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
                    let received = self.target.receive(
                        &mut self.adapter,
                        &gates,
                        &panels,
                        &peer,
                        &event,
                        size,
                        now_ns,
                    );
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
                        self.target.place(
                            &mut self.adapter,
                            &panels,
                            at,
                            conditions.accepts_placement(),
                        );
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

    /// An admission ended: release what the visitor holds and tell it when
    /// this Mac ended it.
    fn ended(&mut self, ended: Ended) {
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
        self.target
            .close_stream(&mut self.adapter, &ended.source, trigger);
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
                Reason::Interrupted,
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
            let wire = wire::status_to_wire(status, rights);
            let Some(link) = self.links.get_mut(&id) else {
                continue;
            };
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

    /// Every exit of the source; it sends `ReleaseAll` and `Leave` first
    /// when `notify` (§5.4). A crossing still waiting for its answer is
    /// recorded as timed out (`Silence` past its deadline) or abandoned.
    fn go_home(&mut self, why: Reason, notify: bool) {
        let now = Instant::now();
        match std::mem::replace(&mut self.source, Source::Home) {
            Source::Home => {}
            Source::Entering {
                target,
                deadline,
                started_ns,
                enter_ns,
                reply,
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
            }
            Source::Sending {
                link,
                generation,
                sequence,
                ..
            } => {
                if notify {
                    self.release_and_leave(link, generation, sequence + 1, why);
                }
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

    /// A crossing into `target`; `reply` hears the generation, or why not.
    fn source_enter(
        &mut self,
        target: DeviceId,
        reply: Option<oneshot::Sender<Result<u64, String>>>,
    ) {
        let started_ns = self.now_ns();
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
        self.next_request += 1;
        let request = self.next_request;
        let enter = Enter {
            request,
            epoch: self.replica.run().epoch(),
            layout: self.replica.layout_stamp(),
            at: DeskPoint {
                x: panel.frame.x + panel.frame.width / 2.0,
                y: panel.frame.y + panel.frame.height / 2.0,
            },
            pointer_only: false,
        };
        let rtt = self
            .links
            .get(&link)
            .and_then(|l| l.rtt)
            .unwrap_or_default();
        self.push(link, F::Enter(wire::enter_to_wire(&enter)));
        self.source = Source::Entering {
            target,
            link,
            request,
            deadline: Instant::now() + ENTER_TIMEOUT.max(rtt * 2),
            started_ns,
            enter_ns: self.now_ns(),
            reply,
        };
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
        if let Source::Entering {
            started_ns,
            enter_ns,
            reply,
            ..
        } = std::mem::replace(
            &mut self.source,
            Source::Sending {
                target: peer,
                link: id,
                generation: admit.generation,
                sequence: 0,
            },
        ) {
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
        }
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
            ..
        } = std::mem::replace(&mut self.source, Source::Home)
        {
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
            self.source = Source::Home;
            let now_ns = self.now_ns();
            self.diagnostics.history(
                peer,
                Direction::Outbound,
                now_ns,
                v1::DeskHistoryKind::Revoke,
                why,
            );
            log::info!("desk: sent back home: {why:?}");
        }
    }

    fn source_send(&mut self, epoch: Option<Epoch>, bodies: Vec<DeskBody>) -> bool {
        let Source::Sending {
            target,
            link,
            generation,
            sequence,
        } = self.source
        else {
            return false;
        };
        let Some(outbox) = self.links.get(&link).and_then(|l| l.input_out.clone()) else {
            return false;
        };
        let epoch = epoch.unwrap_or_else(|| self.replica.run().epoch());
        let t_source = SourceTime(u64::try_from(self.origin.elapsed().as_micros()).unwrap_or(0));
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

    /// Goes back to the Mac this Mac was sending to when its link was lost,
    /// once the link and its input stream are up again, and to no other Mac
    /// (§4.6 step 5).
    fn resume_due(&mut self, now: Instant, enabled: bool) {
        let Some((target, until)) = self.resume else {
            return;
        };
        if now > until || !enabled || !self.replica.run().active() {
            self.resume = None;
            return;
        }
        if !matches!(self.source, Source::Home) {
            return;
        }
        let ready = self
            .peers
            .get(&target)
            .and_then(|p| p.outbound)
            .and_then(|l| self.links.get(&l))
            .is_some_and(|l| l.input_out.is_some());
        let placed = self
            .replica
            .topology()
            .panels
            .iter()
            .any(|p| p.device == target);
        if ready && placed {
            self.resume = None;
            log::info!("desk: back to {} after its link returned", target.short());
            self.source_enter(target, None);
        }
    }

    // -----------------------------------------------------------------------
    // Tick
    // -----------------------------------------------------------------------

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
        self.target.tick(&mut self.adapter, now_ns);
        let run_active = self.replica.run().active();
        let conditions = policy::conditions(daemon, self.readiness(), run_active);
        if let Some(source) = self.seat.visitor().map(|v| v.source()) {
            let granted = policy::grants(daemon, &source, conditions.locked(), run_active);
            if let Some(ended) = self.seat.recheck(&conditions, granted) {
                self.ended(ended);
            }
        }
        let status = self.seat.status(&conditions, self.local_use(), now_ns);
        self.publish_status(daemon, &status);
        if self.enabled && !conditions.enabled {
            self.resume = None;
            self.diagnostics
                .history_all(now_ns, v1::DeskHistoryKind::Pause, Reason::Paused);
        }
        self.enabled = conditions.enabled;
        self.clip_tick(daemon, conditions.locked(), now);

        // The source: the `Enter` timeout (treated as a `Refuse`, §4.6),
        // silence, Pause.
        let home = match &self.source {
            Source::Entering { deadline, .. } if *deadline <= now => Some(Reason::Silence),
            Source::Entering { link, .. } | Source::Sending { link, .. } => {
                let silent = self
                    .links
                    .get(link)
                    .is_none_or(|l| now.saturating_duration_since(l.heard) > SOURCE_SILENCE);
                if silent {
                    Some(Reason::Silence)
                } else if !conditions.enabled {
                    Some(Reason::Paused)
                } else {
                    None
                }
            }
            Source::Home => None,
        };
        if let Some(why) = home {
            self.go_home(why, true);
        }

        self.tick_links(now);
        if self.replica.rearrange_due() {
            self.rearrange();
        }
        self.connect_due(daemon, now);
        self.resume_due(now, conditions.enabled);
        self.publish_run();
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
            Source::Home => None,
            Source::Entering { link, .. } => Some((link, 0)),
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
            link.sent.push_back((link.heartbeat_seq, now));
            while link.sent.len() > 16 {
                link.sent.pop_front();
            }
            let heartbeat = proto::Heartbeat {
                seq: link.heartbeat_seq,
                echo: link.peer_seq,
                rtt_us: link
                    .rtt
                    .map_or(0, |rtt| u32::try_from(rtt.as_micros()).unwrap_or(u32::MAX)),
                generation: busy.map_or(0, |(_, generation)| generation),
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

    /// Opens this Mac's link to every candidate it holds an entry for.
    fn connect_due(&mut self, daemon: &Arc<Daemon>, now: Instant) {
        let entries: Vec<DeviceId> = {
            let roster = daemon.roster().read().unwrap();
            let policy = daemon.policy().read().unwrap();
            policy
                .desk
                .grants
                .keys()
                .copied()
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
            state.connecting = true;
            let nonce = rand::random::<u64>() | 1;
            let hello = self.hello(StreamRole::Control, nonce);
            tokio::spawn(service::connect(
                self.daemon.clone(),
                self.adverts.clone(),
                peer,
                hello,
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
            Command::Enter { target, reply } => {
                self.resume = None;
                self.source_enter(target, Some(reply));
            }
            Command::Send {
                epoch,
                bodies,
                reply,
            } => {
                let _ = reply.send(self.source_send(epoch, bodies));
            }
            Command::Leave(reply) => {
                self.resume = None;
                self.go_home(Reason::None, true);
                let _ = reply.send(());
            }
            Command::LocalInput(reply) => {
                self.last_local = Some(self.now_ns());
                self.resume = None;
                // Own hardware wins while this Mac is Home (§5.6).
                if matches!(self.source, Source::Home) {
                    if let Some(ended) = self.seat.revoke(Reason::LocalInput) {
                        self.ended(ended);
                    }
                }
                let _ = reply.send(());
            }
            Command::Chord(reply) => {
                let done = match self.replica.chord() {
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
                };
                let _ = reply.send(done);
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
                self.displays_changed(daemon, displays);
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
        }
    }

    /// `DeskRequest.resume`: the desk runs again in a new epoch. Offered on
    /// every Mac whose sharing is on (§5.9).
    fn resume_desk(&mut self, daemon: &Arc<Daemon>) -> Result<(), Error> {
        if !daemon.policy().read().unwrap().desk.enabled {
            return Err(Error::Unavailable(
                "keyboard and mouse sharing is off on this Mac".into(),
            ));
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
            Err(RunError::AlreadyActive) => {
                Err(Error::Conflict("the desk is already running".into()))
            }
            Err(error) => Err(Error::Invalid(format!("resume not written: {error:?}"))),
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
                return Err(Error::Conflict(
                    "the layout changed since this arrangement was drawn".into(),
                ));
            }
        }
        match self.replica.apply_layout(tiles) {
            Ok(_) => {
                log::info!("desk: applied a layout of {} displays", tiles.len());
                self.broadcast_doc(None);
                Ok(())
            }
            Err(DocError::NotSynced(device)) => Err(Error::Unavailable(format!(
                "the displays of {} are not known yet",
                device.short()
            ))),
            Err(error) => Err(Error::Invalid(format!("layout refused: {error}"))),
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

    /// This Mac's displays changed: a new inventory to every link at once
    /// (§4.6 step 4) and a re-arrange. A change in the usable display set,
    /// any display added, removed, moved or resized in this Mac's own
    /// coordinates, also ends every stream that touches this Mac before a
    /// point computed from the old geometry is used again (R73, §5.7): the
    /// visitor is revoked with `DISPLAY_CHANGED`, and this Mac's own input
    /// comes home from another Mac, releasing what it held there.
    fn displays_changed(&mut self, daemon: &Arc<Daemon>, displays: Vec<FakeDisplay>) {
        let before = geometry(&self.inventory);
        self.adapter.set_displays(displays);
        self.inventory = Inventory {
            rev: next_inventory_rev(daemon),
            panels: self.adapter.inventory_panels(),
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
        }
        self.dirty = true;
        if self.replica.rearrange_due() {
            self.rearrange();
        }
    }

    /// The engine's half of `DeskStatus` (§4.4).
    fn status(&self, daemon: &Arc<Daemon>, with_diagnostics: bool) -> EngineStatus {
        let run_active = self.replica.run().active();
        let conditions = policy::conditions(daemon, self.readiness(), run_active);
        let reasons = conditions.reasons();
        let (enabled, interrupted, entries) = {
            let policy = daemon.policy().read().unwrap();
            (
                policy.desk.enabled,
                policy.desk.stopped_reason.as_deref() == Some("interrupted"),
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
        } else if matches!(self.source, Source::Sending { .. }) {
            v1::DeskMode::Sending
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
                v1::DeskPeerStatus {
                    device_id: peer.to_hex(),
                    entry: entries.contains(&peer),
                    linked_out: outbound.is_some(),
                    linked_in: inbound.is_some(),
                    incompatible: state
                        .and_then(|s| s.incompatible_until)
                        .is_some_and(|until| now < until),
                    availability: status.map_or(v1::DeskAvailability::Unknown, |s| {
                        availability(s.availability)
                    }) as i32,
                    reasons: status.map_or_else(Vec::new, |s| {
                        s.reasons
                            .iter()
                            .map(|r| diagnostics::reason_code(*r))
                            .collect()
                    }),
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
                        path(policy::path(daemon, &peer))
                    } else {
                        v1::DeskPath::Unknown
                    } as i32,
                    rtt_us: rtt.map_or(0, |rtt| u32::try_from(rtt.as_micros()).unwrap_or(u32::MAX)),
                }
            })
            .collect();
        let doc = self.replica.doc();
        let run = self.replica.run();
        EngineStatus {
            mode,
            reasons: reasons
                .iter()
                .map(|r| diagnostics::reason_code(*r))
                .collect(),
            peers,
            doc: Some(v1::DeskDocSummary {
                layout: Some(stamp(&doc.layout)),
                tiles: doc
                    .tiles
                    .iter()
                    .map(|t| v1::DeskTile {
                        device_id: t.device.to_hex(),
                        uuid: t.uuid.clone(),
                        frame: Some(rect(&t.frame)),
                        local: None,
                    })
                    .collect(),
                applied: doc
                    .applied
                    .iter()
                    .map(|t| v1::DeskTile {
                        device_id: t.device.to_hex(),
                        uuid: t.uuid.clone(),
                        frame: Some(rect(&t.frame)),
                        local: Some(rect(&t.local)),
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
            diagnostics: with_diagnostics.then(|| {
                self.diagnostics
                    .report(|peer| path(policy::path(daemon, peer)))
            }),
        }
    }

    fn snapshot(&self) -> DeskSnapshot {
        let now = Instant::now();
        let source = match self.source {
            Source::Home => SourceView::Home,
            Source::Entering { target, .. } => SourceView::Entering(target),
            Source::Sending {
                target, generation, ..
            } => SourceView::Sending { target, generation },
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
                }
            })
            .collect();
        peers.sort_by_key(|p| p.id);
        DeskSnapshot {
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
        }
    }

    // -----------------------------------------------------------------------
    // Clipboard (ADR 0431)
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
        policy::conditions(daemon, self.readiness(), self.replica.run().active()).locked()
    }

    /// The helper runs only while this Mac takes part and some grant has
    /// `clipboard` (desk-and-displays §3); a pause, a stop or the last
    /// clipboard right gone ends it and every transfer. It reads a copy
    /// only while some peer could take it now (§6.3). Each transfer's gate
    /// is checked again (§6.3, §6.7).
    fn clip_tick(&mut self, daemon: &Arc<Daemon>, locked: bool, now: Instant) {
        let run_active = self.replica.run().active();
        let wanted = {
            let policy = daemon.policy().read().unwrap();
            let desk = &policy.desk;
            helper_wanted(
                desk.enabled,
                run_active,
                desk.stopped_reason.is_some(),
                desk.grants.values().any(|grant| grant.clipboard),
            )
        };
        self.clip.want(wanted, now);
        if !wanted || !self.clip.features().has(Features::CLIP) {
            return;
        }
        let routes = self.clip_routes(daemon, locked);
        // With "Send this Mac's clipboard" off, this Mac locked or covered,
        // or no peer available, no copy could be sent: none is read.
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
    /// (§6.3): this Mac takes part and is neither locked nor covered, its
    /// grant for the peer has `clipboard`, its `send_clipboard` is on, and
    /// the peer declared CLIP and last said it is `AVAILABLE`.
    fn clip_routes(&self, daemon: &Arc<Daemon>, locked: bool) -> HashMap<DeviceId, Route> {
        let run_active = self.replica.run().active();
        let covered = super::covered(daemon);
        let (enabled, stopped, send_clipboard) = {
            let policy = daemon.policy().read().unwrap();
            (
                policy.desk.enabled,
                policy.desk.stopped_reason.is_some(),
                policy.desk.send_clipboard,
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
                send_clipboard,
                granted: policy::clipboard(daemon, peer, locked, run_active),
                peer_features: link.features,
                peer: state.status.as_ref(),
            };
            routes.insert(
                *peer,
                Route {
                    link: id,
                    hello: self.hello(StreamRole::Clip, link.nonce),
                    allowed: gate.allows(),
                },
            );
        }
        routes
    }

    /// The receiver's half of the gate for `peer` (§6.3).
    fn fence_facts(&self, daemon: &Arc<Daemon>, peer: &DeviceId, locked: bool) -> FenceFacts {
        let run = *self.replica.run().run();
        FenceFacts {
            authorized: policy::clipboard(daemon, peer, locked, run.active),
            run,
            peer: self.peers.get(peer).and_then(|state| state.status.clone()),
        }
    }
}

/// Opens the stream of a visitor the seat admitted in the target engine.
/// If the engine cannot take it, the admission ends before the source hears
/// of it, and the source is refused instead: an `Admit` with no stream
/// behind it would drop every event the source sends and hold the seat
/// until its silence ran out.
#[allow(clippy::too_many_arguments)]
fn open_admitted<S: Shim + ?Sized>(
    seat: &mut Seat,
    target: &mut TargetEngine,
    shim: &mut S,
    peer: &DeviceId,
    epoch: Epoch,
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
    let Err(refusal) = target.open_stream(shim, peer, epoch, generation, now_ns) else {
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

/// The reconnect backoff: 1, 2, 4, then 8 s (§4.6).
fn backoff(attempts: u32) -> Duration {
    Duration::from_secs(1 << attempts.min(3))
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
    use muster_desk::admission::{Conditions, Granted};
    use muster_desk::target::MAX_STREAMS;
    use muster_desk::{Rect, Topology};

    use super::*;

    const MAC_A: DeviceId = DeviceId([1; 32]);
    const MAC_B: DeviceId = DeviceId([2; 32]);

    #[test]
    fn reconnect_backoff_doubles_to_eight_seconds() {
        let delays: Vec<u64> = (0..6).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(delays, vec![1, 2, 4, 8, 8, 8]);
    }

    /// An admission whose stream the target engine cannot open ends at
    /// once, and the source is refused instead of admitted: the seat is
    /// free for the next Mac, and nothing was injected.
    #[test]
    fn admission_without_a_stream_is_refused() {
        let display = FakeDisplay::new("A-display", 1000.0, 700.0);
        let mut adapter = FakeAdapter::ready(vec![display.clone()]);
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
        let mut target = TargetEngine::new(MAC_A, TargetConfig::default());
        for n in 0..MAX_STREAMS {
            let other = DeviceId([u8::try_from(n + 10).unwrap(); 32]);
            target
                .open_stream(&mut adapter, &other, Epoch([0; 16]), 1, 1)
                .unwrap();
        }
        let mut seat = Seat::new(MAC_A);
        let decision = seat.enter(&facts, &enter);
        assert!(matches!(decision.answer, Answer::Admit { .. }));
        let answer = open_admitted(
            &mut seat,
            &mut target,
            &mut adapter,
            &MAC_B,
            enter.epoch,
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
        assert!(adapter.log().lock().unwrap().is_empty());

        // With room in the target engine the same Enter is admitted, and
        // its stream is open.
        let mut target = TargetEngine::new(MAC_A, TargetConfig::default());
        let decision = seat.enter(&facts, &enter);
        let answer = open_admitted(
            &mut seat,
            &mut target,
            &mut adapter,
            &MAC_B,
            enter.epoch,
            decision.answer,
            None,
            1,
        );
        assert_eq!(answer, decision.answer);
        assert!(matches!(answer, Answer::Admit { .. }));
        assert_eq!(seat.visitor().map(|v| v.source()), Some(MAC_B));
    }
}
