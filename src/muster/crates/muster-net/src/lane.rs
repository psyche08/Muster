//! Desk lanes (ADR 0017): a QUIC connection to a member on a socket bound to
//! one local interface, beside the member's PeerLink connection and outside
//! it. MagicSock never sees a lane, the relay never carries one, a lane is
//! not in `Node::connections`, and a lane carries only the service streams
//! an application accepts on it (the desk).
//!
//! - Which interfaces exist, their kind and whether their link is up come
//!   from an [`InterfaceSource`] (musterd adapts muster-platform's macOS
//!   reader and kernel-event watcher). Without a source, or without wanted
//!   peers, nothing here reads an interface or opens a socket.
//! - Peers learn each other's lane endpoints from [`offer::LaneOffer`]s on
//!   the members-only `lane` service of their PeerLink connection. A Mac
//!   sends one only when it has a lane endpoint, an explicit binding or a
//!   learned binding, after its run token changed, or to a member that sent
//!   it one; a member's reply is on the same stream. A pair without lane
//!   interfaces exchanges nothing. A member this Mac stops wanting is told
//!   so once: its offer then says `peerlink` with no endpoints.
//! - A lane the peer closed as unwanted is not dialed again until the peer
//!   offers anew or dials this Mac itself.
//! - Both ends dial on [`schedule`]; the connection the lower device id
//!   initiated survives a simultaneous dial, as on PeerLink. Of two
//!   connections one end dialed, that end keeps one and closes the other,
//!   and the end that accepted them follows its choice.
//! - [`LaneEvent`]s report each lane up and down, with its interface.

pub mod offer;
pub mod schedule;
mod socket;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use muster_core::identity::DeviceId;
use quinn::{Connection, RecvStream, SendStream};
use tokio::sync::{Notify, broadcast, mpsc};

use crate::node::{ACK_OK, ACK_REFUSED, Node};
use crate::stream::{read_hello, read_message, write_message};
use crate::tls::{SERVER_NAME, Trust, lane_client_config, lane_server_config, peer_device_id};
use crate::{Error, forward, gossip, heartbeat, pair, remote_desktop, scope_compat};
use offer::{LaneOffer, OfferedEndpoint};
use schedule::Redial;

/// The members-only offer service on PeerLink.
pub const SERVICE: &str = "lane";
pub const VERSION: u32 = 1;

/// A lane's QUIC keepalive and idle timeout: a lane whose link died without
/// a kernel event is closed within the idle timeout.
pub const KEEPALIVE: Duration = Duration::from_secs(1);
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(3);
/// One dial's handshake deadline.
pub const HANDSHAKE: Duration = Duration::from_secs(1);
/// How often the interface table is read again while a lane is wanted or
/// up, for a change no kernel event reported.
pub const POLL: Duration = Duration::from_secs(1);
/// An older peer that took the offer service and dropped it (or refused
/// it) is not asked again on that PeerLink connection for this long.
pub const UNSUPPORTED_FOR: Duration = Duration::from_secs(600);
/// A refusal may be a peer that has not yet seen this Mac join; it is asked
/// again sooner.
const REFUSED_FOR: Duration = Duration::from_secs(30);
/// The driver's tick while a lane is wanted or up.
const TICK: Duration = Duration::from_millis(50);
/// Two connections for one lane within this window are a simultaneous dial.
const SETTLE: Duration = Duration::from_secs(2);
/// How long a second connection the peer dialed waits for the peer to close
/// one of its two: longer than the idle timeout, so the one it dropped has
/// ended by then even if its close was lost.
const PEER_CHOICE: Duration = Duration::from_secs(6);
const OFFER_TIMEOUT: Duration = Duration::from_secs(3);
/// After an offer exchange failed for another reason, wait this long.
const OFFER_RETRY: Duration = Duration::from_secs(1);
const MAX_OFFER: usize = 4096;
/// Attempts in flight at once for one (peer, interface).
const MAX_IN_FLIGHT: u8 = 4;

/// Application close codes on a lane.
pub const CLOSE_REPLACED: u32 = 0;
pub const CLOSE_NOT_MEMBER: u32 = 1;
/// This end's interface went down.
pub const CLOSE_LANE_DOWN: u32 = 2;
/// Not a lane this end takes: not a wanted peer, or not an interface its
/// binding allows.
pub const CLOSE_UNWANTED: u32 = 3;

/// Services a lane never carries, whatever the application accepts.
const PEERLINK_ONLY: &[&str] = &[
    pair::SERVICE,
    gossip::SERVICE,
    heartbeat::SERVICE,
    forward::SERVICE,
    scope_compat::SERVICE,
    remote_desktop::SERVICE,
    SERVICE,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LaneKind {
    Thunderbolt,
    Wifi,
    Ethernet,
    Other,
}

impl LaneKind {
    pub fn code(self) -> u8 {
        match self {
            Self::Thunderbolt => 1,
            Self::Wifi => 2,
            Self::Ethernet => 3,
            Self::Other => 4,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Thunderbolt,
            2 => Self::Wifi,
            3 => Self::Ethernet,
            _ => Self::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Thunderbolt => "thunderbolt",
            Self::Wifi => "wifi",
            Self::Ethernet => "ethernet",
            Self::Other => "other",
        }
    }
}

/// Which interface this Mac's lanes may use: its owner's
/// `muster desk options --interface` (ADR 0017). Explicit choices are per
/// end: they bind this Mac's lane socket only.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum LaneBinding {
    /// Thunderbolt when both ends have it; nothing else unless the peer's
    /// binding is explicit.
    #[default]
    Auto,
    /// No lane: the desk follows PeerLink (`vnet` is an alias).
    PeerLink,
    Kind(LaneKind),
    /// One interface by its BSD name, for an adapter the classifier does
    /// not know.
    Interface(String),
}

impl LaneBinding {
    /// What the owner typed: `auto`, `peerlink` or `vnet`, `thunderbolt`,
    /// `wifi`, `ethernet`, or a BSD name such as `bridge0` or `en7`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        Some(match text {
            "auto" => Self::Auto,
            "peerlink" | "vnet" => Self::PeerLink,
            "thunderbolt" => Self::Kind(LaneKind::Thunderbolt),
            "wifi" => Self::Kind(LaneKind::Wifi),
            "ethernet" => Self::Kind(LaneKind::Ethernet),
            name if bsd_name(name) => Self::Interface(name.to_string()),
            _ => return None,
        })
    }

    /// The form offers carry; names are prefixed so none reads as a kind.
    pub fn wire(&self) -> String {
        match self {
            Self::Auto => "auto".into(),
            Self::PeerLink => "peerlink".into(),
            Self::Kind(kind) => kind.as_str().into(),
            Self::Interface(name) => format!("if:{name}"),
        }
    }

    /// A binding a newer peer sends that this build does not know reads as
    /// `auto`: Thunderbolt only, never strict.
    pub fn from_wire(text: &str) -> Self {
        match text {
            "peerlink" => Self::PeerLink,
            "thunderbolt" => Self::Kind(LaneKind::Thunderbolt),
            "wifi" => Self::Kind(LaneKind::Wifi),
            "ethernet" => Self::Kind(LaneKind::Ethernet),
            _ => match text.strip_prefix("if:") {
                Some(name) if bsd_name(name) => Self::Interface(name.to_string()),
                _ => Self::Auto,
            },
        }
    }

    /// A kind or a named interface: strict from the first moment.
    pub fn explicit(&self) -> bool {
        matches!(self, Self::Kind(_) | Self::Interface(_))
    }

    /// Whether this end's lane may use an interface of `kind` named `name`,
    /// when the other end's binding is `other_explicit` or not.
    pub fn admits(&self, kind: LaneKind, name: &str, other_explicit: bool) -> bool {
        match self {
            Self::Auto => other_explicit || kind == LaneKind::Thunderbolt,
            Self::PeerLink => false,
            Self::Kind(wanted) => kind == *wanted,
            Self::Interface(wanted) => name == wanted,
        }
    }
}

