//! The `desk.v1` service over PeerLink (ADR 0428; desk-and-displays §4)
//! and over desk lanes (ADR 0452).
//!
//! This module moves bytes: it reads each stream's `Hello`, applies the
//! desk gate before any frame is processed, opens this Mac's own links, and
//! runs the bounded outboxes and the stream readers. Everything they read
//! goes to the desk [`engine`](super::engine), one task that owns the desk,
//! with the carrier each stream came on ([`Carrier`]).
//!
//! Identity is always the authenticated connection's `peer`; no payload
//! names a sender.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use muster_core::DeviceId;
use muster_desk::admission::Reason;
use muster_desk::event::{DeskBody, DeskEvent, Epoch};
use muster_desk::wire::{self, Incoming, Reader, StreamRole, WireError};
use muster_desk::{Outgoing, Panel, ReleaseTrigger, Stamp, Tile};
use muster_net::node::Node;
use muster_platform::session_signals::Signal;
use muster_proto::desk::v1 as proto;
use muster_proto::desk::v1::frame::F;
use muster_proto::v1;
use quinn::{RecvStream, SendStream, VarInt};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::adapter::{Adapter, Reach, Spec};
use super::binding::{Carrier, Via};
use super::capture::CaptureView;
use super::clip::{ClipEvent, ClipView, Launcher};
use super::engine::Engine;
use super::fake::{FakeDisplay, Injected};
use super::policy::{self, Advert};
use super::session::Feed;
use crate::{Daemon, Error};

/// The muster-net service version of `desk.v1`.
pub(crate) const VERSION: u32 = wire::VERSION;

/// A stream closed in the ordinary way.
pub const CLOSE_CODE: u32 = 0;
/// A stream whose `Hello.role` this version does not know: reset without
/// counting a protocol error (§4.2).
pub const UNKNOWN_ROLE_CODE: u32 = 0x6465_0001;
/// A stream closed for protocol errors.
pub const PROTOCOL_CODE: u32 = 0x6465_0002;
/// An input or clip stream that bound to no control slot (§4.2).
pub const UNBOUND_CODE: u32 = 0x6465_0003;

/// quinn send priorities of the three stream roles (§4.2): control
/// overtakes input, and input overtakes a clip transfer, so a large clip
/// never holds up a key or a `ReleaseAll` on the same connection.
pub(crate) const CONTROL_PRIORITY: i32 = 2;
pub(crate) const INPUT_PRIORITY: i32 = 1;
pub(crate) const CLIP_PRIORITY: i32 = 0;

/// How long a stream may take to send its `Hello`.
const FIRST_FRAME: Duration = Duration::from_secs(5);
/// How long the opener waits for the `Hello` reply (§4.1). A peer that
/// does not answer in time is tried again with the reconnect backoff: the
/// peer's gate may first fetch this Mac's advert, which can take longer. An
/// old peer drops the stream instead, which is what marks it incompatible.
pub(crate) const HELLO_REPLY: Duration = Duration::from_secs(2);
/// How long an old peer is left alone.
pub(crate) const INCOMPATIBLE_FOR: Duration = Duration::from_secs(60);
/// How long an input stream waits for its control slot (§4.2).
pub(crate) const PARK: Duration = Duration::from_millis(500);
/// How long an advertised service set is trusted on one connection.
const ADVERT_TTL: Duration = Duration::from_secs(60);
/// How long an advert without a compatible `desk.v1` is trusted. The peer
/// advertises `desk.v1` only while its desk service runs, so one that
/// starts or restarts its service on the same connection is asked again
/// within this, by the next reconnect attempt either way, and not a minute
/// later.
const UNADVERTISED_TTL: Duration = Duration::from_secs(2);
const ADVERT_TIMEOUT: Duration = Duration::from_secs(3);
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
/// The control outbox (§4.7): 64 queued frames besides the latest-wins
/// slots, and a writer blocked for over 1 s closes the link.
pub(crate) const CONTROL_FRAMES: usize = 64;
pub(crate) const BLOCKED: Duration = Duration::from_secs(1);
/// The source's input outbox (§4.7, R32).
pub(crate) const INPUT_EVENTS: usize = 256;
/// The engine's inbox. Readers wait when it is full.
const INBOX: usize = 1024;

/// One stream after its `Hello`, with what its reader already buffered.
pub(crate) struct Stream {
    pub send: SendStream,
    pub recv: RecvStream,
    pub reader: Reader,
}

impl Stream {
    pub(crate) fn reset(mut self, code: u32) {
        let _ = self.send.reset(VarInt::from_u32(code));
        let _ = self.recv.stop(VarInt::from_u32(code));
    }
}

/// Why an outbound link did not come up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The peer could not be reached, or refused the service.
    Unreachable,
    /// The peer does not advertise `desk.v1`.
    NotAdvertised,
    /// The peer's desk gate refused this Mac, with the reason its `Refuse`
    /// gave ([`Reason::None`] when there was none): `NOT_MEMBER`, or
    /// `INTERFACE_DOWN` when the pair is bound to a lane and this link came
    /// over PeerLink (ADR 0452).
    Refused(Reason),
    /// The service was accepted and then dropped before the `Hello` reply:
    /// a peer without the desk service (§4.1).
    Incompatible,
    /// Nothing answered the `Hello` within [`HELLO_REPLY`]: a slow path, or
    /// a peer still checking this Mac at its gate. Retried with the backoff.
    NoReply,
}

/// What the stream tasks tell the engine.
pub(crate) enum Event {
    /// A gated stream from `peer` sent its `Hello` (this Mac is the target).
    Inbound {
        peer: DeviceId,
        hello: wire::Hello,
        stream: Stream,
        carrier: Carrier,
    },
    /// This Mac's link to `peer` got its `Hello` reply.
    LinkUp {
        peer: DeviceId,
        hello: wire::Hello,
        stream: Stream,
        carrier: Carrier,
    },
    LinkFailed {
        peer: DeviceId,
        failure: Failure,
    },
    /// The input stream of this Mac's link `link` is open.
    InputOpened {
        link: u64,
        send: SendStream,
        recv: RecvStream,
    },
    InputFailed {
        link: u64,
    },
    Incoming {
        link: u64,
        incoming: Incoming,
    },
    StreamError {
        link: u64,
        role: StreamRole,
        error: WireError,
    },
    StreamEnded {
        link: u64,
        role: StreamRole,
    },
    /// The clipboard's helper, clip streams and transfers (ADR 0431).
    Clip(ClipEvent),
    Command(Command),
}

