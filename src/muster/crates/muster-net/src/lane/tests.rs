//! The lane registry's rules, without a network: bindings, which
//! interfaces get an endpoint, what an offer says, how interface changes
//! kick dials, and what status reads for a peer without a lane.

use super::*;

fn id(byte: u8) -> DeviceId {
    DeviceId([byte; 32])
}

fn interface(index: u32, name: &str, kind: LaneKind, up: bool) -> LocalInterface {
    LocalInterface {
        index,
        name: name.into(),
        kind,
        up,
        v4: vec![Ipv4Addr::new(192, 0, 2, index as u8)],
        v6_link_local: vec![format!("fe80::{index}").parse().unwrap()],
        members: Vec::new(),
    }
}

fn wanting(peers: &[DeviceId], binding: LaneBinding) -> LaneWants {
    LaneWants {
        binding,
        peers: peers.iter().map(|p| (*p, PeerWant::default())).collect(),
    }
}

fn offered(kind: LaneKind, name: &str, up: bool) -> OfferedEndpoint {
    OfferedEndpoint {
        kind,
        interface: name.into(),
        port: 50000,
        up,
        link_local: vec!["fe80::99".parse().unwrap()],
        v4: Vec::new(),
    }
}

fn offer(binding: LaneBinding, endpoints: Vec<OfferedEndpoint>) -> LaneOffer {
    LaneOffer {
        run_token: 42,
        learned: false,
        binding,
        endpoints,
    }
}

/// A Mac with a Thunderbolt Bridge, Wi-Fi, and a Thunderbolt port without
/// an address.
fn mac() -> Vec<LocalInterface> {
    let mut bare = interface(9, "en5", LaneKind::Thunderbolt, true);
    bare.v4.clear();
    bare.v6_link_local.clear();
    let mut bridge = interface(7, "bridge0", LaneKind::Thunderbolt, true);
    bridge.members = vec!["en1".into(), "en2".into()];
    vec![bridge, interface(4, "en0", LaneKind::Wifi, true), bare]
}

fn lanes_with(state: State) -> Lanes {
    let lanes = Lanes::new(false);
    *lanes.state.lock().unwrap() = state;
    lanes
}

#[test]
fn bindings_parse_and_cross_the_wire() {
    for (text, binding) in [
        ("auto", LaneBinding::Auto),
        ("peerlink", LaneBinding::PeerLink),
        ("vnet", LaneBinding::PeerLink),
        ("thunderbolt", LaneBinding::Kind(LaneKind::Thunderbolt)),
        ("wifi", LaneBinding::Kind(LaneKind::Wifi)),
        ("ethernet", LaneBinding::Kind(LaneKind::Ethernet)),
        ("bridge0", LaneBinding::Interface("bridge0".into())),
        (" en7 ", LaneBinding::Interface("en7".into())),
    ] {
        assert_eq!(LaneBinding::parse(text), Some(binding.clone()), "{text}");
        assert_eq!(LaneBinding::from_wire(&binding.wire()), binding);
    }
    for bad in ["", "Bridge0", "en", "0", "en0x", "en-0", "abcdefghijklmn12"] {
        assert_eq!(LaneBinding::parse(bad), None, "{bad}");
    }
    // What a newer peer sends that this build cannot read is `auto`.
    for unknown in ["usb", "if:../x", "if:", "if:EN0", ""] {
        assert_eq!(
            LaneBinding::from_wire(unknown),
            LaneBinding::Auto,
            "{unknown}"
        );
    }
    assert_eq!(LaneBinding::Interface("en7".into()).to_string(), "en7");
    assert_eq!(LaneBinding::PeerLink.to_string(), "peerlink");
    assert!(LaneBinding::Kind(LaneKind::Wifi).explicit());
    assert!(LaneBinding::Interface("en7".into()).explicit());
    assert!(!LaneBinding::Auto.explicit());
    assert!(!LaneBinding::PeerLink.explicit());
}

#[test]
fn auto_is_thunderbolt_unless_the_other_end_is_explicit() {
    use LaneKind::*;
    let auto = LaneBinding::Auto;
    assert!(auto.admits(Thunderbolt, "bridge0", false));
    assert!(!auto.admits(Wifi, "en0", false));
    assert!(auto.admits(Wifi, "en0", true));
    assert!(!LaneBinding::PeerLink.admits(Thunderbolt, "bridge0", true));
    let wifi = LaneBinding::Kind(Wifi);
    assert!(wifi.admits(Wifi, "en0", false));
    assert!(!wifi.admits(Thunderbolt, "bridge0", true));
    let named = LaneBinding::Interface("en7".into());
    assert!(named.admits(Other, "en7", false));
    assert!(!named.admits(Ethernet, "en8", true));
}

