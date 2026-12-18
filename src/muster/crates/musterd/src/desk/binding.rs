//! Which carrier the desk uses with each Mac (archived ADR 0452 §5): PeerLink as
//! before, or a desk lane bound to one interface.
//!
//! Pure: the engine gives it this Mac's binding (`DeskPolicy.interface`),
//! the peer's lane status as muster-net reports it (its offer and the lane
//! now) and the marks this Mac learned, and acts on the answer.
//!
//! - `peerlink` on this Mac: PeerLink, never strict.
//! - An explicit binding on this Mac (`thunderbolt`, `wifi`, `ethernet`, a
//!   BSD name): a lane only, from the first moment.
//! - `auto` on this Mac follows the peer's offer first: its `peerlink` is
//!   PeerLink, its explicit binding a lane only (choices are per end, and
//!   the peer refuses PeerLink anyway). Against an older Muster, PeerLink.
//!   Otherwise a pair that learned Thunderbolt needs its lane; one that has
//!   not prefers a Thunderbolt lane while one is up and moves onto it when
//!   its links are not in use; without one it stays on PeerLink.
//!
//! A pair learns Thunderbolt when a desk control link completes its `Hello`
//! over a Thunderbolt lane while this Mac is `auto` ([`learns`]). Marks
//! live in memory only ([`Marks`]): an `--interface` write on either Mac,
//! or a restart of musterd on either Mac, forgets them.

use std::collections::HashMap;

use muster_core::DeviceId;
use muster_net::lane::{LaneBinding, LaneInfo, LaneKind, LaneState, LaneStatus};

/// The carrier one desk link or stream runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Carrier {
    PeerLink,
    Lane(LaneInfo),
}

impl Carrier {
    pub(crate) fn via(&self) -> Via {
        match self {
            Carrier::PeerLink => Via::PeerLink,
            Carrier::Lane(lane) => Via::Lane(lane.stable_id),
        }
    }

    pub(crate) fn on_lane(&self) -> bool {
        matches!(self, Carrier::Lane(_))
    }

    /// `DeskLinkDiagnostics.carrier`: "peerlink", or the lane's interface.
    pub(crate) fn name(&self) -> String {
        match self {
            Carrier::PeerLink => "peerlink".into(),
            Carrier::Lane(lane) => lane.interface.clone(),
        }
    }
}

/// Which connection a stream must open on: PeerLink, or the lane with
/// this `stable_id`. A link's input and clip streams use its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Via {
    PeerLink,
    Lane(usize),
}

/// What a pair's desk links need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Need {
    /// PeerLink, exactly as before archived ADR 0452.
    PeerLink,
    /// Not learned, and a Thunderbolt lane is up: links move onto it when
    /// they are not in use, and a link over PeerLink is still taken.
    Prefer,
    /// A lane only: without one the peer is unavailable with
    /// `INTERFACE_DOWN`, and nothing moves to another path.
    Lane,
}

impl Need {
    /// Whether a new link is dialed over the lane.
    pub(crate) fn wants_lane(self) -> bool {
        self != Need::PeerLink
    }
}

/// What this Mac's links to the peer need, from this Mac's `binding`, the
/// peer's lane `status` and whether this Mac `learned` it.
pub(crate) fn need(binding: &LaneBinding, status: &LaneStatus, learned: bool) -> Need {
    match binding {
        LaneBinding::PeerLink => return Need::PeerLink,
        binding if binding.explicit() => return Need::Lane,
        _ => {}
    }
    match &status.peer_binding {
        Some(LaneBinding::PeerLink) => return Need::PeerLink,
        Some(peer) if peer.explicit() => return Need::Lane,
        _ => {}
    }
    if status.state == LaneState::Unsupported {
        return Need::PeerLink;
    }
    if learned {
        return Need::Lane;
    }
    if status
        .lane
        .as_ref()
        .is_some_and(|lane| lane.kind == LaneKind::Thunderbolt)
    {
        Need::Prefer
    } else {
        Need::PeerLink
    }
}

