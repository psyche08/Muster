//! One Accessibility port per target process (archived ADR 0343 D1).
//!
//! A target app answers Accessibility requests on its main thread, one at a
//! time. Two walks of the same app therefore never ran in parallel; they
//! interleaved request by request, each spending its node and time budget
//! while waiting on the other, and a background observation could make a
//! user's send run out of time. The gate orders the walks instead: one walk
//! at a time per process, the most urgent first, and a background walk
//! steps aside between two nodes when an operation arrives.
//!
//! The gate only orders. A wait that outlasts its limit ends and the walk
//! proceeds as it did before the gate existed, so it can delay a walk but
//! never refuse one.
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// How urgent a walk is, most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    /// A client is waiting on the result: send, navigate, respond.
    Operation,
    /// Re-reading what an operation or a client's request depends on.
    Refresh,
    /// The periodic look at a session that is already attached.
    Observation,
    /// Looking for sessions nobody asked about yet.
    Discovery,
}

impl Priority {
    const COUNT: usize = 4;

    /// How long a walk waits for its first turn before it proceeds without
    /// the gate. A walk is bounded to a few seconds, so a longer wait means
    /// the holder is stuck in the target app, where waiting helps nobody.
    pub fn wait_limit(self) -> Duration {
        match self {
            Self::Operation | Self::Refresh => Duration::from_secs(2),
            Self::Observation | Self::Discovery => Duration::from_secs(4),
        }
    }
}

/// How long a walk that stepped aside waits to resume before it continues
/// without the gate.
pub const PAUSE_LIMIT: Duration = Duration::from_secs(2);

#[derive(Default)]
struct State {
    held: bool,
    waiting: [usize; Priority::COUNT],
}

impl State {
    fn more_urgent_waiting(&self, priority: Priority) -> bool {
        self.waiting[..priority as usize].iter().any(|n| *n > 0)
    }
}

/// Orders the walks of one target process.
#[derive(Default)]
pub struct Gate {
    state: Mutex<State>,
    changed: Condvar,
}

impl Gate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Waits for a turn: until no walk holds the gate and no more urgent
    /// walk is waiting. False when `limit` passed first; the caller then
    /// holds nothing and must not `release`.
    pub fn acquire(&self, priority: Priority, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let mut state = self.state.lock().unwrap();
        state.waiting[priority as usize] += 1;
        // A walk in progress learns of this waiter at its next checkpoint;
        // waiters less urgent than this one must re-check their turn.
        self.changed.notify_all();
        let acquired = loop {
            if !state.held && !state.more_urgent_waiting(priority) {
                break true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break false;
            }
            state = self.changed.wait_timeout(state, left).unwrap().0;
        };
        state.waiting[priority as usize] -= 1;
        state.held |= acquired;
        drop(state);
        // Leaving the queue can be what a less urgent waiter waits for.
        self.changed.notify_all();
        acquired
    }

    pub fn release(&self) {
        self.state.lock().unwrap().held = false;
        self.changed.notify_all();
    }

    /// Whether a more urgent walk is waiting for the holder's turn.
    pub fn contended(&self, priority: Priority) -> bool {
        self.state.lock().unwrap().more_urgent_waiting(priority)
    }

    /// For the holder, between two nodes: lets a more urgent walk run first
    /// and returns how long that took, which is not the walk's own time.
    /// The second value is whether the gate is still held; it is not when
    /// the wait to resume outlasted `PAUSE_LIMIT`.
    pub fn step_aside(&self, priority: Priority) -> (Duration, bool) {
        if !self.contended(priority) {
            return (Duration::ZERO, true);
        }
        let started = Instant::now();
        self.release();
        let held = self.acquire(priority, PAUSE_LIMIT);
        (started.elapsed(), held)
    }
}

/// How long the periodic observation of one session waits before it looks
/// again after consecutive failed looks.
///
/// A session whose view is not on screen fails every look the same way, and
/// each look is a bounded walk of the app: at one fixed interval a hidden
/// session cost a walk every three seconds for as long as it stayed hidden,
/// on the same main thread that serves the user's operations. Doubling the
/// interval keeps the first retries quick, for a view that is only being
/// rebuilt, and the ceiling keeps recovery prompt when the user returns to
/// the session. An operation never waits on this: it resolves the session
/// itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObservationBackoff {
    failures: u32,
}

impl ObservationBackoff {
    pub const BASE: Duration = Duration::from_secs(3);
    pub const CEILING: Duration = Duration::from_secs(15);

    /// Only display refreshes of unwatched, confirmed sessions can coast.
    /// A new watch or pending write interrupts this wait on the next tick.
    pub fn after_snapshot(active: bool, state: crate::model::SessionState) -> Duration {
        use crate::model::SessionState::*;
        match state {
            WaitingApproval => Duration::ZERO,
            Running if active => Duration::ZERO,
            Idle if !active => Self::CEILING,
            _ => Self::BASE,
        }
    }

    /// Records a failed look and returns the wait before the next one.
    pub fn failed(&mut self) -> Duration {
        self.failures = self.failures.saturating_add(1);
        self.delay()
    }

    /// Records a look that found the session.
    pub fn succeeded(&mut self) {
        self.failures = 0;
    }

    /// Whether this failure is the first of its run, the one worth a log
    /// line; the rest repeat it.
    pub fn first_failure(&self) -> bool {
        self.failures == 1
    }

