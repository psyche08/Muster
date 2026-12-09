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

//! The `desk.v1` service over a real PeerLink (ADR 0428): the desk gate,
//! stream binding, liveness and per-target admission, the replicated
//! layout and run register, invites, Take Back, resume after a lost link
//! and the diagnostics, with the fake input adapter on every Mac; and
//! clipboard sharing (ADR 0431) over a board in memory. Mac-A,
//! Mac-B and Mac-C are synthetic; a test that needs a phone or a
//! controlled-only member joins Mac-B as one.
//!
//! Some tests speak the wire format themselves over a raw `desk.v1`
//! stream, so that they control exactly which frame arrives when.

use std::sync::Arc;
use std::time::{Duration, Instant};

use muster_core::DeviceId;
use muster_core::roster::DeviceKind;
use muster_desk::Stamp;
use muster_desk::admission::{EndCause, Reason};
use muster_desk::clipboard::{self, Clip};
use muster_desk::event::{
    Delta, DeskBody, DeskEvent, DeskPoint, Epoch, KeyCode, KeyboardType, LayoutClass, Locks,
    Modifiers, SourceTime,
};
use muster_desk::wire::{self, Framer, StreamRole};
use muster_proto::desk::v1 as proto;
use muster_proto::desk::v1::frame::F;
use muster_proto::v1::{self, desk_request::Op, request::Req};
use musterd::desk_testing::{
    CLIP_ABORTED_CODE, CLIP_REFUSED_CODE, Crossing, DeskHandle, DeskSnapshot, Diagnostics,
    Direction, FakeAdapter, FakeDisplay, FakePasteboard, Injected, SourceView, UNBOUND_CODE,
    UNKNOWN_ROLE_CODE,
};
use musterd::{Daemon, DaemonConfig};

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
    macs
}

/// This Mac's owner turns "Share keyboard and mouse" on or off. Relayed
/// paths are allowed, so the tests do not depend on hole punching.
fn share(mac: &Mac, on: bool) {
    let mut policy = mac.policy().write().unwrap();
    policy.desk.enabled = on;
    policy.desk.allow_relay = true;
    mac.store().set_policy(&policy).unwrap();
}

