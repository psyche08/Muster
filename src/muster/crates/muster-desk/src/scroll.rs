//! Scroll gestures, phases and direction (docs/DESK_INPUT_SPEC.md
//! R126–R128).
//!
//! Captured scroll events keep their unit, line and point deltas, gesture
//! phase and momentum phase, and trackpad momentum is forwarded as the
//! source's system generated it; the target never generates momentum
//! (R126). A gesture, including its momentum, is bound to the target on
//! which it began (R127).

use muster_core::DeviceId;

use crate::event::{Delta, DeskBody, DeskPoint, MomentumPhase, ScrollPhase};
use crate::shim::ScrollPost;

/// What the source does with one scroll event (R127).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollRoute {
    /// Send it to the stream's current target.
    Forward,
    /// It belongs to a gesture that began on a target the stream has left.
    Drop,
}

/// The event that ends a gesture on the target the stream left (R127).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollClose {
    pub target: DeviceId,
    /// The `Scroll` body: phase Cancelled for an open gesture, or momentum
    /// End for open momentum, with zero deltas at the stream's last point
    /// there.
    pub body: DeskBody,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Binding {
    target: DeviceId,
    continuous: bool,
    gesture_open: bool,
    momentum_open: bool,
    /// Some event of the gesture was sent to the target, rather than acting
    /// natively on the source (disposition `PASSED` at home).
    forwarded: bool,
    at: DeskPoint,
}

/// Binds each scroll gesture of one stream to the target on which it began
/// (R127). A gesture begins with phase Began or MayBegin; a scroll without
/// any phase (a wheel) is a gesture of its own. When the stream moves to
/// another target mid-gesture, the old target gets a Cancelled (or momentum
/// End) event and the rest of the gesture, its momentum included, is
/// dropped; the next gesture starts on the new target.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollBinder {
    bound: Option<Binding>,
    dropping: bool,
    dropped: u64,
}

impl ScrollBinder {
    /// Routes one scroll of the stream, which is on `target` at `at`.
    /// `forwarded` says whether the event will be sent to `target` (false
    /// when it already acted natively on the source).
    pub fn route(
        &mut self,
        target: &DeviceId,
        at: DeskPoint,
        continuous: bool,
        phase: ScrollPhase,
        momentum: MomentumPhase,
        forwarded: bool,
    ) -> ScrollRoute {
        if phase == ScrollPhase::None && momentum == MomentumPhase::None {
            // A wheel event stands alone and starts nothing.
            self.dropping = false;
            self.bound = None;
            return ScrollRoute::Forward;
        }
        if matches!(phase, ScrollPhase::Began | ScrollPhase::MayBegin) {
            self.dropping = false;
            self.bound = Some(Binding {
                target: *target,
                continuous,
                gesture_open: true,
                momentum_open: false,
                forwarded,
                at,
            });
            return ScrollRoute::Forward;
        }
        if self.dropping {
            self.dropped = self.dropped.saturating_add(1);
            return ScrollRoute::Drop;
        }
        // A continuation without a begin the engine saw (for example one
        // that began before the desk was armed) is bound where it is.
        let binding = self.bound.get_or_insert(Binding {
            target: *target,
            continuous,
            gesture_open: false,
            momentum_open: false,
            forwarded,
            at,
        });
        if binding.target != *target {
            self.dropped = self.dropped.saturating_add(1);
            return ScrollRoute::Drop;
        }
        binding.at = at;
        binding.forwarded |= forwarded;
        match phase {
            ScrollPhase::Changed => binding.gesture_open = true,
            ScrollPhase::Ended | ScrollPhase::Cancelled => binding.gesture_open = false,
            _ => {}
        }
        match momentum {
            MomentumPhase::Begin | MomentumPhase::Continue => binding.momentum_open = true,
            MomentumPhase::End => {
                binding.momentum_open = false;
                self.bound = None;
            }
            MomentumPhase::None => {}
        }
        ScrollRoute::Forward
    }

    /// The stream is moving to `new_target`. If a gesture is bound to
    /// another target, the rest of it is dropped from now on, and if it is
    /// still open there and was sent there, the event that ends it there is
    /// returned (R127).
    pub fn leave(&mut self, new_target: &DeviceId) -> Option<ScrollClose> {
        let binding = self.bound?;
        if binding.target == *new_target {
            return None;
        }
        self.bound = None;
        self.dropping = true;
        if !binding.forwarded || !(binding.gesture_open || binding.momentum_open) {
            return None;
        }
        let (phase, momentum) = if binding.gesture_open {
            (ScrollPhase::Cancelled, MomentumPhase::None)
        } else {
            (ScrollPhase::None, MomentumPhase::End)
        };
        Some(ScrollClose {
            target: binding.target,
            body: DeskBody::Scroll {
                at: binding.at,
                continuous: binding.continuous,
                lines: Delta::ZERO,
                pixels: Delta::ZERO,
                phase,
                momentum,
            },
        })
    }

    /// Forgets every gesture (the stream was released).
    pub fn reset(&mut self) {
        self.bound = None;
        self.dropping = false;
    }

