//! Click counting on the target (docs/DESK_INPUT_SPEC.md R118, R77).
//!
//! Click counts are not carried on the wire (R16): the target engine
//! computes `click_state` for every injected button down from the source's
//! capture times, which are free of network jitter, its own double-click
//! interval, and a 5-point radius. The source's own `click_state` field is
//! informational only.

use crate::event::{Button, LocalPoint, SourceTime};
use crate::shim::Shim;

/// Two downs of one button closer than this many points may count as one
/// multi-click (Muster's choice; macOS publishes no distance, R118).
pub const CLICK_RADIUS: f64 = 5.0;
/// The interval used when the system's is unreadable or out of range (R77).
pub const DEFAULT_DOUBLE_CLICK_MS: u32 = 500;
/// The double-click interval is re-read at most this often (R77).
pub const DOUBLE_CLICK_CACHE_NS: u64 = 5_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
struct LastDown {
    button: Button,
    t: SourceTime,
    at: LocalPoint,
    count: u8,
}

/// The click count of one stream on one target (R118).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClickCounter {
    last: Option<LastDown>,
    /// The count each button's latest down carried, for its up and drags.
    counts: [u8; 32],
}

impl ClickCounter {
    /// The count for a button down at `t` (source capture time) and `at`
    /// (target-local point). Within `interval_ns` of the previous down of
    /// the same button and within [`CLICK_RADIUS`], the count increments
    /// (saturating at 255); otherwise it is 1. A down of another button
    /// starts over.
    pub fn down(&mut self, button: Button, t: SourceTime, at: LocalPoint, interval_ns: u64) -> u8 {
        let count = match self.last {
            Some(last)
                if last.button == button
                    && t >= last.t
                    && t.since(last.t) <= interval_ns
                    && (at.x - last.at.x).hypot(at.y - last.at.y) <= CLICK_RADIUS =>
            {
                last.count.saturating_add(1)
            }
            _ => 1,
        };
        self.last = Some(LastDown {
            button,
            t,
            at,
            count,
        });
        if let Some(slot) = self.counts.get_mut(usize::from(button.number())) {
            *slot = count;
        }
        count
    }

    /// The count of the button's latest down, carried by its up and by
    /// drags while it is held (R118); 1 if no down was seen.
    pub fn count(&self, button: Button) -> u8 {
        self.counts
            .get(usize::from(button.number()))
            .copied()
            .unwrap_or(0)
            .max(1)
    }

    /// The stream changed target or a `ReleaseAll` happened (R118).
    pub fn reset(&mut self) {
        *self = ClickCounter::default();
    }
}

/// The target's double-click interval (R77), read from the shim on the
/// engine thread and cached for 5 s. A value outside 100..=5000 ms, or a
/// failed read, counts as 500 ms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DoubleClickInterval {
    value_ms: u32,
    read_at_ns: Option<u64>,
}

impl DoubleClickInterval {
    /// The interval in nanoseconds at `now_ns` (this Mac's monotonic time).
    pub fn get<S: Shim + ?Sized>(&mut self, shim: &mut S, now_ns: u64) -> u64 {
        let fresh = self
            .read_at_ns
            .is_some_and(|t| now_ns.saturating_sub(t) < DOUBLE_CLICK_CACHE_NS);
        if !fresh {
            self.value_ms = match shim.double_click_interval_ms() {
                Ok(ms) if (100..=5000).contains(&ms) => ms,
                _ => DEFAULT_DOUBLE_CLICK_MS,
            };
            self.read_at_ns = Some(now_ns);
        }
        u64::from(self.value_ms) * 1_000_000
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shim::fake::FakeShim;

    const MS: u64 = 1_000_000;

    fn p(x: f64, y: f64) -> LocalPoint {
        LocalPoint { x, y }
    }

    /// R139 item 12: double and triple clicks within interval and radius;
    /// jitter on arrival does not matter because only source times are
    /// used; another button, a target change and `ReleaseAll` reset; ups and
    /// drags carry the down's count.
    #[test]
    fn click_count_from_source_times() {
        let interval = 500 * MS;
        let mut clicks = ClickCounter::default();
        assert_eq!(
            clicks.down(Button::Left, SourceTime(0), p(10.0, 10.0), interval),
            1
        );
        assert_eq!(clicks.count(Button::Left), 1);
        // Source times 200 ms apart, whatever the arrival times were.
        assert_eq!(
            clicks.down(Button::Left, SourceTime(200 * MS), p(12.0, 13.0), interval),
            2
        );
        assert_eq!(clicks.count(Button::Left), 2);
        assert_eq!(
            clicks.down(Button::Left, SourceTime(650 * MS), p(13.0, 13.0), interval),
            3
        );
        // Too late.
        assert_eq!(
            clicks.down(
                Button::Left,
                SourceTime(1_151 * MS),
                p(13.0, 13.0),
                interval
            ),
            1
        );
        // Exactly at the interval and the radius still counts.
        assert_eq!(
            clicks.down(
                Button::Left,
                SourceTime(1_651 * MS),
                p(16.0, 17.0),
                interval
            ),
            2
        );
        // Too far.
        assert_eq!(
            clicks.down(
                Button::Left,
                SourceTime(1_700 * MS),
                p(30.0, 17.0),
                interval
            ),
            1
        );
        // Another button resets, and so does the first one after it.
        assert_eq!(
            clicks.down(
                Button::Right,
                SourceTime(1_750 * MS),
                p(30.0, 17.0),
                interval
            ),
            1
        );
        assert_eq!(
            clicks.down(
                Button::Left,
                SourceTime(1_800 * MS),
                p(30.0, 17.0),
                interval
            ),
            1
        );
        assert_eq!(
            clicks.down(
                Button::Left,
                SourceTime(1_900 * MS),
                p(30.0, 17.0),
                interval
            ),
            2
        );
        // A target change or ReleaseAll.
        clicks.reset();
        assert_eq!(clicks.count(Button::Left), 1);
        assert_eq!(
            clicks.down(
                Button::Left,
                SourceTime(2_000 * MS),
                p(30.0, 17.0),
                interval
            ),
            1
        );
        // Saturation.
        let mut many = ClickCounter::default();
        for i in 0..300u64 {
            many.down(Button::Left, SourceTime(i * MS), p(0.0, 0.0), interval);
        }
        assert_eq!(many.count(Button::Left), 255);
    }

    /// R77: cached for 5 s; out-of-range values become 500 ms.
    #[test]
    fn double_click_interval_is_cached_and_sanitized() {
        let mut shim = FakeShim {
            double_click_ms: 300,
            ..FakeShim::default()
        };
        let mut interval = DoubleClickInterval::default();
        assert_eq!(interval.get(&mut shim, 0), 300 * MS);
        shim.double_click_ms = 9_000;
        assert_eq!(interval.get(&mut shim, DOUBLE_CLICK_CACHE_NS - 1), 300 * MS);
        assert_eq!(interval.get(&mut shim, DOUBLE_CLICK_CACHE_NS), 500 * MS);
        shim.double_click_ms = 50;
        assert_eq!(interval.get(&mut shim, 3 * DOUBLE_CLICK_CACHE_NS), 500 * MS);
    }
}
