//! Reading again after a delivering action that has no provider receipt
//! (ADR 0414).
//!
//! A send is confirmed by the provider's own record, but Stop and an
//! approval press have none: an `AXPress` can succeed and do nothing, as
//! it does on several web controls (ADR 0343), or apply on a later turn of
//! the app's run loop. After such a press the bound view is read again
//! every [`INTERVAL`] for at most [`BUDGET`], and the effect the action
//! should have is looked for. Nothing here presses again: a view that read
//! completely and did not change is reported as a suspected no-op whose
//! outcome is unknown, and a view that never read completely leaves the
//! press unjudged.
//!
//! The rule follows the re-observation Orca performs after an action
//! (ADR 0414), with Muster's own captures and a longer budget. No Orca
//! code is copied.
use std::time::Duration;

/// How often the view is read again.
pub const INTERVAL: Duration = Duration::from_millis(200);
/// How long after the press the effect may take to show.
pub const BUDGET: Duration = Duration::from_secs(2);

/// The effect the action should have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    /// Stop was pressed: the running turn's Stop control goes away.
    StopGone,
    /// An approval option was pressed: the card goes away or offers
    /// other options.
    CardResolved,
}

/// One read of the bound view, as far as a settle judges it. Facts only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// The read reached its end. An incomplete read proves nothing.
    pub complete: bool,
    /// Exactly one enabled Stop is the composer's button.
    pub stop_shown: bool,
    /// A fingerprint of the pending card and its options, if one shows.
    pub card: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    StopGone,
    CardGone,
    CardChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The effect showed.
    Changed(Change),
    /// The budget passed, and at least one complete read came after the
    /// press, none of them showing the effect.
    SuspectedNoop,
    /// No read can judge the press: the view before it did not show what
    /// the effect would remove, or no read after it was complete. The
    /// action keeps its old result.
    Unjudged,
}

impl Outcome {
    /// The name in trace lines.
    pub fn name(self) -> &'static str {
        match self {
            Self::Changed(Change::StopGone) => "stop_gone",
            Self::Changed(Change::CardGone) => "card_gone",
            Self::Changed(Change::CardChanged) => "card_changed",
            Self::SuspectedNoop => "suspected_noop",
            Self::Unjudged => "unjudged",
        }
    }
}

/// What the caller does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Wait this long, read the view, and call [`Settle::observe`].
    Read(Duration),
    Done(Outcome),
}

/// One settle after one press.
#[derive(Clone, Copy, Debug)]
pub struct Settle {
    expect: Expect,
    before: Look,
    /// A complete read came after the press.
    seen: bool,
}

impl Settle {
    /// A settle for a press made when the view read as `before`.
    pub fn new(expect: Expect, before: Look) -> Self {
        Self {
            expect,
            before,
            seen: false,
        }
    }

    /// The first step after the press: read after one interval, or stop
    /// at once when `before` cannot be judged against.
    pub fn start(&self) -> Next {
        let judged = self.before.complete
            && match self.expect {
                Expect::StopGone => self.before.stop_shown,
                Expect::CardResolved => self.before.card.is_some(),
            };
        if judged {
            Next::Read(INTERVAL)
        } else {
            Next::Done(Outcome::Unjudged)
        }
    }

    /// The step after a read `look` taken `elapsed` after the press.
    pub fn observe(&mut self, elapsed: Duration, look: Look) -> Next {
        if let Some(change) = self.change(look) {
            return Next::Done(Outcome::Changed(change));
        }
        self.seen |= look.complete;
        match BUDGET.checked_sub(elapsed) {
            Some(left) if !left.is_zero() => Next::Read(INTERVAL.min(left)),
            _ if self.seen => Next::Done(Outcome::SuspectedNoop),
            _ => Next::Done(Outcome::Unjudged),
        }
    }

