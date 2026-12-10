//! The desk's run register (ADR 0425).
//!
//! Whether a Mac takes part in the desk is its own local switch
//! (`DeskPolicy.enabled`, never replicated) and `run.active`, this
//! register. The register is replicated last-writer-wins on its
//! [`Stamp`] inside every `DeskDoc` and has no authority: it can only stop
//! the desk or start a new activation, never widen what a Mac allows.
//!
//! It has two writers:
//!
//! - the release chord, which writes `active = false` with reason
//!   [`RunReason::Chord`] and keeps the epoch ([`RunRegister::chord`]);
//! - Resume after such a stop, which writes `active = true` with a newly
//!   minted [`Epoch`] ([`RunRegister::resume`]). A new epoch is a new R14
//!   activation: every stream of an older epoch is refused (`STALE_EPOCH`)
//!   and ends.
//!
//! Every local write takes a stamp above the highest lamport this Mac has
//! seen in any run stamp, so a stale or hostile stop never outranks the
//! owner's Resume; a write that would reach `2^62` is refused instead.
//! Received run stamps at or above `2^62` are protocol errors and never
//! raise the highest seen value.
//!
//! A run value is accepted only inside a `DeskDoc` from a connection peer
//! that is a desk candidate holding an entry on this Mac; that gate is the
//! daemon's. The register remembers who delivered the value it holds
//! ([`Delivery`]): a stop is shown as delivered by that peer, "via" it when
//! the stamp's author differs, because the author is an unauthenticated
//! tie-break. A value restored without that record is never shown as this
//! Mac's.

use std::fmt;

use muster_core::DeviceId;

use crate::doc::{Stamp, StampError};
use crate::event::Epoch;

/// Why the run register holds its value. The wire carries the shared desk
/// reason code; values this version does not write are kept as they came.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunReason {
    /// Running, or never written.
    None,
    /// Stopped by the release chord on some Mac (R90).
    Chord,
    /// Another reason code, kept unchanged when the value is relayed.
    Other(u32),
}

/// The replicated run value (`DeskDoc.run`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub stamp: Stamp,
    pub active: bool,
    /// The desk activation, a 16-byte UUID (R14).
    pub epoch: Epoch,
    pub reason: RunReason,
}

impl Run {
    /// The value before anyone wrote it: running, in the nil epoch, which
    /// every Mac shares until the first Resume, with the lowest stamp, so
    /// any written value replaces it.
    pub const INITIAL: Run = Run {
        stamp: Stamp::ZERO,
        active: true,
        epoch: Epoch([0; 16]),
        reason: RunReason::None,
    };
}

/// A new epoch from 16 random bytes: a version 4 UUID, which is never the
/// nil epoch of [`Run::INITIAL`]. The caller supplies the randomness, so
/// this crate stays free of OS calls.
pub fn mint_epoch(random: [u8; 16]) -> Epoch {
    let mut bytes = random;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Epoch(bytes)
}

/// Who handed this Mac the run value it holds, for "stopped by" and "via".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Delivery {
    /// The initial value, or a value this Mac wrote.
    Here,
    /// The connection peer that delivered it.
    Peer(DeviceId),
    /// Restored from a store that did not keep who delivered it. Shown
    /// without a Mac, never as this Mac, whoever the stamp names.
    Unknown,
}

/// Why a local run write was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunError {
    Stamp(StampError),
    /// Resume is for a stopped desk; a running one keeps its epoch.
    AlreadyActive,
    /// Resume needs an epoch other than the current one and the nil epoch.
    EpochNotFresh,
}

impl From<StampError> for RunError {
    fn from(error: StampError) -> RunError {
        RunError::Stamp(error)
    }
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Stamp(error) => write!(f, "{error}"),
            RunError::AlreadyActive => f.write_str("the desk is already running"),
            RunError::EpochNotFresh => f.write_str("resume needs a new epoch"),
        }
    }
}

impl std::error::Error for RunError {}

/// What adopting a received run value changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transition {
    pub was_active: bool,
    pub active: bool,
    pub epoch_changed: bool,
}

impl Transition {
    /// The desk stopped: this Mac's streams end and its tiles become
    /// traversable for others.
    pub fn stopped(&self) -> bool {
        self.was_active && !self.active
    }

    /// The desk started again (a Resume elsewhere).
    pub fn started(&self) -> bool {
        !self.was_active && self.active
    }

    /// Every admitted stream ends: the desk stopped, or a new activation
    /// fences the old epoch.
    pub fn ends_streams(&self) -> bool {
        self.epoch_changed || self.stopped()
    }
}

