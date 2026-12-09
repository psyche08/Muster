//! Rate limits and bounded buffers (docs/DESK_INPUT_SPEC.md section 3.7):
//! source-side coalescing (R30), target-side token buckets (R31) and the
//! bounded outbound and inbound queues (R32). Releases are never rate
//! limited, and a full queue never loses a release silently.

use std::collections::VecDeque;

use crate::event::{DeskBody, DeskEvent, MomentumPhase, ScrollPhase, SourceTime};

/// Consecutive motion is sent at most once per 4 ms per stream (R30).
pub const MOTION_WINDOW_NS: u64 = 4_000_000;
/// Mid-gesture scroll is sent at most once per 8 ms per stream (R30).
pub const SCROLL_WINDOW_NS: u64 = 8_000_000;

/// Outbound per-peer bound: pending events (R32).
pub const MAX_PENDING_EVENTS: usize = 256;
/// Outbound per-peer bound: pending bytes (R32).
pub const MAX_PENDING_BYTES: usize = 256 * 1024;
/// Inbound per-stream bound on the target (R32).
pub const INBOUND_CAPACITY: usize = 256;

const NANOS_PER_SECOND: u64 = 1_000_000_000;

/// A token bucket as a generic cell rate algorithm in integer nanoseconds:
/// `burst` events at once, then `per_second` on average.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenBucket {
    interval_ns: u64,
    tolerance_ns: u64,
    /// Theoretical arrival time of the next conforming event.
    tat_ns: u64,
}

impl TokenBucket {
    pub const fn new(per_second: u64, burst: u64) -> TokenBucket {
        let interval_ns = match NANOS_PER_SECOND.checked_div(per_second) {
            Some(interval) => interval,
            None => u64::MAX,
        };
        TokenBucket {
            interval_ns,
            tolerance_ns: interval_ns.saturating_mul(burst),
            tat_ns: 0,
        }
    }

    /// Takes one token at `now_ns`; false when the bucket is empty.
    pub fn try_take(&mut self, now_ns: u64) -> bool {
        let next = self.tat_ns.max(now_ns).saturating_add(self.interval_ns);
        if next.saturating_sub(now_ns) > self.tolerance_ns {
            return false;
        }
        self.tat_ns = next;
        true
    }
}

/// The class of R31 an event is limited in; `None` for events that are
/// never limited: the releases of [`DeskBody::is_release`] (key and button
/// ups, a scroll that only ends its gesture or its momentum, `ReleaseAll`)
/// and `Held`. A scroll that also begins or continues something is limited
/// as a scroll.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum RateClass {
    Motion = 0,
    Scroll = 1,
    /// Key downs including repeats, and button downs.
    Down = 2,
    Lock = 3,
}

impl RateClass {
    pub fn of(body: &DeskBody) -> Option<RateClass> {
        if body.is_release() {
            return None;
        }
        match body {
            DeskBody::Motion { .. } => Some(RateClass::Motion),
            DeskBody::Scroll { .. } => Some(RateClass::Scroll),
            DeskBody::Key { .. } | DeskBody::Button { .. } => Some(RateClass::Down),
            DeskBody::Lock { .. } => Some(RateClass::Lock),
            DeskBody::Held | DeskBody::ReleaseAll => None,
        }
    }
}

/// The target's token buckets for one stream (R31): motion 500/s (burst
/// 100), scroll 250/s (burst 50), downs 100/s (burst 50), lock changes 10/s
/// (burst 5). Releases are never limited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetLimiter {
    buckets: [TokenBucket; 4],
    limited: [u64; 4],
}

impl Default for TargetLimiter {
    fn default() -> TargetLimiter {
        TargetLimiter::new()
    }
}

impl TargetLimiter {
    pub const fn new() -> TargetLimiter {
        TargetLimiter {
            buckets: [
                TokenBucket::new(500, 100),
                TokenBucket::new(250, 50),
                TokenBucket::new(100, 50),
                TokenBucket::new(10, 5),
            ],
            limited: [0; 4],
        }
    }

    /// Whether the event may pass at `now_ns` (this Mac's monotonic time).
    /// Over-limit events are counted per class.
    pub fn admit(&mut self, body: &DeskBody, now_ns: u64) -> bool {
        let Some(class) = RateClass::of(body) else {
            return true;
        };
        let slot = class as usize;
        if self.buckets[slot].try_take(now_ns) {
            return true;
        }
        self.limited[slot] = self.limited[slot].saturating_add(1);
        false
    }