#[test]
fn an_interface_without_an_address_is_not_usable() {
    let mut bare = interface(3, "en3", LaneKind::Ethernet, true);
    assert!(bare.usable());
    bare.v4.clear();
    assert!(bare.usable(), "a link-local address is enough");
    bare.v6_link_local.clear();
    assert!(!bare.usable());
    let down = interface(3, "en3", LaneKind::Ethernet, false);
    assert!(down.has_address() && !down.usable());
    let mut loopback = interface(1, "lo0", LaneKind::Thunderbolt, true);
    loopback.v4 = vec![Ipv4Addr::LOCALHOST];
    assert!(!loopback.loopback_only(), "it has a link-local address");
    loopback.v6_link_local.clear();
    assert!(loopback.loopback_only());
}

#[test]
fn auto_opens_thunderbolt_endpoints_until_a_peer_is_explicit() {
    let peer = id(2);
    let mut state = State {
        wants: wanting(&[peer], LaneBinding::Auto),
        interfaces: mac(),
        ..Default::default()
    };
    assert_eq!(state.desired_endpoints(), HashSet::from([7]));
    state.peers.insert(
        peer,
        Peer {
            offer: Some(offer(LaneBinding::Kind(LaneKind::Wifi), Vec::new())),
            ..Default::default()
        },
    );
    assert_eq!(state.desired_endpoints(), HashSet::from([7, 4]));
    state.wants.binding = LaneBinding::Interface("en0".into());
    assert_eq!(state.desired_endpoints(), HashSet::from([4]));
    state.wants.binding = LaneBinding::PeerLink;
    assert!(state.desired_endpoints().is_empty());
    state.wants = wanting(&[], LaneBinding::Auto);
    assert!(
        state.desired_endpoints().is_empty(),
        "no wanted peer, no socket"
    );
}

fn endpoint(name: &str, kind: LaneKind) -> Endpoint {
    let signer: muster_core::SharedSigner = Arc::new(muster_core::SoftSigner::generate());
    let identity = crate::tls::TlsIdentity::new(signer).unwrap();
    let roster = Arc::new(std::sync::RwLock::new(muster_core::roster::Roster::new()));
    let probe = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    Endpoint {
        name: name.into(),
        kind,
        port,
        endpoint: quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap(),
        server: lane_server_config(&identity, Trust::new(roster)).unwrap(),
        probe,
    }
}

#[tokio::test]
async fn an_offer_lists_endpoints_only_to_a_wanted_peer() {
    let (wanted, other) = (id(2), id(3));
    let mut wants = wanting(&[wanted], LaneBinding::Auto);
    wants.peers.insert(wanted, PeerWant { learned: true });
    let mut state = State {
        wants,
        run_token: 7,
        interfaces: mac(),
        ..Default::default()
    };
    state
        .endpoints
        .insert(7, endpoint("bridge0", LaneKind::Thunderbolt));
    let port = state.endpoints[&7].port;
    let sent = state.offer_for(&wanted);
    assert_eq!(sent.run_token, 7);
    assert!(sent.learned);
    assert_eq!(sent.binding, LaneBinding::Auto);
    assert_eq!(
        sent.endpoints,
        vec![OfferedEndpoint {
            kind: LaneKind::Thunderbolt,
            interface: "bridge0".into(),
            port,
            up: true,
            link_local: vec!["fe80::7".parse().unwrap()],
            v4: vec![Ipv4Addr::new(192, 0, 2, 7)],
        }]
    );
    let told = state.offer_for(&other);
    assert!(told.endpoints.is_empty());
    assert!(!told.learned);
    assert_eq!(told.run_token, 7);
    // To a member it does not want, this Mac uses no lane.
    assert_eq!(told.binding, LaneBinding::PeerLink);
    // It survives the encoding it is sent in.
    assert_eq!(LaneOffer::decode(&sent.encode()).unwrap(), Some(sent));
}

