//! When no DDC/CI request may be sent (decision 6; ADR 0004. Archived ADR 0223's
//! context records the DDC link resets that superseded archived ADR 0222.)
//!
//! On the Mac archived ADR 0222 tested, DDC requests sent while the console locked or
//! unlocked, or while a display woke, reset the display connection, and a
//! level written during the reset read back correctly and was then undone by
//! the display. So no DDC request, read or write, is sent while any of these
//! hold:
//!
//! - the console is locking, locked or unlocking;
//! - less than [`SETTLE`] has passed since an unlock, a wake, a
//!   reconfiguration or a cover's release, or since the display list last
//!   changed (same IDs and UUIDs, all awake);
//! - any display, or the system, is asleep;
//! - a privacy cover, Locked Use or a blackout is up;
//! - a desk lock-together lock is pending;
//! - a display configuration Muster asked for (a disconnect or reconnect,
//!   ADR 0017) is waiting or running.
//!
//! The pause starts at the first lock edge from any source: the session
//! poll, the lock hint, a Muster-issued lock, or a lock-together request sent
//! or received ([`Signal::Locking`], [`Signal::LockTogether`]). A
//! reconfiguration Muster issues itself pauses from before it is sent, not
//! from its callback ([`Signal::Configuring`]), and settles from its end.
//!
//! While paused, writes wait latest-wins in [`crate::control`] and reads
//! return the cached value marked stale ([`Quiet::ddc_read`]). Nothing here
//! schedules a read: there is no timer that polls DDC. DisplayServices and
//! gamma writes stop only under a cover ([`Quiet::frozen`]).

use std::time::Duration;

use crate::Mono;

/// How long the displays must stay as they are after a change before DDC is
/// used or a level is reapplied.
pub const SETTLE: Duration = Duration::from_secs(3);
/// Outside a verification, a display's DDC level is read at most once in
/// this long; a cached value older than this reads as stale.
pub const READ_BUDGET: Duration = Duration::from_secs(60);

/// What can hold the screen covered. While any is up, no monitor write of
/// any kind is issued (architecture §7.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cover {
    /// The privacy cover.
    Privacy,
    /// A Locked Use transaction.
    LockedUse,
    /// A device blackout.
    Blackout,
}

/// Why DDC is paused, in the order [`Quiet::ddc`] checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pause {
    Cover(Cover),
    /// A lock edge was seen and the lock is not confirmed yet.
    Locking,
    Locked,
    /// A desk lock-together lock is pending.
    LockTogether,
    /// A display configuration Muster asked for is waiting or running.
    Reconfiguring,
    /// The system or a display is asleep.
    Asleep,
    /// Within [`SETTLE`] of a change.
    Settling,
}

/// One online display as the helper sees it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Screen {
    /// `CGDirectDisplayID`, the live handle.
    pub id: u32,
    pub uuid: String,
    pub awake: bool,
}

/// What musterd observed, from `session_signals`, the helper's
/// reconfiguration callback, Locked Use and the desk.
#[derive(Clone, Debug, PartialEq)]
pub enum Signal {
    /// The console began to lock: a lock edge from the poll or the hint, or
    /// a lock Muster itself issues.
    Locking,
    Locked,
    Unlocked,
    WillSleep,
    Woke,
    /// The reconfiguration callback fired; the display list read after it.
    Reconfigured(Vec<Screen>),
    /// The display list read for any other reason (a re-read, a screen
    /// waking or sleeping).
    Screens(Vec<Screen>),
    Cover {
        cover: Cover,
        raised: bool,
    },
    /// A lock-together request was sent or received (`true`), or the lock it
    /// announced will not happen (`false`).
    LockTogether {
        pending: bool,
    },
    /// Muster is about to change the display configuration (`true`: a
    /// disconnect or reconnect is waiting or running), or has nothing left
    /// to change (`false`). The end settles like a reconfiguration.
    Configuring(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Console {
    Unlocked,
    Locking,
    Locked,
}

/// A DDC value read earlier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CachedRead {
    pub level: f32,
    pub read_at: Mono,
}

/// What a DDC read request gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReadDecision {
    /// Read the display now.
    Read,
    /// Answer with the cached level; `stale` when DDC is paused (by these
    /// rules, or by the display's breaker backing off) or the value is older
    /// than [`READ_BUDGET`].
    Cached { level: f32, stale: bool },
    /// Paused, and nothing was ever read.
    Unknown,
}