    /// Events dropped for being over the limit of `class`.
    pub fn limited(&self, class: RateClass) -> u64 {
        self.limited[class as usize]
    }
}

/// What the source may merge (R30): motion, and scroll in the middle of a
/// gesture or of its momentum, with the same unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mergeable {
    Motion,
    ScrollChanged { continuous: bool },
    MomentumContinue { continuous: bool },
}

impl Mergeable {
    fn of(body: &DeskBody) -> Option<Mergeable> {
        match *body {
            DeskBody::Motion { .. } => Some(Mergeable::Motion),
            DeskBody::Scroll {
                continuous,
                phase: ScrollPhase::Changed,
                momentum: MomentumPhase::None,
                ..
            } => Some(Mergeable::ScrollChanged { continuous }),
            DeskBody::Scroll {
                continuous,
                phase: ScrollPhase::None,
                momentum: MomentumPhase::Continue,
                ..
            } => Some(Mergeable::MomentumContinue { continuous }),
            _ => None,
        }
    }

    fn window_ns(self) -> u64 {
        match self {
            Mergeable::Motion => MOTION_WINDOW_NS,
            _ => SCROLL_WINDOW_NS,
        }
    }
}

/// Merges `later` into `earlier` when both are of the same mergeable class:
/// deltas are summed and the latest position kept. Returns false, changing
/// nothing, otherwise.
pub fn merge(earlier: &mut DeskBody, later: &DeskBody) -> bool {
    let class = Mergeable::of(earlier);
    if class.is_none() || class != Mergeable::of(later) {
        return false;
    }
    match (earlier, *later) {
        (
            DeskBody::Motion { at, delta },
            DeskBody::Motion {
                at: later_at,
                delta: later_delta,
            },
        ) => {
            *at = later_at;
            *delta = delta.plus(later_delta);
            true
        }
        (
            DeskBody::Scroll {
                at, lines, pixels, ..
            },
            DeskBody::Scroll {
                at: later_at,
                lines: later_lines,
                pixels: later_pixels,
                ..
            },
        ) => {
            *at = later_at;
            *lines = lines.plus(later_lines);
            *pixels = pixels.plus(later_pixels);
            true
        }
        _ => false,
    }
}

/// Source-side coalescing of one stream (R30): consecutive motion leaves at
/// most once per 4 ms (deltas summed, latest position kept), scroll in phase
/// `Changed` or momentum `Continue` at most once per 8 ms (deltas summed).
/// Keys, buttons, locks and phase-boundary scroll are never coalesced; any
/// of them first flushes what is pending, so order is preserved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coalescer {
    pending: Option<(SourceTime, DeskBody)>,
    last_motion: Option<SourceTime>,
    last_scroll: Option<SourceTime>,
}

impl Coalescer {
    pub fn new() -> Coalescer {
        Coalescer::default()
    }

    /// Feeds one body captured at `t`; what may leave now is appended to
    /// `out` in order (at most two bodies per call).
    pub fn push(&mut self, t: SourceTime, body: DeskBody, out: &mut Vec<(SourceTime, DeskBody)>) {
        let Some(class) = Mergeable::of(&body) else {
            self.flush(out);
            out.push((t, body));
            return;
        };
        if let Some((pending_t, pending)) = &mut self.pending {
            if merge(pending, &body) {
                *pending_t = t;
                self.poll(t, out);
                return;
            }
            self.flush(out);
        }
        let due = self
            .last(class)
            .is_none_or(|last| t.since(last) >= class.window_ns());
        if due {
            self.emit(t, body, class, out);
        } else {
            self.pending = Some((t, body));
        }
    }

    /// Releases the pending body once its window has passed at `now`.
    pub fn poll(&mut self, now: SourceTime, out: &mut Vec<(SourceTime, DeskBody)>) {
        let Some((t, body)) = self.pending else {
            return;
        };
        let Some(class) = Mergeable::of(&body) else {
            return;
        };
        if self
            .last(class)
            .is_none_or(|last| now.since(last) >= class.window_ns())
        {
            self.pending = None;
            self.emit(t, body, class, out);
        }
    }

