//! Serialize admission decisions independently from native engine teardown.
use muster_core::DeviceId;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(super) struct Occupant {
    pub peer: DeviceId,
    generation: Arc<()>,
    stop: CancellationToken,
}

/// The viewer occupying the desktop, and how many Remote viewers are
/// admitted (from the host's admission until its session ends).
#[derive(Default)]
pub(crate) struct Occupancy(Mutex<Option<Occupant>>, AtomicUsize);

pub(super) struct Reservation(Arc<Occupancy>, Arc<()>);

/// One admitted Remote viewer, counted until it is dropped (ADR 0016).
pub(super) struct Admitted(Arc<Occupancy>);

impl Drop for Admitted {
    fn drop(&mut self) {
        self.0.1.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut current = self.0.0.lock().unwrap();
        if current
            .as_ref()
            .is_some_and(|v| Arc::ptr_eq(&v.generation, &self.1))
        {
            *current = None;
        }
    }
}

impl Occupancy {
    /// A member is viewing or driving this desktop right now.
    pub(crate) fn occupied(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }

    /// Count a Remote viewer from its admission, before it has reserved the
    /// desktop, so nothing starts on the console under it meanwhile.
    pub(super) fn admit(self: &Arc<Self>) -> Admitted {
        self.1.fetch_add(1, Ordering::SeqCst);
        Admitted(self.clone())
    }

    /// A Remote viewer is admitted, connecting, viewing or driving this
    /// desktop. The standing unlock waits for it (ADR 0016).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn engaged(&self) -> bool {
        self.occupied() || self.1.load(Ordering::SeqCst) > 0
    }

    pub(super) fn reserve(
        self: &Arc<Self>,
        peer: DeviceId,
        stop: &CancellationToken,
        replace: Option<&Occupant>,
    ) -> Result<Reservation, Option<Occupant>> {
        let mut current = self.0.lock().unwrap();
        match (current.as_ref(), replace) {
            (None, None) => {}
            (Some(owner), Some(expected))
                if Arc::ptr_eq(&owner.generation, &expected.generation) =>
            {
                owner.stop.cancel()
            }
            _ => return Err(current.clone()),
        }
        let generation = Arc::new(());
        *current = Some(Occupant {
            peer,
            generation: generation.clone(),
            stop: stop.clone(),
        });
        Ok(Reservation(self.clone(), generation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirmation_can_only_replace_the_observed_session() {
        let slot = Arc::new(Occupancy::default());
        let a = DeviceId([1; 32]);
        let b = DeviceId([2; 32]);
        let c = DeviceId([3; 32]);
        let first = CancellationToken::new();
        let second = CancellationToken::new();
        let third = CancellationToken::new();
        let lease_a = slot.reserve(a, &first, None).ok().unwrap();
        let observed = slot.reserve(b, &second, None).err().flatten().unwrap();
        assert_eq!(observed.peer, a);
        assert!(!first.is_cancelled());
        let lease_b = slot.reserve(b, &second, Some(&observed)).ok().unwrap();
        assert!(first.is_cancelled());
        drop(lease_a);
        assert_eq!(
            slot.reserve(c, &third, Some(&observed))
                .err()
                .flatten()
                .unwrap()
                .peer,
            b
        );
        assert!(!second.is_cancelled());
        drop(lease_b);
        assert!(matches!(
            slot.reserve(c, &third, Some(&observed)),
            Err(None)
        ));
        assert!(slot.reserve(c, &third, None).is_ok());
    }
    #[test]
    fn an_admitted_viewer_engages_the_desktop_until_it_leaves() {
        let slot = Arc::new(Occupancy::default());
        assert!(!slot.engaged());
        let admitted = slot.admit();
        let again = slot.admit();
        assert!(slot.engaged());
        drop(admitted);
        assert!(slot.engaged());
        let stop = CancellationToken::new();
        let lease = slot.reserve(DeviceId([1; 32]), &stop, None).ok().unwrap();
        drop(again);
        assert!(slot.engaged());
        drop(lease);
        assert!(!slot.engaged());
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn competing_clients_cannot_both_displace_the_same_viewer() {
        let slot = Arc::new(Occupancy::default());
        let first = CancellationToken::new();
        let initial = slot.reserve(DeviceId([1; 32]), &first, None).ok().unwrap();
        let ready = Arc::new(tokio::sync::Barrier::new(2));
        let client = |id: u8| {
            let slot = slot.clone();
            let ready = ready.clone();
            tokio::spawn(async move {
                let stop = CancellationToken::new();
                let name = DeviceId([id; 32]);
                let displayed = slot.reserve(name, &stop, None).err().flatten().unwrap();
                assert_eq!(displayed.peer, DeviceId([1; 32]));
                ready.wait().await;
                slot.reserve(name, &stop, Some(&displayed)).ok()
            })
        };
        let (second, third) = tokio::join!(client(2), client(3));
        let winners = [second.unwrap(), third.unwrap()];
        assert_eq!(winners.iter().flatten().count(), 1);
        assert!(first.is_cancelled());
        drop(initial);
        assert!(
            slot.reserve(DeviceId([4; 32]), &CancellationToken::new(), None)
                .is_err()
        );
    }
}