/// The running service: the engine task and what the stream tasks share.
pub(crate) struct DeskService {
    tx: mpsc::Sender<Event>,
    adverts: Arc<Adverts>,
    advertises: bool,
    injected: Arc<Mutex<Vec<Injected>>>,
    /// What the will-sleep hook and Locked Use reach of the adapter.
    reach: Reach,
    cancel: CancellationToken,
    task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
    /// Where every `desk.v1` stream to this Mac goes instead of its engine,
    /// once a test asked for them ([`DeskHandle::divert`]).
    diverted: Mutex<Option<mpsc::UnboundedSender<Diverted>>>,
}

/// A `desk.v1` stream a test takes in place of this Mac's engine: its peer
/// and its two halves, nothing read yet.
pub type Diverted = (DeviceId, SendStream, RecvStream);

impl DeskService {
    /// Starts the service with the adapter `spec` names. The macOS adapter
    /// reads the daemon's session signals; a test adapter gets a feed of its
    /// own, which the test drives ([`DeskHandle::session`]). With
    /// `launcher`, this Mac shares its clipboard and declares CLIP (ADR
    /// 0431).
    pub(crate) async fn start(
        daemon: &Arc<Daemon>,
        spec: Spec,
        launcher: Option<Arc<dyn Launcher>>,
    ) -> Arc<DeskService> {
        let (tx, rx) = mpsc::channel(INBOX);
        let adverts = Arc::new(Adverts::default());
        let kind = match &spec {
            Spec::Fake(fake) if fake.advertises() => "test adapter",
            Spec::Fake(_) => "adapter down",
            #[cfg(target_os = "macos")]
            Spec::Mac => "macOS input adapter",
            #[cfg(target_os = "macos")]
            Spec::FakeThread(_) => "test adapter on an engine thread",
        };
        #[cfg(target_os = "macos")]
        let feed = if matches!(spec, Spec::Mac) {
            daemon.desk.feed()
        } else {
            Arc::new(Feed::default())
        };
        #[cfg(not(target_os = "macos"))]
        let feed = Arc::new(Feed::default());
        let (mut adapter, reach) = Adapter::new(daemon.device_id(), &daemon.config.dir, spec, feed);
        adapter.start().await;
        let advertises = adapter.advertises();
        let injected = adapter.log();
        let cancel = CancellationToken::new();
        let engine = Engine::new(
            daemon,
            adapter,
            reach.feed().clone(),
            tx.clone(),
            adverts.clone(),
            launcher,
        );
        let task = tokio::spawn(engine.run(rx, cancel.clone()));
        // Sharing stays off while Flowbar's Universal Control is connected
        // (ADR 0429); the guard ends with the service.
        tokio::spawn(super::flowbar::guard(
            Arc::downgrade(daemon),
            cancel.clone(),
        ));
        log::info!("desk service started ({kind})");
        Arc::new(DeskService {
            tx,
            adverts,
            advertises,
            injected,
            reach,
            cancel,
            task: tokio::sync::Mutex::new(Some(task)),
            diverted: Mutex::new(None),
        })
    }

    pub(crate) fn reach(&self) -> &Reach {
        &self.reach
    }

    pub(crate) fn advertises(&self) -> bool {
        self.advertises
    }

    pub(crate) fn stop(&self) {
        self.cancel.cancel();
    }

    pub(crate) async fn stopped(&self) {
        if let Some(task) = self.task.lock().await.take() {
            let _ = task.await;
        }
    }

    /// A `desk.v1` stream from `peer` on `carrier`, after muster-net
    /// admitted the service. Reads its `Hello`, applies the desk gate
    /// (§4.1), and hands the stream to the engine, which checks the carrier
    /// against the pair's binding (ADR 0452).
    pub(crate) async fn accept(
        &self,
        daemon: &Arc<Daemon>,
        peer: DeviceId,
        version: u32,
        carrier: Carrier,
        send: SendStream,
        mut recv: RecvStream,
    ) {
        let diverted = self
            .diverted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(diverted) = diverted {
            let _ = diverted.send((peer, send, recv));
            return;
        }
        let mut reader = Reader::new();
        if version != VERSION {
            log::info!("desk: {} asked for version {version}", peer.short());
            Stream { send, recv, reader }.reset(PROTOCOL_CODE);
            return;
        }
        let hello =
            match tokio::time::timeout(FIRST_FRAME, first_hello(&mut recv, &mut reader)).await {
                Ok(Ok(hello)) => hello,
                Ok(Err(WireError::UnknownRole(role))) => {
                    // Forward compatibility: a role from a later version is
                    // reset with its own code and costs the peer nothing.
                    log::info!("desk: {} opened a stream with role {role}", peer.short());
                    Stream { send, recv, reader }.reset(UNKNOWN_ROLE_CODE);
                    return;
                }
                Ok(Err(error)) => {
                    log::info!("desk: {} sent no usable Hello: {error}", peer.short());
                    Stream { send, recv, reader }.reset(PROTOCOL_CODE);
                    return;
                }
                Err(_) => {
                    Stream { send, recv, reader }.reset(PROTOCOL_CODE);
                    return;
                }
            };
        if let Err(why) = gate(daemon, &self.adverts, peer).await {
            log::info!("desk: refused {} ({why})", peer.short());
            let mut stream = Stream { send, recv, reader };
            if hello.role == StreamRole::Control {
                refuse(&mut stream.send, Reason::NotMember).await;
                let _ = stream.send.finish();
            } else {
                stream.reset(UNBOUND_CODE);
            }
            return;
        }
        let stream = Stream { send, recv, reader };
        let _ = self
            .tx
            .send(Event::Inbound {
                peer,
                hello,
                stream,
                carrier,
            })
            .await;
    }

    /// Asks the engine; `None` once it stopped.
    pub(crate) async fn ask<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> Option<T> {
        let (reply, answer) = oneshot::channel();
        self.tx.send(Event::Command(command(reply))).await.ok()?;
        answer.await.ok()
    }
}

/// The desk gate (§4.1): an active roster member of kind `Desktop`, not
/// this Mac, that advertises `desk.v1` on the same operating system.
async fn gate(daemon: &Arc<Daemon>, adverts: &Adverts, peer: DeviceId) -> Result<(), &'static str> {
    {
        let roster = daemon.roster().read().unwrap();
        policy::roster_candidate(roster.state(), &daemon.device_id(), &peer)?;
    }
    match adverts.get(daemon, peer).await {
        Some(advert) if advert.compatible() => Ok(()),
        Some(_) => Err("does not advertise desk.v1"),
        None => Err("its services are unknown"),
    }
}

/// The desk gate's answer to a control `Hello` it refuses: `Refuse` with
/// `reason`, before the stream is finished.
pub(crate) async fn refuse(send: &mut SendStream, reason: Reason) {
    let refuse = F::Refuse(proto::Refuse {
        request: 0,
        reason: wire::reason_to_wire(reason),
        occupancy: 0,
    });
    if let Ok(bytes) = wire::encode(&proto::Frame { f: Some(refuse) }, StreamRole::Control) {
        let _ = send.write_all(&bytes).await;
    }
}