/// The DDC pause state of one Mac.
#[derive(Clone, Debug)]
pub struct Quiet {
    console: Console,
    sleeping: bool,
    covers: Vec<Cover>,
    lock_together: bool,
    configuring: bool,
    screens: Vec<Screen>,
    /// The last unlock, wake, reconfiguration or cover release.
    changed_at: Mono,
    /// When the display list last changed.
    steady_since: Mono,
}

impl Quiet {
    /// A gate that starts settling at `now`: musterd or the helper just
    /// started, so nothing is known to be steady yet.
    pub fn new(now: Mono) -> Quiet {
        Quiet {
            console: Console::Unlocked,
            sleeping: false,
            covers: Vec::new(),
            lock_together: false,
            configuring: false,
            screens: Vec::new(),
            changed_at: now,
            steady_since: now,
        }
    }

    pub fn signal(&mut self, signal: Signal, now: Mono) {
        match signal {
            Signal::Locking => {
                if self.console == Console::Unlocked {
                    self.console = Console::Locking;
                }
            }
            Signal::Locked => self.console = Console::Locked,
            Signal::Unlocked => {
                self.console = Console::Unlocked;
                self.changed_at = now;
            }
            Signal::WillSleep => self.sleeping = true,
            Signal::Woke => {
                self.sleeping = false;
                self.changed_at = now;
            }
            Signal::Reconfigured(screens) => {
                self.changed_at = now;
                self.set_screens(screens, now);
            }
            Signal::Screens(screens) => self.set_screens(screens, now),
            Signal::Cover { cover, raised } => {
                let held = self.covers.contains(&cover);
                if raised && !held {
                    self.covers.push(cover);
                    self.covers.sort();
                } else if !raised && held {
                    self.covers.retain(|c| *c != cover);
                    self.changed_at = now;
                }
            }
            Signal::LockTogether { pending } => self.lock_together = pending,
            Signal::Configuring(running) => {
                if self.configuring != running {
                    self.configuring = running;
                    self.changed_at = now;
                }
            }
        }
    }

    fn set_screens(&mut self, mut screens: Vec<Screen>, now: Mono) {
        screens.sort();
        if screens != self.screens {
            self.screens = screens;
            self.steady_since = now;
        }
    }

    /// Whether a DDC request may be sent now.
    pub fn ddc(&self, now: Mono) -> Result<(), Pause> {
        if let Some(cover) = self.frozen() {
            return Err(Pause::Cover(cover));
        }
        match self.console {
            Console::Locking => return Err(Pause::Locking),
            Console::Locked => return Err(Pause::Locked),
            Console::Unlocked => {}
        }
        if self.lock_together {
            return Err(Pause::LockTogether);
        }
        if self.configuring {
            return Err(Pause::Reconfiguring);
        }
        if self.asleep() {
            return Err(Pause::Asleep);
        }
        if now < self.settle_end() {
            return Err(Pause::Settling);
        }
        Ok(())
    }

    /// The cover that freezes every monitor write, DisplayServices and gamma
    /// included, if one is up.
    pub fn frozen(&self) -> Option<Cover> {
        self.covers.first().copied()
    }

    /// Whether the console is locking or locked.
    pub fn locked(&self) -> bool {
        self.console != Console::Unlocked
    }

    /// Whether levels may be reapplied: no cover, everything awake, no
    /// display configuration waiting or running, and the displays steady
    /// for [`SETTLE`]. A lock does not matter here; DDC still waits for
    /// [`Quiet::ddc`].
    pub fn settled(&self, now: Mono) -> bool {
        self.held().is_none() && now >= self.settle_end()
    }

    /// When the pause ends if settling is all that holds it and nothing else
    /// happens. Every other pause ends with a signal, so it gives `None`.
    pub fn opens_at(&self, now: Mono) -> Option<Mono> {
        match self.ddc(now) {
            Err(Pause::Settling) => Some(self.settle_end()),
            _ => None,
        }
    }

    /// When [`Quiet::settled`] turns true if nothing else happens: `now` if
    /// it already is, `None` while a cover, sleep or a display configuration
    /// holds it back.
    pub fn settles_at(&self, now: Mono) -> Option<Mono> {
        self.held().is_none().then(|| self.settle_end().max(now))
    }