impl fmt::Display for LaneBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Interface(name) => f.write_str(name),
            other => f.write_str(&other.wire()),
        }
    }
}

/// `en0`, `bridge0`: letters, then a unit, within `IFNAMSIZ`.
fn bsd_name(text: &str) -> bool {
    let letters = text.bytes().take_while(u8::is_ascii_lowercase).count();
    letters > 0
        && text.len() > letters
        && text.len() <= 15
        && text.bytes().skip(letters).all(|b| b.is_ascii_digit())
}

/// One interface a lane may bind, as the source sees it now. Bridge
/// members are never listed: a member's link events are its bridge's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalInterface {
    pub index: u32,
    pub name: String,
    pub kind: LaneKind,
    /// Administratively up, running, and its link active.
    pub up: bool,
    pub v4: Vec<Ipv4Addr>,
    /// fe80::/10 addresses, without a scope.
    pub v6_link_local: Vec<Ipv6Addr>,
    /// A bridge's member ports, so their kernel events count as the
    /// bridge's.
    pub members: Vec<String>,
}

impl LocalInterface {
    pub fn has_address(&self) -> bool {
        !self.v4.is_empty() || !self.v6_link_local.is_empty()
    }

    /// Up and able to carry a lane.
    pub fn usable(&self) -> bool {
        self.up && self.has_address()
    }

    fn loopback_only(&self) -> bool {
        !self.v4.is_empty()
            && self.v4.iter().all(Ipv4Addr::is_loopback)
            && self.v6_link_local.is_empty()
    }

    fn touched_by(&self, names: &HashSet<String>) -> bool {
        names.contains(&self.name) || self.members.iter().any(|m| names.contains(m))
    }
}

/// Interfaces a debounced burst of kernel events touched, by BSD name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InterfaceChange {
    pub touched: Vec<String>,
}

/// This Mac's lane interfaces, from the operating system.
pub trait InterfaceSource: Send + Sync {
    /// The interfaces now: not loopback, tunnels or bridge members.
    fn snapshot(&self) -> Vec<LocalInterface>;
    /// A stream of changes, started on demand and stopped when the receiver
    /// is dropped; `None` when there is none (then the table is polled).
    fn watch(&self) -> Option<mpsc::UnboundedReceiver<InterfaceChange>>;
}

/// What the application wants of lanes: its binding, and the members it
/// may share a desk with (anyone else's lane is refused).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaneWants {
    pub binding: LaneBinding,
    pub peers: BTreeMap<DeviceId, PeerWant>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PeerWant {
    /// This Mac holds a learned Thunderbolt binding for the peer; told to
    /// it in offers, and an offer is sent while it holds.
    pub learned: bool,
}

/// One lane: which peer, on which of this Mac's interfaces, to where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneInfo {
    pub peer: DeviceId,
    pub index: u32,
    pub interface: String,
    pub kind: LaneKind,
    pub remote: SocketAddr,
    pub stable_id: usize,
}

/// Why a lane ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownCause {
    /// This Mac's interface went down or away.
    Interface,
    /// The peer closed it (its interface went down, or it left).
    Peer,
    /// The peer closed it as unwanted (code 3): it no longer wants a lane
    /// with this Mac, or not on that interface. It is not dialed again
    /// until the peer offers anew or dials this Mac.
    Unwanted,
    /// No packet within the idle timeout, or a transport error.
    Lost,
    /// Closed here for another reason: membership, the application no
    /// longer wants the peer or the interface, shutdown.
    Closed,
    /// A simultaneous dial's other connection replaced it.
    Replaced,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaneEvent {
    Up(LaneInfo),
    Down {
        lane: LaneInfo,
        cause: DownCause,
    },
    /// A peer's offer, or whether it supports lanes, changed.
    Offer(DeviceId),
    /// This Mac's lane interfaces changed.
    Interfaces,
}

/// A peer's lane as status shows it (ADR 0017 `DeskLaneState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneState {
    Up,
    /// Both ends can, and the first burst of dials is still running.
    Connecting,
    /// No interface this Mac's binding allows is up with an address.
    Down,
    /// The peer offers no endpoint this pair may use that is up, or no
    /// offer at all.
    PeerDown,
    /// Both ends are up and no handshake completes: an isolated access
    /// point, a filter, a firewall.
    Unreachable,
    /// A send was refused by this system (`EHOSTUNREACH` from an interface
    /// that is up with an address): Local Network privacy.
    Blocked,
    /// An older Muster without the lane service.
    Unsupported,
    /// No lane is used for this pair: the desk follows PeerLink.
    NotUsed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaneStatus {
    pub state: LaneState,
    pub lane: Option<LaneInfo>,
    pub rtt: Option<Duration>,
    /// This Mac's interface the state is about.
    pub interface: Option<String>,
    pub kind: Option<LaneKind>,
    pub peer_binding: Option<LaneBinding>,
    pub peer_interface: Option<String>,
    pub peer_learned: bool,
    pub peer_run_token: Option<u64>,
}

/// An interface for `DeskStatus.interfaces`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneInterface {
    pub name: String,
    pub kind: LaneKind,
    pub up: bool,
    /// The lane port while an endpoint is open on it.
    pub port: Option<u16>,
}

struct Endpoint {
    name: String,
    kind: LaneKind,
    port: u16,
    endpoint: quinn::Endpoint,
    /// Accepting while the interface is up; taken away while it is down,
    /// so a dial to a down interface fails instead of landing.
    server: quinn::ServerConfig,
    probe: std::net::UdpSocket,
}

struct Lane {
    connection: Connection,
    info: LaneInfo,
    adopted: Instant,
}

struct Dial {
    redial: Redial,
    in_flight: u8,
    blocked: bool,
}

#[derive(Default)]
struct Peer {
    offer: Option<LaneOffer>,
    /// The PeerLink connection an offer went out on, and the offer.
    sent: Option<(usize, LaneOffer)>,
    exchanging: bool,
    retry_at: Option<Instant>,
    /// Unsupported on that PeerLink connection until then.
    unsupported: Option<(usize, Instant)>,
    dials: HashMap<u32, Dial>,
    /// The peer closed this Mac's lane as unwanted: not dialed until it
    /// offers anew or dials this Mac.
    turned_away: bool,
}

impl Peer {
    fn unsupported(&self, now: Instant) -> bool {
        self.unsupported.is_some_and(|(_, until)| now < until)
    }
}

#[derive(Default)]
struct State {
    source: Option<Arc<dyn InterfaceSource>>,
    /// Bumped when the source is replaced, so the driver watches the new one.
    source_generation: u64,
    wants: LaneWants,
    run_token: u64,
    /// Members owed an offer because the run token changed while running.
    token_push: HashSet<DeviceId>,
    interfaces: Vec<LocalInterface>,
    read_at: Option<Instant>,
    endpoints: HashMap<u32, Endpoint>,
    lanes: HashMap<(DeviceId, u32), Lane>,
    peers: HashMap<DeviceId, Peer>,
    closed: bool,
}

impl State {
    fn interface(&self, index: u32) -> Option<&LocalInterface> {
        self.interfaces.iter().find(|i| i.index == index)
    }

    fn peer_explicit(&self, peer: &DeviceId) -> bool {
        self.peers
            .get(peer)
            .and_then(|p| p.offer.as_ref())
            .is_some_and(|o| o.binding.explicit())
    }

    fn has_lane(&self, peer: &DeviceId) -> bool {
        self.lanes
            .iter()
            .any(|((p, _), lane)| p == peer && lane.connection.close_reason().is_none())
    }

    /// The lane status and dialing prefer: Thunderbolt, then the oldest.
    fn best_lane(&self, peer: &DeviceId) -> Option<&Lane> {
        self.lanes
            .iter()
            .filter(|((p, _), lane)| p == peer && lane.connection.close_reason().is_none())
            .map(|(_, lane)| lane)
            .min_by_key(|lane| (lane.info.kind != LaneKind::Thunderbolt, lane.adopted))
    }