/// The outcome of merging a received run value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunMerge {
    /// The received stamp is lower; this Mac keeps its value (and may send
    /// it back).
    Older,
    /// The same stamp; nothing changes.
    Same,
    /// The received value replaced this Mac's.
    Adopted(Transition),
}

/// This Mac's copy of the run register.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRegister {
    run: Run,
    /// The highest lamport seen in any bounded run stamp, local or received.
    highest: u64,
    /// Who delivered the held value.
    delivered_by: Delivery,
}

impl Default for RunRegister {
    fn default() -> RunRegister {
        RunRegister::new()
    }
}

impl RunRegister {
    pub fn new() -> RunRegister {
        RunRegister {
            run: Run::INITIAL,
            highest: 0,
            delivered_by: Delivery::Here,
        }
    }

    /// The register as the store last held it, with who delivered the
    /// value as [`RunRegister::delivered_by`] reported it then
    /// ([`Delivery::Unknown`] if the store did not keep it).
    pub fn restore(run: Run, delivered_by: Delivery) -> Result<RunRegister, StampError> {
        run.stamp.check()?;
        Ok(RunRegister {
            run,
            highest: run.stamp.lamport,
            delivered_by,
        })
    }

    pub fn run(&self) -> &Run {
        &self.run
    }

    pub fn active(&self) -> bool {
        self.run.active
    }

    pub fn epoch(&self) -> Epoch {
        self.run.epoch
    }

    pub fn highest_seen(&self) -> u64 {
        self.highest
    }

    /// Who delivered the held value. The UI attributes a stop to this
    /// peer, never to the stamp's author alone.
    pub fn delivered_by(&self) -> Delivery {
        self.delivered_by
    }

    /// Whether the desk runs in `epoch`: an `Enter` or event of any other
    /// epoch is stale (`STALE_EPOCH`), and nothing is admitted while the
    /// desk is stopped.
    pub fn admits(&self, epoch: Epoch) -> bool {
        self.run.active && self.run.epoch == epoch
    }

    /// The release chord on this Mac (R90): the desk stops everywhere.
    /// The epoch is kept; there is no automatic resume. The local half of
    /// the chord (ending this Mac's streams, revoking visitors) never
    /// depends on this write succeeding.
    pub fn chord(&mut self, this: DeviceId) -> Result<Run, StampError> {
        let stamp = Stamp::next(self.highest, this)?;
        self.write(Run {
            stamp,
            active: false,
            epoch: self.run.epoch,
            reason: RunReason::Chord,
        });
        Ok(self.run)
    }

    /// Resume after a stop, on a Mac whose own switch is on (the caller
    /// checks that): a new activation in `fresh`, a newly minted epoch (see
    /// [`mint_epoch`]), stamped above every lamport this Mac has seen.
    pub fn resume(&mut self, this: DeviceId, fresh: Epoch) -> Result<Run, RunError> {
        if self.run.active {
            return Err(RunError::AlreadyActive);
        }
        if fresh == self.run.epoch || fresh == Run::INITIAL.epoch {
            return Err(RunError::EpochNotFresh);
        }
        let stamp = Stamp::next(self.highest, this)?;
        self.write(Run {
            stamp,
            active: true,
            epoch: fresh,
            reason: RunReason::None,
        });
        Ok(self.run)
    }

    /// Merges a run value that `peer`, the authenticated connection peer,
    /// delivered. A stamp at or above `2^62` is a protocol error: the frame
    /// is dropped and nothing changes.
    pub fn merge(&mut self, peer: DeviceId, incoming: Run) -> Result<RunMerge, StampError> {
        incoming.stamp.check()?;
        self.highest = self.highest.max(incoming.stamp.lamport);
        Ok(match incoming.stamp.cmp(&self.run.stamp) {
            std::cmp::Ordering::Less => RunMerge::Older,
            std::cmp::Ordering::Equal => RunMerge::Same,
            std::cmp::Ordering::Greater => {
                let transition = Transition {
                    was_active: self.run.active,
                    active: incoming.active,
                    epoch_changed: incoming.epoch != self.run.epoch,
                };
                self.run = incoming;
                self.delivered_by = Delivery::Peer(peer);
                RunMerge::Adopted(transition)
            }
        })
    }