/// Reads until the stream's first frame, which must be a `Hello`.
async fn first_hello(recv: &mut RecvStream, reader: &mut Reader) -> Result<wire::Hello, WireError> {
    let mut buf = vec![0u8; 4096];
    loop {
        match reader.read()? {
            Some(Incoming::Hello(hello)) => return Ok(hello),
            Some(_) => return Err(WireError::NoHello),
            None => {}
        }
        match recv.read(&mut buf).await {
            Ok(Some(n)) => reader.push(&buf[..n])?,
            Ok(None) | Err(_) => return Err(WireError::Closed),
        }
    }
}

/// Per-peer `DeviceInfo` adverts, trusted for one connection and at most
/// [`ADVERT_TTL`] ([`UNADVERTISED_TTL`] without a compatible `desk.v1`).
/// Compatibility only: the roster is the security check.
#[derive(Default)]
pub(crate) struct Adverts {
    cache: Mutex<HashMap<DeviceId, Cached>>,
}

struct Cached {
    connection: usize,
    at: Instant,
    advert: Advert,
}

impl Cached {
    /// Whether this advert still answers for `connection` at `now`: a
    /// compatible one for [`ADVERT_TTL`], any other for
    /// [`UNADVERTISED_TTL`].
    fn fresh(&self, connection: usize, now: Instant) -> bool {
        let ttl = if self.advert.compatible() {
            ADVERT_TTL
        } else {
            UNADVERTISED_TTL
        };
        self.connection == connection && now.saturating_duration_since(self.at) < ttl
    }
}

impl Adverts {
    pub(crate) async fn get(&self, daemon: &Arc<Daemon>, peer: DeviceId) -> Option<Advert> {
        let node = daemon.node();
        let connection = node.connection_to(&peer).map(|c| c.stable_id());
        if let Some(connection) = connection {
            let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(cached) = cache.get(&peer) {
                if cached.fresh(connection, Instant::now()) {
                    return Some(cached.advert.clone());
                }
            }
        }
        let info = fetch_info(&node, peer).await?;
        let advert = Advert::from_info(&info);
        let connection = node.connection_to(&peer).map_or(0, |c| c.stable_id());
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                peer,
                Cached {
                    connection,
                    at: Instant::now(),
                    advert: advert.clone(),
                },
            );
        Some(advert)
    }
}

async fn fetch_info(node: &Arc<Node>, peer: DeviceId) -> Option<muster_proto::v1::DeviceInfo> {
    use muster_proto::v1::{request::Req, response::Resp};
    let (send, recv) = tokio::time::timeout(
        ADVERT_TIMEOUT,
        node.open(peer, crate::SERVICE, crate::SERVICE_VERSION),
    )
    .await
    .ok()?
    .ok()?;
    let client = muster_rpc::Client::new(tokio::io::join(recv, send));
    match tokio::time::timeout(
        ADVERT_TIMEOUT,
        client.call(Req::DeviceInfo(muster_proto::v1::DeviceInfoRequest {})),
    )
    .await
    {
        Ok(Ok(Resp::DeviceInfo(info))) => Some(info),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Outboxes
// ---------------------------------------------------------------------------

/// Why a frame was not queued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pushed {
    Queued,
    /// The bounded queue is full: the caller closes the link (§4.7).
    Full,
    Closed,
}

#[derive(Default)]
struct ControlState {
    /// Frames in the order they were pushed, each with its latest-wins
    /// slot, if it has one.
    queue: VecDeque<(Option<u8>, Vec<u8>)>,
    /// Queued frames that have no slot; at most [`CONTROL_FRAMES`].
    queued: usize,
    writing_since: Option<Instant>,
    closed: Option<u32>,
}

/// One control stream's outbox (§4.7). Frames leave in the order they were
/// pushed. `Status`, `Inventory`, `DeskDoc` and `Heartbeat` are latest-wins:
/// a new one replaces the pending one of its kind and goes behind everything
/// pushed before it, so a heartbeat never overtakes the `Enter` or `Leave`
/// that changed its generation.
#[derive(Default)]
pub(crate) struct Outbox {
    state: Mutex<ControlState>,
    notify: Notify,
    /// Cancelled by [`Outbox::abort`]: the writer stops, even in the middle
    /// of a write, and resets the stream.
    aborted: CancellationToken,
}

impl Outbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, ControlState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn push(&self, frame: F) -> Pushed {
        let slot = match &frame {
            F::Status(_) => Some(0),
            F::Inventory(_) => Some(1),
            F::Doc(_) => Some(2),
            F::Heartbeat(_) => Some(3),
            _ => None,
        };
        let bytes = match wire::encode(&proto::Frame { f: Some(frame) }, StreamRole::Control) {
            Ok(bytes) => bytes,
            Err(error) => {
                log::warn!("desk: a frame was not sent: {error}");
                return Pushed::Queued;
            }
        };
        let mut state = self.lock();
        if state.closed.is_some() {
            return Pushed::Closed;
        }
        match slot {
            Some(slot) => state.queue.retain(|(s, _)| *s != Some(slot)),
            None if state.queued >= CONTROL_FRAMES => return Pushed::Full,
            None => state.queued += 1,
        }
        state.queue.push_back((slot, bytes));
        drop(state);
        self.notify.notify_one();
        Pushed::Queued
    }

    /// The writer has been stuck on one batch for over [`BLOCKED`].
    pub(crate) fn blocked(&self, now: Instant) -> bool {
        self.lock()
            .writing_since
            .is_some_and(|since| now.saturating_duration_since(since) > BLOCKED)
    }

    /// The writer sends what is queued, then finishes (`CLOSE_CODE`) or
    /// resets the stream.
    pub(crate) fn close(&self, code: u32) {
        self.lock().closed.get_or_insert(code);
        self.notify.notify_one();
    }

    /// The writer drops what is queued and resets the stream with `code` at
    /// once, even while a write is blocked on a peer that does not read.
    pub(crate) fn abort(&self, code: u32) {
        self.lock().closed.get_or_insert(code);
        self.aborted.cancel();
        self.notify.notify_one();
    }

    fn code(&self) -> u32 {
        self.lock().closed.unwrap_or(CLOSE_CODE)
    }

    fn drain(&self) -> (Vec<Vec<u8>>, Option<u32>) {
        let mut state = self.lock();
        let frames: Vec<Vec<u8>> = state.queue.drain(..).map(|(_, bytes)| bytes).collect();
        state.queued = 0;
        if !frames.is_empty() {
            state.writing_since = Some(Instant::now());
        }
        (frames, state.closed)
    }

    fn written(&self) {
        self.lock().writing_since = None;
    }
}

