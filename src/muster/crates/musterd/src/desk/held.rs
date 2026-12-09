//! The crash-recovery file `desk.held` (ADR 0429; DESK_INPUT_SPEC R144;
//! desk-and-displays §5.7).
//!
//! The target engine's `CrashJournal` (ADR 0423) decides when the set of
//! injected modifiers and buttons changed and what the file holds; this
//! module writes it in musterd's state directory, atomically (a temporary
//! file renamed over it) and without fsync, and reads it back on the next
//! adapter start, before anything is armed, so `recover` can put up what a
//! crash or `SIGKILL` left down. The file is emptied after a recovery and
//! after an orderly stop, which releases everything (R41, R144).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use muster_desk::TargetEngine;
use muster_desk::policy::{CrashJournal, CrashRecord};

/// The file name in the state directory.
pub const FILE: &str = "desk.held";

pub(crate) struct HeldFile {
    path: PathBuf,
    journal: CrashJournal,
}

impl HeldFile {
    pub(crate) fn new(dir: &Path) -> HeldFile {
        HeldFile {
            path: dir.join(FILE),
            journal: CrashJournal::default(),
        }
    }

    /// What an earlier run left: an empty record when there is no file or
    /// it is empty, `None` when it cannot be read or is not a record (then
    /// `recover` checks every modifier and button, which is safe).
    pub(crate) fn read(&self) -> Option<CrashRecord> {
        match std::fs::read(&self.path) {
            Ok(bytes) => CrashRecord::decode(&bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => Some(CrashRecord::EMPTY),
            Err(error) => {
                log::warn!("desk: {} not read: {error}", self.path.display());
                None
            }
        }
    }

    /// Rewrites the file when the target engine's set of injected
    /// modifiers and buttons changed (R144).
    pub(crate) fn observe(&mut self, target: &TargetEngine) {
        if let Some(bytes) = self.journal.observe(CrashRecord::of(target)) {
            self.write(&bytes);
        }
    }

    /// Empties the file: after a recovery, and after an orderly stop.
    pub(crate) fn clear(&mut self) {
        self.journal.reset();
        self.write(&[]);
    }

    fn write(&self, bytes: &[u8]) {
        let temporary = self.path.with_extension("held.tmp");
        let written = std::fs::write(&temporary, bytes)
            .and_then(|()| std::fs::rename(&temporary, &self.path));
        if let Err(error) = written {
            log::warn!("desk: {} not written: {error}", self.path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use muster_core::DeviceId;
    use muster_desk::event::{
        DeskBody, DeskEvent, Epoch, KeyCode, KeyboardType, LayoutClass, Locks, Modifiers,
        SourceTime,
    };
    use muster_desk::policy::recover;
    use muster_desk::validate::Gates;
    use muster_desk::{Modifier, TargetConfig};

    use super::*;
    use crate::desk::fake::{FakeAdapter, Injected};

    const MAC_A: DeviceId = DeviceId([1; 32]);
    const MAC_B: DeviceId = DeviceId([2; 32]);
    const EPOCH: Epoch = Epoch([4; 16]);

    fn left_shift(down: bool, sequence: u64) -> DeskEvent {
        DeskEvent {
            epoch: EPOCH,
            generation: 1,
            sequence,
            t_source: SourceTime(sequence * 1000),
            body: DeskBody::Key {
                code: KeyCode::new(muster_desk::keymap::PAGE_KEYBOARD, 0xE1),
                down,
                repeat: false,
                mods: Modifiers::EMPTY,
                locks: Locks::default(),
                kbd: KeyboardType {
                    raw: 40,
                    class: LayoutClass::Ansi,
                },
            },
        }
    }

    /// The file follows the injected modifiers, survives as a record, and
    /// the next start puts up what the system still holds down, then
    /// empties it (R144).
    #[test]
    fn crash_record_is_written_on_change_and_replayed() {
        let dir = tempfile::tempdir().unwrap();
        let mut held = HeldFile::new(dir.path());
        assert_eq!(held.read(), Some(CrashRecord::EMPTY), "no file yet");

        let mut shim = FakeAdapter::ready(vec![]);
        let mut target = TargetEngine::new(MAC_B, TargetConfig::default());
        target.open_stream(&mut shim, &MAC_A, EPOCH, 1, 1).unwrap();
        target
            .receive(
                &mut shim,
                &Gates::OPEN,
                &[],
                &MAC_A,
                &left_shift(true, 1),
                0,
                2,
            )
            .unwrap();
        held.observe(&target);
        let record = held.read().expect("a record");
        assert!(record.modifiers.contains(Modifier::LeftShift), "{record:?}");

        // musterd was killed with Shift down: the next start finds it still
        // down in the system and not physically pressed.
        let left_shift_vk = muster_desk::keymap::macos::reverse(KeyCode::new(
            muster_desk::keymap::PAGE_KEYBOARD,
            0xE1,
        ))
        .unwrap();
        let mut next = FakeAdapter::ready(vec![]).with_stuck_keys(&[left_shift_vk]);
        let log = next.log();
        let repaired = recover(&mut next, held.read());
        assert_eq!(repaired.keys, 1);
        assert_eq!(
            *log.lock().unwrap(),
            vec![Injected::RepairUp {
                code: left_shift_vk
            }]
        );
        held.clear();
        assert_eq!(held.read(), Some(CrashRecord::EMPTY));

        // An unchanged set is not written again; a released one empties
        // the file.
        target
            .receive(
                &mut shim,
                &Gates::OPEN,
                &[],
                &MAC_A,
                &left_shift(false, 2),
                0,
                3,
            )
            .unwrap();
        held.observe(&target);
        assert_eq!(held.read(), Some(CrashRecord::EMPTY));
    }

    /// A file that is not a record is read as "check everything".
    #[test]
    fn unreadable_record_checks_everything() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), b"garbage").unwrap();
        assert_eq!(HeldFile::new(dir.path()).read(), None);
    }
}
