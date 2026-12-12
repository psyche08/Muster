//! Per-link desk diagnostics (ADR 0428; desk-and-displays §4.4, §4.5):
//! what device step A13 reads with `muster desk status --json --reset` to
//! decide whether motion needs its own datagram (S21).
//!
//! One record per peer and direction, kept across reconnects of that link,
//! until the window is reset:
//! - **Source** (`Outbound`: this Mac's link, this Mac sends): the RTT, each
//!   crossing's start to its `Admit`, `Enter` queued to `Admit`, and the
//!   last 32 crossings with their outcome.
//! - **Target** (`Inbound`: the peer's link, this Mac receives): motion
//!   inter-arrival, as nearest-rank percentiles and a histogram, and the
//!   one-way delay variation, `arrival - t_source` less its minimum over the
//!   window. The two clocks never need to agree: the constant offset
//!   between them cancels.
//! - **Both**: the last 64 pause, interruption, lock, revoke, stop and
//!   resume events, and drop counts per §4.7 bucket.
//!
//! Every call takes the engine's monotonic time explicitly, so a simulated
//! clock drives it exactly (`desk_service::diagnostics_percentiles_from_sim_schedule`).
//! Codes and numbers only: no peer name and no input content is recorded.

use std::collections::{BTreeMap, VecDeque};

use muster_core::DeviceId;
use muster_desk::admission::Reason;
use muster_proto::v1;

/// Samples kept per measure for the percentiles; `max` and `samples`
/// cover the whole window.
pub const SAMPLES: usize = 4096;
/// The ring of the last crossings, per link.
pub const CROSSINGS: usize = 32;
/// The ring of the last history events, per link.
pub const HISTORY: usize = 64;
/// The motion inter-arrival histogram's bucket bounds, in microseconds:
/// `<2, <4, <8, <16, <32, <64, >=64` ms.
pub const HISTOGRAM_US: [u64; 6] = [2_000, 4_000, 8_000, 16_000, 32_000, 64_000];
/// Two motion batches whose source times are further apart than this are a
/// pause in the person's movement, not an inter-arrival sample.
pub const CONTINUOUS_US: u64 = 100_000;

/// Which of the two links with a peer a record is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Direction {
    /// The peer's link: this Mac is its target.
    Inbound,
    /// This Mac's link: this Mac is its source.
    Outbound,
}

/// One crossing's outcome, as the source saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    /// When the crossing started (the edge contact; the `Enter` request
    /// until the adapter's capture is wired in S9).
    pub started_ns: u64,
    /// When its `Enter` was queued on the link.
    pub enter_ns: u64,
    pub result: v1::DeskCrossingResult,
    /// `Refuse` only.
    pub reason: Option<Reason>,
    /// `Admit` and a late `Admit` only.
    pub generation: u64,
}

#[derive(Clone, Debug, Default)]
struct Samples {
    ring: VecDeque<u32>,
    max: u32,
    count: u64,
}

impl Samples {
    fn push(&mut self, us: u64) {
        let value = u32::try_from(us).unwrap_or(u32::MAX);
        if self.ring.len() == SAMPLES {
            self.ring.pop_front();
        }
        self.ring.push_back(value);
        self.max = self.max.max(value);
        self.count += 1;
    }

    fn report(&self) -> Option<v1::DeskPercentiles> {
        percentiles(self.ring.iter().copied(), self.max, self.count)
    }
}

/// The one-way delay variation: raw offsets `arrival - t_source`, which
/// mix the network delay with the unknown clock offset, and their extremes
/// over the window.
#[derive(Clone, Debug, Default)]
struct OneWay {
    ring: VecDeque<i64>,
    min: Option<i64>,
    max: Option<i64>,
    count: u64,
}

impl OneWay {
    fn push(&mut self, offset_us: i64) {
        if self.ring.len() == SAMPLES {
            self.ring.pop_front();
        }
        self.ring.push_back(offset_us);
        self.min = Some(self.min.map_or(offset_us, |m| m.min(offset_us)));
        self.max = Some(self.max.map_or(offset_us, |m| m.max(offset_us)));
        self.count += 1;
    }

    fn report(&self) -> Option<v1::DeskPercentiles> {
        let (min, max) = (self.min?, self.max?);
        let above = |offset: i64| u32::try_from(offset.saturating_sub(min)).unwrap_or(u32::MAX);
        percentiles(self.ring.iter().map(|o| above(*o)), above(max), self.count)
    }
}

/// Nearest-rank p50 and p99 of `values`.
fn percentiles(
    values: impl Iterator<Item = u32>,
    max: u32,
    count: u64,
) -> Option<v1::DeskPercentiles> {
    let mut sorted: Vec<u32> = values.collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_unstable();
    Some(v1::DeskPercentiles {
        p50_us: nearest_rank(&sorted, 50),
        p99_us: nearest_rank(&sorted, 99),
        max_us: max,
        samples: count,
    })
}