pub(crate) async fn write_control(
    outbox: Arc<Outbox>,
    mut send: SendStream,
    link: u64,
    tx: mpsc::Sender<Event>,
) {
    loop {
        if outbox.aborted.is_cancelled() {
            let _ = send.reset(VarInt::from_u32(outbox.code()));
            return;
        }
        let (frames, closed) = outbox.drain();
        let idle = frames.is_empty();
        for frame in frames {
            let written = tokio::select! {
                biased;
                _ = outbox.aborted.cancelled() => None,
                written = send.write_all(&frame) => Some(written),
            };
            match written {
                None => {
                    let _ = send.reset(VarInt::from_u32(outbox.code()));
                    return;
                }
                Some(Err(_)) => {
                    let _ = tx
                        .send(Event::StreamEnded {
                            link,
                            role: StreamRole::Control,
                        })
                        .await;
                    return;
                }
                Some(Ok(())) => {}
            }
        }
        outbox.written();
        if let Some(code) = closed {
            if code == CLOSE_CODE {
                let _ = send.finish();
            } else {
                let _ = send.reset(VarInt::from_u32(code));
            }
            return;
        }
        if idle {
            tokio::select! {
                _ = outbox.notify.notified() => {}
                _ = outbox.aborted.cancelled() => {}
            }
        }
    }
}

#[derive(Default)]
struct InputState {
    events: VecDeque<DeskEvent>,
    writing_since: Option<Instant>,
    closed: Option<u32>,
}

/// The source's input outbox for one link (§4.7): 256 events; when full,
/// motion coalesces into the motion before it, and anything else does not
/// fit.
#[derive(Default)]
pub(crate) struct InputOutbox {
    state: Mutex<InputState>,
    notify: Notify,
}

impl InputOutbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, InputState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `Err` when a discrete event does not fit: the source releases and
    /// goes Home (`OVERLOADED`).
    pub(crate) fn push(&self, event: DeskEvent) -> Result<(), ()> {
        let mut state = self.lock();
        if state.closed.is_some() {
            return Err(());
        }
        if state.events.len() >= INPUT_EVENTS {
            let DeskBody::Motion { at, delta } = event.body else {
                return Err(());
            };
            let Some(last) = state.events.back_mut() else {
                return Err(());
            };
            let DeskBody::Motion { delta: before, .. } = last.body else {
                return Err(());
            };
            if last.epoch != event.epoch || last.generation != event.generation {
                return Err(());
            }
            last.body = DeskBody::Motion {
                at,
                delta: before.plus(delta),
            };
            last.sequence = event.sequence;
            last.t_source = event.t_source;
            return Ok(());
        }
        state.events.push_back(event);
        drop(state);
        self.notify.notify_one();
        Ok(())
    }

    pub(crate) fn blocked(&self, now: Instant) -> bool {
        self.lock()
            .writing_since
            .is_some_and(|since| now.saturating_duration_since(since) > BLOCKED)
    }

    pub(crate) fn close(&self, code: u32) {
        self.lock().closed.get_or_insert(code);
        self.notify.notify_one();
    }

    /// Up to one batch: events that share an epoch and a generation.
    fn next_batch(&self) -> (Vec<DeskEvent>, Option<u32>) {
        let mut state = self.lock();
        let mut batch = Vec::new();
        while let Some(event) = state.events.front() {
            if batch.len() == wire::MAX_INPUT_EVENTS {
                break;
            }
            if batch.first().is_some_and(|first: &DeskEvent| {
                first.epoch != event.epoch || first.generation != event.generation
            }) {
                break;
            }
            batch.extend(state.events.pop_front());
        }
        if !batch.is_empty() {
            state.writing_since = Some(Instant::now());
        }
        (batch, state.closed)
    }

    fn written(&self) {
        self.lock().writing_since = None;
    }
}

pub(crate) async fn write_input(
    outbox: Arc<InputOutbox>,
    mut send: SendStream,
    link: u64,
    tx: mpsc::Sender<Event>,
) {
    loop {
        let (events, closed) = outbox.next_batch();
        let idle = events.is_empty();
        if let Some(first) = events.first() {
            match wire::batch_to_wire(first.epoch, first.generation, &events)
                .map_err(|error| format!("{error:?}"))
                .and_then(|batch| {
                    wire::encode(
                        &proto::Frame {
                            f: Some(F::Input(batch)),
                        },
                        StreamRole::Input,
                    )
                    .map_err(|error| error.to_string())
                }) {
                Ok(bytes) => {
                    if send.write_all(&bytes).await.is_err() {
                        let _ = tx
                            .send(Event::StreamEnded {
                                link,
                                role: StreamRole::Input,
                            })
                            .await;
                        return;
                    }
                }
                Err(error) => log::warn!("desk: an input batch was not sent: {error}"),
            }
            outbox.written();
        }
        if idle {
            if let Some(code) = closed {
                if code == CLOSE_CODE {
                    let _ = send.finish();
                } else {
                    let _ = send.reset(VarInt::from_u32(code));
                }
                return;
            }
            outbox.notify.notified().await;
        }
    }
}

// ---------------------------------------------------------------------------
// Readers and openers
// ---------------------------------------------------------------------------

/// Reads one stream after its `Hello` and hands every frame to the engine.
pub(crate) async fn read_loop(
    mut recv: RecvStream,
    mut reader: Reader,
    link: u64,
    role: StreamRole,
    tx: mpsc::Sender<Event>,
) {
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        loop {
            match reader.read() {
                Ok(Some(incoming)) => {
                    if tx.send(Event::Incoming { link, incoming }).await.is_err() {
                        return;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let closed = reader.closed();
                    if tx
                        .send(Event::StreamError { link, role, error })
                        .await
                        .is_err()
                        || closed
                    {
                        let _ = recv.stop(VarInt::from_u32(PROTOCOL_CODE));
                        let _ = tx.send(Event::StreamEnded { link, role }).await;
                        return;
                    }
                }
            }
        }
        let pushed = match recv.read(&mut buf).await {
            Ok(Some(n)) => reader.push(&buf[..n]),
            Ok(None) | Err(_) => {
                let _ = tx.send(Event::StreamEnded { link, role }).await;
                return;
            }
        };
        if let Err(error) = pushed {
            let _ = tx.send(Event::StreamError { link, role, error }).await;
            let _ = recv.stop(VarInt::from_u32(PROTOCOL_CODE));
            let _ = tx.send(Event::StreamEnded { link, role }).await;
            return;
        }
    }
}

