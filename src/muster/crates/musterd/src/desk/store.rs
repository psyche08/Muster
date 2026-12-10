//! The desk's kv records (ADR 0426, ADR 0428). Grants are not here: they
//! live in the local policy (`LocalPolicy.desk`). This module keeps what the
//! policy does not: pending invites, the members' identity colour slots,
//! this Mac's inventory counter, the last desk document and the other Macs'
//! inventories (desk-and-displays §9), and the day each Mac was last told
//! about at its first admission here (ADR 0429).
//!
//! Each record is one JSON value that a write reads, changes and writes
//! back, so every writer takes an [`Edit`], the desk's one write lock: two
//! writes never interleave. Reads take nothing and never write.

use std::collections::BTreeMap;

use muster_core::DeviceId;
use muster_store::Store;
use serde::{Deserialize, Serialize};

use super::Edit;
use crate::Error;

/// Pending invites by the inviting Mac, at most one each.
pub(crate) const INVITES: &str = "desk.invites";
/// Identity colour slots by member.
pub(crate) const COLOR_SLOTS: &str = "desk.color_slots";
/// This Mac's own `Inventory.rev` counter (ADR 0428): persisted, so a
/// restarted daemon never sends a lower one on a new link.
pub(crate) const INVENTORY_REV: &str = "desk.inventory_rev";
/// The last desk document with what restores it (`Replica::stored`).
pub(crate) const DOC: &str = "desk.doc";
/// Each Mac's last inventory, for its tiles while it is disconnected:
/// `desk.inventory.<device id>`.
pub(crate) const INVENTORY_PREFIX: &str = "desk.inventory.";
/// The local day of each source Mac's last first-admission notice on this
/// Mac (ADR 0429; menu-bar-ui §4.11): one notice per Mac per day.
pub(crate) const NOTICED: &str = "desk.noticed";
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