    /// Interfaces this Mac opens endpoints on: those its binding admits,
    /// with an address (or an endpoint already, kept across a flap). Auto
    /// opens non-Thunderbolt ones only while a wanted peer is explicit.
    fn desired_endpoints(&self) -> HashSet<u32> {
        if self.wants.peers.is_empty() {
            return HashSet::new();
        }
        let any_explicit = self.wants.peers.keys().any(|p| self.peer_explicit(p));
        self.interfaces
            .iter()
            .filter(|i| self.wants.binding.admits(i.kind, &i.name, any_explicit))
            .filter(|i| i.has_address() || self.endpoints.contains_key(&i.index))
            .map(|i| i.index)
            .collect()
    }

    /// Takes a new interface table: closes lanes on interfaces that went
    /// down or away, and kicks dials on those that came up or that a
    /// kernel event touched (a member port's event is its bridge's).
    fn apply_interfaces(
        &mut self,
        snapshot: Vec<LocalInterface>,
        touched: &HashSet<String>,
        me: DeviceId,
        now: Instant,
        events: &mut Vec<LaneEvent>,
    ) {
        let old: HashMap<u32, LocalInterface> = self
            .interfaces
            .iter()
            .map(|i| (i.index, i.clone()))
            .collect();
        let new: HashMap<u32, &LocalInterface> = snapshot.iter().map(|i| (i.index, i)).collect();
        for (index, before) in &old {
            match new.get(index) {
                None => {
                    // Gone, or renamed: its endpoint goes with it.
                    close_interface(self, *index, DownCause::Interface, events);
                    if let Some(endpoint) = self.endpoints.remove(index) {
                        endpoint
                            .endpoint
                            .close(CLOSE_LANE_DOWN.into(), b"interface gone");
                    }
                    for peer in self.peers.values_mut() {
                        peer.dials.remove(index);
                    }
                }
                Some(after) if after.name != before.name => {
                    close_interface(self, *index, DownCause::Interface, events);
                    if let Some(endpoint) = self.endpoints.remove(index) {
                        endpoint
                            .endpoint
                            .close(CLOSE_LANE_DOWN.into(), b"interface gone");
                    }
                }
                Some(after) if before.usable() && !after.usable() => {
                    // The endpoint and its port survive the flap; it takes
                    // no handshake until the link is back.
                    close_interface(self, *index, DownCause::Interface, events);
                    if let Some(endpoint) = self.endpoints.get(index) {
                        endpoint.endpoint.set_server_config(None);
                    }
                }
                Some(_) => {}
            }
        }
        for interface in &snapshot {
            let before = old.get(&interface.index);
            let came_up = interface.usable() && before.is_none_or(|b| !b.usable());
            let moved = before.is_some_and(|b| {
                b.v4 != interface.v4 || b.v6_link_local != interface.v6_link_local
            });
            if came_up && let Some(endpoint) = self.endpoints.get(&interface.index) {
                endpoint
                    .endpoint
                    .set_server_config(Some(endpoint.server.clone()));
            }
            if interface.usable() && (came_up || moved || interface.touched_by(touched)) {
                for (peer, known) in self.peers.iter_mut() {
                    if let Some(dial) = known.dials.get_mut(&interface.index) {
                        dial.redial.kick(now, me > *peer);
                        dial.blocked = false;
                    }
                }
            }
        }
        if self.interfaces != snapshot {
            events.push(LaneEvent::Interfaces);
        }
        self.interfaces = snapshot;
        self.read_at = Some(now);
    }

    fn offer_for(&self, peer: &DeviceId) -> LaneOffer {
        let want = self.wants.peers.get(peer);
        let mut endpoints: Vec<(u32, OfferedEndpoint)> = if want.is_some() {
            self.endpoints
                .iter()
                .filter_map(|(index, endpoint)| {
                    let interface = self.interface(*index)?;
                    Some((
                        *index,
                        OfferedEndpoint {
                            kind: endpoint.kind,
                            interface: endpoint.name.clone(),
                            port: endpoint.port,
                            up: interface.usable(),
                            link_local: interface.v6_link_local.clone(),
                            v4: interface.v4.clone(),
                        },
                    ))
                })
                .collect()
        } else {
            Vec::new()
        };
        endpoints.sort_by_key(|(index, _)| *index);
        LaneOffer {
            run_token: self.run_token,
            learned: want.is_some_and(|w| w.learned),
            // To a member it does not want, this Mac uses no lane: it says
            // `peerlink`, so the member neither dials nor stays strict.
            binding: if want.is_some() {
                self.wants.binding.clone()
            } else {
                LaneBinding::PeerLink
            },
            endpoints: endpoints.into_iter().map(|(_, e)| e).collect(),
        }
    }
}

/// What dialing needs from one reconcile, done after the lock is dropped.
struct Attempt {
    peer: DeviceId,
    index: u32,
    endpoint: quinn::Endpoint,
    targets: Vec<(Duration, SocketAddr)>,
}

/// The lanes of one node.
pub(crate) struct Lanes {
    state: Mutex<State>,
    events: broadcast::Sender<LaneEvent>,
    wake: Arc<Notify>,
    running: AtomicBool,
    allow_loopback: bool,
}

impl Lanes {
    pub(crate) fn new(allow_loopback: bool) -> Self {
        Self {
            state: Mutex::new(State {
                run_token: rand::random(),
                ..Default::default()
            }),
            events: broadcast::channel(256).0,
            wake: Arc::new(Notify::new()),
            running: AtomicBool::new(false),
            allow_loopback,
        }
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<LaneEvent> {
        self.events.subscribe()
    }

    pub(crate) fn run_token(&self) -> u64 {
        self.state.lock().unwrap().run_token
    }

    /// A new run token, told to every wanted member (their learned
    /// bindings for this Mac are dropped on it).
    pub(crate) fn renew_token(&self) {
        let mut state = self.state.lock().unwrap();
        state.run_token = rand::random();
        state.token_push = state.wants.peers.keys().copied().collect();
        drop(state);
        self.wake.notify_one();
    }

    pub(crate) fn set_source(&self, source: Option<Arc<dyn InterfaceSource>>) {
        let mut state = self.state.lock().unwrap();
        state.source = source;
        state.source_generation += 1;
        state.read_at = None;
        drop(state);
        self.wake.notify_one();
    }

    pub(crate) fn set_wants(&self, node: &Arc<Node>, wants: LaneWants) {
        {
            let mut state = self.state.lock().unwrap();
            if state.wants == wants {
                return;
            }
            let now = Instant::now();
            let higher_than = |peer: &DeviceId| node.device_id() > *peer;
            for peer in wants.peers.keys() {
                if !state.wants.peers.contains_key(peer)
                    && let Some(known) = state.peers.get_mut(peer)
                {
                    for dial in known.dials.values_mut() {
                        dial.redial.kick(now, higher_than(peer));
                    }
                }
            }
            state.wants = wants;
            if state.wants.peers.is_empty() {
                state.read_at = None;
            }
        }
        if !self.running.swap(true, Ordering::AcqRel) {
            tokio::spawn(run(Arc::downgrade(node)));
        }
        self.wake.notify_one();
    }

    /// Something to drive: a wanted peer, or a lane or endpoint to close.
    fn active(&self) -> bool {
        let state = self.state.lock().unwrap();
        !state.closed
            && (!state.wants.peers.is_empty()
                || !state.lanes.is_empty()
                || !state.endpoints.is_empty())
    }

    fn closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }

    pub(crate) fn lane(&self, peer: &DeviceId) -> Option<(Connection, LaneInfo)> {
        let state = self.state.lock().unwrap();
        state
            .best_lane(peer)
            .map(|lane| (lane.connection.clone(), lane.info.clone()))
    }