    /// When the displays will have been steady for [`SETTLE`]: the last
    /// unlock, wake, reconfiguration, cover release, end of a configuration
    /// Muster asked for, or change in the display list, plus [`SETTLE`].
    /// Sleep and covers do not hold it back; the recovery of ADR 0017 and a
    /// helper restarting after a cover use it where the displays Muster
    /// disconnected may read asleep for as long as no display is left.
    pub fn steady_at(&self) -> Mono {
        self.settle_end()
    }

    /// What holds levels back until a signal ends it, if anything.
    fn held(&self) -> Option<Pause> {
        if let Some(cover) = self.frozen() {
            Some(Pause::Cover(cover))
        } else if self.configuring {
            Some(Pause::Reconfiguring)
        } else if self.asleep() {
            Some(Pause::Asleep)
        } else {
            None
        }
    }

    /// The answer to a DDC read request: a read only when DDC may be used and
    /// the cached value is older than [`READ_BUDGET`].
    pub fn ddc_read(&self, cached: Option<CachedRead>, now: Mono) -> ReadDecision {
        match (self.ddc(now), cached) {
            (Err(_), Some(cached)) => ReadDecision::Cached {
                level: cached.level,
                stale: true,
            },
            (Err(_), None) => ReadDecision::Unknown,
            (Ok(()), Some(cached)) if now.since(cached.read_at) < READ_BUDGET => {
                ReadDecision::Cached {
                    level: cached.level,
                    stale: false,
                }
            }
            (Ok(()), _) => ReadDecision::Read,
        }
    }

    fn asleep(&self) -> bool {
        self.sleeping || self.screens.iter().any(|s| !s.awake)
    }