    fn change(&self, look: Look) -> Option<Change> {
        if !look.complete {
            return None;
        }
        match self.expect {
            Expect::StopGone => (!look.stop_shown).then_some(Change::StopGone),
            Expect::CardResolved => match look.card {
                None => Some(Change::CardGone),
                Some(card) if Some(card) != self.before.card => Some(Change::CardChanged),
                Some(_) => None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNING: Look = Look {
        complete: true,
        stop_shown: true,
        card: None,
    };
    const IDLE: Look = Look {
        complete: true,
        stop_shown: false,
        card: None,
    };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn stop_that_went_away_is_a_change() {
        let mut settle = Settle::new(Expect::StopGone, RUNNING);
        assert_eq!(settle.start(), Next::Read(INTERVAL));
        assert_eq!(settle.observe(ms(200), RUNNING), Next::Read(INTERVAL));
        assert_eq!(
            settle.observe(ms(400), IDLE),
            Next::Done(Outcome::Changed(Change::StopGone))
        );
    }

    #[test]
    fn an_unchanged_view_after_the_budget_is_a_suspected_no_op() {
        let mut settle = Settle::new(Expect::StopGone, RUNNING);
        assert_eq!(settle.observe(ms(1900), RUNNING), Next::Read(ms(100)));
        assert_eq!(
            settle.observe(BUDGET, RUNNING),
            Next::Done(Outcome::SuspectedNoop)
        );
        assert_eq!(
            settle.observe(ms(2600), RUNNING),
            Next::Done(Outcome::SuspectedNoop)
        );
    }

    #[test]
    fn an_incomplete_read_proves_nothing() {
        let mut settle = Settle::new(Expect::StopGone, RUNNING);
        let partial = Look {
            complete: false,
            ..IDLE
        };
        assert_eq!(settle.observe(ms(200), partial), Next::Read(INTERVAL));
        assert_eq!(
            settle.observe(BUDGET, partial),
            Next::Done(Outcome::Unjudged)
        );

        let mut settle = Settle::new(Expect::StopGone, RUNNING);
        assert_eq!(settle.observe(ms(200), RUNNING), Next::Read(INTERVAL));
        assert_eq!(
            settle.observe(BUDGET, partial),
            Next::Done(Outcome::SuspectedNoop)
        );
    }

    #[test]
    fn a_view_that_never_showed_the_effect_cannot_be_judged() {
        assert_eq!(
            Settle::new(Expect::StopGone, IDLE).start(),
            Next::Done(Outcome::Unjudged)
        );
        let partial = Look {
            complete: false,
            ..RUNNING
        };
        assert_eq!(
            Settle::new(Expect::StopGone, partial).start(),
            Next::Done(Outcome::Unjudged)
        );
        assert_eq!(
            Settle::new(Expect::CardResolved, IDLE).start(),
            Next::Done(Outcome::Unjudged)
        );
    }

    #[test]
    fn a_card_that_left_or_offers_other_options_is_resolved() {
        let card = |id| Look {
            card: Some(id),
            ..IDLE
        };
        let mut settle = Settle::new(Expect::CardResolved, card(7));
        assert_eq!(settle.start(), Next::Read(INTERVAL));
        assert_eq!(settle.observe(ms(200), card(7)), Next::Read(INTERVAL));
        assert_eq!(
            settle.observe(ms(400), card(8)),
            Next::Done(Outcome::Changed(Change::CardChanged))
        );
        assert_eq!(
            settle.observe(ms(400), IDLE),
            Next::Done(Outcome::Changed(Change::CardGone))
        );
        assert_eq!(
            settle.observe(BUDGET, card(7)),
            Next::Done(Outcome::SuspectedNoop)
        );
    }

    #[test]
    fn the_last_read_is_taken_at_the_budget() {
        let mut settle = Settle::new(Expect::StopGone, RUNNING);
        let mut elapsed = Duration::ZERO;
        let mut reads = 0;
        let mut next = settle.start();
        while let Next::Read(wait) = next {
            elapsed += wait;
            reads += 1;
            next = settle.observe(elapsed, RUNNING);
        }
        assert_eq!(next, Next::Done(Outcome::SuspectedNoop));
        assert_eq!(elapsed, BUDGET);
        assert_eq!(reads, 10);
    }
}