    pub(crate) fn lanes(&self) -> Vec<LaneInfo> {
        let state = self.state.lock().unwrap();
        let mut lanes: Vec<LaneInfo> = state
            .lanes
            .values()
            .filter(|lane| lane.connection.close_reason().is_none())
            .map(|lane| lane.info.clone())
            .collect();
        lanes.sort_by_key(|lane| (lane.peer, lane.index));
        lanes
    }

    /// This Mac's lane interfaces as the driver last read them, for status.
    /// Never reads the system itself, so status may ask on every tick:
    /// while no lane is wanted nothing is read (archived ADR 0452 §2) and nothing is
    /// listed.
    pub(crate) fn interfaces(&self) -> Vec<LaneInterface> {
        let state = self.state.lock().unwrap();
        if state.wants.peers.is_empty() || state.read_at.is_none() {
            return Vec::new();
        }
        state
            .interfaces
            .iter()
            .map(|i| LaneInterface {
                port: state.endpoints.get(&i.index).map(|e| e.port),
                up: i.usable(),
                kind: i.kind,
                name: i.name.clone(),
            })
            .collect()
    }

    /// Whether `lane` is still the registered one.
    fn current(&self, lane: &LaneInfo) -> bool {
        let state = self.state.lock().unwrap();
        !state.closed
            && state
                .lanes
                .get(&(lane.peer, lane.index))
                .is_some_and(|l| l.info.stable_id == lane.stable_id)
    }

    pub(crate) fn status(&self, peer: &DeviceId, now: Instant) -> LaneStatus {
        let state = self.state.lock().unwrap();
        let want = state.wants.peers.get(peer).copied();
        let known = state.peers.get(peer);
        let offer = known.and_then(|p| p.offer.as_ref());
        let binding = &state.wants.binding;
        let peer_explicit = offer.is_some_and(|o| o.binding.explicit());
        let local: Vec<&LocalInterface> = state
            .interfaces
            .iter()
            .filter(|i| binding.admits(i.kind, &i.name, peer_explicit))
            .collect();
        let remote: Vec<&OfferedEndpoint> = offer
            .map(|o| {
                o.endpoints
                    .iter()
                    .filter(|e| o.binding.admits(e.kind, &e.interface, binding.explicit()))
                    .collect()
            })
            .unwrap_or_default();
        let best = state.best_lane(peer);
        let chosen = best
            .and_then(|lane| state.interface(lane.info.index))
            .or_else(|| local.iter().copied().find(|i| i.usable()))
            .or_else(|| local.first().copied());
        let dials: Vec<&Dial> = known
            .map(|p| local.iter().filter_map(|i| p.dials.get(&i.index)).collect())
            .unwrap_or_default();
        let lane_state = if best.is_some() {
            LaneState::Up
        } else if want.is_none()
            || *binding == LaneBinding::PeerLink
            || offer.is_some_and(|o| o.binding == LaneBinding::PeerLink)
        {
            LaneState::NotUsed
        } else if known.is_some_and(|p| p.unsupported(now)) {
            LaneState::Unsupported
        } else if *binding == LaneBinding::Auto
            && !want.is_some_and(|w| w.learned)
            && !peer_explicit
            && local.is_empty()
            && remote.is_empty()
        {
            // Neither end has Thunderbolt: the pair never uses a lane.
            LaneState::NotUsed
        } else if !local.iter().any(|i| i.usable()) {
            LaneState::Down
        } else if !remote.iter().any(|e| e.up) || known.is_some_and(|p| p.turned_away) {
            LaneState::PeerDown
        } else if dials.iter().any(|d| d.blocked) {
            LaneState::Blocked
        } else if dials.is_empty() || dials.iter().any(|d| d.redial.bursting(now)) {
            LaneState::Connecting
        } else {
            LaneState::Unreachable
        };
        LaneStatus {
            state: lane_state,
            lane: best.map(|lane| lane.info.clone()),
            rtt: best.map(|lane| lane.connection.rtt()),
            interface: chosen.map(|i| i.name.clone()),
            kind: chosen.map(|i| i.kind),
            peer_binding: offer.map(|o| o.binding.clone()),
            peer_interface: remote
                .iter()
                .find(|e| e.up)
                .or(remote.first())
                .map(|e| e.interface.clone()),
            peer_learned: offer.is_some_and(|o| o.learned),
            peer_run_token: offer.map(|o| o.run_token),
        }
    }

    /// Closes lanes to members no longer in the roster, and forgets their
    /// offers. The roster is read without this registry's lock held.
    pub(crate) fn retain_members(&self, trust: &Trust) {
        let known: HashSet<DeviceId> = {
            let state = self.state.lock().unwrap();
            state
                .lanes
                .keys()
                .map(|(peer, _)| *peer)
                .chain(state.peers.keys().copied())
                .collect()
        };
        let gone: HashSet<DeviceId> = known
            .into_iter()
            .filter(|peer| !trust.is_member(peer))
            .collect();
        if gone.is_empty() {
            return;
        }
        let mut events = Vec::new();
        {
            let mut state = self.state.lock().unwrap();
            state.peers.retain(|peer, _| !gone.contains(peer));
            let keys: Vec<(DeviceId, u32)> = state
                .lanes
                .keys()
                .filter(|(peer, _)| gone.contains(peer))
                .copied()
                .collect();
            for key in keys {
                if let Some(lane) = state.lanes.remove(&key) {
                    lane.connection
                        .close(CLOSE_NOT_MEMBER.into(), b"not a member");
                    log::info!(
                        "desk lane down with {} on {}: no longer a member",
                        lane.info.peer.short(),
                        lane.info.interface
                    );
                    events.push(LaneEvent::Down {
                        lane: lane.info,
                        cause: DownCause::Closed,
                    });
                }
            }
        }
        self.emit(events);
    }

    pub(crate) fn shutdown(&self) {
        let mut events = Vec::new();
        {
            let mut state = self.state.lock().unwrap();
            state.closed = true;
            for (_, lane) in state.lanes.drain() {
                lane.connection.close(CLOSE_LANE_DOWN.into(), b"shutdown");
                events.push(LaneEvent::Down {
                    lane: lane.info,
                    cause: DownCause::Closed,
                });
            }
            for (_, endpoint) in state.endpoints.drain() {
                endpoint.endpoint.close(CLOSE_LANE_DOWN.into(), b"shutdown");
            }
        }
        self.emit(events);
        self.wake.notify_one();
    }

    fn emit(&self, events: Vec<LaneEvent>) {
        for event in events {
            let _ = self.events.send(event);
        }
    }