#[test]
fn interface_changes_kick_dials_and_a_member_flap_is_its_bridges() {
    let peer = id(2);
    let me = id(1);
    let t0 = Instant::now();
    let mut state = State {
        wants: wanting(&[peer], LaneBinding::Auto),
        interfaces: mac(),
        ..Default::default()
    };
    let mut known = Peer::default();
    let mut idle = Redial::new(t0, false);
    // Far past the burst: the next attempt is seconds away.
    let late = t0 + Duration::from_secs(30);
    idle.attempted(late);
    known.dials.insert(
        7,
        Dial {
            redial: idle.clone(),
            in_flight: 0,
            blocked: true,
        },
    );
    known.dials.insert(
        4,
        Dial {
            redial: idle,
            in_flight: 0,
            blocked: false,
        },
    );
    state.peers.insert(peer, known);
    let now = late + Duration::from_millis(10);
    assert!(!state.peers[&peer].dials[&7].redial.due(now));

    // A member port of bridge0 flapped: bridge0's dial bursts again.
    let mut events = Vec::new();
    state.apply_interfaces(
        mac(),
        &HashSet::from(["en2".to_string()]),
        me,
        now,
        &mut events,
    );
    let dials = &state.peers[&peer].dials;
    assert!(dials[&7].redial.due(now));
    assert!(dials[&7].redial.bursting(now));
    assert!(!dials[&7].blocked, "a change clears a blocked send");
    assert!(!dials[&4].redial.due(now), "Wi-Fi was not touched");
    assert!(events.is_empty(), "the table did not change: {events:?}");

    // Wi-Fi went down and came back: its dial bursts on the way up.
    let mut down = mac();
    down[1].up = false;
    state.apply_interfaces(down, &HashSet::new(), me, now, &mut events);
    assert_eq!(events, vec![LaneEvent::Interfaces]);
    assert!(!state.peers[&peer].dials[&4].redial.due(now));
    events.clear();
    state.apply_interfaces(mac(), &HashSet::new(), me, now, &mut events);
    assert!(state.peers[&peer].dials[&4].redial.due(now));

    // The bridge went away: its dials and endpoint with it.
    let gone: Vec<LocalInterface> = mac().into_iter().filter(|i| i.index != 7).collect();
    state.apply_interfaces(gone, &HashSet::new(), me, now, &mut events);
    assert!(!state.peers[&peer].dials.contains_key(&7));
    assert_eq!(state.read_at, Some(now));
}

#[test]
fn the_higher_id_waits_a_second_on_a_kick() {
    let peer = id(2);
    let t0 = Instant::now();
    let mut state = State {
        interfaces: mac(),
        ..Default::default()
    };
    let mut known = Peer::default();
    let mut redial = Redial::new(t0, false);
    redial.attempted(t0 + Duration::from_secs(30));
    known.dials.insert(
        7,
        Dial {
            redial,
            in_flight: 0,
            blocked: false,
        },
    );
    state.peers.insert(peer, known);
    let now = t0 + Duration::from_secs(31);
    let mut events = Vec::new();
    state.apply_interfaces(
        mac(),
        &HashSet::from(["bridge0".to_string()]),
        id(9),
        now,
        &mut events,
    );
    let redial = &state.peers[&peer].dials[&7].redial;
    assert!(!redial.due(now));
    assert!(redial.due(now + Duration::from_secs(1)));
}

fn status_of(state: State, peer: DeviceId, now: Instant) -> LaneStatus {
    lanes_with(state).status(&peer, now)
}