/// Whether a desk control link whose `Hello` completed over `lane` teaches
/// this Mac the pair's Thunderbolt binding: only under `auto`, and only
/// over a Thunderbolt lane. A bare lane handshake never does.
pub(crate) fn learns(binding: &LaneBinding, lane: &LaneInfo) -> bool {
    *binding == LaneBinding::Auto && lane.kind == LaneKind::Thunderbolt
}

/// Whether the pair's desk runs only over a lane, as status shows it
/// (`DeskLane.required`): an explicit binding at either end, or a learned
/// mark. It is the pair's, not only what this Mac's links need: a
/// `peerlink` Mac whose peer is explicit forms no desk link at all, since
/// the peer refuses PeerLink and this Mac opens no lane.
pub(crate) fn required(need: Need, status: &LaneStatus) -> bool {
    need == Need::Lane
        || status
            .peer_binding
            .as_ref()
            .is_some_and(LaneBinding::explicit)
}

/// The lane state status shows for the pair: a pair that requires a lane
/// its two bindings cannot form reads unreachable, with both bindings
/// shown, never "not used" (there is no mismatch state).
pub(crate) fn shown(required: bool, state: LaneState) -> LaneState {
    match state {
        LaneState::NotUsed if required => LaneState::Unreachable,
        state => state,
    }
}

/// The learned Thunderbolt marks of this run of musterd, by peer, with the
/// peer's run token as its offer said when this Mac learned it (`None`
/// until an offer is seen).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Marks {
    learned: HashMap<DeviceId, Option<u64>>,
}

impl Marks {
    pub(crate) fn learned(&self, peer: &DeviceId) -> bool {
        self.learned.contains_key(peer)
    }

    pub(crate) fn peers(&self) -> impl Iterator<Item = &DeviceId> {
        self.learned.keys()
    }

    /// Learns `peer`, whose offer carries `token`. Whether it is new.
    pub(crate) fn learn(&mut self, peer: DeviceId, token: Option<u64>) -> bool {
        match self.learned.get_mut(&peer) {
            Some(kept) => {
                if kept.is_none() {
                    *kept = token;
                }
                false
            }
            None => {
                self.learned.insert(peer, token);
                true
            }
        }
    }

    /// The peer's offer now: `learned` as it says and its run `token`. The
    /// mark is dropped when the offer says the peer holds none under a token
    /// other than the one recorded: the peer restarted, or its owner wrote
    /// `--interface`. The same token without a mark is a peer that has not
    /// learned yet. Whether the mark was dropped.
    pub(crate) fn offer(&mut self, peer: &DeviceId, learned: bool, token: Option<u64>) -> bool {
        let (Some(kept), Some(token)) = (self.learned.get_mut(peer), token) else {
            return false;
        };
        match *kept {
            None => {
                *kept = Some(token);
                false
            }
            Some(recorded) if recorded == token => false,
            Some(_) if learned => {
                // It forgot and learned again before this Mac heard of it.
                *kept = Some(token);
                false
            }
            Some(_) => {
                self.learned.remove(peer);
                true
            }
        }
    }

    /// Forgets `peer`'s mark: it uses no lane with this Mac any more (its
    /// offer says `peerlink`). Whether there was one.
    pub(crate) fn forget(&mut self, peer: &DeviceId) -> bool {
        self.learned.remove(peer).is_some()
    }

    /// Forgets every mark: this Mac's owner wrote `--interface`.
    pub(crate) fn forget_all(&mut self) -> bool {
        let had = !self.learned.is_empty();
        self.learned.clear();
        had
    }

    /// Keeps the marks of the peers `keep` says.
    pub(crate) fn retain(&mut self, keep: impl Fn(&DeviceId) -> bool) -> bool {
        let before = self.learned.len();
        self.learned.retain(|peer, _| keep(peer));
        self.learned.len() != before
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr};

    use super::*;

    const MAC_B: DeviceId = DeviceId([2; 32]);
    const MAC_C: DeviceId = DeviceId([3; 32]);

    fn lane(kind: LaneKind) -> LaneInfo {
        LaneInfo {
            peer: MAC_B,
            index: 7,
            interface: "bridge0".into(),
            kind,
            remote: SocketAddr::from((Ipv4Addr::new(169, 254, 1, 2), 4000)),
            stable_id: 11,
        }
    }

