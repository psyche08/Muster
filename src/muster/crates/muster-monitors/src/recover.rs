//! Reconnecting a display when none is left active (ADR 0017).
//!
//! The last-display guard ([`crate::disconnect::guard`]) holds only at the
//! moment of a disconnect. If the displays that stayed go away later (the
//! last external display unplugged while the built-in one is disconnected,
//! or a lid closed), the Mac is left with no active display and no menu bar
//! to reconnect from. The owner decided on 2026-12-10 that musterd then
//! recovers by itself. This module decides when, and which display; musterd's
//! monitors actor reads the clock, the session, the HID idle time and the
//! helper's display lists, and asks the helper.
//!
//! An **episode** opens at the first successful display list that shows no
//! display active while the disconnected list is not empty, and no display
//! Muster did not disconnect is merely asleep ([`stranded`]). It closes at the
//! first list that shows a display active, or such a display asleep (it wakes
//! by itself), or when nothing is left disconnected.
//!
//! Within an episode a display is reconnected only when all of this holds
//! ([`Recovery::step`]):
//!
//! - no display configuration of any source is queued or running, the helper
//!   runs with the configuration call and has listed the displays, the
//!   session is known, on the console, logged in and awake, no cover is up,
//!   and the helper has not just refused because a display is active;
//! - a person touched the keyboard or the pointer after the **anchor**: the
//!   episode's first list, the last change in the set of displays listed,
//!   and the last wake, return to the console, finished login or cover
//!   release. Nothing reads input from before it, so a dark wake, a display
//!   sleep or an empty room never counts;
//! - [`GRACE`] has passed since that first touch, so a display that wakes or
//!   retrains after a touch has time to come back first;
//! - the displays have been steady for [`crate::quiet::SETTLE`], and the
//!   backoff after the last attempt has passed;
//! - the person is still there: input within [`PRESENT`];
//! - a list read after all of that still shows no display active.
//!
//! Then one display ([`pick`]): one the latest list shows before one it does
//! not, then the built-in entry, else the newest. An entry reconnected in the
//! episode that did not come back (answered as made, failed or refused for
//! itself) yields to the others, and one the helper cannot find is skipped
//! for the episode.
//!
//! At most [`MAX_ATTEMPTS`] calls per episode, [`BACKOFF`] apart, and at most
//! [`MAX_RECOVERIES`] per display until a list shows a display active. That
//! count is kept with the entry in kv `monitors.disconnected`, so a musterd
//! that restarts in a loop stays bounded. A display that comes online during
//! an episode, one no earlier list of it showed (the built-in display when a
//! lid opens), starts the episode's attempts over and clears its own count,
//! once per display and episode. The helper reads the active display IDs
//! again in the same main-thread turn as the call and refuses if any is
//! active ([`Answer::DisplayActive`]).
//!
//! The session's own "screens asleep" reading, and with it
//! [`crate::quiet::Quiet`]'s sleep hold, is not an input: it counts the
//! displays Muster disconnected, which may read asleep for as long as no
//! display is left. The system's own sleep is.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::time::Duration;

use crate::Mono;
use crate::disconnect::{self, Disconnected};

/// How long after the first touch that follows the anchor a display is
/// reconnected at the earliest.
pub const GRACE: Duration = Duration::from_secs(30);
/// Input this recent means a person is at the Mac.
pub const PRESENT: Duration = Duration::from_secs(30);
/// How often input is read while someone touched the Mac within [`PRESENT`].
pub const POLL: Duration = Duration::from_secs(1);
/// How often input is read while nobody has.
pub const POLL_AWAY: Duration = Duration::from_secs(5);
/// A confirming list that failed is asked for again after this.
pub const RELIST: Duration = Duration::from_secs(5);
/// Reconnect calls in one episode.
pub const MAX_ATTEMPTS: u8 = 3;
/// The wait after the first and after every later attempt.
pub const BACKOFF: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(30)];
/// Reconnect calls per display until a list shows a display active.
pub const MAX_RECOVERIES: u8 = 3;
/// The longest idle time the HID adapter reports
/// (`muster_platform::macos::input::user_input_idle` caps it here). An idle
/// time this long says only that the last input was at least this long
/// ago, so it counts as no input.
pub const IDLE_CAP: Duration = Duration::from_secs(86_400);

/// One display of a successful list, before the displays Muster
/// disconnected are left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub uuid: String,
    pub active: bool,
    pub asleep: bool,
}

/// Whether `seen` leaves this Mac with nothing to draw on, while a display
/// it disconnected could be brought back.
///
/// Every listed display counts, the disconnected ones included: one whose
/// disconnect has not landed yet still draws. A display Muster did not
/// disconnect that is listed asleep wakes by itself, so it is not stranded.
/// One Muster disconnected may read asleep however long it is away, so its
/// sleep does not count. An empty list is stranded.
pub fn stranded(seen: &[Seen], disconnected: &[Disconnected]) -> bool {
    !disconnected.is_empty()
        && !seen.iter().any(|display| display.active)
        && asleep_other(seen, disconnected).is_none()
}

/// A listed display Muster did not disconnect that is asleep.
fn asleep_other<'a>(seen: &'a [Seen], disconnected: &[Disconnected]) -> Option<&'a Seen> {
    seen.iter()
        .find(|display| display.asleep && !disconnect::hidden(disconnected, &display.uuid))
}

/// The entry to reconnect: one with calls left that the helper has not
/// failed to find in this episode (`skip`). An entry reconnected in this
/// episode without coming back (`tried`) goes after the others, so every
/// entry is tried once before any is tried again. Then one the latest list
/// shows (`listed`) before one it does not: a display that is unplugged
/// cannot come back. Then the built-in entry, else the newest.
pub fn pick<'a>(
    disconnected: &'a [Disconnected],
    skip: &BTreeSet<String>,
    tried: &BTreeSet<String>,
    listed: &BTreeSet<String>,
) -> Option<&'a Disconnected> {
    disconnected
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.recoveries < MAX_RECOVERIES && !skip.contains(&entry.uuid))
        .min_by_key(|(index, entry)| {
            (
                tried.contains(&entry.uuid),
                !listed.contains(&entry.uuid),
                !entry.built_in,
                Reverse(*index),
            )
        })
        .map(|(_, entry)| entry)
}