    fn write(&mut self, run: Run) {
        self.highest = self.highest.max(run.stamp.lamport);
        self.run = run;
        self.delivered_by = Delivery::Here;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::LAMPORT_CEILING;
    use crate::event::{DeskBody, DeskEvent, SourceTime};
    use crate::validate::{DropReason, Gates, StreamState};

    // Mac-A, Mac-B, Mac-C.
    const A: DeviceId = DeviceId([1; 32]);
    const B: DeviceId = DeviceId([2; 32]);
    const C: DeviceId = DeviceId([3; 32]);

    fn held(epoch: Epoch, generation: u64, sequence: u64) -> DeskEvent {
        DeskEvent {
            epoch,
            generation,
            sequence,
            t_source: SourceTime(sequence),
            body: DeskBody::Held,
        }
    }

    #[test]
    fn chord_writes_inactive() {
        let mut on_a = RunRegister::new();
        let before = on_a.epoch();
        let stop = on_a.chord(A).unwrap();
        assert!(!stop.active);
        assert_eq!(stop.reason, RunReason::Chord);
        assert_eq!(stop.epoch, before, "the chord keeps the epoch");
        assert_eq!(
            stop.stamp,
            Stamp {
                lamport: 1,
                author: A
            }
        );
        assert!(!on_a.active());
        assert!(!on_a.admits(before), "nothing is admitted while stopped");
        assert_eq!(on_a.delivered_by(), Delivery::Here);

        // Every member that receives the stop stops too, and attributes it
        // to the connection peer that delivered it.
        let mut on_b = RunRegister::new();
        let merged = on_b.merge(A, stop).unwrap();
        let RunMerge::Adopted(transition) = merged else {
            panic!("the stop was not adopted: {merged:?}");
        };
        assert!(transition.stopped() && transition.ends_streams());
        assert!(!transition.epoch_changed);
        assert!(!on_b.active());
        assert_eq!(on_b.delivered_by(), Delivery::Peer(A));
        // Relayed through Mac-B, Mac-C shows it as delivered by Mac-B
        // ("via"), the author being only a tie-break.
        let mut on_c = RunRegister::new();
        on_c.merge(B, *on_b.run()).unwrap();
        assert_eq!(on_c.delivered_by(), Delivery::Peer(B));
        assert_eq!(on_c.run().stamp.author, A);
        assert_eq!(on_c.merge(B, stop).unwrap(), RunMerge::Same);

        // The chord writes again on every press, always inactive.
        let again = on_a.chord(A).unwrap();
        assert!(!again.active && again.stamp > stop.stamp);
    }

    #[test]
    fn resume_mints_new_epoch() {
        let mut register = RunRegister::new();
        assert_eq!(
            register.resume(A, mint_epoch([9; 16])),
            Err(RunError::AlreadyActive),
            "a running desk keeps its epoch"
        );
        let stop = register.chord(A).unwrap();
        let old = register.epoch();
        assert_eq!(register.resume(A, old), Err(RunError::EpochNotFresh));
        assert_eq!(
            register.resume(A, Epoch([0; 16])),
            Err(RunError::EpochNotFresh)
        );

        let fresh = mint_epoch([0; 16]);
        assert_ne!(fresh, Epoch([0; 16]), "a minted epoch is never nil");
        assert_eq!(fresh.0[6] >> 4, 4, "version 4 UUID");
        assert_eq!(fresh.0[8] >> 6, 0b10, "RFC 4122 variant");
        let run = register.resume(B, fresh).unwrap();
        assert!(run.active && register.active());
        assert_eq!(run.epoch, fresh);
        assert_ne!(run.epoch, old);
        assert_eq!(run.reason, RunReason::None);
        assert!(run.stamp > stop.stamp);
        assert!(register.admits(fresh) && !register.admits(old));

        // A member that held the stop adopts the new activation.
        let mut other = RunRegister::new();
        other.merge(A, stop).unwrap();
        let RunMerge::Adopted(transition) = other.merge(B, run).unwrap() else {
            panic!("resume was not adopted");
        };
        assert!(transition.started() && transition.epoch_changed);
        assert!(other.admits(fresh));
    }

    #[test]
    fn resume_writes_above_highest_seen_stamp() {
        let mut register = RunRegister::new();
        register.chord(A).unwrap();
        register.resume(A, mint_epoch([1; 16])).unwrap();
        assert_eq!(register.run().stamp.lamport, 2);

        // A member writes a stop with a far higher lamport: a stale or
        // hostile stamp. Resume still wins, because it writes above it.
        let hostile = Run {
            stamp: Stamp {
                lamport: 1 << 40,
                author: C,
            },
            active: false,
            epoch: register.epoch(),
            reason: RunReason::Chord,
        };
        let mut elsewhere = RunRegister::new();
        elsewhere.merge(C, hostile).unwrap();
        register.merge(C, hostile).unwrap();
        assert!(!register.active());
        let resumed = register.resume(A, mint_epoch([2; 16])).unwrap();
        assert_eq!(resumed.stamp.lamport, (1 << 40) + 1);
        assert!(matches!(
            elsewhere.merge(A, resumed).unwrap(),
            RunMerge::Adopted(_)
        ));
        assert!(elsewhere.active());

        // An older value does not lower what was seen.
        let stale = Run {
            stamp: Stamp {
                lamport: 7,
                author: B,
            },
            ..hostile
        };
        assert_eq!(register.merge(B, stale).unwrap(), RunMerge::Older);
        assert_eq!(register.highest_seen(), (1 << 40) + 1);

        // A stamp at the ceiling is a protocol error and is not "seen".
        let over = Run {
            stamp: Stamp {
                lamport: LAMPORT_CEILING,
                author: C,
            },
            ..hostile
        };
        assert_eq!(
            register.merge(C, over),
            Err(StampError::AboveCeiling(LAMPORT_CEILING))
        );
        assert!(register.active());
        assert_eq!(register.highest_seen(), (1 << 40) + 1);

        // Just below the ceiling it is accepted, and then no Mac can write
        // above it: Resume is refused rather than written at the ceiling.
        let top = Run {
            stamp: Stamp {
                lamport: LAMPORT_CEILING - 1,
                author: C,
            },
            ..hostile
        };
        register.merge(C, top).unwrap();
        assert!(!register.active());
        assert_eq!(
            register.resume(A, mint_epoch([3; 16])),
            Err(RunError::Stamp(StampError::CeilingReached))
        );
        assert_eq!(register.chord(A), Err(StampError::CeilingReached));
    }

    #[test]
    fn restore_keeps_who_delivered_the_value() {
        // Mac-B's chord reaches Mac-A through Mac-C; then Mac-A restarts.
        let mut on_b = RunRegister::new();
        let stop = on_b.chord(B).unwrap();
        let mut on_a = RunRegister::new();
        on_a.merge(C, stop).unwrap();
        let restored = RunRegister::restore(*on_a.run(), on_a.delivered_by()).unwrap();
        assert_eq!(restored, on_a);
        assert_eq!(restored.delivered_by(), Delivery::Peer(C));
        assert_eq!(restored.highest_seen(), 1);

        // A store that did not keep the deliverer restores it as unknown,
        // not as written here, even when the stamp names this Mac: the
        // author is only a tie-break.
        let named_a = Run {
            stamp: Stamp {
                lamport: 4,
                author: A,
            },
            ..stop
        };
        let unknown = RunRegister::restore(named_a, Delivery::Unknown).unwrap();
        assert_eq!(unknown.delivered_by(), Delivery::Unknown);
        assert!(!unknown.active());

        // A write after the restart goes above the restored stamp and is
        // this Mac's own.
        let mut resumed = unknown;
        let run = resumed.resume(A, mint_epoch([6; 16])).unwrap();
        assert_eq!(run.stamp.lamport, 5);
        assert_eq!(resumed.delivered_by(), Delivery::Here);

        // A stored stamp outside the bounds is refused.
        let over = Run {
            stamp: Stamp {
                lamport: LAMPORT_CEILING,
                author: B,
            },
            ..stop
        };
        assert_eq!(
            RunRegister::restore(over, Delivery::Peer(B)),
            Err(StampError::AboveCeiling(LAMPORT_CEILING))
        );
    }

    #[test]
    fn epoch_change_kills_old_streams() {
        let mut target = RunRegister::new();
        let first = target.epoch();
        // A stream admitted on this Mac in the current activation.
        let mut stream = StreamState::new(first, 1);
        let event = held(first, 1, 1);
        let admission = stream
            .check(&Gates::OPEN, &[], &event, 16)
            .expect("in-epoch event passes");
        stream.commit(&event, &admission);

        // Another Mac stops the desk with the chord and then resumes it.
        let mut source = RunRegister::new();
        let stop = source.chord(B).unwrap();
        let RunMerge::Adopted(stopped) = target.merge(B, stop).unwrap() else {
            panic!("stop not adopted");
        };
        assert!(stopped.ends_streams() && !stopped.epoch_changed);
        let second = mint_epoch([5; 16]);
        let resumed = source.resume(B, second).unwrap();
        let RunMerge::Adopted(started) = target.merge(B, resumed).unwrap() else {
            panic!("resume not adopted");
        };
        assert!(started.epoch_changed && started.ends_streams());

        // The old activation is refused at admission (STALE_EPOCH) ...
        assert!(!target.admits(first));
        assert!(target.admits(second));
        // ... and anything still in flight for it is dropped once the
        // target re-arms its streams in the new epoch.
        stream.rearm(target.epoch(), 2);
        assert_eq!(
            stream.check(&Gates::OPEN, &[], &held(first, 2, 2), 16),
            Err(DropReason::WrongEpoch)
        );
        assert!(
            stream
                .check(&Gates::OPEN, &[], &held(second, 2, 1), 16)
                .is_ok()
        );
    }
}