    /// One pass: interfaces, endpoints, offers, dials.
    fn reconcile(&self, node: &Arc<Node>, touched: &HashSet<String>, now: Instant) {
        let me = node.device_id();
        // What needs locks of the node's own: read before this one.
        let (source, wanted, told, lane_peers, read_due) = {
            let state = self.state.lock().unwrap();
            let wanted: Vec<DeviceId> = state.wants.peers.keys().copied().collect();
            // Members this Mac sent an offer to and no longer wants.
            let told: Vec<DeviceId> = state
                .peers
                .iter()
                .filter(|(peer, known)| {
                    !state.wants.peers.contains_key(*peer) && known.sent.is_some()
                })
                .map(|(peer, _)| *peer)
                .collect();
            let lane_peers: HashSet<DeviceId> = state.lanes.keys().map(|(peer, _)| *peer).collect();
            let read_due = !touched.is_empty()
                || state
                    .read_at
                    .is_none_or(|at| now.saturating_duration_since(at) >= POLL);
            (state.source.clone(), wanted, told, lane_peers, read_due)
        };
        let snapshot = match (&source, read_due) {
            (Some(source), true) => Some(source.snapshot()),
            _ => None,
        };
        let general: HashMap<DeviceId, Connection> = wanted
            .iter()
            .chain(&told)
            .filter_map(|peer| node.connection_to(peer).map(|c| (*peer, c)))
            .collect();
        let members: HashSet<DeviceId> = wanted
            .iter()
            .copied()
            .filter(|peer| node.trust().is_member(peer))
            .collect();
        let told: Vec<DeviceId> = told
            .into_iter()
            .filter(|peer| node.trust().is_member(peer))
            .collect();
        // Peers with a lane that left the roster: their lanes close as
        // "not a member", as `retain_members` closes them.
        let outsiders: HashSet<DeviceId> = lane_peers
            .into_iter()
            .filter(|peer| !node.trust().is_member(peer))
            .collect();

        let mut events = Vec::new();
        let mut exchanges = Vec::new();
        let mut attempts = Vec::new();
        let mut accepts = Vec::new();
        {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                return;
            }
            if let Some(snapshot) = snapshot {
                state.apply_interfaces(snapshot, touched, me, now, &mut events);
            }
            // Lanes to peers that are no longer wanted, or no longer members.
            let unwanted: Vec<(DeviceId, u32)> = state
                .lanes
                .keys()
                .filter(|(peer, _)| !members.contains(peer))
                .copied()
                .collect();
            for key in unwanted {
                if let Some(lane) = state.lanes.remove(&key) {
                    if outsiders.contains(&key.0) {
                        lane.connection
                            .close(CLOSE_NOT_MEMBER.into(), b"not a member");
                    } else {
                        lane.connection.close(CLOSE_UNWANTED.into(), b"not wanted");
                    }
                    events.push(LaneEvent::Down {
                        lane: lane.info,
                        cause: DownCause::Closed,
                    });
                }
            }
            // A member that is not wanted keeps its offer (it is answered
            // and kept, so a later want can use it) but no dials.
            state.peers.retain(|peer, known| {
                let wanted = members.contains(peer);
                if !wanted {
                    known.dials.clear();
                }
                wanted || known.offer.is_some()
            });
            // Endpoints.
            let desired = state.desired_endpoints();
            let stale: Vec<u32> = state
                .endpoints
                .keys()
                .copied()
                .filter(|index| !desired.contains(index))
                .collect();
            for index in stale {
                close_interface(&mut state, index, DownCause::Closed, &mut events);
                if let Some(endpoint) = state.endpoints.remove(&index) {
                    endpoint
                        .endpoint
                        .close(CLOSE_UNWANTED.into(), b"not wanted");
                }
            }
            for index in desired {
                if state.endpoints.contains_key(&index) {
                    continue;
                }
                let Some(interface) = state.interface(index).cloned() else {
                    continue;
                };
                if !interface.has_address() {
                    continue;
                }
                match open_endpoint(node, &interface, self.allow_loopback) {
                    Ok(endpoint) => {
                        log::info!(
                            "desk lane endpoint on {} ({}) port {}",
                            interface.name,
                            interface.kind.as_str(),
                            endpoint.port
                        );
                        accepts.push((index, endpoint.endpoint.clone()));
                        state.endpoints.insert(index, endpoint);
                        events.push(LaneEvent::Interfaces);
                    }
                    Err(error) => {
                        log::debug!("desk lane endpoint on {}: {error}", interface.name)
                    }
                }
            }
            // Offers.
            for peer in &wanted {
                if !members.contains(peer) {
                    continue;
                }
                let Some(connection) = general.get(peer) else {
                    continue;
                };
                let current = state.offer_for(peer);
                let has_endpoints = !state.endpoints.is_empty();
                let explicit = state.wants.binding.explicit();
                let learned = state.wants.peers.get(peer).is_some_and(|w| w.learned);
                let owed = state.token_push.contains(peer);
                let known = state.peers.entry(*peer).or_default();
                if known.exchanging
                    || known.retry_at.is_some_and(|at| now < at)
                    || known
                        .unsupported
                        .is_some_and(|(id, until)| id == connection.stable_id() && now < until)
                {
                    continue;
                }
                let sent_here = known
                    .sent
                    .as_ref()
                    .filter(|(id, _)| *id == connection.stable_id())
                    .map(|(_, offer)| offer);
                if sent_here == Some(&current) {
                    continue;
                }
                let qualifies = has_endpoints
                    || explicit
                    || learned
                    || owed
                    || known.offer.is_some()
                    || known.sent.is_some();
                if qualifies {
                    known.exchanging = true;
                    exchanges.push((*peer, connection.clone(), current));
                }
            }
            // A member this Mac no longer wants is told so, once: the offer
            // it gets now says `peerlink` with no endpoints, so it stops
            // dialing this Mac and forgets what it learned with it.
            for peer in &told {
                if state.wants.peers.contains_key(peer) {
                    continue;
                }
                let Some(connection) = general.get(peer) else {
                    continue;
                };
                let current = state.offer_for(peer);
                let Some(known) = state.peers.get_mut(peer) else {
                    continue;
                };
                if known.exchanging
                    || known.retry_at.is_some_and(|at| now < at)
                    || known
                        .unsupported
                        .is_some_and(|(id, until)| id == connection.stable_id() && now < until)
                    || known.sent.as_ref().is_none_or(|(_, sent)| *sent == current)
                {
                    continue;
                }
                known.exchanging = true;
                exchanges.push((*peer, connection.clone(), current));
            }
            // Dials: to a wanted member with an offer, without a lane.
            for peer in &wanted {
                if !members.contains(peer) || state.has_lane(peer) {
                    continue;
                }
                let local_explicit = state.wants.binding.explicit();
                let peer_explicit = state.peer_explicit(peer);
                let Some(offer) = state.peers.get(peer).and_then(|p| p.offer.clone()) else {
                    continue;
                };
                if state
                    .peers
                    .get(peer)
                    .is_some_and(|p| p.unsupported(now) || p.turned_away)
                {
                    continue;
                }
                let remote: Vec<&OfferedEndpoint> = offer
                    .endpoints
                    .iter()
                    .filter(|e| e.up && offer.binding.admits(e.kind, &e.interface, local_explicit))
                    .collect();
                if remote.is_empty() {
                    continue;
                }
                let mut ready: Vec<(u32, quinn::Endpoint, LocalInterface)> = Vec::new();
                for (index, endpoint) in &state.endpoints {
                    let Some(interface) = state.interface(*index) else {
                        continue;
                    };
                    if interface.usable()
                        && state.wants.binding.admits(
                            interface.kind,
                            &interface.name,
                            peer_explicit,
                        )
                    {
                        ready.push((*index, endpoint.endpoint.clone(), interface.clone()));
                    }
                }
                for (index, endpoint, interface) in ready {
                    let targets: Vec<(Duration, SocketAddr)> = remote
                        .iter()
                        .flat_map(|e| schedule::targets(e, index, self.allow_loopback))
                        .collect();
                    if targets.is_empty() {
                        continue;
                    }
                    let due = {
                        let known = state.peers.entry(*peer).or_default();
                        let dial = known.dials.entry(index).or_insert_with(|| Dial {
                            redial: Redial::new(now, me > *peer),
                            in_flight: 0,
                            blocked: false,
                        });
                        dial.redial.due(now) && dial.in_flight < MAX_IN_FLIGHT
                    };
                    if !due {
                        continue;
                    }
                    // Quinn drops its send errors; one probe datagram per
                    // attempt shows a send the system refuses.
                    let first = targets[0].1;
                    let blocked = state
                        .endpoints
                        .get(&index)
                        .and_then(|e| socket::probe(&e.probe, first))
                        .is_some_and(|error| {
                            socket::refused_by_system(&error)
                                && match first {
                                    SocketAddr::V4(_) => !interface.v4.is_empty(),
                                    SocketAddr::V6(_) => !interface.v6_link_local.is_empty(),
                                }
                        });
                    let Some(dial) = state
                        .peers
                        .get_mut(peer)
                        .and_then(|p| p.dials.get_mut(&index))
                    else {
                        continue;
                    };
                    dial.redial.attempted(now);
                    dial.in_flight += 1;
                    dial.blocked = blocked;
                    attempts.push(Attempt {
                        peer: *peer,
                        index,
                        endpoint,
                        targets,
                    });
                }
            }
            for (peer, _, _) in &exchanges {
                state.token_push.remove(peer);
            }
        }
        self.emit(events);
        for (index, endpoint) in accepts {
            tokio::spawn(accept_loop(Arc::downgrade(node), index, endpoint));
        }
        for (peer, connection, offer) in exchanges {
            tokio::spawn(exchange(node.clone(), peer, connection, offer));
        }
        for attempt in attempts {
            match lane_client_config(node.tls_identity(), node.trust().clone(), attempt.peer) {
                Ok(config) => {
                    tokio::spawn(dial(Arc::downgrade(node), attempt, config));
                }
                Err(error) => {
                    log::warn!("desk lane client config: {error}");
                    self.dialed(node, attempt.peer, attempt.index, Err(error));
                }
            }
        }
    }

    /// A peer's offer arrived (as a request or a reply). `me` is this
    /// device, for which end of a kick waits.
    fn received(&self, me: DeviceId, peer: DeviceId, offer: LaneOffer) {
        let now = Instant::now();
        let mut events = Vec::new();
        {
            let mut state = self.state.lock().unwrap();
            let known = state.peers.entry(peer).or_default();
            // The peer said what it wants now: dials follow its offer again.
            known.turned_away = false;
            if known.offer.as_ref() != Some(&offer) {
                let moved = known
                    .offer
                    .as_ref()
                    .is_none_or(|o| o.endpoints != offer.endpoints || o.binding != offer.binding);
                known.offer = Some(offer);
                known.unsupported = None;
                if moved {
                    for dial in known.dials.values_mut() {
                        dial.redial.kick(now, me > peer);
                        dial.blocked = false;
                    }
                }
                events.push(LaneEvent::Offer(peer));
            }
        }
        self.emit(events);
        self.wake.notify_one();
    }

    fn offer_reply(&self, peer: &DeviceId) -> LaneOffer {
        self.state.lock().unwrap().offer_for(peer)
    }

    /// Records the reply sent to `peer`: for a wanted peer, and for a known
    /// one that is not wanted, so it is told again only when that changes.
    fn replied(&self, peer: DeviceId, connection: usize, offer: LaneOffer) {
        let mut state = self.state.lock().unwrap();
        if state.wants.peers.contains_key(&peer) || state.peers.contains_key(&peer) {
            state.peers.entry(peer).or_default().sent = Some((connection, offer));
        }
    }

    fn exchanged(&self, peer: DeviceId, connection: usize, offer: LaneOffer, outcome: &Outcome) {
        let now = Instant::now();
        let mut events = Vec::new();
        {
            let mut state = self.state.lock().unwrap();
            let Some(known) = state.peers.get_mut(&peer) else {
                return;
            };
            known.exchanging = false;
            match outcome {
                Outcome::Answered => {
                    known.sent = Some((connection, offer));
                    known.retry_at = None;
                    if known.unsupported.take().is_some() {
                        events.push(LaneEvent::Offer(peer));
                    }
                }
                Outcome::Unsupported(span) => {
                    let was = known.unsupported(now);
                    known.unsupported = Some((connection, now + *span));
                    if !was {
                        events.push(LaneEvent::Offer(peer));
                    }
                }
                Outcome::Failed => known.retry_at = Some(now + OFFER_RETRY),
            }
        }
        self.emit(events);
    }

    /// A dial attempt ended.
    fn dialed(
        &self,
        node: &Arc<Node>,
        peer: DeviceId,
        index: u32,
        result: Result<Connection, Error>,
    ) {
        {
            let mut state = self.state.lock().unwrap();
            if let Some(dial) = state
                .peers
                .get_mut(&peer)
                .and_then(|p| p.dials.get_mut(&index))
            {
                dial.in_flight = dial.in_flight.saturating_sub(1);
            }
        }
        match result {
            Ok(connection) => match peer_device_id(&connection) {
                Ok(id) if id == peer => self.adopt(node, peer, index, connection),
                _ => connection.close(CLOSE_NOT_MEMBER.into(), b"wrong peer"),
            },
            Err(error) => log::debug!("desk lane to {} on {index}: {error}", peer.short()),
        }
    }

    /// An incoming lane completed its handshake.
    fn accepted(&self, node: &Arc<Node>, peer: DeviceId, index: u32, connection: Connection) {
        let admitted = {
            let state = self.state.lock().unwrap();
            let peer_explicit = state.peer_explicit(&peer);
            state.wants.peers.contains_key(&peer)
                && state
                    .interface(index)
                    .is_some_and(|i| state.wants.binding.admits(i.kind, &i.name, peer_explicit))
        };
        if !admitted || !node.trust().is_member(&peer) {
            log::info!(
                "refused a desk lane from {} on interface {index}",
                peer.short()
            );
            connection.close(CLOSE_UNWANTED.into(), b"not wanted");
            return;
        }
        // The peer dialed: it wants a lane with this Mac again.
        if let Some(known) = self.state.lock().unwrap().peers.get_mut(&peer) {
            known.turned_away = false;
        }
        self.adopt(node, peer, index, connection);
    }

    /// Registers a lane, settling a second connection for it by [`settle`]:
    /// in a simultaneous dial the connection the lower device id initiated
    /// survives, as on PeerLink; of two one end dialed, that end's choice.
    fn adopt(&self, node: &Arc<Node>, peer: DeviceId, index: u32, connection: Connection) {
        let mut events = Vec::new();
        let info = {
            let mut state = self.state.lock().unwrap();
            let usable = state.interface(index).is_some_and(LocalInterface::usable);
            let endpoint = state
                .endpoints
                .get(&index)
                .map(|endpoint| (endpoint.name.clone(), endpoint.kind));
            let Some((interface, kind)) = endpoint else {
                drop(state);
                connection.close(CLOSE_UNWANTED.into(), b"no endpoint");
                return;
            };
            if state.closed || !state.wants.peers.contains_key(&peer) || !usable {
                drop(state);
                connection.close(CLOSE_LANE_DOWN.into(), b"lane down");
                return;
            }
            let existing = state
                .lanes
                .get(&(peer, index))
                .filter(|l| l.connection.close_reason().is_none())
                .map(|l| (l.connection.clone(), l.adopted.elapsed() >= SETTLE));
            if let Some((registered, settled)) = existing {
                if registered.stable_id() == connection.stable_id() {
                    return;
                }
                let side = (registered.side(), connection.side());
                match settle(node.device_id(), peer, side, settled) {
                    Duplicate::Replace => {}
                    Duplicate::CloseNew => {
                        drop(state);
                        connection.close(CLOSE_REPLACED.into(), b"duplicate");
                        return;
                    }
                    Duplicate::AwaitPeer => {
                        drop(state);
                        tokio::spawn(await_peer_choice(
                            Arc::downgrade(node),
                            peer,
                            index,
                            registered,
                            connection,
                        ));
                        return;
                    }
                }
            }
            if let Some(previous) = state.lanes.remove(&(peer, index)) {
                previous
                    .connection
                    .close(CLOSE_REPLACED.into(), b"replaced");
                events.push(LaneEvent::Down {
                    lane: previous.info,
                    cause: DownCause::Replaced,
                });
            }
            let info = LaneInfo {
                peer,
                index,
                interface,
                kind,
                remote: plain(connection.remote_address()),
                stable_id: connection.stable_id(),
            };
            state.lanes.insert(
                (peer, index),
                Lane {
                    connection: connection.clone(),
                    info: info.clone(),
                    adopted: Instant::now(),
                },
            );
            if let Some(dial) = state
                .peers
                .get_mut(&peer)
                .and_then(|p| p.dials.get_mut(&index))
            {
                dial.blocked = false;
            }
            info
        };
        log::info!(
            "desk lane up with {} on {} ({}) to {}",
            peer.short(),
            info.interface,
            info.kind.as_str(),
            info.remote
        );
        events.push(LaneEvent::Up(info.clone()));
        self.emit(events);
        tokio::spawn(serve_lane(Arc::downgrade(node), info, connection));
    }

    /// A registered lane's connection ended.
    fn lost(&self, node: &Arc<Node>, lane: &LaneInfo, cause: DownCause) {
        let now = Instant::now();
        {
            let mut state = self.state.lock().unwrap();
            let key = (lane.peer, lane.index);
            if !state
                .lanes
                .get(&key)
                .is_some_and(|l| l.info.stable_id == lane.stable_id)
            {
                return;
            }
            state.lanes.remove(&key);
            if let Some(known) = state.peers.get_mut(&lane.peer) {
                if cause == DownCause::Unwanted {
                    // No burst against a peer that does not want the lane:
                    // it would take each handshake and close it again.
                    known.turned_away = true;
                } else if let Some(dial) = known.dials.get_mut(&lane.index) {
                    dial.redial.kick(now, node.device_id() > lane.peer);
                }
            }
        }
        log::info!(
            "desk lane down with {} on {}: {cause:?}",
            lane.peer.short(),
            lane.interface
        );
        self.emit(vec![LaneEvent::Down {
            lane: lane.clone(),
            cause,
        }]);
        self.wake.notify_one();
    }
}

