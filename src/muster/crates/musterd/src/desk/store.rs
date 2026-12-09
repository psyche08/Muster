//! The desk's kv records (ADR 0426). Grants are not here: they live in the
//! local policy (`LocalPolicy.desk`). This module keeps what the policy does
//! not: pending invites and the members' identity colour slots.

use std::collections::BTreeMap;

use muster_core::DeviceId;
use muster_store::Store;
use serde::{Deserialize, Serialize};

use crate::Error;

/// Pending invites by the inviting Mac, at most one each.
pub(crate) const INVITES: &str = "desk.invites";
/// Identity colour slots by member.
pub(crate) const COLOR_SLOTS: &str = "desk.color_slots";
/// An invite nobody answers is gone after a day.
pub(crate) const INVITE_TTL_MS: u64 = 24 * 60 * 60 * 1000;

/// A Mac that asked to be let in. It grants nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Invite {
    /// The sender's invite id, so a repeated frame is recognised.
    pub id: u64,
    pub received_unix_ms: u64,
}

impl Invite {
    pub(crate) fn expires_unix_ms(&self) -> u64 {
        self.received_unix_ms.saturating_add(INVITE_TTL_MS)
    }

    fn live(&self, now_ms: u64) -> bool {
        now_ms < self.expires_unix_ms()
    }
}

pub(crate) struct DeskStore<'a> {
    store: &'a Store,
}

impl<'a> DeskStore<'a> {
    pub(crate) fn new(store: &'a Store) -> Self {
        Self { store }
    }

    fn read<T: for<'de> Deserialize<'de> + Default>(&self, key: &str) -> Result<T, Error> {
        match self.store.kv_get(key)? {
            Some(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| Error::Invalid(format!("stored {key}: {e}"))),
            None => Ok(T::default()),
        }
    }

    fn write<T: Serialize>(&self, key: &str, value: &T) -> Result<(), Error> {
        let bytes = serde_json::to_vec(value).map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(self.store.kv_set(key, &bytes)?)
    }

    /// Unexpired invites. Expired ones are dropped from the store as they
    /// are read.
    pub(crate) fn invites(&self, now_ms: u64) -> Result<BTreeMap<DeviceId, Invite>, Error> {
        let mut invites: BTreeMap<DeviceId, Invite> = self.read(INVITES)?;
        let before = invites.len();
        invites.retain(|_, invite| invite.live(now_ms));
        if invites.len() != before {
            self.write(INVITES, &invites)?;
        }
        Ok(invites)
    }

    /// Keeps `invite` as the one pending invite from `peer`; a newer one
    /// replaces the older. Who may invite, and how often, is the caller's.
    #[cfg_attr(not(test), allow(dead_code))] // the desk service receives invites (ADR 0428)
    pub(crate) fn put_invite(&self, peer: DeviceId, invite: Invite) -> Result<(), Error> {
        let mut invites: BTreeMap<DeviceId, Invite> = self.read(INVITES)?;
        invites.insert(peer, invite);
        self.write(INVITES, &invites)
    }

    /// Removes `peer`'s invite, answering whether an unexpired one was there.
    pub(crate) fn take_invite(&self, peer: DeviceId, now_ms: u64) -> Result<bool, Error> {
        let mut invites: BTreeMap<DeviceId, Invite> = self.read(INVITES)?;
        let Some(invite) = invites.remove(&peer) else {
            return Ok(false);
        };
        self.write(INVITES, &invites)?;
        Ok(invite.live(now_ms))
    }

    pub(crate) fn color_slots(&self) -> Result<BTreeMap<DeviceId, u32>, Error> {
        self.read(COLOR_SLOTS)
    }

    /// `peer`'s slot, assigning the lowest free one if it has none. A slot
    /// is reused only after its Mac is removed, so colours never shift when
    /// another Mac joins.
    pub(crate) fn assign_color_slot(&self, peer: DeviceId) -> Result<u32, Error> {
        let mut slots = self.color_slots()?;
        if let Some(slot) = slots.get(&peer) {
            return Ok(*slot);
        }
        let taken: std::collections::BTreeSet<u32> = slots.values().copied().collect();
        let slot = (0..).find(|slot| !taken.contains(slot)).unwrap_or(0);
        slots.insert(peer, slot);
        self.write(COLOR_SLOTS, &slots)?;
        Ok(slot)
    }

    pub(crate) fn release_color_slot(&self, peer: DeviceId) -> Result<(), Error> {
        let mut slots = self.color_slots()?;
        if slots.remove(&peer).is_some() {
            self.write(COLOR_SLOTS, &slots)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(byte: u8) -> DeviceId {
        DeviceId([byte; 32])
    }

    #[test]
    fn colour_slots_are_stable_and_reused_only_after_removal() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("store.db")).unwrap();
        let desk = DeskStore::new(&store);
        assert_eq!(desk.assign_color_slot(mac(1)).unwrap(), 0);
        assert_eq!(desk.assign_color_slot(mac(2)).unwrap(), 1);
        assert_eq!(desk.assign_color_slot(mac(3)).unwrap(), 2);
        // Assigning again keeps the slot.
        assert_eq!(desk.assign_color_slot(mac(2)).unwrap(), 1);
        desk.release_color_slot(mac(2)).unwrap();
        assert_eq!(desk.assign_color_slot(mac(4)).unwrap(), 1);
        assert_eq!(desk.assign_color_slot(mac(5)).unwrap(), 3);
        let slots = desk.color_slots().unwrap();
        assert_eq!(slots[&mac(1)], 0);
        assert_eq!(slots[&mac(3)], 2);
        assert!(!slots.contains_key(&mac(2)));
    }

    #[test]
    fn invites_keep_one_per_peer_and_expire_after_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("store.db")).unwrap();
        let desk = DeskStore::new(&store);
        let at = |id, received_unix_ms| Invite {
            id,
            received_unix_ms,
        };
        desk.put_invite(mac(1), at(1, 1_000)).unwrap();
        desk.put_invite(mac(1), at(2, 2_000)).unwrap();
        desk.put_invite(mac(2), at(7, 5_000)).unwrap();
        let invites = desk.invites(10_000).unwrap();
        assert_eq!(invites.len(), 2);
        assert_eq!(invites[&mac(1)], at(2, 2_000));
        // A day after it arrived, the first is gone, from the store too.
        let later = 2_000 + INVITE_TTL_MS;
        assert_eq!(
            desk.invites(later).unwrap().keys().collect::<Vec<_>>(),
            [&mac(2)]
        );
        assert!(!desk.take_invite(mac(1), later).unwrap());
        assert!(desk.take_invite(mac(2), later).unwrap());
        assert!(!desk.take_invite(mac(2), later).unwrap());
        assert!(desk.invites(later).unwrap().is_empty());
    }
}
