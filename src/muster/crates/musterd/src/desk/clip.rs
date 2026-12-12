//! Clipboard sharing over `desk.v1` (ADR 0431; desk-and-displays §3, §4.2,
//! §4.7, §5.9, §6.3, §6.7, §10): the pasteboard helper's lifetime, the clip
//! streams each way, and both halves of the gate around them. What a clip
//! is, which copies a Mac sends and how a transfer is cut and reassembled
//! are `muster_desk::clipboard`'s; this module decides when and to whom,
//! and moves the bytes. The desk [`engine`](super::engine) owns one
//! [`Clipboard`] and feeds it the facts it needs.
//!
//! **The helper.** `muster-panel --desk-pasteboard` holds the pasteboard on
//! its own main thread, spawned by musterd as an ordinary child. It runs
//! only while this Mac takes part in the desk (sharing on, the run active,
//! no stop reason) and shares with at least one Mac it added (ADR 0455,
//! [`clipboard::helper_wanted`]). When it stops being wanted (a pause,
//! "Pause Sharing and Quit", the chord, a received `run.active = false`,
//! the interruption stop, the last shared Mac gone), every transfer is
//! aborted both ways, partial assemblies are dropped, and the helper ends.
//! A helper that exits by itself is started again with a backoff. The
//! helper reads a changed board only while some peer's [`Route`] allows a
//! copy now; otherwise (this Mac locked or covered, no peer available) it
//! follows the change count alone, and a copy made meanwhile is never
//! sent.
//!
//! **Sending** (X to Y, on X's link to Y). A copy the helper reports goes
//! to each peer whose [`Route`] allows it now (`SendGate`): this Mac takes
//! part and is neither locked nor covered, it shares with the peer
//! (`authorize(peer, Desk(Clipboard))`), the peer declared
//! [`Features::CLIP`] in its `Hello` reply, and the peer's latest `Status`
//! is `AVAILABLE` and grants this Mac the clipboard (it shares back), and
//! over a relayed PeerLink path admits over one (ADR 0455). Each transfer is its own stream: `Hello{CLIP}` with the
//! link's nonce, the `ClipHeader` naming this Mac's run epoch, then the
//! chunks, then the end of the stream. Per peer one transfer is in flight
//! and one copy waits behind it; a newer copy replaces the waiting one
//! (§4.7). A transfer counts as delivered when the receiver ends its half
//! of the stream; a reset is a refusal. The gate is checked again every
//! tick, and a transfer whose gate no longer holds is aborted (§6.7).
//!
//! **Receiving.** A clip stream binds to the peer's control link with the
//! same nonce, as an input stream does (§4.2), and only if this Mac
//! declared `CLIP`. At the `ClipHeader`, before any chunk is buffered, and
//! again at every chunk and every tick, the [`FenceFacts`] are checked:
//! `authorize(peer, Desk(Clipboard))`, this Mac's own `run.active`, the
//! header's epoch against this Mac's run epoch, a stream on a lane or a
//! direct PeerLink path unless this Mac allows relaying (ADR 0455), and the
//! peer's last `Status` not paused or stopped. A refusal resets the stream
//! and drops what it held. A complete clip is written to the pasteboard
//! with the remote marker, latest first, so it is never sent on (no echo).
//! One clip stream per link is received at a time; a newer one replaces
//! it.
//!
//! The engine never waits on a clip: a transfer is encoded and written on
//! its own task, the pasteboard is written on another, and the engine only
//! assembles received chunks (decoding a clip once, when it is whole). A
//! clip stream's reader hands it one header and no more bytes than that
//! header names, so a clip cannot crowd input out of the engine's inbox.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use muster_core::DeviceId;
use muster_desk::admission::Reason;
use muster_desk::clipboard::{self, Clip, ClipError, Fence, Receiver, Sender};
use muster_desk::event::Epoch;
use muster_desk::run::Run;
use muster_desk::wire::{self, Features, Incoming, PeerStatus, Reader, StreamRole, WireError};
use muster_net::node::Node;
use muster_proto::desk::v1 as proto;
use muster_proto::desk::v1::frame::F;
use quinn::{RecvStream, SendStream, VarInt};
use tokio::sync::{Notify, mpsc};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use super::binding::Via;
use super::service::{self, CLIP_PRIORITY, Event, PROTOCOL_CODE, Stream};

/// A clip stream the receiver refused at its fence (§6.3), or whose bytes
/// were not a transfer.
pub const CLIP_REFUSED_CODE: u32 = 0x6465_0004;
/// A clip stream ended by a pause, the chord, a stopped run, the
/// interruption stop, a lost right, a lost link or a newer transfer.
pub const CLIP_ABORTED_CODE: u32 = 0x6465_0005;

/// How long a transfer may take to open its stream.
const OPEN: Duration = Duration::from_secs(5);
/// A clip stream that moves no bytes for this long is aborted, on either
/// side, so a peer that stops reading or writing holds nothing.
const IDLE: Duration = Duration::from_secs(10);
/// How long a sender waits, after its last chunk, for the receiver to end
/// its half of the stream.
const DELIVERY: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// The helper as the engine sees it
// ---------------------------------------------------------------------------

/// What the pasteboard helper reports on its own.
#[derive(Debug)]
pub(crate) enum Notice {
    /// The person copied something a desk sends: a new copy, never a
    /// remote write.
    Copied(Clip),
    /// The helper is gone: it exited, or stalled and was killed.
    Exited,
}

