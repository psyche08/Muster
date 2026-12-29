//! Timers for process evidence are independent of AX window inventory.
use std::collections::HashSet;
use std::time::Duration;
use tokio::sync::broadcast::{
    Receiver,
    error::{RecvError, TryRecvError},
};
use tokio::time::{self, Instant, Interval, MissedTickBehavior};

const RECONCILE: Duration = Duration::from_secs(60);
const RUNTIME: Duration = Duration::from_secs(3);
const COALESCE: Duration = Duration::from_millis(250);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Wake {
    Inventory,
    Tick,
    Demand,
    Changed(HashSet<u32>),
}

pub(super) struct Schedule {
    inventory: Interval,
    runtime: Interval,
    next_event: Instant,
    pending: Option<(Instant, Result<u32, RecvError>)>,
}

impl Schedule {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        let mut inventory = time::interval_at(now, RECONCILE);
        let mut runtime = time::interval_at(now + RUNTIME, RUNTIME);
        for t in [&mut inventory, &mut runtime] {
            t.set_missed_tick_behavior(MissedTickBehavior::Skip);
        }
        Self {
            inventory,
            runtime,
            next_event: now,
            pending: None,
        }
    }

    pub(super) async fn next(
        &mut self,
        events: &mut Receiver<u32>,
        demand: impl Future<Output = ()>,
    ) -> Wake {
        // No trailing-edge debounce: continuous window changes cannot starve
        // process observations or indefinitely postpone a pending event.
        tokio::pin!(demand);
        loop {
            let deadline = self.pending.as_ref().map(|(at, _)| *at);
            tokio::select! {
            biased;
            _ = self.inventory.tick() => return Wake::Inventory,
            _ = self.runtime.tick() => return Wake::Tick,
            _ = &mut demand => return Wake::Demand,
            event = events.recv(), if deadline.is_none() => {
                let boundary = (Instant::now() + COALESCE).max(self.next_event);
                self.pending = Some((boundary, event));
            }
            _ = time::sleep_until(deadline.unwrap_or(self.next_event)), if deadline.is_some() => {
                let (_, event) = self.pending.take().unwrap();
                self.next_event = Instant::now() + Duration::from_secs(1);
                let mut pids = HashSet::new();
                let mut lost = false;
                match event {
                    Ok(pid) => {pids.insert(pid);}
                    Err(RecvError::Lagged(_)) => lost = true,
                    Err(RecvError::Closed) => return Wake::Inventory,
                }
                for _ in 0..64 {
                    match events.try_recv() {
                        Ok(pid) => {pids.insert(pid);}
                        Err(TryRecvError::Lagged(_)) => lost = true,
                        Err(_) => break,
                    }
                }
                return if lost {Wake::Inventory} else {Wake::Changed(pids)};
            }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::pending;
    use tokio::sync::{Notify, broadcast};

    #[tokio::test(start_paused = true)]
    async fn idle_ticks_only_refresh_runtime_until_the_minute_boundary() {
        let mut s = Schedule::new();
        let (_tx, mut rx) = broadcast::channel(64);
        let start = Instant::now();
        assert_eq!(s.next(&mut rx, pending()).await, Wake::Inventory);
        for _ in 1..20 {
            assert_eq!(s.next(&mut rx, pending()).await, Wake::Tick);
        }
        assert_eq!(s.next(&mut rx, pending()).await, Wake::Inventory);
        assert!(start.elapsed() >= RECONCILE);
    }

    #[tokio::test(start_paused = true)]
    async fn a_runtime_tick_interrupts_debounce_without_consuming_the_window_change() {
        let mut s = Schedule::new();
        let (tx, mut rx) = broadcast::channel(4);
        assert_eq!(s.next(&mut rx, pending()).await, Wake::Inventory);
        time::advance(RUNTIME - Duration::from_millis(80)).await;
        tx.send(13).unwrap();
        assert_eq!(s.next(&mut rx, pending()).await, Wake::Tick);
        assert_eq!(
            s.next(&mut rx, pending()).await,
            Wake::Changed(HashSet::from([13]))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn coalesces_bursts_keeps_in_flight_wakes_and_recovers_overflow() {
        let mut s = Schedule::new();
        let (tx, mut rx) = broadcast::channel(4);
        let demand = Notify::new();
        assert_eq!(s.next(&mut rx, pending()).await, Wake::Inventory);
        for p in [1, 2, 1, 2] {
            tx.send(p).unwrap();
        }
        demand.notify_one();
        assert_eq!(s.next(&mut rx, demand.notified()).await, Wake::Demand);
        assert_eq!(
            s.next(&mut rx, pending()).await,
            Wake::Changed(HashSet::from([1, 2]))
        );
        let start = Instant::now();
        tx.send(3).unwrap();
        assert_eq!(
            s.next(&mut rx, pending()).await,
            Wake::Changed(HashSet::from([3]))
        );
        assert!(start.elapsed() >= Duration::from_secs(1));
        for p in 1..10 {
            tx.send(p).unwrap();
        }
        assert_eq!(s.next(&mut rx, pending()).await, Wake::Inventory);
        assert_eq!(s.next(&mut rx, pending()).await, Wake::Tick);
    }
}
