// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Displays/DisplayController.swift (the last-display guard
// and the keep / mark gone / forget bookkeeping) and its tests in
// Tests/FlowbarTests/DisplayDisconnectTests.swift, under the MIT License; the
// copyright notice and license text are in docs/third-party/flowbar-MIT.txt.

//! Disconnecting a display and remembering it (architecture §7.6).
//!
//! A disconnected display is gone from every list the system offers, so its
//! identity is kept here or there is nothing left to reconnect. The list is
//! keyed by UUID and persisted in kv `monitors.disconnected`; the last
//! `CGDirectDisplayID` is kept only as the handle to try first.
//!
//! Disconnecting is local only, and never removes the last active display:
//! musterd checks its own list with [`check`] first, and the helper re-reads
//! the active display IDs immediately before the call, in the same
//! main-thread turn, and passes them to [`guard`]. The guard holds at the
//! moment of the call only. If the displays that stayed go away later
//! (unplugged, or a lid closed), [`crate::recover`] decides when musterd
//! reconnects one by itself (ADR 0448), and counts those calls in
//! [`Disconnected::recoveries`]. The configuration lasts for the login
//! session, so a logout brings every display back too.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// A display this Mac disconnected.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disconnected {
    pub uuid: String,
    /// The `CGDirectDisplayID` it had; it may come back under another.
    pub last_id: u32,
    pub name: String,
    pub built_in: bool,
    /// Seen inactive since it was disconnected. Until then, still being
    /// active means the disconnect has not landed yet, not that the display
    /// came back.
    #[serde(default)]
    pub seen_gone: bool,
    /// Reconnects musterd made by itself while no display was active
    /// ([`crate::recover`]), since a list last showed a display active. Kept
    /// with the entry, so a musterd that restarts in a loop stays bounded.
    #[serde(default)]
    pub recoveries: u8,
}

impl Disconnected {
    pub fn new(uuid: &str, last_id: u32, name: &str, built_in: bool) -> Disconnected {
        Disconnected {
            uuid: uuid.to_owned(),
            last_id,
            name: name.to_owned(),
            built_in,
            seen_gone: false,
            recoveries: 0,
        }
    }
}

/// Why a disconnect is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refused {
    /// No other display would stay active: with nothing left to draw on there
    /// is no menu bar to reconnect it from.
    LastDisplay,
    /// The display configuration call is missing from this macOS.
    Unavailable,
}

/// Whether removing `removing` leaves an active display. A display that is
/// not active itself leaves whatever is.
pub fn leaves_a_display(removing: &str, active: &BTreeSet<String>) -> bool {
    active.iter().any(|uuid| uuid != removing)
}

/// The check before a disconnect against a list of active UUIDs, all spelled
/// as the same display list gives them: musterd's own list, and what a panel
/// offers. The helper's last word is [`guard`], by display ID.
pub fn check(
    removing: &str,
    active: &BTreeSet<String>,
    configurator_available: bool,
) -> Result<(), Refused> {
    if !configurator_available {
        Err(Refused::Unavailable)
    } else if !leaves_a_display(removing, active) {
        Err(Refused::LastDisplay)
    } else {
        Ok(())
    }
}

/// The guard the helper runs immediately before the call, against the
/// active display IDs it has just read. It compares IDs, the handle the call
/// takes, so neither a UUID spelled in another case nor a display whose
/// UUID cannot be read can pass for a display that stays. `gone` are the
/// IDs of displays this Mac disconnected and still counts as away: they
/// count as gone even while the system still lists them active, so two
/// disconnects in a row cannot both pass before the first has landed.
pub fn guard(
    removing: u32,
    active: &[u32],
    gone: &BTreeSet<u32>,
    configurator_available: bool,
) -> Result<(), Refused> {
    if !configurator_available {
        Err(Refused::Unavailable)
    } else if active
        .iter()
        .any(|id| *id != removing && !gone.contains(id))
    {
        Ok(())
    } else {
        Err(Refused::LastDisplay)
    }
}

/// The `CGDirectDisplayID` a reconnect configures.
///
/// A disconnected display may no longer resolve from its UUID (device step
/// M6), so the last ID it had is tried next, unless that ID now names
/// another display. `by_uuid` is what the UUID resolves to, if anything;
/// `uuid_of_last` is the UUID the system gives the last ID, if any. 0 is
/// never a display.
pub fn reconnect_id(
    uuid: &str,
    by_uuid: Option<u32>,
    last_id: u32,
    uuid_of_last: Option<&str>,
) -> Option<u32> {
    if let Some(id) = by_uuid.filter(|id| *id != 0) {
        return Some(id);
    }
    match uuid_of_last {
        _ if last_id == 0 => None,
        Some(other) if other != uuid => None,
        _ => Some(last_id),
    }
}