/// What `adopt` does with a second live connection for one lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Duplicate {
    /// Keep the registered connection and close the newcomer.
    CloseNew,
    /// The newcomer replaces the registered connection.
    Replace,
    /// The peer dialed both: keep the registered one until the peer closes
    /// one of them, then use the other.
    AwaitPeer,
}

/// Settles a second connection for one lane. `sides` are this end's sides
/// of the registered connection and of the newcomer; `settled`: the
/// registered one is older than [`SETTLE`].
///
/// - Past the settle window the newcomer replaces it: a peer dials only a
///   member it has no lane to, so it lost the old one.
/// - Both ends dialed (the sides differ): the connection the lower device
///   id initiated survives, as on PeerLink, whichever end sees which first.
/// - This end dialed both (two targets of one attempt, or two attempts in
///   flight): it keeps the first. The peer cannot tell which one this end
///   kept from the order its handshakes finished in, so it does not guess:
///   it follows the close of the other ([`Duplicate::AwaitPeer`]).
fn settle(
    me: DeviceId,
    peer: DeviceId,
    sides: (quinn::Side, quinn::Side),
    settled: bool,
) -> Duplicate {
    let (registered, newcomer) = sides;
    if settled {
        return Duplicate::Replace;
    }
    if registered == newcomer {
        return match registered {
            quinn::Side::Client => Duplicate::CloseNew,
            quinn::Side::Server => Duplicate::AwaitPeer,
        };
    }
    let preferred = if me < peer {
        quinn::Side::Client
    } else {
        quinn::Side::Server
    };
    if registered == preferred {
        Duplicate::CloseNew
    } else {
        Duplicate::Replace
    }
}