/// A running pasteboard helper.
#[async_trait]
pub(crate) trait Pasteboard: Send + Sync {
    /// Whether the helper reads a changed board; it starts off. While it is
    /// off it follows the change count alone, and a copy made then is never
    /// reported (`muster_desk::clipboard::Watcher::set_reading`).
    fn set_reading(&self, reading: bool);
    /// Writes a clip from another Mac, with the remote marker. False if the
    /// board refused it.
    async fn apply(&self, clip: &Clip) -> Result<bool, String>;
    /// Stops the helper; returns once it is gone.
    async fn stop(&self);
}

/// A started helper and its notices, which end with [`Notice::Exited`].
pub(crate) type Started = (Arc<dyn Pasteboard>, mpsc::Receiver<Notice>);

/// Starts pasteboard helpers.
#[async_trait]
pub(crate) trait Launcher: Send + Sync {
    async fn launch(&self) -> Result<Started, String>;
}

/// `muster-panel --desk-pasteboard`, the bundle's helper on the general
/// pasteboard. The macOS daemon starts the desk service with the input
/// adapter and [`panel::PanelLauncher`] (S9, ADR 0429:
/// `Daemon::start_desk_adapter`); tests use `FakePasteboard` instead.
#[cfg(target_os = "macos")]
pub(crate) mod panel {
    use std::sync::Arc;

    use async_trait::async_trait;
    use muster_desk::clipboard::Clip;
    use muster_platform::macos::pasteboard_client::{Notice as ClientNotice, PasteboardClient};
    use tokio::sync::mpsc;

    use super::{Launcher, Notice, Pasteboard, Started};

    /// Notices waiting for the engine from one helper.
    const NOTICES: usize = 8;

    pub(crate) struct PanelLauncher;

    #[async_trait]
    impl Launcher for PanelLauncher {
        async fn launch(&self) -> Result<Started, String> {
            let path = muster_platform::macos::bundle::panel()?;
            // An ordinary child of musterd, like the other panel modes: a
            // pasteboard privacy prompt names musterd's responsible
            // identity, not the helper (desk-and-displays §3, §14 item 5).
            let (client, mut notices) = PasteboardClient::spawn(&path)
                .await
                .map_err(|error| error.to_string())?;
            log::info!("desk pasteboard helper ready: pid {}", client.ready().pid);
            let (sender, receiver) = mpsc::channel(NOTICES);
            tokio::spawn(async move {
                while let Some(notice) = notices.recv().await {
                    let notice = match notice {
                        ClientNotice::Copied(clip) => Notice::Copied(clip),
                        // `Exited` follows; the transfer it was for is lost.
                        ClientNotice::Stalled => {
                            log::warn!("desk: the pasteboard helper stalled and was killed");
                            continue;
                        }
                        ClientNotice::Exited => Notice::Exited,
                    };
                    let exited = matches!(notice, Notice::Exited);
                    if sender.send(notice).await.is_err() || exited {
                        break;
                    }
                }
            });
            Ok((Arc::new(Helper(client)), receiver))
        }
    }

    struct Helper(PasteboardClient);

    #[async_trait]
    impl Pasteboard for Helper {
        fn set_reading(&self, reading: bool) {
            self.0.set_reading(reading);
        }
        async fn apply(&self, clip: &Clip) -> Result<bool, String> {
            self.0.apply(clip).await.map_err(|error| error.to_string())
        }
        async fn stop(&self) {
            self.0.stop().await;
        }
    }
}

// ---------------------------------------------------------------------------
// Events and facts
// ---------------------------------------------------------------------------

/// What the clipboard's tasks tell the engine.
pub(crate) enum ClipEvent {
    /// The helper of `session` started, or did not.
    Launched {
        session: u64,
        result: Result<Started, String>,
    },
    /// The helper of `session` reported a copy.
    Copied { session: u64, clip: Clip },
    /// The helper of `session` is gone.
    Exited { session: u64 },
    /// A received clip was written to the pasteboard, or not.
    Applied { session: u64, ok: bool },
    /// Clip stream `stream` delivered a frame.
    Frame { stream: u64, frame: F },
    /// Clip stream `stream` delivered bytes that are no frame of a clip
    /// stream; it is closed.
    Failed { stream: u64, error: WireError },
    /// Clip stream `stream` ended.
    Ended { stream: u64 },
    /// The transfer `id` to `peer` ended.
    Sent {
        peer: DeviceId,
        id: u64,
        outcome: Outcome,
    },
}

/// How a transfer ended on the sender.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The receiver took the whole clip.
    Delivered,
    /// The receiver refused or dropped it.
    Refused,
    /// This Mac aborted it.
    Aborted,
    /// The stream did not open, or broke.
    Failed,
}

/// The sender's half of the gate for one peer (§6.3), as the engine sees it
/// now, and how to reach it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Route {
    /// This Mac's control link to the peer.
    pub link: u64,
    /// That link's carrier, which its clip streams open on (ADR 0452).
    pub via: Via,
    /// The `Hello` that opens a clip stream on that link.
    pub hello: wire::Hello,
    /// `SendGate::allows`.
    pub allowed: bool,
}

/// The receiver's half of the gate for one peer (§6.3), as the engine sees
/// it now.
#[derive(Clone, Debug)]
pub(crate) struct FenceFacts {
    /// `authorize(peer, Desk(Clipboard))` on a fresh `TargetState`.
    pub authorized: bool,
    /// This Mac's run register.
    pub run: Run,
    /// The peer's last `Status` on this Mac's link to it.
    pub peer: Option<PeerStatus>,
    /// This Mac's PeerLink path to the peer is relayed, or not known to be
    /// direct.
    pub relayed: bool,
    /// This Mac's `allow_relay`.
    pub allow_relay: bool,
}