#[test]
fn status_reads_why_there_is_no_lane() {
    let peer = id(2);
    let now = Instant::now();
    let base = || State {
        wants: wanting(&[peer], LaneBinding::Auto),
        interfaces: mac(),
        ..Default::default()
    };
    let with_offer = |mut state: State, offer: LaneOffer| {
        state.peers.entry(peer).or_default().offer = Some(offer);
        state
    };
    let thunderbolt = || {
        offer(
            LaneBinding::Auto,
            vec![offered(LaneKind::Thunderbolt, "bridge0", true)],
        )
    };

    // Not a desk peer, or PeerLink on either end.
    let mut unwanted = base();
    unwanted.wants.peers.clear();
    assert_eq!(status_of(unwanted, peer, now).state, LaneState::NotUsed);
    let mut peerlink = base();
    peerlink.wants.binding = LaneBinding::PeerLink;
    assert_eq!(status_of(peerlink, peer, now).state, LaneState::NotUsed);
    let theirs = with_offer(base(), offer(LaneBinding::PeerLink, Vec::new()));
    let status = status_of(theirs, peer, now);
    assert_eq!(status.state, LaneState::NotUsed);
    assert_eq!(status.peer_binding, Some(LaneBinding::PeerLink));

    // Neither end has Thunderbolt.
    let mut wifi_only = base();
    wifi_only
        .interfaces
        .retain(|i| i.kind != LaneKind::Thunderbolt);
    let wifi_only = with_offer(wifi_only, offer(LaneBinding::Auto, Vec::new()));
    assert_eq!(status_of(wifi_only, peer, now).state, LaneState::NotUsed);

    // This end's Thunderbolt is down; then the peer's.
    let mut down = base();
    for interface in &mut down.interfaces {
        interface.up = false;
    }
    let status = status_of(with_offer(down, thunderbolt()), peer, now);
    assert_eq!(status.state, LaneState::Down);
    assert_eq!(status.interface.as_deref(), Some("bridge0"));
    let peer_down = offer(
        LaneBinding::Auto,
        vec![offered(LaneKind::Thunderbolt, "bridge0", false)],
    );
    let status = status_of(with_offer(base(), peer_down), peer, now);
    assert_eq!(status.state, LaneState::PeerDown);
    assert_eq!(status.peer_interface.as_deref(), Some("bridge0"));
    assert_eq!(
        status_of(base(), peer, now).state,
        LaneState::PeerDown,
        "no offer yet"
    );

    // Both up: connecting until the burst ends, then unreachable.
    assert_eq!(
        status_of(with_offer(base(), thunderbolt()), peer, now).state,
        LaneState::Connecting
    );
    let dialing = |redial: Redial, blocked: bool| {
        let mut state = with_offer(base(), thunderbolt());
        state.peers.get_mut(&peer).unwrap().dials.insert(
            7,
            Dial {
                redial,
                in_flight: 0,
                blocked,
            },
        );
        state
    };
    let later = now + Duration::from_secs(60);
    assert_eq!(
        status_of(dialing(Redial::new(now, false), false), peer, now).state,
        LaneState::Connecting
    );
    assert_eq!(
        status_of(dialing(Redial::new(now, false), false), peer, later).state,
        LaneState::Unreachable
    );
    assert_eq!(
        status_of(dialing(Redial::new(now, false), true), peer, now).state,
        LaneState::Blocked
    );

    // An older Muster.
    let mut old = base();
    old.peers.entry(peer).or_default().unsupported = Some((1, now + UNSUPPORTED_FOR));
    assert_eq!(status_of(old, peer, now).state, LaneState::Unsupported);
}

/// A peer that closed this Mac's lane as unwanted reads peer down, and the
/// driver does not dial it, until it offers again (even the same offer).
#[test]
fn a_peer_that_turned_the_lane_away_reads_peer_down_until_it_offers() {
    let peer = id(2);
    let now = Instant::now();
    let thunderbolt = offer(
        LaneBinding::Auto,
        vec![offered(LaneKind::Thunderbolt, "bridge0", true)],
    );
    let mut state = State {
        wants: wanting(&[peer], LaneBinding::Auto),
        interfaces: mac(),
        ..Default::default()
    };
    state.peers.insert(
        peer,
        Peer {
            offer: Some(thunderbolt.clone()),
            turned_away: true,
            ..Default::default()
        },
    );
    let lanes = lanes_with(state);
    assert_eq!(lanes.status(&peer, now).state, LaneState::PeerDown);
    lanes.received(id(1), peer, thunderbolt);
    assert!(!lanes.state.lock().unwrap().peers[&peer].turned_away);
    assert_eq!(lanes.status(&peer, now).state, LaneState::Connecting);
}