    /// Releases the pending body now (before a discrete event, or when the
    /// stream leaves a target).
    pub fn flush(&mut self, out: &mut Vec<(SourceTime, DeskBody)>) {
        if let Some((t, body)) = self.pending.take() {
            if let Some(class) = Mergeable::of(&body) {
                self.emit(t, body, class, out);
            }
        }
    }

    /// When [`Coalescer::poll`] next has something to release.
    pub fn deadline(&self) -> Option<SourceTime> {
        let (t, body) = self.pending?;
        let class = Mergeable::of(&body)?;
        let at = self.last(class).map_or(t, |last| {
            SourceTime(last.0.saturating_add(class.window_ns()))
        });
        Some(at)
    }

    /// Drops whatever is pending (the stream was reset).
    pub fn clear(&mut self) {
        self.pending = None;
    }

    fn last(&self, class: Mergeable) -> Option<SourceTime> {
        match class {
            Mergeable::Motion => self.last_motion,
            _ => self.last_scroll,
        }
    }

    fn emit(
        &mut self,
        t: SourceTime,
        body: DeskBody,
        class: Mergeable,
        out: &mut Vec<(SourceTime, DeskBody)>,
    ) {
        match class {
            Mergeable::Motion => self.last_motion = Some(t),
            _ => self.last_scroll = Some(t),
        }
        out.push((t, body));
    }
}

/// Merges adjacent mergeable events in place, oldest first; each merged
/// event keeps the later sequence and time.
fn compact(items: &mut VecDeque<DeskEvent>) {
    let mut kept: VecDeque<DeskEvent> = VecDeque::with_capacity(items.len());
    for event in items.drain(..) {
        if let Some(last) = kept.back_mut() {
            if same_stream(last, &event) && merge(&mut last.body, &event.body) {
                last.sequence = event.sequence;
                last.t_source = event.t_source;
                continue;
            }
        }
        kept.push_back(event);
    }
    *items = kept;
}

fn same_stream(a: &DeskEvent, b: &DeskEvent) -> bool {
    a.epoch == b.epoch && a.generation == b.generation
}

/// What happened to an event pushed into a bounded queue (R32).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enqueued {
    /// Queued as is.
    Queued,
    /// Merged into a queued event of the same kind.
    Merged,
    /// A motion, mid-gesture scroll or keepalive that did not fit was
    /// dropped; the next motion carries an absolute position again.
    Dropped,
    /// A release took the place of a queued motion or mid-gesture scroll.
    Replaced,
    /// A discrete event did not fit: the queue was emptied and the stream
    /// must be reset with `ReleaseAll` (source: on the control path, return
    /// the cursor home and report "peer cannot keep up"; target:
    /// `release_all` and count it).
    Reset,
}

/// One event waiting for the peer, with its encoded size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outbound {
    pub event: DeskEvent,
    pub encoded_len: usize,
}

/// The source's bounded input buffer towards one peer (R32): at most 256
/// events or 256 KiB. Motion is coalesced first; a discrete event that still
/// does not fit resets the stream. `ReleaseAll` travels on the control path,
/// which holds at most one pending per stream and target, so it is bounded
/// too ([`OutboundQueue::take_release_all`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutboundQueue {
    items: VecDeque<Outbound>,
    bytes: usize,
    release_all_pending: bool,
    dropped: u64,
    resets: u64,
}

