// Portions of this file are ported from Flowbar's
// Tests/FlowbarTests/UniversalControlTests.swift
// (twoMacsUseActualEncryptedTransportForBidirectionalInputAndPause) under the
// MIT License; the copyright notice and license text are in
// docs/third-party/flowbar-MIT.txt.

//! The `desk.v1` service over a real PeerLink (ADR 0428): the desk gate,
//! stream binding, liveness and per-target admission, with the fake input
//! adapter on every Mac. Mac-A, Mac-B and Mac-C are synthetic; a test that
//! needs a phone or a controlled-only member joins Mac-B as one.
//!
//! Some tests speak the wire format themselves over a raw `desk.v1`
//! stream, so that they control exactly which frame arrives when.

use std::sync::Arc;
use std::time::{Duration, Instant};

use muster_core::DeviceId;
use muster_core::roster::DeviceKind;
use muster_desk::Stamp;
use muster_desk::admission::{EndCause, Reason};
use muster_desk::event::{
    Delta, DeskBody, DeskEvent, DeskPoint, Epoch, KeyCode, KeyboardType, LayoutClass, Locks,
    Modifiers, SourceTime,
};
use muster_desk::wire::{self, Framer, StreamRole};
use muster_proto::desk::v1 as proto;
use muster_proto::desk::v1::frame::F;
use muster_proto::v1::{self, request::Req};
use musterd::desk_testing::{
    DeskHandle, DeskSnapshot, FakeAdapter, FakeDisplay, Injected, SourceView, UNBOUND_CODE,
    UNKNOWN_ROLE_CODE,
};
use musterd::{Daemon, DaemonConfig};

const PATIENCE: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------
// Fixture
// ---------------------------------------------------------------------------

struct Mac {
    daemon: Arc<Daemon>,
    _dir: tempfile::TempDir,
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
    let dir = tempfile::tempdir().unwrap();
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
    Mac { daemon, _dir: dir }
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

fn desk(mac: &Mac, name: &str) -> DeskHandle {
    mac.start_desk(FakeAdapter::ready(vec![FakeDisplay::new(
        &format!("{name}-display"),
        1000.0,
        700.0,
    )]))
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
    let a_desk = desk(a, "A");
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
    let _a_desk = desk(a, "A");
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
    let _a_desk = desk(a, "A");
    let _server_desk = desk(server, "B");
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
    let a_desk = desk(a, "A");
    let _b_desk = desk(b, "B");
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
    let a_desk = desk(a, "A");
    let b_desk = desk(b, "B");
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
    let a_desk = desk(a, "A");
    let _c_desk = desk(c, "C");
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
    let a_desk = desk(a, "A");
    let b_desk = desk(b, "B");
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
/// than after a second of silence.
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