/// Waits for the end of a stream the peer never writes on (the receive half
/// of this Mac's input stream).
pub(crate) async fn watch_end(
    mut recv: RecvStream,
    link: u64,
    role: StreamRole,
    tx: mpsc::Sender<Event>,
) {
    let mut buf = [0u8; 64];
    while let Ok(Some(_)) = recv.read(&mut buf).await {}
    let _ = tx.send(Event::StreamEnded { link, role }).await;
}

enum Reply {
    Hello(wire::Hello),
    /// The desk gate's `Refuse`, with its reason.
    Refused(Reason),
    /// The peer finished or reset the stream it had accepted.
    Dropped,
    /// The connection went away.
    Lost,
    Invalid,
}

/// Opens this Mac's link to `peer`: its control stream, over the pair's
/// desk lane when `lane` and over PeerLink otherwise (ADR 0452), then the
/// `Hello` reply within [`HELLO_REPLY`] (§4.1, §4.2).
pub(crate) async fn connect(
    daemon: Weak<Daemon>,
    adverts: Arc<Adverts>,
    peer: DeviceId,
    hello: wire::Hello,
    lane: bool,
    tx: mpsc::Sender<Event>,
) {
    let failed = |failure| Event::LinkFailed { peer, failure };
    let Some(strong) = daemon.upgrade() else {
        return;
    };
    let node = strong.node();
    let advert = adverts.get(&strong, peer).await;
    drop(strong);
    if !advert.is_some_and(|a| a.compatible()) {
        let _ = tx.send(failed(Failure::NotAdvertised)).await;
        return;
    }
    let opened = if lane {
        tokio::time::timeout(
            OPEN_TIMEOUT,
            node.open_lane(peer, muster_proto::DESK, VERSION),
        )
        .await
        .map(|opened| opened.map(|(send, recv, lane)| (send, recv, Carrier::Lane(lane))))
    } else {
        tokio::time::timeout(OPEN_TIMEOUT, node.open(peer, muster_proto::DESK, VERSION))
            .await
            .map(|opened| opened.map(|(send, recv)| (send, recv, Carrier::PeerLink)))
    };
    let (mut send, mut recv, carrier) = match opened {
        Ok(Ok(streams)) => streams,
        _ => {
            let _ = tx.send(failed(Failure::Unreachable)).await;
            return;
        }
    };
    // muster-net has read `ACK_OK`: from here on, a stream the peer stops,
    // finishes or resets is one it took and dropped, as a daemon without the
    // desk service does (§4.1).
    let frame = proto::Frame {
        f: Some(F::Hello(wire::hello_to_wire(&hello))),
    };
    let written = match wire::encode(&frame, StreamRole::Control) {
        Ok(bytes) => send.write_all(&bytes).await,
        Err(_) => {
            let _ = tx.send(failed(Failure::Unreachable)).await;
            return;
        }
    };
    match written {
        Ok(()) => {}
        Err(quinn::WriteError::Stopped(_)) => {
            let _ = tx.send(failed(Failure::Incompatible)).await;
            return;
        }
        Err(_) => {
            let _ = tx.send(failed(Failure::Unreachable)).await;
            return;
        }
    }
    let mut reader = Reader::new();
    let reply = tokio::time::timeout(HELLO_REPLY, async {
        let mut received = Vec::new();
        let mut buf = vec![0u8; 4096];
        loop {
            match reader.read() {
                Ok(Some(Incoming::Hello(hello))) => return Reply::Hello(hello),
                Ok(Some(_)) => return Reply::Invalid,
                Ok(None) => {}
                Err(WireError::NoHello) => match first_refusal(&received) {
                    Some(reason) => return Reply::Refused(reason),
                    None => return Reply::Invalid,
                },
                Err(_) => return Reply::Invalid,
            }
            match recv.read(&mut buf).await {
                Ok(Some(n)) => {
                    received.extend_from_slice(&buf[..n]);
                    if reader.push(&buf[..n]).is_err() {
                        return Reply::Invalid;
                    }
                }
                Ok(None) | Err(quinn::ReadError::Reset(_)) => return Reply::Dropped,
                Err(_) => return Reply::Lost,
            }
        }
    })
    .await;
    let event = match answered(reply.ok()) {
        Ok(reply) => Event::LinkUp {
            peer,
            hello: reply,
            stream: Stream { send, recv, reader },
            carrier,
        },
        Err(failure) => failed(failure),
    };
    let _ = tx.send(event).await;
}

/// What the answer to this Mac's control `Hello` says; `None` when nothing
/// came within [`HELLO_REPLY`]. Only a stream the peer took and dropped
/// marks it incompatible (§4.1); silence is retried.
fn answered(reply: Option<Reply>) -> Result<wire::Hello, Failure> {
    match reply {
        Some(Reply::Hello(reply)) if reply.role == StreamRole::Control => Ok(reply),
        Some(Reply::Refused(reason)) => Err(Failure::Refused(reason)),
        Some(Reply::Hello(_) | Reply::Invalid) => Err(Failure::Refused(Reason::None)),
        Some(Reply::Dropped) => Err(Failure::Incompatible),
        Some(Reply::Lost) => Err(Failure::Unreachable),
        None => Err(Failure::NoReply),
    }
}

/// The reason of the `Refuse` that is the first frame in `bytes`, the desk
/// gate's answer; [`Reason::None`] for a code this version does not know.
/// `None` when the first frame is not a `Refuse`.
fn first_refusal(bytes: &[u8]) -> Option<Reason> {
    let mut framer = wire::Framer::new(wire::MAX_CONTROL_FRAME);
    let frames = framer.feed(bytes).ok()?;
    match wire::decode(frames.first()?) {
        Ok(Some(F::Refuse(refuse))) => {
            Some(wire::reason_from_wire(refuse.reason).unwrap_or(Reason::None))
        }
        _ => None,
    }
}

/// Opens a `desk.v1` stream to `peer` on the connection `via` names: a
/// link's input and clip streams use the link's own carrier, never another
/// (ADR 0452). A lane that is no longer up fails.
pub(crate) async fn open_via(
    node: &Arc<Node>,
    peer: DeviceId,
    via: Via,
) -> Result<(SendStream, RecvStream), Error> {
    match via {
        Via::PeerLink => Ok(node.open(peer, muster_proto::DESK, VERSION).await?),
        Via::Lane(id) => {
            let (connection, _) = node
                .lane(&peer)
                .filter(|(_, lane)| lane.stable_id == id)
                .ok_or_else(|| {
                    Error::Unavailable(muster_agent::display!(daemon_errors::DESK_LANE_DOWN))
                })?;
            Ok(node
                .open_on(&connection, muster_proto::DESK, VERSION)
                .await?)
        }
    }
}