/// Counts a reconnect call against its entry, before the helper is asked.
/// `false` when no entry has `uuid`.
pub fn spend(disconnected: &mut [Disconnected], uuid: &str) -> bool {
    match disconnected.iter_mut().find(|entry| entry.uuid == uuid) {
        Some(entry) => {
            entry.recoveries = entry.recoveries.saturating_add(1);
            true
        }
        None => false,
    }
}

/// What musterd knows besides the displays, in the order [`Recovery::step`]
/// checks it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gates {
    /// A disconnect, reconnect or recovery is queued or running.
    pub configuring: bool,
    /// The helper runs and has listed the displays.
    pub helper: bool,
    /// The helper found the display configuration call.
    pub call: bool,
    /// The session signals have reported the session once.
    pub session_known: bool,
    pub on_console: bool,
    pub login_done: bool,
    pub system_asleep: bool,
    /// The privacy cover, Locked Use or a blackout is up.
    pub covered: bool,
}

/// Why an open episode does nothing now. None of these sets a timer: the
/// signal, list, release or answer that ends it runs the rule again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hold {
    Configuring,
    Helper,
    NoCall,
    SessionUnknown,
    OffConsole,
    LoggingOut,
    SystemAsleep,
    Covered,
    /// The helper refused because a display is active that the list did
    /// not show; until the anchor moves.
    DisplayActive,
    /// No attempt or no entry is left in this episode.
    GaveUp,
    /// The confirming list is being read.
    Listing,
}

/// What musterd does next for the episode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// No episode.
    Idle,
    Hold(Hold),
    /// Run the rule again at this time, or at the next message.
    Wait(Mono),
    /// Read the displays again; the answer decides.
    Confirm,
    /// Reconnect this entry, as a recovery of `episode`.
    Reconnect {
        episode: u64,
        uuid: String,
    },
}

/// How the helper answered a recovery's reconnect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Answer {
    /// The call completed, or the display was active already.
    Configured,
    /// The call failed, or its outcome is unknown.
    Failed,
    /// Refused because a display is active: no call was made.
    DisplayActive,
    /// The helper could not find the display: no call was made.
    UnknownDisplay,
    /// Refused for another reason: no call was made.
    Refused,
}

impl Answer {
    /// The helper made no display call, so the entry's count is given back.
    pub fn made_no_call(self) -> bool {
        matches!(
            self,
            Answer::DisplayActive | Answer::UnknownDisplay | Answer::Refused
        )
    }
}

/// Why an episode ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Closed {
    /// The display it reconnected is active.
    Recovered(String),
    /// Another display is active: it came back by itself or was plugged in.
    Active,
    /// A display Muster did not disconnect is listed asleep.
    Asleep(String),
    /// Nothing is left disconnected.
    NothingDisconnected,
}

/// What happened, for musterd's log and diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Opened {
        episode: u64,
    },
    Closed {
        episode: u64,
        why: Closed,
    },
    /// The set of displays listed changed: input after it is needed again.
    Changed {
        episode: u64,
    },
    /// A wake, a return to the console, a finished login or a cover's
    /// release: input after it is needed again.
    Woke {
        episode: u64,
    },
    /// A display no earlier list of the episode showed is online: the
    /// episode's attempts start over, and so does its own count.
    CameOnline {
        episode: u64,
        uuid: String,
    },
    /// A list showed a display active: every count went back to 0.
    CountsCleared,
    /// What holds the episode now; noted when it changes.
    Held {
        episode: u64,
        hold: Hold,
    },
    /// The first input after the anchor.
    Input {
        episode: u64,
        at: Mono,
    },
    /// The grace passed with nobody at the Mac; the next touch decides.
    Away {
        episode: u64,
    },
    Confirming {
        episode: u64,
    },
    ListFailed {
        episode: u64,
    },
    Reconnecting {
        episode: u64,
        uuid: String,
        built_in: bool,
        /// This call's number in the episode.
        attempt: u8,
        /// The entry's count once this call is sent.
        count: u8,
    },
    Answered {
        episode: u64,
        /// Whether the episode is still the one that asked.
        current: bool,
        uuid: String,
        answer: Answer,
    },
    /// Warned once per episode.
    GaveUp {
        episode: u64,
        attempts: u8,
    },
}

/// One open episode. Read-only outside this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Episode {
    pub id: u64,
    pub opened: Mono,
    /// Input counts only after this.
    pub anchor: Mono,
    /// The displays the latest list showed.
    pub listed: BTreeSet<String>,
    /// Every display a list of this episode showed.
    pub seen: BTreeSet<String>,
    /// When the latest successful list was answered; `None` once a
    /// reconnect was answered after it, so the next decision reads the
    /// displays again.
    pub listed_at: Option<Mono>,
    /// The first input seen after the anchor.
    pub input: Option<Mono>,
    pub attempts: u8,
    pub next_at: Option<Mono>,
    /// Entries the helper could not find in this episode.
    pub skip: BTreeSet<String>,
    /// Entries reconnected in this episode that did not come back: answered
    /// as made, failed, or refused for themselves.
    pub tried: BTreeSet<String>,
    /// The entry last reconnected.
    pub target: Option<String>,
    pub blocked: bool,
    pub confirming: bool,
    pub hold: Option<Hold>,
    /// When the rule decides at the earliest, once input was seen.
    pub due: Option<Mono>,
    away: bool,
    gave_up: bool,
}

impl Episode {
    fn new(id: u64, at: Mono, listed: BTreeSet<String>) -> Episode {
        Episode {
            id,
            opened: at,
            anchor: at,
            seen: listed.clone(),
            listed,
            listed_at: Some(at),
            input: None,
            attempts: 0,
            next_at: None,
            skip: BTreeSet::new(),
            tried: BTreeSet::new(),
            target: None,
            blocked: false,
            confirming: false,
            hold: None,
            due: None,
            away: false,
            gave_up: false,
        }
    }

    /// Input counts only after `at` from now on.
    fn anchor_at(&mut self, at: Mono) {
        self.anchor = self.anchor.max(at);
        self.input = None;
        self.due = None;
        self.blocked = false;
        self.away = false;
    }
}

/// The recovery state of one Mac. In memory only: the per-display counts
/// live in the disconnected list.
#[derive(Clone, Debug, Default)]
pub struct Recovery {
    episodes: u64,
    episode: Option<Episode>,
    notes: Vec<Note>,
}