/// What `desk.doc` holds: the replica's [`muster_desk::Stored`] in its wire
/// form, which the store reads back through the same bounds checks as a
/// received document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredDoc {
    pub doc: muster_proto::desk::v1::DeskDoc,
    pub own_basis: Option<muster_proto::desk::v1::Inventory>,
    /// Who delivered the run value: `here`, a device id, or `unknown`.
    pub run_delivery: String,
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

    fn write<T: Serialize>(&self, _edit: &Edit<'_>, key: &str, value: &T) -> Result<(), Error> {
        let bytes = serde_json::to_vec(value).map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(self.store.kv_set(key, &bytes)?)
    }

    /// Bumps this Mac's inventory counter and returns the new value.
    pub(crate) fn next_inventory_rev(&self, edit: &Edit<'_>) -> Result<u64, Error> {
        let rev: u64 = self.read(INVENTORY_REV)?;
        let next = rev.saturating_add(1);
        self.write(edit, INVENTORY_REV, &next)?;
        Ok(next)
    }

    /// Unexpired invites. Expired ones are left for the next write to drop.
    pub(crate) fn invites(&self, now_ms: u64) -> Result<BTreeMap<DeviceId, Invite>, Error> {
        let mut invites: BTreeMap<DeviceId, Invite> = self.read(INVITES)?;
        invites.retain(|_, invite| invite.live(now_ms));
        Ok(invites)
    }

    /// Keeps `invite` as the one pending invite from `peer`; a newer one
    /// replaces the older. It arrives now, so the invites that expired by
    /// its arrival are dropped. Who may invite, and how often, is the
    /// caller's.
    pub(crate) fn put_invite(
        &self,
        edit: &Edit<'_>,
        peer: DeviceId,
        invite: Invite,
    ) -> Result<(), Error> {
        let mut invites = self.invites(invite.received_unix_ms)?;
        invites.insert(peer, invite);
        self.write(edit, INVITES, &invites)
    }

    /// Removes `peer`'s invite, answering whether an unexpired one was
    /// there. Expired invites are dropped with it.
    pub(crate) fn take_invite(
        &self,
        edit: &Edit<'_>,
        peer: DeviceId,
        now_ms: u64,
    ) -> Result<bool, Error> {
        let stored: BTreeMap<DeviceId, Invite> = self.read(INVITES)?;
        let mut invites = stored.clone();
        invites.retain(|_, invite| invite.live(now_ms));
        let taken = invites.remove(&peer).is_some();
        if invites != stored {
            self.write(edit, INVITES, &invites)?;
        }
        Ok(taken)
    }

    /// The stored desk document, if any.
    pub(crate) fn doc(&self) -> Result<Option<StoredDoc>, Error> {
        self.read(DOC)
    }

    pub(crate) fn put_doc(&self, edit: &Edit<'_>, doc: &StoredDoc) -> Result<(), Error> {
        self.write(edit, DOC, &Some(doc))
    }

    /// `device`'s cached inventory, if any.
    pub(crate) fn inventory(
        &self,
        device: &DeviceId,
    ) -> Result<Option<muster_proto::desk::v1::Inventory>, Error> {
        self.read(&format!("{INVENTORY_PREFIX}{}", device.to_hex()))
    }

    pub(crate) fn put_inventory(
        &self,
        edit: &Edit<'_>,
        device: &DeviceId,
        inventory: &muster_proto::desk::v1::Inventory,
    ) -> Result<(), Error> {
        self.write(
            edit,
            &format!("{INVENTORY_PREFIX}{}", device.to_hex()),
            &Some(inventory),
        )
    }

    pub(crate) fn color_slots(&self) -> Result<BTreeMap<DeviceId, u32>, Error> {
        self.read(COLOR_SLOTS)
    }

    /// `peer`'s slot, assigning the lowest free one if it has none, and
    /// whether it was assigned now. A slot is reused only after its Mac is
    /// removed, so colours never shift when another Mac joins.
    pub(crate) fn assign_color_slot(
        &self,
        edit: &Edit<'_>,
        peer: DeviceId,
    ) -> Result<(u32, bool), Error> {
        let mut slots = self.color_slots()?;
        if let Some(slot) = slots.get(&peer) {
            return Ok((*slot, false));
        }
        let taken: std::collections::BTreeSet<u32> = slots.values().copied().collect();
        let slot = (0..).find(|slot| !taken.contains(slot)).unwrap_or(0);
        slots.insert(peer, slot);
        self.write(edit, COLOR_SLOTS, &slots)?;
        Ok((slot, true))
    }

    /// Records that `source` was admitted here on local day `day`,
    /// answering whether that is its first admission that day. Only that
    /// day's records are kept.
    pub(crate) fn first_admission(
        &self,
        edit: &Edit<'_>,
        source: DeviceId,
        day: i64,
    ) -> Result<bool, Error> {
        let mut noticed: BTreeMap<DeviceId, i64> = self.read(NOTICED)?;
        if noticed.get(&source) == Some(&day) {
            return Ok(false);
        }
        noticed.retain(|_, seen| *seen == day);
        noticed.insert(source, day);
        self.write(edit, NOTICED, &noticed)?;
        Ok(true)
    }

    /// Frees `peer`'s slot, answering whether it had one.
    pub(crate) fn release_color_slot(
        &self,
        edit: &Edit<'_>,
        peer: DeviceId,
    ) -> Result<bool, Error> {
        let mut slots = self.color_slots()?;
        if slots.remove(&peer).is_none() {
            return Ok(false);
        }
        self.write(edit, COLOR_SLOTS, &slots)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Desk;
    use super::*;

    fn mac(byte: u8) -> DeviceId {
        DeviceId([byte; 32])
    }

    #[test]
    fn colour_slots_are_stable_and_reused_only_after_removal() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("store.db")).unwrap();
        let lock = Desk::default();
        let edit = lock.edit();
        let desk = DeskStore::new(&store);
        let slot = |peer| desk.assign_color_slot(&edit, peer).unwrap();
        assert_eq!(slot(mac(1)), (0, true));
        assert_eq!(slot(mac(2)), (1, true));
        assert_eq!(slot(mac(3)), (2, true));
        // Assigning again keeps the slot.
        assert_eq!(slot(mac(2)), (1, false));
        assert!(desk.release_color_slot(&edit, mac(2)).unwrap());
        assert!(!desk.release_color_slot(&edit, mac(2)).unwrap());
        assert_eq!(slot(mac(4)), (1, true));
        assert_eq!(slot(mac(5)), (3, true));
        let slots = desk.color_slots().unwrap();
        assert_eq!(slots[&mac(1)], 0);
        assert_eq!(slots[&mac(3)], 2);
        assert!(!slots.contains_key(&mac(2)));
    }

    /// The first-admission notice comes once per source Mac per local day
    /// (ADR 0429), and only that day's records stay.
    #[test]
    fn first_admission_is_once_per_mac_per_day() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("store.db")).unwrap();
        let lock = Desk::default();
        let edit = lock.edit();
        let desk = DeskStore::new(&store);
        assert!(desk.first_admission(&edit, mac(1), 100).unwrap());
        assert!(!desk.first_admission(&edit, mac(1), 100).unwrap());
        assert!(desk.first_admission(&edit, mac(2), 100).unwrap());
        assert!(desk.first_admission(&edit, mac(1), 101).unwrap());
        let kept: BTreeMap<DeviceId, i64> = desk.read(NOTICED).unwrap();
        assert_eq!(kept.into_iter().collect::<Vec<_>>(), [(mac(1), 101)]);
        assert!(desk.first_admission(&edit, mac(2), 101).unwrap());
    }

    #[test]
    fn invites_keep_one_per_peer_and_expire_after_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("store.db")).unwrap();
        let lock = Desk::default();
        let edit = lock.edit();
        let desk = DeskStore::new(&store);
        let at = |id, received_unix_ms| Invite {
            id,
            received_unix_ms,
        };
        let stored = || -> BTreeMap<DeviceId, Invite> { desk.read(INVITES).unwrap() };
        desk.put_invite(&edit, mac(1), at(1, 1_000)).unwrap();
        desk.put_invite(&edit, mac(1), at(2, 2_000)).unwrap();
        desk.put_invite(&edit, mac(2), at(7, 5_000)).unwrap();
        let invites = desk.invites(10_000).unwrap();
        assert_eq!(invites.len(), 2);
        assert_eq!(invites[&mac(1)], at(2, 2_000));
        // A day after it arrived, the first is no longer shown. Reading
        // writes nothing: the store still has it until the next write.
        let later = 2_000 + INVITE_TTL_MS;
        assert_eq!(
            desk.invites(later).unwrap().keys().collect::<Vec<_>>(),
            [&mac(2)]
        );
        assert_eq!(stored().len(), 2);
        assert!(!desk.take_invite(&edit, mac(1), later).unwrap());
        assert_eq!(stored().keys().collect::<Vec<_>>(), [&mac(2)]);
        assert!(desk.take_invite(&edit, mac(2), later).unwrap());
        assert!(!desk.take_invite(&edit, mac(2), later).unwrap());
        assert!(stored().is_empty());

        // A new invite drops those that expired before it arrived.
        desk.put_invite(&edit, mac(3), at(8, later)).unwrap();
        let arrival = later + INVITE_TTL_MS;
        desk.put_invite(&edit, mac(4), at(9, arrival)).unwrap();
        assert_eq!(stored().keys().collect::<Vec<_>>(), [&mac(4)]);
    }
}
