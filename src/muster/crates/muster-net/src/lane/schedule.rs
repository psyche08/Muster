//! When and where a lane is dialed (ADR 0452).
//!
//! - A kick (this Mac's interface came up or was touched by a member port's
//!   link event, a new offer arrived, a lane was lost) starts a burst: an
//!   attempt every 250 ms for 10 s, then attempts 1, 2 and 4 s apart, capped
//!   at 4 s, for as long as the interface stays up.
//! - Both ends dial; the higher device id starts each burst 1 s after a kick,
//!   so the lower one's connection normally wins without a duplicate.
//! - Each attempt tries the peer's link-local addresses at once, scoped to
//!   this Mac's interface, and its IPv4 addresses 100 ms later.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::time::{Duration, Instant};

use super::offer::OfferedEndpoint;

pub const BURST: Duration = Duration::from_secs(10);
pub const BURST_EVERY: Duration = Duration::from_millis(250);
pub const BACKOFF: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
pub const HIGHER_ID_DELAY: Duration = Duration::from_secs(1);
pub const IPV4_AFTER: Duration = Duration::from_millis(100);

/// One (peer, local interface) pair's dial timing.
#[derive(Clone, Debug)]
pub struct Redial {
    burst_until: Instant,
    after_burst: usize,
    next: Instant,
}

impl Redial {
    /// A schedule that starts with a burst, as after a kick at `now`.
    pub fn new(now: Instant, higher: bool) -> Self {
        let mut redial = Self {
            burst_until: now,
            after_burst: 0,
            next: now,
        };
        redial.kick(now, higher);
        redial
    }

    /// Starts a new burst. `higher`: this Mac has the higher device id.
    pub fn kick(&mut self, now: Instant, higher: bool) {
        let start = if higher { now + HIGHER_ID_DELAY } else { now };
        self.burst_until = start + BURST;
        self.after_burst = 0;
        self.next = start;
    }

    pub fn due(&self, now: Instant) -> bool {
        now >= self.next
    }

    /// Within a burst: a failure here is not yet "unreachable".
    pub fn bursting(&self, now: Instant) -> bool {
        now < self.burst_until
    }

    /// An attempt started at `now`.
    pub fn attempted(&mut self, now: Instant) {
        if now < self.burst_until {
            self.next = now + BURST_EVERY;
        } else {
            self.next = now + BACKOFF[self.after_burst.min(BACKOFF.len() - 1)];
            self.after_burst = self.after_burst.saturating_add(1);
        }
    }
}

/// Where one attempt goes, each with its delay from the attempt's start:
/// link-local addresses at once with this Mac's interface `scope`, then
/// IPv4 [`IPV4_AFTER`] later (at once when there is no link-local one).
/// Unusable addresses are skipped; loopback only when `allow_loopback`.
pub fn targets(
    remote: &OfferedEndpoint,
    scope: u32,
    allow_loopback: bool,
) -> Vec<(Duration, SocketAddr)> {
    let mut out: Vec<(Duration, SocketAddr)> = remote
        .link_local
        .iter()
        .filter(|address| address.segments()[0] & 0xffc0 == 0xfe80)
        .map(|address| {
            (
                Duration::ZERO,
                SocketAddr::V6(SocketAddrV6::new(*address, remote.port, 0, scope)),
            )
        })
        .collect();
    let v4_delay = if out.is_empty() {
        Duration::ZERO
    } else {
        IPV4_AFTER
    };
    out.extend(
        remote
            .v4
            .iter()
            .filter(|address| usable_v4(address, allow_loopback))
            .map(|address| {
                (
                    v4_delay,
                    SocketAddr::V4(SocketAddrV4::new(*address, remote.port)),
                )
            }),
    );
    if remote.port == 0 {
        out.clear();
    }
    out
}