impl Recovery {
    /// The open episode, if any.
    pub fn episode(&self) -> Option<&Episode> {
        self.episode.as_ref()
    }

    /// Whether `episode` is still open.
    pub fn current(&self, episode: u64) -> bool {
        self.episode.as_ref().is_some_and(|open| open.id == episode)
    }

    /// What happened since the last call, oldest first.
    pub fn take_notes(&mut self) -> Vec<Note> {
        std::mem::take(&mut self.notes)
    }

    /// A successful list `seen`, answered at `at`, after `disconnected` was
    /// reconciled with it. Opens, moves or closes the episode, and clears
    /// counts: every count once a display is active, and the count of a
    /// display that came online during the episode. `true` when
    /// `disconnected` changed and must be saved.
    pub fn listed(&mut self, seen: &[Seen], disconnected: &mut [Disconnected], at: Mono) -> bool {
        let mut changed = false;
        if seen.iter().any(|display| display.active) {
            for entry in disconnected.iter_mut().filter(|entry| entry.recoveries > 0) {
                entry.recoveries = 0;
                changed = true;
            }
            if changed {
                self.notes.push(Note::CountsCleared);
            }
        }
        if !stranded(seen, disconnected) {
            if let Some(episode) = self.episode.take() {
                let recovered = episode
                    .target
                    .filter(|target| seen.iter().any(|d| d.active && d.uuid == *target));
                let why = if let Some(target) = recovered {
                    Closed::Recovered(target)
                } else if seen.iter().any(|display| display.active) {
                    Closed::Active
                } else if let Some(asleep) = asleep_other(seen, disconnected) {
                    Closed::Asleep(asleep.uuid.clone())
                } else {
                    Closed::NothingDisconnected
                };
                self.notes.push(Note::Closed {
                    episode: episode.id,
                    why,
                });
            }
            return changed;
        }
        let listed: BTreeSet<String> = seen.iter().map(|display| display.uuid.clone()).collect();
        let Some(episode) = self.episode.as_mut() else {
            self.episodes += 1;
            self.episode = Some(Episode::new(self.episodes, at, listed));
            self.notes.push(Note::Opened {
                episode: self.episodes,
            });
            return changed;
        };
        episode.listed_at = Some(at);
        episode.confirming = false;
        let online: Vec<String> = listed.difference(&episode.seen).cloned().collect();
        if !online.is_empty() {
            episode.attempts = 0;
            episode.next_at = None;
            episode.skip.clear();
            episode.tried.clear();
            episode.gave_up = false;
            for uuid in &online {
                if let Some(entry) = disconnected
                    .iter_mut()
                    .find(|entry| entry.uuid == *uuid && entry.recoveries > 0)
                {
                    entry.recoveries = 0;
                    changed = true;
                }
                self.notes.push(Note::CameOnline {
                    episode: episode.id,
                    uuid: uuid.clone(),
                });
            }
            episode.seen.extend(online);
        }
        if listed != episode.listed {
            episode.listed = listed;
            episode.anchor_at(at);
            self.notes.push(Note::Changed {
                episode: episode.id,
            });
        }
        changed
    }

    /// A list failed. It neither opens nor closes an episode; a confirming
    /// list is asked for again after [`RELIST`].
    pub fn list_failed(&mut self, now: Mono) {
        if let Some(episode) = self.episode.as_mut().filter(|open| open.confirming) {
            episode.confirming = false;
            let again = now.after(RELIST);
            episode.next_at = Some(episode.next_at.map_or(again, |at| at.max(again)));
            self.notes.push(Note::ListFailed {
                episode: episode.id,
            });
        }
    }

    /// The system woke, the session returned to the console or finished
    /// logging in, or a cover was released: only input after `now` counts.
    pub fn woke(&mut self, now: Mono) {
        if let Some(episode) = self.episode.as_mut() {
            episode.anchor_at(now);
            self.notes.push(Note::Woke {
                episode: episode.id,
            });
        }
    }

    /// The rule, run on every actor turn. `steady_at` is when the displays
    /// will have been steady for the settle time
    /// ([`crate::quiet::Quiet::steady_at`]), and `input_idle` reads the time
    /// since the last keyboard or pointer event; it is called only while an
    /// episode is open and nothing else holds it.
    pub fn step(
        &mut self,
        gates: &Gates,
        disconnected: &[Disconnected],
        steady_at: Mono,
        input_idle: impl FnOnce() -> Duration,
        now: Mono,
    ) -> Step {
        let Some(episode) = self.episode.as_mut() else {
            return Step::Idle;
        };
        let hold = if gates.configuring {
            Some(Hold::Configuring)
        } else if !gates.helper {
            Some(Hold::Helper)
        } else if !gates.call {
            Some(Hold::NoCall)
        } else if !gates.session_known {
            Some(Hold::SessionUnknown)
        } else if !gates.on_console {
            Some(Hold::OffConsole)
        } else if !gates.login_done {
            Some(Hold::LoggingOut)
        } else if gates.system_asleep {
            Some(Hold::SystemAsleep)
        } else if gates.covered {
            Some(Hold::Covered)
        } else if episode.blocked {
            Some(Hold::DisplayActive)
        } else if episode.attempts >= MAX_ATTEMPTS
            || pick(disconnected, &episode.skip, &episode.tried, &episode.listed).is_none()
        {
            Some(Hold::GaveUp)
        } else {
            None
        };
        if let Some(hold) = hold {
            if hold == Hold::GaveUp && !episode.gave_up {
                episode.gave_up = true;
                self.notes.push(Note::GaveUp {
                    episode: episode.id,
                    attempts: episode.attempts,
                });
            }
            return held(&mut self.notes, episode, hold);
        }
        episode.hold = None;

        let input_idle = input_idle();
        let present = input_idle < PRESENT;
        let poll = if present { POLL } else { POLL_AWAY };
        if episode.input.is_none() {
            if let Some(last) = last_input(now, input_idle).filter(|last| *last > episode.anchor) {
                episode.input = Some(last);
                self.notes.push(Note::Input {
                    episode: episode.id,
                    at: last,
                });
            }
        }
        let Some(input) = episode.input else {
            return Step::Wait(now.after(poll));
        };
        let due = input
            .after(GRACE)
            .max(steady_at)
            .max(episode.next_at.unwrap_or_default());
        episode.due = Some(due);
        if now < due {
            return Step::Wait(due);
        }
        if !present {
            if !episode.away {
                episode.away = true;
                self.notes.push(Note::Away {
                    episode: episode.id,
                });
            }
            return Step::Wait(now.after(POLL_AWAY));
        }
        episode.away = false;
        if episode.listed_at.is_none_or(|listed| listed < due) {
            if episode.confirming {
                return held(&mut self.notes, episode, Hold::Listing);
            }
            episode.confirming = true;
            self.notes.push(Note::Confirming {
                episode: episode.id,
            });
            return Step::Confirm;
        }
        let Some(target) = pick(disconnected, &episode.skip, &episode.tried, &episode.listed)
        else {
            return held(&mut self.notes, episode, Hold::GaveUp);
        };
        episode.target = Some(target.uuid.clone());
        self.notes.push(Note::Reconnecting {
            episode: episode.id,
            uuid: target.uuid.clone(),
            built_in: target.built_in,
            attempt: episode.attempts.saturating_add(1),
            count: target.recoveries.saturating_add(1),
        });
        Step::Reconnect {
            episode: episode.id,
            uuid: target.uuid.clone(),
        }
    }

