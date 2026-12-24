// Portions of this file are ported from Flowbar's
// Tests/FlowbarTests/UniversalControlTests.swift
// (twoMacsUseActualEncryptedTransportForBidirectionalInputAndPause,
// threeMacsRouteInterleavedMonitorsAndRearrangeOnHotplug,
// lockWakeReconnectAndDisplayChangesResumeOnlyThePreviouslyActiveDesk,
// relaunchRestoresSharingButRemembersManualPauseAndDisconnect and
// threePeersShareLargeClipboardWithoutEchoOrInputQueueOverflow) under the
// MIT License; the copyright notice and license text are in
// docs/third-party/flowbar-MIT.txt. `invite_never_grants` replaces
// wrongPairingCodeNeverRegistersAPeerOrArmsInput rather than porting it:
// Muster has no pairing code.

//! The `desk.v1` service over a real PeerLink (ADR 0017): the desk gate,
//! stream binding, liveness and per-target admission, the replicated
//! layout and run register, invites, Take Back, resume after a lost link
//! and the diagnostics, with the fake input adapter on every Mac; and
//! clipboard sharing (ADR 0017) over a board in memory; and desk lanes
//! (ADR 0017) over a fake interface table whose one interface holds
//! 127.0.0.1. Mac-A, Mac-B and Mac-C are synthetic; a test that needs a
//! phone or a controlled-only member joins Mac-B as one.
//!
//! Some tests speak the wire format themselves over a raw `desk.v1`
//! stream, so that they control exactly which frame arrives when.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use muster_core::DeviceId;
use muster_core::roster::DeviceKind;
use muster_desk::admission::{EndCause, Reason};
use muster_desk::clipboard::{self, Clip};
use muster_desk::event::{
    Delta, DeskBody, DeskEvent, DeskPoint, Epoch, KeyCode, KeyboardType, LayoutClass, Locks,
    Modifiers, SourceTime,
};
use muster_desk::source::{Escape, EscapeKind};
use muster_desk::wire::{self, Framer, StreamRole};
use muster_desk::{Outgoing, ReleaseTrigger, Stamp};
use muster_net::lane::{
    InterfaceChange, InterfaceSource, LaneBinding, LaneKind, LaneWants, LocalInterface, PeerWant,
};
use muster_proto::desk::v1 as proto;
use muster_proto::desk::v1::frame::F;
use muster_proto::v1::{self, desk_request::Op, request::Req};
#[cfg(target_os = "macos")]
use musterd::desk_testing::FakeHardware;
use musterd::desk_testing::{
    CLIP_ABORTED_CODE, CLIP_REFUSED_CODE, Crossing, DeskHandle, DeskSnapshot, Diagnostics,
    Direction, Diverted, FLOWBAR_BUNDLE_ID, FLOWBAR_STOPPED_REASON, FakeAdapter, FakeDisplay,
    FakePasteboard, Injected, ProcessLister, RunningProcess, SourceView, UNBOUND_CODE,
    UNKNOWN_ROLE_CODE,
};
use musterd::{Daemon, DaemonConfig};
use tokio::sync::mpsc;

const PATIENCE: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------
// Fixture
// ---------------------------------------------------------------------------

struct Mac {
    daemon: Arc<Daemon>,
    dir: tempfile::TempDir,
    relay: String,
    name: String,
}

impl std::ops::Deref for Mac {
    type Target = Arc<Daemon>;
    fn deref(&self) -> &Arc<Daemon> {
        &self.daemon
    }
}

impl Mac {
    fn id(&self) -> DeviceId {
        self.daemon.device_id()
    }
}

async fn relay() -> String {
    let server = muster_relay::RelayServer::bind(
        "127.0.0.1:0".parse().unwrap(),
        muster_relay::RelayOptions::default(),
    )
    .await
    .unwrap();
    let addr = server.udp_addr().unwrap();
    tokio::spawn(async move {
        let _ = server.serve().await;
    });
    addr.to_string()
}

async fn start(relay: &str, name: &str) -> Mac {
    start_in(tempfile::tempdir().unwrap(), relay, name).await
}

async fn start_in(dir: tempfile::TempDir, relay: &str, name: &str) -> Mac {
    let mut config = DaemonConfig::new(dir.path());
    config.bind = "127.0.0.1:0".parse().unwrap();
    config.relay = Some(relay.into());
    config.name = name.into();
    config.kind = DeviceKind::Desktop;
    config.allow_loopback = true;
    config.agent = None;
    config.terminal = None;
    let daemon = Daemon::start_with(config, Arc::new(musterd::DefaultPlatform), None)
        .await
        .unwrap();
    Mac {
        daemon,
        dir,
        relay: relay.into(),
        name: name.into(),
    }
}

/// Quits this Mac's daemon and starts it again on the same state, as a
/// relaunch or a reboot would.
async fn restart(mac: Mac) -> Mac {
    mac.daemon.shutdown().await;
    let Mac {
        daemon,
        dir,
        relay,
        name,
    } = mac;
    drop(daemon);
    start_in(dir, &relay, &name).await
}

