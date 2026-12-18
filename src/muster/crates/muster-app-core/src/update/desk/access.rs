//! A member's two access lines (archived ADR 0436 §5): the inbound line is that Mac
//! using this Mac, read from this Mac's own state; the outbound line is this
//! Mac using that Mac, read from its `DeskPeerStatus`. The first rule that
//! holds wins.

use muster_i18n::t;
use muster_proto::app::{self, AccessState, Tone};
use muster_proto::v1::{self, DeskAvailability, DeskLaneState, DeskPath, DeskReason};

/// What the lines are read from.
pub(super) struct Facts<'a> {
    pub mac: &'a str,
    /// This Mac's share right for it (ADR 0017).
    pub share: bool,
    /// This Mac's switch.
    pub enabled: bool,
    /// musterd runs the sharing service (mode is not OFF).
    pub running: bool,
    /// A release chord stopped the desk.
    pub stopped: bool,
    pub allow_relay: bool,
    /// It is using this Mac now.
    pub visitor: bool,
    /// This Mac's input is on it now.
    pub sending_to: bool,
    /// This Mac is locked.
    pub locked: bool,
    /// This Mac's first reason it cannot be used, Secure Input aside.
    pub first_reason: Option<DeskReason>,
    pub offline: bool,
    /// Whether it reports `desk.v1`; `None` while it never said.
    pub speaks_desk: Option<bool>,
    pub peer: Option<&'a v1::DeskPeerStatus>,
    /// The interface its lane is about, for an interface that is down.
    pub interface: String,
}

fn line(state: AccessState, tone: Tone, text: String) -> app::AccessLine {
    app::AccessLine {
        state: state as i32,
        tone: tone as i32,
        text,
    }
}

/// The rules both lines share: the share right first (U-c), then the switch.
fn shared(f: &Facts) -> Option<app::AccessLine> {
    if !f.share {
        return Some(line(
            AccessState::NotShared,
            Tone::Plain,
            t!(desk::NOT_SHARED, mac = f.mac),
        ));
    }
    if !f.enabled {
        return Some(line(
            AccessState::NotSharing,
            Tone::Plain,
            t!(desk::NOT_SHARING),
        ));
    }
    if !f.running {
        // No sharing service runs: neither direction can work.
        return Some(line(
            AccessState::Unavailable,
            Tone::Attention,
            t!(
                desk::IN_UNAVAILABLE,
                reason = reason_text(DeskReason::AdapterDown)
            ),
        ));
    }
    None
}

/// That Mac using this Mac.
pub(super) fn inbound(f: &Facts) -> app::AccessLine {
    if let Some(line) = shared(f) {
        return line;
    }
    let relay = f.peer.is_some_and(|p| p.path() == DeskPath::Relay);
    if f.stopped {
        line(
            AccessState::Unavailable,
            Tone::Attention,
            t!(desk::IN_STOPPED),
        )
    } else if relay && !f.allow_relay {
        line(
            AccessState::RelayBlocked,
            Tone::Attention,
            t!(desk::RELAY_OFF),
        )
    } else if f.visitor {
        line(
            AccessState::Active,
            Tone::Progress,
            t!(desk::IN_ACTIVE, mac = f.mac),
        )
    } else if f.locked {
        line(
            AccessState::PointerOnly,
            Tone::Plain,
            t!(desk::IN_POINTER_ONLY, mac = f.mac),
        )
    } else if let Some(reason) = f.first_reason {
        line(
            AccessState::Unavailable,
            Tone::Attention,
            t!(desk::IN_UNAVAILABLE, reason = reason_text(reason)),
        )
    } else {
        line(
            AccessState::Full,
            Tone::Success,
            t!(desk::IN_FULL, mac = f.mac),
        )
    }
}