impl FenceFacts {
    /// The fence for a stream on a desk lane (`lane`, never relayed) or on
    /// PeerLink (ADR 0455).
    fn fence(&self, lane: bool) -> Fence<'_> {
        Fence {
            authorized: self.authorized,
            run: self.run,
            peer: self.peer.as_ref(),
            relayed: !lane && self.relayed,
            allow_relay: self.allow_relay,
        }
    }
}

/// The clipboard as the tests see it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipView {
    /// The pasteboard helper runs.
    pub helper: bool,
    /// The helper is told to read changed boards: some peer could take a
    /// copy now.
    pub reading: bool,
    /// Transfers in flight from this Mac, and copies waiting behind them.
    pub sending: usize,
    pub pending: usize,
    /// Clip streams bound on this Mac, and the bytes they hold.
    pub receiving: usize,
    pub buffered: usize,
    /// Clip streams other Macs opened to this Mac since the service
    /// started, bound or not.
    pub streams_in: u64,
    /// Transfers this Mac started since the service started, each on its
    /// own clip stream.
    pub streams_out: u64,
    /// Transfers each peer took from this Mac.
    pub delivered: BTreeMap<DeviceId, u64>,
    /// Transfers each peer refused or dropped.
    pub refused_by: BTreeMap<DeviceId, u64>,
    /// Clips this Mac received whole, and wrote to its pasteboard.
    pub received: u64,
    pub applied: u64,
    /// Clip streams this Mac refused at its fence.
    pub refused: u64,
    /// Transfers this Mac aborted, either way.
    pub aborted: u64,
}

// ---------------------------------------------------------------------------
// The clipboard
// ---------------------------------------------------------------------------

/// One pair and direction's transfers (§4.7): one in flight and one
/// waiting; a newer copy replaces the waiting one.
#[derive(Debug)]
struct Lane<T> {
    in_flight: Option<T>,
    pending: Option<Arc<Clip>>,
}

impl<T> Default for Lane<T> {
    fn default() -> Lane<T> {
        Lane {
            in_flight: None,
            pending: None,
        }
    }
}

impl<T> Lane<T> {
    /// A new copy for this peer: the clip to start now, or `None` when it
    /// waits behind the transfer in flight, replacing an older waiting one.
    fn offer(&mut self, clip: Arc<Clip>) -> Option<Arc<Clip>> {
        if self.in_flight.is_none() {
            Some(clip)
        } else {
            self.pending = Some(clip);
            None
        }
    }

    /// The transfer in flight ended: the copy waiting behind it, if any.
    fn finished(&mut self) -> Option<Arc<Clip>> {
        self.in_flight = None;
        self.pending.take()
    }

    /// Ends the lane: the transfer in flight, to abort, and nothing waits.
    fn clear(&mut self) -> Option<T> {
        self.pending = None;
        self.in_flight.take()
    }
}

/// A transfer in flight from this Mac.
#[derive(Debug)]
struct Transfer {
    id: u64,
    link: u64,
    cancel: CancellationToken,
}

/// A clip stream bound on this Mac.
struct Inbound {
    peer: DeviceId,
    link: u64,
    /// Its link is on a desk lane, not PeerLink.
    lane: bool,
    receiver: Receiver,
    send: SendStream,
    reader: AbortHandle,
    heard: Instant,
}

/// The pasteboard helper's state.
enum Helper {
    /// Not running; started again no sooner than `retry`.
    Off {
        retry: Option<Instant>,
    },
    Starting {
        session: u64,
        task: AbortHandle,
    },
    Running {
        session: u64,
        pasteboard: Arc<dyn Pasteboard>,
        applier: Arc<Applier>,
        tasks: Vec<AbortHandle>,
    },
}

/// The clip to write next: the latest wins.
#[derive(Default)]
struct Applier {
    slot: Mutex<Option<Clip>>,
    notify: Notify,
}

impl Applier {
    fn put(&self, clip: Option<Clip>) {
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = clip;
        self.notify.notify_one();
    }