/// Brings the remembered list up to date with the active UUIDs.
///
/// A display seen gone and active again came back (reconnected, replugged,
/// or restored by a new login) and is forgotten. One never seen gone is kept
/// even while active: the disconnect may not have landed yet, and dropping
/// it then would strand the display with no way back.
pub fn reconcile(remembered: &[Disconnected], active: &BTreeSet<String>) -> Vec<Disconnected> {
    remembered
        .iter()
        .filter_map(|display| {
            if active.contains(&display.uuid) {
                return (!display.seen_gone).then(|| display.clone());
            }
            Some(Disconnected {
                seen_gone: true,
                ..display.clone()
            })
        })
        .collect()
}

/// Records a disconnect that succeeded, replacing any older entry.
pub fn remember(list: &mut Vec<Disconnected>, display: Disconnected) {
    list.retain(|d| d.uuid != display.uuid);
    list.push(display);
}

/// Forgets a display: reconnected, or removed by the person.
pub fn forget(list: &mut Vec<Disconnected>, uuid: &str) -> bool {
    let before = list.len();
    list.retain(|d| d.uuid != uuid);
    list.len() != before
}

/// Whether an online display is shown only under the disconnected rows.
pub fn hidden(list: &[Disconnected], uuid: &str) -> bool {
    list.iter().any(|d| d.uuid == uuid)
}

/// The kv value of `monitors.disconnected`.
pub fn encode(list: &[Disconnected]) -> Vec<u8> {
    serde_json::to_vec(list).unwrap_or_default()
}

