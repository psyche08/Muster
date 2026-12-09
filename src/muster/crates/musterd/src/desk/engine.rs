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
//! `ReleaseAll` + `Leave` answer to a late `Admit`, Home on silence.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use muster_core::DeviceId;
use muster_desk::admission::{
    Answer, EndCause, Ended, Enter, Facts, LocalUse, Reason, Screen, Seat, SeatStatus,
};
use muster_desk::doc::{InventoryMerge, LayoutMerge};
use muster_desk::event::{DeskBody, DeskEvent, DeskPoint, Epoch, SourceTime};
use muster_desk::policy::ReadinessState;
use muster_desk::run::{RunMerge, Transition, mint_epoch};
use muster_desk::validate::Gates;
use muster_desk::wire::{self, Features, Incoming, ProtocolErrors, Rights, StreamRole};
use muster_desk::{Inventory, Panel, ReleaseTrigger, Replica, TargetConfig, TargetEngine};
use muster_proto::desk::v1 as proto;
use muster_proto::desk::v1::frame::F;
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use super::fake::FakeAdapter;
use super::policy;
use super::service::{
    self, Adverts, CLOSE_CODE, DeskSnapshot, Event, Failure, InputOutbox, Outbox, PARK,
    PROTOCOL_CODE, PeerView, Pushed, SourceView, Stream, TestCommand, UNBOUND_CODE,
};
use super::store::DeskStore;
use crate::Daemon;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    /// The peer's link: this Mac is its target.
    In,
    /// This Mac's link: this Mac is its source.
    Out,
}

struct Link {
    peer: DeviceId,
    dir: Dir,
    nonce: u64,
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
}

enum Source {
    Home,
    Entering {
        target: DeviceId,
        link: u64,
        request: u64,
        deadline: Instant,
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
}

impl Engine {
    pub(crate) fn new(
        daemon: &Arc<Daemon>,
        adapter: FakeAdapter,
        tx: mpsc::Sender<Event>,
        adverts: Arc<Adverts>,
    ) -> Engine {
        let me = daemon.device_id();
        let rev = {
            let edit = daemon.desk.edit();
            DeskStore::new(daemon.store())
                .next_inventory_rev(&edit)
                .unwrap_or_else(|error| {
                    log::warn!("desk: inventory counter not persisted: {error}");
                    1
                })
        };
        let inventory = Inventory {
            rev,
            panels: adapter.inventory_panels(),
        };
        let mut replica = Replica::new(me);
        if let Err(error) = replica.set_own_inventory(inventory.clone()) {
            log::warn!("desk: this Mac's displays were refused: {error}");
        }
        Engine {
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
        }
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
    }

    fn now_ns(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    fn shutdown(&mut self) {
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
            Event::Test(command) => self.test(command),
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
            features: Features::NONE,
        }
    }

    fn new_link(&mut self, peer: DeviceId, dir: Dir, nonce: u64, send: quinn::SendStream) -> u64 {
        self.next_link += 1;
        let id = self.next_link;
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
                nonce,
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
        let id = self.new_link(peer, Dir::In, hello.link_nonce, send);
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
            self.bind_input(id, parked.stream);
        }
        log::info!("desk: {} linked to this Mac", peer.short());
    }