    fn status(state: LaneState, peer: Option<LaneBinding>, up: Option<LaneKind>) -> LaneStatus {
        LaneStatus {
            state: if up.is_some() { LaneState::Up } else { state },
            lane: up.map(lane),
            rtt: None,
            interface: None,
            kind: None,
            peer_binding: peer,
            peer_interface: None,
            peer_learned: false,
            peer_run_token: None,
        }
    }

    const AUTO: LaneBinding = LaneBinding::Auto;
    const TB: LaneKind = LaneKind::Thunderbolt;

    /// archived ADR 0452 §5, the binding table.
    #[test]
    fn need_follows_both_bindings() {
        let wifi = LaneBinding::Kind(LaneKind::Wifi);
        let bridge = LaneBinding::Interface("bridge0".into());
        let none = status(LaneState::NotUsed, None, None);
        let down = status(LaneState::Down, Some(AUTO), None);
        let up = status(LaneState::Up, Some(AUTO), Some(TB));

        // `peerlink` here: PeerLink whatever else holds.
        for (status, learned) in [(&none, false), (&up, true)] {
            assert_eq!(
                need(&LaneBinding::PeerLink, status, learned),
                Need::PeerLink
            );
        }
        // An explicit binding here: a lane only, from the first moment,
        // even against `peerlink` or an older Muster there.
        for binding in [&wifi, &bridge] {
            for status in [
                &none,
                &down,
                &status(LaneState::NotUsed, Some(LaneBinding::PeerLink), None),
                &status(LaneState::Unsupported, None, None),
            ] {
                assert_eq!(need(binding, status, false), Need::Lane, "{binding}");
            }
        }
        // `auto` here follows an explicit binding there, and `peerlink`
        // there.
        assert_eq!(
            need(
                &AUTO,
                &status(LaneState::Down, Some(wifi.clone()), None),
                false
            ),
            Need::Lane
        );
        assert_eq!(
            need(
                &AUTO,
                &status(LaneState::NotUsed, Some(LaneBinding::PeerLink), None),
                true
            ),
            Need::PeerLink
        );
        // Against an older Muster, `auto` stays on PeerLink.
        assert_eq!(
            need(&AUTO, &status(LaneState::Unsupported, None, None), false),
            Need::PeerLink
        );
        // A pair without Thunderbolt: PeerLink as today.
        assert_eq!(need(&AUTO, &none, false), Need::PeerLink);
        assert_eq!(need(&AUTO, &down, false), Need::PeerLink);
        // A Thunderbolt lane up and not learned: preferred, not strict.
        assert_eq!(need(&AUTO, &up, false), Need::Prefer);
        // A lane of another kind is not Thunderbolt's.
        let other = status(LaneState::Up, Some(AUTO), Some(LaneKind::Ethernet));
        assert_eq!(need(&AUTO, &other, false), Need::PeerLink);
        // Learned: strict, with the lane up or down.
        assert_eq!(need(&AUTO, &up, true), Need::Lane);
        assert_eq!(need(&AUTO, &down, true), Need::Lane);
        assert!(Need::Prefer.wants_lane() && Need::Lane.wants_lane());
        assert!(!Need::PeerLink.wants_lane());
    }

    #[test]
    fn learns_only_auto_over_thunderbolt() {
        assert!(learns(&AUTO, &lane(TB)));
        assert!(!learns(&AUTO, &lane(LaneKind::Wifi)));
        assert!(!learns(&LaneBinding::Kind(TB), &lane(TB)));
        assert!(!learns(&LaneBinding::PeerLink, &lane(TB)));
    }

    #[test]
    fn strict_pair_without_a_lane_reads_unreachable() {
        assert_eq!(shown(true, LaneState::NotUsed), LaneState::Unreachable);
        assert_eq!(shown(true, LaneState::Down), LaneState::Down);
        assert_eq!(shown(false, LaneState::NotUsed), LaneState::NotUsed);
    }