    pub fn delay(&self) -> Duration {
        let doublings = self.failures.saturating_sub(1).min(8);
        Self::BASE.saturating_mul(1 << doublings).min(Self::CEILING)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::thread;

    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn a_free_gate_is_taken_at_once_and_only_once() {
        let gate = Gate::new();
        assert!(gate.acquire(Priority::Observation, Duration::ZERO));
        assert!(!gate.acquire(Priority::Operation, Duration::ZERO));
        gate.release();
        assert!(gate.acquire(Priority::Operation, Duration::ZERO));
    }

    #[test]
    fn a_wait_that_outlasts_its_limit_leaves_the_queue() {
        let gate = Gate::new();
        assert!(gate.acquire(Priority::Observation, Duration::ZERO));
        assert!(!gate.acquire(Priority::Operation, Duration::from_millis(20)));
        // The operation gave up: the holder is not asked to step aside.
        assert!(!gate.contended(Priority::Observation));
        assert_eq!(
            gate.step_aside(Priority::Observation),
            (Duration::ZERO, true)
        );
    }

    #[test]
    fn the_holder_sees_only_more_urgent_waiters() {
        let gate = Arc::new(Gate::new());
        assert!(gate.acquire(Priority::Observation, Duration::ZERO));
        let waiter = {
            let gate = gate.clone();
            thread::spawn(move || {
                let got = gate.acquire(Priority::Discovery, LONG);
                gate.release();
                got
            })
        };
        // Give the waiter time to queue; it is less urgent either way.
        thread::sleep(Duration::from_millis(30));
        assert!(!gate.contended(Priority::Observation));
        assert!(!gate.contended(Priority::Operation));
        gate.release();
        assert!(waiter.join().unwrap());
    }

    #[test]
    fn a_background_walk_steps_aside_for_an_operation_and_resumes() {
        let gate = Arc::new(Gate::new());
        assert!(gate.acquire(Priority::Observation, Duration::ZERO));
        let (queued, is_queued) = mpsc::channel();
        let (order, seen) = mpsc::channel();
        let operation = {
            let (gate, order) = (gate.clone(), order.clone());
            thread::spawn(move || {
                queued.send(()).unwrap();
                assert!(gate.acquire(Priority::Operation, LONG));
                order.send("operation").unwrap();
                gate.release();
            })
        };
        is_queued.recv().unwrap();
        while !gate.contended(Priority::Observation) {
            thread::yield_now();
        }
        let (_, held) = gate.step_aside(Priority::Observation);
        order.send("observation").unwrap();
        assert!(held);
        gate.release();
        operation.join().unwrap();
        assert_eq!(
            seen.try_iter().collect::<Vec<_>>(),
            ["operation", "observation"]
        );
    }

    #[test]
    fn the_most_urgent_waiter_runs_first() {
        let gate = Arc::new(Gate::new());
        assert!(gate.acquire(Priority::Operation, Duration::ZERO));
        let (order, seen) = mpsc::channel();
        let spawn = |priority| {
            let (gate, order) = (gate.clone(), order.clone());
            thread::spawn(move || {
                assert!(gate.acquire(priority, LONG));
                order.send(priority).unwrap();
                gate.release();
            })
        };
        let discovery = spawn(Priority::Discovery);
        while gate.state.lock().unwrap().waiting[Priority::Discovery as usize] == 0 {
            thread::yield_now();
        }
        let refresh = spawn(Priority::Refresh);
        while gate.state.lock().unwrap().waiting[Priority::Refresh as usize] == 0 {
            thread::yield_now();
        }
        gate.release();
        discovery.join().unwrap();
        refresh.join().unwrap();
        assert_eq!(
            seen.try_iter().collect::<Vec<_>>(),
            [Priority::Refresh, Priority::Discovery]
        );
    }

    #[test]
    fn an_operation_does_not_step_aside() {
        let gate = Arc::new(Gate::new());
        assert!(gate.acquire(Priority::Operation, Duration::ZERO));
        let waiter = {
            let gate = gate.clone();
            thread::spawn(move || {
                let got = gate.acquire(Priority::Operation, LONG);
                gate.release();
                got
            })
        };
        thread::sleep(Duration::from_millis(30));
        assert_eq!(gate.step_aside(Priority::Operation), (Duration::ZERO, true));
        gate.release();
        assert!(waiter.join().unwrap());
    }

    #[test]
    fn only_background_snapshots_slow_down() {
        use crate::model::SessionState::*;
        let delay = ObservationBackoff::after_snapshot;
        assert_eq!(delay(false, Idle), Duration::from_secs(15));
        assert_eq!(delay(true, Idle), Duration::from_secs(3));
        assert_eq!(delay(true, Running), Duration::ZERO);
        assert_eq!(delay(false, Running), Duration::from_secs(3));
        assert_eq!(delay(false, Unknown), Duration::from_secs(3));
        for active in [true, false] {
            assert_eq!(delay(active, WaitingApproval), Duration::ZERO);
        }
    }

    #[test]
    fn observation_backs_off_to_a_ceiling_and_resets() {
        let mut backoff = ObservationBackoff::default();
        assert_eq!(backoff.delay(), ObservationBackoff::BASE);
        let delays: Vec<u64> = (0..6).map(|_| backoff.failed().as_secs()).collect();
        assert_eq!(delays, [3, 6, 12, 15, 15, 15]);
        assert!(!backoff.first_failure());
        backoff.succeeded();
        assert_eq!(backoff.failed(), ObservationBackoff::BASE);
        assert!(backoff.first_failure());
        let mut long = ObservationBackoff { failures: u32::MAX };
        assert_eq!(long.failed(), ObservationBackoff::CEILING);
    }
}
