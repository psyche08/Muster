//! Who may speak `desk.v1` with this Mac, and what this Mac's state is when
//! a visitor asks to come in (ADR 0428; desk-and-displays §4.1, §5.1, §5.5).
//!
//! **The gate.** Before any frame of a desk stream is processed, the peer
//! must be a desk candidate: an active member of the signed roster, of kind
//! `Desktop` (which leaves out phones and controlled-only members, ADR
//! 0404), not this Mac, and advertising `desk.v1` in its `DeviceInfo`
//! services. The roster half is the security check. The services and the
//! platform are the peer's own report, read over the current connection,
//! and only filter for compatibility. Identity always comes from the
//! authenticated connection, never from a payload.
//!
//! **Admission facts.** [`grants`] asks `authorize` for the two rights an
//! `Enter` can need, on this Mac's state as it is now; [`conditions`]
//! gathers what the seat needs about this Mac (§5.8).

use muster_core::policy::{DeskRight, LocalPolicy, Permission, TargetState, authorize};
use muster_core::roster::State;
use muster_core::{DeviceId, DeviceKind};
use muster_desk::admission::{Conditions, Granted, Path};
use muster_desk::policy::{Availability, ReadinessState};

use crate::Daemon;

/// What the peer reports about itself in `DeviceInfo`: compatibility only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Advert {
    /// `desk.v1` is among its services.
    pub desk: bool,
    /// Its self-reported operating system.
    pub platform: String,
}

impl Advert {
    pub(crate) fn from_info(info: &muster_proto::v1::DeviceInfo) -> Advert {
        Advert {
            desk: info.services.iter().any(|s| s == muster_proto::DESK),
            platform: info.platform.clone(),
        }
    }

    /// A desk spans Macs. The service runs elsewhere only under the test
    /// adapter, so the filter is "the same operating system as this one":
    /// `macos` on a Mac.
    pub(crate) fn compatible(&self) -> bool {
        self.desk && self.platform == std::env::consts::OS
    }
}

/// The roster half of the gate: an active member of kind `Desktop` that is
/// not this Mac. `Err` says why not, for the log only.
pub(crate) fn roster_candidate(
    state: &State,
    me: &DeviceId,
    peer: &DeviceId,
) -> Result<(), &'static str> {
    if peer == me {
        return Err("this Mac");
    }
    let member = state.active(peer).ok_or("not an active member")?;
    match member.record.kind {
        DeviceKind::Desktop => Ok(()),
        DeviceKind::Phone => Err("a phone"),
        DeviceKind::Server => Err("a controlled-only member"),
    }
}

/// Whether this Mac's owner added `peer` (this Mac's half of the pair).
pub(crate) fn entry(policy: &LocalPolicy, peer: &DeviceId) -> bool {
    policy.desk.grants.contains_key(peer)
}

/// Whether this Mac's owner added `peer` and shares with it (ADR 0455). A
/// Mac whose share is off keeps its entry, colour and place, but this Mac
/// does not move onto it, as it does not let it in.
pub(crate) fn shared(policy: &LocalPolicy, peer: &DeviceId) -> bool {
    policy.desk.shared_with(peer)
}

/// This Mac as authorization sees it, with the run register's `active`
/// as the desk engine holds it.
fn target_state(daemon: &Daemon, locked: bool, run_active: bool) -> TargetState {
    TargetState {
        run_active,
        ..super::target(daemon, locked)
    }
}

/// `authorize(peer, Desk(Input))` and `Desk(PointerPlacement)` on a fresh
/// `TargetState` (§5.5 check 4).
pub(crate) fn grants(daemon: &Daemon, peer: &DeviceId, locked: bool, run_active: bool) -> Granted {
    let target = target_state(daemon, locked, run_active);
    let roster = daemon.roster().read().unwrap();
    let policy = daemon.policy().read().unwrap();
    Granted::from_authorize(|right: DeskRight| {
        authorize(
            roster.state(),
            peer,
            &Permission::Desk(right),
            &policy,
            &target,
        )
        .is_allow()
    })
}

/// `authorize(peer, Desk(Clipboard))` on a fresh `TargetState` (ADR 0431,
/// desk-and-displays §6.3): this Mac shares with the peer (ADR 0455), and
/// this Mac is on, running, unlocked and uncovered. Each side asks it for
/// its own half: the sender before each transfer, the receiver at the
/// header and every chunk.
pub(crate) fn clipboard(daemon: &Daemon, peer: &DeviceId, locked: bool, run_active: bool) -> bool {
    let target = target_state(daemon, locked, run_active);
    let roster = daemon.roster().read().unwrap();
    let policy = daemon.policy().read().unwrap();
    authorize(
        roster.state(),
        peer,
        &Permission::Desk(DeskRight::Clipboard),
        &policy,
        &target,
    )
    .is_allow()
}

/// The PeerLink path to `peer`. An unknown path counts as relayed.
pub(crate) fn path(daemon: &Daemon, peer: &DeviceId) -> Path {
    let direct = daemon
        .node()
        .peers()
        .into_iter()
        .find(|p| p.id == *peer)
        .and_then(|p| p.path)
        .is_some_and(|path| path.direct.is_some());
    if direct { Path::Direct } else { Path::Relay }
}

/// Whether a Muster Remote host session holds this Mac (§5.5 check 6).
fn remote_host(daemon: &Daemon) -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    {
        daemon.desktop_occupancy.occupied()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = daemon;
        false
    }
}

/// This Mac's state for the seat (§5.8): the adapter's readiness, the
/// `session` the signals and the adapter's displays give (ADR 0429), and
/// Locked Use, the covers, Remote control and the owner's switch from the
/// daemon.
pub(crate) fn conditions(
    daemon: &Daemon,
    adapter: ReadinessState,
    mut session: Availability,
    run_active: bool,
) -> Conditions {
    session.set_locked_use(daemon.locked_use.active());
    let enabled = super::shares(daemon);
    Conditions {
        session,
        adapter,
        covered: daemon.covered(),
        blackout: daemon
            .blackout
            .as_ref()
            .is_some_and(crate::blackout::Blackout::enabled),
        remote_host: remote_host(daemon),
        enabled,
        run_active,
        announces_placement: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advert_needs_the_service_and_this_platform() {
        let info = |services: &[&str], platform: &str| muster_proto::v1::DeviceInfo {
            services: services.iter().map(|s| s.to_string()).collect(),
            platform: platform.into(),
            ..Default::default()
        };
        let here = std::env::consts::OS;
        assert!(Advert::from_info(&info(&["forward", muster_proto::DESK], here)).compatible());
        assert!(!Advert::from_info(&info(&["forward"], here)).compatible());
        let other = if here == "macos" { "linux" } else { "macos" };
        assert!(!Advert::from_info(&info(&[muster_proto::DESK], other)).compatible());
    }
}
