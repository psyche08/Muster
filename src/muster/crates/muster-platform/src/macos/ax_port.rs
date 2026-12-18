//! The Accessibility port of each target process (archived ADR 0343 D1): which gate a
//! walk takes and at what priority. The ordering itself is decided in
//! `muster_agent::ax_engine::port`; this holds the per-process registry and
//! the calling thread's part of it.
//!
//! A walk takes its turn on the thread that runs it. The console check, the
//! delivery record and the navigation worker of an operation are bound to
//! that thread or its task, so the walk is not moved to a worker.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use muster_agent::ax_engine::port::Gate;
pub use muster_agent::ax_engine::port::Priority;

use super::ax::Element;

thread_local! {
    static PRIORITY: Cell<Priority> = const { Cell::new(Priority::Operation) };
    /// The gates this thread holds, outermost walk first.
    static HELD: RefCell<Vec<(u32, Arc<Gate>)>> = const { RefCell::new(Vec::new()) };
    /// All the time this thread has spent waiting for turns. A walk started
    /// from inside another waits on the outer one's behalf too.
    static WAITED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// Runs `work` with this thread's walks at `priority`. A walk is an
/// operation unless its caller says otherwise, so forgetting this costs
/// politeness, never a user's send.
/// The priority of this thread's walks now.
pub fn priority() -> Priority {
    PRIORITY.with(Cell::get)
}

pub fn with_priority<T>(priority: Priority, work: impl FnOnce() -> T) -> T {
    struct Restore(Priority);
    impl Drop for Restore {
        fn drop(&mut self) {
            PRIORITY.with(|p| p.set(self.0));
        }
    }
    let _restore = Restore(PRIORITY.with(|p| p.replace(priority)));
    work()
}

fn gate(pid: u32) -> Arc<Gate> {
    static GATES: OnceLock<Mutex<HashMap<u32, Arc<Gate>>>> = OnceLock::new();
    let mut gates = GATES.get_or_init(Default::default).lock().unwrap();
    if gates.len() >= 64 && !gates.contains_key(&pid) {
        // Process ids of apps that have exited: a gate nobody holds or
        // waits on is only referenced from here.
        gates.retain(|_, gate| Arc::strong_count(gate) > 1);
    }
    gates.entry(pid).or_default().clone()
}

/// One walk's turn at its target process. Dropping it ends the turn.
pub struct Turn {
    pid: Option<u32>,
    /// The outermost walk of this thread on this process; a walk started
    /// from inside another shares that one's turn.
    outermost: bool,
    priority: Priority,
    /// `WAITED` when this walk began.
    waited_before: Duration,
}

impl Turn {
    /// Waits for the turn of a walk below `root`. The wait is bounded, and
    /// a walk whose wait ran out proceeds without the gate.
    pub fn take(root: &Element) -> Self {
        let priority = PRIORITY.with(Cell::get);
        let mut turn = Self {
            pid: root.pid(),
            outermost: false,
            priority,
            waited_before: WAITED.with(Cell::get),
        };
        let Some(pid) = turn.pid else {
            return turn;
        };
        if HELD.with(|held| held.borrow().iter().any(|(p, _)| *p == pid)) {
            return turn;
        }
        let gate = gate(pid);
        let started = Instant::now();
        if gate.acquire(priority, priority.wait_limit()) {
            HELD.with(|held| held.borrow_mut().push((pid, gate)));
            turn.outermost = true;
        } else {
            log::debug!(
                "ax port pid={pid} priority={priority:?}: no turn after {} ms; walking without it",
                started.elapsed().as_millis()
            );
        }
        WAITED.with(|waited| waited.set(waited.get() + started.elapsed()));
        turn
    }

    /// Between two nodes: lets a more urgent walk of the same process run
    /// first. Returns the total time this walk has waited, which `walked`
    /// leaves out.
    pub fn checkpoint(&mut self) -> Duration {
        self.step_aside();
        self.waited()
    }

    fn waited(&self) -> Duration {
        WAITED.with(Cell::get).saturating_sub(self.waited_before)
    }

    fn step_aside(&mut self) {
        let Some(pid) = self.pid else {
            return;
        };
        let Some(gate) = HELD.with(|held| {
            held.borrow()
                .iter()
                .find(|(p, _)| *p == pid)
                .map(|(_, gate)| gate.clone())
        }) else {
            return;
        };
        let (aside, held) = gate.step_aside(self.priority);
        WAITED.with(|waited| waited.set(waited.get() + aside));
        if !held {
            // The more urgent walk is still running after the pause limit.
            // Continue beside it, as walks did before the gate.
            HELD.with(|held| held.borrow_mut().retain(|(p, _)| *p != pid));
            log::debug!(
                "ax port pid={pid} priority={:?}: not resumed after {} ms; walking without a turn",
                self.priority,
                aside.as_millis()
            );
        }
    }

    /// `started.elapsed()` without the time spent waiting for the turn: a
    /// walk's time budget covers what it reads, not how long it queued.
    pub fn walked(&self, started: Instant) -> Duration {
        started.elapsed().saturating_sub(self.waited())
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if !self.outermost {
            return;
        }
        let Some(pid) = self.pid else {
            return;
        };
        let gate = HELD.with(|held| {
            let mut held = held.borrow_mut();
            let at = held.iter().position(|(p, _)| *p == pid)?;
            Some(held.remove(at).1)
        });
        // Absent when a checkpoint gave the turn up.
        if let Some(gate) = gate {
            gate.release();
        }
    }
}
