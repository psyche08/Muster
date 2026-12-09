//! The monitors records in musterd's store (ADR 0432). musterd is their only
//! writer: the monitors actor writes each one before it tells the helper to
//! change anything (desk-and-displays §7.8).
//!
//! - `monitors.desired`: per display UUID, the owner's last committed level,
//!   the Settings switch "Use DDC/CI for this display" and whether the DDC
//!   breaker switched the display to software dimming
//!   ([`muster_monitors::control::Saved`]).
//! - `monitors.restore`: the restore record
//!   ([`muster_monitors::restore::Record`]): the levels a desk-wide dim
//!   replaced, who asked for the newest dim, and restores still waiting.
//! - `monitors.ask_before_dim`: whether the first desk-wide dim asks first.
//! - `monitors.disconnected` (ADR 0434): the displays this Mac disconnected,
//!   by UUID with the last ID as a hint
//!   ([`muster_monitors::disconnect::Disconnected`]).
//!
//! Each record is read back one entry at a time by `muster-monitors`, so an
//! entry this build cannot read is dropped without losing the others.

use std::collections::BTreeMap;
use std::sync::Arc;

use muster_monitors::control::{Saved, decode_saved, encode_saved};
use muster_monitors::disconnect::{self, Disconnected};
use muster_monitors::restore::Record;
use muster_store::Store;

pub(crate) const DESIRED: &str = "monitors.desired";
pub(crate) const RESTORE: &str = "monitors.restore";
pub(crate) const ASK_BEFORE_DIM: &str = "monitors.ask_before_dim";
pub(crate) const DISCONNECTED: &str = "monitors.disconnected";

/// What musterd keeps for this Mac's displays.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Loaded {
    pub desired: BTreeMap<String, Saved>,
    pub record: Record,
    pub ask_before_dim: bool,
    pub disconnected: Vec<Disconnected>,
}

/// The monitors records in the store.
#[derive(Clone)]
pub(crate) struct Records {
    store: Arc<Store>,
}

impl Records {
    pub fn new(store: Arc<Store>) -> Records {
        Records { store }
    }

    /// Everything stored. A record that cannot be read at all reads as empty
    /// (and is logged); `ask_before_dim` is on until the owner turns it off.
    pub fn load(&self) -> Loaded {
        let read = |key: &str| match self.store.kv_get(key) {
            Ok(value) => value.unwrap_or_default(),
            Err(error) => {
                log::warn!("monitors: cannot read {key}: {error}");
                Vec::new()
            }
        };
        let ask = read(ASK_BEFORE_DIM);
        Loaded {
            desired: decode_saved(&read(DESIRED)),
            record: Record::decode(&read(RESTORE)),
            ask_before_dim: serde_json::from_slice::<bool>(&ask).unwrap_or(true),
            disconnected: disconnect::decode(&read(DISCONNECTED)),
        }
    }

    /// Persists the restore record. `false` when the store refused the
    /// write: the change it guards must not happen (a run's
    /// `Answer::Committed(false)`).
    pub fn commit(&self, record: &Record) -> bool {
        match self.store.kv_set(RESTORE, &record.encode()) {
            Ok(()) => true,
            Err(error) => {
                log::warn!("monitors: cannot write {RESTORE}: {error}");
                false
            }
        }
    }

    pub fn save_desired(&self, desired: &BTreeMap<String, Saved>) -> Result<(), crate::Error> {
        Ok(self.store.kv_set(DESIRED, &encode_saved(desired))?)
    }

    pub fn save_ask_before_dim(&self, ask: bool) -> Result<(), crate::Error> {
        let value = serde_json::to_vec(&ask).unwrap_or_default();
        Ok(self.store.kv_set(ASK_BEFORE_DIM, &value)?)
    }

    pub fn save_disconnected(&self, list: &[Disconnected]) -> Result<(), crate::Error> {
        Ok(self.store.kv_set(DISCONNECTED, &disconnect::encode(list))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_monitors::restore::{Entry, Hardware, Origin};

    const DISPLAY: &str = "0E000000-0000-4000-8000-0000000000E1";

    #[test]
    fn records_round_trip_and_default_to_asking() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(&dir.path().join("muster.db")).unwrap());
        let records = Records::new(store.clone());
        let empty = records.load();
        assert!(empty.desired.is_empty() && empty.record.is_empty());
        assert!(empty.disconnected.is_empty());
        assert!(empty.ask_before_dim, "asks before the first dim by default");

        let mut desired = BTreeMap::new();
        desired.insert(
            DISPLAY.to_owned(),
            Saved {
                desired: Some(0.4),
                ddc_enabled: false,
                ddc_tripped: false,
            },
        );
        let mut record = Record::default();
        record.set(
            DISPLAY,
            Some(Entry {
                hardware: Some(Hardware::Ddc { raw: 40, max: 100 }),
                gamma_scale: None,
                gamma_applied: false,
                origin: Origin::Slider,
                pending_restore: None,
                at: 1,
            }),
        );
        records.save_desired(&desired).unwrap();
        assert!(records.commit(&record));
        records.save_ask_before_dim(false).unwrap();
        let loaded = Records::new(store.clone()).load();
        assert_eq!(loaded.desired, desired);
        assert_eq!(loaded.record, record);
        assert!(!loaded.ask_before_dim);

        // A record from a newer build loses only what it cannot read.
        store
            .kv_set(
                RESTORE,
                br#"{"not-a-uuid":{},"0E000000-0000-4000-8000-0000000000E2":{"future":1}}"#,
            )
            .unwrap();
        store.kv_set(ASK_BEFORE_DIM, b"maybe").unwrap();
        let loaded = records.load();
        assert!(loaded.record.is_empty());
        assert!(loaded.ask_before_dim);
    }
}