/// The first Mac creates the network; the others join it as the given
/// roster kinds ("desktop", "phone", "server").
async fn network(members: &[(&str, &str)]) -> Vec<Mac> {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .is_test(true)
        .try_init();
    let relay = relay().await;
    let mut macs = Vec::new();
    for (name, _) in members {
        macs.push(start(&relay, name).await);
    }
    macs[0]
        .create_network("desk", "192.168.15.0/24")
        .await
        .unwrap();
    for (mac, (name, kind)) in macs.iter().zip(members).skip(1) {
        let invite = macs[0].make_invite(60).unwrap().encode();
        let joiner = mac.daemon.clone();
        let (name, kind) = (name.to_string(), kind.to_string());
        let join =
            tokio::spawn(async move { joiner.join(&invite, &name, &kind, &|_, _| {}).await });
        let admin = macs[0].daemon.clone();
        wait("join pending", move || {
            !admin.pending_joins().joins.is_empty()
        })
        .await;
        macs[0].decide(&mac.id().to_hex(), true, &[], "").unwrap();
        tokio::time::timeout(PATIENCE, join)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
    // A join completes before every roster lists the new Mac as active, and
    // AddMember refuses a Mac this Mac's roster does not hold yet.
    wait("every roster lists every Mac", || {
        macs.iter().all(|x| {
            let roster = x.roster().read().unwrap();
            macs.iter()
                .filter(|y| y.id() != x.id())
                .all(|y| roster.state().active(&y.id()).is_some())
        })
    })
    .await;
    macs
}

/// This Mac's owner turns "Share with other Macs" on or off, an
/// explicit choice (ADR 0017; sharing is on before any). Relayed paths are
/// allowed, so the tests do not depend on hole punching.
fn share(mac: &Mac, on: bool) {
    let mut policy = mac.policy().write().unwrap();
    policy.desk.choose(on);
    policy.desk.allow_relay = true;
    mac.store().set_policy(&policy).unwrap();
}

/// This Mac's owner adds `peer` to its desk (its half of the pair),
/// sharing with it or not (ADR 0017).
async fn add(mac: &Mac, peer: DeviceId, share: bool) {
    let client = muster_rpc::Client::new(muster_local::connect(&mac.socket_path()).await.unwrap());
    client
        .call(Req::Desk(v1::DeskRequest {
            op: Some(v1::desk_request::Op::AddMember(v1::DeskGrant {
                device_id: peer.to_hex(),
                share,
            })),
        }))
        .await
        .unwrap();
}

/// One of this Mac's owner's desk requests, over the local socket.
async fn owner(mac: &Mac, op: Op) -> Result<v1::DeskStatus, String> {
    let client = muster_rpc::Client::new(muster_local::connect(&mac.socket_path()).await.unwrap());
    match client
        .call(Req::Desk(v1::DeskRequest { op: Some(op) }))
        .await
    {
        Ok(v1::response::Resp::Desk(status)) => Ok(status),
        Ok(other) => Err(format!("{other:?}")),
        Err(error) => Err(error.to_string()),
    }
}

/// This Mac's `DeskStatus`, diagnostics included.
async fn status(mac: &Mac) -> v1::DeskStatus {
    owner(mac, Op::Watch(false)).await.unwrap()
}

fn grant(peer: DeviceId, share: bool) -> v1::DeskGrant {
    v1::DeskGrant {
        device_id: peer.to_hex(),
        share,
    }
}

/// Every Mac shares and holds an entry with input for every other.
async fn mesh(macs: &[&Mac]) {
    for mac in macs {
        share(mac, true);
    }
    for x in macs {
        for y in macs {
            if x.id() != y.id() {
                add(x, y.id(), true).await;
            }
        }
    }
}

/// A display at `x` in its Mac's own coordinates.
fn display(uuid: &str, x: f64, width: f64, height: f64) -> FakeDisplay {
    FakeDisplay {
        uuid: uuid.into(),
        name: String::new(),
        bounds: muster_desk::Rect::new(x, 0.0, width, height),
        built_in: false,
    }
}

async fn desk(mac: &Mac, name: &str) -> DeskHandle {
    mac.start_desk(FakeAdapter::ready(vec![FakeDisplay::new(
        &format!("{name}-display"),
        1000.0,
        700.0,
    )]))
    .await
}

async fn wait(what: &str, check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(started.elapsed() < PATIENCE, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn until(
    what: &str,
    desk: &DeskHandle,
    check: impl Fn(&DeskSnapshot) -> bool,
) -> DeskSnapshot {
    let started = Instant::now();
    loop {
        let snapshot = desk.snapshot().await;
        if check(&snapshot) {
            return snapshot;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "timed out waiting for {what}: {snapshot:#?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Both Macs have their links to each other up, input streams included,
/// and hold the same layout with both Macs' displays.
async fn paired(a: &DeskHandle, a_id: DeviceId, b: &DeskHandle, b_id: DeviceId) -> DeskSnapshot {
    let linked = |peer: DeviceId| {
        move |s: &DeskSnapshot| {
            s.peer(&peer)
                .is_some_and(|p| p.outbound && p.outbound_input && p.inbound && p.inbound_input)
        }
    };
    until("Mac-A linked to Mac-B", a, linked(b_id)).await;
    until("Mac-B linked to Mac-A", b, linked(a_id)).await;
    let started = Instant::now();
    loop {
        let (sa, sb) = (a.snapshot().await, b.snapshot().await);
        if sa.layout == sb.layout && sa.panels.len() == 2 && sb.panels == sa.panels {
            return sa;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "layouts never converged: {sa:#?} {sb:#?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A point `(dx, dy)` into `device`'s display on the desk.
fn into(snapshot: &DeskSnapshot, device: DeviceId, dx: f64, dy: f64) -> DeskPoint {
    let panel = snapshot
        .panels
        .iter()
        .find(|p| p.device == device)
        .expect("the device is on the desk");
    DeskPoint {
        x: panel.frame.x + dx,
        y: panel.frame.y + dy,
    }
}

fn center(snapshot: &DeskSnapshot, device: DeviceId) -> DeskPoint {
    into(snapshot, device, 500.0, 350.0)
}

fn motion(at: DeskPoint, dx: f64) -> DeskBody {
    DeskBody::Motion {
        at,
        delta: Delta { dx, dy: 0.0 },
    }
}

fn key(usage: u16, down: bool) -> DeskBody {
    DeskBody::Key {
        code: KeyCode::new(muster_desk::keymap::PAGE_KEYBOARD, usage),
        down,
        repeat: false,
        mods: Modifiers::EMPTY,
        locks: Locks::default(),
        kbd: KeyboardType {
            raw: 40,
            class: LayoutClass::Ansi,
        },
    }
}

fn keys(injected: &[Injected]) -> Vec<(u16, bool)> {
    injected
        .iter()
        .filter_map(|i| match i {
            Injected::Key { vk, down } => Some((*vk, *down)),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Raw desk.v1 streams
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum Next {
    Frame(F),
    Finished,
    Reset(u64),
    Lost,
    Timeout,
}

struct Raw {
    send: quinn::SendStream,
    recv: quinn::RecvStream,
    framer: Framer,
}

impl Raw {
    async fn open(from: &Mac, to: DeviceId) -> Raw {
        let (send, recv) = tokio::time::timeout(
            PATIENCE,
            from.node().open(to, muster_proto::DESK, wire::VERSION),
        )
        .await
        .unwrap()
        .unwrap();
        Raw {
            send,
            recv,
            framer: Framer::new(wire::MAX_CONTROL_FRAME),
        }
    }

    async fn write(&mut self, frame: F, role: StreamRole) {
        let bytes = wire::encode(&proto::Frame { f: Some(frame) }, role).unwrap();
        self.send.write_all(&bytes).await.unwrap();
    }

    async fn hello(&mut self, role: i32, nonce: u64) {
        self.hello_with(role, nonce, wire::Features::NONE).await;
    }

    /// A `Hello` that declares `features`.
    async fn hello_with(&mut self, role: i32, nonce: u64, features: wire::Features) {
        let hello = F::Hello(proto::Hello {
            version: wire::VERSION,
            role,
            link_nonce: nonce,
            inventory_rev: 1,
            layout: Some(wire::layout_stamp_to_wire(&Stamp::ZERO)),
            run: Some(wire::run_stamp_to_wire(&Stamp::ZERO)),
            features: features.bits(),
        });
        // Any role, known or not, goes out framed as a control frame.
        self.write(hello, StreamRole::Control).await;
    }

    async fn next(&mut self, within: Duration) -> Next {
        let deadline = Instant::now() + within;
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            while let Some(payload) = self.framer.next_frame().unwrap() {
                if let Some(frame) = wire::decode(&payload).unwrap() {
                    return Next::Frame(frame);
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(left, self.recv.read(&mut buf)).await {
                Err(_) => return Next::Timeout,
                Ok(Ok(Some(n))) => self.framer.push(&buf[..n]).unwrap(),
                Ok(Ok(None)) => return Next::Finished,
                Ok(Err(quinn::ReadError::Reset(code))) => return Next::Reset(code.into_inner()),
                Ok(Err(_)) => return Next::Lost,
            }
        }
    }

    /// Skips frames until `pick` takes one.
    async fn expect<T>(&mut self, what: &str, pick: impl Fn(&F) -> Option<T>) -> T {
        loop {
            match self.next(Duration::from_secs(10)).await {
                Next::Frame(frame) => {
                    if let Some(found) = pick(&frame) {
                        return found;
                    }
                }
                other => panic!("{what}: the stream gave {other:?}"),
            }
        }
    }

    /// Opens a control link to `to` and reads its `Hello` reply.
    async fn link(from: &Mac, to: DeviceId, nonce: u64) -> Raw {
        let mut raw = Raw::open(from, to).await;
        raw.hello(proto::Role::Control as i32, nonce).await;
        raw.expect("the Hello reply", |f| match f {
            F::Hello(hello) if hello.link_nonce == nonce => Some(()),
            _ => None,
        })
        .await;
        raw
    }

    async fn heartbeat(&mut self, seq: u64, generation: u64) {
        let heartbeat = F::Heartbeat(proto::Heartbeat {
            seq,
            echo: 0,
            rtt_us: 0,
            generation,
            echo_held_us: None,
        });
        self.write(heartbeat, StreamRole::Control).await;
    }

    /// A heartbeat under no admission that echoes `echo`, which waited
    /// here `held_us` (ADR 0017); `None` as a peer older than archived ADR 0449
    /// sends it.
    async fn echo(&mut self, seq: u64, echo: u64, held_us: Option<u32>) {
        let heartbeat = F::Heartbeat(proto::Heartbeat {
            seq,
            echo,
            rtt_us: 0,
            generation: 0,
            echo_held_us: held_us,
        });
        self.write(heartbeat, StreamRole::Control).await;
    }

    /// The `seq` of the first heartbeat that arrives from now on, and when
    /// it was read; the frames already here are read and dropped first.
    async fn fresh_heartbeat(&mut self) -> (u64, Instant) {
        while let Next::Frame(_) = self.next(Duration::from_millis(20)).await {}
        let seq = self
            .expect("a heartbeat", |f| match f {
                F::Heartbeat(heartbeat) => Some(heartbeat.seq),
                _ => None,
            })
            .await;
        (seq, Instant::now())
    }

    /// Sends an `Enter` at `at` under the target's current stamps; the
    /// `Admit` generation, or the `Refuse` reason.
    async fn enter(
        &mut self,
        request: u64,
        at: DeskPoint,
        target: &DeskSnapshot,
    ) -> Result<u64, i32> {
        let enter = muster_desk::admission::Enter {
            request,
            epoch: target.epoch,
            layout: target.layout,
            at,
            pointer_only: false,
        };
        self.write(F::Enter(wire::enter_to_wire(&enter)), StreamRole::Control)
            .await;
        self.expect("the answer to Enter", |f| match f {
            F::Admit(admit) if admit.request == request => Some(Ok(admit.generation)),
            F::Refuse(refuse) if refuse.request == request => Some(Err(refuse.reason)),
            _ => None,
        })
        .await
    }
}

/// A gated peer that is no desk candidate gets `Refuse{NOT_MEMBER}` as its
/// only frame, then the end of the stream.
async fn assert_refused_at_hello(from: &Mac, to: DeviceId) {
    let mut raw = Raw::open(from, to).await;
    raw.hello(proto::Role::Control as i32, 7).await;
    match raw.next(Duration::from_secs(10)).await {
        Next::Frame(F::Refuse(refuse)) => {
            assert_eq!(refuse.reason, proto::Reason::NotMember as i32);
        }
        other => panic!("expected Refuse{{NOT_MEMBER}}, got {other:?}"),
    }
    let end = raw.next(Duration::from_secs(10)).await;
    assert!(
        matches!(end, Next::Finished | Next::Reset(_) | Next::Lost),
        "{end:?}"
    );
}

// ---------------------------------------------------------------------------
// The desk gate
// ---------------------------------------------------------------------------

/// Mac-C is an active desktop member, but it does not advertise `desk.v1`:
/// Mac-A refuses its control stream before reading any other frame.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_member_stream_refused() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-C", "desktop")]).await;
    let (a, c) = (&macs[0], &macs[1]);
    share(a, true);
    let a_desk = desk(a, "A").await;
    assert_refused_at_hello(c, a.id()).await;
    let snapshot = a_desk.snapshot().await;
    assert!(
        snapshot.peer(&c.id()).is_none_or(|p| !p.inbound),
        "{snapshot:#?}"
    );
    a.shutdown().await;
    c.shutdown().await;
}

/// A phone is never a desk member, whatever it sends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn phone_hello_refused() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "phone")]).await;
    let (a, phone) = (&macs[0], &macs[1]);
    share(a, true);
    let _a_desk = desk(a, "A").await;
    assert_refused_at_hello(phone, a.id()).await;
    a.shutdown().await;
    phone.shutdown().await;
}

/// A controlled-only member (ADR 0003) is never a desk member either, even
/// when it advertises `desk.v1` itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn controlled_only_hello_refused() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "server")]).await;
    let (a, server) = (&macs[0], &macs[1]);
    share(a, true);
    let _a_desk = desk(a, "A").await;
    let _server_desk = desk(server, "B").await;
    assert_refused_at_hello(server, a.id()).await;
    a.shutdown().await;
    server.shutdown().await;
}

/// Identity comes from the connection, never from a payload: a document
/// that claims Mac-A's own authorship and stops the desk, sent over Mac-B's
/// connection, changes nothing, because Mac-A holds no entry for Mac-B; and
/// Mac-B's `Enter` is answered for Mac-B.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn payload_identity_ignored() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    let a_desk = desk(a, "A").await;
    let _b_desk = desk(b, "B").await;
    let before = until("Mac-A's layout", &a_desk, |s| !s.panels.is_empty()).await;

    let mut raw = Raw::link(b, a.id(), 11).await;
    let forged_stamp = Stamp {
        lamport: 1000,
        author: a.id(),
    };
    let forged = muster_desk::DeskDoc {
        layout: forged_stamp,
        tiles: vec![muster_desk::Tile {
            device: a.id(),
            uuid: "A-display".into(),
            frame: muster_desk::Rect::new(5000.0, 5000.0, 1000.0, 700.0),
        }],
        run: muster_desk::Run {
            stamp: forged_stamp,
            active: false,
            epoch: Epoch([7; 16]),
            reason: muster_desk::run::RunReason::Chord,
        },
        applied: Vec::new(),
    };
    raw.write(F::Doc(wire::doc_to_wire(&forged)), StreamRole::Control)
        .await;
    let answer = raw.enter(1, center(&before, a.id()), &before).await;
    assert_eq!(answer, Err(proto::Reason::NotMember as i32));

    let after = a_desk.snapshot().await;
    assert!(after.run_active, "{after:#?}");
    assert_eq!(after.epoch, before.epoch);
    assert_eq!(after.layout, before.layout);
    assert_eq!(after.visitor, None);
    // The link is Mac-B's, as the connection says.
    assert!(after.peer(&b.id()).is_some_and(|p| p.inbound));
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// Streams
// ---------------------------------------------------------------------------

/// Mac-A shares and holds an entry for Mac-B with input; Mac-B runs its desk
/// (so it advertises) without an entry for Mac-A. Waits for Mac-A's layout
/// to place both Macs.
async fn raw_fixture() -> (Vec<Mac>, DeskHandle, DeskHandle, DeskSnapshot) {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    add(a, b.id(), true).await;
    let a_desk = desk(a, "A").await;
    let b_desk = desk(b, "B").await;
    let snapshot = until("Mac-A's layout to place both Macs", &a_desk, |s| {
        s.panels.len() == 2 && s.run_active
    })
    .await;
    (macs, a_desk, b_desk, snapshot)
}

/// Mac-A shares and holds an entry for Mac-B with input. Mac-B's desk runs,
/// so it advertises `desk.v1`, but every desk stream to it comes to the
/// test, which plays Mac-B's side of Mac-A's link: the `Hello` reply, one
/// display and a free `Status` that grants input. Returns that link once
/// Mac-A's layout places Mac-B, with the streams diverted after it (Mac-A's
/// input stream), which stay open while they wait in the receiver. Nothing
/// keeps the link alive after that: the test heartbeats.
async fn raw_target() -> (
    Vec<Mac>,
    DeskHandle,
    Raw,
    tokio::sync::mpsc::UnboundedReceiver<Diverted>,
) {
    raw_target_with(None).await
}

/// [`raw_target`], with Mac-A's desk sharing its clipboard over `board`
/// and the `Hello` reply declaring CLIP when a board is given. The `Status`
/// grants input and not the clipboard either way.
async fn raw_target_with(
    board: Option<&FakePasteboard>,
) -> (
    Vec<Mac>,
    DeskHandle,
    Raw,
    tokio::sync::mpsc::UnboundedReceiver<Diverted>,
) {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    let b_desk = desk(b, "B").await;
    let mut diverted = b_desk.divert();
    share(a, true);
    add(a, b.id(), true).await;
    let a_desk = match board {
        Some(board) => clip_desk(a, "A", board).await,
        None => desk(a, "A").await,
    };
    let (peer, send, recv) = tokio::time::timeout(PATIENCE, diverted.recv())
        .await
        .expect("Mac-A's link")
        .expect("the desk service runs");
    assert_eq!(peer, a.id());
    let mut raw = Raw {
        send,
        recv,
        framer: Framer::new(wire::MAX_CONTROL_FRAME),
    };
    let nonce = raw
        .expect("Mac-A's Hello", |f| match f {
            F::Hello(hello) => Some(hello.link_nonce),
            _ => None,
        })
        .await;
    let features = if board.is_some() {
        wire::Features::CLIP
    } else {
        wire::Features::NONE
    };
    raw.hello_with(proto::Role::Control as i32, nonce, features)
        .await;
    let inventory = muster_desk::Inventory {
        rev: 1,
        panels: vec![muster_desk::doc::InventoryPanel {
            uuid: "B-display".into(),
            name: String::new(),
            local: muster_desk::Rect::new(0.0, 0.0, 1000.0, 700.0),
            built_in: false,
        }],
    };
    raw.write(
        F::Inventory(wire::inventory_to_wire(&inventory)),
        StreamRole::Control,
    )
    .await;
    let free = proto::Status {
        lock_token: 0,
        availability: proto::Availability::Available as i32,
        reasons: Vec::new(),
        occupancy: proto::Occupancy::Free as i32,
        rights_for_you: Some(proto::Rights {
            input: true,
            ..proto::Rights::default()
        }),
        accepts_placement: false,
    };
    raw.write(F::Status(free), StreamRole::Control).await;
    let started = Instant::now();
    let mut beat = Instant::now();
    loop {
        let snapshot = a_desk.snapshot().await;
        if snapshot.panels.len() == 2 && snapshot.peer(&b.id()).is_some_and(|p| p.outbound) {
            break;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "Mac-A never placed Mac-B: {snapshot:#?}"
        );
        if beat.elapsed() > Duration::from_millis(500) {
            raw.heartbeat(1, 0).await;
            beat = Instant::now();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    drop(b_desk);
    (macs, a_desk, raw, diverted)
}

/// An input stream that arrives before its control stream's `Hello` waits
/// for the slot and is bound to it; one that binds to nothing is closed
/// after about 500 ms.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn input_stream_before_hello_reply_parked() {
    let (macs, a_desk, _b_desk, desk_view) = raw_fixture().await;
    let (a, b) = (&macs[0], &macs[1]);
    let nonce = 21;

    let mut input = Raw::open(b, a.id()).await;
    input.hello(proto::Role::Input as i32, nonce).await;
    until("the input stream to park", &a_desk, |s| s.parked == 1).await;

    let mut control = Raw::link(b, a.id(), nonce).await;
    let bound = until("the parked stream to bind", &a_desk, |s| {
        s.parked == 0 && s.peer(&b.id()).is_some_and(|p| p.inbound_input)
    })
    .await;
    assert_eq!(bound.parked, 0);

    let generation = control
        .enter(1, center(&desk_view, a.id()), &desk_view)
        .await
        .expect("admitted");
    control.heartbeat(1, generation).await;
    let event = DeskEvent {
        epoch: desk_view.epoch,
        generation,
        sequence: 1,
        t_source: SourceTime(1),
        body: motion(into(&desk_view, a.id(), 25.0, 30.0), 3.0),
    };
    let batch = wire::batch_to_wire(desk_view.epoch, generation, &[event]).unwrap();
    input.write(F::Input(batch), StreamRole::Input).await;
    wait("the motion to be injected", || {
        a_desk.injected().iter().any(|i| {
            matches!(i, Injected::Motion { x, y } if (x - 25.0).abs() < 0.01 && (y - 30.0).abs() < 0.01)
        })
    })
    .await;

    // A nonce no slot ever had: closed once the park runs out.
    let mut stray = Raw::open(b, a.id()).await;
    stray.hello(proto::Role::Input as i32, 99).await;
    let started = Instant::now();
    let end = stray.next(Duration::from_secs(5)).await;
    assert!(
        matches!(end, Next::Reset(code) if code == u64::from(UNBOUND_CODE)),
        "{end:?}"
    );
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "{:?}",
        started.elapsed()
    );
    a.shutdown().await;
    b.shutdown().await;
}

/// A stream with a role from a later version is reset with its own code;
/// nine of them cost the link nothing, though eight protocol errors would
/// close it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unknown_role_stream_reset_without_penalty() {
    let (macs, a_desk, _b_desk, desk_view) = raw_fixture().await;
    let (a, b) = (&macs[0], &macs[1]);
    let mut control = Raw::link(b, a.id(), 31).await;
    for n in 0..9 {
        let mut stream = Raw::open(b, a.id()).await;
        stream.hello(7, 31).await;
        let end = stream.next(Duration::from_secs(5)).await;
        assert!(
            matches!(end, Next::Reset(code) if code == u64::from(UNKNOWN_ROLE_CODE)),
            "{end:?}"
        );
        control.heartbeat(n + 1, 0).await;
    }
    let snapshot = a_desk.snapshot().await;
    let peer = snapshot.peer(&b.id()).expect("Mac-B is linked");
    assert!(peer.inbound, "{snapshot:#?}");
    assert_eq!(peer.protocol_errors, 0);
    // The link still admits.
    assert!(
        control
            .enter(1, center(&desk_view, a.id()), &desk_view)
            .await
            .is_ok()
    );
    a.shutdown().await;
    b.shutdown().await;
}

/// Mac-C ran the desk service, then stopped it: its daemon still takes the
/// `desk.v1` stream and drops it, as a Mac without the service does. Mac-A
/// marks it incompatible instead of retrying.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn old_peer_ack_then_drop_marks_incompatible() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-C", "desktop")]).await;
    let (a, c) = (&macs[0], &macs[1]);
    share(a, true);
    add(a, c.id(), true).await;
    let a_desk = desk(a, "A").await;
    let _c_desk = desk(c, "C").await;
    until("Mac-A's link to Mac-C", &a_desk, |s| {
        s.peer(&c.id()).is_some_and(|p| p.outbound)
    })
    .await;
    c.stop_desk().await;
    let snapshot = until("Mac-C marked incompatible", &a_desk, |s| {
        s.peer(&c.id()).is_some_and(|p| p.incompatible)
    })
    .await;
    assert!(snapshot.peer(&c.id()).is_some_and(|p| !p.outbound));
    a.shutdown().await;
    c.shutdown().await;
}

/// Mac-C, marked incompatible after it stopped its desk service, starts it
/// again and links to Mac-A: its `Hello` shows it speaks `desk.v1`, so
/// Mac-A links back on its next tick instead of after `INCOMPATIBLE_FOR`
/// (a minute, beyond `PATIENCE`). A daemon that restarts can be caught the
/// same way between stopping its desk service and closing its node.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn incompatible_peer_that_links_again_is_linked_back() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-C", "desktop")]).await;
    let (a, c) = (&macs[0], &macs[1]);
    mesh(&[a, c]).await;
    let a_desk = desk(a, "A").await;
    let _c_desk = desk(c, "C").await;
    until("Mac-A's link to Mac-C", &a_desk, |s| {
        s.peer(&c.id()).is_some_and(|p| p.outbound)
    })
    .await;
    c.stop_desk().await;
    until("Mac-C marked incompatible", &a_desk, |s| {
        s.peer(&c.id()).is_some_and(|p| p.incompatible)
    })
    .await;
    let _c_desk = desk(c, "C").await;
    until("Mac-A linked both ways to Mac-C again", &a_desk, |s| {
        s.peer(&c.id())
            .is_some_and(|p| p.inbound && p.outbound && !p.incompatible)
    })
    .await;
    a.shutdown().await;
    c.shutdown().await;
}

// ---------------------------------------------------------------------------
// Admission and liveness
// ---------------------------------------------------------------------------

/// Two Macs that hold entries for each other, with input, both sharing.
async fn pair() -> (Vec<Mac>, DeskHandle, DeskHandle, DeskSnapshot) {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    share(b, true);
    add(a, b.id(), true).await;
    add(b, a.id(), true).await;
    let a_desk = desk(a, "A").await;
    let b_desk = desk(b, "B").await;
    let desk_view = paired(&a_desk, a.id(), &b_desk, b.id()).await;
    (macs, a_desk, b_desk, desk_view)
}

/// A heartbeat under another generation ends the admission at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale_generation_heartbeat_ends_admission() {
    let (macs, a_desk, _b_desk, desk_view) = raw_fixture().await;
    let (a, b) = (&macs[0], &macs[1]);
    let mut control = Raw::link(b, a.id(), 41).await;
    let generation = control
        .enter(1, center(&desk_view, a.id()), &desk_view)
        .await
        .expect("admitted");
    control.heartbeat(1, generation).await;
    until("Mac-B admitted", &a_desk, |s| {
        s.visitor == Some((b.id(), generation))
    })
    .await;
    control.heartbeat(2, generation + 7).await;
    let ended = until("the admission to end", &a_desk, |s| s.visitor.is_none()).await;
    assert_eq!(ended.last_end, Some(EndCause::StaleHeartbeat));
    assert!(ended.seat_generation > generation);
    assert!(
        ended.peer(&b.id()).is_some_and(|p| p.inbound),
        "the link stays"
    );
    a.shutdown().await;
    b.shutdown().await;
}

/// An `Admit` that arrives after the `Enter` timeout is answered with
/// `ReleaseAll` and `Leave`, which free the target's seat at once rather
/// than after a second of silence, and the next `Enter` is admitted under
/// a newer generation. (desk-and-displays §11 also names the target's
/// `desktop_occupancy` marker, which arrives with S10's `Desk` occupant
/// kind; this slice keeps no such marker.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_admit_after_enter_timeout_frees_seat() {
    let (macs, a_desk, b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    b_desk.delay_admits(Duration::from_millis(600)).await;
    let entered = Instant::now();
    let answer = a_desk.enter(b.id()).await;
    assert!(answer.is_err(), "{answer:?}");
    assert!(entered.elapsed() < Duration::from_millis(600));
    let freed = until("Mac-B's seat to free", &b_desk, |s| {
        s.visitor.is_none() && s.last_end.is_some()
    })
    .await;
    assert!(
        matches!(
            freed.last_end,
            Some(EndCause::ReleasedAll(_) | EndCause::Left(_))
        ),
        "{freed:#?}"
    );
    assert_eq!(a_desk.snapshot().await.source, SourceView::Home);

    // The next Enter finds the seat free.
    b_desk.delay_admits(Duration::ZERO).await;
    let next = a_desk.enter(b.id()).await.expect("admitted next time");
    assert!(next > freed.seat_generation, "{next} {freed:#?}");
    until("Mac-A on Mac-B", &b_desk, |s| {
        s.visitor == Some((a.id(), next))
    })
    .await;
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// Heartbeat round trip and the `Enter` timeout (ADR 0017)
// ---------------------------------------------------------------------------

/// What this Mac reads of its round trip with `peer`: the peer status, then
/// the diagnostics of this Mac's link and of the peer's.
fn rtts(status: &v1::DeskStatus, peer: DeviceId) -> [u32; 3] {
    let shown = status
        .peers
        .iter()
        .find(|p| p.device_id == peer.to_hex())
        .map_or(0, |p| p.rtt_us);
    [
        shown,
        link(status, peer, false).rtt_us,
        link(status, peer, true).rtt_us,
    ]
}

/// The last crossing this Mac recorded into `peer`.
async fn last_crossing(mac: &Mac, peer: DeviceId) -> v1::DeskCrossing {
    link(&status(mac).await, peer, false)
        .last_crossings
        .last()
        .cloned()
        .expect("a crossing was recorded")
}

/// The heartbeats' round trip leaves out how long each side held the
/// other's `seq` before echoing it (ADR 0017): on loopback every link's
/// RTT is known within 2.5 s and stays far below a heartbeat interval. The
/// echo used to wait for the peer's next heartbeat, so one side of each
/// link read up to a whole second.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn heartbeat_rtt_is_the_round_trip() {
    let (macs, _a_desk, _b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let started = Instant::now();
    loop {
        let (on_a, on_b) = (
            rtts(&status(a).await, b.id()),
            rtts(&status(b).await, a.id()),
        );
        if on_a.iter().chain(&on_b).all(|rtt| *rtt > 0) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_millis(2_500),
            "not measured yet: Mac-A {on_a:?}, Mac-B {on_b:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let sampling = Instant::now();
    while sampling.elapsed() < Duration::from_secs(3) {
        let (on_a, on_b) = (
            rtts(&status(a).await, b.id()),
            rtts(&status(b).await, a.id()),
        );
        assert!(
            on_a.iter()
                .chain(&on_b)
                .all(|rtt| *rtt > 0 && *rtt < 100_000),
            "Mac-A {on_a:?}, Mac-B {on_b:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    a.shutdown().await;
    b.shutdown().await;
}

/// A link's first heartbeat leaves at the next tick rather than a second
/// after link-up (ADR 0017), so the RTT is known a second sooner.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn first_heartbeat_at_link_up() {
    let (macs, _a_desk, _b_desk, _) = raw_fixture().await;
    let (a, b) = (&macs[0], &macs[1]);
    let mut control = Raw::link(b, a.id(), 51).await;
    let replied = Instant::now();
    control
        .expect("the first heartbeat", |f| {
            matches!(f, F::Heartbeat(_)).then_some(())
        })
        .await;
    assert!(
        replied.elapsed() < Duration::from_millis(300),
        "{:?}",
        replied.elapsed()
    );
    a.shutdown().await;
    b.shutdown().await;
}

/// A peer older than archived ADR 0449 echoes without saying how long it held the
/// `seq`: its round trip is not measured. One that says so is measured
/// without its hold, however long it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn old_peer_heartbeat_gives_no_rtt() {
    let (macs, _a_desk, _b_desk, _) = raw_fixture().await;
    let (a, b) = (&macs[0], &macs[1]);
    let mut control = Raw::link(b, a.id(), 61).await;
    for seq in 1..=2 {
        let (echo, _) = control.fresh_heartbeat().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        control.echo(seq, echo, None).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(link(&status(a).await, b.id(), true).rtt_us, 0);

    // Held for 300 ms and said so: the round trip is loopback's.
    let (echo, read) = control.fresh_heartbeat().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let held = u32::try_from(read.elapsed().as_micros()).unwrap();
    control.echo(3, echo, Some(held)).await;
    let started = Instant::now();
    let rtt = loop {
        let rtt = link(&status(a).await, b.id(), true).rtt_us;
        if rtt > 0 {
            break rtt;
        }
        assert!(started.elapsed() < PATIENCE, "never measured");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(rtt < 100_000, "{rtt} us");
    a.shutdown().await;
    b.shutdown().await;
}

/// A hold longer than the round trip it is part of gives no sample.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn implausible_hold_is_ignored() {
    let (macs, _a_desk, _b_desk, _) = raw_fixture().await;
    let (a, b) = (&macs[0], &macs[1]);
    let mut control = Raw::link(b, a.id(), 71).await;
    for seq in 1..=2 {
        let (echo, _) = control.fresh_heartbeat().await;
        control.echo(seq, echo, Some(10_000_000)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(link(&status(a).await, b.id(), true).rtt_us, 0);
    a.shutdown().await;
    b.shutdown().await;
}

/// Before its `Admit` a target heartbeats only once a second, so the gap
/// since the source last heard it passes 1 s for a moment each second. An
/// `Enter` pending then waits for its own deadline and times out; it no
/// longer goes Home as a lost link at once (§4.6, ADR 0017).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unanswered_enter_times_out_not_link_lost() {
    let (macs, a_desk, mut raw, _diverted) = raw_target().await;
    let (a, b) = (&macs[0], &macs[1]);
    let at = |t0: Instant, ms: u64| {
        tokio::time::sleep_until(tokio::time::Instant::from_std(
            t0 + Duration::from_millis(ms),
        ))
    };

    // Mac-B's heartbeats 1.2 s apart, the `Enter` 950 ms after the first:
    // Mac-A hears nothing for over a second while it waits.
    raw.heartbeat(2, 0).await;
    let t0 = Instant::now();
    at(t0, 950).await;
    let entered = Instant::now();
    let enter = tokio::spawn({
        let a_desk = a_desk.clone();
        let target = b.id();
        async move { a_desk.enter(target).await }
    });
    at(t0, 1_200).await;
    raw.heartbeat(3, 0).await;
    let answer = enter.await.unwrap();
    let took = entered.elapsed();
    assert!(answer.is_err(), "{answer:?}");
    assert!(took >= Duration::from_millis(300), "{took:?}");
    let crossing = last_crossing(a, b.id()).await;
    assert_eq!(crossing.result, v1::DeskCrossingResult::TimedOut as i32);

    // Then 20 `Enter`s while Mac-B heartbeats every 1.05 s, as a target
    // whose tick falls just after the second does: each times out.
    let Raw {
        mut send,
        recv: _recv,
        ..
    } = raw;
    let beats = tokio::spawn(async move {
        for seq in 4.. {
            let heartbeat = F::Heartbeat(proto::Heartbeat {
                seq,
                ..proto::Heartbeat::default()
            });
            let bytes =
                wire::encode(&proto::Frame { f: Some(heartbeat) }, StreamRole::Control).unwrap();
            if send.write_all(&bytes).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1_050)).await;
        }
    });
    for _ in 0..20 {
        let entered = Instant::now();
        let answer = a_desk.enter(b.id()).await;
        let took = entered.elapsed();
        assert!(answer.is_err(), "{answer:?}");
        assert!(took >= Duration::from_millis(300), "{took:?}");
    }
    let crossings = link(&status(a).await, b.id(), false).last_crossings;
    assert_eq!(crossings.len(), 21);
    for crossing in &crossings {
        assert_eq!(
            crossing.result,
            v1::DeskCrossingResult::TimedOut as i32,
            "{crossings:#?}"
        );
        assert!(crossing.took_us >= 300_000, "{crossings:#?}");
    }
    beats.abort();
    a.shutdown().await;
    b.shutdown().await;
}

/// An `Enter` on a path with a 2 s round trip waits 1 s, not 4 s: the
/// timeout is capped (ADR 0017).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn slow_path_enter_waits_at_most_a_second() {
    let (macs, a_desk, mut raw, _diverted) = raw_target().await;
    let (a, b) = (&macs[0], &macs[1]);
    // Mac-B echoes Mac-A's heartbeat 2 s later and says it held it for
    // nothing: a 2 s round trip. It heartbeats meanwhile.
    let (echo, read) = raw.fresh_heartbeat().await;
    for seq in 2..=4 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        raw.heartbeat(seq, 0).await;
    }
    tokio::time::sleep_until(tokio::time::Instant::from_std(
        read + Duration::from_secs(2),
    ))
    .await;
    raw.echo(5, echo, Some(0)).await;
    let started = Instant::now();
    loop {
        let [shown, out, _] = rtts(&status(a).await, b.id());
        if out > 0 {
            assert!(out >= 2_000_000, "{out} us");
            assert_eq!(shown, out);
            break;
        }
        assert!(started.elapsed() < PATIENCE, "never measured");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let Raw {
        mut send,
        recv: _recv,
        ..
    } = raw;
    let beats = tokio::spawn(async move {
        for seq in 6.. {
            let heartbeat = F::Heartbeat(proto::Heartbeat {
                seq,
                ..proto::Heartbeat::default()
            });
            let bytes =
                wire::encode(&proto::Frame { f: Some(heartbeat) }, StreamRole::Control).unwrap();
            if send.write_all(&bytes).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    });
    let entered = Instant::now();
    let answer = a_desk.enter(b.id()).await;
    let took = entered.elapsed();
    assert!(answer.is_err(), "{answer:?}");
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_millis(1_500),
        "{took:?}"
    );
    let crossing = last_crossing(a, b.id()).await;
    assert_eq!(crossing.result, v1::DeskCrossingResult::TimedOut as i32);
    beats.abort();
    a.shutdown().await;
    b.shutdown().await;
}

/// A peer older than archived ADR 0449 gives no round trip to show, but its echo
/// still sets the `Enter` timeout, as before: a Mac that echoes after
/// 300 ms and admits 400 ms after the `Enter` is admitted, not timed out
/// at 300 ms.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn old_peer_slow_admit_is_admitted() {
    let (macs, a_desk, mut raw, _diverted) = raw_target().await;
    let (a, b) = (&macs[0], &macs[1]);
    let (echo, _) = raw.fresh_heartbeat().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    raw.echo(2, echo, None).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rtts(&status(a).await, b.id()), [0, 0, 0]);

    let enter = tokio::spawn({
        let a_desk = a_desk.clone();
        let target = b.id();
        async move { a_desk.enter(target).await }
    });
    let request = raw
        .expect("Mac-A's Enter", |f| match f {
            F::Enter(enter) => Some(enter.request),
            _ => None,
        })
        .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    raw.write(
        F::Admit(proto::Admit {
            request,
            generation: 1,
            pointer_only: false,
        }),
        StreamRole::Control,
    )
    .await;
    // The first control heartbeat after Enter must carry the new
    // generation, even when Admit takes longer than a busy interval.
    let generation = raw
        .expect("first heartbeat after Enter", |frame| match frame {
            F::Heartbeat(beat) => Some(beat.generation),
            _ => None,
        })
        .await;
    assert_eq!(generation, 1);
    assert_eq!(enter.await.unwrap(), Ok(1));
    a.shutdown().await;
    b.shutdown().await;
}

/// An `Enter` into a Mac that has been silent for over a second waits for
/// its deadline, and then counts as a lost link: the Mac is a wall until it
/// links again and sends its `Status`, not only for the refusal hold, which
/// would end while its silent link and old `Status` are still there
/// (ADR 0017).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn enter_into_a_silent_mac_is_a_lost_link() {
    let (macs, a_desk, _b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    a_desk.deafen(b.id()).await;
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let entered = Instant::now();
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    let recalled = until("Mac-A recalled from Mac-B", &a_desk, |s| {
        s.capture
            .recalls
            .contains(&(b.id(), ReleaseTrigger::PeerLost))
    })
    .await;
    let took = entered.elapsed();
    assert!(took >= Duration::from_millis(300), "{took:?}");
    assert_eq!(recalled.source, SourceView::Home);
    assert!(
        recalled.capture.resume_walls.contains(&b.id()),
        "{recalled:#?}"
    );
    let crossing = last_crossing(a, b.id()).await;
    assert_eq!(crossing.result, v1::DeskCrossingResult::TimedOut as i32);
    a.shutdown().await;
    b.shutdown().await;
}

/// A second `Enter` from the Mac already admitted replaces its own
/// admission instead of finding the seat busy.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_source_enter_replaces_own_admission() {
    let (macs, a_desk, b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let first = a_desk.enter(b.id()).await.expect("admitted");
    let second = a_desk.enter(b.id()).await.expect("admitted again");
    assert!(second > first);
    let snapshot = until("the new admission", &b_desk, |s| {
        s.visitor == Some((a.id(), second))
    })
    .await;
    assert_eq!(snapshot.last_end, Some(EndCause::Replaced));
    a.shutdown().await;
    b.shutdown().await;
}

/// A replaced connection ends the admission on its link and returns the
/// source Home; both Macs reconnect, exchange inventories again and admit
/// under a new generation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replaced_connection_releases_and_resyncs() {
    let (macs, a_desk, b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let first = a_desk.enter(b.id()).await.expect("admitted");
    assert!(a_desk.send(vec![key(0x04, true)]).await);
    wait("the key down", || keys(&b_desk.injected()).len() == 1).await;

    a.node()
        .connection_to(&b.id())
        .expect("connected")
        .close(0u32.into(), b"replaced");
    let ended = until("Mac-B's seat to free", &b_desk, |s| s.visitor.is_none()).await;
    assert_eq!(ended.last_end, Some(EndCause::LinkEnded));
    // Everything injected for Mac-A was released.
    assert!(b_desk.injected().contains(&Injected::ReleaseAll));
    until("Mac-A home", &a_desk, |s| s.source == SourceView::Home).await;

    paired(&a_desk, a.id(), &b_desk, b.id()).await;
    let second = a_desk.enter(b.id()).await.expect("admitted again");
    assert!(second > first);
    a.shutdown().await;
    b.shutdown().await;
}

/// Ported from Flowbar's
/// `twoMacsUseActualEncryptedTransportForBidirectionalInputAndPause`: input
/// crosses the real encrypted transport both ways; the target's own mouse
/// takes it back; a Mac in local use is busy for 1.5 s; the chord stops the
/// desk everywhere and Resume starts a new epoch, whose predecessor's events
/// are dropped; turning sharing off sends the visitor home.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_nodes_bidirectional_input_and_pause() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);

    // Mac-A's pointer crosses into Mac-B.
    let generation = a_desk.enter(b.id()).await.expect("Mac-B admits Mac-A");
    assert!(
        a_desk
            .send(vec![motion(into(&desk_view, b.id(), 25.0, 30.0), 75.0)])
            .await
    );
    wait("Mac-B to receive the motion", || {
        b_desk
            .injected()
            .iter()
            .any(|i| matches!(i, Injected::Motion { .. }))
    })
    .await;
    let Some(Injected::Motion { x, y }) = b_desk
        .injected()
        .into_iter()
        .find(|i| matches!(i, Injected::Motion { .. }))
    else {
        unreachable!()
    };
    assert!((x - 25.0).abs() < 0.01 && (y - 30.0).abs() < 0.01);

    // Mac-B's own mouse takes Mac-B back from Mac-A's stream, which ends.
    b_desk.local_input().await;
    let home = until("Mac-A sent home", &a_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(home.last_revoke, Some(Reason::LocalInput));
    let taken = b_desk.snapshot().await;
    assert_eq!(taken.visitor, None);
    assert!(taken.seat_generation > generation);

    // Mac-A's own mouse moves on Mac-A: Mac-A is busy for 1.5 s.
    a_desk.local_input().await;
    let busy = b_desk.enter(a.id()).await;
    assert!(busy.as_ref().is_err_and(|e| e.contains("Busy")), "{busy:?}");
    tokio::time::sleep(Duration::from_millis(1600)).await;
    b_desk.enter(a.id()).await.expect("Mac-A admits Mac-B");

    // Mac-B types on Mac-A.
    let a_key =
        muster_desk::keymap::macos::reverse(KeyCode::new(muster_desk::keymap::PAGE_KEYBOARD, 0x04))
            .unwrap();
    assert!(b_desk.send(vec![key(0x04, true), key(0x04, false)]).await);
    wait("Mac-A to receive the keys", || {
        keys(&a_desk.injected()) == [(a_key, true), (a_key, false)]
    })
    .await;

    // The chord on Mac-B stops the desk on both Macs.
    let old_epoch = b_desk.snapshot().await.epoch;
    assert!(b_desk.chord().await);
    until("Mac-A stopped", &a_desk, |s| {
        !s.run_active && s.visitor.is_none()
    })
    .await;
    until("Mac-B stopped and home", &b_desk, |s| {
        !s.run_active && s.source == SourceView::Home
    })
    .await;

    // Resume on Mac-A starts a new epoch on both.
    assert!(a_desk.resume().await);
    let resumed = until("Mac-B resumed", &b_desk, |s| {
        s.run_active && s.epoch != old_epoch
    })
    .await;
    assert_eq!(a_desk.snapshot().await.epoch, resumed.epoch);

    // An event of the old epoch never reaches Mac-A.
    b_desk
        .enter(a.id())
        .await
        .expect("Mac-A admits Mac-B again");
    let typed = keys(&a_desk.injected()).len();
    assert!(b_desk.send_in_epoch(old_epoch, vec![key(0x05, true)]).await);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(keys(&a_desk.injected()).len(), typed);
    assert!(b_desk.send(vec![key(0x05, true), key(0x05, false)]).await);
    wait("the current epoch's keys", || {
        keys(&a_desk.injected()).len() == typed + 2
    })
    .await;

    // Mac-A's owner turns sharing off: the visitor goes home.
    share(a, false);
    let paused = until("Mac-B sent home", &b_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(paused.last_revoke, Some(Reason::Paused));
    let refused = b_desk.enter(a.id()).await;
    assert!(
        refused.as_ref().is_err_and(|e| e.contains("Paused")),
        "{refused:?}"
    );

    // Mac-B leaves: Mac-A's links to it close.
    b.stop_desk().await;
    until("Mac-A's links to Mac-B closed", &a_desk, |s| {
        s.peer(&b.id()).is_some_and(|p| !p.inbound && !p.outbound)
    })
    .await;
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// The desk document, invites and the owner's requests
// ---------------------------------------------------------------------------

/// Waits until every pair of `desks` is linked both ways and every Mac holds
/// the same layout, which `check` accepts.
async fn converge(
    what: &str,
    desks: &[(&DeskHandle, DeviceId)],
    check: impl Fn(&DeskSnapshot) -> bool,
) -> DeskSnapshot {
    let started = Instant::now();
    loop {
        let mut snapshots = Vec::new();
        for (desk, _) in desks {
            snapshots.push(desk.snapshot().await);
        }
        let linked = desks.iter().zip(&snapshots).all(|((_, me), s)| {
            desks.iter().filter(|(_, id)| id != me).all(|(_, id)| {
                s.peer(id)
                    .is_some_and(|p| p.outbound && p.outbound_input && p.inbound && p.inbound_input)
            })
        });
        let same = snapshots
            .windows(2)
            .all(|w| w[0].layout == w[1].layout && w[0].panels == w[1].panels);
        if linked && same && check(&snapshots[0]) {
            return snapshots.swap_remove(0);
        }
        assert!(
            started.elapsed() < PATIENCE,
            "{what}: never converged: {snapshots:#?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The display UUID of a panel (`<device id>:<uuid>`).
fn uuid(panel: &muster_desk::Panel) -> &str {
    panel.id.split_once(':').map_or("", |(_, uuid)| uuid)
}

fn tile(device: DeviceId, uuid: &str, x: f64, width: f64, height: f64) -> v1::DeskTile {
    v1::DeskTile {
        device_id: device.to_hex(),
        uuid: uuid.into(),
        frame: Some(v1::DeskRect {
            x,
            y: 0.0,
            width,
            height,
        }),
        local: None,
        built_in: false,
        name: String::new(),
    }
}

fn stamp(stamp: &Stamp) -> v1::DeskStamp {
    v1::DeskStamp {
        lamport: stamp.lamport,
        author: stamp.author.to_hex(),
    }
}

/// The panel of `device` with display `uuid`.
fn panel<'a>(snapshot: &'a DeskSnapshot, device: DeviceId, uuid_: &str) -> &'a muster_desk::Panel {
    snapshot
        .panels
        .iter()
        .find(|p| p.device == device && uuid(p) == uuid_)
        .unwrap_or_else(|| panic!("{uuid_} is not on the desk: {snapshot:#?}"))
}

fn last_motion(injected: &[Injected]) -> Option<(f64, f64)> {
    injected.iter().rev().find_map(|i| match i {
        Injected::Motion { x, y } => Some((*x, *y)),
        _ => None,
    })
}

/// The diagnostics of one link of this Mac.
fn link(status: &v1::DeskStatus, peer: DeviceId, inbound: bool) -> v1::DeskLinkDiagnostics {
    status
        .diagnostics
        .as_ref()
        .and_then(|d| {
            d.links
                .iter()
                .find(|l| l.peer == peer.to_hex() && l.inbound == inbound)
        })
        .cloned()
        .unwrap_or_default()
}

fn drops(link: &v1::DeskLinkDiagnostics, bucket: v1::DeskDropBucket) -> u64 {
    link.drops
        .iter()
        .find(|d| d.bucket == bucket as i32)
        .map_or(0, |d| d.count)
}

/// Ported from Flowbar's
/// `threeMacsRouteInterleavedMonitorsAndRearrangeOnHotplug` (the service
/// half; routing is `sim::three_macs_interleaved_and_hotplug_rearrange`):
/// three Macs converge on one layout without an arbiter, re-arrange alike
/// when a display is plugged in, and take an applied layout. A stream
/// admitted before the Apply keeps the layout it entered under; the next
/// `Enter` uses the new one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_nodes_layout_converges() {
    let macs = network(&[
        ("Mac-A", "desktop"),
        ("Mac-B", "desktop"),
        ("Mac-C", "desktop"),
    ])
    .await;
    let (a, b, c) = (&macs[0], &macs[1], &macs[2]);
    mesh(&[a, b, c]).await;
    let (a_desk, b_desk, c_desk) = (desk(a, "A").await, desk(b, "B").await, desk(c, "C").await);
    let desks = [(&a_desk, a.id()), (&b_desk, b.id()), (&c_desk, c.id())];
    let first = converge("three Macs", &desks, |s| s.panels.len() == 3).await;

    // Mac-C plugs in a second display: every Mac takes the same new layout.
    c_desk
        .set_displays(vec![
            display("C-display", 0.0, 1000.0, 700.0),
            display("C-side", 1000.0, 800.0, 600.0),
        ])
        .await;
    let plugged = converge("Mac-C's second display", &desks, |s| s.panels.len() == 4).await;
    assert!(plugged.layout.lamport > first.layout.lamport);
    panel(&plugged, c.id(), "C-side");

    // Mac-B enters Mac-A under that layout.
    let generation = b_desk.enter(a.id()).await.expect("Mac-A admits Mac-B");
    let entered_under = plugged.clone();

    // Mac-A's owner applies a row: Mac-B, Mac-C's two displays, Mac-A.
    let tiles = vec![
        tile(b.id(), "B-display", 0.0, 1000.0, 700.0),
        tile(c.id(), "C-display", 1000.0, 1000.0, 700.0),
        tile(c.id(), "C-side", 2000.0, 800.0, 600.0),
        tile(a.id(), "A-display", 2800.0, 1000.0, 700.0),
    ];
    owner(
        a,
        Op::ApplyLayout(v1::DeskLayoutApply {
            tiles,
            base: Some(stamp(&plugged.layout)),
            force: false,
        }),
    )
    .await
    .expect("the layout applies");
    let applied = converge("the applied layout", &desks, |s| {
        s.layout.lamport > plugged.layout.lamport
    })
    .await;
    assert_eq!(panel(&applied, a.id(), "A-display").frame.x, 2800.0);
    assert_eq!(panel(&applied, c.id(), "C-side").frame.x, 2000.0);
    // An Apply drawn from an older layout is refused unless forced.
    let stale = owner(
        b,
        Op::ApplyLayout(v1::DeskLayoutApply {
            tiles: Vec::new(),
            base: Some(stamp(&plugged.layout)),
            force: false,
        }),
    )
    .await;
    assert!(stale.is_err(), "{stale:?}");

    // Mac-B's stream still maps points with the layout it entered under.
    assert!(
        b_desk
            .send(vec![motion(into(&entered_under, a.id(), 25.0, 30.0), 1.0)])
            .await
    );
    wait("the pinned motion", || {
        last_motion(&a_desk.injected())
            .is_some_and(|(x, y)| (x - 25.0).abs() < 0.01 && (y - 30.0).abs() < 0.01)
    })
    .await;
    // The next Enter is admitted under the applied layout.
    let again = b_desk.enter(a.id()).await.expect("admitted again");
    assert!(again > generation);
    assert!(
        b_desk
            .send(vec![motion(into(&applied, a.id(), 40.0, 50.0), 1.0)])
            .await
    );
    wait("motion under the applied layout", || {
        last_motion(&a_desk.injected())
            .is_some_and(|(x, y)| (x - 40.0).abs() < 0.01 && (y - 50.0).abs() < 0.01)
    })
    .await;
    for mac in &macs {
        mac.shutdown().await;
    }
}

/// Ported from Flowbar's
/// `lockWakeReconnectAndDisplayChangesResumeOnlyThePreviouslyActiveDesk`
/// (the service part; lock and suspension are `policy::` tests): Mac-B
/// sleeps and its link drops; Mac-A keeps Mac-B's tile from the cache, and
/// after the wake both Macs hold the original layout and admit again. A
/// different native size is arranged and shared at once, and the original
/// layout comes back with the original size.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sleep_reconnect_resumes_original_layout() {
    let (macs, a_desk, b_desk, original) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let desks = [(&a_desk, a.id()), (&b_desk, b.id())];
    let first = a_desk.enter(b.id()).await.expect("admitted");
    a_desk.leave().await;

    // Sleep: the connection goes away.
    a.node()
        .connection_to(&b.id())
        .expect("connected")
        .close(0u32.into(), b"sleep");
    let asleep = until("Mac-A's links to Mac-B down", &a_desk, |s| {
        s.peer(&b.id()).is_some_and(|p| !p.outbound && !p.inbound)
    })
    .await;
    assert_eq!(asleep.panels, original.panels, "Mac-B's tile stays");

    // Wake: the links return to the original layout, not a new one.
    let woken = converge("the wake", &desks, |s| s.panels.len() == 2).await;
    assert_eq!(woken.layout, original.layout);
    assert_eq!(woken.panels, original.panels);
    let second = a_desk.enter(b.id()).await.expect("admitted after the wake");
    assert!(second > first);
    a_desk.leave().await;

    // A narrower native display is arranged and shared at once ...
    b_desk
        .set_displays(vec![display("B-display", 0.0, 800.0, 700.0)])
        .await;
    let narrow = converge("the narrow display", &desks, |s| {
        s.panels
            .iter()
            .any(|p| p.device == b.id() && p.frame.width == 800.0)
    })
    .await;
    assert!(narrow.layout.lamport > original.layout.lamport);
    // ... and the original comes back where it was.
    b_desk
        .set_displays(vec![display("B-display", 0.0, 1000.0, 700.0)])
        .await;
    let restored = converge("the original display", &desks, |s| {
        s.panels
            .iter()
            .any(|p| p.device == b.id() && p.frame.width == 1000.0)
    })
    .await;
    assert_eq!(restored.panels, original.panels);
    a.shutdown().await;
    b.shutdown().await;
}

/// Ported from Flowbar's
/// `relaunchRestoresSharingButRemembersManualPauseAndDisconnect`: a
/// restarted Mac keeps "Share with other Macs" and starts from the last
/// document, so it shows the original layout before any link returns; a
/// chord's stop survives the restart; and sharing that stopped by itself
/// stays off until the owner turns it on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_restores_enabled_and_sticky_stop() {
    let mut macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")])
        .await
        .into_iter();
    let (a, b) = (macs.next().unwrap(), macs.next().unwrap());
    mesh(&[&a, &b]).await;
    let a_desk = desk(&a, "A").await;
    let b_desk = desk(&b, "B").await;
    let original = converge("the pair", &[(&a_desk, a.id()), (&b_desk, b.id())], |s| {
        s.panels.len() == 2
    })
    .await;

    let a = restart(a).await;
    assert_eq!(a.policy().read().unwrap().desk.sharing, Some(true));
    let a_desk = desk(&a, "A").await;
    let restored = a_desk.snapshot().await;
    assert_eq!(restored.layout, original.layout);
    assert_eq!(restored.panels, original.panels);
    assert!(restored.run_active);
    assert_eq!(restored.epoch, original.epoch);
    let relinked = converge(
        "after the restart",
        &[(&a_desk, a.id()), (&b_desk, b.id())],
        |s| s.panels.len() == 2,
    )
    .await;
    assert_eq!(relinked.layout, original.layout);

    // The chord on Mac-B stops the desk; Mac-A's restart does not undo it.
    assert!(b_desk.chord().await);
    until("Mac-A stopped", &a_desk, |s| !s.run_active).await;
    let a = restart(a).await;
    let a_desk = desk(&a, "A").await;
    assert!(!a_desk.snapshot().await.run_active);
    converge(
        "the stopped pair",
        &[(&a_desk, a.id()), (&b_desk, b.id())],
        |s| !s.run_active,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(!a_desk.snapshot().await.run_active);
    assert!(!b_desk.snapshot().await.run_active);
    assert_eq!(status(&a).await.mode, v1::DeskMode::Stopped as i32);

    // Sharing stopped by itself (three interruptions in a minute, which the
    // adapter reports from S9 on) stays off across a restart.
    {
        let mut policy = a.policy().write().unwrap();
        assert!(policy.desk.stop("interrupted"));
        a.store().set_policy(&policy).unwrap();
    }
    let a = restart(a).await;
    let _a_desk = desk(&a, "A").await;
    let shown = status(&a).await;
    assert_eq!(shown.mode, v1::DeskMode::Interrupted as i32);
    let policy = shown.policy.unwrap();
    assert!(!policy.enabled);
    assert_eq!(policy.stopped_reason, "interrupted");
    // Resume needs sharing on; turning it on clears the stop's reason.
    assert!(owner(&a, Op::Resume(true)).await.is_err());
    let on = owner(&a, Op::SetEnabled(true)).await.unwrap();
    let policy = on.policy.unwrap();
    assert!(policy.enabled && policy.stopped_reason.is_empty());
    assert_eq!(on.mode, v1::DeskMode::Stopped as i32);
    owner(&a, Op::Resume(true)).await.expect("resumed");
    until("Mac-B running again", &b_desk, |s| s.run_active).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// Replaces Flowbar's `wrongPairingCodeNeverRegistersAPeerOrArmsInput`:
/// there is no pairing code; an `Invite` is all a Mac can send to be let
/// in, and it grants nothing. Accepting it lets the inviting Mac in alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn invite_never_grants() {
    let macs = network(&[
        ("Mac-A", "desktop"),
        ("Mac-B", "desktop"),
        ("Mac-C", "desktop"),
    ])
    .await;
    let (a, b, c) = (&macs[0], &macs[1], &macs[2]);
    for mac in &macs {
        share(mac, true);
    }
    let (a_desk, b_desk, c_desk) = (desk(a, "A").await, desk(b, "B").await, desk(c, "C").await);
    add(a, b.id(), true).await;
    add(c, b.id(), true).await;
    let started = Instant::now();
    let pending = loop {
        let shown = status(b).await;
        if shown.invites.len() == 2 {
            break shown;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "invites never arrived: {shown:#?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    // Nothing is granted on Mac-B, and neither Mac can come in.
    assert!(pending.policy.as_ref().unwrap().grants.is_empty());
    assert!(b.policy().read().unwrap().desk.grants.is_empty());
    until("Mac-A's layout to place Mac-B", &a_desk, |s| {
        s.panels.iter().any(|p| p.device == b.id())
    })
    .await;
    let refused = a_desk.enter(b.id()).await;
    assert!(
        refused.as_ref().is_err_and(|e| e.contains("NotMember")),
        "{refused:?}"
    );

    // Mac-B's owner accepts Mac-A's invite: Mac-A alone is let in.
    let accepted = owner(b, Op::AcceptInvite(grant(a.id(), true)))
        .await
        .unwrap();
    let grants = accepted.policy.unwrap().grants;
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].device_id, a.id().to_hex());
    assert_eq!(accepted.invites.len(), 1);
    assert_eq!(accepted.invites[0].device_id, c.id().to_hex());
    converge(
        "Mac-A and Mac-B",
        &[(&a_desk, a.id()), (&b_desk, b.id())],
        |s| s.panels.len() == 2,
    )
    .await;
    a_desk.enter(b.id()).await.expect("Mac-B admits Mac-A");
    a_desk.leave().await;
    until("Mac-C's layout to place Mac-B", &c_desk, |s| {
        s.panels.iter().any(|p| p.device == b.id())
    })
    .await;
    let still = c_desk.enter(b.id()).await;
    assert!(
        still.as_ref().is_err_and(|e| e.contains("NotMember")),
        "{still:?}"
    );
    for mac in &macs {
        mac.shutdown().await;
    }
}

/// What Mac-A sees after adding Mac-B, both sharing, until Mac-B's owner
/// allows it (desk-and-displays §13 A2, ADR 0017): Mac-B available with no
/// input right for Mac-A, so a wall; no crossing tried and the capture not
/// armed while Mac-B is the only peer. A forced `Enter` is refused
/// `NOT_MEMBER`. Once allowed it is admitted; once Mac-B's owner turns its
/// input right off again, a forced `Enter` is refused `NOT_GRANTED`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn waiting_for_the_peer_to_allow() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    share(b, true);
    let (a_desk, b_desk) = (desk(a, "A").await, desk(b, "B").await);
    add(a, b.id(), true).await;
    let peer_on_a = |status: &v1::DeskStatus| {
        status
            .peers
            .iter()
            .find(|p| p.device_id == b.id().to_hex())
            .cloned()
            .unwrap_or_default()
    };
    let started = Instant::now();
    let waiting = loop {
        let shown = status(a).await;
        let peer = peer_on_a(&shown);
        let invited = !status(b).await.invites.is_empty();
        if invited && peer.linked_out && peer.availability == v1::DeskAvailability::Available as i32
        {
            break shown;
        }
        assert!(started.elapsed() < PATIENCE, "{shown:#?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let peer = peer_on_a(&waiting);
    assert!(peer.rights_for_you.is_some_and(|r| !r.input), "{peer:#?}");
    assert!(link(&waiting, b.id(), false).last_crossings.is_empty());
    let snapshot = until("Mac-A's layout to place Mac-B", &a_desk, |s| {
        s.panels.iter().any(|p| p.device == b.id())
    })
    .await;
    assert!(snapshot.capture.armed.is_none(), "{snapshot:#?}");
    assert!(snapshot.capture.view.is_none(), "{snapshot:#?}");
    assert_eq!(snapshot.source, SourceView::Home);
    let refused = a_desk.enter(b.id()).await;
    assert!(
        refused.as_ref().is_err_and(|e| e.contains("NotMember")),
        "{refused:?}"
    );

    // Mac-B's owner allows Mac-A: its `Status` grants input, and Mac-A
    // gets in.
    owner(b, Op::AcceptInvite(grant(a.id(), true)))
        .await
        .unwrap();
    let started = Instant::now();
    while !peer_on_a(&status(a).await)
        .rights_for_you
        .is_some_and(|r| r.input)
    {
        assert!(started.elapsed() < PATIENCE, "Mac-B never let Mac-A in");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    armed(&a_desk).await;
    converge(
        "Mac-A and Mac-B",
        &[(&a_desk, a.id()), (&b_desk, b.id())],
        |s| s.panels.len() == 2,
    )
    .await;
    a_desk.enter(b.id()).await.expect("Mac-B admits Mac-A");
    a_desk.leave().await;

    // Mac-B's owner takes the input right back.
    owner(b, Op::SetRights(grant(a.id(), false))).await.unwrap();
    let started = Instant::now();
    while peer_on_a(&status(a).await)
        .rights_for_you
        .is_some_and(|r| r.input)
    {
        assert!(started.elapsed() < PATIENCE, "Mac-B's right never went");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let refused = a_desk.enter(b.id()).await;
    assert!(
        refused.as_ref().is_err_and(|e| e.contains("NotGranted")),
        "{refused:?}"
    );
    a.shutdown().await;
    b.shutdown().await;
}

/// A desk document, and the run register in it, counts only from a Mac
/// this Mac holds an entry for: Mac-A's chord does not stop Mac-B until
/// Mac-B's owner adds Mac-A.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn doc_and_run_from_peer_without_entry_ignored() {
    let (macs, a_desk, b_desk, _) = raw_fixture().await;
    let (a, b) = (&macs[0], &macs[1]);
    share(b, true);
    until("Mac-A linked to Mac-B", &b_desk, |s| {
        s.peer(&a.id()).is_some_and(|p| p.inbound)
    })
    .await;
    let before = b_desk.snapshot().await;
    assert!(a_desk.chord().await);
    let started = Instant::now();
    while drops(
        &link(&status(b).await, a.id(), true),
        v1::DeskDropBucket::DocWithoutEntry,
    ) == 0
    {
        assert!(
            started.elapsed() < PATIENCE,
            "Mac-A's document never arrived"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let after = b_desk.snapshot().await;
    assert!(after.run_active);
    assert_eq!(after.epoch, before.epoch);
    assert_eq!(after.layout, before.layout);

    // Once Mac-B's owner adds Mac-A, Mac-A's newer document counts.
    add(b, a.id(), true).await;
    until("Mac-B stopped", &b_desk, |s| !s.run_active).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// An `Invite` from a desk candidate is kept pending without any entry on
/// the receiving Mac, one per Mac: another within the minute is dropped
/// and counted, and declining deletes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn invite_from_candidate_without_entry_kept_pending() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    let (_a_desk, _b_desk) = (desk(a, "A").await, desk(b, "B").await);
    // Mac-B's owner made no choice (sharing is on by default, ADR 0017)
    // and holds no entry.
    add(a, b.id(), true).await;
    let started = Instant::now();
    let pending = loop {
        let shown = status(b).await;
        if !shown.invites.is_empty() {
            break shown;
        }
        assert!(started.elapsed() < PATIENCE, "the invite never arrived");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(pending.invites.len(), 1);
    let invite = pending.invites[0].clone();
    assert_eq!(invite.device_id, a.id().to_hex());
    assert_eq!(
        invite.expires_unix_ms - invite.received_unix_ms,
        24 * 60 * 60 * 1000
    );
    assert!(pending.policy.unwrap().grants.is_empty());

    // Mac-A's owner adds Mac-B again at once: that invite is dropped.
    owner(a, Op::AddMember(grant(b.id(), true))).await.unwrap();
    let started = Instant::now();
    while drops(
        &link(&status(b).await, a.id(), true),
        v1::DeskDropBucket::Invite,
    ) == 0
    {
        assert!(
            started.elapsed() < PATIENCE,
            "the second invite never arrived"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let kept = status(b).await;
    assert_eq!(kept.invites, vec![invite]);

    let declined = owner(b, Op::DeclineInvite(a.id().to_hex())).await.unwrap();
    assert!(declined.invites.is_empty());
    assert!(declined.policy.unwrap().grants.is_empty());
    a.shutdown().await;
    b.shutdown().await;
}

/// After a lost link this Mac's capture comes home, and the Mac it was on
/// is a wall until its link and `Status` return (§4.6 step 5): the push
/// stops at its edge instead of skipping past it to another Mac. Once it is
/// back, the person still pushing into it crosses again under a new
/// generation; nothing enters it by itself. Another Mac's lost link changes
/// nothing for the crossing, and a Mac already left is no wall.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resume_only_previous_target_after_reconnect() {
    let macs = network(&[
        ("Mac-A", "desktop"),
        ("Mac-B", "desktop"),
        ("Mac-C", "desktop"),
    ])
    .await;
    let (a, b, c) = (&macs[0], &macs[1], &macs[2]);
    mesh(&[a, b, c]).await;
    let (a_desk, b_desk, c_desk) = (desk(a, "A").await, desk(b, "B").await, desk(c, "C").await);
    let desks = [(&a_desk, a.id()), (&b_desk, b.id()), (&c_desk, c.id())];
    let desk_view = converge("three Macs", &desks, |s| s.panels.len() == 3).await;
    armed(&a_desk).await;
    let drop_link = |to: DeviceId| {
        a.node()
            .connection_to(&to)
            .expect("connected")
            .close(0u32.into(), b"lost");
    };

    // Mac-A is on Mac-B when their link drops: it comes home, recalls its
    // capture, and Mac-B is a wall; nothing reaches Mac-C.
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    let first = sending(&a_desk, b.id()).await;
    drop_link(b.id());
    let lost = until("Mac-A home, Mac-B a wall", &a_desk, |s| {
        s.source == SourceView::Home && walled(s, b.id())
    })
    .await;
    assert_eq!(
        lost.capture.recalls,
        [(b.id(), ReleaseTrigger::PeerLost)],
        "{lost:#?}"
    );
    assert_eq!(c_desk.snapshot().await.visitor, None);
    // The source engine answers the recall.
    a_desk.capture(released(b.id())).await;

    // Mac-B links again and sends its `Status`: the wall lifts, and the
    // next push into Mac-B crosses under a new generation.
    converge("Mac-B relinked", &desks, |s| s.panels.len() == 3).await;
    until("Mac-B no longer a wall", &a_desk, |s| {
        s.capture.view.as_ref().is_some_and(|v| {
            !v.walls.contains(&b.id()) && v.member(&b.id()).is_some_and(|m| m.available())
        })
    })
    .await;
    assert_eq!(a_desk.snapshot().await.source, SourceView::Home);
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    let generation = sending(&a_desk, b.id()).await;
    assert!(generation > first, "{generation} {first}");
    assert_eq!(c_desk.snapshot().await.visitor, None);

    // Mac-C's link drops while Mac-A is on Mac-B: Mac-A stays on Mac-B, and
    // Mac-C is offline for the while, not a wall.
    drop_link(c.id());
    let dropped = until("Mac-C offline", &a_desk, |s| {
        s.capture
            .view
            .as_ref()
            .is_some_and(|v| v.member(&c.id()).is_some_and(|m| !m.connected))
    })
    .await;
    assert!(!walled(&dropped, c.id()), "{dropped:#?}");
    assert_eq!(
        dropped.source,
        SourceView::Sending {
            target: b.id(),
            generation
        }
    );
    converge("Mac-C relinked", &desks, |s| s.panels.len() == 3).await;
    assert_eq!(
        a_desk.snapshot().await.source,
        SourceView::Sending {
            target: b.id(),
            generation
        }
    );
    assert_eq!(c_desk.snapshot().await.visitor, None);

    // Mac-A leaves Mac-B, then the link drops: Mac-B is offline, no wall,
    // Mac-A stays home and Mac-B free.
    a_desk.capture(released(b.id())).await;
    until("Mac-B free", &b_desk, |s| s.visitor.is_none()).await;
    drop_link(b.id());
    let gone = until("Mac-B offline", &a_desk, |s| {
        s.capture
            .view
            .as_ref()
            .is_some_and(|v| v.member(&b.id()).is_some_and(|m| !m.connected))
    })
    .await;
    assert!(!walled(&gone, b.id()), "{gone:#?}");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let home = a_desk.snapshot().await;
    assert_eq!(home.source, SourceView::Home);
    assert_eq!(home.capture.recalls.len(), 1, "{home:#?}");
    converge("Mac-B relinked", &desks, |s| s.panels.len() == 3).await;
    assert_eq!(a_desk.snapshot().await.source, SourceView::Home);
    assert_eq!(b_desk.snapshot().await.visitor, None);
    for mac in &macs {
        mac.shutdown().await;
    }
}

/// A display placed by hand on the far side of another Mac returns to
/// that place when it is unplugged and plugged back in: the applied layer
/// remembers it (desk-and-displays §5.10).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hand_split_display_returns_after_replug() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    mesh(&[a, b]).await;
    let both = vec![
        display("A-main", 0.0, 1000.0, 700.0),
        display("A-side", 1000.0, 800.0, 600.0),
    ];
    let a_desk = a.start_desk(FakeAdapter::ready(both.clone())).await;
    let b_desk = desk(b, "B").await;
    let desks = [(&a_desk, a.id()), (&b_desk, b.id())];
    let arranged = converge("the pair", &desks, |s| s.panels.len() == 3).await;

    // Mac-A's owner puts Mac-B between Mac-A's two displays.
    owner(
        a,
        Op::ApplyLayout(v1::DeskLayoutApply {
            tiles: vec![
                tile(a.id(), "A-main", 0.0, 1000.0, 700.0),
                tile(b.id(), "B-display", 1000.0, 1000.0, 700.0),
                tile(a.id(), "A-side", 2000.0, 800.0, 600.0),
            ],
            base: Some(stamp(&arranged.layout)),
            force: false,
        }),
    )
    .await
    .expect("the split layout applies");
    let split = converge("the split layout", &desks, |s| {
        s.layout.lamport > arranged.layout.lamport
    })
    .await;
    let side = panel(&split, a.id(), "A-side").frame;
    assert_eq!((side.x, side.y), (2000.0, 0.0));
    let applied = status(b).await.doc.unwrap().applied;
    assert_eq!(applied.len(), 3, "every Mac holds the applied layer");

    // Unplugged: the desk closes up without it ...
    a_desk.set_displays(vec![both[0].clone()]).await;
    let without = converge("the unplugged display", &desks, |s| s.panels.len() == 2).await;
    assert!(without.layout.lamport > split.layout.lamport);
    // ... and plugged back in, it returns to its place beyond Mac-B.
    a_desk.set_displays(both).await;
    let back = converge("the replugged display", &desks, |s| s.panels.len() == 3).await;
    assert!(back.layout.lamport > without.layout.lamport);
    for (device, uuid_) in [
        (a.id(), "A-main"),
        (b.id(), "B-display"),
        (a.id(), "A-side"),
    ] {
        assert_eq!(
            panel(&back, device, uuid_).frame,
            panel(&split, device, uuid_).frame,
            "{uuid_}"
        );
    }
    a.shutdown().await;
    b.shutdown().await;
}

/// The per-link diagnostics against a schedule on muster-desk's simulated
/// clock: crossings and `Enter`-to-`Admit` on the source, 125 Hz motion
/// with a 6 ms delay spike every tenth batch on the target, a pause that
/// is no sample, nearest-rank percentiles, the histogram, the one-way
/// variation, and a reset.
#[test]
fn diagnostics_percentiles_from_sim_schedule() {
    use muster_desk::sim::SimClock;
    const MS: u64 = 1_000_000;
    const START_UNIX_MS: u64 = 1_765_000_000_000;
    let clock = SimClock::new();
    clock.set(5 * MS);
    let mac_b = DeviceId([2; 32]);
    let mut d = Diagnostics::new(clock.now(), START_UNIX_MS);

    // Source: ten crossings; each `Enter` goes out 1 ms after the crossing
    // starts and is admitted k + 1 ms later.
    for k in 0..10u64 {
        let started_ns = clock.now();
        clock.advance(MS);
        let enter_ns = clock.now();
        clock.advance((k + 1) * MS);
        let crossing = Crossing {
            started_ns,
            enter_ns,
            result: v1::DeskCrossingResult::Admitted,
            reason: None,
            generation: k + 1,
        };
        d.crossing(mac_b, clock.now(), crossing);
        clock.advance(100 * MS);
    }
    // One refused: no latency sample, a ring entry.
    let started_ns = clock.now();
    clock.advance(4 * MS);
    let refused = Crossing {
        started_ns,
        enter_ns: started_ns,
        result: v1::DeskCrossingResult::Refused,
        reason: Some(Reason::Busy),
        generation: 0,
    };
    d.crossing(mac_b, clock.now(), refused);
    d.rtt(mac_b, Direction::Outbound, 2_500);

    // Target: 101 motion batches 8 ms apart at the source, 3 ms in flight,
    // 9 ms for every tenth from the fifth; the stream keeps their order.
    let base = clock.now();
    let delay = |k: u64| if k % 10 == 5 { 9 * MS } else { 3 * MS };
    // `t_source` is the source's engine clock in nanoseconds (R13).
    for k in 0..=100u64 {
        let t_source_ns = k * 8 * MS;
        clock.set(base + k * 8 * MS + delay(k));
        d.batch(mac_b, clock.now(), 7, t_source_ns, true);
    }
    // A pause of a second in the movement: a one-way sample only.
    clock.set(base + 1_800 * MS + 3 * MS);
    d.batch(mac_b, clock.now(), 7, 1_800 * MS, true);

    let report = d.report(|_| v1::DeskPath::Direct);
    assert_eq!(report.window_started_unix_ms, START_UNIX_MS);
    let source = report
        .links
        .iter()
        .find(|l| !l.inbound)
        .expect("the source's record");
    assert_eq!(source.rtt_us, 2_500);
    assert_eq!(source.path, v1::DeskPath::Direct as i32);
    // Took 2..=11 ms: rank 5 is 6 ms, rank 10 is 11 ms.
    let crossing = source.crossing.unwrap();
    assert_eq!(
        (
            crossing.p50_us,
            crossing.p99_us,
            crossing.max_us,
            crossing.samples
        ),
        (6_000, 11_000, 11_000, 10)
    );
    let enter = source.enter_admit.unwrap();
    assert_eq!(
        (enter.p50_us, enter.p99_us, enter.max_us, enter.samples),
        (5_000, 10_000, 10_000, 10)
    );
    assert_eq!(source.last_crossings.len(), 11);
    let first = &source.last_crossings[0];
    assert_eq!(first.at_unix_ms, START_UNIX_MS + 2);
    assert_eq!(first.result, v1::DeskCrossingResult::Admitted as i32);
    assert_eq!((first.took_us, first.generation), (2_000, 1));
    let last = source.last_crossings.last().unwrap();
    assert_eq!(last.result, v1::DeskCrossingResult::Refused as i32);
    assert_eq!(last.reason, v1::DeskReason::Busy as i32);

    let target = report
        .links
        .iter()
        .find(|l| l.inbound)
        .expect("the target's record");
    // 100 gaps: 80 of 8 ms, 10 of 14 ms into a spike, 10 of 2 ms out of it.
    let motion = target.motion_interarrival.unwrap();
    assert_eq!(
        (motion.p50_us, motion.p99_us, motion.max_us, motion.samples),
        (8_000, 14_000, 14_000, 100)
    );
    assert_eq!(target.motion_histogram, vec![0, 10, 0, 90, 0, 0, 0]);
    // 102 batches: 92 at the minimum delay, 10 six ms above it.
    let one_way = target.one_way_variation.unwrap();
    assert_eq!(
        (
            one_way.p50_us,
            one_way.p99_us,
            one_way.max_us,
            one_way.samples
        ),
        (0, 6_000, 6_000, 102)
    );

    // A reset starts an empty window.
    clock.advance(10 * MS);
    d.reset(clock.now(), START_UNIX_MS + 60_000);
    let reset = d.report(|_| v1::DeskPath::Relay);
    assert!(reset.links.is_empty());
    assert_eq!(reset.window_started_unix_ms, START_UNIX_MS + 60_000);
}

/// Take Back on the target: the visitor's held input is released, it goes
/// home told `RELEASED`, and sharing stays on, so it may come back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn take_back_revokes_with_released() {
    let (macs, a_desk, b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let first = a_desk.enter(b.id()).await.expect("admitted");
    assert!(a_desk.send(vec![key(0x04, true)]).await);
    wait("the key down", || keys(&b_desk.injected()).len() == 1).await;

    // The engines feed the diagnostics: Mac-A's crossing on its link, the
    // key's batch arriving on Mac-B, and each link's RTT.
    let started = Instant::now();
    let (source, target) = loop {
        let source = link(&status(a).await, b.id(), false);
        let target = link(&status(b).await, a.id(), true);
        if source.rtt_us > 0 && target.rtt_us > 0 {
            break (source, target);
        }
        assert!(
            started.elapsed() < PATIENCE,
            "no RTT measured: {source:#?} {target:#?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(
        source.crossing.as_ref().is_some_and(|c| c.samples >= 1),
        "{source:#?}"
    );
    assert!(
        source.enter_admit.as_ref().is_some_and(|c| c.samples >= 1),
        "{source:#?}"
    );
    assert!(
        source.last_crossings.iter().any(|c| {
            c.result == v1::DeskCrossingResult::Admitted as i32 && c.generation == first
        }),
        "{source:#?}"
    );
    assert!(
        target
            .one_way_variation
            .as_ref()
            .is_some_and(|o| o.samples >= 1),
        "{target:#?}"
    );

    let taken = owner(b, Op::Release(true)).await.expect("taken back");
    assert!(taken.policy.as_ref().unwrap().enabled, "sharing stays on");
    let home = until("Mac-A sent home", &a_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(home.last_revoke, Some(Reason::Released));
    let freed = b_desk.snapshot().await;
    assert_eq!(freed.visitor, None);
    assert_eq!(freed.last_end, Some(EndCause::Revoked(Reason::Released)));
    assert!(freed.seat_generation > first);
    assert!(b_desk.injected().contains(&Injected::ReleaseAll));

    // Both Macs recorded it.
    let revoke = |l: v1::DeskLinkDiagnostics| {
        l.history.iter().any(|h| {
            h.kind == v1::DeskHistoryKind::Revoke as i32
                && h.reason == v1::DeskReason::Released as i32
        })
    };
    assert!(revoke(link(&status(b).await, a.id(), true)));
    assert!(revoke(link(&status(a).await, b.id(), false)));
    // With nobody to take back, Take Back changes nothing.
    owner(b, Op::Release(true))
        .await
        .expect("nothing to take back");

    let again = a_desk.enter(b.id()).await.expect("admitted again");
    assert!(again > first);
    a.shutdown().await;
    b.shutdown().await;
}

/// The next `DeskStatus` on a watch that `check` accepts.
async fn watched(
    call: &mut muster_rpc::Call,
    what: &str,
    check: impl Fn(&v1::DeskStatus) -> bool,
) -> v1::DeskStatus {
    let started = Instant::now();
    loop {
        let left = PATIENCE.saturating_sub(started.elapsed());
        match tokio::time::timeout(left, call.events.recv()).await {
            Ok(Some(v1::event::Ev::Desk(status))) if check(&status) => return status,
            Ok(Some(_)) => {}
            Ok(None) => panic!("the watch ended waiting for {what}"),
            Err(_) => panic!("timed out waiting for {what}"),
        }
    }
}

/// What the app's watch reads about crossings (ADR 0017): Mac-A's watch
/// names the Mac its input is on, and Mac-B names its visitor. Take Back
/// leaves Mac-A an `end` naming Mac-B and RELEASED; the next crossing
/// clears it, and Mac-A turning its own share off records none. Tiles
/// carry each display's name, Mac-B's as Mac-A holds it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn watch_names_target_visitor_and_end() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    share(b, true);
    add(a, b.id(), true).await;
    add(b, a.id(), true).await;
    let named = |uuid: &str, name: &str| {
        FakeAdapter::ready(vec![FakeDisplay {
            name: name.into(),
            ..FakeDisplay::new(uuid, 1000.0, 700.0)
        }])
    };
    let a_desk = a.start_desk(named("A-display", "Built-in Display")).await;
    let b_desk = b.start_desk(named("B-display", "Studio Display")).await;
    paired(&a_desk, a.id(), &b_desk, b.id()).await;

    let names = |status: &v1::DeskStatus| -> Vec<(String, String)> {
        let mut names: Vec<_> = status
            .doc
            .iter()
            .flat_map(|doc| &doc.tiles)
            .map(|t| (t.uuid.clone(), t.name.clone()))
            .collect();
        names.sort();
        names
    };
    let expected = vec![
        ("A-display".to_owned(), "Built-in Display".to_owned()),
        ("B-display".to_owned(), "Studio Display".to_owned()),
    ];
    let started = Instant::now();
    while names(&status(a).await) != expected {
        assert!(
            started.elapsed() < PATIENCE,
            "{:?}",
            names(&status(a).await)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let client = muster_rpc::Client::new(muster_local::connect(&a.socket_path()).await.unwrap());
    let mut watch = client
        .start(Req::Desk(v1::DeskRequest {
            op: Some(Op::Watch(true)),
        }))
        .await
        .unwrap();
    let first = watched(&mut watch, "the first status", |_| true).await;
    assert_eq!(first.sending_to, "");
    assert_eq!(first.visitor, "");
    assert_eq!(first.end, None);

    a_desk.enter(b.id()).await.expect("admitted");
    let sending = watched(&mut watch, "Mac-A sending to Mac-B", |s| {
        s.sending_to == b.id().to_hex()
    })
    .await;
    assert_eq!(sending.mode, v1::DeskMode::Sending as i32);
    assert_eq!(sending.end, None);
    let started = Instant::now();
    loop {
        let on_b = status(b).await;
        if on_b.visitor == a.id().to_hex() {
            assert_eq!(on_b.sending_to, "");
            break;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "no visitor on Mac-B: {on_b:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    owner(b, Op::Release(true)).await.expect("taken back");
    let home = watched(&mut watch, "Mac-A sent home", |s| s.end.is_some()).await;
    assert_eq!(home.sending_to, "");
    let end = home.end.unwrap();
    assert_eq!(end.device_id, b.id().to_hex());
    assert_eq!(end.reason, v1::DeskReason::Released as i32);
    // Wall-clock time, as the app judges the row's expiry by it.
    let wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    assert!(
        wall.abs_diff(end.at_unix_ms) < 5_000,
        "at_unix_ms {} is not near the wall clock {wall}",
        end.at_unix_ms
    );

    a_desk.enter(b.id()).await.expect("admitted again");
    let again = watched(&mut watch, "Mac-A sending again", |s| {
        s.sending_to == b.id().to_hex()
    })
    .await;
    assert_eq!(again.end, None, "a new crossing clears the end");

    // Mac-A's own share turned off brings it home, with nothing to report.
    owner(a, Op::SetRights(grant(b.id(), false)))
        .await
        .expect("share off");
    let unshared = watched(&mut watch, "Mac-A home after its share off", |s| {
        s.sending_to.is_empty()
    })
    .await;
    assert_eq!(unshared.end, None);
    assert_eq!(status(a).await.end, None);

    watch.cancel().await;
    a.shutdown().await;
    b.shutdown().await;
}

/// While this Mac sends to another Mac and a visitor is here, `DeskStatus`
/// says RECEIVING: both hold at once (R145), and the visit is what the
/// person at this Mac must notice (menu-bar-ui §2.3).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn receiving_outranks_sending() {
    let (macs, a_desk, b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    a_desk.enter(b.id()).await.expect("Mac-B admits Mac-A");
    assert_eq!(status(a).await.mode, v1::DeskMode::Sending as i32);
    assert_eq!(status(b).await.mode, v1::DeskMode::Receiving as i32);

    // Mac-B sends to Mac-A while Mac-A is on Mac-B.
    let generation = b_desk.enter(a.id()).await.expect("Mac-A admits Mac-B");
    until("Mac-B on Mac-A", &a_desk, |s| {
        s.visitor == Some((b.id(), generation))
    })
    .await;
    assert!(
        matches!(a_desk.snapshot().await.source, SourceView::Sending { target, .. } if target == b.id())
    );
    assert_eq!(status(a).await.mode, v1::DeskMode::Receiving as i32);
    assert_eq!(status(b).await.mode, v1::DeskMode::Receiving as i32);
    a.shutdown().await;
    b.shutdown().await;
}

/// A change in this Mac's usable display set ends every stream that
/// touches it (R73): a display that only moved in this Mac's own
/// coordinates sends the visitor home with `DISPLAY_CHANGED` and releases
/// what it held, and brings this Mac's own input home from the Mac it was
/// on, releasing what it held there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn display_change_ends_streams_on_this_mac() {
    let (macs, a_desk, b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let desks = [(&a_desk, a.id()), (&b_desk, b.id())];
    a_desk.enter(b.id()).await.expect("Mac-B admits Mac-A");
    assert!(a_desk.send(vec![key(0x04, true)]).await);
    wait("the key down on Mac-B", || {
        keys(&b_desk.injected()).len() == 1
    })
    .await;

    // Mac-B's display keeps its UUID and size, and moves.
    b_desk
        .set_displays(vec![display("B-display", 200.0, 1000.0, 700.0)])
        .await;
    let home = until("Mac-A sent home", &a_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(home.last_revoke, Some(Reason::DisplayChanged));
    let revoked = b_desk.snapshot().await;
    assert_eq!(revoked.visitor, None);
    assert_eq!(
        revoked.last_end,
        Some(EndCause::Revoked(Reason::DisplayChanged))
    );
    assert!(b_desk.injected().contains(&Injected::ReleaseAll));

    // Mac-B holds a key on Mac-A when its display moves back: its input
    // comes home and the key is released on Mac-A.
    let moved = b_desk.snapshot().await;
    converge("the moved display", &desks, |s| s.layout == moved.layout).await;
    b_desk.enter(a.id()).await.expect("Mac-A admits Mac-B");
    assert!(b_desk.send(vec![key(0x05, true)]).await);
    wait("the key down on Mac-A", || {
        keys(&a_desk.injected()).len() == 1
    })
    .await;
    b_desk
        .set_displays(vec![display("B-display", 0.0, 1000.0, 700.0)])
        .await;
    assert_eq!(b_desk.snapshot().await.source, SourceView::Home);
    let left = until("Mac-A free", &a_desk, |s| s.visitor.is_none()).await;
    assert_eq!(
        left.last_end,
        Some(EndCause::ReleasedAll(Reason::DisplayChanged))
    );
    assert!(a_desk.injected().contains(&Injected::ReleaseAll));
    a.shutdown().await;
    b.shutdown().await;
}

/// `Inventory` and `DeskDoc` application is limited per peer (§4.7): a
/// burst of either, written at once, is applied at most once every 100 ms,
/// and the latest frame wins.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inventory_and_doc_bursts_coalesce() {
    const BURST: u64 = 50;
    let (macs, a_desk, _b_desk, desk_view) = raw_fixture().await;
    let (a, b) = (&macs[0], &macs[1]);
    let mut control = Raw::link(b, a.id(), 61).await;
    let turns = |s: &DeskSnapshot| s.peer(&b.id()).map_or(0, |p| p.turns);
    let encode =
        |frame: F| wire::encode(&proto::Frame { f: Some(frame) }, StreamRole::Control).unwrap();
    // At most one turn per 100 ms, and the one that may start a burst.
    let bounded = |turns: u32, took: Duration| u128::from(turns) <= 2 + took.as_millis() / 100;

    // Inventories with ever higher revisions.
    let before = turns(&a_desk.snapshot().await);
    let mut burst = Vec::new();
    for k in 1..=BURST {
        let inventory = muster_desk::Inventory {
            rev: 1_000 + k,
            panels: vec![muster_desk::doc::InventoryPanel {
                uuid: "B-display".into(),
                name: String::new(),
                local: muster_desk::Rect::new(0.0, 0.0, 1000.0 + k as f64, 700.0),
                built_in: false,
            }],
        };
        burst.extend(encode(F::Inventory(wire::inventory_to_wire(&inventory))));
    }
    let sent = Instant::now();
    control.send.write_all(&burst).await.unwrap();
    let applied = until("the last inventory", &a_desk, |s| {
        s.peer(&b.id()).and_then(|p| p.inventory_rev) == Some(1_000 + BURST)
    })
    .await;
    let took = sent.elapsed();
    let count = turns(&applied) - before;
    assert!(
        count >= 1 && bounded(count, took),
        "{count} turns in {took:?}"
    );

    // Documents with ever newer run stamps, which Mac-A adopts because it
    // holds an entry for Mac-B.
    let before = turns(&a_desk.snapshot().await);
    let mut burst = Vec::new();
    for k in 1..=BURST {
        let doc = muster_desk::DeskDoc {
            layout: Stamp::ZERO,
            tiles: Vec::new(),
            applied: Vec::new(),
            run: muster_desk::Run {
                stamp: Stamp {
                    lamport: 1_000 + k,
                    author: b.id(),
                },
                active: true,
                epoch: desk_view.epoch,
                reason: muster_desk::run::RunReason::None,
            },
        };
        burst.extend(encode(F::Doc(wire::doc_to_wire(&doc))));
    }
    let sent = Instant::now();
    control.send.write_all(&burst).await.unwrap();
    let started = Instant::now();
    let (count, took) = loop {
        let lamport = status(a)
            .await
            .doc
            .and_then(|d| d.run)
            .and_then(|r| r.stamp)
            .map(|s| s.lamport);
        if lamport == Some(1_000 + BURST) {
            let count = turns(&a_desk.snapshot().await) - before;
            break (count, sent.elapsed());
        }
        assert!(
            started.elapsed() < PATIENCE,
            "the last document never applied: {lamport:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(
        count >= 1 && bounded(count, took),
        "{count} turns in {took:?}"
    );
    let after = a_desk.snapshot().await;
    assert!(after.run_active);
    assert_eq!(after.epoch, desk_view.epoch);
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// The input adapter (ADR 0017)
// ---------------------------------------------------------------------------

fn one_display(name: &str) -> FakeAdapter {
    FakeAdapter::ready(vec![FakeDisplay::new(
        &format!("{name}-display"),
        1000.0,
        700.0,
    )])
}

/// The desk with the fake adapter on an engine thread of the macOS
/// adapter's kind: the daemon's wiring, without a tap, a posted event or a
/// permission.
#[cfg(target_os = "macos")]
async fn threaded(mac: &Mac, adapter: FakeAdapter) -> DeskHandle {
    mac.start_desk_on_engine_thread(adapter).await
}

/// Off macOS there is no engine thread: the adapter runs in the task.
#[cfg(not(target_os = "macos"))]
async fn threaded(mac: &Mac, adapter: FakeAdapter) -> DeskHandle {
    mac.start_desk(adapter).await
}

/// Waits until this Mac's reasons satisfy `check`.
async fn reasons(mac: &Mac, what: &str, check: impl Fn(&[i32]) -> bool) {
    let started = Instant::now();
    loop {
        let status = status(mac).await;
        if check(&status.reasons) {
            return;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "timed out waiting for {what}: {:?}",
            status.reasons
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// This Mac's adapter is ready and nothing else holds it.
async fn ready(mac: &Mac) {
    reasons(mac, "readiness", <[i32]>::is_empty).await;
}

fn has(reason: v1::DeskReason) -> impl Fn(&[i32]) -> bool {
    move |reasons| reasons.contains(&(reason as i32))
}

/// Mac-A with the fake adapter in its task, Mac-B with `b` on an engine
/// thread, linked, sharing with each other, and Mac-B ready.
async fn pair_with(b_adapter: FakeAdapter) -> (Vec<Mac>, DeskHandle, DeskHandle) {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    share(b, true);
    add(a, b.id(), true).await;
    add(b, a.id(), true).await;
    let a_desk = desk(a, "A").await;
    let b_desk = threaded(b, b_adapter).await;
    paired(&a_desk, a.id(), &b_desk, b.id()).await;
    ready(b).await;
    (macs, a_desk, b_desk)
}

/// The will-sleep hook releases everything injected on this Mac before the
/// sleep is acknowledged, within the hook bound (ADR 0017); nothing is
/// injected after it, the visitor is sent home with `ASLEEP`, and after the
/// wake it may come back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn release_all_before_will_sleep_ack() {
    use muster_platform::session_signals::{Signal, WILL_SLEEP_BOUND};

    let (macs, a_desk, b_desk) = pair_with(one_display("B")).await;
    let (a, b) = (&macs[0], &macs[1]);
    let first = a_desk.enter(b.id()).await.expect("admitted");
    assert!(a_desk.send(vec![key(0x04, true)]).await);
    wait("the key down on Mac-B", || {
        keys(&b_desk.injected()).len() == 1
    })
    .await;

    let took = b_desk.will_sleep().await;
    // The hook has returned, so the acknowledgement would go now: the
    // release is already done.
    let injected = b_desk.injected();
    let down = injected
        .iter()
        .position(|i| matches!(i, Injected::Key { down: true, .. }))
        .unwrap();
    assert!(
        injected[down..].contains(&Injected::ReleaseAll),
        "{injected:?}"
    );
    assert!(took < WILL_SLEEP_BOUND, "{took:?}");

    let home = until("Mac-A sent home", &a_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(home.last_revoke, Some(Reason::Asleep));
    let asleep = until("Mac-B free", &b_desk, |s| s.visitor.is_none()).await;
    assert_eq!(asleep.last_end, Some(EndCause::Revoked(Reason::Asleep)));
    reasons(b, "ASLEEP", has(v1::DeskReason::Asleep)).await;
    assert_eq!(keys(&b_desk.injected()).len(), 1, "nothing after the hook");
    assert!(
        a_desk.enter(b.id()).await.is_err(),
        "an asleep Mac admits nobody"
    );

    b_desk.session(Signal::DidWake);
    ready(b).await;
    let again = a_desk.enter(b.id()).await.expect("admitted after the wake");
    assert!(again > first);
    a.shutdown().await;
    b.shutdown().await;
}

/// The screens, console and lock signals hold this Mac as §5.8 says: the
/// visitor goes home with the reason, and the Mac is available again when
/// the signal clears.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_signals_suspend_the_desk() {
    use muster_platform::session_signals::Signal;

    let (macs, a_desk, b_desk) = pair_with(one_display("B")).await;
    let (a, b) = (&macs[0], &macs[1]);
    a_desk.enter(b.id()).await.expect("admitted");
    b_desk.session(Signal::ScreensDidSleep);
    let home = until("Mac-A sent home", &a_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(home.last_revoke, Some(Reason::ScreensAsleep));
    reasons(b, "SCREENS_ASLEEP", has(v1::DeskReason::ScreensAsleep)).await;
    b_desk.session(Signal::ScreensDidWake);
    ready(b).await;

    b_desk.session(Signal::SessionResignedActive);
    reasons(b, "NOT_ON_CONSOLE", has(v1::DeskReason::NotOnConsole)).await;
    b_desk.session(Signal::SessionBecameActive);
    b_desk.session(Signal::ScreenLocked);
    reasons(b, "LOCKED", |r| r == [v1::DeskReason::Locked as i32]).await;
    b_desk.session(Signal::ScreenUnlocked);
    ready(b).await;
    a_desk.enter(b.id()).await.expect("admitted again");
    a.shutdown().await;
    b.shutdown().await;
}

/// The crash record follows the modifiers injected on this Mac (R144): a
/// visitor's Shift is in `desk.held` while it is down. A record an earlier
/// run left is replayed when the adapter starts: a key the system still
/// reports down and nobody presses gets one up, and the file is emptied.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn crash_record_follows_and_is_replayed() {
    use muster_desk::Modifier;
    use muster_desk::policy::CrashRecord;
    use musterd::desk_testing::HELD_FILE;

    let (macs, a_desk, _b_desk) = pair_with(one_display("B")).await;
    let (a, b) = (&macs[0], &macs[1]);
    let held = b.dir.path().join(HELD_FILE);
    let record = || CrashRecord::decode(&std::fs::read(&held).unwrap_or_default());
    a_desk.enter(b.id()).await.expect("admitted");
    assert!(a_desk.send(vec![key(0xE1, true)]).await);
    wait("Shift in the record", || {
        record().is_some_and(|r| r.modifiers.contains(Modifier::LeftShift))
    })
    .await;
    assert!(a_desk.send(vec![key(0xE1, false)]).await);
    wait("an empty record", || record() == Some(CrashRecord::EMPTY)).await;

    // Mac-B's daemon was killed with Shift down.
    b.stop_desk().await;
    let shifted = CrashRecord {
        modifiers: Modifiers::EMPTY.with(Modifier::LeftShift),
        buttons: 0,
    };
    std::fs::write(&held, shifted.encode()).unwrap();
    let shift = muster_desk::keymap::macos::reverse(Modifier::LeftShift.key_code()).unwrap();
    let b_desk = threaded(b, one_display("B").with_stuck_keys(&[shift])).await;
    wait("the repair", || {
        b_desk
            .injected()
            .contains(&Injected::RepairUp { code: shift })
    })
    .await;
    wait("an empty record", || {
        std::fs::read(&held).is_ok_and(|bytes| bytes.is_empty())
    })
    .await;
    a.shutdown().await;
    b.shutdown().await;
}

/// Locked Use's inhibit fence (R94): the visitor's input is released before
/// the shim refuses posts, and inhibit clears only once the console is
/// relocked and the cover released.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn locked_use_inhibit_releases_then_fences() {
    let (macs, a_desk, b_desk) = pair_with(one_display("B")).await;
    let (a, b) = (&macs[0], &macs[1]);
    a_desk.enter(b.id()).await.expect("admitted");
    assert!(a_desk.send(vec![key(0x04, true)]).await);
    wait("the key down on Mac-B", || {
        keys(&b_desk.injected()).len() == 1
    })
    .await;
    assert!(b_desk.inhibit().await);
    let injected = b_desk.injected();
    let release = injected.iter().position(|i| *i == Injected::ReleaseAll);
    let inhibit = injected.iter().position(|i| *i == Injected::Inhibit(true));
    assert!(
        matches!((release, inhibit), (Some(r), Some(i)) if r < i),
        "{injected:?}"
    );
    assert!(!b_desk.clear_inhibit(true, false).await);
    assert!(!b_desk.clear_inhibit(false, true).await);
    assert!(b_desk.clear_inhibit(true, true).await);
    assert_eq!(b_desk.injected().last(), Some(&Injected::Inhibit(false)));
    a.shutdown().await;
    b.shutdown().await;
}

/// On an engine thread the displays are re-read while the desk is active
/// (R73): a moved display sends the visitor home with `DISPLAY_CHANGED`
/// after its input was released, and no usable display makes the Mac
/// unavailable (R72).
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engine_thread_follows_displays() {
    let (macs, a_desk, b_desk) = pair_with(one_display("B")).await;
    let (a, b) = (&macs[0], &macs[1]);
    a_desk.enter(b.id()).await.expect("admitted");
    assert!(a_desk.send(vec![key(0x04, true)]).await);
    wait("the key down on Mac-B", || {
        keys(&b_desk.injected()).len() == 1
    })
    .await;
    b_desk
        .set_displays(vec![display("B-display", 200.0, 1000.0, 700.0)])
        .await;
    let home = until("Mac-A sent home", &a_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(home.last_revoke, Some(Reason::DisplayChanged));
    assert!(b_desk.injected().contains(&Injected::ReleaseAll));
    b_desk.set_displays(Vec::new()).await;
    reasons(b, "NO_DISPLAYS", has(v1::DeskReason::NoDisplays)).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// An adapter failure destroys the handle and leaves the Mac unavailable,
/// with no restart loop; the owner turning sharing off and on starts it
/// again (R143). An adapter that cannot post is no destination either.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn adapter_failure_waits_for_the_owner() {
    use muster_desk::policy::AdapterFailure;

    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    share(b, true);
    let _a_desk = threaded(a, one_display("A").failing(AdapterFailure::Thread)).await;
    reasons(a, "ADAPTER_DOWN", has(v1::DeskReason::AdapterDown)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    reasons(a, "still ADAPTER_DOWN", has(v1::DeskReason::AdapterDown)).await;

    owner(a, Op::SetEnabled(false)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    owner(a, Op::SetEnabled(true)).await.unwrap();
    ready(a).await;

    // Without Post Event the adapter is ready but posts nothing.
    let _b_desk = threaded(
        b,
        FakeAdapter::down(vec![FakeDisplay::new("B-display", 1000.0, 700.0)]),
    )
    .await;
    reasons(b, "ADAPTER_DOWN", |r| {
        r == [v1::DeskReason::AdapterDown as i32]
    })
    .await;
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// Permissions, updates and Flowbar (ADR 0017)
// ---------------------------------------------------------------------------

/// What an update lease on this Mac answers (ADR 0021): granted, or the
/// error it was refused with.
async fn lease(mac: &Mac, unattended: bool) -> Result<(), String> {
    let client = muster_rpc::Client::new(muster_local::connect(&mac.socket_path()).await.unwrap());
    let mut call = client
        .start(Req::DesktopUpdateLease(v1::DesktopUpdateLeaseRequest {
            unattended,
        }))
        .await
        .unwrap();
    let first = tokio::time::timeout(PATIENCE, call.events.recv())
        .await
        .expect("the lease answers");
    match first {
        Some(v1::event::Ev::DesktopUpdateReady(_)) => {
            call.cancel().await;
            let _ = call.finish().await;
            Ok(())
        }
        Some(other) => panic!("unexpected lease event {other:?}"),
        None => match call.finish().await {
            Err(muster_rpc::Error::Remote {
                code: v1::error::Code::Busy,
                message,
                ..
            }) => Err(message),
            other => panic!("unexpected lease answer {other:?}"),
        },
    }
}

/// Waits until this Mac's unattended update waits for `reason`, or for
/// nothing.
async fn deferred(mac: &Mac, reason: Option<&str>) {
    let started = Instant::now();
    loop {
        let got = lease(mac, true).await.err();
        if got.as_deref() == reason {
            return;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "{}: the update waits for {got:?}, not {reason:?}",
            mac.name
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

const SHARED_WITH_A: &str = "busy: keyboard and mouse are being shared with Mac-A";
const SHARED_WITH_B: &str = "busy: keyboard and mouse are being shared with Mac-B";

/// While Mac-A's input is on Mac-B, an unattended update waits on both
/// Macs, with a reason that names the other Mac (ADR 0017, extending ADR
/// 0021's deferral set), and an attended update is still granted. Once
/// Mac-A is home, neither waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn update_deferred_while_sending_or_occupied() {
    let (macs, a_desk, _b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    deferred(a, None).await;
    deferred(b, None).await;

    a_desk.enter(b.id()).await.expect("admitted");
    assert!(
        a_desk
            .send(vec![motion(center(&desk_view, b.id()), 1.0)])
            .await
    );
    deferred(a, Some(SHARED_WITH_B)).await;
    deferred(b, Some(SHARED_WITH_A)).await;
    lease(a, false)
        .await
        .expect("an attended update is granted on Mac-A");
    lease(b, false)
        .await
        .expect("an attended update is granted on Mac-B");

    a_desk.leave().await;
    deferred(a, None).await;
    deferred(b, None).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// A pointer parked on another Mac stops holding back that Mac's update
/// after five minutes without input: heartbeats keep the admission, not
/// the deferral (desk-and-displays §5.5, A16). The next input holds it
/// again. Mac-A, whose input is still on Mac-B, waits all along.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parked_visitor_stops_deferring_after_idle() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let generation = a_desk.enter(b.id()).await.expect("admitted");
    assert!(
        a_desk
            .send(vec![motion(center(&desk_view, b.id()), 1.0)])
            .await
    );
    deferred(b, Some(SHARED_WITH_A)).await;

    b_desk.idle_visitor(Duration::from_secs(5 * 60)).await;
    deferred(b, None).await;
    assert_eq!(
        b_desk.snapshot().await.visitor,
        Some((a.id(), generation)),
        "the pointer is still parked on Mac-B"
    );
    deferred(a, Some(SHARED_WITH_B)).await;

    assert!(
        a_desk
            .send(vec![motion(center(&desk_view, b.id()), -1.0)])
            .await
    );
    deferred(b, Some(SHARED_WITH_A)).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// Flowbar's running processes, as a test sets them.
#[derive(Default)]
struct Processes(std::sync::Mutex<Vec<RunningProcess>>);

impl Processes {
    fn set(&self, processes: &[&RunningProcess]) {
        *self.0.lock().unwrap() = processes.iter().map(|p| (*p).clone()).collect();
    }
}

impl ProcessLister for Processes {
    fn named(&self, _: &str) -> Vec<RunningProcess> {
        self.0.lock().unwrap().clone()
    }
}

fn process(executable: &str, bundle_id: Option<&str>) -> RunningProcess {
    RunningProcess {
        executable: executable.into(),
        bundle_id: bundle_id.map(str::to_string),
    }
}

/// Flowbar's Universal Control and Muster's desk never run on one Mac (D2;
/// desk-and-displays §14 item 16). While Flowbar's input helper runs,
/// sharing that is on stops and this Mac's input comes home; turning
/// sharing on and Resume are refused with "Disconnect Universal Control in
/// Flowbar", never "quit Flowbar". Flowbar's main app, and a helper of that
/// name in another bundle, change nothing, so after Disconnect in Flowbar,
/// with Flowbar still running, sharing turns on again. No real process is
/// looked at.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flowbar_input_helper_blocks_arm() {
    let (macs, a_desk, _b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let processes = Arc::new(Processes::default());
    a.set_desk_processes(processes.clone());
    let flowbar = process(
        "/Applications/Flowbar.app/Contents/MacOS/Flowbar",
        Some(FLOWBAR_BUNDLE_ID),
    );
    let helper = process(
        "/Applications/Flowbar.app/Contents/MacOS/FlowbarInput",
        Some(FLOWBAR_BUNDLE_ID),
    );
    let elsewhere = process(
        "/Applications/Other.app/Contents/MacOS/FlowbarInput",
        Some("com.example.other"),
    );
    let refused = |answer: Result<v1::DeskStatus, String>| {
        let error = answer.expect_err("refused");
        assert!(
            error.ends_with("Disconnect Universal Control in Flowbar"),
            "{error}"
        );
        assert!(!error.to_lowercase().contains("quit"), "{error}");
    };

    // Flowbar runs with Universal Control disconnected: sharing arms.
    processes.set(&[&flowbar, &elsewhere]);
    owner(a, Op::SetEnabled(false)).await.unwrap();
    owner(a, Op::SetEnabled(true))
        .await
        .expect("Flowbar's app alone does not block sharing");
    a_desk.enter(b.id()).await.expect("admitted");

    // Universal Control connects: sharing stops and Mac-A's input is home.
    processes.set(&[&flowbar, &helper]);
    until("Mac-A home", &a_desk, |s| s.source == SourceView::Home).await;
    let stopped = status(a).await;
    let policy = stopped.policy.unwrap();
    assert!(!policy.enabled && !policy.enabled_by_default);
    assert_eq!(policy.stopped_reason, FLOWBAR_STOPPED_REASON);
    // Not the repeated-interruptions mode, whose action would be refused.
    assert_eq!(stopped.mode, v1::DeskMode::Paused as i32);

    // Arming and Resume are refused; nothing is written.
    refused(owner(a, Op::SetEnabled(true)).await);
    refused(owner(a, Op::Resume(true)).await);
    let kept = status(a).await.policy.unwrap();
    assert!(!kept.enabled);
    assert_eq!(kept.stopped_reason, FLOWBAR_STOPPED_REASON);

    // Disconnect in Flowbar, which keeps running: sharing turns on again.
    processes.set(&[&flowbar]);
    let on = owner(a, Op::SetEnabled(true))
        .await
        .expect("sharing turns on after Disconnect");
    let policy = on.policy.unwrap();
    assert!(policy.enabled && policy.stopped_reason.is_empty());
    a_desk.enter(b.id()).await.expect("admitted again");
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// Sharing on by default (ADR 0017)
// ---------------------------------------------------------------------------

/// Relayed paths allowed, and nothing else: this Mac's owner makes no
/// choice about sharing, which is on by default (ADR 0017).
async fn allow_relay(mac: &Mac) {
    let options = v1::DeskOptions {
        allow_relay: Some(true),
        ..Default::default()
    };
    owner(mac, Op::SetOptions(options)).await.unwrap();
}

/// Two Macs that hold entries for each other, with input, whose owners
/// never chose anything about sharing; Mac-A's guard lists processes with
/// `lister`.
async fn default_pair(lister: Arc<dyn ProcessLister>) -> (Vec<Mac>, DeskHandle, DeskHandle) {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    a.set_desk_processes(lister);
    for (mac, peer) in [(a, b), (b, a)] {
        allow_relay(mac).await;
        add(mac, peer.id(), true).await;
    }
    let a_desk = desk(a, "A").await;
    let b_desk = desk(b, "B").await;
    paired(&a_desk, a.id(), &b_desk, b.id()).await;
    (macs, a_desk, b_desk)
}

/// A Mac whose owner never chose shares by default (ADR 0017,
/// desk-and-displays §13 A1): its status reads on, by default, and its
/// mode is READY, not PAUSED. With no Mac added nothing arms and no
/// pasteboard helper runs, and nothing is written until the owner chooses.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fresh_daemon_shares_by_default() {
    let macs = network(&[("Mac-A", "desktop")]).await;
    let a = &macs[0];
    let board = FakePasteboard::new();
    let a_desk = clip_desk(a, "A", &board).await;
    ready(a).await;
    let shown = status(a).await;
    assert_eq!(shown.mode, v1::DeskMode::Ready as i32, "{shown:#?}");
    let policy = shown.policy.unwrap();
    assert!(policy.enabled && policy.enabled_by_default, "{policy:#?}");
    assert!(policy.stopped_reason.is_empty());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let snapshot = a_desk.snapshot().await;
    assert_eq!(snapshot.capture.armed, None, "{snapshot:#?}");
    assert!(!snapshot.clip.helper, "{snapshot:#?}");
    assert!(!board.running());
    assert_eq!(a.store().policy().unwrap().desk.sharing, None);
    a.shutdown().await;
}

/// An explicit off on a Mac sharing by default is the owner's choice
/// (ADR 0017): it is written, it drops a stop that came by itself, and a
/// restart on the same store keeps it. Turning sharing on again is a
/// choice too, no longer the default.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn explicit_off_survives_restart() {
    let a = network(&[("Mac-A", "desktop")])
        .await
        .into_iter()
        .next()
        .unwrap();
    let _a_desk = desk(&a, "A").await;
    // A stop that came by itself while sharing was on by default.
    {
        let mut policy = a.policy().write().unwrap();
        assert!(policy.desk.stop("interrupted"));
        a.store().set_policy(&policy).unwrap();
    }
    let off = owner(&a, Op::SetEnabled(false)).await.unwrap();
    let policy = off.policy.unwrap();
    assert!(!policy.enabled && !policy.enabled_by_default, "{policy:#?}");
    assert!(policy.stopped_reason.is_empty());
    assert_eq!(off.mode, v1::DeskMode::Paused as i32);
    let stored = a.store().policy().unwrap().desk;
    assert_eq!((stored.sharing, stored.stopped_reason), (Some(false), None));

    let a = restart(a).await;
    let _a_desk = desk(&a, "A").await;
    let shown = status(&a).await;
    let policy = shown.policy.unwrap();
    assert!(!policy.enabled && !policy.enabled_by_default, "{policy:#?}");
    assert_eq!(shown.mode, v1::DeskMode::Paused as i32);

    let on = owner(&a, Op::SetEnabled(true)).await.unwrap();
    let policy = on.policy.unwrap();
    assert!(policy.enabled && !policy.enabled_by_default, "{policy:#?}");
    assert_eq!(a.store().policy().unwrap().desk.sharing, Some(true));
    a.shutdown().await;
}

/// Sharing on by default arms once both Macs hold entries for each other,
/// with no command run. The third interruption within 60 s stops it as it
/// stops an owner's on (R87): sticky and stored, the default kept, until
/// the owner turns sharing on, which is a choice from then on (ADR 0017).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_stop_is_sticky_with_default_sharing() {
    let (macs, a_desk, _b_desk) = default_pair(Arc::new(Processes::default())).await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    for kind in [EscapeKind::Watchdog, EscapeKind::Overflow] {
        a_desk.capture(escape(kind)).await;
        armed(&a_desk).await;
    }
    a_desk
        .capture(escape(EscapeKind::TapDisabled { by_user: false }))
        .await;
    let off = status(a).await;
    let policy = off.policy.unwrap();
    assert!(!policy.enabled && policy.enabled_by_default, "{policy:#?}");
    assert_eq!(policy.stopped_reason, "interrupted");
    assert_eq!(off.mode, v1::DeskMode::Interrupted as i32);
    disarmed(&a_desk).await;
    // Nothing turns it on again by itself, a guard round included.
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert!(!status(a).await.policy.unwrap().enabled);
    let stored = a.store().policy().unwrap().desk;
    assert_eq!(stored.sharing, None);
    assert_eq!(stored.stopped_reason.as_deref(), Some("interrupted"));

    let on = owner(a, Op::SetEnabled(true)).await.unwrap();
    let policy = on.policy.unwrap();
    assert!(policy.enabled && !policy.enabled_by_default, "{policy:#?}");
    armed(&a_desk).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// While its owner never chose, Flowbar's Universal Control holds this
/// Mac's sharing off instead of stopping it (ADR 0017): the guard sees the
/// helper within a round, the capture disarms, and the status reads off
/// with `stopped_reason` "flowbar" while nothing is written. Turning
/// sharing on is refused meanwhile. Once Universal Control is disconnected
/// sharing is on again by itself, still the default.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flowbar_holds_default_sharing_until_it_ends() {
    let processes = Arc::new(Processes::default());
    let (macs, a_desk, _b_desk) = default_pair(processes.clone()).await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;

    processes.set(&[&process(
        "/Applications/Flowbar.app/Contents/MacOS/FlowbarInput",
        Some(FLOWBAR_BUNDLE_ID),
    )]);
    disarmed(&a_desk).await;
    let held = status(a).await;
    let policy = held.policy.unwrap();
    assert!(!policy.enabled && policy.enabled_by_default, "{policy:#?}");
    assert_eq!(policy.stopped_reason, FLOWBAR_STOPPED_REASON);
    assert_eq!(held.mode, v1::DeskMode::Paused as i32);
    let stored = a.store().policy().unwrap().desk;
    assert_eq!((stored.sharing, stored.stopped_reason), (None, None));
    let refused = owner(a, Op::SetEnabled(true))
        .await
        .expect_err("refused while Universal Control is connected");
    assert!(
        refused.ends_with("Disconnect Universal Control in Flowbar"),
        "{refused}"
    );

    processes.set(&[]);
    armed(&a_desk).await;
    let policy = status(a).await.policy.unwrap();
    assert!(policy.enabled && policy.enabled_by_default, "{policy:#?}");
    assert!(policy.stopped_reason.is_empty());
    a.shutdown().await;
    b.shutdown().await;
}

/// Flowbar's processes on a Mac where Flowbar is not installed: how often
/// they were listed, and how often the guard asked whether it is.
#[derive(Default)]
struct Uninstalled {
    listed: Counted,
    looked_up: std::sync::atomic::AtomicUsize,
}

impl ProcessLister for Uninstalled {
    fn named(&self, name: &str) -> Vec<RunningProcess> {
        self.listed.named(name)
    }

    fn installed(&self, _: &str) -> bool {
        self.looked_up
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        false
    }
}

/// With sharing on by default on every Mac, the guard lists processes
/// every 2 s only where Flowbar is installed (ADR 0017): on a Mac without
/// it the guard only asks, and lists nothing; where it is installed it
/// lists them as soon as the desk service starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flowbar_guard_lists_only_with_flowbar_installed() {
    let macs = network(&[("Mac-A", "desktop")]).await;
    let a = &macs[0];
    let uninstalled = Arc::new(Uninstalled::default());
    a.set_desk_processes(uninstalled.clone());
    let _a_desk = desk(a, "A").await;
    ready(a).await;
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(uninstalled.listed.calls(), 0, "listed without Flowbar");
    assert!(
        uninstalled
            .looked_up
            .load(std::sync::atomic::Ordering::SeqCst)
            >= 1
    );

    a.stop_desk().await;
    let installed = Arc::new(Counted::default());
    a.set_desk_processes(installed.clone());
    let _a_desk = desk(a, "A").await;
    wait("the guard's first look", || installed.calls() >= 1).await;
    a.shutdown().await;
}

/// Where Flowbar is not installed, every arm still looks for its Universal
/// Control (ADR 0017): one that finds it holds sharing on by default off,
/// and the guard watches that hold until the helper ends. While the helper
/// runs, the guard's own rounds keep the hold, with no gap in which a
/// visitor could be let in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flowbar_hold_found_by_an_arm_ends_with_the_helper() {
    let lister = Arc::new(Uninstalled::default());
    let (macs, a_desk, _b_desk) = default_pair(lister.clone()).await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    let listed = lister.listed.calls();
    assert!(listed >= 1, "the arm lists the processes");

    lister.listed.processes.set(&[&process(
        "/Applications/Flowbar.app/Contents/MacOS/FlowbarInput",
        Some(FLOWBAR_BUNDLE_ID),
    )]);
    a_desk.capture(escape(EscapeKind::Watchdog)).await;
    let started = Instant::now();
    let policy = loop {
        let policy = status(a).await.policy.unwrap();
        if !policy.enabled {
            break policy;
        }
        assert!(started.elapsed() < PATIENCE, "sharing never held");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(policy.enabled_by_default, "{policy:#?}");
    assert_eq!(policy.stopped_reason, FLOWBAR_STOPPED_REASON);
    assert!(lister.listed.calls() > listed, "the re-arm listed them");
    disarmed(&a_desk).await;

    // The guard watches the hold itself. For longer than one of its 2 s
    // rounds the hold stays and the capture stays disarmed; meanwhile the
    // processes are listed again, and only the guard lists them while
    // sharing is held off (an arm needs sharing on).
    let listed = lister.listed.calls();
    let held = |policy: &v1::DeskPolicy| {
        !policy.enabled
            && policy.enabled_by_default
            && policy.stopped_reason == FLOWBAR_STOPPED_REASON
    };
    let watched = Instant::now();
    while watched.elapsed() < Duration::from_millis(2_500) {
        let policy = status(a).await.policy.unwrap();
        assert!(held(&policy), "{policy:#?}");
        let snapshot = a_desk.snapshot().await;
        assert_eq!(snapshot.capture.armed, None, "{snapshot:#?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    wait("the guard's look", || lister.listed.calls() > listed).await;
    let policy = status(a).await.policy.unwrap();
    assert!(held(&policy), "{policy:#?}");

    lister.listed.processes.set(&[]);
    armed(&a_desk).await;
    let policy = status(a).await.policy.unwrap();
    assert!(policy.enabled && policy.enabled_by_default, "{policy:#?}");
    a.shutdown().await;
    b.shutdown().await;
}

/// Flowbar's processes on a Mac where Flowbar is not installed, whose
/// first lookup of the install waits until the test lets it answer.
#[derive(Default)]
struct SlowLookup {
    listed: Counted,
    asking: std::sync::atomic::AtomicBool,
    answer: std::sync::atomic::AtomicBool,
    answered: std::sync::atomic::AtomicBool,
}

impl ProcessLister for SlowLookup {
    fn named(&self, name: &str) -> Vec<RunningProcess> {
        self.listed.named(name)
    }

    fn installed(&self, _: &str) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        if !self.asking.swap(true, SeqCst) {
            let asked = Instant::now();
            while !self.answer.load(SeqCst) && asked.elapsed() < PATIENCE {
                std::thread::sleep(Duration::from_millis(10));
            }
            self.answered.store(true, SeqCst);
        }
        false
    }
}

/// A guard round that did not look at the processes never ends a hold an
/// arm set meanwhile (ADR 0017). Here the round is still asking whether
/// Flowbar is installed, on a Mac where it is not, when a re-arm finds
/// Universal Control and holds sharing on by default off. The hold
/// outlasts that round, and the guard then watches it until the helper
/// ends. A new lister is asked afresh, not answered from the last one's
/// lookup.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flowbar_hold_outlasts_a_guard_round_that_did_not_look() {
    use std::sync::atomic::Ordering::SeqCst;

    let (macs, a_desk, _b_desk) = default_pair(Arc::new(Uninstalled::default())).await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    // A new lister: the guard's next round asks it whether Flowbar is
    // installed, and waits for the answer.
    let lister = Arc::new(SlowLookup::default());
    a.set_desk_processes(lister.clone());
    wait("the guard's lookup", || lister.asking.load(SeqCst)).await;

    // Meanwhile Universal Control connects, and a re-arm finds it and
    // holds sharing off.
    lister.listed.processes.set(&[&process(
        "/Applications/Flowbar.app/Contents/MacOS/FlowbarInput",
        Some(FLOWBAR_BUNDLE_ID),
    )]);
    a_desk.capture(escape(EscapeKind::Watchdog)).await;
    let held = |policy: &v1::DeskPolicy| {
        !policy.enabled
            && policy.enabled_by_default
            && policy.stopped_reason == FLOWBAR_STOPPED_REASON
    };
    let started = Instant::now();
    while !held(&status(a).await.policy.unwrap()) {
        assert!(started.elapsed() < PATIENCE, "sharing never held");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // The round ends without looking at the processes; the hold stays.
    lister.answer.store(true, SeqCst);
    wait("the lookup's answer", || lister.answered.load(SeqCst)).await;
    let watched = Instant::now();
    while watched.elapsed() < Duration::from_millis(1_000) {
        let policy = status(a).await.policy.unwrap();
        assert!(held(&policy), "{policy:#?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    disarmed(&a_desk).await;

    lister.listed.processes.set(&[]);
    armed(&a_desk).await;
    let policy = status(a).await.policy.unwrap();
    assert!(policy.enabled && policy.enabled_by_default, "{policy:#?}");
    a.shutdown().await;
    b.shutdown().await;
}

/// A Flowbar hold lasts only while a desk service watches it (ADR 0017):
/// once the service stops, this Mac reads on by default again, with mode
/// OFF, and the next service's guard looks again at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flowbar_hold_ends_with_the_desk_service() {
    let processes = Arc::new(Processes::default());
    let (macs, a_desk, _b_desk) = default_pair(processes.clone()).await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    processes.set(&[&process(
        "/Applications/Flowbar.app/Contents/MacOS/FlowbarInput",
        Some(FLOWBAR_BUNDLE_ID),
    )]);
    disarmed(&a_desk).await;
    let policy = status(a).await.policy.unwrap();
    assert!(!policy.enabled && policy.enabled_by_default, "{policy:#?}");
    assert_eq!(policy.stopped_reason, FLOWBAR_STOPPED_REASON);

    a.stop_desk().await;
    let off = status(a).await;
    assert_eq!(off.mode, v1::DeskMode::Off as i32, "{off:#?}");
    let policy = off.policy.unwrap();
    assert!(policy.enabled && policy.enabled_by_default, "{policy:#?}");
    assert!(policy.stopped_reason.is_empty(), "{policy:#?}");

    let _a_desk = desk(a, "A").await;
    let started = Instant::now();
    let policy = loop {
        let policy = status(a).await.policy.unwrap();
        if !policy.enabled {
            break policy;
        }
        assert!(started.elapsed() < PATIENCE, "the next guard never held");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(policy.enabled_by_default, "{policy:#?}");
    assert_eq!(policy.stopped_reason, FLOWBAR_STOPPED_REASON);
    a.shutdown().await;
    b.shutdown().await;
}

/// The input permissions musterd reads for itself (R102-R105):
/// `DeskStatus` carries them as read, with no restart needed while nothing
/// changed since the adapter measured them; `DeviceState` shows Input
/// Monitoring and Post Event on macOS. The owner's request answers with the
/// values read again, an unknown permission is refused, and without a desk
/// service there is nothing to read or ask.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn input_permissions_reported_and_requested() {
    let macs = network(&[("Mac-A", "desktop")]).await;
    let a = &macs[0];
    share(a, true);
    let _a_desk = threaded(a, one_display("A")).await;
    ready(a).await;
    let granted = v1::DeskAccess::Granted as i32;
    let all_granted = v1::DeskPermissions {
        accessibility: granted,
        input_monitoring: granted,
        listen_event: granted,
        post_event: granted,
        restart_required: false,
        holder_path: std::env::current_exe().unwrap().display().to_string(),
    };
    let started = Instant::now();
    loop {
        let read = status(a).await.permissions;
        if read.as_ref() == Some(&all_granted) {
            break;
        }
        assert!(started.elapsed() < PATIENCE, "permissions {read:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let client = muster_rpc::Client::new(muster_local::connect(&a.socket_path()).await.unwrap());
    let state = match client
        .call(Req::DeviceInfo(v1::DeviceInfoRequest {}))
        .await
        .unwrap()
    {
        v1::response::Resp::DeviceInfo(info) => info.state.unwrap(),
        other => panic!("{other:?}"),
    };
    let shown = if cfg!(target_os = "macos") {
        "granted"
    } else {
        ""
    };
    assert_eq!(state.input_monitoring, shown);
    assert_eq!(state.post_event, shown);

    let asked = owner(a, Op::RequestPermission(1))
        .await
        .expect("Input Monitoring requested");
    assert_eq!(asked.permissions, Some(all_granted));
    let unknown = owner(a, Op::RequestPermission(9)).await.unwrap_err();
    assert!(unknown.contains("Invalid"), "{unknown}");
    let answer = client
        .call(Req::DeviceRequestInputMonitoring(
            v1::DeviceRequestInputMonitoringRequest {},
        ))
        .await;
    if cfg!(target_os = "macos") {
        match answer {
            Ok(v1::response::Resp::DeviceInfo(info)) => {
                assert_eq!(info.state.unwrap().input_monitoring, "granted")
            }
            other => panic!("{other:?}"),
        }
    } else {
        assert!(answer.is_err());
    }

    a.stop_desk().await;
    assert_eq!(status(a).await.permissions, None);
    assert!(owner(a, Op::RequestPermission(1)).await.is_err());
    a.shutdown().await;
}

// ---------------------------------------------------------------------------
// This Mac's capture (ADR 0017, S9 part 3)
// ---------------------------------------------------------------------------

/// An event the source engine emits for `target`, with its own stream's
/// stamps: the desk engine replaces them with the admission's.
fn captured(target: DeviceId, body: DeskBody) -> Outgoing {
    Outgoing::Input {
        target,
        event: DeskEvent {
            epoch: Epoch([0xee; 16]),
            generation: 9_999,
            sequence: 4_242,
            t_source: SourceTime(1_000_000),
            body,
        },
    }
}

/// The source engine left `target`: it moved on, came home, was disarmed,
/// or answered a recall.
fn released(target: DeviceId) -> Outgoing {
    Outgoing::Release {
        target,
        event: DeskEvent {
            epoch: Epoch::default(),
            generation: 0,
            sequence: 0,
            t_source: SourceTime(0),
            body: DeskBody::ReleaseAll,
        },
    }
}

fn escape(kind: EscapeKind) -> Outgoing {
    Outgoing::Escape(Escape {
        kind,
        resumes: true,
    })
}

/// This Mac's capture is armed, with a view given to the adapter.
async fn armed(desk: &DeskHandle) -> DeskSnapshot {
    until("the capture armed", desk, |s| {
        s.capture.armed.is_some() && s.capture.view.is_some()
    })
    .await
}

async fn disarmed(desk: &DeskHandle) -> DeskSnapshot {
    until("the capture disarmed", desk, |s| s.capture.armed.is_none()).await
}

/// This Mac's crossing is on `target`; its generation.
async fn sending(desk: &DeskHandle, target: DeviceId) -> u64 {
    let snapshot = until(
        "the crossing admitted",
        desk,
        |s| matches!(s.source, SourceView::Sending { target: on, .. } if on == target),
    )
    .await;
    match snapshot.source {
        SourceView::Sending { generation, .. } => generation,
        _ => unreachable!(),
    }
}

/// `device` is a wall in this Mac's view.
fn walled(snapshot: &DeskSnapshot, device: DeviceId) -> bool {
    snapshot
        .capture
        .view
        .as_ref()
        .is_some_and(|v| v.walls.contains(&device))
}

/// `device` is a destination in this Mac's view.
fn open(snapshot: &DeskSnapshot, device: DeviceId) -> bool {
    snapshot.capture.view.as_ref().is_some_and(|v| {
        !v.walls.contains(&device) && v.member(&device).is_some_and(|m| m.available())
    })
}

/// The virtual key Mac-B injects for HID usage `usage`.
fn vk(usage: u16) -> u16 {
    muster_desk::keymap::macos::reverse(KeyCode::new(muster_desk::keymap::PAGE_KEYBOARD, usage))
        .unwrap()
}

async fn three() -> (Vec<Mac>, [DeskHandle; 3], DeskSnapshot) {
    let macs = network(&[
        ("Mac-A", "desktop"),
        ("Mac-B", "desktop"),
        ("Mac-C", "desktop"),
    ])
    .await;
    let (a, b, c) = (&macs[0], &macs[1], &macs[2]);
    mesh(&[a, b, c]).await;
    let desks = [desk(a, "A").await, desk(b, "B").await, desk(c, "C").await];
    let view = converge(
        "three Macs",
        &[
            (&desks[0], a.id()),
            (&desks[1], b.id()),
            (&desks[2], c.id()),
        ],
        |s| s.panels.len() == 3,
    )
    .await;
    (macs, desks, view)
}

/// The first captured event for another Mac sends its `Enter` and waits
/// at the edge with the events that follow; the `Admit` flushes them in
/// order under the target's generation, sequences from 1 and the run's
/// epoch, whatever the source engine stamped them with (§5.4, bridge 4.1,
/// 4.3). Later events go straight out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_first_output_enters_and_admit_flushes_restamped() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    b_desk.delay_admits(Duration::from_millis(150)).await;
    a_desk
        .capture_all(vec![
            captured(b.id(), motion(into(&desk_view, b.id(), 25.0, 30.0), 5.0)),
            captured(b.id(), key(0x04, true)),
            captured(b.id(), key(0x04, false)),
        ])
        .await;
    assert_eq!(a_desk.snapshot().await.source, SourceView::Entering(b.id()));
    let generation = sending(&a_desk, b.id()).await;
    until("Mac-B admitted Mac-A", &b_desk, |s| {
        s.visitor == Some((a.id(), generation))
    })
    .await;
    wait("the flushed keys", || {
        keys(&b_desk.injected()) == [(vk(0x04), true), (vk(0x04), false)]
    })
    .await;
    let injected = b_desk.injected();
    let moved = injected
        .iter()
        .position(|i| matches!(i, Injected::Motion { x, y } if (x - 25.0).abs() < 0.01 && (y - 30.0).abs() < 0.01));
    let typed = injected
        .iter()
        .position(|i| matches!(i, Injected::Key { .. }));
    assert!(moved.is_some() && moved < typed, "{injected:?}");
    let on_b = status(b).await;
    assert_eq!(
        drops(&link(&on_b, a.id(), true), v1::DeskDropBucket::InputRefused),
        0
    );

    a_desk.capture(captured(b.id(), key(0x05, true))).await;
    wait("the next key", || keys(&b_desk.injected()).len() == 3).await;
    assert_eq!(
        a_desk.snapshot().await.source,
        SourceView::Sending {
            target: b.id(),
            generation
        }
    );
    a.shutdown().await;
    b.shutdown().await;
}

/// A refused `Enter` recalls the source engine and walls the target for a
/// while (bridge 4.10, 3.4); the wall lifts once the target is free and
/// its hold is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_refusal_recalls_and_walls_target() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    // Mac-B's own mouse moves: its seat is busy for 1.5 s.
    b_desk.local_input().await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    let refused = until("Mac-A refused", &a_desk, |s| {
        s.capture
            .recalls
            .contains(&(b.id(), ReleaseTrigger::TakenBack))
    })
    .await;
    assert_eq!(refused.source, SourceView::Home);
    assert!(walled(&refused, b.id()), "{refused:#?}");
    assert_eq!(b_desk.snapshot().await.visitor, None);
    until("Mac-B open again", &a_desk, |s| open(s, b.id())).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// An `Enter` left unanswered past its timeout counts as a refusal: Home,
/// the source engine recalled with `PEER_LOST`, the target a wall; the
/// late `Admit` is answered with `ReleaseAll` + `Leave`, which frees the
/// target's seat (§4.6, bridge 4.10).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_enter_timeout_recalls_and_holds() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    b_desk.delay_admits(Duration::from_millis(800)).await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    let timed_out = until("the Enter timed out", &a_desk, |s| {
        s.capture
            .recalls
            .contains(&(b.id(), ReleaseTrigger::PeerLost))
    })
    .await;
    assert_eq!(timed_out.source, SourceView::Home);
    assert!(walled(&timed_out, b.id()), "{timed_out:#?}");
    let freed = until("Mac-B's seat to free", &b_desk, |s| {
        s.visitor.is_none() && s.last_end.is_some()
    })
    .await;
    assert!(
        matches!(
            freed.last_end,
            Some(EndCause::ReleasedAll(_) | EndCause::Left(_))
        ),
        "{freed:#?}"
    );
    assert!(keys(&b_desk.injected()).is_empty());
    until("Mac-B open again", &a_desk, |s| open(s, b.id())).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// Crossing from one Mac to the next leaves the first with `ReleaseAll` +
/// `Leave` and enters the next (§5.4 row 5), whether or not the source
/// engine's `Release` came first (bridge 4.5, 4.6).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_cross_to_next_target_leaves_then_enters() {
    let (macs, [a_desk, b_desk, c_desk], desk_view) = three().await;
    let (a, b, c) = (&macs[0], &macs[1], &macs[2]);
    until("Mac-B and Mac-C open", &a_desk, |s| {
        s.capture.armed.is_some() && open(s, b.id()) && open(s, c.id())
    })
    .await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    let on_b = sending(&a_desk, b.id()).await;

    // No `Release` first: the event for Mac-C stands for one.
    a_desk
        .capture(captured(c.id(), motion(center(&desk_view, c.id()), 5.0)))
        .await;
    let on_c = sending(&a_desk, c.id()).await;
    let left = until("Mac-B free", &b_desk, |s| s.visitor.is_none()).await;
    assert_eq!(left.last_end, Some(EndCause::ReleasedAll(Reason::None)));
    until("Mac-A on Mac-C", &c_desk, |s| {
        s.visitor == Some((a.id(), on_c))
    })
    .await;

    // With the `Release`: Mac-C is left, Mac-B entered under a new
    // generation.
    a_desk
        .capture_all(vec![
            released(c.id()),
            captured(b.id(), motion(center(&desk_view, b.id()), -5.0)),
        ])
        .await;
    let again = sending(&a_desk, b.id()).await;
    assert!(again > on_b, "{again} {on_b}");
    let left = until("Mac-C free", &c_desk, |s| s.visitor.is_none()).await;
    assert_eq!(left.last_end, Some(EndCause::ReleasedAll(Reason::None)));
    assert!(a_desk.snapshot().await.capture.recalls.is_empty());
    for mac in &macs {
        mac.shutdown().await;
    }
}

/// The source engine coming home sends `ReleaseAll` + `Leave` (§5.4 row
/// 6, R96): what Mac-A held on Mac-B is released and its seat is free.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_return_home_sends_release_all_and_leave() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    a_desk
        .capture_all(vec![
            captured(b.id(), motion(center(&desk_view, b.id()), 5.0)),
            captured(b.id(), key(0x04, true)),
        ])
        .await;
    sending(&a_desk, b.id()).await;
    wait("the key down", || {
        keys(&b_desk.injected()) == [(vk(0x04), true)]
    })
    .await;

    a_desk.capture(released(b.id())).await;
    let home = a_desk.snapshot().await;
    assert_eq!(home.source, SourceView::Home);
    assert!(home.capture.recalls.is_empty());
    let freed = until("Mac-B free", &b_desk, |s| s.visitor.is_none()).await;
    assert_eq!(freed.last_end, Some(EndCause::ReleasedAll(Reason::None)));
    assert!(b_desk.injected().contains(&Injected::ReleaseAll));
    a.shutdown().await;
    b.shutdown().await;
}

/// After a recall, the source engine's outputs for that Mac are dropped,
/// never buffered, until it is seen leaving it (bridge 4.7).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_outputs_after_refusal_are_dropped_until_recalled() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    b_desk.local_input().await;
    let at = center(&desk_view, b.id());
    a_desk.capture(captured(b.id(), motion(at, 5.0))).await;
    let refused = until("Mac-A refused", &a_desk, |s| !s.capture.recalls.is_empty()).await;
    assert_eq!(refused.source, SourceView::Home);

    a_desk
        .capture_all(vec![
            captured(b.id(), motion(at, 1.0)),
            captured(b.id(), key(0x04, true)),
        ])
        .await;
    let dropped = a_desk.snapshot().await;
    assert_eq!(dropped.source, SourceView::Home);
    assert_eq!(dropped.capture.dropped, refused.capture.dropped + 2);

    // The source engine answers the recall; once Mac-B is free again, the
    // next push crosses.
    tokio::time::sleep(Duration::from_millis(1600)).await;
    a_desk.capture(released(b.id())).await;
    a_desk.capture(captured(b.id(), motion(at, 1.0))).await;
    let generation = sending(&a_desk, b.id()).await;
    until("Mac-A on Mac-B", &b_desk, |s| {
        s.visitor == Some((a.id(), generation))
    })
    .await;
    assert!(keys(&b_desk.injected()).is_empty());
    a.shutdown().await;
    b.shutdown().await;
}

/// Locks Mac-A and waits until its capture re-armed as a pointer source
/// (R93).
async fn locked_source(a_desk: &DeskHandle, a: DeviceId) {
    use muster_platform::session_signals::Signal;

    a_desk.session(Signal::ScreenLocked);
    until("Mac-A armed as a pointer source", a_desk, |s| {
        s.capture.armed.is_some()
            && s.capture
                .view
                .as_ref()
                .is_some_and(|v| v.pointer_source(&a))
    })
    .await;
}

/// A locked Mac's crossing is admitted pointer-only: it points, the target
/// is a cursor target while it does, and only plain motion goes out; a key
/// would have been a violation on the target (R92, R93, bridge 4.3).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_pointer_only_admit_points_with_motion_only() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    locked_source(&a_desk, a.id()).await;
    a_desk
        .capture_all(vec![
            captured(b.id(), motion(into(&desk_view, b.id(), 25.0, 30.0), 5.0)),
            captured(b.id(), key(0x04, true)),
        ])
        .await;
    let pointing = until("Mac-A pointing on Mac-B", &a_desk, |s| {
        matches!(s.source, SourceView::Pointing { target, .. } if target == b.id())
            && s.capture
                .view
                .as_ref()
                .is_some_and(|v| v.cursor_target(&b.id()))
    })
    .await;
    let SourceView::Pointing { generation, .. } = pointing.source else {
        unreachable!()
    };
    assert_eq!(pointing.capture.dropped, 1);

    a_desk
        .capture_all(vec![
            captured(b.id(), key(0x05, true)),
            captured(b.id(), motion(into(&desk_view, b.id(), 40.0, 50.0), 1.0)),
        ])
        .await;
    assert_eq!(a_desk.snapshot().await.capture.dropped, 2);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let on_b = b_desk.snapshot().await;
    assert_eq!(on_b.visitor, Some((a.id(), generation)), "{on_b:#?}");
    assert!(keys(&b_desk.injected()).is_empty());
    assert_eq!(status(b).await.mode, v1::DeskMode::ReceivingPointer as i32);
    a.shutdown().await;
    b.shutdown().await;
}

/// A captured burst that overflows the events waiting at the edge (R32)
/// sends Mac-A home with `OVERLOADED` and recalls the source engine; the
/// late `Admit` frees the target's seat, and nothing reached it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_overflow_while_entering_goes_home_overloaded() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    b_desk.delay_admits(Duration::from_millis(250)).await;
    let mut outputs = vec![captured(b.id(), motion(center(&desk_view, b.id()), 5.0))];
    outputs.extend((0..300).map(|n| captured(b.id(), key(0x04, n % 2 == 0))));
    a_desk.capture_all(outputs).await;
    let home = a_desk.snapshot().await;
    assert_eq!(home.source, SourceView::Home);
    assert_eq!(
        home.capture.recalls,
        [(b.id(), ReleaseTrigger::StreamReset)]
    );
    assert!(home.capture.dropped > 0, "{home:#?}");
    let on_a = status(a).await;
    assert_eq!(
        drops(
            &link(&on_a, b.id(), false),
            v1::DeskDropBucket::InputOverloaded
        ),
        1
    );
    until("Mac-B's seat to free", &b_desk, |s| {
        s.visitor.is_none() && s.last_end.is_some()
    })
    .await;
    assert!(keys(&b_desk.injected()).is_empty());
    a.shutdown().await;
    b.shutdown().await;
}

/// Macs a crossing cannot enter are walls, solid edges: one whose seat
/// another Mac holds or its own person uses (§5.2), one a Remote viewer
/// controls (menu-bar-ui §4.2). A Mac whose sharing is off is offline and
/// skipped instead (§5.8, R91).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_busy_and_remote_controlled_are_walls_paused_is_offline() {
    let (macs, [a_desk, b_desk, c_desk], _) = three().await;
    let (b, c) = (&macs[1], &macs[2]);
    until("Mac-B and Mac-C open", &a_desk, |s| {
        s.capture.armed.is_some() && open(s, b.id()) && open(s, c.id())
    })
    .await;

    // Mac-C's pointer is on Mac-B.
    c_desk.enter(b.id()).await.expect("admitted");
    until("Mac-B a wall", &a_desk, |s| walled(s, b.id())).await;
    c_desk.leave().await;
    until("Mac-B open", &a_desk, |s| open(s, b.id())).await;
    // Mac-B's own person uses it.
    b_desk.local_input().await;
    until("Mac-B a wall", &a_desk, |s| walled(s, b.id())).await;
    until("Mac-B open", &a_desk, |s| open(s, b.id())).await;

    // A Remote viewer controls Mac-C.
    c_desk.remote_host(true).await;
    until("Mac-C a wall", &a_desk, |s| walled(s, c.id())).await;
    c_desk.remote_host(false).await;
    until("Mac-C open", &a_desk, |s| open(s, c.id())).await;

    // Mac-C's owner turns sharing off: offline, not a wall.
    share(c, false);
    let paused = until("Mac-C offline", &a_desk, |s| {
        s.capture.view.as_ref().is_some_and(|v| {
            v.member(&c.id())
                .is_some_and(|m| !m.available() && m.connected)
        })
    })
    .await;
    assert!(!walled(&paused, c.id()), "{paused:#?}");
    assert!(open(&paused, b.id()));
    for mac in &macs {
        mac.shutdown().await;
    }
}

/// The view keeps the layout the crossing entered under while it lasts
/// and takes the latest once home (§5.10, bridge 3.3); the next crossing
/// enters under it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_layout_pinned_while_sending() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    let first = sending(&a_desk, b.id()).await;
    let entered_under = desk_view.layout;

    // Mac-A's owner swaps the two displays.
    let a_x = desk_view
        .panels
        .iter()
        .find(|p| p.device == a.id())
        .unwrap()
        .frame
        .x;
    let b_x = desk_view
        .panels
        .iter()
        .find(|p| p.device == b.id())
        .unwrap()
        .frame
        .x;
    owner(
        a,
        Op::ApplyLayout(v1::DeskLayoutApply {
            tiles: vec![
                tile(a.id(), "A-display", b_x, 1000.0, 700.0),
                tile(b.id(), "B-display", a_x, 1000.0, 700.0),
            ],
            base: Some(stamp(&entered_under)),
            force: false,
        }),
    )
    .await
    .expect("the layout applies");
    let applied = until("the applied layout", &b_desk, |s| {
        s.layout.lamport > entered_under.lamport
    })
    .await;
    let pinned = until("the applied layout on Mac-A", &a_desk, |s| {
        s.layout == applied.layout
    })
    .await;
    assert_eq!(
        pinned.capture.view.as_ref().map(|v| v.stamp),
        Some(entered_under)
    );
    assert_eq!(
        pinned.source,
        SourceView::Sending {
            target: b.id(),
            generation: first
        }
    );

    // Home: the view takes the applied layout, and the next crossing
    // enters under it.
    a_desk.capture(released(b.id())).await;
    until("the view re-pinned", &a_desk, |s| {
        s.capture.view.as_ref().map(|v| v.stamp) == Some(applied.layout)
    })
    .await;
    a_desk
        .capture(captured(b.id(), motion(center(&applied, b.id()), 5.0)))
        .await;
    let next = sending(&a_desk, b.id()).await;
    assert!(next > first);
    a.shutdown().await;
    b.shutdown().await;
}

/// The release chord on this Mac (R88-R90): the run stops on every Mac,
/// this Mac's crossing comes home and its capture disarms; nothing resumes
/// by itself, and Resume arms it again under a new epoch.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_chord_escape_stops_run() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let before = armed(&a_desk).await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    sending(&a_desk, b.id()).await;

    a_desk.capture(escape(EscapeKind::Chord(0))).await;
    until("Mac-A stopped", &a_desk, |s| {
        !s.run_active && s.source == SourceView::Home && s.capture.armed.is_none()
    })
    .await;
    until("Mac-B stopped and free", &b_desk, |s| {
        !s.run_active && s.visitor.is_none()
    })
    .await;
    assert_eq!(status(a).await.mode, v1::DeskMode::Stopped as i32);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(a_desk.snapshot().await.capture.armed, None);

    assert!(a_desk.resume().await);
    let resumed = armed(&a_desk).await;
    assert_ne!(resumed.capture.armed, before.capture.armed);
    assert_eq!(resumed.capture.armed, Some(resumed.epoch));
    a.shutdown().await;
    b.shutdown().await;
}

/// Input capture that stops by itself pauses the desk, which re-arms;
/// the third time within 60 s turns sharing off with `stopped_reason`
/// "interrupted" (R87, §5.9), until the owner turns it on again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_third_interruption_in_60s_turns_sharing_off_interrupted() {
    let (macs, a_desk, _b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    for kind in [EscapeKind::Watchdog, EscapeKind::Overflow] {
        a_desk.capture(escape(kind)).await;
        armed(&a_desk).await;
        assert!(status(a).await.policy.unwrap().enabled);
    }
    a_desk
        .capture(escape(EscapeKind::TapDisabled { by_user: false }))
        .await;
    let off = status(a).await;
    let policy = off.policy.unwrap();
    assert!(!policy.enabled);
    assert_eq!(policy.stopped_reason, "interrupted");
    assert_eq!(off.mode, v1::DeskMode::Interrupted as i32);
    disarmed(&a_desk).await;

    owner(a, Op::SetEnabled(true))
        .await
        .expect("sharing turns on again");
    armed(&a_desk).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// While the desk waits to resume, an interruption counts for nothing
/// (R87): macOS may disable a tap while nothing is shared.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_interruptions_while_inactive_do_not_count() {
    use muster_platform::session_signals::Signal;

    let (macs, a_desk, _b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    // Mac-A's screens sleep: it cannot share, and the desk waits.
    a_desk.session(Signal::ScreensDidSleep);
    disarmed(&a_desk).await;
    for _ in 0..3 {
        a_desk.capture(escape(EscapeKind::Watchdog)).await;
    }
    assert!(status(a).await.policy.unwrap().enabled);

    a_desk.session(Signal::ScreensDidWake);
    armed(&a_desk).await;
    for _ in 0..2 {
        a_desk.capture(escape(EscapeKind::Watchdog)).await;
        armed(&a_desk).await;
    }
    let policy = status(a).await.policy.unwrap();
    assert!(policy.enabled && policy.stopped_reason.is_empty());
    a.shutdown().await;
    b.shutdown().await;
}

/// Secure Input on this Mac is reported in its reasons without changing
/// its mode or its `Status` (R133, R134), and the release that follows it
/// tells the target why.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_secure_input_reason_and_leave_reason() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    sending(&a_desk, b.id()).await;

    a_desk.secure_input(true).await;
    let on = status(a).await;
    assert_eq!(on.reasons, [v1::DeskReason::SecureInput as i32]);
    assert_eq!(on.mode, v1::DeskMode::Sending as i32);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        b_desk
            .snapshot()
            .await
            .peer(&a.id())
            .and_then(|p| p.status.clone()),
        Some(Vec::new())
    );

    a_desk.capture(released(b.id())).await;
    let freed = until("Mac-B free", &b_desk, |s| s.visitor.is_none()).await;
    assert_eq!(
        freed.last_end,
        Some(EndCause::ReleasedAll(Reason::SecureInput))
    );
    a_desk.secure_input(false).await;
    ready(a).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// This Mac's own hardware takes it back from a visitor (R8 item 1, §5.6
/// rule 1): the source engine's `Ended` revokes the visitor with
/// `LOCAL_INPUT`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_ended_takes_back_visitor_with_local_input() {
    let (macs, a_desk, b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    let generation = b_desk.enter(a.id()).await.expect("admitted");
    until("Mac-B on Mac-A", &a_desk, |s| {
        s.visitor == Some((b.id(), generation))
    })
    .await;
    // A stream that ended on another Mac's seat changes nothing here.
    a_desk
        .capture(Outgoing::Ended {
            source: a.id(),
            device: b.id(),
        })
        .await;
    assert_eq!(a_desk.snapshot().await.visitor, Some((b.id(), generation)));
    a_desk
        .capture(Outgoing::Ended {
            source: b.id(),
            device: a.id(),
        })
        .await;
    let taken = a_desk.snapshot().await;
    assert_eq!(taken.visitor, None);
    assert_eq!(taken.last_end, Some(EndCause::Revoked(Reason::LocalInput)));
    let home = until("Mac-B sent home", &b_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(home.last_revoke, Some(Reason::LocalInput));
    a.shutdown().await;
    b.shutdown().await;
}

/// Capture arms only while sharing is on, the run active and the adapter
/// able to send (R103, R105, bridge 6.2), and never while Flowbar's
/// Universal Control is connected (D2, §14 item 16); captured events are
/// ignored meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_not_armed_while_off_stopped_unready_or_flowbar() {
    let (macs, a_desk, b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    armed(&b_desk).await;

    // Sharing off: disarmed, captured events ignored.
    owner(a, Op::SetEnabled(false)).await.unwrap();
    disarmed(&a_desk).await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    assert_eq!(a_desk.snapshot().await.source, SourceView::Home);
    owner(a, Op::SetEnabled(true)).await.unwrap();
    armed(&a_desk).await;

    // The run stopped.
    assert!(a_desk.chord().await);
    disarmed(&a_desk).await;
    disarmed(&b_desk).await;
    assert!(a_desk.resume().await);
    armed(&a_desk).await;

    // A Mac whose tap cannot capture the pointer receives, never sends.
    b.stop_desk().await;
    let b_desk = b.start_desk(one_display("B").receive_only()).await;
    let relinked = paired(&a_desk, a.id(), &b_desk, b.id()).await;
    until("Mac-B open to Mac-A", &a_desk, |s| open(s, b.id())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(b_desk.snapshot().await.capture.armed, None);
    a_desk
        .capture(captured(b.id(), motion(center(&relinked, b.id()), 5.0)))
        .await;
    sending(&a_desk, b.id()).await;
    a_desk.capture(released(b.id())).await;

    // A Mac whose adapter is down never arms.
    b.stop_desk().await;
    let b_desk = b
        .start_desk(FakeAdapter::down(vec![FakeDisplay::new(
            "B-display",
            1000.0,
            700.0,
        )]))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(b_desk.snapshot().await.capture.armed, None);

    // Flowbar's Universal Control connects on Mac-A: sharing stops.
    let processes = Arc::new(Processes::default());
    a.set_desk_processes(processes.clone());
    processes.set(&[&process(
        "/Applications/Flowbar.app/Contents/MacOS/FlowbarInput",
        Some(FLOWBAR_BUNDLE_ID),
    )]);
    disarmed(&a_desk).await;
    let policy = status(a).await.policy.unwrap();
    assert!(!policy.enabled);
    assert_eq!(policy.stopped_reason, FLOWBAR_STOPPED_REASON);
    a.shutdown().await;
    b.shutdown().await;
}

/// A target that goes silent under a crossing, its link still open, is a
/// wall until it links again and sends its `Status` first, as one whose
/// link closed (§4.6 step 5, bridge 4.10): its link and its last `Status`
/// outlive the silence by up to 2 s, and the source engine must not cross
/// back into it meanwhile, even when that `Status` still showed it free.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_silent_target_walled_until_it_links_again() {
    let (macs, a_desk, _b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    // Mac-B's `Status` after the admission is lost: Mac-A last heard it
    // free.
    a_desk.lose_status(b.id()).await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    sending(&a_desk, b.id()).await;

    // Then every frame from Mac-B is lost; its link stays open for 3 s.
    a_desk.deafen(b.id()).await;
    let silent = until("Mac-A recalled from Mac-B", &a_desk, |s| {
        s.capture
            .recalls
            .contains(&(b.id(), ReleaseTrigger::PeerLost))
    })
    .await;
    assert_eq!(silent.source, SourceView::Home);
    assert!(
        silent
            .peer(&b.id())
            .is_some_and(|p| p.outbound && p.status.is_some())
    );
    assert!(walled(&silent, b.id()), "{silent:#?}");
    // Then its link times out and its displays leave the layout until it
    // links again; it is never a destination meanwhile.
    let started = Instant::now();
    let mut unlinked = false;
    while started.elapsed() < Duration::from_millis(4_500) {
        let snapshot = a_desk.snapshot().await;
        assert!(!open(&snapshot, b.id()), "{snapshot:#?}");
        unlinked |= snapshot.peer(&b.id()).is_some_and(|p| !p.outbound);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(unlinked, "the silent link timed out");

    // Heard again on new links, whose first frame is its `Status`.
    a_desk.hear(b.id()).await;
    until("Mac-B open again", &a_desk, |s| open(s, b.id())).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// Flowbar's running processes, and how often they were listed.
#[derive(Default)]
struct Counted {
    processes: Processes,
    calls: std::sync::atomic::AtomicUsize,
}

impl Counted {
    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl ProcessLister for Counted {
    fn named(&self, name: &str) -> Vec<RunningProcess> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.processes.named(name)
    }
}

/// Every arm looks for Flowbar's Universal Control itself (D2, §14 item
/// 16), not only the guard every 2 s: the helper connects right after one
/// of the guard's checks and an interruption re-arms the capture at once;
/// that arm stops sharing, well before the guard looks again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_rearm_checks_flowbar_before_the_guard() {
    let (macs, a_desk, _b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let processes = Arc::new(Counted::default());
    a.set_desk_processes(processes.clone());
    armed(&a_desk).await;
    let listed = processes.calls();
    wait("one of the guard's checks", || processes.calls() > listed).await;

    let checked = Instant::now();
    let listed = processes.calls();
    processes.processes.set(&[&process(
        "/Applications/Flowbar.app/Contents/MacOS/FlowbarInput",
        Some(FLOWBAR_BUNDLE_ID),
    )]);
    a_desk.capture(escape(EscapeKind::Watchdog)).await;
    let policy = loop {
        let policy = status(a).await.policy.unwrap();
        if !policy.enabled {
            break policy;
        }
        assert!(checked.elapsed() < PATIENCE, "sharing never stopped");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(
        checked.elapsed() < Duration::from_millis(1_500),
        "stopped by the guard, not the arm: {:?}",
        checked.elapsed()
    );
    assert_eq!(policy.stopped_reason, FLOWBAR_STOPPED_REASON);
    assert!(processes.calls() > listed, "the arm listed the processes");
    disarmed(&a_desk).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// Pointing is its own mode (menu-bar-ui §8.2: `DeskMode` POINTING); the
/// target shows it receives a pointer only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_status_mode_pointing() {
    use muster_platform::session_signals::Signal;

    let (macs, a_desk, _b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    locked_source(&a_desk, a.id()).await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    until(
        "Mac-A pointing",
        &a_desk,
        |s| matches!(s.source, SourceView::Pointing { target, .. } if target == b.id()),
    )
    .await;
    assert_eq!(status(a).await.mode, v1::DeskMode::Pointing as i32);

    // Home again, still locked: unavailable; unlocked: ready.
    a_desk.capture(released(b.id())).await;
    assert_eq!(status(a).await.mode, v1::DeskMode::Unavailable as i32);
    a_desk.session(Signal::ScreenUnlocked);
    ready(a).await;
    assert_eq!(status(a).await.mode, v1::DeskMode::Ready as i32);
    a.shutdown().await;
    b.shutdown().await;
}

/// Pointing on another Mac holds back an unattended update on both Macs,
/// as sending does (ADR 0017, extending archived ADR 0417's deferral set).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn update_deferred_while_pointing() {
    let (macs, a_desk, _b_desk, desk_view) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&a_desk).await;
    locked_source(&a_desk, a.id()).await;
    deferred(a, None).await;
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    until(
        "Mac-A pointing",
        &a_desk,
        |s| matches!(s.source, SourceView::Pointing { target, .. } if target == b.id()),
    )
    .await;
    deferred(a, Some(SHARED_WITH_B)).await;
    deferred(b, Some(SHARED_WITH_A)).await;
    a_desk.capture(released(b.id())).await;
    deferred(a, None).await;
    deferred(b, None).await;
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// This Mac's capture on its engine thread (ADR 0017, S9 part 3)
// ---------------------------------------------------------------------------

/// Where Mac-B's own pointer pushes out toward Mac-A: the edge of Mac-B's
/// display that faces Mac-A's, in Mac-B's local coordinates, and the push.
#[cfg(target_os = "macos")]
fn toward(snapshot: &DeskSnapshot, from: DeviceId, to: DeviceId) -> (f64, f64) {
    let panel = |device: DeviceId| {
        snapshot
            .panels
            .iter()
            .find(|p| p.device == device)
            .expect("the device is on the desk")
    };
    let (from, to) = (panel(from), panel(to));
    if to.frame.x < from.frame.x {
        (0.0, -40.0)
    } else {
        (from.local.width - 1.0, 40.0)
    }
}

/// Mac-B's own pointer moves on its display, then pushes across the edge
/// toward Mac-A.
#[cfg(target_os = "macos")]
async fn push_toward(desk: &DeskHandle, hardware: &FakeHardware, from: DeviceId, to: DeviceId) {
    let snapshot = desk.snapshot().await;
    let (edge, push) = toward(&snapshot, from, to);
    hardware.motion(500.0, 350.0, 5.0, 0.0);
    hardware.motion(edge, 350.0, push, 0.0);
}

/// On an engine thread this Mac's capture follows its owner's switch:
/// armed with the filtering tap running while sharing is on, disarmed with
/// the tap stopped when it is turned off, armed again when it is turned on.
/// Its own pointer, pushed across the edge toward Mac-A, crosses there: the
/// engine thread arbitrates and the desk engine enters Mac-A (§5.4).
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn threaded_capture_follows_sharing() {
    let b_adapter = one_display("B");
    let (taps, hardware) = (b_adapter.taps(), b_adapter.hardware());
    let (macs, a_desk, b_desk) = pair_with(b_adapter).await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&b_desk).await;
    assert_eq!(taps.lock().unwrap().last(), Some(&true), "the tap runs");

    owner(b, Op::SetEnabled(false)).await.unwrap();
    disarmed(&b_desk).await;
    wait("the tap stopped", || {
        taps.lock().unwrap().last() == Some(&false)
    })
    .await;
    owner(b, Op::SetEnabled(true)).await.unwrap();
    armed(&b_desk).await;
    assert_eq!(
        taps.lock().unwrap().last(),
        Some(&true),
        "the tap runs again"
    );

    push_toward(&b_desk, &hardware, b.id(), a.id()).await;
    let generation = sending(&b_desk, a.id()).await;
    until("Mac-A admitted Mac-B", &a_desk, |s| {
        s.visitor == Some((b.id(), generation))
    })
    .await;
    a.shutdown().await;
    b.shutdown().await;
}

/// On an engine thread too, Flowbar's connected Universal Control keeps
/// this Mac's capture from arming: sharing stops before any tap starts (D2;
/// desk-and-displays §14 item 16). Once Universal Control is disconnected
/// in Flowbar, the owner turns sharing on and it arms.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn threaded_flowbar_input_helper_blocks_capture_arm() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    share(b, true);
    add(a, b.id(), true).await;
    add(b, a.id(), true).await;
    let processes = Arc::new(Processes::default());
    b.set_desk_processes(processes.clone());
    processes.set(&[&process(
        "/Applications/Flowbar.app/Contents/MacOS/FlowbarInput",
        Some(FLOWBAR_BUNDLE_ID),
    )]);
    let b_adapter = one_display("B");
    let taps = b_adapter.taps();
    let _a_desk = desk(a, "A").await;
    let b_desk = threaded(b, b_adapter).await;

    let started = Instant::now();
    loop {
        let policy = status(b).await.policy.unwrap();
        if !policy.enabled {
            assert_eq!(policy.stopped_reason, FLOWBAR_STOPPED_REASON);
            break;
        }
        assert!(started.elapsed() < PATIENCE, "sharing never stopped");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(b_desk.snapshot().await.capture.armed, None);
    assert!(taps.lock().unwrap().is_empty(), "no tap started");

    processes.set(&[]);
    owner(b, Op::SetEnabled(true)).await.unwrap();
    armed(&b_desk).await;
    assert_eq!(*taps.lock().unwrap(), [true]);
    a.shutdown().await;
    b.shutdown().await;
}

/// A display change on this Mac ends its crossing on the engine thread
/// before the new displays are used (R73): Mac-A is released and Mac-B is
/// home. The desk re-arms the capture over the new layout, and Mac-B's own
/// pointer crosses again, under a new generation.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn threaded_display_change_disarms_and_rearms() {
    let b_adapter = one_display("B");
    let hardware = b_adapter.hardware();
    let (macs, a_desk, b_desk) = pair_with(b_adapter).await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&b_desk).await;
    push_toward(&b_desk, &hardware, b.id(), a.id()).await;
    let first = sending(&b_desk, a.id()).await;
    until("Mac-A admitted Mac-B", &a_desk, |s| {
        s.visitor == Some((b.id(), first))
    })
    .await;

    b_desk
        .set_displays(vec![display("B-display", 0.0, 1200.0, 800.0)])
        .await;
    until("Mac-B home", &b_desk, |s| s.source == SourceView::Home).await;
    until("Mac-A free", &a_desk, |s| s.visitor.is_none()).await;
    until("re-armed over the new display", &b_desk, |s| {
        s.capture.armed.is_some()
            && s.capture.view.as_ref().is_some_and(|v| {
                v.topology
                    .panels
                    .iter()
                    .any(|p| p.device == b.id() && p.local.width == 1200.0)
            })
    })
    .await;

    // Mac-B's own stream claims again on the new display before it pushes.
    tokio::time::sleep(Duration::from_millis(100)).await;
    push_toward(&b_desk, &hardware, b.id(), a.id()).await;
    let again = sending(&b_desk, a.id()).await;
    assert!(again > first, "{again} after {first}");
    a.shutdown().await;
    b.shutdown().await;
}

/// A visitor on this Mac is seated in its engine thread's arbitration:
/// this Mac's own pointer takes the Mac back (R8 item 1, §5.6 rule 1). The
/// engine thread closes the visitor's stream, releasing what it held, and
/// the desk engine sends it home with `LOCAL_INPUT`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn threaded_seated_visitor_taken_back_by_own_input() {
    let b_adapter = one_display("B");
    let hardware = b_adapter.hardware();
    let (macs, a_desk, b_desk) = pair_with(b_adapter).await;
    let (a, b) = (&macs[0], &macs[1]);
    armed(&b_desk).await;
    let generation = a_desk.enter(b.id()).await.expect("admitted");
    until("Mac-A on Mac-B", &b_desk, |s| {
        s.visitor == Some((a.id(), generation))
    })
    .await;
    assert!(a_desk.send(vec![key(0x04, true)]).await);
    wait("the key down on Mac-B", || {
        keys(&b_desk.injected()) == [(vk(0x04), true)]
    })
    .await;

    hardware.motion(500.0, 350.0, 5.0, 0.0);
    let home = until("Mac-A sent home", &a_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(home.last_revoke, Some(Reason::LocalInput));
    let taken = until("Mac-B free", &b_desk, |s| s.visitor.is_none()).await;
    assert_eq!(taken.last_end, Some(EndCause::Revoked(Reason::LocalInput)));
    let injected = b_desk.injected();
    let down = injected
        .iter()
        .position(|i| matches!(i, Injected::Key { down: true, .. }))
        .unwrap();
    assert!(
        injected[down..].contains(&Injected::ReleaseAll),
        "{injected:?}"
    );
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// Clipboard (ADR 0017)
// ---------------------------------------------------------------------------

/// This Mac's owner shares, and shares with each of `peers`: keyboard and
/// mouse and the clipboard alike (ADR 0017).
async fn share_clipboard(mac: &Mac, peers: &[DeviceId]) {
    share(mac, true);
    for peer in peers {
        owner(mac, Op::AddMember(grant(*peer, true))).await.unwrap();
    }
}

/// The desk with clipboard sharing over `board`.
async fn clip_desk(mac: &Mac, name: &str, board: &FakePasteboard) -> DeskHandle {
    let adapter = FakeAdapter::ready(vec![FakeDisplay::new(
        &format!("{name}-display"),
        1000.0,
        700.0,
    )]);
    mac.start_desk_with_pasteboard(adapter, board.clone()).await
}

/// This Mac's pasteboard helper runs, each of `peers` declared CLIP on
/// this Mac's link to it and last said it is available, and the helper
/// reports the next copy made on `board`.
async fn clip_ready(
    what: &str,
    desk: &DeskHandle,
    board: &FakePasteboard,
    peers: &[DeviceId],
) -> DeskSnapshot {
    let snapshot = until(what, desk, |s| {
        s.clip.helper
            && s.clip.reading
            && peers.iter().all(|peer| {
                s.peer(peer)
                    .is_some_and(|p| p.clip && p.status.as_ref().is_some_and(Vec::is_empty))
            })
    })
    .await;
    wait(what, || board.reading()).await;
    snapshot
}

/// Text of exactly `MAX_DATA` bytes, the most a desk sends.
fn large_text(tag: &str) -> String {
    let mut text = format!("中文🌏-{tag}-");
    text.push_str(&"x".repeat(clipboard::MAX_DATA - text.len()));
    text
}

impl Raw {
    /// Opens a clip stream from `from` that names link `nonce`, and writes
    /// its `Hello`, the header under `epoch`, and the first chunk of
    /// `clip` (`partial`) or all of them and the end of the stream, in one
    /// write: the receiver may refuse it before reading it all.
    async fn clip(
        from: &Mac,
        to: DeviceId,
        nonce: u64,
        epoch: Epoch,
        clip: &Clip,
        partial: bool,
    ) -> Raw {
        let mut raw = Raw::open(from, to).await;
        let hello = proto::Hello {
            version: wire::VERSION,
            role: proto::Role::Clip as i32,
            link_nonce: nonce,
            inventory_rev: 1,
            layout: Some(wire::layout_stamp_to_wire(&Stamp::ZERO)),
            run: Some(wire::run_stamp_to_wire(&Stamp::ZERO)),
            features: wire::Features::CLIP.bits(),
        };
        let sender = clipboard::Sender::new(7, epoch, clip).unwrap();
        let header = F::ClipHeader(clipboard::header_to_wire(&sender.header()));
        let chunks = sender
            .take(if partial { 1 } else { usize::MAX })
            .map(|chunk| F::ClipChunk(clipboard::chunk_to_wire(chunk)));
        let mut bytes = Vec::new();
        for frame in [F::Hello(hello), header].into_iter().chain(chunks) {
            bytes.extend(wire::encode(&proto::Frame { f: Some(frame) }, StreamRole::Clip).unwrap());
        }
        let _ = raw.send.write_all(&bytes).await;
        if !partial {
            let _ = raw.send.finish();
        }
        raw
    }

    /// The receiver reset this stream with `code`.
    async fn expect_reset(&mut self, what: &str, code: u32) {
        match self.next(Duration::from_secs(10)).await {
            Next::Reset(got) if got == u64::from(code) => {}
            other => panic!("{what}: expected a reset with {code:#x}, got {other:?}"),
        }
    }
}

/// Ported from Flowbar's
/// `threePeersShareLargeClipboardWithoutEchoOrInputQueueOverflow`, with a
/// board in memory on each Mac and an 8 MiB clip, the most a desk sends,
/// in place of 400 KB: a copy on each Mac in turn reaches the other two,
/// is never sent back or on, and Mac-A's keys to Mac-B keep arriving
/// beside the transfers without overflowing its input queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clipboard_three_nodes_8mib_no_echo_input_unaffected() {
    let macs = network(&[
        ("Mac-A", "desktop"),
        ("Mac-B", "desktop"),
        ("Mac-C", "desktop"),
    ])
    .await;
    let ids: Vec<DeviceId> = macs.iter().map(|mac| mac.id()).collect();
    let others =
        |me: DeviceId| -> Vec<DeviceId> { ids.iter().copied().filter(|id| *id != me).collect() };
    for mac in &macs {
        share_clipboard(mac, &others(mac.id())).await;
    }
    let boards: Vec<FakePasteboard> = macs.iter().map(|_| FakePasteboard::new()).collect();
    let mut desks = Vec::new();
    for ((mac, board), name) in macs.iter().zip(&boards).zip(["A", "B", "C"]) {
        desks.push(clip_desk(mac, name, board).await);
    }
    let pairs: Vec<(&DeskHandle, DeviceId)> = desks.iter().zip(ids.iter().copied()).collect();
    converge("three Macs", &pairs, |s| s.panels.len() == 3).await;
    for ((desk, me), board) in pairs.iter().zip(&boards) {
        clip_ready("clipboard sharing", desk, board, &others(*me)).await;
    }

    // Mac-A's keyboard is on Mac-B while the clips move.
    let (a, b) = (&macs[0], &macs[1]);
    desks[0].enter(b.id()).await.expect("Mac-B admits Mac-A");
    let mut typed = 0;
    for (i, board) in boards.iter().enumerate() {
        let text = large_text(&i.to_string());
        board.copy_text(&text);
        let started = Instant::now();
        while !boards
            .iter()
            .all(|board| board.text().as_deref() == Some(text.as_str()))
        {
            let mut views = Vec::new();
            for desk in &desks {
                views.push(desk.snapshot().await.clip);
            }
            assert!(
                started.elapsed() < PATIENCE,
                "copy {i} never reached every Mac: {views:#?}"
            );
            assert!(
                desks[0].send(vec![key(0x04, true), key(0x04, false)]).await,
                "Mac-A lost Mac-B during copy {i}"
            );
            typed += 2;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // No echo: each Mac copied once and wrote the other two's clips, and
    // nothing more moves. The last copy was Mac-C's own.
    tokio::time::sleep(Duration::from_millis(400)).await;
    for ((board, desk), name) in boards.iter().zip(&desks).zip(["Mac-A", "Mac-B", "Mac-C"]) {
        assert_eq!((board.copied(), board.applied()), (1, 2), "{name}");
        assert_eq!(board.remote(), name != "Mac-C", "{name}");
        let clip = desk.snapshot().await.clip;
        assert_eq!((clip.received, clip.applied), (2, 2), "{name}: {clip:#?}");
        assert_eq!(clip.delivered.len(), 2, "{name}: {clip:#?}");
        assert!(
            clip.delivered.values().all(|n| *n == 1),
            "{name}: {clip:#?}"
        );
        assert!(clip.refused_by.is_empty(), "{name}: {clip:#?}");
        assert_eq!((clip.refused, clip.aborted), (0, 0), "{name}: {clip:#?}");
        assert_eq!((clip.sending, clip.receiving), (0, 0), "{name}: {clip:#?}");
    }

    // Input was not held up: every key arrived, Mac-A is still on Mac-B,
    // and its input queue never overflowed.
    assert!(typed > 0);
    wait("every key on Mac-B", || {
        keys(&desks[1].injected()).len() == typed
    })
    .await;
    let view = desks[0].snapshot().await;
    assert!(
        matches!(view.source, SourceView::Sending { target, .. } if target == b.id()),
        "{view:#?}"
    );
    let diagnostics = status(a).await;
    let outbound = link(&diagnostics, b.id(), false);
    assert_eq!(drops(&outbound, v1::DeskDropBucket::InputOverloaded), 0);
    for mac in &macs {
        mac.shutdown().await;
    }
}

/// Pause, the chord and a stopped run end clipboard sharing both ways
/// (desk-and-displays §5.9, §6.3, §6.7). After Mac-A pauses, its copies
/// go nowhere and Mac-B's do not reach it, the transfer in flight is
/// aborted at both ends with its partial assembly dropped, and Mac-A's
/// helper ends. After the chord no clip crosses either way, a clip being
/// received is aborted and both helpers end. After Resume a clip under
/// the old epoch is refused at its header.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clipboard_stops_on_pause_and_chord() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share_clipboard(a, &[b.id()]).await;
    share_clipboard(b, &[a.id()]).await;
    let (board_a, board_b) = (FakePasteboard::new(), FakePasteboard::new());
    let a_desk = clip_desk(a, "A", &board_a).await;
    let b_desk = clip_desk(b, "B", &board_b).await;
    paired(&a_desk, a.id(), &b_desk, b.id()).await;
    clip_ready("Mac-A sharing its clipboard", &a_desk, &board_a, &[b.id()]).await;
    clip_ready("Mac-B sharing its clipboard", &b_desk, &board_b, &[a.id()]).await;

    // Both ways while both share.
    board_a.copy_text("from Mac-A");
    wait("Mac-A's copy on Mac-B", || {
        board_b.text().as_deref() == Some("from Mac-A")
    })
    .await;
    board_b.copy_text("from Mac-B");
    wait("Mac-B's copy on Mac-A", || {
        board_a.text().as_deref() == Some("from Mac-B")
    })
    .await;

    // Mac-A pauses while its large clip is on the way: the transfer is
    // aborted, Mac-B drops what it held, and Mac-A's helper ends.
    a_desk.delay_clip_chunks(Duration::from_millis(200)).await;
    let large = large_text("paused");
    board_a.copy_text(&large);
    until("Mac-B receiving Mac-A's large clip", &b_desk, |s| {
        s.clip.receiving == 1 && s.clip.buffered > 0
    })
    .await;
    share(a, false);
    until(
        "Mac-A's transfer aborted, its helper stopped",
        &a_desk,
        |s| s.clip.sending == 0 && s.clip.aborted >= 1 && !s.clip.helper,
    )
    .await;
    until("Mac-B dropped the partial clip", &b_desk, |s| {
        s.clip.receiving == 0 && s.clip.buffered == 0
    })
    .await;
    wait("Mac-A's helper gone", || !board_a.running()).await;
    until("Mac-B sees Mac-A paused", &b_desk, |s| {
        s.peer(&a.id())
            .and_then(|p| p.status.as_ref())
            .is_some_and(|reasons| reasons.contains(&Reason::Paused))
    })
    .await;
    a_desk.delay_clip_chunks(Duration::ZERO).await;
    assert_ne!(board_b.text().as_deref(), Some(large.as_str()));

    // Nothing goes either way while Mac-A is paused. Mac-B, whose only
    // peer is paused, does not even read its own copies.
    until("Mac-B not reading", &b_desk, |s| {
        s.clip.helper && !s.clip.reading
    })
    .await;
    let received_b = b_desk.snapshot().await.clip.received;
    let applied_a = board_a.applied();
    let reads_b = board_b.reads();
    board_a.copy_text("copied on paused Mac-A");
    board_b.copy_text("copied on Mac-B while Mac-A is paused");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        board_b.text().as_deref(),
        Some("copied on Mac-B while Mac-A is paused")
    );
    assert_eq!(b_desk.snapshot().await.clip.received, received_b);
    assert_eq!(board_b.reads(), reads_b);
    assert_eq!(board_a.text().as_deref(), Some("copied on paused Mac-A"));
    assert_eq!(board_a.applied(), applied_a);

    // Sharing again starts a new helper; a copy made while paused stays
    // where it was, on either Mac, and new copies flow.
    share(a, true);
    clip_ready("Mac-A sharing again", &a_desk, &board_a, &[b.id()]).await;
    clip_ready(
        "Mac-B sees Mac-A sharing again",
        &b_desk,
        &board_b,
        &[a.id()],
    )
    .await;
    assert_eq!(board_a.launches(), 2);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        board_b.text().as_deref(),
        Some("copied on Mac-B while Mac-A is paused")
    );
    assert_eq!(board_a.text().as_deref(), Some("copied on paused Mac-A"));
    board_a.copy_text("after the pause");
    wait("Mac-A's copy after the pause on Mac-B", || {
        board_b.text().as_deref() == Some("after the pause")
    })
    .await;

    // A clip Mac-A is receiving when its chord stops the desk is aborted.
    let view = a_desk.snapshot().await;
    let nonce = view
        .peer(&b.id())
        .and_then(|p| p.inbound_nonce)
        .expect("Mac-B's link to Mac-A");
    let old_epoch = view.epoch;
    let mut partial = Raw::clip(
        b,
        a.id(),
        nonce,
        old_epoch,
        &Clip::text(&large_text("chord")),
        true,
    )
    .await;
    until("Mac-A receiving the partial clip", &a_desk, |s| {
        s.clip.receiving == 1 && s.clip.buffered > 0
    })
    .await;
    assert!(a_desk.chord().await);
    partial
        .expect_reset("the clip in flight at the chord", CLIP_ABORTED_CODE)
        .await;
    until("Mac-A stopped, its helper gone", &a_desk, |s| {
        !s.run_active && !s.clip.helper && s.clip.receiving == 0 && s.clip.buffered == 0
    })
    .await;
    until("Mac-B stopped, its helper gone", &b_desk, |s| {
        !s.run_active && !s.clip.helper
    })
    .await;
    wait("both helpers gone", || {
        !board_a.running() && !board_b.running()
    })
    .await;

    // No clip either way while the desk is stopped; a clip stream is
    // refused before anything is read.
    board_a.copy_text("after the chord on Mac-A");
    board_b.copy_text("after the chord on Mac-B");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(board_a.text().as_deref(), Some("after the chord on Mac-A"));
    assert_eq!(board_b.text().as_deref(), Some("after the chord on Mac-B"));
    let refused = a_desk.snapshot().await.clip.refused;
    let mut stopped = Raw::clip(
        b,
        a.id(),
        nonce,
        old_epoch,
        &Clip::text("while stopped"),
        false,
    )
    .await;
    stopped
        .expect_reset("a clip while stopped", CLIP_REFUSED_CODE)
        .await;
    assert_eq!(a_desk.snapshot().await.clip.refused, refused + 1);

    // Resume: a new epoch. A clip of the old epoch is refused at its
    // header; one of the new epoch is taken.
    assert!(a_desk.resume().await);
    let resumed = clip_ready("Mac-A running again", &a_desk, &board_a, &[b.id()]).await;
    clip_ready("Mac-B running again", &b_desk, &board_b, &[a.id()]).await;
    assert!(resumed.run_active && resumed.epoch != old_epoch);
    let nonce = resumed
        .peer(&b.id())
        .and_then(|p| p.inbound_nonce)
        .expect("Mac-B's link to Mac-A");
    let refused = resumed.clip.refused;
    let mut stale = Raw::clip(b, a.id(), nonce, old_epoch, &Clip::text("stale"), false).await;
    stale
        .expect_reset("a clip of the old epoch", CLIP_REFUSED_CODE)
        .await;
    let view = a_desk.snapshot().await;
    assert_eq!(view.clip.refused, refused + 1);
    assert_eq!(board_a.text().as_deref(), Some("after the chord on Mac-A"));
    let mut current = Raw::clip(
        b,
        a.id(),
        nonce,
        resumed.epoch,
        &Clip::text("current epoch"),
        false,
    )
    .await;
    match current.next(Duration::from_secs(10)).await {
        Next::Finished => {}
        other => panic!("the current epoch's clip: {other:?}"),
    }
    wait("the current epoch's clip on Mac-A", || {
        board_a.text().as_deref() == Some("current epoch")
    })
    .await;
    assert!(board_a.remote());
    a.shutdown().await;
    b.shutdown().await;
}

/// A Mac that does not declare CLIP never gets a clip stream (§4.1).
/// Mac-B runs its desk without a pasteboard: Mac-A sends its copy to Mac-C
/// only, and a clip stream opened to Mac-B anyway is reset unbound.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_clip_stream_without_feature_bit() {
    let macs = network(&[
        ("Mac-A", "desktop"),
        ("Mac-B", "desktop"),
        ("Mac-C", "desktop"),
    ])
    .await;
    let (a, b, c) = (&macs[0], &macs[1], &macs[2]);
    share_clipboard(a, &[b.id(), c.id()]).await;
    share_clipboard(b, &[a.id(), c.id()]).await;
    share_clipboard(c, &[a.id(), b.id()]).await;
    let (board_a, board_c) = (FakePasteboard::new(), FakePasteboard::new());
    let a_desk = clip_desk(a, "A", &board_a).await;
    let b_desk = desk(b, "B").await;
    let c_desk = clip_desk(c, "C", &board_c).await;
    converge(
        "three Macs",
        &[(&a_desk, a.id()), (&b_desk, b.id()), (&c_desk, c.id())],
        |s| s.panels.len() == 3,
    )
    .await;
    clip_ready("Mac-A to Mac-C", &a_desk, &board_a, &[c.id()]).await;
    clip_ready("Mac-C to Mac-A", &c_desk, &board_c, &[a.id()]).await;
    let a_view = until("Mac-B available to Mac-A", &a_desk, |s| {
        s.peer(&b.id())
            .is_some_and(|p| p.status.as_ref().is_some_and(Vec::is_empty))
    })
    .await;
    assert!(!a_view.peer(&b.id()).unwrap().clip, "{a_view:#?}");
    assert!(!b_desk.snapshot().await.clip.helper);

    board_a.copy_text("for Mac-C only");
    wait("Mac-A's copy on Mac-C", || {
        board_c.text().as_deref() == Some("for Mac-C only")
    })
    .await;
    until("Mac-A's delivery to Mac-C", &a_desk, |s| {
        s.clip.delivered.get(&c.id()) == Some(&1)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let a_view = a_desk.snapshot().await;
    assert_eq!(
        a_view.clip.delivered.keys().collect::<Vec<_>>(),
        [&c.id()],
        "{a_view:#?}"
    );
    assert!(a_view.clip.refused_by.is_empty(), "{a_view:#?}");
    assert_eq!(b_desk.snapshot().await.clip.streams_in, 0);

    // A clip stream opened to Mac-B anyway is reset before it binds.
    let nonce = b_desk
        .snapshot()
        .await
        .peer(&a.id())
        .and_then(|p| p.inbound_nonce)
        .expect("Mac-A's link to Mac-B");
    let mut raw = Raw::clip(
        a,
        b.id(),
        nonce,
        a_view.epoch,
        &Clip::text("unasked"),
        false,
    )
    .await;
    raw.expect_reset("a clip stream to Mac-B", UNBOUND_CODE)
        .await;
    let b_view = b_desk.snapshot().await;
    assert_eq!((b_view.clip.streams_in, b_view.clip.received), (1, 0));
    for mac in &macs {
        mac.shutdown().await;
    }
}

// ---------------------------------------------------------------------------
// One share right per Mac (ADR 0017)
// ---------------------------------------------------------------------------

/// The rights another Mac's last `Status` gave this Mac, as `DeskStatus`
/// shows them.
async fn rights_from(mac: &Mac, peer: DeviceId) -> Option<v1::DeskRights> {
    status(mac)
        .await
        .peers
        .into_iter()
        .find(|p| p.device_id == peer.to_hex())
        .and_then(|p| p.rights_for_you)
}

async fn rights_until(
    what: &str,
    mac: &Mac,
    peer: DeviceId,
    check: impl Fn(&v1::DeskRights) -> bool,
) -> v1::DeskRights {
    let started = Instant::now();
    loop {
        if let Some(rights) = rights_from(mac, peer).await.filter(|r| check(r)) {
            return rights;
        }
        assert!(started.elapsed() < PATIENCE, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Polls `desk` every 10 ms until `check` holds, which must happen within
/// `limit` of `since`.
async fn within(
    what: &str,
    desk: &DeskHandle,
    since: Instant,
    limit: Duration,
    check: impl Fn(&DeskSnapshot) -> bool,
) -> DeskSnapshot {
    loop {
        let snapshot = desk.snapshot().await;
        let took = since.elapsed();
        if check(&snapshot) {
            assert!(took <= limit, "{what} took {took:?}");
            return snapshot;
        }
        assert!(took <= limit, "{what} not within {limit:?}: {snapshot:#?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// [`clip_ready`] on each Mac of a mesh, for all the others.
async fn mesh_clip_ready(what: &str, macs: &[(&DeskHandle, &FakePasteboard, DeviceId)]) {
    for (desk, board, me) in macs {
        let others: Vec<DeviceId> = macs
            .iter()
            .map(|(_, _, id)| *id)
            .filter(|id| id != me)
            .collect();
        clip_ready(what, desk, board, &others).await;
    }
}

/// Turning one Mac's share off stops both directions (owner decision U-c).
/// In a mesh of Mac-A, Mac-B and Mac-C, Mac-A's owner turns "Share with
/// Mac-B" off while Mac-B is on Mac-A and a clip is on the way each way
/// between them; Mac-B changes nothing. Mac-B's visit ends with
/// `GRANT_REVOKED` within 250 ms, both clips are dropped, and each Mac is a
/// wall for the other. Mac-A still shares with Mac-C, so its pasteboard
/// helper keeps running: its copies reach Mac-C and open no stream to
/// Mac-B, Mac-B's copies reach Mac-C and not Mac-A, and a clip Mac-B sends
/// anyway, as a Mac before archived ADR 0455 would, is refused at its header.
/// Mac-C still crosses both ways. Mac-A's `Status` grants keyboard and
/// mouse and the clipboard together, locked or not. Turned on again, both
/// ways resume with no new invite; turned off while Mac-A is on Mac-B,
/// Mac-A comes home within 250 ms.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn share_off_for_one_mac_stops_both_ways() {
    use muster_platform::session_signals::Signal;

    let macs = network(&[
        ("Mac-A", "desktop"),
        ("Mac-B", "desktop"),
        ("Mac-C", "desktop"),
    ])
    .await;
    let (a, b, c) = (&macs[0], &macs[1], &macs[2]);
    share_clipboard(a, &[b.id(), c.id()]).await;
    share_clipboard(b, &[a.id(), c.id()]).await;
    share_clipboard(c, &[a.id(), b.id()]).await;
    let (board_a, board_b, board_c) = (
        FakePasteboard::new(),
        FakePasteboard::new(),
        FakePasteboard::new(),
    );
    let a_desk = clip_desk(a, "A", &board_a).await;
    let b_desk = clip_desk(b, "B", &board_b).await;
    let c_desk = clip_desk(c, "C", &board_c).await;
    let desks = [(&a_desk, a.id()), (&b_desk, b.id()), (&c_desk, c.id())];
    converge("three Macs", &desks, |s| s.panels.len() == 3).await;
    let all = [
        (&a_desk, &board_a, a.id()),
        (&b_desk, &board_b, b.id()),
        (&c_desk, &board_c, c.id()),
    ];
    mesh_clip_ready("every Mac sharing its clipboard", &all).await;

    // Mac-A's `Status` to Mac-B: the clipboard follows keyboard and mouse,
    // unlocked and locked; displays stay off until archived ADR 0433.
    let rights = rights_until("Mac-A's rights on Mac-B", b, a.id(), |r| r.input).await;
    assert!(
        rights.input && rights.clipboard && !rights.displays,
        "{rights:?}"
    );
    a_desk.session(Signal::ScreenLocked);
    let rights = rights_until("Mac-A locked", b, a.id(), |r| !r.input).await;
    assert!(!rights.clipboard && !rights.displays, "{rights:?}");
    a_desk.session(Signal::ScreenUnlocked);
    rights_until("Mac-A unlocked", b, a.id(), |r| r.input && r.clipboard).await;
    mesh_clip_ready("every Mac sharing again after the lock", &all).await;
    until("Mac-B a destination for Mac-A", &a_desk, |s| {
        open(s, b.id())
    })
    .await;
    until("Mac-A a destination for Mac-B", &b_desk, |s| {
        open(s, a.id())
    })
    .await;
    board_a.copy_text("before, from Mac-A");
    wait("Mac-A's copy on Mac-B and Mac-C", || {
        board_b.text().as_deref() == Some("before, from Mac-A")
            && board_c.text().as_deref() == Some("before, from Mac-A")
    })
    .await;
    board_b.copy_text("before, from Mac-B");
    wait("Mac-B's copy on Mac-A", || {
        board_a.text().as_deref() == Some("before, from Mac-B")
    })
    .await;

    // Mac-B is on Mac-A, Mac-A's large clip is on its way to Mac-B (and
    // Mac-C), and a clip from Mac-B is on its way to Mac-A.
    b_desk.enter(a.id()).await.expect("Mac-A admits Mac-B");
    a_desk.delay_clip_chunks(Duration::from_millis(200)).await;
    let large = format!("in flight {}", "x".repeat(8 * clipboard::CHUNK));
    board_a.copy_text(&large);
    until("Mac-B receiving Mac-A's large clip", &b_desk, |s| {
        s.clip.receiving == 1 && s.clip.buffered > 0
    })
    .await;
    let view = a_desk.snapshot().await;
    let nonce = view
        .peer(&b.id())
        .and_then(|p| p.inbound_nonce)
        .expect("Mac-B's link to Mac-A");
    let mut from_b = Raw::clip(
        b,
        a.id(),
        nonce,
        view.epoch,
        &Clip::text(&large_text("from Mac-B")),
        true,
    )
    .await;
    let view = until("Mac-A receiving Mac-B's partial clip", &a_desk, |s| {
        s.clip.receiving == 1 && s.clip.buffered > 0
    })
    .await;
    assert_eq!(view.visitor.map(|(v, _)| v), Some(b.id()));

    // Mac-A's owner stops sharing with Mac-B; Mac-B changes nothing.
    let changed = owner(a, Op::SetRights(grant(b.id(), false))).await.unwrap();
    let off = Instant::now();
    let grants = changed.policy.unwrap().grants;
    assert!(grants.contains(&grant(b.id(), false)), "{grants:?}");
    assert!(grants.contains(&grant(c.id(), true)), "{grants:?}");
    let limit = Duration::from_millis(250);
    let freed = within("Mac-B's visit revoked", &a_desk, off, limit, |s| {
        s.visitor.is_none()
    })
    .await;
    assert_eq!(
        freed.last_end,
        Some(EndCause::Revoked(Reason::GrantRevoked))
    );
    let home = until("Mac-B sent home", &b_desk, |s| s.source == SourceView::Home).await;
    assert_eq!(home.last_revoke, Some(Reason::GrantRevoked));
    // Both clips in flight are dropped: Mac-B's at Mac-A's fence, Mac-A's
    // by Mac-A's sender, and Mac-B holds nothing of it.
    from_b
        .expect_reset("Mac-B's clip in flight", CLIP_REFUSED_CODE)
        .await;
    until("Mac-A's clips with Mac-B dropped", &a_desk, |s| {
        s.clip.aborted > view.clip.aborted
            && s.clip.refused > view.clip.refused
            && s.clip.receiving == 0
    })
    .await;
    until("Mac-B dropped Mac-A's partial clip", &b_desk, |s| {
        s.clip.receiving == 0 && s.clip.buffered == 0
    })
    .await;
    a_desk.delay_clip_chunks(Duration::ZERO).await;
    // Mac-C, still shared, takes the whole of it.
    wait("Mac-A's large clip on Mac-C", || {
        board_c.text().as_deref() == Some(large.as_str())
    })
    .await;
    assert_ne!(board_b.text().as_deref(), Some(large.as_str()));

    // Keyboard and mouse, both ways: Mac-A's `Status` grants Mac-B
    // nothing, so Mac-B's capture walls Mac-A and Mac-A refuses Mac-B's
    // `Enter`; Mac-A's own capture walls Mac-B, though Mac-B still lets
    // Mac-A in.
    let rights = rights_until("Mac-A's rights for Mac-B gone", b, a.id(), |r| !r.input).await;
    assert!(!rights.clipboard, "{rights:?}");
    until("Mac-A walled for Mac-B", &b_desk, |s| !open(s, a.id())).await;
    let refused = b_desk.enter(a.id()).await;
    assert!(
        refused.as_ref().is_err_and(|e| e.contains("NotGranted")),
        "{refused:?}"
    );
    assert!(
        rights_from(a, b.id())
            .await
            .is_some_and(|r| r.input && r.clipboard)
    );
    until("Mac-B walled for Mac-A", &a_desk, |s| !open(s, b.id())).await;

    // The clipboard, both ways, with Mac-A's helper running for Mac-C: a
    // copy on Mac-A reaches Mac-C and opens no stream to Mac-B, and one on
    // Mac-B reaches Mac-C and not Mac-A.
    let a_view = until("Mac-A reading for Mac-C", &a_desk, |s| {
        s.clip.helper && s.clip.reading
    })
    .await;
    let b_view = b_desk.snapshot().await;
    assert!(b_view.clip.helper && b_view.clip.reading, "{b_view:#?}");
    board_a.copy_text("while off, from Mac-A");
    wait("Mac-A's copy on Mac-C", || {
        board_c.text().as_deref() == Some("while off, from Mac-A")
    })
    .await;
    board_b.copy_text("while off, from Mac-B");
    wait("Mac-B's copy on Mac-C", || {
        board_c.text().as_deref() == Some("while off, from Mac-B")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(board_a.text().as_deref(), Some("while off, from Mac-A"));
    assert_eq!(board_b.text().as_deref(), Some("while off, from Mac-B"));
    let (a_now, b_now) = (a_desk.snapshot().await, b_desk.snapshot().await);
    assert_eq!(a_now.clip.streams_out, a_view.clip.streams_out + 1);
    assert_eq!(b_now.clip.streams_out, b_view.clip.streams_out + 1);
    assert_eq!(a_now.clip.streams_in, a_view.clip.streams_in);
    assert_eq!(b_now.clip.streams_in, b_view.clip.streams_in);
    assert_eq!(
        a_now.clip.delivered.get(&b.id()),
        a_view.clip.delivered.get(&b.id())
    );
    // A clip Mac-B sends anyway, as a Mac that does not wait for the share
    // back does, is refused at its header, though Mac-A's helper runs.
    let nonce = a_now
        .peer(&b.id())
        .and_then(|p| p.inbound_nonce)
        .expect("Mac-B's link to Mac-A");
    let mut older = Raw::clip(
        b,
        a.id(),
        nonce,
        a_now.epoch,
        &Clip::text("not shared"),
        false,
    )
    .await;
    older
        .expect_reset("a clip from Mac-B, not shared", CLIP_REFUSED_CODE)
        .await;
    until("Mac-A counted the refusal", &a_desk, |s| {
        s.clip.refused == a_now.clip.refused + 1
    })
    .await;
    assert_eq!(board_a.text().as_deref(), Some("while off, from Mac-A"));

    // Mac-C still crosses both ways.
    c_desk.enter(a.id()).await.expect("Mac-A admits Mac-C");
    c_desk.leave().await;
    a_desk.enter(c.id()).await.expect("Mac-C admits Mac-A");
    a_desk.leave().await;

    // On again: both ways, with no new invite.
    owner(a, Op::SetRights(grant(b.id(), true))).await.unwrap();
    assert!(status(b).await.invites.is_empty());
    rights_until("Mac-A's rights for Mac-B back", b, a.id(), |r| {
        r.input && r.clipboard
    })
    .await;
    until("Mac-B a destination again", &a_desk, |s| open(s, b.id())).await;
    until("Mac-A a destination again", &b_desk, |s| open(s, a.id())).await;
    mesh_clip_ready("every Mac sharing again", &all).await;
    board_b.copy_text("after, from Mac-B");
    wait("Mac-B's copy on Mac-A again", || {
        board_a.text().as_deref() == Some("after, from Mac-B")
    })
    .await;
    board_a.copy_text("after, from Mac-A");
    wait("Mac-A's copy on Mac-B again", || {
        board_b.text().as_deref() == Some("after, from Mac-A")
    })
    .await;

    // Off while Mac-A is on Mac-B: Mac-A comes home with GRANT_REVOKED
    // within 250 ms, as Mac-B was sent home, and Mac-B's seat is free.
    a_desk.enter(b.id()).await.expect("Mac-B admits Mac-A");
    owner(a, Op::SetRights(grant(b.id(), false))).await.unwrap();
    let off = Instant::now();
    within("Mac-A home from Mac-B", &a_desk, off, limit, |s| {
        s.source == SourceView::Home
    })
    .await;
    let left = until("Mac-B's seat free", &b_desk, |s| s.visitor.is_none()).await;
    assert!(
        matches!(
            left.last_end,
            Some(
                EndCause::ReleasedAll(Reason::GrantRevoked) | EndCause::Left(Reason::GrantRevoked)
            )
        ),
        "{left:#?}"
    );
    until("Mac-B walled for Mac-A again", &a_desk, |s| {
        !open(s, b.id())
    })
    .await;
    for mac in &macs {
        mac.shutdown().await;
    }
}

/// Between Add and Allow no clip goes anywhere (ADR 0017): Mac-A shares
/// with Mac-B, whose `Status` grants Mac-A no clipboard until Mac-B's owner
/// allows it, so Mac-A reads no copy and opens no clip stream that Mac-B's
/// fence would refuse. Once allowed, copies cross both ways.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clipboard_waits_until_the_peer_shares_back() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(b, true);
    let (board_a, board_b) = (FakePasteboard::new(), FakePasteboard::new());
    let a_desk = clip_desk(a, "A", &board_a).await;
    let b_desk = clip_desk(b, "B", &board_b).await;
    share_clipboard(a, &[b.id()]).await;
    let started = Instant::now();
    while status(b).await.invites.is_empty() {
        assert!(
            started.elapsed() < PATIENCE,
            "timed out waiting for the invite"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Mac-A's helper runs, and Mac-B is available to it, but Mac-B has not
    // shared back.
    let waiting = until("Mac-B available, not sharing back", &a_desk, |s| {
        s.clip.helper
            && s.peer(&b.id())
                .is_some_and(|p| p.clip && p.status.as_ref().is_some_and(Vec::is_empty))
    })
    .await;
    assert!(!waiting.clip.reading, "{waiting:#?}");
    assert!(rights_from(a, b.id()).await.is_some_and(|r| !r.clipboard));
    assert!(!b_desk.snapshot().await.clip.helper);
    board_a.copy_text("too early");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(board_b.text(), None);
    let b_view = b_desk.snapshot().await;
    assert_eq!(
        (b_view.clip.streams_in, b_view.clip.refused),
        (0, 0),
        "{b_view:#?}"
    );
    assert!(a_desk.snapshot().await.clip.refused_by.is_empty());

    // Mac-B's owner allows Mac-A.
    owner(b, Op::AcceptInvite(grant(a.id(), true)))
        .await
        .unwrap();
    clip_ready("Mac-A sending to Mac-B", &a_desk, &board_a, &[b.id()]).await;
    clip_ready("Mac-B sending to Mac-A", &b_desk, &board_b, &[a.id()]).await;
    board_a.copy_text("allowed, from Mac-A");
    wait("Mac-A's copy on Mac-B", || {
        board_b.text().as_deref() == Some("allowed, from Mac-A")
    })
    .await;
    board_b.copy_text("allowed, from Mac-B");
    wait("Mac-B's copy on Mac-A", || {
        board_a.text().as_deref() == Some("allowed, from Mac-B")
    })
    .await;
    assert!(a_desk.snapshot().await.clip.refused_by.is_empty());
    a.shutdown().await;
    b.shutdown().await;
}

/// A peer that lets this Mac's keyboard and mouse in but not its
/// clipboard, as a Mac before archived ADR 0455 does until its owner turns its
/// clipboard right for this Mac on (archived ADR 0455 §6). Mac-B, played by the
/// test, declares CLIP and says it is available with `{input: true,
/// clipboard: false}`. Mac-A treats it as a destination, shows those
/// rights in `DeskStatus`, runs its helper without reading, and opens no
/// clip stream to it after a copy.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn older_peer_without_clipboard_gets_no_clip_stream() {
    let board_a = FakePasteboard::new();
    let (macs, a_desk, mut raw, mut diverted) = raw_target_with(Some(&board_a)).await;
    let (a, b) = (&macs[0], &macs[1]);
    let started = Instant::now();
    let mut seq = 2;
    let view = loop {
        let view = a_desk.snapshot().await;
        if open(&view, b.id())
            && view.clip.helper
            && view
                .peer(&b.id())
                .is_some_and(|p| p.clip && p.status.as_ref().is_some_and(Vec::is_empty))
        {
            break view;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "Mac-B never a destination: {view:#?}"
        );
        raw.heartbeat(seq, 0).await;
        seq += 1;
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert!(!view.clip.reading, "{view:#?}");
    let rights = rights_from(a, b.id()).await.expect("Mac-B's rights");
    assert!(rights.input && !rights.clipboard, "{rights:?}");

    // Mac-A's input stream to Mac-B came before the copy; it stays open.
    let mut before = Vec::new();
    while let Ok(stream) = diverted.try_recv() {
        before.push(stream);
    }
    let reads = board_a.reads();
    board_a.copy_text("for an older Mac");
    for _ in 0..3 {
        raw.heartbeat(seq, 0).await;
        seq += 1;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let view = a_desk.snapshot().await;
    assert!(open(&view, b.id()), "{view:#?}");
    assert_eq!(
        (view.clip.streams_out, view.clip.sending, view.clip.pending),
        (0, 0, 0),
        "{view:#?}"
    );
    assert_eq!(board_a.reads(), reads);
    while let Ok((_, send, recv)) = diverted.try_recv() {
        let mut stream = Raw {
            send,
            recv,
            framer: Framer::new(wire::MAX_CONTROL_FRAME),
        };
        let role = stream
            .expect("a new stream's Hello", |f| match f {
                F::Hello(hello) => Some(hello.role),
                _ => None,
            })
            .await;
        assert_ne!(role, proto::Role::Clip as i32, "a clip stream to Mac-B");
    }
    drop(before);
    a.shutdown().await;
    b.shutdown().await;
}

/// `AddMember` with the share off, as an older CLI's `add --no-input`
/// sends it, stores the entry as sent, never widened, with its colour, and
/// still sends the Mac an invite (ADR 0017).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn add_member_keeps_share_as_sent() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    share(b, true);
    let _desks = (desk(a, "A").await, desk(b, "B").await);
    add(a, b.id(), false).await;
    let started = Instant::now();
    while status(b).await.invites.is_empty() {
        assert!(started.elapsed() < PATIENCE, "the invite never arrived");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let shown = status(a).await;
    assert_eq!(shown.policy.unwrap().grants, [grant(b.id(), false)]);
    assert_eq!(shown.color_slots.get(&b.id().to_hex()), Some(&0));
    assert!(!a.policy().read().unwrap().desk.grants[&b.id()].share);
    a.shutdown().await;
    b.shutdown().await;
}

/// The relay rule covers the clipboard (ADR 0017). The sender sends no
/// clip over a relayed path to a Mac that does not admit over one, and the
/// receiver refuses a clip that came over a relayed path while its own
/// "Allow sharing over relay connections" is off, and takes it once on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clipboard_refused_over_relay_unless_allowed() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share_clipboard(a, &[b.id()]).await;
    share_clipboard(b, &[a.id()]).await;
    let (board_a, board_b) = (FakePasteboard::new(), FakePasteboard::new());
    let a_desk = clip_desk(a, "A", &board_a).await;
    let b_desk = clip_desk(b, "B", &board_b).await;
    paired(&a_desk, a.id(), &b_desk, b.id()).await;
    clip_ready("Mac-A sharing its clipboard", &a_desk, &board_a, &[b.id()]).await;
    clip_ready("Mac-B sharing its clipboard", &b_desk, &board_b, &[a.id()]).await;
    let no_relay = v1::DeskOptions {
        allow_relay: Some(false),
        ..v1::DeskOptions::default()
    };
    owner(b, Op::SetOptions(no_relay)).await.unwrap();
    rights_until("Mac-B admitting over no relay", a, b.id(), |r| !r.relay).await;

    // The sender's half: Mac-A's path to Mac-B reads relayed, and Mac-B
    // does not admit over one, so Mac-A reads no copy for it.
    a_desk.relayed(b.id(), true).await;
    until("Mac-A reading no copy", &a_desk, |s| !s.clip.reading).await;
    let sent = a_desk.snapshot().await.clip.streams_out;
    board_a.copy_text("over a relay");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(a_desk.snapshot().await.clip.streams_out, sent);
    assert_ne!(board_b.text().as_deref(), Some("over a relay"));
    a_desk.relayed(b.id(), false).await;

    // The receiver's half: Mac-B's path to Mac-A reads relayed, and a clip
    // stream from Mac-A is refused at its header.
    b_desk.relayed(a.id(), true).await;
    let b_view = b_desk.snapshot().await;
    assert!(b_view.clip.helper, "{b_view:#?}");
    let nonce = b_view
        .peer(&a.id())
        .and_then(|p| p.inbound_nonce)
        .expect("Mac-A's link to Mac-B");
    let refused = b_view.clip.refused;
    let mut raw = Raw::clip(
        a,
        b.id(),
        nonce,
        b_view.epoch,
        &Clip::text("relayed"),
        false,
    )
    .await;
    raw.expect_reset("a clip over a relayed path", CLIP_REFUSED_CODE)
        .await;
    until("Mac-B counted the refusal", &b_desk, |s| {
        s.clip.refused == refused + 1
    })
    .await;
    assert_ne!(board_b.text().as_deref(), Some("relayed"));

    // Once Mac-B allows relaying, the same clip is taken.
    let relay = v1::DeskOptions {
        allow_relay: Some(true),
        ..v1::DeskOptions::default()
    };
    owner(b, Op::SetOptions(relay)).await.unwrap();
    let _raw = Raw::clip(
        a,
        b.id(),
        nonce,
        b_view.epoch,
        &Clip::text("relayed"),
        false,
    )
    .await;
    wait("the relayed clip on Mac-B", || {
        board_b.text().as_deref() == Some("relayed")
    })
    .await;
    a.shutdown().await;
    b.shutdown().await;
}

/// A policy from before archived ADR 0455 is read once at start (ADR 0017): each
/// entry's share is its keyboard-and-mouse right, `send_clipboard` is
/// dropped, the stored policy is rewritten in the new form, and the
/// one-time notice shows until the owner dismisses it, after which a
/// restart does not bring it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn older_policy_read_once_with_a_notice() {
    let mut macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")])
        .await
        .into_iter();
    let (a, b) = (macs.next().unwrap(), macs.next().unwrap());
    add(&a, b.id(), true).await;
    let mut stored: serde_json::Value =
        serde_json::from_slice(&a.store().meta("policy").unwrap().unwrap()).unwrap();
    let desk = &mut stored["desk"];
    desk["send_clipboard"] = serde_json::json!(false);
    let entry = &mut desk["grants"][b.id().to_hex()];
    entry["clipboard"] = serde_json::json!(false);
    entry["displays"] = serde_json::json!(false);
    a.store()
        .set_meta("policy", &serde_json::to_vec(&stored).unwrap())
        .unwrap();

    let a = restart(a).await;
    let shown = status(&a).await.policy.unwrap();
    assert!(shown.clipboard_notice, "{shown:#?}");
    assert_eq!(shown.grants, [grant(b.id(), true)]);
    let raw: serde_json::Value =
        serde_json::from_slice(&a.store().meta("policy").unwrap().unwrap()).unwrap();
    assert!(raw["desk"].get("send_clipboard").is_none(), "{raw}");
    assert_eq!(
        raw["desk"]["grants"][b.id().to_hex()]["clipboard"],
        serde_json::json!(true)
    );

    let dismissed = owner(&a, Op::DismissClipboardNotice(true)).await.unwrap();
    assert!(!dismissed.policy.unwrap().clipboard_notice);
    let a = restart(a).await;
    let shown = status(&a).await.policy.unwrap();
    assert!(!shown.clipboard_notice, "{shown:#?}");
    assert_eq!(shown.grants, [grant(b.id(), true)]);
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// Live displays and placement (ADR 0017)
// ---------------------------------------------------------------------------

/// The display of a Mac set up by [`desk`], on the desk.
fn frame_of(snapshot: &DeskSnapshot, mac: &Mac) -> muster_desk::Rect {
    panel(snapshot, mac.id(), &format!("{}-display", &mac.name[4..])).frame
}

/// One `place`, run on either Mac, puts a Mac on any side of the other, in
/// either order, and both Macs hold it at once: no poll or hold to wait
/// for (ADR 0017).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn place_reaches_both_macs_at_once() {
    let (macs, a_desk, b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let desks = [(&a_desk, a.id()), (&b_desk, b.id())];
    for (on, moved, side, of) in [
        (a, b, v1::DeskSide::Left, a),
        (b, b, v1::DeskSide::Above, a),
        (a, a, v1::DeskSide::Right, b),
        (b, a, v1::DeskSide::Below, b),
    ] {
        let before = a_desk.snapshot().await.layout;
        let started = Instant::now();
        owner(
            on,
            Op::Place(v1::DeskPlace {
                device_id: moved.id().to_hex(),
                side: side as i32,
                of: of.id().to_hex(),
            }),
        )
        .await
        .expect("placed");
        let placed = converge("the placement", &desks, |s| {
            s.layout.lamport > before.lamport
        })
        .await;
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{} {side:?} of {}: {:?}",
            moved.name,
            of.name,
            started.elapsed()
        );
        // One revision: the Mac that placed a moment ago on the other side
        // does not place over a newer placement (ADR 0017).
        assert_eq!(
            placed.layout.lamport,
            before.lamport + 1,
            "{} {side:?} of {}: {placed:#?}",
            moved.name,
            of.name
        );
        let (m, o) = (frame_of(&placed, moved), frame_of(&placed, of));
        let beside = match side {
            v1::DeskSide::Left => m.max_x() == o.x && m.y == o.y,
            v1::DeskSide::Right => m.x == o.max_x() && m.y == o.y,
            v1::DeskSide::Above => m.max_y() == o.y && m.x == o.x,
            v1::DeskSide::Below => m.y == o.max_y() && m.x == o.x,
            v1::DeskSide::Unknown => unreachable!(),
        };
        assert!(
            beside,
            "{} {side:?} of {}: {placed:#?}",
            moved.name, of.name
        );
    }

    // A Mac beside itself, a Mac not on the desk and no side are refused.
    let refused = [
        v1::DeskPlace {
            device_id: a.id().to_hex(),
            side: v1::DeskSide::Left as i32,
            of: a.id().to_hex(),
        },
        v1::DeskPlace {
            device_id: b.id().to_hex(),
            side: v1::DeskSide::Left as i32,
            of: DeviceId([9; 32]).to_hex(),
        },
        v1::DeskPlace {
            device_id: b.id().to_hex(),
            side: v1::DeskSide::Unknown as i32,
            of: a.id().to_hex(),
        },
    ];
    let before = a_desk.snapshot().await.layout;
    for place in refused {
        let answer = owner(a, Op::Place(place.clone())).await;
        assert!(answer.is_err(), "{place:?}: {answer:?}");
    }
    assert_eq!(a_desk.snapshot().await.layout, before);
    a.shutdown().await;
    b.shutdown().await;
}

/// The target's half of a crossing right after a new layout revision
/// (ADR 0017). A source refused for stale geometry holds the target off
/// until it hears a `Status` from it (`Holds::status`, tested in
/// `capture.rs`); this raw source keeps no hold, so the test checks what
/// the target sends. A new revision sends `Status` again on every inbound
/// link, even unchanged, and an `Enter` refused under an older revision
/// is followed by a `Status` too, since the one for the new revision may
/// have gone out before that `Enter` came. An `Enter` under the new
/// revision is admitted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn new_layout_sends_status_again() {
    let (macs, a_desk, _b_desk, before) = raw_fixture().await;
    let (a, b) = (&macs[0], &macs[1]);
    let mut raw = Raw::link(b, a.id(), 31).await;
    raw.expect("Mac-A's Status", |f| {
        matches!(f, F::Status(_)).then_some(())
    })
    .await;

    let started = Instant::now();
    owner(
        a,
        Op::Place(v1::DeskPlace {
            device_id: b.id().to_hex(),
            side: v1::DeskSide::Left as i32,
            of: a.id().to_hex(),
        }),
    )
    .await
    .expect("placed");
    raw.expect("Mac-A's Status again", |f| {
        matches!(f, F::Status(_)).then_some(())
    })
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );

    // An Enter under the old revision, after that Status, is refused for
    // stale geometry, and a Status follows the Refuse within a few ticks.
    raw.heartbeat(1, 0).await;
    assert_eq!(
        raw.enter(1, center(&before, a.id()), &before).await,
        Err(proto::Reason::StaleGeometry as i32)
    );
    let refused = Instant::now();
    let deadline = refused + Duration::from_secs(1);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match raw.next(left).await {
            Next::Frame(F::Status(_)) => break,
            Next::Frame(_) => {}
            other => panic!(
                "no Status within {:?} of the Refuse: {other:?}",
                refused.elapsed()
            ),
        }
    }
    assert!(
        refused.elapsed() < Duration::from_millis(500),
        "{:?}",
        refused.elapsed()
    );

    // One under the new revision is admitted.
    let after = until("the placement on Mac-A", &a_desk, |s| {
        s.layout != before.layout
    })
    .await;
    raw.enter(2, center(&after, a.id()), &after)
        .await
        .expect("admitted under the new revision");
    a.shutdown().await;
    b.shutdown().await;
}

/// The first document above `lamport` that Mac-A sends on a raw link
/// within `within`, if any; its other frames are read and dropped.
async fn doc_above(raw: &mut Raw, lamport: u64, within: Duration) -> Option<muster_desk::DeskDoc> {
    let deadline = Instant::now() + within;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match raw.next(left).await {
            Next::Frame(F::Doc(doc)) => {
                let doc = wire::doc_from_wire(&doc).unwrap();
                if doc.layout.lamport > lamport {
                    return Some(doc);
                }
            }
            Next::Frame(_) => {}
            Next::Timeout => return None,
            other => panic!("the link ended: {other:?}"),
        }
    }
}

/// Mac-A's owner places Mac-B above Mac-A; the document Mac-A sends for it
/// on a raw link, one lamport above `held`.
async fn place_b_above_a(a: &Mac, b: &Mac, raw: &mut Raw, held: Stamp) -> muster_desk::DeskDoc {
    owner(
        a,
        Op::Place(v1::DeskPlace {
            device_id: b.id().to_hex(),
            side: v1::DeskSide::Above as i32,
            of: a.id().to_hex(),
        }),
    )
    .await
    .expect("placed");
    let placed = doc_above(raw, held.lamport, Duration::from_secs(5))
        .await
        .expect("Mac-A's placement");
    assert_eq!(
        placed.layout,
        Stamp {
            lamport: held.lamport + 1,
            author: a.id(),
        }
    );
    placed
}

/// Mac-B, played by the test, sends `doc`: Mac-A writes no layout over it
/// for 500 ms, and holds it. A Mac that adopts and places again does both
/// in one step, so it never holds `doc`.
async fn stands(raw: &mut Raw, a_desk: &DeskHandle, doc: &muster_desk::DeskDoc, what: &str) {
    raw.write(F::Doc(wire::doc_to_wire(doc)), StreamRole::Control)
        .await;
    let over = doc_above(raw, doc.layout.lamport, Duration::from_millis(500)).await;
    assert_eq!(over, None, "{what}");
    until(what, a_desk, |s| s.layout == doc.layout).await;
}

/// The placement guard (ADR 0017, critic U3-1), with the test playing
/// Mac-B. A re-arrange of the layout before a placement, written without
/// seeing it at the placement's lamport and winning on its author, is
/// placed over once, above both; a second one is left. A layout Mac-B's
/// owner applied at the same time, a layout written above the placement,
/// and a re-arrange from before it that arrives after the guard's 2 s all
/// stand: the guard never undoes another Mac's later or deliberate write.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn placement_guard_places_again_only_over_an_unseen_rearrange() {
    let (macs, a_desk, mut raw, _diverted) = raw_target().await;
    let (a, b) = (&macs[0], &macs[1]);
    // An author above every Mac's, so that Mac-B's layout wins a tie.
    let high = |lamport| Stamp {
        lamport,
        author: DeviceId([0xff; 32]),
    };
    let held = a_desk.snapshot().await.layout;
    let row = loop {
        let doc = doc_above(
            &mut raw,
            held.lamport.saturating_sub(1),
            Duration::from_secs(5),
        )
        .await
        .expect("Mac-A's layout of both Macs");
        if doc.layout == held {
            break doc;
        }
    };
    // Mac-B's layout of the two Macs side by side, as of `lamport`.
    let from_b = |lamport, applied: &[muster_desk::doc::AppliedTile], run| muster_desk::DeskDoc {
        layout: high(lamport),
        tiles: row.tiles.clone(),
        applied: applied.to_vec(),
        run,
    };

    // Mac-B re-arranges the row before it hears of the placement: Mac-A
    // places again, once, one lamport above both.
    let placed = place_b_above_a(a, b, &mut raw, row.layout).await;
    let undo = from_b(placed.layout.lamport, &row.applied, placed.run);
    raw.write(F::Doc(wire::doc_to_wire(&undo)), StreamRole::Control)
        .await;
    let again = doc_above(&mut raw, placed.layout.lamport, Duration::from_secs(1))
        .await
        .expect("Mac-A places again");
    assert_eq!(
        again.layout,
        Stamp {
            lamport: placed.layout.lamport + 1,
            author: a.id(),
        }
    );
    assert_eq!(again.tiles, placed.tiles);
    until("Mac-A holds the placement again", &a_desk, |s| {
        s.layout == again.layout
    })
    .await;
    raw.heartbeat(2, 0).await;

    // A second one, still from before the placement, is left.
    let undo = from_b(again.layout.lamport, &row.applied, again.run);
    stands(&mut raw, &a_desk, &undo, "a second undo").await;
    raw.heartbeat(3, 0).await;

    // Mac-B's owner applies the row at the same time as a placement: an
    // arrangement of its own, with an applied layer of its own.
    let placed = place_b_above_a(a, b, &mut raw, undo.layout).await;
    let applied: Vec<muster_desk::doc::AppliedTile> = row
        .tiles
        .iter()
        .map(|t| muster_desk::doc::AppliedTile {
            device: t.device,
            uuid: t.uuid.clone(),
            frame: t.frame,
            local: muster_desk::Rect::new(0.0, 0.0, t.frame.width, t.frame.height),
        })
        .collect();
    assert_ne!(applied, row.applied);
    let apply = from_b(placed.layout.lamport, &applied, placed.run);
    stands(&mut raw, &a_desk, &apply, "Mac-B's Apply").await;
    raw.heartbeat(4, 0).await;

    // A layout written above a placement stands, whatever its applied layer.
    let placed = place_b_above_a(a, b, &mut raw, apply.layout).await;
    let later = from_b(placed.layout.lamport + 1, &applied, placed.run);
    stands(&mut raw, &a_desk, &later, "a later layout").await;

    // After the guard's 2 s, a re-arrange from before a placement stands.
    let placed = place_b_above_a(a, b, &mut raw, later.layout).await;
    for seq in 5..10 {
        raw.heartbeat(seq, 0).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    raw.heartbeat(10, 0).await;
    let late = from_b(placed.layout.lamport, &applied, placed.run);
    stands(&mut raw, &a_desk, &late, "a re-arrange after the guard").await;
    a.shutdown().await;
    b.shutdown().await;
}

/// `DeskStatus` shows every layout and applied tile with its native
/// rectangle and built-in flag, on both Macs: from this Mac's own displays
/// and from the other Mac's inventory. `muster desk status` prints the
/// layout in this Mac's coordinates from them. A built-in flag read late
/// reaches the other Mac without a new layout revision (ADR 0017).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn status_tiles_carry_native_rectangles_and_built_in() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    mesh(&[a, b]).await;
    // Mac-A's first read does not say which display is built in yet.
    let a_desk = a
        .start_desk(FakeAdapter::ready(vec![
            display("A-display", 0.0, 1000.0, 700.0),
            display("A-side", 1000.0, 800.0, 600.0),
        ]))
        .await;
    let b_desk = desk(b, "B").await;
    let desks = [(&a_desk, a.id()), (&b_desk, b.id())];
    let met = converge("both Macs", &desks, |s| s.panels.len() == 3).await;

    // The flag comes: Mac-B hears it with Mac-A's next inventory, and
    // neither Mac writes a layout revision for it.
    a_desk
        .set_displays(vec![
            FakeDisplay {
                built_in: true,
                ..display("A-display", 0.0, 1000.0, 700.0)
            },
            display("A-side", 1000.0, 800.0, 600.0),
        ])
        .await;
    assert_eq!(a_desk.snapshot().await.layout, met.layout);
    let started = Instant::now();
    loop {
        let doc = status(b).await.doc.expect("the layout");
        if doc
            .tiles
            .iter()
            .any(|t| t.uuid == "A-display" && t.built_in)
        {
            break;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "Mac-B never heard of the flag: {doc:#?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(a_desk.snapshot().await.layout, met.layout);
    assert_eq!(b_desk.snapshot().await.layout, met.layout);

    let rect = |x, width, height| {
        Some(v1::DeskRect {
            x,
            y: 0.0,
            width,
            height,
        })
    };
    let native = [
        (a.id(), "A-display", rect(0.0, 1000.0, 700.0), true),
        (a.id(), "A-side", rect(1000.0, 800.0, 600.0), false),
        (b.id(), "B-display", rect(0.0, 1000.0, 700.0), false),
    ];
    let check = |tiles: &[v1::DeskTile], on: &Mac, what: &str| {
        assert_eq!(
            tiles.len(),
            native.len(),
            "{what} on {}: {tiles:#?}",
            on.name
        );
        for (device, uuid, local, built_in) in &native {
            let tile = tiles
                .iter()
                .find(|t| t.device_id == device.to_hex() && t.uuid == *uuid)
                .unwrap_or_else(|| panic!("{uuid} not in the {what} on {}: {tiles:#?}", on.name));
            assert_eq!(tile.local, *local, "{uuid} in the {what} on {}", on.name);
            assert_eq!(
                tile.built_in, *built_in,
                "{uuid} in the {what} on {}",
                on.name
            );
        }
    };
    for mac in [a, b] {
        let doc = status(mac).await.doc.expect("the layout");
        check(&doc.tiles, mac, "layout");
    }

    // Applied tiles carry them too.
    owner(
        b,
        Op::Place(v1::DeskPlace {
            device_id: b.id().to_hex(),
            side: v1::DeskSide::Right as i32,
            of: a.id().to_hex(),
        }),
    )
    .await
    .expect("placed");
    converge("the placement", &desks, |s| {
        s.layout.lamport > met.layout.lamport
    })
    .await;
    for mac in [a, b] {
        let doc = status(mac).await.doc.expect("the layout");
        check(&doc.tiles, mac, "layout");
        check(&doc.applied, mac, "applied layer");
    }
    a.shutdown().await;
    b.shutdown().await;
}

/// Two Macs that meet with layouts of their own end with the same layout,
/// the lower `DeviceId` at its native coordinates and the other beside it,
/// even when the other's own layout is newer (ADR 0017).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pair_layout_converges_whatever_lamport() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(a, true);
    share(b, true);
    let (a_desk, b_desk) = (desk(a, "A").await, desk(b, "B").await);
    let (low, high) = if a.id() < b.id() { (a, b) } else { (b, a) };
    let (low_desk, high_desk) = if a.id() < b.id() {
        (&a_desk, &b_desk)
    } else {
        (&b_desk, &a_desk)
    };
    // The higher Mac writes newer layouts of its own first.
    let low_solo = until("the lower Mac's own layout", low_desk, |s| {
        s.panels.len() == 1
    })
    .await;
    let name = format!("{}-display", &high.name[4..]);
    for width in [1001.0, 1002.0, 1003.0, 1004.0, 1000.0] {
        high_desk
            .set_displays(vec![display(&name, 0.0, width, 700.0)])
            .await;
    }
    until("the higher Mac's newer layouts", high_desk, |s| {
        s.panels.len() == 1
            && s.panels[0].frame.width == 1000.0
            && s.layout.lamport > low_solo.layout.lamport + 2
    })
    .await;

    add(a, b.id(), true).await;
    add(b, a.id(), true).await;
    let met = paired(&a_desk, a.id(), &b_desk, b.id()).await;
    assert_eq!(
        frame_of(&met, low),
        muster_desk::Rect::new(0.0, 0.0, 1000.0, 700.0)
    );
    assert_eq!(
        frame_of(&met, high),
        muster_desk::Rect::new(1000.0, 0.0, 1000.0, 700.0)
    );
    a.shutdown().await;
    b.shutdown().await;
}

/// A display plugged into a Mac whose sharing is off reaches the other
/// Mac's layout within the 1 s poll, with no restart, and the Mac stays
/// paused (ADR 0017).
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn threaded_paused_hotplug_reaches_peer() {
    let (macs, a_desk, b_desk) = pair_with(one_display("B")).await;
    let (a, b) = (&macs[0], &macs[1]);
    share(b, false);
    reasons(b, "Mac-B paused", has(v1::DeskReason::Paused)).await;
    let before = a_desk.snapshot().await.layout;

    let started = Instant::now();
    b_desk
        .set_displays(vec![
            display("B-display", 0.0, 1000.0, 700.0),
            display("B-side", 1000.0, 800.0, 600.0),
        ])
        .await;
    let plugged = until("Mac-B's second display on Mac-A", &a_desk, |s| {
        s.panels
            .iter()
            .any(|p| p.device == b.id() && uuid(p) == "B-side")
    })
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert!(plugged.layout.lamport > before.lamport);
    // Mac-B holds the same layout, and it is still paused.
    let started = Instant::now();
    loop {
        let (sa, sb) = (a_desk.snapshot().await, b_desk.snapshot().await);
        if sa.layout == sb.layout && sa.panels == sb.panels && sb.panels.len() == 3 {
            break;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "the layouts never agreed: {sa:#?} {sb:#?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(status(b).await.mode, v1::DeskMode::Paused as i32);
    a.shutdown().await;
    b.shutdown().await;
}

// ---------------------------------------------------------------------------
// Desk lanes (ADR 0017)
// ---------------------------------------------------------------------------

/// The interface each Mac's fake table names: on loopback, 127.0.0.1 stands
/// in for a Thunderbolt Bridge address, as in muster-net's lane tests.
const LANE: &str = "lo0";

/// A Mac's interface table with one interface on loopback, whose link the
/// test unplugs and plugs back in.
struct Interfaces {
    interfaces: std::sync::Mutex<Vec<LocalInterface>>,
    changes: std::sync::Mutex<Option<mpsc::UnboundedSender<InterfaceChange>>>,
}

impl Interfaces {
    fn new(name: &str, kind: LaneKind) -> Arc<Self> {
        Arc::new(Self {
            interfaces: std::sync::Mutex::new(vec![LocalInterface {
                index: 1,
                name: name.into(),
                kind,
                up: true,
                v4: vec![Ipv4Addr::LOCALHOST],
                v6_link_local: Vec::new(),
                members: Vec::new(),
            }]),
            changes: std::sync::Mutex::new(None),
        })
    }

    fn thunderbolt() -> Arc<Self> {
        Self::new(LANE, LaneKind::Thunderbolt)
    }

    /// The link goes down or comes back, and the kernel says so.
    fn set_up(&self, up: bool) {
        let name = {
            let mut interfaces = self.interfaces.lock().unwrap();
            interfaces[0].up = up;
            interfaces[0].name.clone()
        };
        if let Some(changes) = self.changes.lock().unwrap().as_ref() {
            let _ = changes.send(InterfaceChange {
                touched: vec![name],
            });
        }
    }
}

impl InterfaceSource for Interfaces {
    fn snapshot(&self) -> Vec<LocalInterface> {
        self.interfaces.lock().unwrap().clone()
    }

    fn watch(&self) -> Option<mpsc::UnboundedReceiver<InterfaceChange>> {
        let (sender, receiver) = mpsc::unbounded_channel();
        *self.changes.lock().unwrap() = Some(sender);
        Some(receiver)
    }
}

/// Both Macs' links to each other run on the desk lane, input streams
/// included, and each Mac learned the pair's Thunderbolt binding.
async fn on_lane(a: &DeskHandle, a_id: DeviceId, b: &DeskHandle, b_id: DeviceId) {
    let laned = |peer: DeviceId| {
        move |s: &DeskSnapshot| {
            s.peer(&peer).is_some_and(|p| {
                p.outbound
                    && p.outbound_input
                    && p.inbound
                    && p.inbound_input
                    && p.outbound_carrier.as_deref() == Some(LANE)
                    && p.inbound_carrier.as_deref() == Some(LANE)
                    && p.learned
            })
        }
    };
    until("Mac-A's links on the lane", a, laned(b_id)).await;
    until("Mac-B's links on the lane", b, laned(a_id)).await;
}

/// Both Macs' links to each other run over PeerLink.
async fn on_peerlink(a: &DeskHandle, a_id: DeviceId, b: &DeskHandle, b_id: DeviceId) {
    let linked = |peer: DeviceId| {
        move |s: &DeskSnapshot| {
            s.peer(&peer).is_some_and(|p| {
                p.outbound
                    && p.inbound
                    && p.outbound_carrier.as_deref() == Some("peerlink")
                    && p.inbound_carrier.as_deref() == Some("peerlink")
            })
        }
    };
    until("Mac-A's links over PeerLink", a, linked(b_id)).await;
    until("Mac-B's links over PeerLink", b, linked(a_id)).await;
}

/// Mac-A and Mac-B, each with a Thunderbolt interface on loopback, paired
/// on their desk lane; Mac-A's interface table, to unplug.
async fn laned_pair() -> (
    Vec<Mac>,
    DeskHandle,
    DeskHandle,
    DeskSnapshot,
    Arc<Interfaces>,
) {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    let a_lo0 = Interfaces::thunderbolt();
    a.node().set_interface_source(a_lo0.clone());
    b.node().set_interface_source(Interfaces::thunderbolt());
    mesh(&[a, b]).await;
    let a_desk = desk(a, "A").await;
    let b_desk = desk(b, "B").await;
    let desk_view = paired(&a_desk, a.id(), &b_desk, b.id()).await;
    on_lane(&a_desk, a.id(), &b_desk, b.id()).await;
    (macs, a_desk, b_desk, desk_view, a_lo0)
}

/// This Mac's `DeskPeerStatus` for `peer`.
fn peer_status(status: &v1::DeskStatus, peer: DeviceId) -> v1::DeskPeerStatus {
    status
        .peers
        .iter()
        .find(|p| p.device_id == peer.to_hex())
        .cloned()
        .unwrap_or_default()
}

/// This Mac's `DeskPeerStatus` for `peer` once `check` holds.
async fn peer_until(
    mac: &Mac,
    peer: DeviceId,
    what: &str,
    check: impl Fn(&v1::DeskPeerStatus) -> bool,
) -> v1::DeskPeerStatus {
    let started = Instant::now();
    loop {
        let shown = peer_status(&status(mac).await, peer);
        if check(&shown) {
            return shown;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "{} never read {what}: {shown:#?}",
            mac.name
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// This Mac's `DeskStatus`, diagnostics included, once `check` holds.
async fn status_until(
    mac: &Mac,
    what: &str,
    check: impl Fn(&v1::DeskStatus) -> bool,
) -> v1::DeskStatus {
    let started = Instant::now();
    loop {
        let shown = status(mac).await;
        if check(&shown) {
            return shown;
        }
        assert!(
            started.elapsed() < PATIENCE,
            "{} never read {what}: {:#?}",
            mac.name,
            shown.diagnostics
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Unavailable, `INTERFACE_DOWN` first.
fn reads_interface_down(shown: &v1::DeskPeerStatus) -> bool {
    shown.availability == v1::DeskAvailability::Unavailable as i32
        && shown.reasons.first() == Some(&(v1::DeskReason::InterfaceDown as i32))
}

/// `peer` reads unavailable on this Mac, `INTERFACE_DOWN` first.
async fn interface_down(mac: &Mac, peer: DeviceId) -> v1::DeskPeerStatus {
    peer_until(mac, peer, "INTERFACE_DOWN", reads_interface_down).await
}

/// The link's history has an interruption by its lane going down.
fn lane_went_down(status: &v1::DeskStatus, peer: DeviceId, inbound: bool) -> bool {
    link(status, peer, inbound).history.iter().any(|h| {
        h.kind == v1::DeskHistoryKind::Interruption as i32
            && h.reason == v1::DeskReason::InterfaceDown as i32
    })
}

/// A pair with Thunderbolt moves its links onto the lane and learns it
/// (ADR 0017). The lane going down under a crossing sends the source home
/// with `INTERFACE_DOWN`, its capture recalled, and the target releases
/// everything; neither counts against sharing (R87). Strict once learned,
/// the pair does not fall back to PeerLink: both Macs read unavailable with
/// `INTERFACE_DOWN`. When the link returns the pair links over the lane
/// again and the next push crosses.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lane_down_mid_crossing_comes_home_with_interface_down() {
    let (macs, a_desk, b_desk, desk_view, a_lo0) = laned_pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    // The link's diagnostics appear with its first sample.
    let shown = status_until(a, "the link's carrier", |s| {
        link(s, b.id(), false).carrier == LANE
    })
    .await;
    let lane = peer_status(&shown, b.id()).lane.expect("the pair's lane");
    assert_eq!(lane.state, v1::DeskLaneState::Up as i32);
    assert_eq!(lane.interface, LANE);
    assert_eq!(lane.kind, v1::DeskInterfaceKind::Thunderbolt as i32);
    assert_eq!(
        (lane.binding.as_str(), lane.peer_binding.as_str()),
        ("auto", "auto")
    );
    assert!(lane.learned && lane.required, "{lane:#?}");
    assert!(
        shown
            .interfaces
            .iter()
            .any(|i| i.name == LANE && i.up && i.lane_port != 0),
        "{:#?}",
        shown.interfaces
    );

    armed(&a_desk).await;
    a_desk
        .capture_all(vec![
            captured(b.id(), motion(center(&desk_view, b.id()), 5.0)),
            captured(b.id(), key(0x04, true)),
        ])
        .await;
    let first = sending(&a_desk, b.id()).await;
    wait("the key down", || keys(&b_desk.injected()).len() == 1).await;

    // The Thunderbolt cable comes out: with a kernel event the source is
    // home in about 0.15 s (OPEN-U2).
    let pulled = Instant::now();
    a_lo0.set_up(false);
    let home = until("Mac-A home", &a_desk, |s| s.source == SourceView::Home).await;
    assert!(
        pulled.elapsed() < Duration::from_secs(1),
        "home {:?} after the pull",
        pulled.elapsed()
    );
    assert_eq!(
        home.capture.recalls,
        [(b.id(), ReleaseTrigger::PeerLost)],
        "{home:#?}"
    );
    let freed = until("Mac-B's seat to free", &b_desk, |s| s.visitor.is_none()).await;
    assert_eq!(freed.last_end, Some(EndCause::LinkEnded));
    assert!(b_desk.injected().contains(&Injected::ReleaseAll));
    a_desk.capture(released(b.id())).await;
    assert!(lane_went_down(&status(a).await, b.id(), false));
    assert!(lane_went_down(&status(b).await, a.id(), true));

    // Strict: nothing moves to PeerLink.
    let on_a = interface_down(a, b.id()).await;
    assert!(on_a.lane.as_ref().is_some_and(|l| l.required && l.learned));
    interface_down(b, a.id()).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (desk, peer) in [(&a_desk, b.id()), (&b_desk, a.id())] {
        let view = desk.snapshot().await;
        let p = view.peer(&peer).expect("the peer");
        assert!(!p.outbound && !p.inbound && p.learned, "{p:#?}");
    }
    let policy = status(a).await.policy.unwrap();
    assert!(policy.enabled && policy.stopped_reason.is_empty());

    // The cable goes back in: the pair links over the lane at once, with
    // no backoff left from waiting for it (that reaches 8 s), well within
    // OPEN-U2's 5 s; once Mac-B has sent its `Status` the next push
    // crosses.
    let plugged = Instant::now();
    a_lo0.set_up(true);
    on_lane(&a_desk, a.id(), &b_desk, b.id()).await;
    until("Mac-B open again", &a_desk, |s| open(s, b.id())).await;
    assert!(
        plugged.elapsed() < Duration::from_secs(2),
        "usable {:?} after the link returned",
        plugged.elapsed()
    );
    a_desk
        .capture(captured(b.id(), motion(center(&desk_view, b.id()), 5.0)))
        .await;
    let again = sending(&a_desk, b.id()).await;
    assert!(again > first, "{again} {first}");
    assert_eq!(
        peer_status(&status(a).await, b.id()).availability,
        v1::DeskAvailability::Available as i32
    );
    a.shutdown().await;
    b.shutdown().await;
}

/// Only a desk control link whose `Hello` completed over a Thunderbolt
/// lane teaches the pair its binding; a lane alone does not (ADR 0017).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn learned_only_after_a_desk_hello_over_the_lane() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    a.node().set_interface_source(Interfaces::thunderbolt());
    b.node().set_interface_source(Interfaces::thunderbolt());
    mesh(&[a, b]).await;
    let a_desk = desk(a, "A").await;
    // Mac-B's node wants the lane, but no desk runs there to answer.
    b.node().set_lane_wants(LaneWants {
        binding: LaneBinding::Auto,
        peers: [(a.id(), PeerWant::default())].into_iter().collect(),
    });
    wait("the lane", || a.node().lane(&b.id()).is_some()).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let bare = a_desk.snapshot().await;
    assert!(
        bare.peer(&b.id()).is_none_or(|p| !p.learned && !p.outbound),
        "{bare:#?}"
    );
    let lane = peer_status(&status(a).await, b.id())
        .lane
        .expect("the pair's lane");
    assert_eq!(lane.state, v1::DeskLaneState::Up as i32);
    assert!(!lane.learned && !lane.required, "{lane:#?}");

    // With the desk on Mac-B the first `Hello` over the lane teaches both.
    let b_desk = desk(b, "B").await;
    on_lane(&a_desk, a.id(), &b_desk, b.id()).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// `--interface` written on one Mac, even the value it holds, forgets what
/// both Macs learned (ADR 0017). The links stay on the lane, and when it
/// then goes down the pair uses PeerLink instead of reading
/// `INTERFACE_DOWN`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interface_write_forgets_on_both_macs() {
    let (macs, a_desk, b_desk, _, a_lo0) = laned_pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let auto = v1::DeskOptions {
        interface: Some("auto".into()),
        ..v1::DeskOptions::default()
    };
    let written = owner(a, Op::SetOptions(auto)).await.unwrap();
    assert_eq!(written.policy.unwrap().interface, "auto");
    until("Mac-A forgot", &a_desk, |s| {
        s.peer(&b.id()).is_some_and(|p| !p.learned)
    })
    .await;
    until("Mac-B forgot", &b_desk, |s| {
        s.peer(&a.id()).is_some_and(|p| !p.learned)
    })
    .await;
    let kept = a_desk.snapshot().await;
    let p = kept.peer(&b.id()).unwrap();
    assert_eq!(p.outbound_carrier.as_deref(), Some(LANE), "{p:#?}");
    assert!(!peer_status(&status(b).await, a.id()).lane.unwrap().required);

    a_lo0.set_up(false);
    on_peerlink(&a_desk, a.id(), &b_desk, b.id()).await;
    for (mac, peer) in [(a, b.id()), (b, a.id())] {
        let shown = peer_status(&status(mac).await, peer);
        assert!(
            !shown
                .reasons
                .contains(&(v1::DeskReason::InterfaceDown as i32)),
            "{shown:#?}"
        );
        assert!(shown.lane.is_some_and(|l| !l.required && !l.learned));
    }
    a.shutdown().await;
    b.shutdown().await;
}

/// A restart of either Mac forgets what both learned (ADR 0017): with the
/// lane down the pair reads `INTERFACE_DOWN` until Mac-B restarts, then
/// uses PeerLink, and moves back onto the lane, learning it again, once
/// the link returns.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_forgets_the_binding() {
    let (macs, a_desk, b_desk, _, a_lo0) = laned_pair().await;
    let mut macs = macs.into_iter();
    let (a, b) = (macs.next().unwrap(), macs.next().unwrap());
    a_lo0.set_up(false);
    interface_down(&a, b.id()).await;
    drop(b_desk);
    let b = restart(b).await;
    b.node().set_interface_source(Interfaces::thunderbolt());
    let b_desk = desk(&b, "B").await;
    on_peerlink(&a_desk, a.id(), &b_desk, b.id()).await;
    for (desk, peer) in [(&a_desk, b.id()), (&b_desk, a.id())] {
        let view = desk.snapshot().await;
        assert!(view.peer(&peer).is_some_and(|p| !p.learned), "{view:#?}");
    }
    a_lo0.set_up(true);
    on_lane(&a_desk, a.id(), &b_desk, b.id()).await;
    a.shutdown().await;
    b.shutdown().await;
}

/// Bindings are per end, and an explicit one is strict from the first
/// moment (ADR 0017): Mac-A bound to Wi-Fi, with no Wi-Fi lane between
/// them, links with Mac-B neither way; both read unavailable with
/// `INTERFACE_DOWN` and show both bindings. `--interface peerlink` on
/// Mac-A brings PeerLink back at both ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn explicit_binding_is_strict_at_both_ends() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    a.node().set_interface_source(Interfaces::thunderbolt());
    b.node().set_interface_source(Interfaces::thunderbolt());
    mesh(&[a, b]).await;
    let interface = |choice: &str| {
        Op::SetOptions(v1::DeskOptions {
            interface: Some(choice.into()),
            ..v1::DeskOptions::default()
        })
    };
    owner(a, interface("wifi")).await.unwrap();
    let a_desk = desk(a, "A").await;
    let b_desk = desk(b, "B").await;

    // Each Mac shows both bindings once it has the other's offer.
    let bound = |mine: &'static str, theirs: &'static str| {
        move |shown: &v1::DeskPeerStatus| {
            reads_interface_down(shown)
                && shown.lane.as_ref().is_some_and(|l| {
                    l.binding == mine
                        && l.peer_binding == theirs
                        && l.required
                        && l.state != v1::DeskLaneState::Up as i32
                })
        }
    };
    peer_until(a, b.id(), "both bindings", bound("wifi", "auto")).await;
    peer_until(b, a.id(), "both bindings", bound("auto", "wifi")).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (desk, peer) in [(&a_desk, b.id()), (&b_desk, a.id())] {
        let view = desk.snapshot().await;
        assert!(
            view.peer(&peer).is_none_or(|p| !p.outbound && !p.inbound),
            "{view:#?}"
        );
    }

    owner(a, interface("peerlink")).await.unwrap();
    paired(&a_desk, a.id(), &b_desk, b.id()).await;
    on_peerlink(&a_desk, a.id(), &b_desk, b.id()).await;
    for (mac, peer) in [(a, b.id()), (b, a.id())] {
        let lane = peer_status(&status(mac).await, peer).lane.unwrap();
        assert_eq!(lane.state, v1::DeskLaneState::NotUsed as i32, "{lane:#?}");
        assert!(!lane.required);
    }
    assert!(a.node().lanes_up().is_empty() && b.node().lanes_up().is_empty());
    a.shutdown().await;
    b.shutdown().await;
}

/// A pair without Thunderbolt is as before archived ADR 0452: with only a Wi-Fi
/// interface at each end, `auto` opens no lane endpoint and forms no lane,
/// the links run over PeerLink, and the status lists the interface with no
/// lane port and the pair's lane as not used.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_thunderbolt_no_lane() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    a.node()
        .set_interface_source(Interfaces::new("en0", LaneKind::Wifi));
    b.node()
        .set_interface_source(Interfaces::new("en0", LaneKind::Wifi));
    mesh(&[a, b]).await;
    let a_desk = desk(a, "A").await;
    let b_desk = desk(b, "B").await;
    paired(&a_desk, a.id(), &b_desk, b.id()).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    on_peerlink(&a_desk, a.id(), &b_desk, b.id()).await;
    for (mac, peer) in [(a, b.id()), (b, a.id())] {
        assert!(mac.node().lanes_up().is_empty());
        let shown = status(mac).await;
        assert_eq!(
            shown.interfaces,
            [v1::DeskInterface {
                name: "en0".into(),
                kind: v1::DeskInterfaceKind::Wifi as i32,
                up: true,
                lane_port: 0,
            }]
        );
        let lane = peer_status(&shown, peer).lane.unwrap();
        assert_eq!(lane.state, v1::DeskLaneState::NotUsed as i32, "{lane:#?}");
        assert!(!lane.required && !lane.learned);
        assert_eq!(lane.binding, "auto");
        assert_eq!(link(&shown, peer, false).carrier, "peerlink");
    }
    a.shutdown().await;
    b.shutdown().await;
}

impl Raw {
    /// A `desk.v1` stream from `from` to `to` over their desk lane.
    async fn open_lane(from: &Mac, to: DeviceId) -> Raw {
        let (send, recv, _) = tokio::time::timeout(
            PATIENCE,
            from.node().open_lane(to, muster_proto::DESK, wire::VERSION),
        )
        .await
        .unwrap()
        .unwrap();
        Raw {
            send,
            recv,
            framer: Framer::new(wire::MAX_CONTROL_FRAME),
        }
    }
}

/// A link's input and clip streams use its carrier (ADR 0017). On a pair
/// whose links run on the lane, a copy crosses over it; an input or clip
/// stream over PeerLink that names the lane link is reset as unbound and
/// binds nothing; a control link over PeerLink is refused with
/// `INTERFACE_DOWN`; and an input stream parked over PeerLink is reset when
/// its link then comes over the lane.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streams_follow_their_links_carrier() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    a.node().set_interface_source(Interfaces::thunderbolt());
    b.node().set_interface_source(Interfaces::thunderbolt());
    share_clipboard(a, &[b.id()]).await;
    share_clipboard(b, &[a.id()]).await;
    let (board_a, board_b) = (FakePasteboard::new(), FakePasteboard::new());
    let a_desk = clip_desk(a, "A", &board_a).await;
    let b_desk = clip_desk(b, "B", &board_b).await;
    on_lane(&a_desk, a.id(), &b_desk, b.id()).await;
    clip_ready("Mac-A sharing its clipboard", &a_desk, &board_a, &[b.id()]).await;
    clip_ready("Mac-B sharing its clipboard", &b_desk, &board_b, &[a.id()]).await;

    // A copy crosses on the links' lane: a clip stream over PeerLink would
    // be reset.
    board_a.copy_text("over the lane");
    wait("Mac-A's copy on Mac-B", || {
        board_b.text().as_deref() == Some("over the lane")
    })
    .await;

    // A lane is never relayed (ADR 0017): with relaying refused on both
    // Macs and each Mac's PeerLink path to the other read as relayed,
    // copies still cross the lane both ways, and no fence refuses one.
    let no_relay = v1::DeskOptions {
        allow_relay: Some(false),
        ..v1::DeskOptions::default()
    };
    owner(a, Op::SetOptions(no_relay.clone())).await.unwrap();
    owner(b, Op::SetOptions(no_relay)).await.unwrap();
    rights_until("Mac-B admitting over no relay", a, b.id(), |r| !r.relay).await;
    rights_until("Mac-A admitting over no relay", b, a.id(), |r| !r.relay).await;
    a_desk.relayed(b.id(), true).await;
    b_desk.relayed(a.id(), true).await;
    clip_ready("Mac-A sharing over the lane", &a_desk, &board_a, &[b.id()]).await;
    clip_ready("Mac-B sharing over the lane", &b_desk, &board_b, &[a.id()]).await;
    board_a.copy_text("over the lane, PeerLink relayed, from Mac-A");
    wait("Mac-A's copy on Mac-B over the lane", || {
        board_b.text().as_deref() == Some("over the lane, PeerLink relayed, from Mac-A")
    })
    .await;
    board_b.copy_text("over the lane, PeerLink relayed, from Mac-B");
    wait("Mac-B's copy on Mac-A over the lane", || {
        board_a.text().as_deref() == Some("over the lane, PeerLink relayed, from Mac-B")
    })
    .await;
    for view in [a_desk.snapshot().await, b_desk.snapshot().await] {
        assert_eq!(view.clip.refused, 0, "{view:#?}");
        assert!(view.clip.refused_by.is_empty(), "{view:#?}");
    }
    a_desk.relayed(b.id(), false).await;
    b_desk.relayed(a.id(), false).await;

    // Streams over PeerLink that name Mac-A's link to Mac-B, which runs on
    // the lane.
    let nonce = b_desk
        .snapshot()
        .await
        .peer(&a.id())
        .and_then(|p| p.inbound_nonce)
        .expect("Mac-A's link to Mac-B");
    let mut input = Raw::open(a, b.id()).await;
    input.hello(proto::Role::Input as i32, nonce).await;
    input
        .expect_reset("an input stream over PeerLink", UNBOUND_CODE)
        .await;
    let epoch = a_desk.snapshot().await.epoch;
    let mut clip = Raw::clip(a, b.id(), nonce, epoch, &Clip::text("over PeerLink"), false).await;
    clip.expect_reset("a clip stream over PeerLink", UNBOUND_CODE)
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        board_b.text().as_deref(),
        Some("over the lane, PeerLink relayed, from Mac-B")
    );
    let kept = b_desk.snapshot().await;
    let link_view = kept.peer(&a.id()).expect("Mac-A");
    assert!(
        link_view.inbound_input && link_view.inbound_nonce == Some(nonce),
        "{link_view:#?}"
    );

    // A control link over PeerLink: the pair is bound to its lane.
    let mut control = Raw::open(a, b.id()).await;
    control.hello(proto::Role::Control as i32, 452).await;
    match control.next(Duration::from_secs(10)).await {
        Next::Frame(F::Refuse(refuse)) => {
            assert_eq!(refuse.reason, proto::Reason::InterfaceDown as i32);
        }
        other => panic!("expected Refuse{{INTERFACE_DOWN}}, got {other:?}"),
    }
    let end = control.next(Duration::from_secs(10)).await;
    assert!(
        matches!(end, Next::Finished | Next::Reset(_) | Next::Lost),
        "{end:?}"
    );

    // An input stream parked over PeerLink, then its control link over the
    // lane (real nonces are odd): reset, not bound.
    let mut parked = Raw::open(a, b.id()).await;
    let parked_at = Instant::now();
    parked.hello(proto::Role::Input as i32, 454).await;
    until("the input stream to park", &b_desk, |s| s.parked == 1).await;
    let mut laned = Raw::open_lane(a, b.id()).await;
    laned.hello(proto::Role::Control as i32, 454).await;
    laned
        .expect("the Hello reply", |f| match f {
            F::Hello(hello) if hello.link_nonce == 454 => Some(()),
            _ => None,
        })
        .await;
    // The reply goes out as the link takes its parked streams: within the
    // 500 ms a stream stays parked, the reset is the carrier's, not the
    // expiry's (both reset as unbound).
    assert!(
        parked_at.elapsed() < Duration::from_millis(500),
        "the link came {:?} after the parked stream",
        parked_at.elapsed()
    );
    parked
        .expect_reset("an input stream parked over PeerLink", UNBOUND_CODE)
        .await;
    for mac in &macs {
        mac.shutdown().await;
    }
}

/// A refusal for the interface reaches the dialer's status (ADR 0017):
/// Mac-B's gate, played by the test, refuses Mac-A's link with
/// `INTERFACE_DOWN`. Mac-A reads Mac-B unavailable with `INTERFACE_DOWN`
/// first, though no lane is in play on Mac-A, and not as incompatible.
/// Its next attempt, which nothing answers, ends that.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refusal_for_the_interface_shows_until_another_failure() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    let b_desk = desk(b, "B").await;
    let mut diverted = b_desk.divert();
    share(a, true);
    add(a, b.id(), true).await;
    let _a_desk = desk(a, "A").await;
    let (peer, send, recv) = tokio::time::timeout(PATIENCE, diverted.recv())
        .await
        .expect("Mac-A's link")
        .expect("the desk service runs");
    assert_eq!(peer, a.id());
    let mut raw = Raw {
        send,
        recv,
        framer: Framer::new(wire::MAX_CONTROL_FRAME),
    };
    raw.expect("Mac-A's Hello", |f| matches!(f, F::Hello(_)).then_some(()))
        .await;
    let refuse = F::Refuse(proto::Refuse {
        request: 0,
        reason: proto::Reason::InterfaceDown as i32,
        occupancy: 0,
    });
    raw.write(refuse, StreamRole::Control).await;
    let _ = raw.send.finish();
    let refused = peer_until(
        a,
        b.id(),
        "the refusal's INTERFACE_DOWN",
        reads_interface_down,
    )
    .await;
    assert!(!refused.incompatible, "{refused:#?}");
    assert!(
        refused
            .lane
            .as_ref()
            .is_some_and(|l| !l.required && !l.learned),
        "{refused:#?}"
    );

    // The next attempt comes to the test, which keeps it and does not
    // answer: no reply, and no refusal any more.
    let _next = tokio::time::timeout(PATIENCE, diverted.recv())
        .await
        .expect("Mac-A's next attempt")
        .expect("the desk service runs");
    peer_until(a, b.id(), "INTERFACE_DOWN to end", |p| {
        !p.reasons.contains(&(v1::DeskReason::InterfaceDown as i32))
    })
    .await;
    a.shutdown().await;
    b.shutdown().await;
}

/// Mac-B takes Mac-A off its desk while their lane is up (ADR 0017). Mac-B
/// closes the lane as unwanted and tells Mac-A so: its offer says
/// `peerlink`. Mac-A forgets the pair's Thunderbolt binding, does not dial
/// the lane again, and reads Mac-B as it would without lanes: linked over
/// PeerLink, never `INTERFACE_DOWN`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn taken_off_the_peers_desk_the_pair_forgets_its_lane() {
    let (macs, a_desk, _b_desk, _, _a_lo0) = laned_pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    owner(b, Op::RemoveMember(a.id().to_hex())).await.unwrap();
    until("Mac-A to forget and link over PeerLink", &a_desk, |s| {
        s.peer(&b.id()).is_some_and(|p| {
            !p.learned && p.outbound && p.outbound_carrier.as_deref() == Some("peerlink")
        })
    })
    .await;
    let shown = peer_status(&status(a).await, b.id());
    assert!(
        !shown
            .reasons
            .contains(&(v1::DeskReason::InterfaceDown as i32)),
        "{shown:#?}"
    );
    let lane = shown.lane.expect("the pair's lane");
    assert_eq!(lane.state, v1::DeskLaneState::NotUsed as i32, "{lane:#?}");
    assert_eq!(lane.peer_binding, "peerlink");
    assert!(!lane.required && !lane.learned, "{lane:#?}");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(a.node().lanes_up().is_empty() && b.node().lanes_up().is_empty());
    a.shutdown().await;
    b.shutdown().await;
}

/// Two real encrypted links, fake console adapters only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn selected_lock_source_is_one_way_and_revocable() {
    use muster_desk::policy::LockEvent;
    use muster_platform::session_signals::Signal;
    let (macs, a_desk, b_desk, _) = pair().await;
    let (a, b) = (&macs[0], &macs[1]);
    let select = |source: String| {
        Op::SetOptions(v1::DeskOptions {
            lock_source: Some(source),
            ..Default::default()
        })
    };
    assert!(a_desk.snapshot().await.lock_followers.is_empty());
    owner(a, select(a.id().to_hex())).await.unwrap();
    owner(b, select(a.id().to_hex())).await.unwrap();
    until("only B follows A", &a_desk, |s| {
        s.lock_followers == [b.id()]
    })
    .await;
    assert!(b_desk.snapshot().await.lock_followers.is_empty());
    a_desk.local_input().await;
    a_desk.session(Signal::ScreenLocked);
    until("B to accept one lock", &b_desk, |s| {
        s.lock_history == [LockEvent::LockedBy(a.id())]
    })
    .await;
    b_desk.session(Signal::ScreenLocked);
    a_desk.session(Signal::ScreenUnlocked);
    owner(b, select(String::new())).await.unwrap();
    b_desk.session(Signal::ScreenUnlocked);
    until("B to withdraw its lock offer", &a_desk, |s| {
        s.lock_followers.is_empty()
    })
    .await;
    a_desk.local_input().await;
    a_desk.session(Signal::ScreenLocked);
    tokio::time::sleep(Duration::from_millis(1400)).await;
    assert_eq!(
        b_desk.snapshot().await.lock_history,
        [LockEvent::LockedBy(a.id())]
    );
    assert!(
        !a_desk
            .snapshot()
            .await
            .lock_history
            .iter()
            .any(|e| matches!(e, LockEvent::LockedBy(_)))
    );
    a.shutdown().await;
    b.shutdown().await;
}