fn usable_v4(address: &Ipv4Addr, allow_loopback: bool) -> bool {
    !address.is_unspecified()
        && !address.is_multicast()
        && !address.is_broadcast()
        && (allow_loopback || !address.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lane::LaneKind;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Attempt start times (relative to `t0`) over `horizon`, attempting
    /// whenever due on a 50 ms tick.
    fn attempts(mut redial: Redial, t0: Instant, horizon: Duration) -> Vec<Duration> {
        let mut out = Vec::new();
        let mut now = t0;
        while now < t0 + horizon {
            if redial.due(now) {
                redial.attempted(now);
                out.push(now - t0);
            }
            now += ms(50);
        }
        out
    }

    #[test]
    fn a_burst_every_250_ms_for_10_s_then_1_2_4_capped() {
        let t0 = Instant::now();
        let times = attempts(Redial::new(t0, false), t0, Duration::from_secs(30));
        let burst: Vec<Duration> = times.iter().copied().filter(|t| *t < BURST).collect();
        assert_eq!(burst.len(), 40);
        assert_eq!(burst[0], Duration::ZERO);
        assert!(burst.windows(2).all(|w| w[1] - w[0] == BURST_EVERY));
        let after: Vec<Duration> = times.iter().copied().filter(|t| *t >= BURST).collect();
        let gaps: Vec<Duration> = after.windows(2).map(|w| w[1] - w[0]).collect();
        assert_eq!(
            &gaps[..4],
            &[ms(1000), ms(2000), ms(4000), ms(4000)],
            "{after:?}"
        );
    }

    #[test]
    fn the_higher_id_starts_a_second_later_and_a_kick_restarts_the_burst() {
        let t0 = Instant::now();
        let higher = Redial::new(t0, true);
        assert!(!higher.due(t0));
        assert!(!higher.due(t0 + ms(999)));
        assert!(higher.due(t0 + HIGHER_ID_DELAY));
        assert!(higher.bursting(t0 + BURST));
        assert!(!higher.bursting(t0 + HIGHER_ID_DELAY + BURST));

        let mut lower = Redial::new(t0, false);
        let late = t0 + Duration::from_secs(20);
        lower.attempted(late);
        assert!(!lower.due(late + ms(500)));
        lower.kick(late + ms(500), false);
        assert!(lower.due(late + ms(500)));
        lower.attempted(late + ms(500));
        assert!(lower.due(late + ms(750)));
    }

    #[test]
    fn link_local_first_with_the_local_scope_then_ipv4_100_ms_later() {
        let remote = OfferedEndpoint {
            kind: LaneKind::Thunderbolt,
            interface: "bridge0".into(),
            port: 50123,
            up: true,
            link_local: vec!["fe80::2".parse().unwrap(), "2001:db8::2".parse().unwrap()],
            v4: vec![
                Ipv4Addr::new(192, 0, 2, 4),
                Ipv4Addr::LOCALHOST,
                Ipv4Addr::UNSPECIFIED,
                Ipv4Addr::new(224, 0, 0, 1),
            ],
        };
        let targets = targets(&remote, 15, false);
        assert_eq!(
            targets,
            vec![
                (
                    Duration::ZERO,
                    "[fe80::2%15]:50123".parse::<SocketAddr>().unwrap()
                ),
                (IPV4_AFTER, "192.0.2.4:50123".parse().unwrap()),
            ]
        );
        if let SocketAddr::V6(v6) = targets[0].1 {
            assert_eq!(v6.scope_id(), 15);
        }
    }

    #[test]
    fn ipv4_goes_at_once_without_link_local_and_loopback_only_when_allowed() {
        let remote = OfferedEndpoint {
            kind: LaneKind::Thunderbolt,
            interface: "lo0".into(),
            port: 40000,
            up: true,
            link_local: Vec::new(),
            v4: vec![Ipv4Addr::LOCALHOST],
        };
        assert!(targets(&remote, 1, false).is_empty());
        assert_eq!(
            targets(&remote, 1, true),
            vec![(Duration::ZERO, "127.0.0.1:40000".parse().unwrap())]
        );
        let mut portless = remote.clone();
        portless.port = 0;
        assert!(targets(&portless, 1, true).is_empty());
    }
}