    /// An input (or clip) stream from `peer`.
    fn inbound_input(&mut self, peer: DeviceId, hello: wire::Hello, stream: Stream) {
        if hello.role == StreamRole::Clip {
            // This Mac declares no CLIP feature in this slice.
            stream.reset(UNBOUND_CODE);
            return;
        }
        let state = self.peers.entry(peer).or_default();
        let slot = state.inbound.filter(|id| {
            self.links
                .get(id)
                .is_some_and(|l| l.nonce == hello.link_nonce)
        });
        if let Some(id) = slot {
            self.bind_input(id, stream);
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
            stream,
            until: Instant::now() + PARK,
        });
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
        let id = self.new_link(peer, Dir::Out, hello.link_nonce, send);
        self.peers.entry(peer).or_default().outbound = Some(id);
        self.after_hello(id, &hello);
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
        // The writer finishes what is queued; the rest stops now.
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
            // The source returns Home (step 2).
            Dir::Out => {
                if self.source_link() == Some(id) {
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
            self.close_link(id, CLOSE_CODE, "its control queue is full");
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
        let peer = link.peer;
        if let Some(state) = self.peers.get_mut(&peer) {
            state.errors = state.errors.saturating_add(1);
        }
        if close {
            log::warn!("desk: {} sent too many malformed frames", peer.short());
            self.close_link(id, PROTOCOL_CODE, "protocol errors");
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
            (Dir::Out, F::Refuse(refuse)) => self.source_refused(id, refuse),
            (Dir::Out, F::Revoke(revoke)) => self.source_revoked(id, revoke),
            // Lock-together is S10's, invites the next part's.
            (_, F::Lock(_) | F::Invite(_)) => {}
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
                link.rtt = Some(now.saturating_duration_since(link.sent[at].1));
                link.sent.drain(..=at);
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
    /// only, whatever the frame says (§4.8).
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
        let session = self.peers.get(&peer).map_or(0, |p| p.session);
        match self.replica.receive_inventory(peer, session, inventory) {
            Ok(InventoryMerge::Applied) => {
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

    /// A `DeskDoc` from `peer`: only from a Mac this Mac holds an entry for
    /// (§4.1); stamps never say who sent it.
    fn doc(&mut self, daemon: &Arc<Daemon>, id: u64, peer: DeviceId, doc: proto::DeskDoc) {
        if !policy::entry(&daemon.policy().read().unwrap(), &peer) {
            log::debug!(
                "desk: ignored a desk document from {}: no entry here",
                peer.short()
            );
            return;
        }
        let doc = match wire::doc_from_wire(&doc) {
            Ok(doc) => doc,
            Err(error) => {
                self.protocol_error(id, &error);
                return;
            }
        };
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

    /// Sends the document to every linked peer but `except`, once each.
    fn broadcast_doc(&mut self, except: Option<DeviceId>) {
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
        if transition.ends_streams() {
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
        let frame = wire::answer_to_wire(&decision.answer);
        match decision.answer {
            Answer::Admit { generation, .. } => {
                if let Err(refusal) = self.target.open_stream(
                    &mut self.adapter,
                    &peer,
                    enter.epoch,
                    generation,
                    now_ns,
                ) {
                    log::warn!("desk: stream of {} not opened: {refusal:?}", peer.short());
                }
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
                    let _ = self.target.receive(
                        &mut self.adapter,
                        &gates,
                        &panels,
                        &peer,
                        &event,
                        size,
                        now_ns,
                    );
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
                clipboard: false,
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
    /// when `notify` (§5.4).
    fn go_home(&mut self, why: Reason, notify: bool) {
        match std::mem::replace(&mut self.source, Source::Home) {
            Source::Home => {}
            Source::Entering { reply, .. } => {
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

    fn source_enter(&mut self, target: DeviceId, reply: oneshot::Sender<Result<u64, String>>) {
        let Some(link) = self.peers.get(&target).and_then(|p| p.outbound) else {
            let _ = reply.send(Err("no link".into()));
            return;
        };
        let Some(panel) = self
            .replica
            .topology()
            .panels
            .into_iter()
            .find(|p| p.device == target)
        else {
            let _ = reply.send(Err("not on the desk".into()));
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
        if let Source::Entering {
            reply: Some(previous),
            ..
        } = std::mem::replace(&mut self.source, Source::Home)
        {
            let _ = previous.send(Err("superseded".into()));
        }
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
            reply: Some(reply),
        };
    }

    fn source_admitted(&mut self, id: u64, peer: DeviceId, admit: proto::Admit) {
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
            self.release_and_leave(id, admit.generation, 1, Reason::None);
            return;
        }
        if let Source::Entering {
            reply: Some(reply), ..
        } = std::mem::replace(
            &mut self.source,
            Source::Sending {
                target: peer,
                link: id,
                generation: admit.generation,
                sequence: 0,
            },
        ) {
            let _ = reply.send(Ok(admit.generation));
        }
    }

    fn source_refused(&mut self, id: u64, refuse: proto::Refuse) {
        let pending = matches!(
            self.source,
            Source::Entering { link, request, .. } if link == id && request == refuse.request
        );
        if pending {
            self.go_home(reason(refuse.reason), false);
        }
    }

    fn source_revoked(&mut self, id: u64, revoke: proto::Revoke) {
        let current = matches!(
            self.source,
            Source::Sending { link, generation, .. } if link == id && generation == revoke.generation
        );
        if current {
            let why = reason(revoke.reason);
            self.last_revoke = Some(why);
            self.source = Source::Home;
            log::info!("desk: sent back home: {why:?}");
        }
    }

    fn source_send(&mut self, epoch: Option<Epoch>, bodies: Vec<DeskBody>) -> bool {
        let Source::Sending {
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
            self.go_home(Reason::Overloaded, true);
        }
        fits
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
        self.publish_run();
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
        for (id, why) in close {
            self.close_link(id, CLOSE_CODE, why);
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
    // Tests
    // -----------------------------------------------------------------------

    fn test(&mut self, command: TestCommand) {
        match command {
            TestCommand::Snapshot(reply) => {
                let _ = reply.send(self.snapshot());
            }
            TestCommand::Enter { target, reply } => self.source_enter(target, reply),
            TestCommand::Send {
                epoch,
                bodies,
                reply,
            } => {
                let _ = reply.send(self.source_send(epoch, bodies));
            }
            TestCommand::Leave(reply) => {
                self.go_home(Reason::None, true);
                let _ = reply.send(());
            }
            TestCommand::LocalInput(reply) => {
                self.last_local = Some(self.now_ns());
                // Own hardware wins while this Mac is Home (§5.6).
                if matches!(self.source, Source::Home) {
                    if let Some(ended) = self.seat.revoke(Reason::LocalInput) {
                        self.ended(ended);
                    }
                }
                let _ = reply.send(());
            }
            TestCommand::Chord(reply) => {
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
            TestCommand::Resume(reply) => {
                let done = match self.replica.resume(mint_epoch(rand::random())) {
                    Ok(_) => {
                        self.broadcast_doc(None);
                        self.publish_run();
                        true
                    }
                    Err(error) => {
                        log::warn!("desk: resume not written: {error}");
                        false
                    }
                };
                let _ = reply.send(done);
            }
            TestCommand::AdmitDelay(delay, reply) => {
                self.admit_delay = delay;
                let _ = reply.send(());
            }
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
        }
    }
}

/// The reconnect backoff: 1, 2, 4, then 8 s (§4.6).
fn backoff(attempts: u32) -> Duration {
    Duration::from_secs(1 << attempts.min(3))
}

fn reason(code: i32) -> Reason {
    wire::reason_from_wire(code).unwrap_or(Reason::None)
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
    use super::*;

    #[test]
    fn reconnect_backoff_doubles_to_eight_seconds() {
        let delays: Vec<u64> = (0..6).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(delays, vec![1, 2, 4, 8, 8, 8]);
    }
}