/// This Mac using that Mac.
pub(super) fn outbound(f: &Facts) -> app::AccessLine {
    if let Some(line) = shared(f) {
        return line;
    }
    let mac = f.mac;
    if f.offline {
        return line(
            AccessState::Offline,
            Tone::Plain,
            t!(desk::OUT_OFFLINE, mac = mac),
        );
    }
    if f.peer.is_some_and(|p| p.incompatible) || f.speaks_desk == Some(false) {
        return line(
            AccessState::NeedsUpdate,
            Tone::Attention,
            t!(desk::OUT_NEEDS_UPDATE, mac = mac),
        );
    }
    let Some(peer) = f.peer.filter(|p| p.linked_out || p.linked_in) else {
        return line(
            AccessState::Connecting,
            Tone::Plain,
            t!(desk::OUT_CONNECTING, mac = mac),
        );
    };
    let has = |reason: DeskReason| peer.reasons().any(|r| r == reason);
    let rights = peer.rights_for_you.unwrap_or_default();
    let availability = peer.availability();
    if has(DeskReason::InterfaceDown) {
        line(
            AccessState::Unavailable,
            Tone::Attention,
            t!(desk::NOT_CONNECTED_OVER, interface = f.interface),
        )
    } else if has(DeskReason::Paused) {
        line(
            AccessState::NotSharing,
            Tone::Plain,
            t!(desk::OUT_PAUSED, mac = mac),
        )
    } else if has(DeskReason::Stopped) {
        line(
            AccessState::Unavailable,
            Tone::Attention,
            t!(desk::OUT_STOPPED, mac = mac),
        )
    } else if has(DeskReason::NotGranted)
        || (availability == DeskAvailability::Available && !rights.input)
    {
        line(
            AccessState::Waiting,
            Tone::Attention,
            t!(desk::OUT_WAITING, mac = mac),
        )
    } else if peer.path() == DeskPath::Relay && !rights.relay {
        line(
            AccessState::RelayBlocked,
            Tone::Attention,
            t!(desk::OUT_RELAY, mac = mac),
        )
    } else if has(DeskReason::RemoteControlled) {
        line(
            AccessState::Unavailable,
            Tone::Attention,
            t!(desk::OUT_REMOTE, mac = mac),
        )
    } else if f.sending_to {
        line(
            AccessState::Active,
            Tone::Progress,
            t!(desk::STATUS_SENDING, mac = mac),
        )
    } else if availability == DeskAvailability::PointerOnly {
        line(
            AccessState::PointerOnly,
            Tone::Plain,
            t!(desk::OUT_POINTER_ONLY, mac = mac),
        )
    } else if availability == DeskAvailability::Unavailable {
        let reason = peer
            .reasons()
            .find(|r| !matches!(r, DeskReason::None | DeskReason::SecureInput))
            .unwrap_or(DeskReason::AdapterDown);
        line(
            AccessState::Unavailable,
            Tone::Attention,
            t!(
                desk::OUT_UNAVAILABLE,
                mac = mac,
                reason = reason_text(reason)
            ),
        )
    } else if availability == DeskAvailability::Unknown {
        // Linked, and its first status has not arrived.
        line(
            AccessState::Connecting,
            Tone::Plain,
            t!(desk::OUT_CONNECTING, mac = mac),
        )
    } else if !rights.clipboard {
        line(
            AccessState::KeyboardOnly,
            Tone::Attention,
            t!(desk::OUT_KEYBOARD_ONLY, mac = mac),
        )
    } else {
        line(
            AccessState::Full,
            Tone::Success,
            t!(desk::OUT_FULL, mac = mac),
        )
    }
}

/// Lower is more severe. Full access (SUCCESS) ranks last: any line that
/// limits a direction, even a PLAIN one such as "Mac-B is offline", says
/// more than the other direction being open.
fn severity(line: &app::AccessLine) -> u8 {
    match line.tone() {
        Tone::Failed => 0,
        Tone::Attention => 1,
        Tone::Progress => 2,
        Tone::Plain => 3,
        Tone::Success => 4,
    }
}

/// The panel's one line: the more severe direction, outbound on a tie, and
/// "Both ways" when both are full. A one-way FULL line is never the
/// summary: an offline, connecting, paused or locked Mac reads as such, not
/// as "{mac} can use this Mac" (archived ADR 0436 §5).
pub(super) fn summary(inbound: &app::AccessLine, outbound: &app::AccessLine) -> app::AccessLine {
    if inbound.state() == AccessState::Full && outbound.state() == AccessState::Full {
        return line(AccessState::Full, Tone::Success, t!(desk::BOTH_WAYS));
    }
    if severity(inbound) < severity(outbound) {
        inbound.clone()
    } else {
        outbound.clone()
    }
}

