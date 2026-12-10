//! Desk lanes end to end on loopback (ADR 0452): members on PeerLink
//! through a test relay, each with a fake interface source whose one
//! "Thunderbolt" interface holds 127.0.0.1 (loopback is allowed, as for
//! every test node). A lane forms beside PeerLink and carries only what the
//! handler takes on a lane; it follows its interface down and up on the
//! same port, closes with membership, is not dialed again once the peer no
//! longer wants it, refuses non-members and PeerLink's
//! ALPN in the handshake, follows the dialer's choice between two of its
//! connections, and reads unsupported against a peer that does not serve
//! lane offers.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use muster_core::roster::{Author, DeviceKind, DeviceRecord, Roster};
use muster_core::{DeviceId, HwSigner, LocalPolicy, SoftSigner};
use muster_net::lane::{
    CLOSE_NOT_MEMBER, DownCause, InterfaceChange, InterfaceSource, LaneBinding, LaneEvent,
    LaneInfo, LaneKind, LaneState, LaneWants, LocalInterface, PeerWant,
};
use muster_net::magicsock::MagicOptions;
use muster_net::node::{Node, NodeConfig, RelayConfig, ServiceHandler};
use muster_net::stream::{Hello, read_message, write_message};
use muster_net::tls::{SERVER_NAME, TlsIdentity, Trust, client_config, lane_client_config};
use quinn::{RecvStream, SendStream};
use tokio::sync::{broadcast, mpsc};

/// The service the test handler takes on a lane, as the desk will.
const DESK: &str = "desk-test";

struct FakeSource {
    interfaces: Mutex<Vec<LocalInterface>>,
    changes: Mutex<Option<mpsc::UnboundedSender<InterfaceChange>>>,
}

impl FakeSource {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            interfaces: Mutex::new(vec![LocalInterface {
                index: 1,
                name: "lo0".into(),
                kind: LaneKind::Thunderbolt,
                up: true,
                v4: vec![Ipv4Addr::LOCALHOST],
                v6_link_local: Vec::new(),
                members: Vec::new(),
            }]),
            changes: Mutex::new(None),
        })
    }

    /// The link goes down or up, and the kernel says so.
    fn set_up(&self, up: bool) {
        self.interfaces.lock().unwrap()[0].up = up;
        if let Some(changes) = self.changes.lock().unwrap().as_ref() {
            let _ = changes.send(InterfaceChange {
                touched: vec!["lo0".into()],
            });
        }
    }
}

impl InterfaceSource for FakeSource {
    fn snapshot(&self) -> Vec<LocalInterface> {
        self.interfaces.lock().unwrap().clone()
    }

    fn watch(&self) -> Option<mpsc::UnboundedReceiver<InterfaceChange>> {
        let (sender, receiver) = mpsc::unbounded_channel();
        *self.changes.lock().unwrap() = Some(sender);
        Some(receiver)
    }
}

/// On PeerLink every service says "peerlink"; on a lane only the desk
/// service is taken, and it echoes with the lane's interface appended.
struct Desk;

impl ServiceHandler for Desk {
    fn handle(
        &self,
        _node: Arc<Node>,
        _peer: DeviceId,
        _hello: Hello,
        mut send: SendStream,
        _recv: RecvStream,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async move {
            let _ = write_message(&mut send, b"peerlink").await;
            let _ = send.finish();
        })
    }

    fn accepts_lane(&self, _peer: DeviceId, hello: &Hello) -> bool {
        hello.service == DESK
    }

    fn handle_lane(
        &self,
        _node: Arc<Node>,
        lane: LaneInfo,
        _hello: Hello,
        mut send: SendStream,
        mut recv: RecvStream,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async move {
            while let Ok(Some(mut message)) = read_message(&mut recv, 1024).await {
                message.extend_from_slice(lane.interface.as_bytes());
                if write_message(&mut send, &message).await.is_err() {
                    break;
                }
            }
            let _ = send.finish();
        })
    }
}

struct Network {
    relay: SocketAddr,
    roster: Roster,
    /// The first is the admin.
    signers: Vec<Arc<dyn HwSigner>>,
}