/// Status reads the table the driver last read, never the system: while
/// no lane is wanted nothing is read and nothing is listed (archived ADR 0452 §2),
/// however often status asks.
#[test]
fn interfaces_come_only_from_the_drivers_reads() {
    struct Counting(std::sync::atomic::AtomicUsize);
    impl InterfaceSource for Counting {
        fn snapshot(&self) -> Vec<LocalInterface> {
            self.0.fetch_add(1, Ordering::Relaxed);
            mac()
        }
        fn watch(&self) -> Option<mpsc::UnboundedReceiver<InterfaceChange>> {
            None
        }
    }
    let counting = Arc::new(Counting(std::sync::atomic::AtomicUsize::new(0)));
    let source: Arc<dyn InterfaceSource> = counting.clone();
    let lanes = lanes_with(State {
        source: Some(source),
        interfaces: mac(),
        read_at: Some(Instant::now()),
        ..Default::default()
    });
    for _ in 0..3 {
        assert!(lanes.interfaces().is_empty(), "no lane is wanted");
    }
    {
        let mut state = lanes.state.lock().unwrap();
        state.wants = wanting(&[id(2)], LaneBinding::Auto);
        state.read_at = None;
    }
    assert!(lanes.interfaces().is_empty(), "not read yet");
    lanes.state.lock().unwrap().read_at = Some(Instant::now());
    let listed: Vec<String> = lanes.interfaces().into_iter().map(|i| i.name).collect();
    assert_eq!(listed, ["bridge0", "en0", "en5"]);
    assert_eq!(
        counting.0.load(Ordering::Relaxed),
        0,
        "status read the system"
    );
}

#[test]
fn an_explicit_peer_opens_this_ends_wifi_and_status_shows_both_bindings() {
    let peer = id(2);
    let now = Instant::now();
    let mut state = State {
        wants: wanting(&[peer], LaneBinding::Auto),
        interfaces: mac()
            .into_iter()
            .filter(|i| i.kind == LaneKind::Wifi)
            .collect(),
        ..Default::default()
    };
    let mut theirs = offer(
        LaneBinding::Kind(LaneKind::Wifi),
        vec![offered(LaneKind::Wifi, "en0", true)],
    );
    theirs.learned = true;
    state.peers.entry(peer).or_default().offer = Some(theirs);
    assert_eq!(state.desired_endpoints(), HashSet::from([4]));
    let status = status_of(state, peer, now);
    assert_eq!(status.state, LaneState::Connecting);
    assert_eq!(status.interface.as_deref(), Some("en0"));
    assert_eq!(status.kind, Some(LaneKind::Wifi));
    assert_eq!(status.peer_binding, Some(LaneBinding::Kind(LaneKind::Wifi)));
    assert_eq!(status.peer_interface.as_deref(), Some("en0"));
    assert!(status.peer_learned);
    assert_eq!(status.peer_run_token, Some(42));
    assert!(status.lane.is_none() && status.rtt.is_none());
}

#[test]
fn a_wanted_peers_offer_is_recorded_once_and_kicks_its_dials() {
    let peer = id(2);
    let lanes = Lanes::new(false);
    let mut events = lanes.subscribe();
    {
        let mut state = lanes.state.lock().unwrap();
        state.wants = wanting(&[peer], LaneBinding::Auto);
        let mut known = Peer {
            unsupported: Some((1, Instant::now() + UNSUPPORTED_FOR)),
            ..Default::default()
        };
        let mut redial = Redial::new(Instant::now(), false);
        redial.attempted(Instant::now() + Duration::from_secs(30));
        known.dials.insert(
            7,
            Dial {
                redial,
                in_flight: 0,
                blocked: false,
            },
        );
        state.peers.insert(peer, known);
    }
    lanes.received(
        id(1),
        peer,
        offer(
            LaneBinding::Auto,
            vec![offered(LaneKind::Thunderbolt, "bridge0", true)],
        ),
    );
    assert_eq!(events.try_recv().unwrap(), LaneEvent::Offer(peer));
    {
        let state = lanes.state.lock().unwrap();
        let known = &state.peers[&peer];
        assert!(known.unsupported.is_none(), "an offer is support");
        assert!(known.dials[&7].redial.due(Instant::now()));
    }
    lanes.received(
        id(1),
        peer,
        offer(
            LaneBinding::Auto,
            vec![offered(LaneKind::Thunderbolt, "bridge0", true)],
        ),
    );
    assert!(events.try_recv().is_err(), "the same offer is not news");
}

#[test]
fn v4_mapped_remotes_read_as_ipv4() {
    let mapped: SocketAddr = "[::ffff:192.0.2.4]:5000".parse().unwrap();
    assert_eq!(
        plain(mapped),
        "192.0.2.4:5000".parse::<SocketAddr>().unwrap()
    );
    let scoped: SocketAddr = "[fe80::4%7]:5000".parse().unwrap();
    assert_eq!(plain(scoped), scoped);
}

#[test]
fn peerlink_only_services_are_never_carried() {
    for service in [
        pair::SERVICE,
        gossip::SERVICE,
        heartbeat::SERVICE,
        forward::SERVICE,
        scope_compat::SERVICE,
        remote_desktop::SERVICE,
        SERVICE,
    ] {
        assert!(PEERLINK_ONLY.contains(&service), "{service}");
    }
}