/// A second connection the peer dialed while its first one is registered
/// here. The peer keeps one and closes the other (a dial drops the targets
/// that lost its race; `adopt` closes a later attempt's duplicate), so the
/// newcomer is adopted once the registered one ends, and dropped if it ends
/// first. Should the peer keep both past [`PEER_CHOICE`], the newcomer is
/// closed.
async fn await_peer_choice(
    node: Weak<Node>,
    peer: DeviceId,
    index: u32,
    registered: Connection,
    newcomer: Connection,
) {
    tokio::select! {
        _ = registered.closed() => {}
        _ = newcomer.closed() => return,
        () = tokio::time::sleep(PEER_CHOICE) => {
            newcomer.close(CLOSE_REPLACED.into(), b"duplicate");
            return;
        }
    }
    if newcomer.close_reason().is_none()
        && let Some(node) = node.upgrade()
    {
        node.lanes().adopt(&node, peer, index, newcomer);
    }
}

/// Closes every lane on one of this Mac's interfaces.
fn close_interface(state: &mut State, index: u32, cause: DownCause, events: &mut Vec<LaneEvent>) {
    let keys: Vec<(DeviceId, u32)> = state
        .lanes
        .keys()
        .filter(|(_, i)| *i == index)
        .copied()
        .collect();
    for key in keys {
        if let Some(lane) = state.lanes.remove(&key) {
            let code = if cause == DownCause::Interface {
                CLOSE_LANE_DOWN
            } else {
                CLOSE_UNWANTED
            };
            lane.connection.close(code.into(), b"lane down");
            log::info!(
                "desk lane down with {} on {}: {cause:?}",
                lane.info.peer.short(),
                lane.info.interface
            );
            events.push(LaneEvent::Down {
                lane: lane.info,
                cause,
            });
        }
    }
}

fn open_endpoint(
    node: &Arc<Node>,
    interface: &LocalInterface,
    allow_loopback: bool,
) -> Result<Endpoint, Error> {
    let (socket, probe) =
        socket::bind(interface, allow_loopback).map_err(|e| Error::Io(e.to_string()))?;
    let port = socket
        .local_addr()
        .map_err(|e| Error::Io(e.to_string()))?
        .port();
    let server = lane_server_config(node.tls_identity(), node.trust().clone())?;
    let endpoint = quinn::Endpoint::new(
        quinn::EndpointConfig::default(),
        interface.usable().then(|| server.clone()),
        socket,
        Arc::new(quinn::TokioRuntime),
    )
    .map_err(|e| Error::Io(format!("lane endpoint: {e}")))?;
    Ok(Endpoint {
        name: interface.name.clone(),
        kind: interface.kind,
        port,
        endpoint,
        server,
        probe,
    })
}