/// Opens the input stream of link `link` on `via`, after its `Hello` reply
/// (§4.2).
pub(crate) async fn open_input(
    node: Arc<Node>,
    peer: DeviceId,
    link: u64,
    via: Via,
    hello: wire::Hello,
    tx: mpsc::Sender<Event>,
) {
    let opened = tokio::time::timeout(OPEN_TIMEOUT, open_via(&node, peer, via)).await;
    let event = match opened {
        Ok(Ok((mut send, recv))) => {
            let _ = send.set_priority(INPUT_PRIORITY);
            let frame = proto::Frame {
                f: Some(F::Hello(wire::hello_to_wire(&hello))),
            };
            match wire::encode(&frame, StreamRole::Input) {
                Ok(bytes) if send.write_all(&bytes).await.is_ok() => {
                    Event::InputOpened { link, send, recv }
                }
                _ => Event::InputFailed { link },
            }
        }
        _ => Event::InputFailed { link },
    };
    let _ = tx.send(event).await;
}

// ---------------------------------------------------------------------------
// Test handle
// ---------------------------------------------------------------------------

/// Where this Mac's own keyboard and pointer go (§5.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceView {
    #[default]
    Home,
    Entering(DeviceId),
    Sending {
        target: DeviceId,
        generation: u64,
    },
    /// Admitted pointer-only: the target is locked, or this Mac is (R92,
    /// R93).
    Pointing {
        target: DeviceId,
        generation: u64,
    },
}

/// This Mac's own capture as the desk engine drives it (S9 part 3), for
/// tests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptureSnapshot {
    /// The run epoch the adapter acknowledged arming for.
    pub armed: Option<Epoch>,
    /// The view last given to the adapter while sharing was active.
    pub view: Option<CaptureView>,
    /// Every recall sent, oldest first (the last 32).
    pub recalls: Vec<(DeviceId, ReleaseTrigger)>,
    /// Captured events dropped: for a target this Mac was recalled from,
    /// or other than motion while pointing (R92).
    pub dropped: u64,
    /// The Macs a crossing lost its link to, walls until they link again
    /// and send their `Status` (§4.6 step 5); a refused or unanswered Mac
    /// is held for a while instead, and is not listed.
    pub resume_walls: BTreeSet<DeviceId>,
}

/// One peer as the desk engine sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct PeerView {
    pub id: DeviceId,
    /// The peer's link to this Mac (this Mac is its target) is up.
    pub inbound: bool,
    /// ... and its input stream is bound.
    pub inbound_input: bool,
    /// This Mac's link to the peer is up.
    pub outbound: bool,
    /// ... and its input stream is open.
    pub outbound_input: bool,
    /// The peer took the desk service and dropped it (§4.1).
    pub incompatible: bool,
    /// Protocol errors counted on the peer's links.
    pub protocol_errors: u32,
    /// The reasons of the peer's last `Status` to this Mac.
    pub status: Option<Vec<muster_desk::admission::Reason>>,
    /// The `rev` of the peer's inventory this Mac holds.
    pub inventory_rev: Option<u64>,
    /// How many times this Mac applied the peer's `Inventory` and `DeskDoc`
    /// frames (§4.7: at most once every 100 ms).
    pub turns: u32,
    /// The peer declared CLIP on this Mac's link to it (ADR 0431).
    pub clip: bool,
    /// The `link_nonce` of the peer's link to this Mac, which its input
    /// and clip streams name.
    pub inbound_nonce: Option<u64>,
    /// The carrier of the peer's link to this Mac and of this Mac's link to
    /// it: "peerlink", or the desk lane's interface (ADR 0452).
    pub inbound_carrier: Option<String>,
    pub outbound_carrier: Option<String>,
    /// This Mac learned the pair's Thunderbolt binding in this run.
    pub learned: bool,
}

/// The desk engine's state, for tests.
#[derive(Clone, Debug, PartialEq)]
pub struct DeskSnapshot {
    pub lock_followers: Vec<DeviceId>,
    pub lock_history: Vec<muster_desk::policy::LockEvent>,
    pub layout: Stamp,
    pub panels: Vec<Panel>,
    pub run_active: bool,
    pub epoch: Epoch,
    /// The admitted visitor and its generation.
    pub visitor: Option<(DeviceId, u64)>,
    pub seat_generation: u64,
    /// How the last admission here ended.
    pub last_end: Option<muster_desk::admission::EndCause>,
    pub source: SourceView,
    /// The last `Revoke` this Mac received as a source.
    pub last_revoke: Option<muster_desk::admission::Reason>,
    pub peers: Vec<PeerView>,
    /// Inbound input and clip streams waiting for their control slot.
    pub parked: usize,
    /// Clipboard sharing (ADR 0431).
    pub clip: ClipView,
    pub capture: CaptureSnapshot,
}

impl Default for DeskSnapshot {
    fn default() -> DeskSnapshot {
        DeskSnapshot {
            lock_followers: Vec::new(),
            lock_history: Vec::new(),
            layout: Stamp::ZERO,
            panels: Vec::new(),
            run_active: false,
            epoch: Epoch::default(),
            visitor: None,
            seat_generation: 0,
            last_end: None,
            source: SourceView::Home,
            last_revoke: None,
            peers: Vec::new(),
            parked: 0,
            clip: ClipView::default(),
            capture: CaptureSnapshot::default(),
        }
    }
}

impl DeskSnapshot {
    pub fn peer(&self, id: &DeviceId) -> Option<&PeerView> {
        self.peers.iter().find(|p| p.id == *id)
    }
}

/// What the engine's state looks like to `DeskStatus`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct EngineStatus {
    pub mode: v1::DeskMode,
    pub reasons: Vec<i32>,
    pub peers: Vec<v1::DeskPeerStatus>,
    pub doc: Option<v1::DeskDocSummary>,
    pub permissions: Option<v1::DeskPermissions>,
    pub diagnostics: Option<v1::DeskDiagnostics>,
    /// This Mac's lane interfaces (ADR 0452).
    pub interfaces: Vec<v1::DeskInterface>,
    /// The Mac this Mac's input is on, the Mac whose input is here, and
    /// why this Mac's input last came home (ADR 0436).
    pub sending_to: String,
    pub visitor: String,
    pub end: Option<v1::DeskEnd>,
}