    fn take(&self) -> Option<Clip> {
        self.slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

#[derive(Clone, Debug, Default)]
struct Stats {
    streams_in: u64,
    streams_out: u64,
    delivered: BTreeMap<DeviceId, u64>,
    refused_by: BTreeMap<DeviceId, u64>,
    received: u64,
    applied: u64,
    refused: u64,
    aborted: u64,
}

/// This Mac's clipboard sharing: the helper, the transfers it sends and the
/// clip streams it receives. Owned by the desk engine.
pub(crate) struct Clipboard {
    launcher: Option<Arc<dyn Launcher>>,
    tx: mpsc::Sender<Event>,
    helper: Helper,
    /// Whether the helper reads a changed board (§6.3).
    reading: bool,
    attempts: u32,
    next_session: u64,
    lanes: HashMap<DeviceId, Lane<Transfer>>,
    inbound: HashMap<u64, Inbound>,
    next_stream: u64,
    next_transfer: u64,
    /// Held before each chunk a transfer sends; tests only.
    chunk_delay: Duration,
    stats: Stats,
}

impl Clipboard {
    /// Clipboard sharing with helpers from `launcher`; none at all without
    /// one, and then this Mac never declares [`Features::CLIP`].
    pub(crate) fn new(launcher: Option<Arc<dyn Launcher>>, tx: mpsc::Sender<Event>) -> Clipboard {
        Clipboard {
            launcher,
            tx,
            helper: Helper::Off { retry: None },
            reading: false,
            attempts: 0,
            next_session: 0,
            lanes: HashMap::new(),
            inbound: HashMap::new(),
            next_stream: 0,
            next_transfer: 0,
            chunk_delay: Duration::ZERO,
            stats: Stats::default(),
        }
    }

    /// What this Mac declares in every `Hello` (§4.1).
    pub(crate) fn features(&self) -> Features {
        if self.launcher.is_some() {
            Features::CLIP
        } else {
            Features::NONE
        }
    }

    /// The pasteboard helper runs.
    pub(crate) fn running(&self) -> bool {
        matches!(self.helper, Helper::Running { .. })
    }

    /// A transfer is in flight either way.
    pub(crate) fn busy(&self) -> bool {
        !self.inbound.is_empty() || self.lanes.values().any(|lane| lane.in_flight.is_some())
    }

    pub(crate) fn set_chunk_delay(&mut self, delay: Duration) {
        self.chunk_delay = delay;
    }

    /// Whether the helper reads a changed board: only while some peer's
    /// route allows a copy now (§6.3). Otherwise the person's copies are
    /// not read for nothing; the helper follows the change count alone,
    /// and a copy made meanwhile is never sent.
    pub(crate) fn set_reading(&mut self, reading: bool) {
        if reading == self.reading {
            return;
        }
        self.reading = reading;
        if let Helper::Running { pasteboard, .. } = &self.helper {
            pasteboard.set_reading(reading);
        }
    }

    // -----------------------------------------------------------------------
    // The helper
    // -----------------------------------------------------------------------

    /// Starts or stops the helper (desk-and-displays §3). When it is not
    /// wanted, every transfer is aborted both ways and the helper ends.
    pub(crate) fn want(&mut self, wanted: bool, now: Instant) {
        if !wanted {
            self.abort_all();
            self.reading = false;
            if !matches!(self.helper, Helper::Off { .. }) {
                log::info!("desk: clipboard sharing stops; the pasteboard helper ends");
            }
            if let Some(pasteboard) = self.stop_helper() {
                tokio::spawn(async move { pasteboard.stop().await });
            }
            self.attempts = 0;
            return;
        }
        let Some(launcher) = self.launcher.clone() else {
            return;
        };
        let Helper::Off { retry } = self.helper else {
            return;
        };
        if retry.is_some_and(|at| now < at) {
            return;
        }
        self.next_session += 1;
        let session = self.next_session;
        let tx = self.tx.clone();
        let task = tokio::spawn(async move {
            let result = launcher.launch().await;
            let event = Event::Clip(ClipEvent::Launched { session, result });
            // An engine that is gone never takes the helper: stop it.
            if let Err(mpsc::error::SendError(Event::Clip(ClipEvent::Launched {
                result: Ok((pasteboard, _)),
                ..
            }))) = tx.send(event).await
            {
                pasteboard.stop().await;
            }
        });
        self.helper = Helper::Starting {
            session,
            task: task.abort_handle(),
        };
    }

    /// Leaves the helper off; the one to stop, if it ran.
    fn stop_helper(&mut self) -> Option<Arc<dyn Pasteboard>> {
        match std::mem::replace(&mut self.helper, Helper::Off { retry: None }) {
            Helper::Off { .. } => None,
            Helper::Starting { task, .. } => {
                // A launch that completes anyway is stopped when its event
                // finds no helper starting.
                task.abort();
                None
            }
            Helper::Running {
                pasteboard,
                applier,
                tasks,
                ..
            } => {
                applier.put(None);
                for task in tasks {
                    task.abort();
                }
                Some(pasteboard)
            }
        }
    }

    /// The helper went away or did not start: try again after the backoff.
    fn retry_later(&mut self, now: Instant) {
        if let Some(pasteboard) = self.stop_helper() {
            tokio::spawn(async move { pasteboard.stop().await });
        }
        let wait = Duration::from_secs(1 << self.attempts.min(5));
        self.attempts = self.attempts.saturating_add(1);
        self.helper = Helper::Off {
            retry: Some(now + wait),
        };
    }

    fn current(&self, session: u64) -> bool {
        match &self.helper {
            Helper::Starting { session: s, .. } | Helper::Running { session: s, .. } => {
                *s == session
            }
            Helper::Off { .. } => false,
        }
    }

    /// One of the helper's events (the engine handles the stream frames,
    /// ends and the transfers' ends itself); a copy to send, if the helper
    /// reported one.
    pub(crate) fn event(&mut self, event: ClipEvent, now: Instant) -> Option<Clip> {
        match event {
            ClipEvent::Launched { session, result } => {
                let starting =
                    matches!(self.helper, Helper::Starting { session: s, .. } if s == session);
                match result {
                    Ok((pasteboard, notices)) if starting => {
                        self.attempts = 0;
                        pasteboard.set_reading(self.reading);
                        let applier = Arc::new(Applier::default());
                        let forward = tokio::spawn(forward(session, notices, self.tx.clone()));
                        let apply = tokio::spawn(apply(
                            session,
                            pasteboard.clone(),
                            applier.clone(),
                            self.tx.clone(),
                        ));
                        self.helper = Helper::Running {
                            session,
                            pasteboard,
                            applier,
                            tasks: vec![forward.abort_handle(), apply.abort_handle()],
                        };
                        log::info!("desk: the pasteboard helper runs");
                    }
                    Ok((pasteboard, _)) => {
                        tokio::spawn(async move { pasteboard.stop().await });
                    }
                    Err(error) if starting => {
                        log::warn!("desk: the pasteboard helper did not start: {error}");
                        self.retry_later(now);
                    }
                    Err(_) => {}
                }
                None
            }
            ClipEvent::Copied { session, clip } => {
                (self.running() && self.current(session)).then_some(clip)
            }
            ClipEvent::Exited { session } => {
                if self.running() && self.current(session) {
                    log::warn!("desk: the pasteboard helper exited; starting it again");
                    // Nothing received can be written now.
                    self.abort_inbound();
                    self.retry_later(now);
                }
                None
            }
            ClipEvent::Applied { session, ok } => {
                if ok && self.current(session) {
                    self.stats.applied += 1;
                }
                None
            }
            _ => None,
        }
    }

    // -----------------------------------------------------------------------
    // Sending
    // -----------------------------------------------------------------------

    /// A copy to send: to each peer whose route allows it now, under this
    /// Mac's run `epoch`.
    pub(crate) fn offer(
        &mut self,
        clip: Clip,
        routes: &HashMap<DeviceId, Route>,
        epoch: Epoch,
        node: &Arc<Node>,
    ) {
        let clip = Arc::new(clip);
        for (peer, route) in routes {
            if !route.allowed {
                continue;
            }
            let lane = self.lanes.entry(*peer).or_default();
            if let Some(clip) = lane.offer(clip.clone()) {
                self.start(*peer, route, clip, epoch, node);
            }
        }
    }

    fn start(
        &mut self,
        peer: DeviceId,
        route: &Route,
        clip: Arc<Clip>,
        epoch: Epoch,
        node: &Arc<Node>,
    ) {
        self.next_transfer += 1;
        self.stats.streams_out += 1;
        let id = self.next_transfer;
        let cancel = CancellationToken::new();
        tokio::spawn(send(
            node.clone(),
            peer,
            route.via,
            route.hello,
            clip,
            id,
            epoch,
            self.chunk_delay,
            cancel.clone(),
            self.tx.clone(),
        ));
        self.lanes.entry(peer).or_default().in_flight = Some(Transfer {
            id,
            link: route.link,
            cancel,
        });
    }

    /// The transfer `id` to `peer` ended; the copy waiting behind it starts
    /// if `route` allows it now.
    pub(crate) fn sent(
        &mut self,
        peer: DeviceId,
        id: u64,
        outcome: Outcome,
        route: Option<&Route>,
        epoch: Epoch,
        node: &Arc<Node>,
    ) {
        let Some(lane) = self.lanes.get_mut(&peer) else {
            return;
        };
        // An aborted transfer left the lane when it was aborted.
        if !lane.in_flight.as_ref().is_some_and(|t| t.id == id) {
            return;
        }
        match outcome {
            Outcome::Delivered => *self.stats.delivered.entry(peer).or_default() += 1,
            Outcome::Refused => {
                log::info!("desk: {} did not take a clip", peer.short());
                *self.stats.refused_by.entry(peer).or_default() += 1;
            }
            Outcome::Aborted => self.stats.aborted += 1,
            Outcome::Failed => log::info!("desk: a clip to {} was not sent", peer.short()),
        }
        let next = lane.finished();
        if let (Some(clip), Some(route)) = (next, route.filter(|r| r.allowed)) {
            self.start(peer, route, clip, epoch, node);
        }
    }

    /// Aborts each transfer whose gate no longer holds, or whose link is
    /// not the peer's current one (§6.3, §6.7).
    pub(crate) fn recheck_sending(&mut self, routes: &HashMap<DeviceId, Route>) {
        let mut aborted = 0;
        for (peer, lane) in &mut self.lanes {
            let holds = lane.in_flight.as_ref().is_none_or(|transfer| {
                routes
                    .get(peer)
                    .is_some_and(|r| r.allowed && r.link == transfer.link)
            });
            if !holds {
                if let Some(transfer) = lane.clear() {
                    log::info!("desk: a clip to {} aborted", peer.short());
                    transfer.cancel.cancel();
                    aborted += 1;
                }
            }
        }
        self.stats.aborted += aborted;
    }

    // -----------------------------------------------------------------------
    // Receiving
    // -----------------------------------------------------------------------

    /// A clip stream opened to this Mac, bound or not.
    pub(crate) fn stream_opened(&mut self) {
        self.stats.streams_in += 1;
    }

    /// Binds a clip stream from `peer` to its control link `link` and
    /// starts reading it. A newer transfer on the link replaces an older
    /// one. Without a running helper there is nowhere to write a clip, and
    /// the stream is refused before anything is read.
    pub(crate) fn bind(&mut self, link: u64, peer: DeviceId, lane: bool, stream: Stream) {
        if !self.running() {
            log::info!("desk: refused a clip from {}: not sharing", peer.short());
            stream.reset(CLIP_REFUSED_CODE);
            self.stats.refused += 1;
            return;
        }
        let older: Vec<u64> = self
            .inbound
            .iter()
            .filter(|(_, inbound)| inbound.link == link)
            .map(|(id, _)| *id)
            .collect();
        for id in older {
            self.drop_stream(id, CLIP_ABORTED_CODE);
            self.stats.aborted += 1;
        }
        self.next_stream += 1;
        let id = self.next_stream;
        let Stream { send, recv, reader } = stream;
        let task = tokio::spawn(read(recv, reader, id, self.tx.clone()));
        self.inbound.insert(
            id,
            Inbound {
                peer,
                link,
                lane,
                receiver: Receiver::new(),
                send,
                reader: task.abort_handle(),
                heard: Instant::now(),
            },
        );
    }

    /// The peer whose clip stream `stream` is.
    pub(crate) fn stream_peer(&self, stream: u64) -> Option<DeviceId> {
        self.inbound.get(&stream).map(|inbound| inbound.peer)
    }

    /// The peers this Mac receives clip streams from.
    pub(crate) fn receiving_peers(&self) -> Vec<DeviceId> {
        let mut peers: Vec<DeviceId> = self.inbound.values().map(|i| i.peer).collect();
        peers.sort();
        peers.dedup();
        peers
    }

    /// One frame of clip stream `stream`, behind the receiver's fence:
    /// checked at the header before anything is buffered, and at every
    /// chunk. A complete clip goes to the pasteboard. Returns a protocol
    /// error to count on the stream's link, if the peer sent one.
    pub(crate) fn frame(
        &mut self,
        stream: u64,
        frame: F,
        facts: &FenceFacts,
    ) -> Option<(u64, WireError)> {
        let running = self.running();
        let inbound = self.inbound.get_mut(&stream)?;
        inbound.heard = Instant::now();
        let fence = facts.fence(inbound.lane);
        let result = match frame {
            // Nowhere to write a clip: nothing is buffered for it.
            _ if !running => Err(ClipError::Refused(Reason::AdapterDown)),
            F::ClipHeader(header) => clipboard::header_from_wire(&header)
                .and_then(|header| inbound.receiver.header(&header, &fence))
                .map(|()| None),
            F::ClipChunk(chunk) => inbound
                .receiver
                .chunk(clipboard::chunk_from_wire(chunk), &fence),
            // The reader passes clip frames only.
            _ => return None,
        };
        let (peer, link) = (inbound.peer, inbound.link);
        match result {
            Ok(None) => None,
            Ok(Some(clip)) => {
                if let Some(mut inbound) = self.inbound.remove(&stream) {
                    // Ending this half tells the sender the clip was taken.
                    let _ = inbound.send.finish();
                    inbound.reader.abort();
                }
                self.stats.received += 1;
                if let Helper::Running { applier, .. } = &self.helper {
                    applier.put(Some(clip));
                }
                None
            }
            Err(ClipError::Refused(reason)) => {
                log::info!("desk: refused a clip from {}: {reason:?}", peer.short());
                self.drop_stream(stream, CLIP_REFUSED_CODE);
                self.stats.refused += 1;
                None
            }
            Err(error) => {
                log::info!("desk: a broken clip from {}: {error}", peer.short());
                self.drop_stream(stream, CLIP_REFUSED_CODE);
                Some((link, WireError::Malformed))
            }
        }
    }

    /// Clip stream `stream` sent bytes that are no clip frame: it is
    /// closed, and a protocol error is counted on its link if this is one.
    pub(crate) fn failed(&mut self, stream: u64, error: &WireError) -> Option<u64> {
        let link = self.inbound.get(&stream)?.link;
        self.drop_stream(stream, PROTOCOL_CODE);
        error.is_protocol_error().then_some(link)
    }

    /// Clip stream `stream` ended before its clip was whole: the sender
    /// gave it up, and what it sent is dropped.
    pub(crate) fn ended(&mut self, stream: u64) {
        if self.inbound.contains_key(&stream) {
            self.drop_stream(stream, CLIP_ABORTED_CODE);
        }
    }

    /// Checks every clip stream's fence again, and drops one that has
    /// failed it or moved nothing for [`IDLE`].
    pub(crate) fn recheck_receiving(
        &mut self,
        facts: &HashMap<DeviceId, FenceFacts>,
        now: Instant,
    ) {
        let failed: Vec<(u64, bool)> = self
            .inbound
            .iter()
            .filter_map(|(id, inbound)| {
                let idle = now.saturating_duration_since(inbound.heard) > IDLE;
                let refused = inbound.receiver.transfer().is_some_and(|header| {
                    facts
                        .get(&inbound.peer)
                        .is_none_or(|f| f.fence(inbound.lane).check(header.epoch).is_err())
                });
                (idle || refused).then_some((*id, refused))
            })
            .collect();
        for (id, refused) in failed {
            if refused {
                self.drop_stream(id, CLIP_REFUSED_CODE);
                self.stats.refused += 1;
            } else {
                self.drop_stream(id, CLIP_ABORTED_CODE);
                self.stats.aborted += 1;
            }
        }
    }

    fn drop_stream(&mut self, stream: u64, code: u32) {
        if let Some(mut inbound) = self.inbound.remove(&stream) {
            let _ = inbound.send.reset(VarInt::from_u32(code));
            inbound.reader.abort();
        }
    }

    // -----------------------------------------------------------------------
    // Aborts
    // -----------------------------------------------------------------------

    fn abort_inbound(&mut self) {
        let ids: Vec<u64> = self.inbound.keys().copied().collect();
        self.stats.aborted += ids.len() as u64;
        for id in ids {
            self.drop_stream(id, CLIP_ABORTED_CODE);
        }
        if let Helper::Running { applier, .. } = &self.helper {
            applier.put(None);
        }
    }

    /// Aborts every transfer both ways and drops every partial assembly
    /// and the clip waiting to be written: a pause, the chord, a stopped
    /// run or a new epoch, the interruption stop.
    pub(crate) fn abort_all(&mut self) {
        for (peer, lane) in &mut self.lanes {
            if let Some(transfer) = lane.clear() {
                log::info!("desk: a clip to {} aborted", peer.short());
                transfer.cancel.cancel();
                self.stats.aborted += 1;
            }
        }
        self.abort_inbound();
    }

    /// Link `link` closed: the transfers on it end.
    pub(crate) fn abort_link(&mut self, link: u64) {
        for lane in self.lanes.values_mut() {
            if lane.in_flight.as_ref().is_some_and(|t| t.link == link) {
                if let Some(transfer) = lane.clear() {
                    transfer.cancel.cancel();
                    self.stats.aborted += 1;
                }
            }
        }
        let ids: Vec<u64> = self
            .inbound
            .iter()
            .filter(|(_, inbound)| inbound.link == link)
            .map(|(id, _)| *id)
            .collect();
        self.stats.aborted += ids.len() as u64;
        for id in ids {
            self.drop_stream(id, CLIP_ABORTED_CODE);
        }
    }

    /// The desk service or musterd stops: every transfer ends, and the
    /// helper is gone when this returns. ("Pause Sharing and Quit" is a
    /// Pause, and ends the helper through [`Clipboard::want`].)
    pub(crate) async fn shutdown(&mut self) {
        self.abort_all();
        if let Some(pasteboard) = self.stop_helper() {
            pasteboard.stop().await;
        }
    }

    pub(crate) fn view(&self) -> ClipView {
        ClipView {
            helper: self.running(),
            reading: self.running() && self.reading,
            sending: self
                .lanes
                .values()
                .filter(|lane| lane.in_flight.is_some())
                .count(),
            pending: self
                .lanes
                .values()
                .filter(|lane| lane.pending.is_some())
                .count(),
            receiving: self.inbound.len(),
            buffered: self.inbound.values().map(|i| i.receiver.buffered()).sum(),
            streams_in: self.stats.streams_in,
            streams_out: self.stats.streams_out,
            delivered: self.stats.delivered.clone(),
            refused_by: self.stats.refused_by.clone(),
            received: self.stats.received,
            applied: self.stats.applied,
            refused: self.stats.refused,
            aborted: self.stats.aborted,
        }
    }
}

// ---------------------------------------------------------------------------
// Tasks
// ---------------------------------------------------------------------------

/// Hands the helper's notices to the engine, tagged with its session.
async fn forward(session: u64, mut notices: mpsc::Receiver<Notice>, tx: mpsc::Sender<Event>) {
    loop {
        let event = match notices.recv().await {
            Some(Notice::Copied(clip)) => ClipEvent::Copied { session, clip },
            Some(Notice::Exited) | None => ClipEvent::Exited { session },
        };
        let exited = matches!(event, ClipEvent::Exited { .. });
        if tx.send(Event::Clip(event)).await.is_err() || exited {
            return;
        }
    }
}

/// Writes received clips to the pasteboard one at a time, the latest
/// first, off the engine task.
async fn apply(
    session: u64,
    pasteboard: Arc<dyn Pasteboard>,
    applier: Arc<Applier>,
    tx: mpsc::Sender<Event>,
) {
    loop {
        applier.notify.notified().await;
        let Some(clip) = applier.take() else {
            continue;
        };
        let ok = match pasteboard.apply(&clip).await {
            Ok(ok) => ok,
            Err(error) => {
                log::warn!("desk: a received clip was not written: {error}");
                false
            }
        };
        if tx
            .send(Event::Clip(ClipEvent::Applied { session, ok }))
            .await
            .is_err()
        {
            return;
        }
    }
}

/// What one clip stream may hand the engine: one header, then chunks of
/// no more bytes than it names, within [`clipboard::MAX_PAYLOAD`]. The
/// engine's inbox is shared with input, so a peer cannot queue more than
/// one clip's bytes in it before the receiver's own checks refuse the
/// transfer.
#[derive(Default)]
struct Budget {
    total: Option<u64>,
    seen: u64,
}

impl Budget {
    fn admit(&mut self, frame: &F) -> Result<(), WireError> {
        match frame {
            F::ClipHeader(_) if self.total.is_some() => Err(WireError::Malformed),
            F::ClipHeader(header) => {
                self.total = Some(header.total_len.min(clipboard::MAX_PAYLOAD as u64));
                Ok(())
            }
            F::ClipChunk(chunk) => {
                let total = self.total.ok_or(WireError::Malformed)?;
                self.seen = self.seen.saturating_add(chunk.data.len() as u64);
                if self.seen > total {
                    Err(WireError::Malformed)
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }
}

/// Reads one clip stream after its `Hello` and hands its frames to the
/// engine. Its end never touches the link: a clip stream carries one
/// transfer.
async fn read(mut recv: RecvStream, mut reader: Reader, stream: u64, tx: mpsc::Sender<Event>) {
    let mut buf = vec![0u8; 64 * 1024];
    let mut budget = Budget::default();
    loop {
        loop {
            match reader.read() {
                Ok(Some(Incoming::Frame(frame))) => {
                    if let Err(error) = budget.admit(&frame) {
                        let _ = recv.stop(VarInt::from_u32(PROTOCOL_CODE));
                        let _ = tx
                            .send(Event::Clip(ClipEvent::Failed { stream, error }))
                            .await;
                        return;
                    }
                    if tx
                        .send(Event::Clip(ClipEvent::Frame { stream, frame }))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                // Unknown frames are ignored (§4.2).
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(error) => {
                    let _ = recv.stop(VarInt::from_u32(PROTOCOL_CODE));
                    let _ = tx
                        .send(Event::Clip(ClipEvent::Failed { stream, error }))
                        .await;
                    return;
                }
            }
        }
        match recv.read(&mut buf).await {
            Ok(Some(n)) => {
                if let Err(error) = reader.push(&buf[..n]) {
                    let _ = recv.stop(VarInt::from_u32(PROTOCOL_CODE));
                    let _ = tx
                        .send(Event::Clip(ClipEvent::Failed { stream, error }))
                        .await;
                    return;
                }
            }
            Ok(None) | Err(_) => {
                let _ = tx.send(Event::Clip(ClipEvent::Ended { stream })).await;
                return;
            }
        }
    }
}

/// Sends one transfer to `peer` and tells the engine how it ended.
#[allow(clippy::too_many_arguments)]
async fn send(
    node: Arc<Node>,
    peer: DeviceId,
    via: Via,
    hello: wire::Hello,
    clip: Arc<Clip>,
    id: u64,
    epoch: Epoch,
    delay: Duration,
    cancel: CancellationToken,
    tx: mpsc::Sender<Event>,
) {
    let outcome = transfer(&node, peer, via, hello, &clip, id, epoch, delay, &cancel).await;
    let _ = tx
        .send(Event::Clip(ClipEvent::Sent { peer, id, outcome }))
        .await;
}

/// One clip stream on the link's carrier `via`: `Hello{CLIP}`, the header,
/// the chunks, the end; then the receiver's answer. Cancelling resets the
/// stream, so the receiver drops what it holds.
#[allow(clippy::too_many_arguments)]
async fn transfer(
    node: &Arc<Node>,
    peer: DeviceId,
    via: Via,
    hello: wire::Hello,
    clip: &Clip,
    id: u64,
    epoch: Epoch,
    delay: Duration,
    cancel: &CancellationToken,
) -> Outcome {
    let opened = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Outcome::Aborted,
        opened = tokio::time::timeout(OPEN, service::open_via(node, peer, via)) => opened,
    };
    let Ok(Ok((mut send, mut recv))) = opened else {
        return Outcome::Failed;
    };
    // Below input and control on the same connection (§4.2).
    let _ = send.set_priority(CLIP_PRIORITY);
    let abort = |send: &mut SendStream| {
        let _ = send.reset(VarInt::from_u32(CLIP_ABORTED_CODE));
    };
    // The clip is encoded here, not on the engine task.
    let sender = match Sender::new(id, epoch, clip) {
        Ok(sender) => sender,
        Err(error) => {
            log::warn!("desk: a clip was not sent: {error}");
            abort(&mut send);
            return Outcome::Failed;
        }
    };
    let header = clipboard::header_to_wire(&sender.header());
    let frames = [F::Hello(wire::hello_to_wire(&hello)), F::ClipHeader(header)]
        .into_iter()
        .chain(sender.map(|chunk| F::ClipChunk(clipboard::chunk_to_wire(chunk))));
    for frame in frames {
        let chunk = matches!(frame, F::ClipChunk(_));
        let bytes = match wire::encode(&proto::Frame { f: Some(frame) }, StreamRole::Clip) {
            Ok(bytes) => bytes,
            Err(error) => {
                log::warn!("desk: a clip frame was not sent: {error}");
                abort(&mut send);
                return Outcome::Failed;
            }
        };
        if chunk && !delay.is_zero() {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    abort(&mut send);
                    return Outcome::Aborted;
                }
                _ = tokio::time::sleep(delay) => {}
            }
        }
        let written = tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            written = tokio::time::timeout(IDLE, send.write_all(&bytes)) => Some(written),
        };
        match written {
            None => {
                abort(&mut send);
                return Outcome::Aborted;
            }
            Some(Ok(Ok(()))) => {}
            Some(Ok(Err(quinn::WriteError::Stopped(_)))) => return Outcome::Refused,
            Some(_) => {
                abort(&mut send);
                return Outcome::Failed;
            }
        }
    }
    let _ = send.finish();
    let mut answer = [0u8; 64];
    let read = tokio::select! {
        biased;
        _ = cancel.cancelled() => None,
        read = tokio::time::timeout(DELIVERY, recv.read(&mut answer)) => Some(read),
    };
    match read {
        None => {
            abort(&mut send);
            let _ = recv.stop(VarInt::from_u32(CLIP_ABORTED_CODE));
            Outcome::Aborted
        }
        Some(Ok(Ok(None))) => Outcome::Delivered,
        Some(Ok(Err(quinn::ReadError::Reset(_)))) => Outcome::Refused,
        Some(_) => Outcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Per pair and direction one transfer is in flight and one copy waits;
    /// a newer copy replaces the waiting one, and the latest starts next
    /// (desk-and-displays §4.7).
    #[test]
    fn one_in_flight_and_the_newest_pending() {
        let mut lane: Lane<u64> = Lane::default();
        let first = Arc::new(Clip::text("first"));
        assert_eq!(lane.offer(first.clone()), Some(first));
        lane.in_flight = Some(1);
        assert_eq!(lane.offer(Arc::new(Clip::text("second"))), None);
        assert_eq!(lane.offer(Arc::new(Clip::text("third"))), None);
        assert_eq!(lane.finished().as_deref(), Some(&Clip::text("third")));
        assert!(lane.in_flight.is_none());
        assert_eq!(lane.finished(), None);
        // Clearing ends both.
        lane.in_flight = Some(2);
        lane.offer(Arc::new(Clip::text("fourth")));
        assert_eq!(lane.clear(), Some(2));
        assert!(lane.pending.is_none() && lane.in_flight.is_none());
    }

    /// A clip stream hands the engine one header and no more chunk bytes
    /// than it names.
    #[test]
    fn reader_budget_bounds_a_stream() {
        let header = |total_len| {
            F::ClipHeader(proto::ClipHeader {
                total_len,
                ..Default::default()
            })
        };
        let chunk = |len| {
            F::ClipChunk(proto::ClipChunk {
                data: vec![0; len],
                ..Default::default()
            })
        };
        let mut budget = Budget::default();
        assert!(
            budget.admit(&chunk(1)).is_err(),
            "a chunk before the header"
        );
        let mut budget = Budget::default();
        budget.admit(&header(10)).unwrap();
        assert!(budget.admit(&header(10)).is_err(), "a second header");
        let mut budget = Budget::default();
        budget.admit(&header(10)).unwrap();
        budget.admit(&chunk(6)).unwrap();
        budget.admit(&chunk(4)).unwrap();
        assert!(budget.admit(&chunk(1)).is_err(), "past the header's length");
        // A header naming more than a clip can hold is held to the bound.
        let mut budget = Budget::default();
        budget.admit(&header(u64::MAX)).unwrap();
        assert_eq!(budget.total, Some(clipboard::MAX_PAYLOAD as u64));
    }
}