impl OutboundQueue {
    pub fn new() -> OutboundQueue {
        OutboundQueue::default()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Motion, mid-gesture scroll and keepalives dropped for want of room.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn resets(&self) -> u64 {
        self.resets
    }

    pub fn push(&mut self, event: DeskEvent, encoded_len: usize) -> Enqueued {
        if self.fits(encoded_len) {
            self.enqueue(event, encoded_len);
            return Enqueued::Queued;
        }
        if let Some(last) = self.items.back_mut() {
            if same_stream(&last.event, &event) && merge(&mut last.event.body, &event.body) {
                last.event.sequence = event.sequence;
                last.event.t_source = event.t_source;
                return Enqueued::Merged;
            }
        }
        self.compact();
        if self.fits(encoded_len) {
            self.enqueue(event, encoded_len);
            return Enqueued::Queued;
        }
        if Mergeable::of(&event.body).is_some() || event.body == DeskBody::Held {
            // The next motion carries an absolute position again; a keepalive
            // is redundant while input is queued.
            self.dropped = self.dropped.saturating_add(1);
            return Enqueued::Dropped;
        }
        self.items.clear();
        self.bytes = 0;
        self.release_all_pending = true;
        self.resets = self.resets.saturating_add(1);
        Enqueued::Reset
    }

    pub fn pop(&mut self) -> Option<Outbound> {
        let item = self.items.pop_front()?;
        self.bytes = self.bytes.saturating_sub(item.encoded_len);
        Some(item)
    }

    /// Takes the pending control-path `ReleaseAll`, if any.
    pub fn take_release_all(&mut self) -> bool {
        std::mem::take(&mut self.release_all_pending)
    }

    fn fits(&self, encoded_len: usize) -> bool {
        self.items.len() < MAX_PENDING_EVENTS
            && self.bytes.saturating_add(encoded_len) <= MAX_PENDING_BYTES
    }

    fn enqueue(&mut self, event: DeskEvent, encoded_len: usize) {
        self.bytes = self.bytes.saturating_add(encoded_len);
        self.items.push_back(Outbound { event, encoded_len });
    }

    /// Merges adjacent mergeable events; a merged event is about as large as
    /// the larger of its parts.
    fn compact(&mut self) {
        let mut kept: VecDeque<Outbound> = VecDeque::with_capacity(self.items.len());
        for item in self.items.drain(..) {
            if let Some(last) = kept.back_mut() {
                if same_stream(&last.event, &item.event)
                    && merge(&mut last.event.body, &item.event.body)
                {
                    last.event.sequence = item.event.sequence;
                    last.event.t_source = item.event.t_source;
                    last.encoded_len = last.encoded_len.max(item.encoded_len);
                    continue;
                }
            }
            kept.push_back(item);
        }
        self.bytes = kept
            .iter()
            .fold(0usize, |sum, o| sum.saturating_add(o.encoded_len));
        self.items = kept;
    }
}

/// The target's bounded buffer of one stream between PeerLink delivery and
/// the engine thread (R32): at most 256 events. When it is full, motion and
/// mid-gesture scroll are merged or dropped first; a release always fits;
/// a down that still does not fit resets the stream.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InboundQueue {
    items: VecDeque<DeskEvent>,
    dropped: u64,
    resets: u64,
}