/// Drives the lanes of one node: started by the first `set_lane_wants`,
/// idle (no tick, no interface read) while no lane is wanted or up.
async fn run(node: Weak<Node>) {
    let mut changes: Option<mpsc::UnboundedReceiver<InterfaceChange>> = None;
    let mut watching = 0;
    let mut touched: HashSet<String> = HashSet::new();
    loop {
        let Some(strong) = node.upgrade() else { return };
        let lanes = strong.lanes();
        if lanes.closed() {
            return;
        }
        let active = lanes.active();
        if active {
            let (generation, source) = {
                let state = lanes.state.lock().unwrap();
                (state.source_generation, state.source.clone())
            };
            if generation != watching {
                changes = source.and_then(|s| s.watch());
                watching = generation;
            }
        } else if changes.is_some() {
            // Dropping the receiver stops the source's watcher.
            changes = None;
            watching = 0;
        }
        // A notify while this pass runs leaves a permit: never lost.
        let notify = lanes.wake.clone();
        let wake = notify.notified();
        tokio::pin!(wake);
        if let Some(receiver) = changes.as_mut() {
            while let Ok(change) = receiver.try_recv() {
                touched.extend(change.touched);
            }
        }
        if active {
            lanes.reconcile(&strong, &touched, Instant::now());
            touched.clear();
        }
        drop(strong);
        if !active {
            wake.await;
            continue;
        }
        let mut ended = false;
        let next = async {
            match changes.as_mut() {
                Some(receiver) => receiver.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = &mut wake => {}
            () = tokio::time::sleep(TICK) => {}
            change = next => match change {
                Some(change) => touched.extend(change.touched),
                None => ended = true,
            },
        }
        if ended {
            log::info!("desk lanes: interface events ended; polling once a second");
            changes = None;
        }
    }
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Answered,
    Unsupported(Duration),
    Failed,
}

/// What a reply, or its absence, says about the peer. A stream that ends
/// or is reset without a reply while the link is alive is an older Muster:
/// it took the service it did not know and dropped the stream.
fn judge(reply: Result<Option<Vec<u8>>, Error>, alive: bool) -> (Outcome, Option<LaneOffer>) {
    match reply {
        Ok(Some(bytes)) => match LaneOffer::decode(&bytes) {
            Ok(theirs) => (Outcome::Answered, theirs),
            Err(error) => {
                log::info!("desk lane offer reply: {error}");
                (Outcome::Unsupported(UNSUPPORTED_FOR), None)
            }
        },
        Ok(None) | Err(_) if alive => (Outcome::Unsupported(UNSUPPORTED_FOR), None),
        _ => (Outcome::Failed, None),
    }
}

/// Sends `offer` on the PeerLink connection and reads the peer's reply.
/// A peer that refuses the service, or takes it and ends the stream
/// without a reply, does not support lanes.
async fn exchange(node: Arc<Node>, peer: DeviceId, connection: Connection, offer: LaneOffer) {
    let alive = |connection: &Connection| connection.close_reason().is_none();
    let attempt = async {
        let (mut send, mut recv) = match node.open_on(&connection, SERVICE, VERSION).await {
            Ok(streams) => streams,
            Err(Error::Unauthorized(_)) => return (Outcome::Unsupported(REFUSED_FOR), None),
            Err(error) => {
                log::debug!("desk lane offer to {}: {error}", peer.short());
                return (Outcome::Failed, None);
            }
        };
        if write_message(&mut send, &offer.encode()).await.is_err() {
            let outcome = if alive(&connection) {
                Outcome::Unsupported(UNSUPPORTED_FOR)
            } else {
                Outcome::Failed
            };
            return (outcome, None);
        }
        let _ = send.finish();
        let reply = read_message(&mut recv, MAX_OFFER).await;
        judge(reply, alive(&connection))
    };
    let (outcome, theirs) = tokio::time::timeout(OFFER_TIMEOUT, attempt)
        .await
        .unwrap_or((Outcome::Failed, None));
    if let Outcome::Unsupported(_) = outcome {
        log::info!("{} has no desk lanes (an older Muster)", peer.short());
    }
    let lanes = node.lanes();
    lanes.exchanged(peer, connection.stable_id(), offer, &outcome);
    if let Some(theirs) = theirs {
        lanes.received(node.device_id(), peer, theirs);
    }
}

/// The `lane` service on PeerLink: one offer in, this Mac's offer for the
/// peer back.
pub(crate) async fn serve(
    node: &Arc<Node>,
    peer: DeviceId,
    connection: usize,
    mut send: SendStream,
    mut recv: RecvStream,
) {
    let theirs = match read_message(&mut recv, MAX_OFFER).await {
        Ok(Some(bytes)) => LaneOffer::decode(&bytes),
        Ok(None) => return,
        Err(error) => {
            log::debug!("desk lane offer from {}: {error}", peer.short());
            return;
        }
    };
    match theirs {
        Ok(Some(theirs)) => node.lanes().received(node.device_id(), peer, theirs),
        // A newer peer's offer: answered, not read.
        Ok(None) => {}
        // Answered all the same: no reply would read as an older Muster.
        Err(error) => log::info!("desk lane offer from {}: {error}", peer.short()),
    }
    let ours = node.lanes().offer_reply(&peer);
    if write_message(&mut send, &ours.encode()).await.is_ok() {
        node.lanes().replied(peer, connection, ours);
    }
    let _ = send.finish();
}

/// One attempt: the targets race, staggered; the first handshake wins and
/// the others are abandoned. Dropping them closes any that completed (code
/// 0 `replaced`), which is how the peer learns which one this end kept.
async fn dial(node: Weak<Node>, attempt: Attempt, config: quinn::ClientConfig) {
    let mut racing = FuturesUnordered::new();
    for (delay, target) in attempt.targets {
        let endpoint = attempt.endpoint.clone();
        let config = config.clone();
        racing.push(async move {
            tokio::time::sleep(delay).await;
            let connecting = endpoint.connect_with(config, target, SERVER_NAME)?;
            let connection = tokio::time::timeout(HANDSHAKE, connecting)
                .await
                .map_err(|_| Error::Timeout("lane handshake (1 second)"))??;
            Ok::<Connection, Error>(connection)
        });
    }
    let mut result = Err(Error::Io("no lane address".into()));
    while let Some(next) = racing.next().await {
        match next {
            Ok(connection) => {
                result = Ok(connection);
                break;
            }
            Err(error) => result = Err(error),
        }
    }
    drop(racing);
    if let Some(node) = node.upgrade() {
        node.lanes()
            .dialed(&node, attempt.peer, attempt.index, result);
    }
}

async fn accept_loop(node: Weak<Node>, index: u32, endpoint: quinn::Endpoint) {
    while let Some(incoming) = endpoint.accept().await {
        let node = node.clone();
        tokio::spawn(async move {
            let connection =
                match tokio::time::timeout(HANDSHAKE * 2, async move { incoming.await }).await {
                    Ok(Ok(connection)) => connection,
                    Ok(Err(error)) => {
                        log::debug!("desk lane handshake failed: {error}");
                        return;
                    }
                    Err(_) => return,
                };
            let peer = match peer_device_id(&connection) {
                Ok(peer) => peer,
                Err(_) => {
                    connection.close(CLOSE_NOT_MEMBER.into(), b"no identity");
                    return;
                }
            };
            let Some(node) = node.upgrade() else { return };
            node.lanes().accepted(&node, peer, index, connection);
        });
    }
}

fn cause_of(error: &quinn::ConnectionError) -> DownCause {
    match error {
        quinn::ConnectionError::ApplicationClosed(close)
            if close.error_code.into_inner() == u64::from(CLOSE_REPLACED) =>
        {
            DownCause::Replaced
        }
        quinn::ConnectionError::ApplicationClosed(close)
            if close.error_code.into_inner() == u64::from(CLOSE_UNWANTED) =>
        {
            DownCause::Unwanted
        }
        quinn::ConnectionError::ApplicationClosed(_)
        | quinn::ConnectionError::ConnectionClosed(_) => DownCause::Peer,
        quinn::ConnectionError::LocallyClosed => DownCause::Closed,
        _ => DownCause::Lost,
    }
}

/// Serves a lane's streams until it ends: each opens with the usual hello
/// and gets the usual one-byte answer. Only what the application accepts on
/// a lane is taken; PeerLink's own services never are.
async fn serve_lane(node: Weak<Node>, info: LaneInfo, connection: Connection) {
    let cause = loop {
        match connection.accept_bi().await {
            Ok((send, recv)) => {
                tokio::spawn(lane_stream(node.clone(), info.clone(), send, recv));
            }
            Err(error) => break cause_of(&error),
        }
    };
    if let Some(node) = node.upgrade() {
        node.lanes().lost(&node, &info, cause);
    }
}

async fn lane_stream(node: Weak<Node>, info: LaneInfo, mut send: SendStream, mut recv: RecvStream) {
    let hello = match read_hello(&mut recv).await {
        Ok(hello) => hello,
        Err(error) => {
            log::debug!(
                "lane stream from {} without hello: {error}",
                info.peer.short()
            );
            return;
        }
    };
    let Some(node) = node.upgrade() else { return };
    let handler = node.service_handler();
    let allowed = node.lanes().current(&info)
        && node.trust().is_member(&info.peer)
        && !PEERLINK_ONLY.contains(&hello.service.as_str())
        && handler
            .as_ref()
            .is_some_and(|h| h.accepts_lane(info.peer, &hello));
    if !allowed {
        log::info!(
            "refused {} on the desk lane from {}",
            hello.service,
            info.peer.short()
        );
        let _ = send.write_all(&[ACK_REFUSED]).await;
        let _ = send.finish();
        return;
    }
    if send.write_all(&[ACK_OK]).await.is_err() {
        return;
    }
    if let Some(handler) = handler {
        handler.handle_lane(node, info, hello, send, recv).await;
    }
}

/// The error a lane open met, for callers that tell "no lane" apart.
pub fn no_lane(peer: &DeviceId) -> Error {
    Error::Offline(format!("no desk lane to {}", peer.short()))
}

/// A v4-mapped address as the IPv4 address it is.
fn plain(address: SocketAddr) -> SocketAddr {
    match address {
        SocketAddr::V6(v6) => match v6.ip().to_ipv4_mapped() {
            Some(v4) => SocketAddr::from((v4, v6.port())),
            None => address,
        },
        v4 => v4,
    }
}

#[cfg(test)]
mod tests;