    /// The helper's answer to a recovery of `episode` at `now`. A call the
    /// helper did not make gives the entry's count back, whatever episode
    /// asked. For the open episode: a refusal because a display is active
    /// holds it until the anchor moves; a display the helper cannot find is
    /// skipped and not counted; every other answer moves the entry behind
    /// the others. Every answer but the skip counts an attempt and starts
    /// the backoff. `true` when `disconnected` changed.
    pub fn answered(
        &mut self,
        episode: u64,
        uuid: &str,
        answer: Answer,
        disconnected: &mut [Disconnected],
        now: Mono,
    ) -> bool {
        let mut changed = false;
        if answer.made_no_call() {
            if let Some(entry) = disconnected
                .iter_mut()
                .find(|entry| entry.uuid == uuid && entry.recoveries > 0)
            {
                entry.recoveries -= 1;
                changed = true;
            }
        }
        let open = self.episode.as_mut().filter(|open| open.id == episode);
        self.notes.push(Note::Answered {
            episode,
            current: open.is_some(),
            uuid: uuid.to_owned(),
            answer,
        });
        let Some(open) = open else {
            return changed;
        };
        open.listed_at = None;
        match answer {
            Answer::UnknownDisplay => {
                open.skip.insert(uuid.to_owned());
                return changed;
            }
            // Says nothing about this entry: once the anchor moves, it is
            // tried again.
            Answer::DisplayActive => open.blocked = true,
            // Not back by this answer: the others go first.
            Answer::Configured | Answer::Failed | Answer::Refused => {
                open.tried.insert(uuid.to_owned());
            }
        }
        open.attempts = open.attempts.saturating_add(1);
        let backoff = BACKOFF[usize::from(open.attempts.min(2)) - 1];
        open.next_at = Some(now.after(backoff));
        changed
    }
}

/// Records `hold` on the episode, noting it when it changed.
fn held(notes: &mut Vec<Note>, episode: &mut Episode, hold: Hold) -> Step {
    if episode.hold != Some(hold) {
        episode.hold = Some(hold);
        notes.push(Note::Held {
            episode: episode.id,
            hold,
        });
    }
    Step::Hold(hold)
}