#[test]
fn a_reply_or_its_absence_says_whether_the_peer_has_lanes() {
    let ours = offer(LaneBinding::Auto, Vec::new());
    assert_eq!(
        judge(Ok(Some(ours.encode())), true),
        (Outcome::Answered, Some(ours.clone()))
    );
    // A newer peer's offer: it has lanes, this build just cannot read it.
    let mut newer = ours.encode();
    newer[0] = offer::OFFER_VERSION + 1;
    assert_eq!(judge(Ok(Some(newer)), true), (Outcome::Answered, None));
    // An older Muster ACKs a service it does not know, then drops it.
    for dropped in [Ok(None), Err(Error::Io("reset".into()))] {
        assert_eq!(
            judge(dropped, true),
            (Outcome::Unsupported(UNSUPPORTED_FOR), None)
        );
    }
    assert_eq!(
        judge(Ok(Some(vec![1, 2, 3])), true),
        (Outcome::Unsupported(UNSUPPORTED_FOR), None)
    );
    // The link itself went away: nothing is learned about the peer.
    for lost in [Ok(None), Err(Error::Io("closed".into()))] {
        assert_eq!(judge(lost, false), (Outcome::Failed, None));
    }
}

/// Both ends keep the same one of two connections for a lane, whichever
/// they see first: in a simultaneous dial the one the lower id initiated;
/// of two one end dialed, that end's choice, which the other end awaits.
#[test]
fn a_second_connection_settles_the_same_way_at_both_ends() {
    use quinn::Side::{Client, Server};
    let (lower, higher) = (id(1), id(2));
    // "low" is the connection the lower id initiated, "high" the other.
    // Each end's sides: (registered, newcomer), in both arrival orders.
    for (me, peer, low, high) in [
        (lower, higher, Client, Server),
        (higher, lower, Server, Client),
    ] {
        assert_eq!(
            settle(me, peer, (low, high), false),
            Duplicate::CloseNew,
            "{me:?} keeps the lower id's connection it registered first"
        );
        assert_eq!(
            settle(me, peer, (high, low), false),
            Duplicate::Replace,
            "{me:?} moves to the lower id's connection when it comes second"
        );
    }
    for (me, peer) in [(lower, higher), (higher, lower)] {
        // This end dialed both: it keeps the first.
        assert_eq!(
            settle(me, peer, (Client, Client), false),
            Duplicate::CloseNew
        );
        // The peer dialed both: its choice, not the arrival order here.
        assert_eq!(
            settle(me, peer, (Server, Server), false),
            Duplicate::AwaitPeer
        );
        // Past the settle window a new connection replaces the old one.
        for sides in [
            (Client, Server),
            (Server, Client),
            (Client, Client),
            (Server, Server),
        ] {
            assert_eq!(settle(me, peer, sides, true), Duplicate::Replace);
        }
    }
}

#[test]
fn a_new_run_token_is_owed_to_every_wanted_member() {
    let (b, c) = (id(2), id(3));
    let lanes = lanes_with(State {
        run_token: 7,
        wants: wanting(&[b, c], LaneBinding::Auto),
        ..Default::default()
    });
    lanes.renew_token();
    let state = lanes.state.lock().unwrap();
    assert_ne!(state.run_token, 7);
    assert_eq!(state.token_push, HashSet::from([b, c]));
    for peer in [b, c] {
        assert_eq!(state.offer_for(&peer).run_token, state.run_token);
    }
}

/// `enforce_membership` forgets a removed member's offer at once (its
/// lanes close there too), even when no lane is wanted to drive reconcile.
#[test]
fn a_removed_members_offer_is_forgotten_at_once() {
    let b = id(2);
    let known = Peer {
        offer: Some(offer(
            LaneBinding::Auto,
            vec![offered(LaneKind::Thunderbolt, "bridge0", true)],
        )),
        ..Default::default()
    };
    let lanes = lanes_with(State {
        peers: HashMap::from([(b, known)]),
        ..Default::default()
    });
    // A roster B is not in.
    let roster = muster_core::roster::Roster::new();
    lanes.retain_members(&Trust::new(Arc::new(std::sync::RwLock::new(roster))));
    assert!(lanes.state.lock().unwrap().peers.is_empty());
}