/// What the local owner's requests and the tests ask of the engine.
pub(crate) enum Command {
    Snapshot(oneshot::Sender<DeskSnapshot>),
    /// The engine's half of `DeskStatus`, with the diagnostics if asked.
    Status {
        diagnostics: bool,
        reply: oneshot::Sender<EngineStatus>,
    },
    Enter {
        target: DeviceId,
        reply: oneshot::Sender<Result<u64, String>>,
    },
    Send {
        epoch: Option<Epoch>,
        bodies: Vec<DeskBody>,
        reply: oneshot::Sender<bool>,
    },
    Leave(oneshot::Sender<()>),
    LocalInput(oneshot::Sender<()>),
    Chord(oneshot::Sender<bool>),
    /// `DeskRequest.resume`.
    Resume(oneshot::Sender<Result<(), Error>>),
    /// `DeskRequest.release` (Take Back); whether a visitor was sent home.
    Release(oneshot::Sender<bool>),
    /// `DeskRequest.apply_layout`.
    ApplyLayout {
        tiles: Vec<Tile>,
        base: Option<Stamp>,
        force: bool,
        reply: oneshot::Sender<Result<(), Error>>,
    },
    /// `DeskRequest.place` (ADR 0451): `device` on `side` of `of`.
    Place {
        device: DeviceId,
        side: muster_desk::arrange::Side,
        of: DeviceId,
        reply: oneshot::Sender<Result<(), Error>>,
    },
    /// `DeskRequest.reset_diagnostics`.
    ResetDiagnostics(oneshot::Sender<()>),
    /// `DeskRequest.add_member` stored an entry for `peer`: send it an
    /// `Invite` once this Mac's link to it is up.
    Invite {
        peer: DeviceId,
        reply: oneshot::Sender<()>,
    },
    /// The fake adapter's displays changed; on an engine thread they are
    /// reported at its next display read.
    SetDisplays(Vec<FakeDisplay>, oneshot::Sender<()>),
    AdmitDelay(Duration, oneshot::Sender<()>),
    /// Holds back each chunk this Mac sends on a clip stream.
    ClipChunkDelay(Duration, oneshot::Sender<()>),
    /// Reads this Mac's PeerLink path to a peer as relayed, or no longer.
    Relayed(DeviceId, bool, oneshot::Sender<()>),
    /// Makes the visitor's last input older, as if it had been idle.
    IdleVisitor(Duration, oneshot::Sender<()>),
    /// What this Mac's source engine emitted, in its order, as the engine
    /// thread forwards it (S9 part 3).
    Capture(Vec<Outgoing>, oneshot::Sender<()>),
    /// Secure Input turned on or off on this Mac (R133).
    SecureInput(bool, oneshot::Sender<()>),
    /// A Muster Remote host session holds this Mac, or no longer does
    /// (§5.5 check 6).
    RemoteHost(bool, oneshot::Sender<()>),
    /// What of a peer's frames is lost on the way here while its links
    /// stay open.
    Lose(DeviceId, Lost, oneshot::Sender<()>),
}

/// What of a peer's frames a test loses on the way to this Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lost {
    Nothing,
    /// Its `Status` frames.
    Status,
    /// Every frame, so it goes silent.
    Everything,
}

/// Drives a running desk service from tests: the source side stands in for
/// the input adapter's captured events, and the session signals, the
/// will-sleep hook and Locked Use's inhibit are driven by hand.
#[derive(Clone)]
pub struct DeskHandle {
    service: Arc<DeskService>,
}

impl DeskHandle {
    pub(crate) fn new(service: Arc<DeskService>) -> DeskHandle {
        DeskHandle { service }
    }

    pub async fn snapshot(&self) -> DeskSnapshot {
        self.service
            .ask(Command::Snapshot)
            .await
            .unwrap_or_default()
    }

    /// Asks `target` to admit this Mac's input; the generation, or why not.
    pub async fn enter(&self, target: DeviceId) -> Result<u64, String> {
        self.service
            .ask(|reply| Command::Enter { target, reply })
            .await
            .unwrap_or_else(|| Err("stopped".into()))
    }

    /// Queues events on the admitted stream; false when there is none.
    pub async fn send(&self, bodies: Vec<DeskBody>) -> bool {
        self.service
            .ask(|reply| Command::Send {
                epoch: None,
                bodies,
                reply,
            })
            .await
            .unwrap_or(false)
    }

    /// Like [`DeskHandle::send`], under another epoch.
    pub async fn send_in_epoch(&self, epoch: Epoch, bodies: Vec<DeskBody>) -> bool {
        self.service
            .ask(|reply| Command::Send {
                epoch: Some(epoch),
                bodies,
                reply,
            })
            .await
            .unwrap_or(false)
    }

    pub async fn leave(&self) {
        self.service.ask(Command::Leave).await;
    }

    /// This Mac's own keyboard or mouse was used.
    pub async fn local_input(&self) {
        self.service.ask(Command::LocalInput).await;
    }

    /// The release chord on this Mac: the desk stops.
    pub async fn chord(&self) -> bool {
        self.service.ask(Command::Chord).await.unwrap_or(false)
    }

    /// Resume in a new epoch.
    pub async fn resume(&self) -> bool {
        matches!(self.service.ask(Command::Resume).await, Some(Ok(())))
    }

    /// The fake adapter's displays change, as a hotplug would.
    pub async fn set_displays(&self, displays: Vec<FakeDisplay>) {
        self.service
            .ask(|reply| Command::SetDisplays(displays, reply))
            .await;
    }

    /// Every `desk.v1` stream to this Mac from now on comes to the test,
    /// unread, instead of to its engine, so the test plays this Mac's side
    /// of a link another Mac opens. This Mac still advertises `desk.v1`.
    pub fn divert(&self) -> mpsc::UnboundedReceiver<Diverted> {
        let (tx, rx) = mpsc::unbounded_channel();
        *self
            .service
            .diverted
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(tx);
        rx
    }

    /// Holds back each `Admit` this Mac sends.
    pub async fn delay_admits(&self, delay: Duration) {
        self.service
            .ask(|reply| Command::AdmitDelay(delay, reply))
            .await;
    }

    /// Reads this Mac's PeerLink path to `peer` as relayed (`on`), as the
    /// path a relay carries would read, or as it really is again.
    pub async fn relayed(&self, peer: DeviceId, on: bool) {
        self.service
            .ask(|reply| Command::Relayed(peer, on, reply))
            .await;
    }

    /// Holds back each chunk of the clips this Mac sends, so a test can act
    /// while a transfer is in flight.
    pub async fn delay_clip_chunks(&self, delay: Duration) {
        self.service
            .ask(|reply| Command::ClipChunkDelay(delay, reply))
            .await;
    }

    /// The visitor's last input here is `by` older, as if the person had
    /// left its pointer parked on this Mac that long (ADR 0429).
    pub async fn idle_visitor(&self, by: Duration) {
        self.service
            .ask(|reply| Command::IdleVisitor(by, reply))
            .await;
    }

    /// What this Mac's source engine emits, as the engine thread forwards
    /// it: a crossing, events for the target it is on, a release, a local
    /// takeover or an escape.
    pub async fn capture(&self, output: Outgoing) {
        self.capture_all(vec![output]).await;
    }

    /// Several outputs in one turn of the desk engine, in order.
    pub async fn capture_all(&self, outputs: Vec<Outgoing>) {
        self.service
            .ask(|reply| Command::Capture(outputs, reply))
            .await;
    }