    /// Scroll events dropped because their gesture belongs to a target the
    /// stream left.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

/// Scroll direction on the target (R128, OPEN-8): deltas leave the source
/// after the source's natural-scrolling setting was applied. If device
/// acceptance D11 shows macOS applies the target's setting again to posted
/// events, the target engine inverts the deltas so the source user's
/// direction wins.
pub fn compensate(scroll: &mut ScrollPost, invert: bool) {
    if invert {
        scroll.lines = Delta {
            dx: -scroll.lines.dx,
            dy: -scroll.lines.dy,
        };
        scroll.pixels = Delta {
            dx: -scroll.pixels.dx,
            dy: -scroll.pixels.dy,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: DeviceId = DeviceId([1; 32]);
    const B: DeviceId = DeviceId([2; 32]);
    const C: DeviceId = DeviceId([3; 32]);

    fn p(x: f64) -> DeskPoint {
        DeskPoint { x, y: 50.0 }
    }

    /// R139 item 13: a target change mid-gesture sends Cancelled (or
    /// momentum End) to the old target at the last point there and drops
    /// the rest; a new gesture starts on the new target.
    #[test]
    fn scroll_gesture_bound_to_target() {
        use MomentumPhase as M;
        use ScrollPhase as S;
        let mut binder = ScrollBinder::default();
        let fwd = ScrollRoute::Forward;
        assert_eq!(
            binder.route(&B, p(150.0), true, S::Began, M::None, true),
            fwd
        );
        assert_eq!(
            binder.route(&B, p(160.0), true, S::Changed, M::None, true),
            fwd
        );
        let close = binder.leave(&C).unwrap();
        assert_eq!(close.target, B);
        assert_eq!(
            close.body,
            DeskBody::Scroll {
                at: p(160.0),
                continuous: true,
                lines: Delta::ZERO,
                pixels: Delta::ZERO,
                phase: S::Cancelled,
                momentum: M::None,
            }
        );
        let drop = ScrollRoute::Drop;
        assert_eq!(
            binder.route(&C, p(250.0), true, S::Changed, M::None, true),
            drop
        );
        assert_eq!(
            binder.route(&C, p(250.0), true, S::Ended, M::None, true),
            drop
        );
        assert_eq!(
            binder.route(&C, p(250.0), true, S::None, M::Begin, true),
            drop
        );
        assert_eq!(
            binder.route(&C, p(250.0), true, S::None, M::End, true),
            drop
        );
        assert_eq!(binder.dropped(), 4);
        // A new gesture starts on the new target.
        assert_eq!(
            binder.route(&C, p(250.0), true, S::Began, M::None, true),
            fwd
        );
        assert_eq!(
            binder.route(&C, p(250.0), true, S::Ended, M::None, true),
            fwd
        );
        assert_eq!(
            binder.route(&C, p(251.0), true, S::None, M::Begin, true),
            fwd
        );
        assert_eq!(
            binder.route(&C, p(252.0), true, S::None, M::Continue, true),
            fwd
        );
        // Crossing during momentum ends the momentum on the old target.
        let close = binder.leave(&B).unwrap();
        assert_eq!(close.target, C);
        assert!(matches!(
            close.body,
            DeskBody::Scroll {
                phase: S::None,
                momentum: M::End,
                ..
            }
        ));
        assert_eq!(
            binder.route(&B, p(150.0), true, S::None, M::Continue, true),
            drop
        );
        // A wheel event is its own gesture and always goes where the
        // stream is.
        assert_eq!(
            binder.route(&B, p(150.0), false, S::None, M::None, true),
            fwd
        );
        assert_eq!(binder.leave(&C), None);
        assert_eq!(
            binder.route(&C, p(250.0), false, S::None, M::None, true),
            fwd
        );
        // A finished gesture leaves nothing to close.
        assert_eq!(
            binder.route(&C, p(250.0), true, S::Began, M::None, true),
            fwd
        );
        assert_eq!(
            binder.route(&C, p(250.0), true, S::Ended, M::None, true),
            fwd
        );
        assert_eq!(
            binder.route(&C, p(250.0), true, S::None, M::Begin, true),
            fwd
        );
        assert_eq!(binder.route(&C, p(250.0), true, S::None, M::End, true), fwd);
        assert_eq!(binder.leave(&B), None);
        // A gesture that acted natively at home sends nothing on leaving,
        // but its remaining events are dropped.
        assert_eq!(
            binder.route(&A, p(50.0), true, S::Began, M::None, false),
            fwd
        );
        assert_eq!(binder.leave(&B), None);
        assert_eq!(
            binder.route(&B, p(150.0), true, S::Changed, M::None, true),
            drop
        );
        binder.reset();
        assert_eq!(
            binder.route(&B, p(150.0), true, S::Changed, M::None, true),
            fwd
        );
    }

    /// R128: compensation inverts both line and point deltas, and only when
    /// asked to.
    #[test]
    fn natural_scrolling_compensation() {
        let original = ScrollPost {
            continuous: true,
            lines: Delta { dx: 1.0, dy: -2.0 },
            pixels: Delta {
                dx: 10.0,
                dy: -20.0,
            },
            phase: ScrollPhase::Changed,
            momentum: MomentumPhase::None,
        };
        let mut kept = original;
        compensate(&mut kept, false);
        assert_eq!(kept, original);
        let mut inverted = original;
        compensate(&mut inverted, true);
        assert_eq!(inverted.lines, Delta { dx: -1.0, dy: 2.0 });
        assert_eq!(
            inverted.pixels,
            Delta {
                dx: -10.0,
                dy: 20.0
            }
        );
    }
}