/// This Mac's owner adds `peer` to its desk (its half of the pair).
async fn add(mac: &Mac, peer: DeviceId, input: bool) {
    let client = muster_rpc::Client::new(muster_local::connect(&mac.socket_path()).await.unwrap());
    client
        .call(Req::Desk(v1::DeskRequest {
            op: Some(v1::desk_request::Op::AddMember(v1::DeskGrant {
                device_id: peer.to_hex(),
                input,
                clipboard: false,
                displays: false,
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

fn grant(peer: DeviceId, input: bool) -> v1::DeskGrant {
    v1::DeskGrant {
        device_id: peer.to_hex(),
        input,
        clipboard: false,
        displays: false,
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
        let hello = F::Hello(proto::Hello {
            version: wire::VERSION,
            role,
            link_nonce: nonce,
            inventory_rev: 1,
            layout: Some(wire::layout_stamp_to_wire(&Stamp::ZERO)),
            run: Some(wire::run_stamp_to_wire(&Stamp::ZERO)),
            features: 0,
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
        });
        self.write(heartbeat, StreamRole::Control).await;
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

/// A controlled-only member (ADR 0404) is never a desk member either, even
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
/// restarted Mac keeps "Share keyboard and mouse" and starts from the last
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
    assert!(a.policy().read().unwrap().desk.enabled);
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
        policy.desk.enabled = false;
        policy.desk.stopped_reason = Some("interrupted".into());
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
    // Mac-B's owner has not turned sharing on and holds no entry.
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
    let mut changed = grant(b.id(), true);
    changed.clipboard = true;
    owner(a, Op::AddMember(changed)).await.unwrap();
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

/// After a lost link the source goes back to the Mac it was on, and only
/// to it: not after it left that Mac, and not to another Mac whose link
/// came back.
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
    converge("three Macs", &desks, |s| s.panels.len() == 3).await;
    let drop_link = |to: DeviceId| {
        a.node()
            .connection_to(&to)
            .expect("connected")
            .close(0u32.into(), b"lost");
    };

    // Mac-A is on Mac-B when their link drops: it comes back to Mac-B.
    let first = a_desk.enter(b.id()).await.expect("admitted");
    drop_link(b.id());
    let resumed = until("Mac-A back on Mac-B", &a_desk, |s| {
        matches!(s.source, SourceView::Sending { target, generation } if target == b.id() && generation > first)
    })
    .await;
    assert!(resumed.last_end.is_none());
    assert_eq!(c_desk.snapshot().await.visitor, None);

    // Mac-C's link drops while Mac-A is on Mac-B: Mac-A stays on Mac-B.
    let SourceView::Sending { generation, .. } = resumed.source else {
        unreachable!()
    };
    drop_link(c.id());
    converge("Mac-C relinked", &desks, |s| s.panels.len() == 3).await;
    assert_eq!(
        a_desk.snapshot().await.source,
        SourceView::Sending {
            target: b.id(),
            generation
        }
    );
    assert_eq!(c_desk.snapshot().await.visitor, None);

    // Mac-A leaves Mac-B, then the link drops: Mac-A stays home.
    a_desk.leave().await;
    until("Mac-B free", &b_desk, |s| s.visitor.is_none()).await;
    drop_link(b.id());
    converge("Mac-B relinked", &desks, |s| s.panels.len() == 3).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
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
    for k in 0..=100u64 {
        let t_source_us = k * 8_000;
        clock.set(base + k * 8 * MS + delay(k));
        d.batch(mac_b, clock.now(), 7, t_source_us, true);
    }
    // A pause of a second in the movement: a one-way sample only.
    clock.set(base + 1_800 * MS + 3 * MS);
    d.batch(mac_b, clock.now(), 7, 1_800_000, true);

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
// Clipboard (ADR 0431)
// ---------------------------------------------------------------------------

/// This Mac's owner shares, lets each of `peers` in with input and
/// clipboard, and turns on "Send this Mac's clipboard".
async fn share_clipboard(mac: &Mac, peers: &[DeviceId]) {
    share(mac, true);
    for peer in peers {
        let entry = v1::DeskGrant {
            clipboard: true,
            ..grant(*peer, true)
        };
        owner(mac, Op::AddMember(entry)).await.unwrap();
    }
    let options = v1::DeskOptions {
        follow_desk_locks: None,
        allow_relay: None,
        send_clipboard: Some(true),
    };
    owner(mac, Op::SetOptions(options)).await.unwrap();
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

/// This Mac's owner turns "Send this Mac's clipboard" on or off.
async fn send_clipboard(mac: &Mac, on: bool) {
    let options = v1::DeskOptions {
        send_clipboard: Some(on),
        ..Default::default()
    };
    owner(mac, Op::SetOptions(options)).await.unwrap();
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

/// With "Send this Mac's clipboard" off, Mac-A's helper runs to receive
/// Mac-B's clips but never reads Mac-A's own board, so the person's copies
/// are not fetched for nothing; a copy made then is not sent once the
/// switch is back on (§6.3).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clipboard_not_read_while_sending_is_off() {
    let macs = network(&[("Mac-A", "desktop"), ("Mac-B", "desktop")]).await;
    let (a, b) = (&macs[0], &macs[1]);
    share_clipboard(a, &[b.id()]).await;
    share_clipboard(b, &[a.id()]).await;
    send_clipboard(a, false).await;
    let (board_a, board_b) = (FakePasteboard::new(), FakePasteboard::new());
    let a_desk = clip_desk(a, "A", &board_a).await;
    let b_desk = clip_desk(b, "B", &board_b).await;
    paired(&a_desk, a.id(), &b_desk, b.id()).await;
    clip_ready("Mac-B sharing its clipboard", &b_desk, &board_b, &[a.id()]).await;
    let a_view = until("Mac-A's helper, Mac-B available", &a_desk, |s| {
        s.clip.helper
            && s.peer(&b.id())
                .is_some_and(|p| p.clip && p.status.as_ref().is_some_and(Vec::is_empty))
    })
    .await;
    assert!(!a_view.clip.reading, "{a_view:#?}");
    assert!(board_a.running() && !board_a.reading());

    // Mac-A's copy is neither read nor sent.
    board_a.copy_text("copied while sending is off");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(board_a.reads(), 0);
    assert_eq!(board_a.copied(), 0);
    assert_eq!(b_desk.snapshot().await.clip.streams_in, 0);

    // Mac-A still receives, and applying reads nothing either.
    board_b.copy_text("from Mac-B");
    wait("Mac-B's copy on Mac-A", || {
        board_a.text().as_deref() == Some("from Mac-B")
    })
    .await;
    board_a.copy_text("copied again while sending is off");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(board_a.reads(), 0);

    // The switch back on: the copy made while it was off stays on Mac-A,
    // and the next one is sent.
    send_clipboard(a, true).await;
    clip_ready("Mac-A sending again", &a_desk, &board_a, &[b.id()]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(board_b.text().as_deref(), Some("from Mac-B"));
    assert_eq!(board_a.copied(), 0);
    board_a.copy_text("after the switch");
    wait("Mac-A's copy on Mac-B", || {
        board_b.text().as_deref() == Some("after the switch")
    })
    .await;
    assert!(board_a.reads() > 0);
    let a_view = a_desk.snapshot().await;
    assert_eq!(a_view.clip.delivered.get(&b.id()), Some(&1), "{a_view:#?}");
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