    /// Secure Input turns on or off on this Mac (R133), as the engine thread
    /// reports it.
    pub async fn secure_input(&self, on: bool) {
        self.service
            .ask(|reply| Command::SecureInput(on, reply))
            .await;
    }

    /// A Muster Remote host session holds this Mac (`desktop_occupancy`),
    /// or no longer does.
    pub async fn remote_host(&self, on: bool) {
        self.service
            .ask(|reply| Command::RemoteHost(on, reply))
            .await;
    }

    /// Every frame from `peer` is lost on the way to this Mac while its
    /// links stay open, as on a path that stalls, until [`DeskHandle::hear`].
    pub async fn deafen(&self, peer: DeviceId) {
        self.lose(peer, Lost::Everything).await;
    }

    /// Only the `Status` frames from `peer` are lost on the way to this
    /// Mac, until [`DeskHandle::hear`].
    pub async fn lose_status(&self, peer: DeviceId) {
        self.lose(peer, Lost::Status).await;
    }

    /// Frames from `peer` arrive again. What was lost is not sent again, so
    /// its links close and it links again, sending its `Status` first.
    pub async fn hear(&self, peer: DeviceId) {
        self.lose(peer, Lost::Nothing).await;
    }

    async fn lose(&self, peer: DeviceId, lost: Lost) {
        self.service
            .ask(|reply| Command::Lose(peer, lost, reply))
            .await;
    }

    /// A session signal on this Mac (ADR 0427), as the daemon's signals
    /// thread reports it to the macOS adapter's service.
    pub fn session(&self, signal: Signal) {
        self.service.reach.feed().signal(signal);
    }

    /// The system is going to sleep: the signal, then the will-sleep hook
    /// on a thread of its own, as `session_signals` runs it. Returns when
    /// the acknowledgement would be sent, and how long the hook took.
    pub async fn will_sleep(&self) -> Duration {
        self.session(Signal::WillSleep);
        let service = self.service.clone();
        tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            service.reach.will_sleep();
            started.elapsed()
        })
        .await
        .unwrap_or(Duration::MAX)
    }

    /// Locked Use asks for inhibit (R94); whether it was acknowledged.
    pub async fn inhibit(&self) -> bool {
        let service = self.service.clone();
        tokio::task::spawn_blocking(move || service.reach.inhibit().acknowledges())
            .await
            .unwrap_or(false)
    }

    /// Locked Use clears inhibit (R94); whether it was cleared.
    pub async fn clear_inhibit(&self, relocked: bool, cover_released: bool) -> bool {
        let service = self.service.clone();
        tokio::task::spawn_blocking(move || service.reach.clear_inhibit(relocked, cover_released))
            .await
            .unwrap_or(false)
    }

    /// What the fake adapter injected.
    pub fn injected(&self) -> Vec<Injected> {
        self.service
            .injected
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A peer that did not advertise a compatible `desk.v1` is asked again
    /// after [`UNADVERTISED_TTL`], so a desk service it starts later is
    /// seen on the next attempt; a compatible advert holds for
    /// [`ADVERT_TTL`], and only on the connection it came over.
    #[test]
    fn unadvertised_desk_is_asked_again_soon() {
        let at = Instant::now();
        let cached = |desk| Cached {
            connection: 7,
            at,
            advert: Advert {
                desk,
                platform: std::env::consts::OS.into(),
            },
        };
        let after = |d: Duration| at + d;
        let without = cached(false);
        assert!(without.fresh(7, after(Duration::from_millis(1_900))));
        assert!(!without.fresh(7, after(UNADVERTISED_TTL)));
        let with = cached(true);
        assert!(with.fresh(7, after(Duration::from_secs(59))));
        assert!(!with.fresh(7, after(ADVERT_TTL)));
        assert!(!with.fresh(8, after(Duration::ZERO)));
        let elsewhere = Cached {
            advert: Advert {
                desk: true,
                platform: "windows-or-linux".into(),
            },
            ..cached(true)
        };
        assert!(!elsewhere.fresh(7, after(UNADVERTISED_TTL)));
    }

    /// A `Hello` reply that is late is retried with the backoff; only a
    /// stream taken and dropped marks the peer incompatible for a minute.
    #[test]
    fn late_hello_reply_is_retried_not_incompatible() {
        assert_eq!(answered(None).unwrap_err(), Failure::NoReply);
        assert_eq!(
            answered(Some(Reply::Dropped)).unwrap_err(),
            Failure::Incompatible
        );
        assert_eq!(
            answered(Some(Reply::Lost)).unwrap_err(),
            Failure::Unreachable
        );
        assert_eq!(
            answered(Some(Reply::Refused(Reason::NotMember))).unwrap_err(),
            Failure::Refused(Reason::NotMember)
        );
        // The refusal keeps its reason (ADR 0452).
        assert_eq!(
            answered(Some(Reply::Refused(Reason::InterfaceDown))).unwrap_err(),
            Failure::Refused(Reason::InterfaceDown)
        );
        let hello = wire::Hello {
            version: wire::VERSION,
            role: StreamRole::Input,
            link_nonce: 3,
            inventory_rev: 1,
            layout: Stamp::ZERO,
            run: Stamp::ZERO,
            features: wire::Features::NONE,
        };
        assert_eq!(
            answered(Some(Reply::Hello(hello))).unwrap_err(),
            Failure::Refused(Reason::None)
        );
        let control = wire::Hello {
            role: StreamRole::Control,
            ..hello
        };
        assert_eq!(answered(Some(Reply::Hello(control))).unwrap(), control);
    }

    /// The gate's `Refuse` keeps its reason for the dialer (ADR 0452):
    /// `INTERFACE_DOWN` reads as itself, a code this version does not know
    /// as no reason, and a first frame that is not a `Refuse` as none.
    #[test]
    fn first_refusal_reads_the_reason() {
        let encode =
            |f: F| wire::encode(&proto::Frame { f: Some(f) }, StreamRole::Control).unwrap();
        let refuse = |reason: i32| {
            F::Refuse(proto::Refuse {
                request: 0,
                reason,
                occupancy: 0,
            })
        };
        for reason in [Reason::InterfaceDown, Reason::NotMember] {
            let bytes = encode(refuse(wire::reason_to_wire(reason)));
            assert_eq!(first_refusal(&bytes), Some(reason));
        }
        assert_eq!(first_refusal(&encode(refuse(9_999))), Some(Reason::None));
        let heartbeat = F::Heartbeat(proto::Heartbeat {
            seq: 1,
            echo: 0,
            rtt_us: 0,
            generation: 0,
            echo_held_us: None,
        });
        assert_eq!(first_refusal(&encode(heartbeat)), None);
    }
}