impl InboundQueue {
    pub fn new() -> InboundQueue {
        InboundQueue::default()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn resets(&self) -> u64 {
        self.resets
    }

    pub fn pop(&mut self) -> Option<DeskEvent> {
        self.items.pop_front()
    }

    pub fn push(&mut self, event: DeskEvent) -> Enqueued {
        if self.items.len() < INBOUND_CAPACITY {
            self.items.push_back(event);
            return Enqueued::Queued;
        }
        if let Some(last) = self.items.back_mut() {
            if same_stream(last, &event) && merge(&mut last.body, &event.body) {
                last.sequence = event.sequence;
                last.t_source = event.t_source;
                return Enqueued::Merged;
            }
        }
        compact(&mut self.items);
        if self.items.len() < INBOUND_CAPACITY {
            self.items.push_back(event);
            return Enqueued::Queued;
        }
        if Mergeable::of(&event.body).is_some() || event.body == DeskBody::Held {
            // The next motion carries an absolute position; a keepalive is
            // redundant while the queue is full of input.
            self.dropped = self.dropped.saturating_add(1);
            return Enqueued::Dropped;
        }
        if event.body.is_release() {
            if let Some(i) = self
                .items
                .iter()
                .position(|queued| Mergeable::of(&queued.body).is_some())
            {
                self.items.remove(i);
                self.items.push_back(event);
                return Enqueued::Replaced;
            }
        }
        // A down (or a release with nothing to replace): `release_all`
        // releases everything, the queued input included.
        self.items.clear();
        self.resets = self.resets.saturating_add(1);
        Enqueued::Reset
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Button, Delta, DeskPoint, Epoch, KeyCode, KeyboardType, Locks, Modifiers};

    const MS: u64 = 1_000_000;

    fn motion(x: f64, dx: f64, dy: f64) -> DeskBody {
        DeskBody::Motion {
            at: DeskPoint { x, y: 0.0 },
            delta: Delta { dx, dy },
        }
    }

    fn scroll(phase: ScrollPhase, momentum: MomentumPhase, dy: f64) -> DeskBody {
        DeskBody::Scroll {
            at: DeskPoint::default(),
            continuous: true,
            lines: Delta { dx: 0.0, dy },
            pixels: Delta {
                dx: 0.0,
                dy: dy * 10.0,
            },
            phase,
            momentum,
        }
    }

    fn key(down: bool) -> DeskBody {
        DeskBody::Key {
            code: KeyCode::new(0x07, 0x04),
            down,
            repeat: false,
            mods: Modifiers::EMPTY,
            locks: Locks::default(),
            kbd: KeyboardType::default(),
        }
    }

    fn button(down: bool) -> DeskBody {
        DeskBody::Button {
            button: Button::Left,
            down,
            at: DeskPoint::default(),
        }
    }

    fn ev(sequence: u64, body: DeskBody) -> DeskEvent {
        DeskEvent {
            epoch: Epoch([1; 16]),
            generation: 1,
            sequence,
            t_source: SourceTime(sequence),
            body,
        }
    }

    #[test]
    fn token_bucket_allows_burst_then_rate() {
        let mut bucket = TokenBucket::new(100, 50);
        let passed = (0..200).filter(|_| bucket.try_take(0)).count();
        assert_eq!(passed, 50);
        // One more every 10 ms.
        assert!(!bucket.try_take(9 * MS));
        assert!(bucket.try_take(10 * MS));
        assert!(!bucket.try_take(10 * MS));
        // Over a long run the average holds: 100 per second.
        let mut steady = TokenBucket::new(100, 50);
        let passed = (0..10_000u64).filter(|i| steady.try_take(i * MS)).count();
        assert!((1_000..=1_050).contains(&passed), "{passed}");
        assert!(TokenBucket::new(500, 100).try_take(u64::MAX));
    }

    /// R31 numbers per class, and releases are never limited.
    #[test]
    fn target_limits_per_class() {
        let mut limiter = TargetLimiter::new();
        let count = |limiter: &mut TargetLimiter, body: DeskBody| {
            (0..1_000).filter(|_| limiter.admit(&body, 0)).count()
        };
        assert_eq!(count(&mut limiter, motion(0.0, 1.0, 0.0)), 100);
        assert_eq!(
            count(
                &mut limiter,
                scroll(ScrollPhase::Changed, MomentumPhase::None, 1.0)
            ),
            50
        );
        for mixed in [
            scroll(ScrollPhase::Began, MomentumPhase::End, 1.0),
            scroll(ScrollPhase::Cancelled, MomentumPhase::Begin, 1.0),
        ] {
            assert_eq!(
                count(&mut limiter, mixed),
                0,
                "a scroll that also begins something is not a release: {mixed:?}"
            );
        }
        assert_eq!(count(&mut limiter, key(true)), 50);
        assert_eq!(
            count(&mut limiter, button(true)),
            0,
            "buttons share the down bucket"
        );
        assert_eq!(
            count(
                &mut limiter,
                DeskBody::Lock {
                    locks: Locks { caps: true }
                }
            ),
            5
        );
        for release in [
            key(false),
            button(false),
            scroll(ScrollPhase::Ended, MomentumPhase::None, 0.0),
            scroll(ScrollPhase::Cancelled, MomentumPhase::None, 0.0),
            scroll(ScrollPhase::None, MomentumPhase::End, 0.0),
            DeskBody::ReleaseAll,
            DeskBody::Held,
        ] {
            assert_eq!(count(&mut limiter, release), 1_000, "{release:?}");
        }
        assert_eq!(limiter.limited(RateClass::Motion), 900);
        assert_eq!(limiter.limited(RateClass::Scroll), 2_950);
        assert_eq!(limiter.limited(RateClass::Down), 1_950);
        assert_eq!(limiter.limited(RateClass::Lock), 995);
    }

    /// R139 item 11 (source side): motion coalescing preserves the sum of
    /// deltas, keeps the latest position, and sends at most once per 4 ms.
    #[test]
    fn motion_coalescing_preserves_deltas() {
        let mut c = Coalescer::new();
        let mut out = Vec::new();
        let (mut sum_dx, mut sum_dy) = (0.0, 0.0);
        // 1,000 motions 0.5 ms apart with uneven deltas.
        for i in 0..1_000u64 {
            let (dx, dy) = ((i % 7) as f64 - 3.0, (i % 5) as f64 * 0.25);
            sum_dx += dx;
            sum_dy += dy;
            c.push(SourceTime(i * MS / 2), motion(i as f64, dx, dy), &mut out);
            c.poll(SourceTime(i * MS / 2), &mut out);
        }
        c.flush(&mut out);
        let got_dx: f64 = out
            .iter()
            .map(|(_, b)| match b {
                DeskBody::Motion { delta, .. } => delta.dx,
                _ => unreachable!(),
            })
            .sum();
        let got_dy: f64 = out
            .iter()
            .map(|(_, b)| match b {
                DeskBody::Motion { delta, .. } => delta.dy,
                _ => unreachable!(),
            })
            .sum();
        assert!((got_dx - sum_dx).abs() < 1e-9 && (got_dy - sum_dy).abs() < 1e-9);
        // 500 ms of input: about 125 sends, never two within 4 ms but for
        // the final flush.
        assert!(out.len() <= 127, "{}", out.len());
        for pair in out[..out.len() - 1].windows(2) {
            assert!(pair[1].0.since(pair[0].0) >= MOTION_WINDOW_NS);
        }
        assert_eq!(out.last().map(|(_, b)| b.at().unwrap().x), Some(999.0));
    }

    /// R30: keys, buttons, locks and phase boundaries are never coalesced,
    /// flush what is pending first, and keep their order.
    #[test]
    fn discrete_events_are_never_coalesced() {
        let mut c = Coalescer::new();
        let mut out = Vec::new();
        c.push(SourceTime(0), motion(0.0, 1.0, 0.0), &mut out);
        c.push(SourceTime(MS), motion(1.0, 1.0, 0.0), &mut out);
        assert_eq!(out.len(), 1, "the second motion waits for its window");
        c.push(SourceTime(MS + 1), key(true), &mut out);
        c.push(SourceTime(MS + 2), key(true), &mut out);
        assert_eq!(out.len(), 4);
        assert!(matches!(out[1].1, DeskBody::Motion { .. }));
        assert_eq!(out[2].1, key(true));
        // Scroll mid-gesture merges within 8 ms; its boundaries do not.
        let mut out = Vec::new();
        let mut c = Coalescer::new();
        c.push(
            SourceTime(0),
            scroll(ScrollPhase::Began, MomentumPhase::None, 1.0),
            &mut out,
        );
        for i in 1..=4 {
            c.push(
                SourceTime(i * MS),
                scroll(ScrollPhase::Changed, MomentumPhase::None, 1.0),
                &mut out,
            );
        }
        assert_eq!(out.len(), 2, "first Changed leaves, the rest wait");
        assert_eq!(c.deadline(), Some(SourceTime(9 * MS)));
        c.push(
            SourceTime(5 * MS),
            scroll(ScrollPhase::Ended, MomentumPhase::None, 0.0),
            &mut out,
        );
        assert_eq!(out.len(), 4);
        let DeskBody::Scroll { lines, phase, .. } = out[2].1 else {
            panic!()
        };
        assert_eq!((lines.dy, phase), (3.0, ScrollPhase::Changed));
        let DeskBody::Scroll { phase, .. } = out[3].1 else {
            panic!()
        };
        assert_eq!(phase, ScrollPhase::Ended);
        // Changed scroll and momentum Continue never merge with each other.
        let mut a = scroll(ScrollPhase::Changed, MomentumPhase::None, 1.0);
        assert!(!merge(
            &mut a,
            &scroll(ScrollPhase::None, MomentumPhase::Continue, 1.0)
        ));
        assert!(!merge(&mut a, &motion(0.0, 1.0, 1.0)));
    }

    /// R32 outbound: motion is coalesced first; a discrete event that does
    /// not fit resets the stream with one pending `ReleaseAll`.
    #[test]
    fn outbound_queue_bounds() {
        let mut q = OutboundQueue::new();
        let mut seq = 0;
        let mut next = |body| {
            seq += 1;
            ev(seq, body)
        };
        for _ in 0..MAX_PENDING_EVENTS {
            assert_eq!(q.push(next(key(true)), 40), Enqueued::Queued);
        }
        // Full of keys: a motion cannot merge and is dropped, and so is a
        // keepalive; a key resets.
        assert_eq!(q.push(next(motion(0.0, 1.0, 0.0)), 40), Enqueued::Dropped);
        assert_eq!(q.push(next(DeskBody::Held), 40), Enqueued::Dropped);
        assert_eq!(q.dropped(), 2);
        assert_eq!(q.push(next(key(false)), 40), Enqueued::Reset);
        assert!(q.is_empty() && q.bytes() == 0);
        assert!(q.take_release_all());
        assert!(!q.take_release_all(), "at most one pending ReleaseAll");

        // Interleaved motion is compacted to make room for a key.
        let mut q = OutboundQueue::new();
        for i in 0..MAX_PENDING_EVENTS {
            let body = if i % 4 == 0 {
                key(true)
            } else {
                motion(i as f64, 1.0, 0.0)
            };
            assert_eq!(q.push(next(body), 40), Enqueued::Queued);
        }
        let before: f64 = q
            .items
            .iter()
            .filter_map(|o| match o.event.body {
                DeskBody::Motion { delta, .. } => Some(delta.dx),
                _ => None,
            })
            .sum();
        assert_eq!(q.push(next(key(false)), 40), Enqueued::Queued);
        assert_eq!(q.len(), 129);
        let after: f64 = q
            .items
            .iter()
            .filter_map(|o| match o.event.body {
                DeskBody::Motion { delta, .. } => Some(delta.dx),
                _ => None,
            })
            .sum();
        assert_eq!(before, after);
        assert!(
            q.items
                .iter()
                .zip(q.items.iter().skip(1))
                .all(|(a, b)| a.event.sequence < b.event.sequence)
        );
        // A trailing motion merges into a trailing motion when full by bytes.
        let mut q = OutboundQueue::new();
        assert_eq!(
            q.push(next(motion(0.0, 1.0, 0.0)), MAX_PENDING_BYTES),
            Enqueued::Queued
        );
        assert_eq!(q.push(next(motion(5.0, 2.0, 0.0)), 64), Enqueued::Merged);
        let merged = q.pop().unwrap().event;
        assert_eq!(merged.body, motion(5.0, 3.0, 0.0));
        assert_eq!(merged.sequence, seq);
    }

    /// R32 inbound: motion is merged or dropped first, a release always
    /// fits, a down that cannot be queued resets the stream.
    #[test]
    fn inbound_queue_bounds() {
        let mut seq = 0;
        let mut next = |body| {
            seq += 1;
            ev(seq, body)
        };
        let mut q = InboundQueue::new();
        for i in 0..INBOUND_CAPACITY {
            let body = if i % 2 == 0 {
                key(true)
            } else {
                motion(i as f64, 1.0, 0.0)
            };
            q.push(next(body));
        }
        // Full: a motion after a motion merges into it.
        assert_eq!(q.push(next(motion(1_000.0, 1.0, 0.0))), Enqueued::Merged);
        // A release replaces the oldest queued motion.
        assert_eq!(q.push(next(key(false))), Enqueued::Replaced);
        assert_eq!(q.len(), INBOUND_CAPACITY);
        assert_eq!(q.items.back().unwrap().body, key(false));
        // A keepalive is dropped, a down resets.
        assert_eq!(q.push(next(DeskBody::Held)), Enqueued::Dropped);
        // Nothing mergeable is adjacent: the key down cannot fit.
        assert_eq!(q.push(next(key(true))), Enqueued::Reset);
        assert!(q.is_empty());
        assert_eq!(q.resets(), 1);

        // A queue of only discrete events: a release resets rather than
        // being lost, and release_all covers it.
        let mut q = InboundQueue::new();
        for _ in 0..INBOUND_CAPACITY {
            q.push(next(button(true)));
        }
        assert_eq!(q.push(next(button(false))), Enqueued::Reset);
        // Runs of motion are compacted to admit a down.
        let mut q = InboundQueue::new();
        for i in 0..INBOUND_CAPACITY {
            let body = if i < 200 {
                motion(i as f64, 1.0, 0.0)
            } else {
                key(true)
            };
            q.push(next(body));
        }
        assert_eq!(q.push(next(button(true))), Enqueued::Queued);
        assert_eq!(q.len(), 58);
        let DeskBody::Motion { delta, .. } = q.pop().unwrap().body else {
            panic!()
        };
        assert_eq!(delta.dx, 200.0);
    }
}