/// The value at rank `ceil(percent / 100 * n)` of a sorted, nonempty slice.
fn nearest_rank(sorted: &[u32], percent: usize) -> u32 {
    let rank = (percent * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

#[derive(Clone, Copy, Debug)]
struct LastMotion {
    generation: u64,
    arrival_us: u64,
    t_source_us: u64,
}

#[derive(Clone, Debug, Default)]
struct LinkRecord {
    rtt_us: u32,
    crossing: Samples,
    enter_admit: Samples,
    motion: Samples,
    histogram: [u64; HISTOGRAM_US.len() + 1],
    one_way: OneWay,
    crossings: VecDeque<v1::DeskCrossing>,
    history: VecDeque<v1::DeskHistoryEvent>,
    drops: BTreeMap<i32, u64>,
    last_motion: Option<LastMotion>,
}

/// Every link's record since the window started.
#[derive(Clone, Debug)]
pub struct Diagnostics {
    started_ns: u64,
    started_unix_ms: u64,
    links: BTreeMap<(DeviceId, Direction), LinkRecord>,
}

impl Diagnostics {
    /// An empty window starting at `now_ns` on the engine's clock, which is
    /// `now_unix_ms` on the wall clock.
    pub fn new(now_ns: u64, now_unix_ms: u64) -> Diagnostics {
        Diagnostics {
            started_ns: now_ns,
            started_unix_ms: now_unix_ms,
            links: BTreeMap::new(),
        }
    }

    /// Starts a new window: everything recorded so far is dropped.
    pub fn reset(&mut self, now_ns: u64, now_unix_ms: u64) {
        *self = Diagnostics::new(now_ns, now_unix_ms);
    }

    pub fn window_started_unix_ms(&self) -> u64 {
        self.started_unix_ms
    }

    pub(crate) fn unix_ms(&self, now_ns: u64) -> u64 {
        self.started_unix_ms + now_ns.saturating_sub(self.started_ns) / 1_000_000
    }

    fn link(&mut self, peer: DeviceId, direction: Direction) -> &mut LinkRecord {
        self.links.entry((peer, direction)).or_default()
    }

    /// The link's round-trip time, from a heartbeat's echo.
    pub fn rtt(&mut self, peer: DeviceId, direction: Direction, rtt_us: u64) {
        self.link(peer, direction).rtt_us = u32::try_from(rtt_us).unwrap_or(u32::MAX);
    }

    /// A crossing this Mac started towards `peer` was answered, or given up,
    /// at `now_ns`.
    pub fn crossing(&mut self, peer: DeviceId, now_ns: u64, crossing: Crossing) {
        let at_unix_ms = self.unix_ms(now_ns);
        let link = self.link(peer, Direction::Outbound);
        let took = now_ns.saturating_sub(crossing.started_ns) / 1_000;
        if crossing.result == v1::DeskCrossingResult::Admitted {
            link.crossing.push(took);
            link.enter_admit
                .push(now_ns.saturating_sub(crossing.enter_ns) / 1_000);
        }
        if link.crossings.len() == CROSSINGS {
            link.crossings.pop_front();
        }
        link.crossings.push_back(v1::DeskCrossing {
            at_unix_ms,
            result: crossing.result as i32,
            reason: crossing.reason.map_or(0, reason_code),
            took_us: u32::try_from(took).unwrap_or(u32::MAX),
            generation: crossing.generation,
        });
    }

    /// An input batch from `peer` arrived at `now_ns` under `generation`;
    /// `t_source_ns` is its first event's source time in the source's
    /// engine nanoseconds (R13), kept here in microseconds like every other
    /// sample, and `motion` whether it carries motion.
    pub fn batch(
        &mut self,
        peer: DeviceId,
        now_ns: u64,
        generation: u64,
        t_source_ns: u64,
        motion: bool,
    ) {
        let arrival_us = now_ns / 1_000;
        let t_source_us = t_source_ns / 1_000;
        let link = self.link(peer, Direction::Inbound);
        let offset = i64::try_from(arrival_us)
            .unwrap_or(i64::MAX)
            .saturating_sub(i64::try_from(t_source_us).unwrap_or(i64::MAX));
        link.one_way.push(offset);
        if !motion {
            return;
        }
        if let Some(last) = link.last_motion {
            let moving = last.generation == generation
                && t_source_us >= last.t_source_us
                && t_source_us - last.t_source_us <= CONTINUOUS_US;
            if moving {
                let gap = arrival_us.saturating_sub(last.arrival_us);
                link.motion.push(gap);
                let bucket = HISTOGRAM_US
                    .iter()
                    .position(|bound| gap < *bound)
                    .unwrap_or(HISTOGRAM_US.len());
                link.histogram[bucket] += 1;
            }
        }
        link.last_motion = Some(LastMotion {
            generation,
            arrival_us,
            t_source_us,
        });
    }

    /// An event on one link.
    pub fn history(
        &mut self,
        peer: DeviceId,
        direction: Direction,
        now_ns: u64,
        kind: v1::DeskHistoryKind,
        reason: Reason,
    ) {
        let event = v1::DeskHistoryEvent {
            at_unix_ms: self.unix_ms(now_ns),
            kind: kind as i32,
            reason: reason_code(reason),
        };
        let link = self.link(peer, direction);
        if link.history.len() == HISTORY {
            link.history.pop_front();
        }
        link.history.push_back(event);
    }

    /// An event of this whole Mac (a pause, a stop), on every link it has
    /// a record for.
    pub fn history_all(&mut self, now_ns: u64, kind: v1::DeskHistoryKind, reason: Reason) {
        let keys: Vec<(DeviceId, Direction)> = self.links.keys().copied().collect();
        for (peer, direction) in keys {
            self.history(peer, direction, now_ns, kind, reason);
        }
    }

    pub fn dropped(&mut self, peer: DeviceId, direction: Direction, bucket: v1::DeskDropBucket) {
        *self
            .link(peer, direction)
            .drops
            .entry(bucket as i32)
            .or_default() += 1;
    }

    /// The window as `DeskStatus.diagnostics` shows it; `path` is each
    /// peer's PeerLink path now. No link names its carrier.
    pub fn report(&self, path: impl Fn(&DeviceId) -> v1::DeskPath) -> v1::DeskDiagnostics {
        self.report_carried(path, |_, _| String::new())
    }

    /// [`Diagnostics::report`], with each link's carrier now as `carrier`
    /// names it for a peer and direction (ADR 0452).
    pub fn report_carried(
        &self,
        path: impl Fn(&DeviceId) -> v1::DeskPath,
        carrier: impl Fn(&DeviceId, Direction) -> String,
    ) -> v1::DeskDiagnostics {
        v1::DeskDiagnostics {
            links: self
                .links
                .iter()
                .map(|((peer, direction), link)| v1::DeskLinkDiagnostics {
                    peer: peer.to_hex(),
                    rtt_us: link.rtt_us,
                    path: path(peer) as i32,
                    crossing: link.crossing.report(),
                    enter_admit: link.enter_admit.report(),
                    motion_interarrival: link.motion.report(),
                    one_way_variation: link.one_way.report(),
                    last_crossings: link.crossings.iter().cloned().collect(),
                    history: link.history.iter().cloned().collect(),
                    drops: link
                        .drops
                        .iter()
                        .map(|(bucket, count)| v1::DeskDropCount {
                            bucket: *bucket,
                            count: *count,
                        })
                        .collect(),
                    inbound: *direction == Direction::Inbound,
                    motion_histogram: link.histogram.to_vec(),
                    carrier: carrier(peer, *direction),
                })
                .collect(),
            window_started_unix_ms: self.started_unix_ms,
        }
    }
}

/// A desk.v1 reason as `DeskReason`: the same codes.
pub(crate) fn reason_code(reason: Reason) -> i32 {
    i32::try_from(reason.code()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC_B: DeviceId = DeviceId([2; 32]);

    #[test]
    fn nearest_rank_matches_the_definition() {
        let sorted: Vec<u32> = (1..=100).collect();
        assert_eq!(nearest_rank(&sorted, 50), 50);
        assert_eq!(nearest_rank(&sorted, 99), 99);
        assert_eq!(nearest_rank(&[7], 50), 7);
        assert_eq!(nearest_rank(&[1, 2, 3], 99), 3);
        assert_eq!(nearest_rank(&[1, 2, 3], 50), 2);
    }

    #[test]
    fn pauses_and_new_admissions_are_not_inter_arrival_samples() {
        let mut d = Diagnostics::new(0, 1_000);
        let ms = 1_000_000;
        d.batch(MAC_B, 10 * ms, 1, 0, true);
        d.batch(MAC_B, 18 * ms, 1, 8 * ms, true);
        // A pause of a second in the source's movement.
        d.batch(MAC_B, 1_020 * ms, 1, 1_010 * ms, true);
        // Another admission.
        d.batch(MAC_B, 1_030 * ms, 2, 1_018 * ms, true);
        // A key: one-way only.
        d.batch(MAC_B, 1_040 * ms, 2, 1_028 * ms, false);
        let report = d.report(|_| v1::DeskPath::Direct);
        let link = &report.links[0];
        let motion = link.motion_interarrival.unwrap();
        assert_eq!(
            (motion.samples, motion.p50_us, motion.max_us),
            (1, 8_000, 8_000)
        );
        assert_eq!(link.motion_histogram, vec![0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(link.one_way_variation.unwrap().samples, 5);
        assert!(link.inbound);
    }
}