    /// `DeskLane.required` is the pair's: an explicit binding at either
    /// end or a learned mark, also on a `peerlink` Mac whose peer is
    /// explicit, whose own links need only PeerLink.
    #[test]
    fn required_is_the_pairs() {
        let wifi = LaneBinding::Kind(LaneKind::Wifi);
        let explicit_peer = status(LaneState::NotUsed, Some(wifi.clone()), None);
        let need_here = need(&LaneBinding::PeerLink, &explicit_peer, false);
        assert_eq!(need_here, Need::PeerLink);
        assert!(required(need_here, &explicit_peer));
        assert_eq!(
            shown(required(need_here, &explicit_peer), LaneState::NotUsed),
            LaneState::Unreachable
        );
        assert!(required(
            need(&wifi, &status(LaneState::Down, Some(AUTO), None), false),
            &status(LaneState::Down, Some(AUTO), None)
        ));
        let up = status(LaneState::Up, Some(AUTO), Some(TB));
        assert!(required(need(&AUTO, &up, true), &up));
        assert!(!required(need(&AUTO, &up, false), &up));
        let peerlink = status(LaneState::NotUsed, Some(LaneBinding::PeerLink), None);
        assert!(!required(need(&AUTO, &peerlink, false), &peerlink));
        assert!(!required(
            need(&AUTO, &status(LaneState::NotUsed, None, None), false),
            &status(LaneState::NotUsed, None, None)
        ));
    }

    #[test]
    fn a_peer_that_says_peerlink_is_forgotten() {
        let mut marks = Marks::default();
        marks.learn(MAC_B, Some(1));
        assert!(marks.forget(&MAC_B));
        assert!(!marks.forget(&MAC_B));
        assert!(!marks.learned(&MAC_B));
    }

    /// archived ADR 0452 §5: marks are forgotten when the peer's offer says it holds
    /// none under another run token; never on its own token.
    #[test]
    fn marks_follow_the_peers_run_token() {
        let mut marks = Marks::default();
        assert!(marks.learn(MAC_B, Some(5)));
        assert!(!marks.learn(MAC_B, Some(5)));
        assert!(marks.learned(&MAC_B) && !marks.learned(&MAC_C));
        // The peer has not learned yet: the same token keeps the mark.
        assert!(!marks.offer(&MAC_B, false, Some(5)));
        // It learned too.
        assert!(!marks.offer(&MAC_B, true, Some(5)));
        // No offer known: nothing to judge.
        assert!(!marks.offer(&MAC_B, false, None));
        // It restarted, or its owner wrote `--interface`.
        assert!(marks.offer(&MAC_B, false, Some(6)));
        assert!(!marks.learned(&MAC_B));
        // A mark learned before any offer adopts the first token seen.
        assert!(marks.learn(MAC_C, None));
        assert!(!marks.offer(&MAC_C, false, Some(9)));
        assert!(marks.learned(&MAC_C));
        assert!(marks.offer(&MAC_C, false, Some(10)));
        // A peer that forgot and learned again before this Mac heard keeps
        // the mark under its new token.
        assert!(marks.learn(MAC_B, Some(1)));
        assert!(!marks.offer(&MAC_B, true, Some(2)));
        assert!(marks.offer(&MAC_B, false, Some(3)));
        // An offer for a peer without a mark changes nothing.
        assert!(!marks.offer(&MAC_C, false, Some(4)));
    }

    #[test]
    fn marks_forget() {
        let mut marks = Marks::default();
        marks.learn(MAC_B, Some(1));
        marks.learn(MAC_C, Some(2));
        assert!(marks.retain(|peer| *peer == MAC_B));
        assert!(!marks.retain(|peer| *peer == MAC_B));
        assert_eq!(marks.peers().copied().collect::<Vec<_>>(), [MAC_B]);
        marks.learn(MAC_C, Some(2));
        assert!(marks.forget_all() && !marks.forget_all());
        assert!(!marks.learned(&MAC_B) && !marks.learned(&MAC_C));
    }

    #[test]
    fn carriers() {
        assert_eq!(Carrier::PeerLink.via(), Via::PeerLink);
        assert_eq!(Carrier::Lane(lane(TB)).via(), Via::Lane(11));
        assert_eq!(Carrier::Lane(lane(TB)).name(), "bridge0");
        assert_eq!(Carrier::PeerLink.name(), "peerlink");
        assert!(Carrier::Lane(lane(TB)).on_lane() && !Carrier::PeerLink.on_lane());
    }
}