impl Network {
    async fn new(desktops: usize) -> Self {
        let server = muster_relay::RelayServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            muster_relay::RelayOptions::default(),
        )
        .await
        .unwrap();
        let relay = server.udp_addr().unwrap();
        tokio::spawn(async move {
            let _ = server.serve().await;
        });
        let signers: Vec<Arc<dyn HwSigner>> = (0..desktops)
            .map(|_| Arc::new(SoftSigner::generate()) as Arc<dyn HwSigner>)
            .collect();
        let mut roster = Roster::new();
        let genesis = Author {
            roster: &roster,
            signer: signers[0].as_ref(),
        }
        .genesis(
            "lanes",
            (Ipv4Addr::new(192, 168, 16, 0), 24),
            DeviceRecord::new(signers[0].public_key(), "Mac-A", DeviceKind::Desktop),
        )
        .unwrap();
        roster.insert(genesis).unwrap();
        for (n, signer) in signers.iter().enumerate().skip(1) {
            let name = format!("Mac-{}", char::from(b'A' + n as u8));
            let add = Author {
                roster: &roster,
                signer: signers[0].as_ref(),
            }
            .add(DeviceRecord::new(
                signer.public_key(),
                &name,
                DeviceKind::Desktop,
            ))
            .unwrap();
            roster.insert(add).unwrap();
        }
        Self {
            relay,
            roster,
            signers,
        }
    }

    fn config(&self) -> NodeConfig {
        NodeConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            relay: RelayConfig::Udp(self.relay),
            options: MagicOptions {
                allow_loopback: true,
                ..Default::default()
            },
            datagrams: false,
            build: Default::default(),
        }
    }

    async fn start(&self, n: usize) -> Arc<Node> {
        let node = Node::start(
            self.config(),
            self.signers[n].clone(),
            Arc::new(RwLock::new(self.roster.clone())),
            Arc::new(RwLock::new(LocalPolicy::default())),
        )
        .await
        .unwrap();
        node.set_handler(Arc::new(Desk));
        node
    }

    fn id(&self, n: usize) -> DeviceId {
        self.signers[n].public_key().device_id()
    }
}

fn wanting(peer: DeviceId) -> LaneWants {
    LaneWants {
        binding: LaneBinding::Auto,
        peers: [(peer, PeerWant::default())].into_iter().collect(),
    }
}

async fn wait_for(what: &str, timeout: Duration, check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(started.elapsed() < timeout, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn next_down(
    events: &mut broadcast::Receiver<LaneEvent>,
    within: Duration,
) -> (LaneInfo, DownCause) {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Ok(LaneEvent::Down { lane, cause })) => return (lane, cause),
            Ok(Ok(_)) => {}
            Ok(Err(error)) => panic!("lane events: {error}"),
            Err(_) => panic!("no lane went down within {within:?}"),
        }
    }
}

fn logs() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .is_test(true)
        .try_init();
}