/// When the last input was, on the caller's clock; `None` when it was before
/// the clock's start, or when `idle` is at the adapter's cap ([`IDLE_CAP`])
/// and says only that it was at least that long ago.
fn last_input(now: Mono, idle: Duration) -> Option<Mono> {
    if idle >= IDLE_CAP {
        return None;
    }
    let idle = u64::try_from(idle.as_millis()).unwrap_or(u64::MAX);
    now.0.checked_sub(idle).map(Mono)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILT_IN: &str = "B1000000-0000-4000-8000-0000000000B1";
    const EXT: &str = "E1000000-0000-4000-8000-0000000000E1";
    const OLD: &str = "E2000000-0000-4000-8000-0000000000E2";
    const NEW: &str = "E3000000-0000-4000-8000-0000000000E3";

    fn at(seconds: f64) -> Mono {
        Mono((seconds * 1000.0).round() as u64)
    }

    fn secs(seconds: f64) -> Duration {
        Duration::from_secs_f64(seconds)
    }

    fn entry(uuid: &str, built_in: bool) -> Disconnected {
        Disconnected {
            seen_gone: true,
            ..Disconnected::new(uuid, 1, "Display", built_in)
        }
    }

    fn seen(uuid: &str, active: bool, asleep: bool) -> Seen {
        Seen {
            uuid: uuid.into(),
            active,
            asleep,
        }
    }

    fn open() -> Gates {
        Gates {
            configuring: false,
            helper: true,
            call: true,
            session_known: true,
            on_console: true,
            login_done: true,
            system_asleep: false,
            covered: false,
        }
    }

    /// The built-in display disconnected and listed inactive, nothing else.
    fn stranded_at(recovery: &mut Recovery, list: &mut [Disconnected], when: Mono) {
        recovery.listed(&[seen(BUILT_IN, false, false)], list, when);
    }

    /// Runs the rule with someone typing at every turn.
    fn typing(recovery: &mut Recovery, list: &[Disconnected], now: Mono) -> Step {
        recovery.step(&open(), list, Mono(0), || Duration::ZERO, now)
    }

    #[test]
    fn stranded_counts_every_listed_display() {
        let list = vec![entry(BUILT_IN, true)];
        assert!(stranded(&[], &list), "an empty list is stranded");
        assert!(stranded(&[seen(BUILT_IN, false, false)], &list));
        assert!(
            stranded(&[seen(BUILT_IN, false, true)], &list),
            "ours may read asleep"
        );
        assert!(stranded(
            &[seen(BUILT_IN, false, false), seen(EXT, false, false)],
            &list
        ));
        // A disconnect that has not landed still draws.
        assert!(!stranded(&[seen(BUILT_IN, true, false)], &list));
        assert!(!stranded(
            &[seen(BUILT_IN, false, false), seen(EXT, true, false)],
            &list
        ));
        // Another display asleep wakes by itself.
        assert!(!stranded(
            &[seen(BUILT_IN, false, false), seen(EXT, false, true)],
            &list
        ));
        assert!(!stranded(&[], &[]), "nothing to bring back");
    }

    #[test]
    fn nothing_without_disconnected_entries() {
        let mut recovery = Recovery::default();
        let mut list = Vec::new();
        assert!(!recovery.listed(&[], &mut list, at(1.0)));
        assert_eq!(recovery.episode(), None);
        assert_eq!(typing(&mut recovery, &list, at(100.0)), Step::Idle);
        assert!(recovery.take_notes().is_empty());
    }

    /// Every hold, in order, and none asks for a timer or reads the input.
    #[test]
    fn holds_in_order() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        let all_closed = Gates {
            configuring: true,
            helper: false,
            call: false,
            session_known: false,
            on_console: false,
            login_done: false,
            system_asleep: true,
            covered: true,
        };
        type Close = fn(&mut Gates);
        let cases: [(Close, Hold); 8] = [
            (|g| g.configuring = true, Hold::Configuring),
            (|g| g.helper = false, Hold::Helper),
            (|g| g.call = false, Hold::NoCall),
            (|g| g.session_known = false, Hold::SessionUnknown),
            (|g| g.on_console = false, Hold::OffConsole),
            (|g| g.login_done = false, Hold::LoggingOut),
            (|g| g.system_asleep = true, Hold::SystemAsleep),
            (|g| g.covered = true, Hold::Covered),
        ];
        for (close, hold) in cases {
            let mut gates = open();
            close(&mut gates);
            assert_eq!(
                recovery.step(&gates, &list, Mono(0), || Duration::ZERO, at(100.0)),
                Step::Hold(hold)
            );
        }
        assert_eq!(
            recovery.step(&all_closed, &list, Mono(0), || Duration::ZERO, at(100.0)),
            Step::Hold(Hold::Configuring),
            "the first in order wins"
        );
        assert_eq!(
            recovery.step(
                &all_closed,
                &list,
                Mono(0),
                || panic!("input read under a hold"),
                at(100.0)
            ),
            Step::Hold(Hold::Configuring)
        );
        assert_eq!(recovery.episode().unwrap().input, None, "input not read");
        // A hold is noted once while it lasts.
        recovery.take_notes();
        let mut asleep = open();
        asleep.system_asleep = true;
        recovery.step(&asleep, &list, Mono(0), || Duration::ZERO, at(101.0));
        recovery.step(&asleep, &list, Mono(0), || Duration::ZERO, at(102.0));
        let notes = recovery.take_notes();
        assert_eq!(
            notes,
            [Note::Held {
                episode: 1,
                hold: Hold::SystemAsleep
            }]
        );
    }

    /// archived ADR 0448 P1 and P10: input before the anchor never counts, an idle
    /// time longer than the clock has run reads as no input, and the first
    /// touch after the anchor starts the grace, also for someone who was at
    /// the Mac when the display went away.
    #[test]
    fn needs_input_after_the_anchor_then_the_grace() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        // At the clock's start, an idle time of 0 is not after the anchor.
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || Duration::ZERO, Mono(0)),
            Step::Wait(at(1.0))
        );

        let mut recovery = Recovery::default();
        stranded_at(&mut recovery, &mut list, at(10.0));
        // Touched 2 s before the display went away: present, but no input
        // after the anchor yet, so the input is polled every second.
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || secs(3.0), at(11.0)),
            Step::Wait(at(12.0))
        );
        // Nobody there: polled every 5 s.
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || secs(600.0), at(20.0)),
            Step::Wait(at(25.0))
        );
        // A touch at 25.5 s.
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || secs(0.5), at(26.0)),
            Step::Wait(at(55.5))
        );
        assert_eq!(recovery.episode().unwrap().input, Some(at(25.5)));
        // Typing on does not move it.
        assert_eq!(typing(&mut recovery, &list, at(40.0)), Step::Wait(at(55.5)));
    }

    #[test]
    fn waits_for_the_settle_and_a_fresh_list() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        assert_eq!(typing(&mut recovery, &list, at(1.0)), Step::Wait(at(31.0)));
        // The displays changed at 30 s: they settle at 33 s.
        assert_eq!(
            recovery.step(&open(), &list, at(33.0), || Duration::ZERO, at(31.0)),
            Step::Wait(at(33.0))
        );
        assert_eq!(
            recovery.step(&open(), &list, at(33.0), || Duration::ZERO, at(33.0)),
            Step::Confirm
        );
        // While the list is read, nothing more.
        assert_eq!(
            recovery.step(&open(), &list, at(33.0), || Duration::ZERO, at(33.1)),
            Step::Hold(Hold::Listing)
        );
        // A list from before the due time does not decide.
        recovery.listed(&[seen(BUILT_IN, false, false)], &mut list, at(32.0));
        assert_eq!(
            recovery.step(&open(), &list, at(33.0), || Duration::ZERO, at(33.2)),
            Step::Confirm
        );
        recovery.listed(&[seen(BUILT_IN, false, false)], &mut list, at(33.3));
        assert_eq!(
            recovery.step(&open(), &list, at(33.0), || Duration::ZERO, at(33.3)),
            Step::Reconnect {
                episode: 1,
                uuid: BUILT_IN.into()
            }
        );
    }

    /// The person must still be there when the rule decides; on return the
    /// rule goes on without a second grace.
    #[test]
    fn the_person_must_be_there_at_the_decision() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        // One touch at 2 s, then nothing.
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || Duration::ZERO, at(2.0)),
            Step::Wait(at(32.0))
        );
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || secs(30.0), at(32.0)),
            Step::Wait(at(37.0))
        );
        assert!(recovery.take_notes().contains(&Note::Away { episode: 1 }));
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || secs(3600.0), at(3602.0)),
            Step::Wait(at(3607.0))
        );
        // Back: the confirming list, then the reconnect.
        assert_eq!(typing(&mut recovery, &list, at(3605.0)), Step::Confirm);
        recovery.listed(&[seen(BUILT_IN, false, false)], &mut list, at(3605.3));
        assert!(matches!(
            typing(&mut recovery, &list, at(3605.3)),
            Step::Reconnect { .. }
        ));
    }

    /// archived ADR 0448 P2: a change in the displays listed, a wake, a return to
    /// the console or a cover's release moves the anchor, so input from
    /// before it no longer counts.
    #[test]
    fn a_change_or_a_wake_needs_input_again() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        assert_eq!(typing(&mut recovery, &list, at(1.0)), Step::Wait(at(31.0)));
        // Another display shows up inactive at 10 s.
        recovery.listed(
            &[seen(BUILT_IN, false, false), seen(EXT, false, false)],
            &mut list,
            at(10.0),
        );
        assert_eq!(recovery.episode().unwrap().anchor, at(10.0));
        assert_eq!(recovery.episode().unwrap().input, None);
        // The last touch was at 9 s: before the anchor.
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || secs(2.0), at(11.0)),
            Step::Wait(at(12.0))
        );
        assert_eq!(typing(&mut recovery, &list, at(12.0)), Step::Wait(at(42.0)));
        // The same displays again do not move it.
        recovery.listed(
            &[seen(EXT, false, false), seen(BUILT_IN, false, false)],
            &mut list,
            at(20.0),
        );
        assert_eq!(recovery.episode().unwrap().input, Some(at(12.0)));
        // A wake at 30 s.
        recovery.woke(at(30.0));
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || secs(1.0), at(30.5)),
            Step::Wait(at(31.5))
        );
        assert_eq!(typing(&mut recovery, &list, at(31.0)), Step::Wait(at(61.0)));
    }

    /// archived ADR 0448 P2: a display Muster did not disconnect listed asleep ends
    /// the episode, so no stale episode waits under a sleeping display.
    #[test]
    fn a_sleeping_display_ends_the_episode() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        typing(&mut recovery, &list, at(1.0));
        recovery.listed(
            &[seen(BUILT_IN, false, true), seen(EXT, false, true)],
            &mut list,
            at(5.0),
        );
        assert_eq!(recovery.episode(), None);
        assert!(recovery.take_notes().contains(&Note::Closed {
            episode: 1,
            why: Closed::Asleep(EXT.into())
        }));
        // It drops off the list hours later: a new episode, anchored then.
        recovery.listed(&[seen(BUILT_IN, false, true)], &mut list, at(7200.0));
        let episode = recovery.episode().unwrap();
        assert_eq!((episode.id, episode.anchor), (2, at(7200.0)));
        // Input from the working day before does not count.
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || secs(600.0), at(7201.0)),
            Step::Wait(at(7206.0))
        );
    }

    /// archived ADR 0448 P6 and P7: the built-in entry first, else the newest; one
    /// reconnected without coming back goes after the others; one the
    /// helper cannot find is skipped; one out of calls is not picked.
    #[test]
    fn pick_tries_the_built_in_first_then_the_newest() {
        let mut list = vec![entry(OLD, false), entry(BUILT_IN, true), entry(NEW, false)];
        let none = BTreeSet::new();
        assert_eq!(pick(&list, &none, &none, &none).unwrap().uuid, BUILT_IN);
        let tried = BTreeSet::from([BUILT_IN.to_owned()]);
        assert_eq!(pick(&list, &none, &tried, &none).unwrap().uuid, NEW);
        let skip = BTreeSet::from([NEW.to_owned()]);
        assert_eq!(pick(&list, &skip, &tried, &none).unwrap().uuid, OLD);
        let skip_all = BTreeSet::from([NEW.to_owned(), OLD.to_owned()]);
        assert_eq!(
            pick(&list, &skip_all, &tried, &none).unwrap().uuid,
            BUILT_IN
        );
        list[1].recoveries = MAX_RECOVERIES;
        assert_eq!(pick(&list, &none, &none, &none).unwrap().uuid, NEW);
        assert_eq!(pick(&list, &skip_all, &none, &none), None);
        let externals = vec![entry(OLD, false), entry(NEW, false)];
        assert_eq!(pick(&externals, &none, &none, &none).unwrap().uuid, NEW);
    }

    /// Review of ADR 0017: an entry the latest list shows goes before one
    /// it does not, so a display unplugged after its disconnect is not
    /// tried before one still plugged in. Among the entries listed, and
    /// among those not, the built-in entry first, else the newest; an entry
    /// tried in the episode still goes after every untried one.
    #[test]
    fn pick_prefers_an_entry_the_list_shows() {
        let list = vec![entry(OLD, false), entry(BUILT_IN, true), entry(NEW, false)];
        let none = BTreeSet::new();
        // The newest is unplugged and the built-in display is not listed
        // either (a lid closed): the one still plugged in.
        let old_listed = BTreeSet::from([OLD.to_owned()]);
        assert_eq!(pick(&list, &none, &none, &old_listed).unwrap().uuid, OLD);
        let all = BTreeSet::from([OLD.to_owned(), BUILT_IN.to_owned(), NEW.to_owned()]);
        assert_eq!(pick(&list, &none, &none, &all).unwrap().uuid, BUILT_IN);
        let externals = BTreeSet::from([OLD.to_owned(), NEW.to_owned()]);
        assert_eq!(pick(&list, &none, &none, &externals).unwrap().uuid, NEW);
        let tried = BTreeSet::from([OLD.to_owned()]);
        assert_eq!(
            pick(&list, &none, &tried, &old_listed).unwrap().uuid,
            BUILT_IN
        );
    }

    /// Reconnects the entry the rule picks at `now`, answered with `answer`
    /// at once, the confirming list showing only the built-in display.
    /// Returns the entry.
    fn attempt(
        recovery: &mut Recovery,
        list: &mut [Disconnected],
        now: Mono,
        answer: Answer,
    ) -> String {
        attempt_seeing(recovery, list, &[seen(BUILT_IN, false, false)], now, answer)
    }

    /// [`attempt`] with `shown` as the confirming list.
    fn attempt_seeing(
        recovery: &mut Recovery,
        list: &mut [Disconnected],
        shown: &[Seen],
        now: Mono,
        answer: Answer,
    ) -> String {
        assert_eq!(typing(recovery, list, now), Step::Confirm, "at {now:?}");
        recovery.listed(shown, list, now);
        let Step::Reconnect { episode, uuid } = typing(recovery, list, now) else {
            panic!("no reconnect at {now:?}");
        };
        assert!(spend(list, &uuid));
        recovery.answered(episode, &uuid, answer, list, now);
        uuid
    }

    #[test]
    fn bounded_attempts_with_backoff() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        assert_eq!(typing(&mut recovery, &list, at(1.0)), Step::Wait(at(31.0)));
        attempt(&mut recovery, &mut list, at(31.0), Answer::Failed);
        assert_eq!(typing(&mut recovery, &list, at(32.0)), Step::Wait(at(41.0)));
        attempt(&mut recovery, &mut list, at(41.0), Answer::Failed);
        assert_eq!(typing(&mut recovery, &list, at(42.0)), Step::Wait(at(71.0)));
        attempt(&mut recovery, &mut list, at(71.0), Answer::Failed);
        assert_eq!(list[0].recoveries, 3);
        recovery.take_notes();
        assert_eq!(
            typing(&mut recovery, &list, at(200.0)),
            Step::Hold(Hold::GaveUp)
        );
        assert_eq!(
            typing(&mut recovery, &list, at(300.0)),
            Step::Hold(Hold::GaveUp)
        );
        let notes = recovery.take_notes();
        let gave_up = notes
            .iter()
            .filter(|note| matches!(note, Note::GaveUp { .. }))
            .count();
        assert_eq!(gave_up, 1, "warned once: {notes:?}");

        // A new episode does not bring the display's own calls back.
        recovery.listed(
            &[seen(BUILT_IN, false, true), seen(EXT, false, true)],
            &mut list,
            at(400.0),
        );
        stranded_at(&mut recovery, &mut list, at(500.0));
        assert_eq!(
            typing(&mut recovery, &list, at(501.0)),
            Step::Hold(Hold::GaveUp)
        );
        // A list with a display active does (archived ADR 0448 P4).
        assert!(recovery.listed(
            &[seen(BUILT_IN, false, false), seen(EXT, true, false)],
            &mut list,
            at(600.0)
        ));
        assert_eq!(list[0].recoveries, 0);
        assert!(!recovery.listed(&[seen(EXT, true, false)], &mut list, at(601.0)));
    }

    /// Review of ADR 0017: a reconnect that fails, or is refused for the
    /// display itself, moves the entry behind the others, so a display that
    /// cannot come back (the built-in one, say) does not use up the
    /// episode's attempts while another one plugged in was never tried.
    #[test]
    fn a_failed_first_choice_yields_to_the_others() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(EXT, false), entry(BUILT_IN, true)];
        let both = [seen(BUILT_IN, false, false), seen(EXT, false, false)];
        recovery.listed(&both, &mut list, at(0.0));
        assert_eq!(typing(&mut recovery, &list, at(1.0)), Step::Wait(at(31.0)));
        let tried = [
            attempt_seeing(&mut recovery, &mut list, &both, at(31.0), Answer::Failed),
            attempt_seeing(&mut recovery, &mut list, &both, at(41.0), Answer::Refused),
            attempt_seeing(&mut recovery, &mut list, &both, at(71.0), Answer::Failed),
        ];
        assert_eq!(tried, [BUILT_IN, EXT, BUILT_IN]);
        let episode = recovery.episode().unwrap();
        assert_eq!(
            episode.tried,
            BTreeSet::from([BUILT_IN.to_owned(), EXT.to_owned()])
        );
        // The refusal made no call: the external display's count is back.
        assert_eq!((list[0].recoveries, list[1].recoveries), (0, 2));
    }

    /// Refusals that made no call give the count back. A display the
    /// helper cannot find is skipped and not counted; a display active that
    /// the list did not show holds the episode until the anchor moves, and
    /// counts against the episode, so it cannot loop (archived ADR 0448 P3).
    #[test]
    fn refusals_give_the_count_back() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(OLD, false), entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        typing(&mut recovery, &list, at(1.0));
        let first = attempt(&mut recovery, &mut list, at(31.0), Answer::Configured);
        assert_eq!(first, BUILT_IN);
        // Made, but not back: the other entry next, which cannot be found.
        let second = attempt(&mut recovery, &mut list, at(41.0), Answer::UnknownDisplay);
        assert_eq!(second, OLD);
        assert_eq!(list[0].recoveries, 0, "given back");
        let episode = recovery.episode().unwrap();
        assert_eq!(episode.attempts, 1, "not counted");
        assert!(episode.skip.contains(OLD));
        // Back to the built-in display, and the helper sees a display active.
        let third = attempt(&mut recovery, &mut list, at(41.0), Answer::DisplayActive);
        assert_eq!(third, BUILT_IN);
        assert_eq!(list[1].recoveries, 1, "only the first call counts");
        assert_eq!(
            typing(&mut recovery, &list, at(500.0)),
            Step::Hold(Hold::DisplayActive)
        );
        // Until the displays listed change.
        recovery.listed(&[], &mut list, at(600.0));
        assert_eq!(
            typing(&mut recovery, &list, at(601.0)),
            Step::Wait(at(631.0))
        );
        assert_eq!(recovery.episode().unwrap().attempts, 2);
    }

    /// archived ADR 0448 P4: a display that comes online during an episode starts its
    /// attempts over and clears its own count, once.
    #[test]
    fn a_display_coming_online_rearms_once() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        // The built-in display is not listed (a lid closed).
        recovery.listed(&[], &mut list, at(0.0));
        typing(&mut recovery, &list, at(1.0));
        let mut now = 31.0;
        for _ in 0..MAX_ATTEMPTS {
            assert_eq!(typing(&mut recovery, &list, at(now)), Step::Confirm);
            recovery.listed(&[], &mut list, at(now));
            let Step::Reconnect { episode, uuid } = typing(&mut recovery, &list, at(now)) else {
                panic!("no reconnect at {now}");
            };
            spend(&mut list, &uuid);
            recovery.answered(episode, &uuid, Answer::Failed, &mut list, at(now));
            now += 40.0;
        }
        assert_eq!(
            typing(&mut recovery, &list, at(now)),
            Step::Hold(Hold::GaveUp)
        );
        // The lid opens: the built-in display is online, still disconnected.
        assert!(recovery.listed(&[seen(BUILT_IN, false, false)], &mut list, at(now)));
        assert_eq!(list[0].recoveries, 0);
        assert!(recovery.take_notes().contains(&Note::CameOnline {
            episode: 1,
            uuid: BUILT_IN.into()
        }));
        assert_eq!(
            typing(&mut recovery, &list, at(now + 1.0)),
            Step::Wait(at(now + 31.0))
        );
        // Off and on again within the episode re-arms nothing more.
        recovery.listed(&[], &mut list, at(now + 2.0));
        list[0].recoveries = 2;
        recovery.episode.as_mut().unwrap().attempts = MAX_ATTEMPTS;
        assert!(!recovery.listed(&[seen(BUILT_IN, false, false)], &mut list, at(now + 3.0)));
        assert_eq!(
            typing(&mut recovery, &list, at(now + 4.0)),
            Step::Hold(Hold::GaveUp)
        );
    }

    /// archived ADR 0448 P9: an answer to an episode that has ended changes no
    /// episode, but a call it did not make still gives the count back.
    #[test]
    fn answers_to_an_ended_episode_change_no_episode() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        typing(&mut recovery, &list, at(1.0));
        assert_eq!(typing(&mut recovery, &list, at(31.0)), Step::Confirm);
        recovery.listed(&[seen(BUILT_IN, false, false)], &mut list, at(31.0));
        let Step::Reconnect { episode, uuid } = typing(&mut recovery, &list, at(31.0)) else {
            panic!("no reconnect");
        };
        spend(&mut list, &uuid);
        // The external display is plugged back before the answer.
        recovery.listed(
            &[seen(BUILT_IN, false, false), seen(EXT, true, false)],
            &mut list,
            at(31.1),
        );
        assert!(!recovery.current(episode));
        assert_eq!(list[0].recoveries, 0, "cleared by the active display");
        list[0].recoveries = 1;
        recovery.answered(episode, &uuid, Answer::DisplayActive, &mut list, at(31.2));
        assert_eq!(list[0].recoveries, 0);
        // It goes again: a new episode starts clean.
        stranded_at(&mut recovery, &mut list, at(100.0));
        let fresh = recovery.episode().unwrap();
        assert_eq!(
            (fresh.id, fresh.attempts, fresh.next_at, fresh.blocked),
            (2, 0, None, false)
        );
        recovery.answered(episode, &uuid, Answer::Failed, &mut list, at(101.0));
        assert_eq!(recovery.episode().unwrap().attempts, 0);
    }

    /// Review of ADR 0017: the HID adapter caps the idle time at a day
    /// ([`IDLE_CAP`]). In an episode open longer than that, the capped value
    /// must not read as a touch after the anchor, or the first real touch
    /// would reconnect at once instead of starting the grace.
    #[test]
    fn an_idle_time_at_the_cap_is_no_input() {
        let day = IDLE_CAP.as_secs_f64();
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        // Two days after the clock's start; the last touch an hour before.
        let opened = 2.0 * day;
        let touched = opened - 3600.0;
        stranded_at(&mut recovery, &mut list, at(opened));
        // Nobody for 30 h; the adapter reads the smaller of the idle time
        // and its cap.
        let mut now = opened + 1.0;
        while now < opened + 30.0 * 3600.0 {
            let idle = secs((now - touched).min(day));
            let step = recovery.step(&open(), &list, Mono(0), || idle, at(now));
            assert_eq!(step, Step::Wait(at(now + 5.0)), "at {now}");
            now += 600.0;
        }
        assert_eq!(recovery.episode().unwrap().input, None);
        // The first touch starts the grace.
        assert_eq!(
            recovery.step(&open(), &list, Mono(0), || Duration::ZERO, at(now)),
            Step::Wait(at(now + 30.0))
        );
        assert_eq!(last_input(at(now), IDLE_CAP), None);
        assert_eq!(
            last_input(at(now), IDLE_CAP - secs(1.0)),
            Some(at(now - day + 1.0))
        );
    }

    #[test]
    fn a_failed_confirming_list_is_asked_again() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        typing(&mut recovery, &list, at(1.0));
        assert_eq!(typing(&mut recovery, &list, at(31.0)), Step::Confirm);
        recovery.list_failed(at(31.2));
        assert_eq!(recovery.episode().unwrap().id, 1, "the episode stays");
        assert_eq!(typing(&mut recovery, &list, at(31.3)), Step::Wait(at(36.2)));
        assert_eq!(typing(&mut recovery, &list, at(36.2)), Step::Confirm);
        // A failed list that nothing waited for changes nothing.
        recovery.listed(&[seen(BUILT_IN, false, false)], &mut list, at(36.3));
        recovery.list_failed(at(37.0));
        assert!(matches!(
            typing(&mut recovery, &list, at(37.0)),
            Step::Reconnect { .. }
        ));
    }

    /// The end of an episode says whether the display it reconnected is
    /// the one now active.
    #[test]
    fn an_episode_ends_with_its_reason() {
        let mut recovery = Recovery::default();
        let mut list = vec![entry(BUILT_IN, true)];
        stranded_at(&mut recovery, &mut list, at(0.0));
        typing(&mut recovery, &list, at(1.0));
        attempt(&mut recovery, &mut list, at(31.0), Answer::Configured);
        recovery.take_notes();
        // Reconciled: the entry left the list once it was listed active.
        let mut reconciled = Vec::new();
        recovery.listed(&[seen(BUILT_IN, true, false)], &mut reconciled, at(32.0));
        assert_eq!(
            recovery.take_notes(),
            [Note::Closed {
                episode: 1,
                why: Closed::Recovered(BUILT_IN.into())
            }]
        );
        stranded_at(&mut recovery, &mut list, at(40.0));
        typing(&mut recovery, &list, at(41.0));
        attempt(&mut recovery, &mut list, at(71.0), Answer::Configured);
        recovery.take_notes();
        recovery.listed(
            &[seen(BUILT_IN, false, false), seen(EXT, true, false)],
            &mut list,
            at(72.0),
        );
        assert!(recovery.take_notes().contains(&Note::Closed {
            episode: 2,
            why: Closed::Active
        }));
        // Forgotten while nothing is active.
        stranded_at(&mut recovery, &mut list, at(80.0));
        recovery.listed(&[seen(BUILT_IN, false, false)], &mut [], at(81.0));
        assert_eq!(
            recovery.take_notes(),
            [
                Note::Opened { episode: 3 },
                Note::Closed {
                    episode: 3,
                    why: Closed::NothingDisconnected
                }
            ]
        );
    }
}