    fn settle_end(&self) -> Mono {
        self.changed_at.max(self.steady_since).after(SETTLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{Appeared, Caps, Controller, Phase, Saved};
    use crate::restore::Record;

    const A: &str = "0A000000-0000-4000-8000-00000000000A";
    const B: &str = "0B000000-0000-4000-8000-00000000000B";

    fn at(seconds: f64) -> Mono {
        Mono((seconds * 1000.0).round() as u64)
    }

    fn screen(id: u32, uuid: &str, awake: bool) -> Screen {
        Screen {
            id,
            uuid: uuid.into(),
            awake,
        }
    }

    fn two_awake() -> Vec<Screen> {
        vec![screen(1, A, true), screen(2, B, true)]
    }

    #[test]
    fn no_ddc_near_lock_unlock_wake() {
        let mut quiet = Quiet::new(at(0.0));
        quiet.signal(Signal::Screens(two_awake()), at(0.0));
        assert_eq!(quiet.ddc(at(2.9)), Err(Pause::Settling), "start settles");
        assert_eq!(quiet.ddc(at(3.0)), Ok(()));

        // The first lock edge pauses, before the poll confirms the lock.
        quiet.signal(Signal::Locking, at(10.0));
        assert_eq!(quiet.ddc(at(10.0)), Err(Pause::Locking));
        quiet.signal(Signal::Locked, at(10.25));
        assert_eq!(quiet.ddc(at(15.0)), Err(Pause::Locked));
        assert!(quiet.locked());
        quiet.signal(Signal::Unlocked, at(20.0));
        assert_eq!(quiet.ddc(at(22.9)), Err(Pause::Settling), "unlocking");
        assert_eq!(quiet.opens_at(at(22.9)), Some(at(23.0)));
        assert_eq!(quiet.ddc(at(23.0)), Ok(()));

        // Sleep and wake.
        quiet.signal(Signal::WillSleep, at(30.0));
        assert_eq!(quiet.ddc(at(35.0)), Err(Pause::Asleep));
        assert_eq!(quiet.opens_at(at(35.0)), None, "only a signal ends it");
        quiet.signal(Signal::Woke, at(40.0));
        assert_eq!(quiet.ddc(at(42.0)), Err(Pause::Settling));
        assert_eq!(quiet.ddc(at(43.0)), Ok(()));

        // A reconfiguration counts even when the list reads the same.
        quiet.signal(Signal::Reconfigured(two_awake()), at(50.0));
        assert_eq!(quiet.ddc(at(52.0)), Err(Pause::Settling));
        assert_eq!(quiet.ddc(at(53.0)), Ok(()));

        // One display asleep pauses; its wake changes the list and settles.
        quiet.signal(
            Signal::Screens(vec![screen(1, A, true), screen(2, B, false)]),
            at(60.0),
        );
        assert_eq!(quiet.ddc(at(60.5)), Err(Pause::Asleep));
        quiet.signal(Signal::Screens(two_awake()), at(61.0));
        assert_eq!(quiet.ddc(at(63.9)), Err(Pause::Settling));
        assert_eq!(quiet.ddc(at(64.0)), Ok(()));

        // A display returning under a new ID is a change.
        quiet.signal(
            Signal::Screens(vec![screen(1, A, true), screen(7, B, true)]),
            at(65.0),
        );
        assert_eq!(quiet.ddc(at(67.0)), Err(Pause::Settling));

        // Covers pause DDC and freeze every write; their release settles.
        quiet.signal(
            Signal::Cover {
                cover: Cover::LockedUse,
                raised: true,
            },
            at(70.0),
        );
        assert_eq!(quiet.ddc(at(75.0)), Err(Pause::Cover(Cover::LockedUse)));
        assert_eq!(quiet.frozen(), Some(Cover::LockedUse));
        assert!(!quiet.settled(at(75.0)));
        quiet.signal(
            Signal::Cover {
                cover: Cover::LockedUse,
                raised: false,
            },
            at(80.0),
        );
        assert_eq!(quiet.frozen(), None);
        assert_eq!(quiet.ddc(at(82.0)), Err(Pause::Settling));
        assert_eq!(quiet.ddc(at(83.0)), Ok(()));

        // A lock-together request pauses at once.
        quiet.signal(Signal::LockTogether { pending: true }, at(90.0));
        assert_eq!(quiet.ddc(at(90.0)), Err(Pause::LockTogether));
        quiet.signal(Signal::LockTogether { pending: false }, at(91.0));
        assert_eq!(quiet.ddc(at(91.0)), Ok(()));

        // A lock alone does not freeze DisplayServices or gamma writes.
        quiet.signal(Signal::Locked, at(100.0));
        assert_eq!(quiet.frozen(), None);
        assert!(quiet.settled(at(100.0)));
        assert_eq!(quiet.ddc(at(100.0)), Err(Pause::Locked));
    }

    /// ADR 0017: a display configuration Muster asks for pauses DDC from
    /// before it is sent, however long it runs, and holds reapplies back;
    /// its end settles as a reconfiguration does. Only a signal ends the
    /// pause, so no wake-up is asked for meanwhile.
    #[test]
    fn a_configuration_muster_asks_for_pauses_ddc_until_it_settles() {
        let mut quiet = Quiet::new(at(0.0));
        quiet.signal(Signal::Screens(two_awake()), at(0.0));
        assert_eq!(quiet.ddc(at(10.0)), Ok(()));
        quiet.signal(Signal::Configuring(true), at(10.0));
        assert_eq!(quiet.ddc(at(10.0)), Err(Pause::Reconfiguring));
        assert_eq!(quiet.ddc(at(30.0)), Err(Pause::Reconfiguring));
        assert!(!quiet.settled(at(30.0)));
        assert_eq!(quiet.opens_at(at(30.0)), None);
        assert_eq!(quiet.settles_at(at(30.0)), None);
        // Said again, it changes nothing.
        quiet.signal(Signal::Configuring(true), at(31.0));
        quiet.signal(Signal::Configuring(false), at(32.0));
        assert_eq!(quiet.ddc(at(34.9)), Err(Pause::Settling));
        assert_eq!(quiet.opens_at(at(34.9)), Some(at(35.0)));
        assert_eq!(quiet.settles_at(at(34.9)), Some(at(35.0)));
        assert_eq!(quiet.ddc(at(35.0)), Ok(()));
        assert!(quiet.settled(at(35.0)));
        quiet.signal(Signal::Configuring(false), at(40.0));
        assert_eq!(quiet.ddc(at(40.0)), Ok(()), "no change, no settle");
    }

    /// ADR 0017: `steady_at` moves with every change that settles, and
    /// sleep does not hold it back.
    #[test]
    fn steady_at_ignores_sleep_but_not_changes() {
        let mut quiet = Quiet::new(at(0.0));
        assert_eq!(quiet.steady_at(), at(3.0));
        quiet.signal(Signal::Screens(two_awake()), at(1.0));
        assert_eq!(quiet.steady_at(), at(4.0));
        // A display asleep: DDC and reapplies wait, the steady time does not.
        quiet.signal(
            Signal::Screens(vec![screen(1, A, true), screen(2, B, false)]),
            at(10.0),
        );
        quiet.signal(Signal::WillSleep, at(11.0));
        assert_eq!(quiet.settles_at(at(20.0)), None);
        assert_eq!(quiet.steady_at(), at(13.0));
        quiet.signal(Signal::Woke, at(30.0));
        assert_eq!(quiet.steady_at(), at(33.0));
        quiet.signal(Signal::Reconfigured(two_awake()), at(40.0));
        assert_eq!(quiet.steady_at(), at(43.0));
        quiet.signal(Signal::Configuring(true), at(50.0));
        quiet.signal(Signal::Configuring(false), at(52.0));
        assert_eq!(quiet.steady_at(), at(55.0));
        quiet.signal(Signal::Locked, at(60.0));
        quiet.signal(Signal::Unlocked, at(61.0));
        assert_eq!(quiet.steady_at(), at(64.0));
    }

    #[test]
    fn reads_are_cached_and_stale_while_paused() {
        let mut quiet = Quiet::new(at(0.0));
        let cached = CachedRead {
            level: 0.4,
            read_at: at(5.0),
        };
        assert_eq!(quiet.ddc_read(None, at(1.0)), ReadDecision::Unknown);
        assert_eq!(quiet.ddc_read(None, at(4.0)), ReadDecision::Read);
        assert_eq!(
            quiet.ddc_read(Some(cached), at(30.0)),
            ReadDecision::Cached {
                level: 0.4,
                stale: false
            }
        );
        assert_eq!(quiet.ddc_read(Some(cached), at(65.0)), ReadDecision::Read);
        quiet.signal(Signal::Locked, at(66.0));
        assert_eq!(
            quiet.ddc_read(Some(cached), at(67.0)),
            ReadDecision::Cached {
                level: 0.4,
                stale: true
            }
        );
    }

    /// No timer reads DDC (decision 6): with displays attached and the
    /// console locking, waking and settling for ten minutes, nothing asks for
    /// a DDC operation unless a person or a stored level does, and no wake-up
    /// is requested when nothing waits.
    #[test]
    fn no_timer_reads() {
        let mut quiet = Quiet::new(at(0.0));
        quiet.signal(Signal::Screens(two_awake()), at(0.0));
        let mut control = Controller::default();
        let ddc = Caps {
            display_services: false,
            ddc: true,
            gamma: true,
        };
        let none = Record::default();
        control.attach(A, ddc, Saved::default(), Appeared::AtStart, &none);
        control.attach(B, ddc, Saved::default(), Appeared::AtStart, &none);

        let mut operations = 0;
        let mut tenth = 0u64;
        while tenth < 6000 {
            let now = Mono(tenth * 100);
            match tenth {
                1200 => quiet.signal(Signal::Locking, now),
                1210 => quiet.signal(Signal::Locked, now),
                1800 => quiet.signal(Signal::Unlocked, now),
                2400 => quiet.signal(Signal::WillSleep, now),
                3000 => quiet.signal(Signal::Woke, now),
                3600 => quiet.signal(Signal::Reconfigured(two_awake()), now),
                _ => {}
            }
            operations += control.next_writes(&quiet, now).len();
            assert_eq!(control.next_due(&quiet, now), None, "at {now:?}");
            tenth += 1;
        }
        assert_eq!(operations, 0, "no DDC traffic without a request");

        // Reads happen only when asked, and at most once a minute.
        let now = at(600.0);
        assert_eq!(control.ddc_read(A, &quiet, now), Some(ReadDecision::Read));
        control.observed(A, 0.3, now);
        assert_eq!(
            control.ddc_read(A, &quiet, at(620.0)),
            Some(ReadDecision::Cached {
                level: 0.3,
                stale: false
            })
        );
        quiet.signal(Signal::Locked, at(630.0));
        assert_eq!(
            control.ddc_read(A, &quiet, at(631.0)),
            Some(ReadDecision::Cached {
                level: 0.3,
                stale: true
            })
        );

        // A commit while paused waits, and the wake-up it asks for is the
        // end of the settle window, not a period.
        control.set_level(A, 0.5, Phase::Commit, at(632.0)).unwrap();
        assert!(control.next_writes(&quiet, at(633.0)).is_empty());
        assert_eq!(control.next_due(&quiet, at(633.0)), None, "locked");
        quiet.signal(Signal::Unlocked, at(640.0));
        assert_eq!(control.next_due(&quiet, at(640.0)), Some(at(643.0)));
        assert_eq!(control.next_writes(&quiet, at(643.0)).len(), 1);
    }
}