/// Two members with PeerLink up, both wanting a lane to the other, and the
/// lane up both ways.
async fn formed() -> (Network, Arc<Node>, Arc<Node>, Arc<FakeSource>) {
    let net = Network::new(2).await;
    let (a, b) = (net.start(0).await, net.start(1).await);
    let (a_id, b_id) = (net.id(0), net.id(1));
    let a_source = FakeSource::new();
    a.set_interface_source(a_source.clone());
    b.set_interface_source(FakeSource::new());
    wait_for("PeerLink", Duration::from_secs(10), || {
        a.connection_to(&b_id).is_some() && b.connection_to(&a_id).is_some()
    })
    .await;
    a.set_lane_wants(wanting(b_id));
    b.set_lane_wants(wanting(a_id));
    wait_for("a lane each way", Duration::from_secs(10), || {
        a.lane(&b_id).is_some() && b.lane(&a_id).is_some()
    })
    .await;
    (net, a, b, a_source)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lane_forms_beside_peerlink_and_carries_only_the_desk() {
    logs();
    let (net, a, b, _) = formed().await;
    let (a_id, b_id) = (net.id(0), net.id(1));

    // PeerLink is untouched: still there, and not the lane.
    let general = a.connection_to(&b_id).expect("PeerLink");
    let (lane, info) = a.lane(&b_id).unwrap();
    assert_ne!(general.stable_id(), lane.stable_id());
    assert_eq!(info.peer, b_id);
    assert_eq!(info.interface, "lo0");
    assert_eq!(info.kind, LaneKind::Thunderbolt);
    assert_eq!(info.remote.ip(), Ipv4Addr::LOCALHOST);
    assert_eq!(a.lane_status(&b_id).state, LaneState::Up);
    assert_eq!(b.lane_status(&a_id).state, LaneState::Up);

    // The desk service goes over the lane, its handler told which one.
    let (mut send, mut recv, used) = a.open_lane(b_id, DESK, 1).await.unwrap();
    assert_eq!(used.stable_id, info.stable_id);
    write_message(&mut send, b"ping-").await.unwrap();
    assert_eq!(
        read_message(&mut recv, 1024).await.unwrap().unwrap(),
        b"ping-lo0"
    );
    // The same service on PeerLink still reaches the general handler.
    let (_send, mut recv) = a.open(b_id, DESK, 1).await.unwrap();
    assert_eq!(
        read_message(&mut recv, 1024).await.unwrap().unwrap(),
        b"peerlink"
    );

    // A lane never carries PeerLink's own services, nor what the handler
    // does not take on a lane.
    for service in [
        "roster",
        "roster-scopes",
        "heartbeat",
        "pair",
        "forward",
        "remote-desktop",
        "lane",
        "muster",
    ] {
        let refused = a.open_lane(b_id, service, 1).await;
        assert!(
            matches!(refused, Err(muster_net::Error::Unauthorized(_))),
            "{service} was carried on a lane"
        );
    }
    assert!(a.lane(&b_id).is_some(), "a refusal leaves the lane up");

    // Both ends want the lane and may dial (the higher id a second later,
    // and only while it has none); past the settle window one lane is left
    // each way. A simultaneous dial's settlement is `settle`'s unit test.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(a.lanes_up().len(), 1, "{:?}", a.lanes_up());
    assert_eq!(b.lanes_up().len(), 1, "{:?}", b.lanes_up());
    // Whichever end dialed, A's lane used its one bound socket.
    let a_port = a.lane_interfaces()[0].port.expect("A's lane port");
    assert_eq!(b.lane(&a_id).unwrap().1.remote.port(), a_port);
    let mut events = a.subscribe_lanes();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        matches!(
            events.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ),
        "a settled lane does not churn"
    );
    assert!(a.connection_to(&b_id).is_some(), "PeerLink stays up");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lane_follows_its_interface_down_and_back_up() {
    logs();
    let (net, a, b, a_source) = formed().await;
    let (a_id, b_id) = (net.id(0), net.id(1));
    // Past the settle window, so no simultaneous dial is still resolving.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let mut a_events = a.subscribe_lanes();
    let mut b_events = b.subscribe_lanes();
    let port = a.lane_interfaces()[0].port.expect("A's lane port");

    // The link goes down: this end closes its lanes at once, the peer hears
    // it from the lane's close rather than its idle timeout.
    a_source.set_up(false);
    let (lane, cause) = next_down(&mut a_events, Duration::from_millis(100)).await;
    assert_eq!((lane.peer, cause), (b_id, DownCause::Interface));
    assert!(a.lane(&b_id).is_none());
    let (_, cause) = next_down(&mut b_events, Duration::from_millis(500)).await;
    assert_eq!(cause, DownCause::Peer);
    assert_eq!(a.lane_status(&b_id).state, LaneState::Down);
    wait_for("the peer to read it", Duration::from_secs(1), || {
        b.lane_status(&a_id).state == LaneState::PeerDown
    })
    .await;
    // Nothing lands on a down interface: its endpoint takes no handshake,
    // so a member's dial to the port gets no answer at all.
    assert_eq!(a.lane_interfaces()[0].port, Some(port), "kept while down");
    let member = TlsIdentity::new(net.signers[1].clone()).unwrap();
    let knows_a = Trust::new(Arc::new(RwLock::new(net.roster.clone())));
    let config = lane_client_config(&member, knows_a, a_id).unwrap();
    let endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    let landed = tokio::time::timeout(
        Duration::from_millis(600),
        endpoint
            .connect_with(
                config,
                SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
                SERVER_NAME,
            )
            .unwrap(),
    )
    .await;
    assert!(
        !matches!(landed, Ok(Ok(_))),
        "a handshake completed on a down interface"
    );
    assert!(a.lane(&b_id).is_none() && b.lane(&a_id).is_none());
    assert!(a.connection_to(&b_id).is_some(), "PeerLink is not the lane");

    // The link comes back: a lane within half a second, on the same port.
    a_source.set_up(true);
    wait_for("the lane back", Duration::from_millis(500), || {
        a.lane(&b_id).is_some() && b.lane(&a_id).is_some()
    })
    .await;
    assert_eq!(a.lane_interfaces()[0].port, Some(port), "the port survives");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_member_loses_its_lane() {
    logs();
    let (net, a, b, _) = formed().await;
    let (a_id, b_id) = (net.id(0), net.id(1));
    // Past the settle window, so B's lane is the one A closes.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let (b_lane, _) = b.lane(&a_id).expect("B's lane");
    let remove = {
        let roster = a.roster().read().unwrap();
        Author {
            roster: &roster,
            signer: net.signers[0].as_ref(),
        }
        .remove(b_id)
        .unwrap()
    };
    a.publish(remove).unwrap();
    wait_for("the lane closed", Duration::from_secs(2), || {
        a.lanes_up().is_empty() && b.lane(&a_id).is_none()
    })
    .await;
    // B hears why: not a member (not "unwanted", not an idle timeout).
    match b_lane.close_reason() {
        Some(quinn::ConnectionError::ApplicationClosed(close)) => assert_eq!(
            close.error_code.into_inner(),
            u64::from(CLOSE_NOT_MEMBER),
            "{close:?}"
        ),
        other => panic!("B's lane ended otherwise: {other:?}"),
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(a.lanes_up().is_empty(), "a non-member's lane came back");
}

/// A member that stops wanting the lane (its owner took the other off its
/// desk) closes it as unwanted and says so in its next offer: `peerlink`,
/// no endpoints. The other end reads the close as unwanted and does not
/// dial again, though the endpoint stays open for another member; it reads
/// the pair as using no lane. Wanted again, the lane is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unwanted_lane_is_not_dialed_again() {
    logs();
    let net = Network::new(3).await;
    let (a, b) = (net.start(0).await, net.start(1).await);
    let (a_id, b_id, c_id) = (net.id(0), net.id(1), net.id(2));
    a.set_interface_source(FakeSource::new());
    b.set_interface_source(FakeSource::new());
    wait_for("PeerLink", Duration::from_secs(10), || {
        a.connection_to(&b_id).is_some() && b.connection_to(&a_id).is_some()
    })
    .await;
    // Mac-B also wants Mac-C, which is offline: its endpoint stays open
    // after it stops wanting Mac-A.
    let both = LaneWants {
        binding: LaneBinding::Auto,
        peers: [(a_id, PeerWant::default()), (c_id, PeerWant::default())]
            .into_iter()
            .collect(),
    };
    a.set_lane_wants(wanting(b_id));
    b.set_lane_wants(both.clone());
    wait_for("a lane each way", Duration::from_secs(10), || {
        a.lane(&b_id).is_some() && b.lane(&a_id).is_some()
    })
    .await;
    // Past the settle window, so the only close is Mac-B's.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let mut a_events = a.subscribe_lanes();

    b.set_lane_wants(wanting(c_id));
    let (lane, cause) = next_down(&mut a_events, Duration::from_secs(2)).await;
    assert_eq!((lane.peer, cause), (b_id, DownCause::Unwanted));
    wait_for("Mac-B's offer", Duration::from_secs(3), || {
        let status = a.lane_status(&b_id);
        status.peer_binding == Some(LaneBinding::PeerLink) && status.state == LaneState::NotUsed
    })
    .await;
    assert!(
        b.lane_interfaces().iter().any(|i| i.port.is_some()),
        "Mac-B's endpoint is still open"
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    while let Ok(event) = a_events.try_recv() {
        assert!(
            !matches!(event, LaneEvent::Up(_)),
            "Mac-A dialed Mac-B again: {event:?}"
        );
    }
    assert!(a.lane(&b_id).is_none() && b.lane(&a_id).is_none());

    // Wanted again: Mac-B's offer has its endpoint, and the lane is back.
    b.set_lane_wants(both);
    wait_for("the lane back", Duration::from_secs(5), || {
        a.lane(&b_id).is_some() && b.lane(&a_id).is_some()
    })
    .await;
    wait_for("Mac-B's offer again", Duration::from_secs(3), || {
        a.lane_status(&b_id).peer_binding == Some(LaneBinding::Auto)
    })
    .await;
}

/// How a connection attempt to a lane port was refused.
#[derive(Debug, PartialEq)]
enum Refused {
    /// By TLS: the handshake failed, or the server's verifier closed the
    /// connection with a crypto error right after the client finished (a
    /// client certificate is checked after the client's last flight).
    Tls,
    /// After the handshake, by the lane registry, with this code.
    Application(u64),
}

async fn refused(
    endpoint: &quinn::Endpoint,
    config: quinn::ClientConfig,
    to: SocketAddr,
) -> Refused {
    let attempt = endpoint.connect_with(config, to, SERVER_NAME).unwrap();
    let ended = match tokio::time::timeout(Duration::from_secs(3), attempt)
        .await
        .expect("an answer, not silence")
    {
        Err(error) => error,
        Ok(connection) => tokio::time::timeout(Duration::from_secs(3), connection.closed())
            .await
            .expect("refused, not kept"),
    };
    match ended {
        quinn::ConnectionError::ConnectionClosed(_) | quinn::ConnectionError::TransportError(_) => {
            Refused::Tls
        }
        quinn::ConnectionError::ApplicationClosed(close) => {
            Refused::Application(close.error_code.into_inner())
        }
        other => panic!("the attempt ended otherwise: {other}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_members_and_peerlinks_alpn_are_refused() {
    logs();
    let net = Network::new(2).await;
    let a = net.start(0).await;
    let (a_id, b_id) = (net.id(0), net.id(1));
    a.set_interface_source(FakeSource::new());
    // Wanting B is enough for A to open its lane endpoint.
    a.set_lane_wants(wanting(b_id));
    wait_for("A's lane endpoint", Duration::from_secs(5), || {
        a.lane_interfaces().iter().any(|i| i.port.is_some())
    })
    .await;
    let port = a.lane_interfaces()[0].port.unwrap();
    let lane_port = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    let knows_a = || Trust::new(Arc::new(RwLock::new(net.roster.clone())));

    // An outsider that knows A, but is not in A's roster: refused by the
    // lane verifier, even while an invite is open (that admits a joiner to
    // pairing only). The registry would close it too, with code 3; this
    // must not get that far.
    let outsider = TlsIdentity::new(Arc::new(SoftSigner::generate())).unwrap();
    for open_invite in [false, true] {
        a.trust()
            .accept_unknown_clients
            .store(open_invite, Ordering::Relaxed);
        let config = lane_client_config(&outsider, knows_a(), a_id).unwrap();
        assert_eq!(
            refused(&endpoint, config, lane_port).await,
            Refused::Tls,
            "a non-member passed the lane handshake (invite open: {open_invite})"
        );
    }
    a.trust()
        .accept_unknown_clients
        .store(false, Ordering::Relaxed);

    // A member speaking PeerLink's ALPN to a lane port: refused in the
    // handshake.
    let member = TlsIdentity::new(net.signers[1].clone()).unwrap();
    let config = client_config(&member, knows_a(), Some(a_id)).unwrap();
    assert_eq!(refused(&endpoint, config, lane_port).await, Refused::Tls);
    assert!(a.lanes_up().is_empty());

    // The same member with the lane ALPN: taken (the refusals above are
    // not something else).
    let config = lane_client_config(&member, knows_a(), a_id).unwrap();
    let connection = tokio::time::timeout(
        Duration::from_secs(3),
        endpoint
            .connect_with(config, lane_port, SERVER_NAME)
            .unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    wait_for(
        "A to take the member's lane",
        Duration::from_secs(2),
        || a.lane(&b_id).is_some(),
    )
    .await;
    connection.close(0u32.into(), b"done");
}

/// Two connections the same member dialed (two targets of one attempt, or
/// two attempts in flight): the dialer keeps one and closes the other, and
/// the accepting end follows that choice instead of keeping the first one
/// it saw, so both ends hold the same connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_accepting_end_follows_the_dialers_choice() {
    logs();
    let net = Network::new(2).await;
    let a = net.start(0).await;
    let (a_id, b_id) = (net.id(0), net.id(1));
    a.set_interface_source(FakeSource::new());
    a.set_lane_wants(wanting(b_id));
    wait_for("A's lane endpoint", Duration::from_secs(5), || {
        a.lane_interfaces().iter().any(|i| i.port.is_some())
    })
    .await;
    let lane_port = SocketAddr::from((Ipv4Addr::LOCALHOST, a.lane_interfaces()[0].port.unwrap()));
    // B dials from two sockets, so A can tell the connections apart.
    let member = TlsIdentity::new(net.signers[1].clone()).unwrap();
    let knows_a = Trust::new(Arc::new(RwLock::new(net.roster.clone())));
    let dial = |endpoint: &quinn::Endpoint| {
        let config = lane_client_config(&member, knows_a.clone(), a_id).unwrap();
        endpoint
            .connect_with(config, lane_port, SERVER_NAME)
            .unwrap()
    };
    let first_socket = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    let second_socket = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    let first = dial(&first_socket).await.unwrap();
    wait_for("A to take the first", Duration::from_secs(2), || {
        a.lane(&b_id).is_some()
    })
    .await;
    let second = dial(&second_socket).await.unwrap();

    // A does not guess: the first stays its lane, the second stays open.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let remote = || a.lane(&b_id).map(|(_, info)| info.remote);
    assert_eq!(remote(), Some(first_socket.local_addr().unwrap()));
    assert!(
        second.close_reason().is_none(),
        "A closed the connection B may keep"
    );

    // B keeps the second and drops the first, as a dial drops the targets
    // that lost its race: A moves to the second.
    first.close(0u32.into(), b"replaced");
    let second_addr = second_socket.local_addr().unwrap();
    wait_for("A to follow B's choice", Duration::from_secs(1), || {
        remote() == Some(second_addr)
    })
    .await;
    assert!(second.close_reason().is_none());
    assert_eq!(a.lanes_up().len(), 1);
    second.close(0u32.into(), b"done");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_without_lane_offers_reads_unsupported() {
    logs();
    let net = Network::new(2).await;
    let a = net.start(0).await;
    // A vnet-only node refuses every service but the network's own, as an
    // older Muster refuses (or drops) the lane offer it does not know.
    let c = Node::start_vnet_only(
        net.config(),
        net.signers[1].clone(),
        Arc::new(RwLock::new(net.roster.clone())),
        Arc::new(RwLock::new(LocalPolicy::default())),
    )
    .await
    .unwrap();
    let c_id = c.device_id();
    a.set_interface_source(FakeSource::new());
    wait_for("PeerLink", Duration::from_secs(10), || {
        a.connection_to(&c_id).is_some()
    })
    .await;
    a.set_lane_wants(wanting(c_id));
    wait_for("unsupported", Duration::from_secs(5), || {
        a.lane_status(&c_id).state == LaneState::Unsupported
    })
    .await;
    assert!(a.lane(&c_id).is_none());
    assert!(a.connection_to(&c_id).is_some(), "PeerLink is unaffected");
}