/// Reads kv `monitors.disconnected` back one entry at a time, dropping only
/// entries that do not parse, have an invalid UUID or repeat an earlier one,
/// so one bad entry never strands the other displays. Unreadable text reads
/// as empty.
pub fn decode(bytes: &[u8]) -> Vec<Disconnected> {
    let list: Vec<serde_json::Value> = serde_json::from_slice(bytes).unwrap_or_default();
    let mut seen = BTreeSet::new();
    list.into_iter()
        .filter_map(|value| serde_json::from_value::<Disconnected>(value).ok())
        .filter(|d| crate::valid_uuid(&d.uuid) && seen.insert(d.uuid.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const D1: &str = "D1000000-0000-4000-8000-0000000000D1";
    const D3: &str = "D3000000-0000-4000-8000-0000000000D3";
    const D4: &str = "D4000000-0000-4000-8000-0000000000D4";
    const D5: &str = "D5000000-0000-4000-8000-0000000000D5";

    fn active(uuids: &[&str]) -> BTreeSet<String> {
        uuids.iter().map(|u| (*u).to_owned()).collect()
    }

    fn remembered(uuid: &str, seen_gone: bool) -> Disconnected {
        Disconnected {
            seen_gone,
            ..Disconnected::new(uuid, 3, "Display 3", false)
        }
    }

    /// Flowbar DD 2.
    #[test]
    fn last_active_refused() {
        assert!(!leaves_a_display(D3, &active(&[D3])));
        assert!(!leaves_a_display(D3, &active(&[])));
        assert!(leaves_a_display(D3, &active(&[D3, D4])));
        // Not active itself, so removing it leaves whatever is.
        assert!(leaves_a_display(D5, &active(&[D3])));
        assert_eq!(check(D3, &active(&[D3]), true), Err(Refused::LastDisplay));
        assert_eq!(
            check(D3, &active(&[D3, D4]), false),
            Err(Refused::Unavailable)
        );
        assert_eq!(check(D3, &active(&[D3, D4]), true), Ok(()));
    }

    /// Flowbar DD 3, on a fixture instead of the live list: with one active
    /// display, that display cannot be disconnected, built-in or not.
    #[test]
    fn lone_display_refused() {
        let lone = active(&[D1]);
        assert_eq!(check(D1, &lone, true), Err(Refused::LastDisplay));
        // A second display that is online but inactive does not count.
        let mut list = Vec::new();
        remember(&mut list, Disconnected::new(D4, 4, "Display 4", false));
        assert_eq!(check(D1, &lone, true), Err(Refused::LastDisplay));
        assert!(hidden(&list, D4));
        assert!(!hidden(&list, D1));
    }

    /// Flowbar DD 4: still active right after the disconnect, so kept.
    #[test]
    fn reconcile_keeps_still_active() {
        let kept = reconcile(&[remembered(D3, false)], &active(&[D1, D3]));
        assert_eq!(kept, [remembered(D3, false)]);
    }

    /// Flowbar DD 5.
    #[test]
    fn reconcile_marks_gone() {
        let kept = reconcile(&[remembered(D3, false)], &active(&[D1]));
        assert_eq!(kept, [remembered(D3, true)]);
    }

    /// Flowbar DD 6.
    #[test]
    fn reconcile_forgets_returned() {
        let kept = reconcile(
            &[remembered(D3, true), remembered(D4, true)],
            &active(&[D1, D3]),
        );
        assert_eq!(kept, [remembered(D4, true)]);
    }

    /// The helper's guard, by display ID: a display this Mac already
    /// disconnected counts as gone even while the system still lists it
    /// active, and the display being removed never stays.
    #[test]
    fn guard_counts_displays_disconnected_here_as_gone() {
        let gone = BTreeSet::from([4]);
        assert_eq!(guard(3, &[3, 4], &gone, true), Err(Refused::LastDisplay));
        assert_eq!(guard(3, &[3, 4, 5], &gone, true), Ok(()));
        assert_eq!(guard(3, &[3, 4], &BTreeSet::new(), true), Ok(()));
        assert_eq!(
            guard(3, &[3], &BTreeSet::new(), true),
            Err(Refused::LastDisplay)
        );
        assert_eq!(
            guard(3, &[], &BTreeSet::new(), true),
            Err(Refused::LastDisplay)
        );
        // Not active itself: removing it leaves whatever is.
        assert_eq!(guard(5, &[3], &BTreeSet::new(), true), Ok(()));
        assert_eq!(
            guard(3, &[3, 4], &BTreeSet::new(), false),
            Err(Refused::Unavailable)
        );
    }

    #[test]
    fn reconnect_tries_the_uuid_then_the_last_id() {
        assert_eq!(reconnect_id(D3, Some(7), 3, None), Some(7));
        // The UUID no longer resolves: the last ID, if it names no other
        // display.
        assert_eq!(reconnect_id(D3, None, 3, None), Some(3));
        assert_eq!(reconnect_id(D3, Some(0), 3, Some(D3)), Some(3));
        assert_eq!(reconnect_id(D3, None, 3, Some(D4)), None);
        assert_eq!(reconnect_id(D3, None, 0, None), None);
    }

    #[test]
    fn list_round_trips_by_uuid() {
        let mut list = Vec::new();
        remember(&mut list, remembered(D3, true));
        remember(&mut list, remembered(D4, false));
        remember(&mut list, remembered(D3, false));
        assert_eq!(list, [remembered(D4, false), remembered(D3, false)]);
        assert_eq!(decode(&encode(&list)), list);
        let text = format!(
            r#"[{{"uuid":"{D3}","last_id":3,"name":"Display 3","built_in":false}},
                {{"uuid":"nope","last_id":4,"name":"x","built_in":false}},
                {{"uuid":"{D4}","last_id":"four","name":"x","built_in":false}},
                {{"uuid":"{D3}","last_id":9,"name":"again","built_in":false}},
                {{"uuid":"{D5}","last_id":3,"name":"Display 3","built_in":false}}]"#
        );
        // The entry that does not parse is dropped on its own.
        let five = Disconnected {
            uuid: D5.into(),
            ..remembered(D3, false)
        };
        assert_eq!(decode(text.as_bytes()), [remembered(D3, false), five]);
        assert!(decode(b"[").is_empty());
        // ADR 0448: the recovery count round-trips, reads as 0 from a record
        // written before it, and a fresh disconnect starts it again.
        assert!(decode(text.as_bytes()).iter().all(|d| d.recoveries == 0));
        list[1].recoveries = 2;
        assert_eq!(decode(&encode(&list)), list);
        remember(&mut list, remembered(D3, false));
        assert_eq!(list[1].recoveries, 0);
        assert!(forget(&mut list, D4));
        assert!(!forget(&mut list, D4));
        assert_eq!(list, [remembered(D3, false)]);
    }
}