/// How the two Macs are connected: a desk lane with its round trip, a
/// direct path, or a relay; nothing while neither link is up.
pub(super) fn path_label(peer: Option<&v1::DeskPeerStatus>) -> String {
    let Some(peer) = peer.filter(|p| p.linked_out || p.linked_in) else {
        return String::new();
    };
    if let Some(lane) = peer
        .lane
        .as_ref()
        .filter(|l| l.state() == DeskLaneState::Up)
    {
        let rtt = if lane.rtt_us > 0 {
            lane.rtt_us
        } else {
            peer.rtt_us
        };
        if rtt > 0 {
            return t!(
                desk::PATH_LANE,
                interface = super::lane_interface(lane),
                ms = millis(rtt)
            );
        }
    }
    match peer.path() {
        DeskPath::Relay => t!(desk::PATH_RELAY),
        _ if peer.rtt_us > 0 => t!(desk::PATH_DIRECT, ms = millis(peer.rtt_us)),
        _ => t!(desk::PATH_DIRECT_UNMEASURED),
    }
}

/// Whole milliseconds; under one, "<1".
fn millis(us: u32) -> String {
    if us < 1_000 {
        "<1".into()
    } else {
        ((us + 500) / 1_000).to_string()
    }
}

/// What a reason says after "Unavailable:" or "… is unavailable:".
pub(super) fn reason_text(reason: DeskReason) -> String {
    use muster_i18n::k::desk;
    let key = match reason {
        DeskReason::Locked => desk::REASON_LOCKED,
        DeskReason::Asleep => desk::REASON_ASLEEP,
        DeskReason::ScreensAsleep => desk::REASON_SCREENS_ASLEEP,
        DeskReason::NotOnConsole => desk::REASON_NOT_ON_CONSOLE,
        DeskReason::NoDisplays => desk::REASON_NO_DISPLAYS,
        DeskReason::Covered => desk::REASON_COVERED,
        DeskReason::LockedUse => desk::REASON_LOCKED_USE,
        DeskReason::Blackout => desk::REASON_BLACKOUT,
        DeskReason::RemoteControlled => desk::REASON_REMOTE_CONTROLLED,
        DeskReason::AdapterDown => desk::REASON_ADAPTER_DOWN,
        DeskReason::Preparing => desk::REASON_PREPARING,
        DeskReason::Paused => desk::REASON_PAUSED,
        DeskReason::Stopped => desk::REASON_STOPPED,
        DeskReason::NotGranted => desk::REASON_NOT_GRANTED,
        DeskReason::RelayPath => desk::REASON_RELAY_PATH,
        DeskReason::NotMember => desk::REASON_NOT_MEMBER,
        DeskReason::Busy => desk::REASON_BUSY,
        DeskReason::StaleGeometry => desk::REASON_STALE_GEOMETRY,
        DeskReason::StaleEpoch => desk::REASON_STALE_EPOCH,
        DeskReason::RateLimited => desk::REASON_RATE_LIMITED,
        DeskReason::LocalInput => desk::REASON_LOCAL_INPUT,
        DeskReason::Silence => desk::REASON_SILENCE,
        DeskReason::Overloaded => desk::REASON_OVERLOADED,
        DeskReason::GrantRevoked => desk::REASON_GRANT_REVOKED,
        DeskReason::Released => desk::REASON_RELEASED,
        DeskReason::DisplayChanged => desk::REASON_DISPLAY_CHANGED,
        DeskReason::Chord => desk::REASON_CHORD,
        DeskReason::SecureInput => desk::REASON_SECURE_INPUT,
        DeskReason::Interrupted => desk::REASON_INTERRUPTED,
        DeskReason::Incompatible => desk::REASON_INCOMPATIBLE,
        DeskReason::InterfaceDown => desk::REASON_INTERFACE_DOWN,
        DeskReason::None => return String::new(),
    };
    muster_i18n::text(key).into()
}
