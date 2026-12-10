// Portions of this file are ported from Flowbar
// `Sources/Flowbar/Universal/UniversalController.swift` (the desk glue
// around `setSessionSuspended`, `screenDidLock`, `lockDesk`, `lockForDesk`
// and `resumeIfReady`), MIT License, Copyright (c) 2026 Sheng. The full MIT
// notice is in docs/third-party/flowbar-MIT.txt (docs/DESK_INPUT_SPEC.md
// R4).

//! An in-memory desk of several Macs for engine tests (ADR 0423), compiled
//! for this crate's tests and, with the `sim` feature, for other crates'.
//!
//! - [`SimClock`]: a controllable monotonic clock shared by every part of
//!   the desk.
//! - [`SimShim`]: a fake shim implementing [`Shim`] with the behavior the
//!   engine relies on: records with sequence numbers and sticky notices
//!   (R50–R54), mode generations and the restore latch (R46, R84, R85),
//!   T1's physical-held bitmaps, filled only from the events the tap sees
//!   (R49 F4, F5), the chord on the tap thread (R88), the heartbeat
//!   watchdog (R83), the post and cursor gates in the order of R63 (R35,
//!   R64–R68, R76), the injected-held bookkeeping (R58, R61, R62, R65) and
//!   a system state table that outlives a crash (R144). It is a model for
//!   tests, not the macOS shim.
//! - [`SimDesk`]: several Macs, each with its own [`SimShim`], source and
//!   target engine and the policy pieces of [`crate::policy`], over a fake
//!   link that the test can cut. It plays the desk layer: arbitration
//!   ([`Streams`]) and the admission of a stream into it
//!   ([`SimDesk::seat`], R149), the sharing intent ([`Sharing`]), delivery
//!   of each engine's output to the target Mac, and a stand-in arrangement
//!   of the saved layout when display sizes change.
//!
//! Every Mac runs one engine loop per tick ([`SimDesk::step`]): the watchdog
//! of its shim, [`pump`], the periodic reads of [`Cadence`], keepalives and
//! the tap retry. Hardware input ([`SimDesk::hardware`]) is handled at once,
//! as if the engine thread drained it immediately.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use muster_core::DeviceId;

use crate::event::{Button, Delta, DeskPoint, Epoch, LocalPoint, Modifiers};
use crate::geometry::{Panel, Rect, Topology};
use crate::held::{InjectedHeld, ReleaseTrigger, modifier_of};
use crate::keymap::macos::{self, flags};
use crate::policy::{
    AdapterFailure, Availability, Cadence, Clock, CrashJournal, CrashRecord, DRAIN_BATCH,
    DisplayWatch, Inhibit, InputCapabilities, Liveness, LockTogether, LockedUseRequest,
    LockedUseWait, Member, PauseReason, Readiness, Report, RevokeReason, SecureInputWatch, Sharing,
    SharingCommand, Suspension, TapRetry, TapRetryPlan, UserActivity, apply_members, pump, recover,
    replace_desk_visitor,
};
use crate::shim::{
    Access, Chord, ConsoleSample, HeldState, InjectedState, InputPermissions, LISTEN_ONLY_MASK,
    PermissionRequest, Posted, RepairKind, ScrollPost, Shim, ShimConfig, ShimDisplay, ShimError,
    ShimResult, ShimStatusReport, TapLocation, TapMode, TapOption, capture_mask,
};
use crate::source::{Escape, EscapeKind, Mode, Outgoing, SourceEngine, Streams};
use crate::target::{TargetConfig, TargetEngine};
use crate::validate::{Disposition, Notice, Origin, ShimRecord};

const MS: u64 = 1_000_000;

// ---------------------------------------------------------------------------
// Clock
// ---------------------------------------------------------------------------

/// A controllable monotonic clock in nanoseconds. Clones share the time.
#[derive(Clone, Debug, Default)]
pub struct SimClock {
    now: Rc<Cell<u64>>,
    step: Rc<Cell<u64>>,
}

impl SimClock {
    pub fn new() -> SimClock {
        SimClock::default()
    }

    pub fn now(&self) -> u64 {
        self.now.get()
    }

    pub fn set(&self, now_ns: u64) {
        self.now.set(now_ns);
    }

    pub fn advance(&self, ns: u64) {
        self.now.set(self.now.get().saturating_add(ns));
    }

    /// Every [`Clock::now_ns`] call advances the clock by `ns` afterwards,
    /// standing in for the time the engine spends on each record.
    pub fn set_step(&self, ns: u64) {
        self.step.set(ns);
    }
}

impl Clock for SimClock {
    fn now_ns(&mut self) -> u64 {
        let now = self.now.get();
        self.advance(self.step.get());
        now
    }
}

// ---------------------------------------------------------------------------
// The fake shim
// ---------------------------------------------------------------------------

/// One hardware event at a Mac's own keyboard, mouse or trackpad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hardware {
    /// Mouse motion by a raw delta; macOS moves an associated cursor and
    /// clamps it to the displays.
    Motion {
        dx: f64,
        dy: f64,
    },
    Button {
        button: Button,
        down: bool,
    },
    Key {
        vk: u16,
        down: bool,
    },
    /// A modifier key (Shift, Control, Option, Command, Fn), as a
    /// flags-changed event.
    Modifier {
        vk: u16,
        down: bool,
    },
    /// One notch of a mouse wheel: a discrete scroll by `lines` (type 22,
    /// no gesture phase).
    Scroll {
        lines: f64,
    },
}

/// One call of the engine that changed something, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum SimCall {
    SetMode(TapMode, u64),
    AckRestore(u64),
    TapStart(TapOption),
    TapStop,
    Motion {
        at: LocalPoint,
        drag: Option<Button>,
    },
    Button {
        button: Button,
        down: bool,
        at: LocalPoint,
        click: u8,
    },
    Scroll {
        at: LocalPoint,
    },
    Key {
        vk: u16,
        down: bool,
        repeat: bool,
        flags: u64,
    },
    /// `release_all`, and how many events it posted.
    ReleaseAll {
        at: Option<LocalPoint>,
        posted: u32,
    },
    SetInhibit(bool),
    RepairUp(RepairKind, u16),
    Warp(LocalPoint, bool),
    Associate(bool),
    CursorHide,
    CursorShow,
    SetCapsLock(bool),
    /// A local restore of R84 with this restore id.
    LocalRestore(u64),
}

impl SimCall {
    /// An injected keyboard, button, scroll or motion event.
    pub fn is_injection(&self) -> bool {
        matches!(
            self,
            SimCall::Motion { .. }
                | SimCall::Button { .. }
                | SimCall::Scroll { .. }
                | SimCall::Key { .. }
        )
    }
}

/// A fake shim (see the module documentation).
#[derive(Clone, Debug)]
pub struct SimShim {
    clock: SimClock,
    /// Every recorded call, oldest first ([`SimShim::take_calls`]).
    pub calls: Vec<SimCall>,
    pub console: ConsoleSample,
    pub secure_input: bool,
    pub displays: Vec<ShimDisplay>,
    pub idle_seconds: f64,
    pub permissions: InputPermissions,
    /// `tap_start` fails with this error.
    pub tap_start_error: Option<ShimError>,
    /// macOS cleared the key bits of the measured mask (R44).
    pub key_bits_cleared: bool,
    /// `drain` fails with this error.
    pub drain_error: Option<ShimError>,
    /// T1's run loop stopped: `t1_tick` no longer advances (R81).
    pub t1_frozen: bool,
    pub queue_capacity: usize,
    pub caps: bool,
    /// When the engine heartbeated.
    pub heartbeats: Vec<u64>,
    chords: Vec<Chord>,
    alive: bool,
    tap: Option<TapOption>,
    tap_enabled: bool,
    mask: u64,
    mode: TapMode,
    generation: u64,
    latched: bool,
    restore_id: u64,
    inhibit: bool,
    queue: VecDeque<ShimRecord>,
    sticky: Vec<(Notice, u32)>,
    seq: u64,
    injected: InjectedHeld,
    hid_keys: u128,
    hid_buttons: u32,
    /// What the person's hardware holds; the system state table includes
    /// it whether or not a tap runs.
    physical_keys: u128,
    physical_buttons: u32,
    physical_mods: Modifiers,
    /// T1's physical-held bitmaps (R49 F4): only what the running tap saw,
    /// empty for a new handle. `key_state` and `button_state` answer
    /// `physically_down` from these (R122), and entering Suppress snapshots
    /// them into the pre-held bitmaps (F5).
    t1_keys: u128,
    t1_buttons: u32,
    preheld_keys: u128,
    preheld_buttons: u32,
    chord_key: Option<u16>,
    cursor: LocalPoint,
    dissociated: bool,
    hidden: bool,
    last_heartbeat: u64,
    watchdog_raised: bool,
    t1_tick: u64,
    t1_last: u64,
    dropped_pass: u64,
    watchdog_trips: u64,
    overflow_escapes: u64,
    chord_hits: u64,
}

fn all_granted() -> InputPermissions {
    InputPermissions {
        accessibility: Access::Granted,
        input_monitoring: Access::Granted,
        listen_event: Access::Granted,
        post_event: Access::Granted,
        hid_post: Access::Granted,
    }
}

const KEY_BITS: u64 = 1 << 10 | 1 << 11 | 1 << 12;

impl SimShim {
    /// A shim with a created handle, an unlocked console and every grant,
    /// the cursor in the middle of the first display.
    pub fn new(clock: SimClock, displays: Vec<ShimDisplay>) -> SimShim {
        let cursor = displays
            .first()
            .map_or(LocalPoint::default(), |d| LocalPoint {
                x: d.bounds.x + d.bounds.width / 2.0,
                y: d.bounds.y + d.bounds.height / 2.0,
            });
        let now = clock.now();
        SimShim {
            clock,
            calls: Vec::new(),
            console: ConsoleSample::UNLOCKED,
            secure_input: false,
            displays,
            idle_seconds: 0.0,
            permissions: all_granted(),
            tap_start_error: None,
            key_bits_cleared: false,
            drain_error: None,
            t1_frozen: false,
            queue_capacity: 1024,
            caps: false,
            heartbeats: Vec::new(),
            chords: ShimConfig::new(0).chords,
            alive: true,
            tap: None,
            tap_enabled: false,
            mask: 0,
            mode: TapMode::Pass,
            generation: 0,
            latched: false,
            restore_id: 0,
            inhibit: false,
            queue: VecDeque::new(),
            sticky: Vec::new(),
            seq: 0,
            injected: InjectedHeld::default(),
            hid_keys: 0,
            hid_buttons: 0,
            physical_keys: 0,
            physical_buttons: 0,
            physical_mods: Modifiers::EMPTY,
            t1_keys: 0,
            t1_buttons: 0,
            preheld_keys: 0,
            preheld_buttons: 0,
            chord_key: None,
            cursor,
            dissociated: false,
            hidden: false,
            last_heartbeat: now,
            watchdog_raised: false,
            t1_tick: 0,
            t1_last: now,
            dropped_pass: 0,
            watchdog_trips: 0,
            overflow_escapes: 0,
            chord_hits: 0,
        }
    }

    pub fn take_calls(&mut self) -> Vec<SimCall> {
        std::mem::take(&mut self.calls)
    }

    /// The handle exists (between create and destroy).
    pub fn alive(&self) -> bool {
        self.alive
    }

    pub fn tap(&self) -> Option<TapOption> {
        self.tap
    }

    pub fn mode(&self) -> TapMode {
        self.mode
    }

    pub fn latched(&self) -> bool {
        self.latched
    }

    pub fn inhibited(&self) -> bool {
        self.inhibit
    }

    pub fn cursor(&self) -> LocalPoint {
        self.cursor
    }

    pub fn set_cursor(&mut self, at: LocalPoint) {
        self.cursor = at;
    }

    pub fn dissociated(&self) -> bool {
        self.dissociated
    }

    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// Records waiting in the ring.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Loses `records` ring records without counting them as dropped in
    /// mode Pass: a `seq` gap the engine cannot reconcile (R143).
    pub fn lose_records(&mut self, records: u64) {
        self.seq += records;
    }

    /// Whether the system state table reports `vk` down.
    pub fn key_down(&self, vk: u16) -> bool {
        (self.hid_keys | self.physical_keys) & 1u128 << (vk & 127) != 0
    }

    /// Whether the system state table reports button `number` down.
    pub fn button_down(&self, number: u8) -> bool {
        (self.hid_buttons | self.physical_buttons) & 1u32 << (number & 31) != 0
    }

    /// Anything this shim injected and has not released.
    pub fn holds_injected(&self) -> bool {
        !self.injected.is_empty()
    }

    fn now(&self) -> u64 {
        self.clock.now()
    }

    fn raise(&mut self, notice: Notice, arg: u32) {
        self.sticky.retain(|(n, _)| *n != notice);
        self.sticky.push((notice, arg));
    }

    /// R84: mode Pass, latch with a new restore id, associate and show the
    /// cursor if the shim changed them, release everything injected, then
    /// the triggering notice and `RESTORED`.
    fn local_restore(&mut self, trigger: Notice, arg: u32) {
        self.mode = TapMode::Pass;
        self.preheld_keys = 0;
        self.preheld_buttons = 0;
        self.restore_id += 1;
        self.latched = true;
        self.dissociated = false;
        self.hidden = false;
        let at = Some(self.cursor);
        self.release_injected(at);
        self.calls.push(SimCall::LocalRestore(self.restore_id));
        self.raise(trigger, arg);
        let id = u32::try_from(self.restore_id).unwrap_or(u32::MAX);
        self.raise(Notice::Restored, id);
    }

    fn release_injected(&mut self, at: Option<LocalPoint>) -> u32 {
        let posted = u32::try_from(self.injected.release_plan(self.caps).len()).unwrap_or(u32::MAX);
        self.hid_keys &= !self.injected.keys();
        self.hid_buttons &= !self.injected.buttons();
        self.injected.clear();
        self.calls.push(SimCall::ReleaseAll { at, posted });
        posted
    }

    fn something_to_restore(&self) -> bool {
        self.mode == TapMode::Suppress
            || self.dissociated
            || self.hidden
            || !self.injected.is_empty()
    }

    /// The shim's own threads at the current time: T1's 200 ms tick (R81)
    /// and T2's heartbeat watchdog (R83, R84).
    pub fn advance(&mut self) {
        let now = self.now();
        if !self.alive {
            return;
        }
        if !self.t1_frozen && now.saturating_sub(self.t1_last) >= 200 * MS {
            self.t1_tick += 1;
            self.t1_last = now;
        }
        if !self.watchdog_raised && now.saturating_sub(self.last_heartbeat) >= 1000 * MS {
            self.watchdog_raised = true;
            self.watchdog_trips += 1;
            if self.something_to_restore() {
                self.local_restore(Notice::WatchdogExpired, 0);
            } else {
                self.raise(Notice::WatchdogExpired, 0);
            }
        }
    }

    /// macOS disabled the tap (R86): a tap that was suppressing restores
    /// locally; `reenabled` false also raises `TAP_REENABLE_FAILED`.
    pub fn disable_tap(&mut self, by_user: bool, reenabled: bool) {
        let notice = if by_user {
            Notice::TapDisabledUser
        } else {
            Notice::TapDisabledTimeout
        };
        if self.mode == TapMode::Suppress {
            self.local_restore(notice, 0);
        } else {
            self.raise(notice, 0);
        }
        if !reenabled {
            self.tap_enabled = false;
            self.raise(Notice::TapReenableFailed, 0);
        }
    }

    /// A display reconfiguration callback (R73).
    pub fn displays_changed(&mut self) {
        self.raise(Notice::DisplaysChanged, 0);
    }

    /// The process was killed: nothing was restored, the handle is gone,
    /// and what was injected stays down in the system state table (R144).
    /// The window server associates and shows the cursor of a process that
    /// exits (R101).
    pub fn crash(&mut self) {
        self.injected.clear();
        self.forget_handle();
    }

    /// `muster_input_destroy`: a local restore, then the handle is gone
    /// (R143, R144).
    pub fn destroy(&mut self) {
        if self.alive {
            let at = Some(self.cursor);
            self.release_injected(at);
        }
        self.forget_handle();
    }

    fn forget_handle(&mut self) {
        self.alive = false;
        self.tap = None;
        self.tap_enabled = false;
        self.mask = 0;
        self.mode = TapMode::Pass;
        self.generation = 0;
        self.latched = false;
        self.restore_id = 0;
        self.inhibit = false;
        self.queue.clear();
        self.sticky.clear();
        self.seq = 0;
        self.dissociated = false;
        self.hidden = false;
        self.chord_key = None;
        // T1's bitmaps live in the handle: a new one knows nothing held.
        self.t1_keys = 0;
        self.t1_buttons = 0;
        self.preheld_keys = 0;
        self.preheld_buttons = 0;
    }

    /// `muster_input_create` after a destroy or crash.
    pub fn create(&mut self) {
        let now = self.now();
        self.alive = true;
        self.last_heartbeat = now;
        self.watchdog_raised = false;
        self.t1_last = now;
    }

    fn handle(&self) -> ShimResult<()> {
        if self.alive {
            Ok(())
        } else {
            Err(ShimError::State)
        }
    }

    /// R63 for every post other than a release, in its order: inhibit
    /// (`MI_E_INHIBITED`), then the console sample (`MI_E_LOCKED`), then the
    /// restore latch (`MI_E_LATCHED`).
    fn gate(&self) -> ShimResult<()> {
        self.handle()?;
        if self.inhibit {
            return Err(ShimError::Inhibited);
        }
        if !self.console.usable() {
            return Err(ShimError::Locked);
        }
        if self.latched {
            return Err(ShimError::Latched);
        }
        Ok(())
    }

    /// R63 and R65 for ups of held keys and buttons and for
    /// `post_repair_up`: allowed on a locked console and while latched, but
    /// refused while inhibit is set (R64).
    fn release_gate(&self) -> ShimResult<()> {
        self.handle()?;
        if self.inhibit {
            return Err(ShimError::Inhibited);
        }
        Ok(())
    }

    /// Whether the running tap sees events of `cg_type`: the handle exists,
    /// the tap is started and enabled, and the type is in its measured mask
    /// (R43, R44).
    fn sees(&self, cg_type: u32) -> bool {
        self.alive
            && self.tap.is_some()
            && self.tap_enabled
            && cg_type < 64
            && self.mask & (1u64 << cg_type) != 0
    }

    fn move_cursor(&mut self, dx: f64, dy: f64) {
        let to = (self.cursor.x + dx, self.cursor.y + dy);
        if self.displays.iter().any(|d| d.bounds.contains(to.0, to.1)) {
            self.cursor = LocalPoint { x: to.0, y: to.1 };
            return;
        }
        let current = self
            .displays
            .iter()
            .find(|d| d.bounds.contains(self.cursor.x, self.cursor.y))
            .or(self.displays.first());
        if let Some(d) = current {
            let r = d.bounds;
            self.cursor = LocalPoint {
                x: to.0.max(r.x).min(r.max_x() - 1.0),
                y: to.1.max(r.y).min(r.max_y() - 1.0),
            };
        }
    }

    fn event_flags(&self) -> u64 {
        let lock = if self.caps { flags::ALPHA_SHIFT } else { 0 };
        macos::modifiers_to_flags(self.physical_mods) | lock
    }

    /// The decision of R49 for one event of `cg_type`: `None` when nothing
    /// is recorded. A listen-only tap sees plain motion only (R43).
    fn decide(&mut self, cg_type: u32, up: Option<HeldBit>) -> Option<Disposition> {
        if !self.sees(cg_type) {
            return None;
        }
        match self.tap? {
            TapOption::ListenOnly => Some(Disposition::Passed),
            TapOption::Filter => {
                if self.mode == TapMode::Suppress {
                    let preheld = match up {
                        Some(HeldBit::Key(vk)) => {
                            let bit = 1u128 << (vk & 127);
                            let was = self.preheld_keys & bit != 0;
                            self.preheld_keys &= !bit;
                            was
                        }
                        Some(HeldBit::Button(n)) => {
                            let bit = 1u32 << (n & 31);
                            let was = self.preheld_buttons & bit != 0;
                            self.preheld_buttons &= !bit;
                            was
                        }
                        None => false,
                    };
                    Some(if preheld {
                        Disposition::PassedPreheld
                    } else {
                        Disposition::Suppressed
                    })
                } else {
                    Some(Disposition::Passed)
                }
            }
        }
    }

    fn record(&mut self, mut r: ShimRecord, disposition: Disposition) {
        if self.queue.len() >= self.queue_capacity {
            if self.mode == TapMode::Suppress && disposition == Disposition::Suppressed {
                self.overflow_escapes += 1;
                self.local_restore(Notice::Overflow, 0);
            } else {
                // R53: in mode Pass a full ring drops the record.
                self.seq += 1;
                self.dropped_pass += 1;
            }
            return;
        }
        self.seq += 1;
        r.seq = self.seq;
        r.kind = 0;
        r.t_capture_ns = self.now();
        r.mode_gen = self.generation;
        r.origin = Origin::Hardware as u8;
        r.disposition = disposition as u8;
        r.x = self.cursor.x;
        r.y = self.cursor.y;
        r.keyboard_type = 40;
        self.queue.push_back(r);
    }

    /// One hardware event: macOS updates the cursor and the state table,
    /// then the tap, if it sees the event, updates T1's physical-held
    /// bitmaps (R49 F4), decides and records it (R49, R88). Keys and buttons
    /// pressed while no tap sees them are unknown to T1, as on a Mac.
    pub fn hardware(&mut self, event: Hardware) {
        match event {
            Hardware::Motion { dx, dy } => {
                if !self.dissociated {
                    self.move_cursor(dx, dy);
                }
                let cg_type = match self.physical_buttons {
                    0 => 5,
                    b if b & 1 != 0 => 6,
                    b if b & 2 != 0 => 7,
                    _ => 27,
                };
                if let Some(disposition) = self.decide(cg_type, None) {
                    let r = ShimRecord {
                        cg_type,
                        dx,
                        dy,
                        ..ShimRecord::default()
                    };
                    self.record(r, disposition);
                }
            }
            Hardware::Button { button, down } => {
                let n = button.number();
                let bit = 1u32 << n;
                if down {
                    self.physical_buttons |= bit;
                } else {
                    self.physical_buttons &= !bit;
                }
                let cg_type = match (button, down) {
                    (Button::Left, true) => 1,
                    (Button::Left, false) => 2,
                    (Button::Right, true) => 3,
                    (Button::Right, false) => 4,
                    (_, true) => 25,
                    (_, false) => 26,
                };
                if self.sees(cg_type) {
                    if down {
                        self.t1_buttons |= bit;
                    } else {
                        self.t1_buttons &= !bit;
                    }
                }
                let up = (!down).then_some(HeldBit::Button(n));
                if let Some(disposition) = self.decide(cg_type, up) {
                    let r = ShimRecord {
                        cg_type,
                        button: n,
                        flags: self.event_flags(),
                        ..ShimRecord::default()
                    };
                    self.record(r, disposition);
                }
            }
            Hardware::Key { vk, down } => {
                let bit = 1u128 << (vk & 127);
                let repeat = down && self.physical_keys & bit != 0;
                if down {
                    self.physical_keys |= bit;
                } else {
                    self.physical_keys &= !bit;
                }
                let cg_type = if down { 10 } else { 11 };
                if self.sees(cg_type) {
                    if down {
                        self.t1_keys |= bit;
                    } else {
                        self.t1_keys &= !bit;
                    }
                }
                // R88: the chord matches only while suppressing; its key's
                // down, repeats and up are never recorded.
                if self.chord_key == Some(vk) {
                    if !down {
                        self.chord_key = None;
                    }
                    return;
                }
                if down && !repeat && self.matches_chord(vk) {
                    self.chord_hits += 1;
                    self.chord_key = Some(vk);
                    let index = self
                        .chords
                        .iter()
                        .position(|c| c.keycode == vk)
                        .and_then(|i| u32::try_from(i).ok())
                        .unwrap_or(0);
                    self.local_restore(Notice::Chord, index);
                    return;
                }
                let up = (!down).then_some(HeldBit::Key(vk));
                if let Some(disposition) = self.decide(cg_type, up) {
                    let r = ShimRecord {
                        cg_type,
                        keycode: vk,
                        autorepeat: u8::from(repeat),
                        flags: self.event_flags(),
                        ..ShimRecord::default()
                    };
                    self.record(r, disposition);
                }
            }
            Hardware::Modifier { vk, down } => {
                let bit = 1u128 << (vk & 127);
                if down {
                    self.physical_keys |= bit;
                } else {
                    self.physical_keys &= !bit;
                }
                if let Some(modifier) = modifier_of(vk) {
                    self.physical_mods = self.physical_mods.after(modifier, down);
                }
                // Modifier sides from the flags-changed device bits (F4).
                if self.sees(12) {
                    if down {
                        self.t1_keys |= bit;
                    } else {
                        self.t1_keys &= !bit;
                    }
                }
                let up = (!down).then_some(HeldBit::Key(vk));
                if let Some(disposition) = self.decide(12, up) {
                    let r = ShimRecord {
                        cg_type: 12,
                        keycode: vk,
                        flags: self.event_flags(),
                        ..ShimRecord::default()
                    };
                    self.record(r, disposition);
                }
            }
            Hardware::Scroll { lines } => {
                if let Some(disposition) = self.decide(22, None) {
                    let r = ShimRecord {
                        cg_type: 22,
                        line_dy: lines,
                        wheel_dy: lines.round() as i32,
                        flags: self.event_flags(),
                        ..ShimRecord::default()
                    };
                    self.record(r, disposition);
                }
            }
        }
    }

    fn matches_chord(&self, vk: u16) -> bool {
        self.sees(10)
            && self.tap == Some(TapOption::Filter)
            && self.mode == TapMode::Suppress
            && self.chords.iter().any(|c| {
                c.keycode == vk && self.event_flags() & flags::CHORD_MODIFIERS == c.required_flags
            })
    }
}

#[derive(Clone, Copy, Debug)]
enum HeldBit {
    Key(u16),
    Button(u8),
}

impl Shim for SimShim {
    fn set_mode(&mut self, mode: TapMode, generation: u64) -> ShimResult<()> {
        self.handle()?;
        if generation < self.generation {
            return Err(ShimError::Stale);
        }
        if mode == TapMode::Suppress && self.latched {
            return Err(ShimError::Latched);
        }
        match (self.mode, mode) {
            (TapMode::Pass, TapMode::Suppress) => {
                // R121, F5: what T1 knows is down now was passed; its up
                // passes too.
                self.preheld_keys = self.t1_keys;
                self.preheld_buttons = self.t1_buttons;
            }
            (_, TapMode::Pass) => {
                self.preheld_keys = 0;
                self.preheld_buttons = 0;
            }
            _ => {}
        }
        self.mode = mode;
        self.generation = generation;
        self.calls.push(SimCall::SetMode(mode, generation));
        Ok(())
    }

    /// R85, R140 item 5: only the current restore id clears the latch. An
    /// older id is `MI_E_STALE` (R35); an id this handle never issued is an
    /// argument error. A refused acknowledgement keeps the latch and is not
    /// recorded as a call.
    fn ack_restore(&mut self, restore_id: u64) -> ShimResult<()> {
        self.handle()?;
        if restore_id < self.restore_id {
            return Err(ShimError::Stale);
        }
        if restore_id > self.restore_id {
            return Err(ShimError::Arg);
        }
        self.latched = false;
        self.calls.push(SimCall::AckRestore(restore_id));
        Ok(())
    }

    fn tap_start(
        &mut self,
        _location: TapLocation,
        option: TapOption,
        requested_mask: u64,
    ) -> ShimResult<u64> {
        self.handle()?;
        if let Some(error) = self.tap_start_error {
            return Err(error);
        }
        self.tap = Some(option);
        self.tap_enabled = true;
        self.mask = match option {
            TapOption::ListenOnly => requested_mask & LISTEN_ONLY_MASK,
            TapOption::Filter if self.key_bits_cleared => requested_mask & !KEY_BITS,
            TapOption::Filter => requested_mask,
        };
        self.calls.push(SimCall::TapStart(option));
        Ok(self.mask)
    }

    fn tap_stop(&mut self) -> ShimResult<()> {
        self.handle()?;
        self.tap = None;
        self.tap_enabled = false;
        self.mask = 0;
        self.calls.push(SimCall::TapStop);
        Ok(())
    }

    fn drain(&mut self, out: &mut [ShimRecord]) -> ShimResult<usize> {
        if let Some(error) = self.drain_error {
            return Err(error);
        }
        self.handle()?;
        let mut count = 0;
        while count < out.len() && !self.sticky.is_empty() {
            let (notice, arg) = self.sticky.remove(0);
            out[count] = ShimRecord {
                kind: 1,
                notice: notice as u16,
                notice_arg: arg,
                ..ShimRecord::default()
            };
            count += 1;
        }
        while count < out.len() {
            let Some(r) = self.queue.pop_front() else {
                break;
            };
            out[count] = r;
            count += 1;
        }
        Ok(count)
    }

    fn wait(&mut self, _timeout_ms: u32) -> ShimResult<bool> {
        self.handle()?;
        Ok(!self.queue.is_empty() || !self.sticky.is_empty())
    }

    fn heartbeat(&mut self) -> ShimResult<()> {
        self.handle()?;
        let now = self.now();
        self.last_heartbeat = now;
        self.watchdog_raised = false;
        self.heartbeats.push(now);
        Ok(())
    }

    fn status(&mut self) -> ShimResult<ShimStatusReport> {
        self.handle()?;
        let now = self.now();
        Ok(ShimStatusReport {
            tap_enabled: self.tap.is_some() && self.tap_enabled,
            effective_mask: self.mask,
            queue_depth: u32::try_from(self.queue.len()).unwrap_or(u32::MAX),
            queue_capacity: u32::try_from(self.queue_capacity).unwrap_or(u32::MAX),
            dropped_pass: self.dropped_pass,
            watchdog_trips: self.watchdog_trips,
            overflow_escapes: self.overflow_escapes,
            chord_hits: self.chord_hits,
            last_heartbeat_age_ms: now.saturating_sub(self.last_heartbeat) / MS,
            t1_tick: self.t1_tick,
            latched: self.latched,
            restore_id: self.restore_id,
            hidden_by_shim: self.hidden,
            dissociated_by_shim: self.dissociated,
            inhibit: self.inhibit,
            ..ShimStatusReport::default()
        })
    }

    fn post_motion(
        &mut self,
        at: LocalPoint,
        _delta: Delta,
        drag: Option<Button>,
        _click_state: u8,
        _flags: u64,
    ) -> ShimResult<Posted> {
        self.gate()?;
        self.cursor = at;
        self.calls.push(SimCall::Motion { at, drag });
        Ok(Posted::Done)
    }

    fn post_button(
        &mut self,
        button: Button,
        down: bool,
        at: LocalPoint,
        click_state: u8,
        _flags: u64,
    ) -> ShimResult<Posted> {
        if down {
            self.gate()?;
        } else {
            self.release_gate()?;
        }
        if !self.injected.button(button, down) {
            return Ok(Posted::Noop);
        }
        let bit = 1u32 << button.number();
        if down {
            self.hid_buttons |= bit;
        } else {
            self.hid_buttons &= !bit;
        }
        self.calls.push(SimCall::Button {
            button,
            down,
            at,
            click: click_state,
        });
        Ok(Posted::Done)
    }

    fn post_scroll(
        &mut self,
        at: LocalPoint,
        scroll: &ScrollPost,
        _flags: u64,
    ) -> ShimResult<Posted> {
        self.gate()?;
        self.injected.scroll(scroll.phase, scroll.momentum);
        self.calls.push(SimCall::Scroll { at });
        Ok(Posted::Done)
    }

    fn post_key(
        &mut self,
        vk: u16,
        down: bool,
        autorepeat: bool,
        flags: u64,
        _keyboard_type: u8,
    ) -> ShimResult<Posted> {
        if vk >= 128 {
            return Err(ShimError::Arg);
        }
        if down {
            self.gate()?;
        } else {
            self.release_gate()?;
        }
        if !self.injected.key(vk, down, autorepeat) {
            return Ok(Posted::Noop);
        }
        let bit = 1u128 << vk;
        if down {
            self.hid_keys |= bit;
        } else {
            self.hid_keys &= !bit;
        }
        self.calls.push(SimCall::Key {
            vk,
            down,
            repeat: autorepeat,
            flags,
        });
        Ok(Posted::Done)
    }

    fn release_all(&mut self, at: Option<LocalPoint>) -> ShimResult<u32> {
        self.handle()?;
        Ok(self.release_injected(at))
    }

    fn set_inhibit(&mut self, inhibit: bool) -> ShimResult<()> {
        self.handle()?;
        if inhibit {
            let at = Some(self.cursor);
            self.release_injected(at);
        }
        self.inhibit = inhibit;
        self.calls.push(SimCall::SetInhibit(inhibit));
        Ok(())
    }

    fn injected_state(&mut self) -> ShimResult<InjectedState> {
        self.handle()?;
        Ok(InjectedState {
            keys: self.injected.keys(),
            buttons: self.injected.buttons(),
        })
    }

    fn post_repair_up(
        &mut self,
        kind: RepairKind,
        code: u16,
        _at: Option<LocalPoint>,
        _flags: u64,
    ) -> ShimResult<Posted> {
        // R65: the gate of a release (allowed on a locked console, refused
        // while inhibit is set); the injected-held bitmaps never change.
        self.release_gate()?;
        match kind {
            RepairKind::Key if code < 128 => self.hid_keys &= !(1u128 << code),
            RepairKind::Button if code <= 31 => self.hid_buttons &= !(1u32 << code),
            _ => return Err(ShimError::Arg),
        }
        self.calls.push(SimCall::RepairUp(kind, code));
        Ok(Posted::Done)
    }

    /// R66, R64: refused while inhibit is set first, then when the console
    /// sample says not on console or login not done; allowed on a locked
    /// console that is on console (R92).
    fn warp(&mut self, at: LocalPoint, reassociate: bool) -> ShimResult<()> {
        self.handle()?;
        if self.inhibit {
            return Err(ShimError::Inhibited);
        }
        if !self.console.on_console || !self.console.login_done {
            return Err(ShimError::Locked);
        }
        self.cursor = at;
        if reassociate {
            self.dissociated = false;
        }
        self.calls.push(SimCall::Warp(at, reassociate));
        Ok(())
    }

    fn associate(&mut self, connected: bool) -> ShimResult<()> {
        self.handle()?;
        if !connected {
            if self.mode == TapMode::Pass {
                return Err(ShimError::State);
            }
            if self.latched {
                return Err(ShimError::Latched);
            }
        }
        self.dissociated = !connected;
        self.calls.push(SimCall::Associate(connected));
        Ok(())
    }

    fn cursor_hide(&mut self) -> ShimResult<()> {
        self.handle()?;
        if self.mode == TapMode::Pass {
            return Err(ShimError::State);
        }
        if self.latched {
            return Err(ShimError::Latched);
        }
        self.hidden = true;
        self.calls.push(SimCall::CursorHide);
        Ok(())
    }

    fn cursor_show(&mut self) -> ShimResult<()> {
        self.handle()?;
        self.hidden = false;
        self.calls.push(SimCall::CursorShow);
        Ok(())
    }

    fn cursor_location(&mut self) -> ShimResult<LocalPoint> {
        Ok(self.cursor)
    }

    fn displays(&mut self) -> ShimResult<Vec<ShimDisplay>> {
        Ok(self.displays.clone())
    }

    fn console(&mut self) -> ShimResult<ConsoleSample> {
        Ok(self.console)
    }

    fn secure_input(&mut self) -> ShimResult<bool> {
        Ok(self.secure_input)
    }

    fn caps_lock(&mut self) -> ShimResult<bool> {
        Ok(self.caps)
    }

    /// R76: subject to the gate of R63.
    fn set_caps_lock(&mut self, on: bool) -> ShimResult<()> {
        self.gate()?;
        self.caps = on;
        self.calls.push(SimCall::SetCapsLock(on));
        Ok(())
    }

    fn double_click_interval_ms(&mut self) -> ShimResult<u32> {
        Ok(500)
    }

    fn keyboard_layout_class(&mut self, _keyboard_type: u8) -> ShimResult<u32> {
        Ok(macos::LAYOUT_ANSI)
    }

    /// R122: `down` from the system state table, which includes the
    /// hardware; `physically_down` from T1's physical-held bitmaps only, so
    /// a key held before the tap started reads not physically down (R144
    /// accepts the extra up that follows).
    fn key_state(&mut self, vk: u16) -> ShimResult<HeldState> {
        let bit = 1u128 << (vk & 127);
        Ok(HeldState {
            down: (self.hid_keys | self.physical_keys) & bit != 0,
            physically_down: self.t1_keys & bit != 0,
        })
    }

    /// R122, as `key_state` for buttons.
    fn button_state(&mut self, button: Button) -> ShimResult<HeldState> {
        let bit = 1u32 << button.number();
        Ok(HeldState {
            down: (self.hid_buttons | self.physical_buttons) & bit != 0,
            physically_down: self.t1_buttons & bit != 0,
        })
    }

    fn idle_seconds(&mut self) -> ShimResult<f64> {
        Ok(self.idle_seconds)
    }

    fn permissions(&mut self) -> ShimResult<InputPermissions> {
        Ok(self.permissions)
    }

    fn request(&mut self, _which: PermissionRequest) -> ShimResult<InputPermissions> {
        Ok(self.permissions)
    }
}

// ---------------------------------------------------------------------------
// The desk
// ---------------------------------------------------------------------------

/// One display of a simulated Mac: its local bounds and where the owner's
/// saved layout puts it on the desk.
#[derive(Clone, Debug, PartialEq)]
pub struct SimDisplay {
    pub uuid: String,
    pub local: Rect,
    pub desk_x: f64,
    pub desk_y: f64,
}

impl SimDisplay {
    pub fn new(uuid: &str, local: Rect, desk_x: f64, desk_y: f64) -> SimDisplay {
        SimDisplay {
            uuid: uuid.into(),
            local,
            desk_x,
            desk_y,
        }
    }

    /// The display as `muster_input_displays` reports it.
    pub fn shim(&self, id: u32) -> ShimDisplay {
        ShimDisplay {
            id,
            uuid: self.uuid.clone(),
            is_main: id == 1,
            is_builtin: false,
            is_mirror_secondary: false,
            bounds: self.local,
        }
    }
}

/// Something the desk layer did that is not a shim call.
#[derive(Clone, Debug, PartialEq)]
pub enum SimEvent {
    /// The desk layer revoked `visitor`'s stream on `host` (R146).
    Revoked {
        visitor: DeviceId,
        host: DeviceId,
        reason: RevokeReason,
    },
    /// The Remote engine bound on `host` (R146).
    RemoteBound(DeviceId),
    /// The menu bar panel of a Mac reported this.
    Report(DeviceId, Report),
    /// A Mac locked because the desk asked it to.
    LockedForDesk(DeviceId),
}

/// One simulated Mac.
#[derive(Debug)]
pub struct SimMac {
    pub id: DeviceId,
    pub shim: SimShim,
    pub source: SourceEngine,
    pub target: TargetEngine,
    pub cadence: Cadence,
    pub readiness: Readiness,
    pub availability: Availability,
    pub inhibit: Inhibit,
    pub activity: UserActivity,
    pub lock: LockTogether,
    pub journal: CrashJournal,
    /// The crash-recovery file (R144).
    pub crash_file: Vec<u8>,
    /// How often the crash-recovery file was rewritten.
    pub crash_file_writes: u64,
    pub secure: SecureInputWatch,
    pub liveness: Liveness,
    pub tap_retry: TapRetry,
    pub display_watch: DisplayWatch,
    /// The PeerLink connection is up.
    pub connected: bool,
    /// Announces that it accepts cursor placement while locked (R92).
    pub placement: bool,
    /// The engine thread is stalled: no drain, no heartbeat, no
    /// acknowledgement (R83, R94).
    pub stalled: bool,
    /// The adapter never finishes starting (R143).
    pub start_blocked: bool,
    /// Asleep or about to sleep.
    pub sleeping: bool,
    /// The epoch this Mac's source engine is armed at.
    pub armed: Option<Epoch>,
    /// User activity declared because injected input does not reset idle
    /// time by itself (R147).
    pub declared_activity: u64,
    /// Locks performed because the desk asked.
    pub desk_locks: u32,
    pub locked_use: Option<LockedUseRequest>,
    running: bool,
}

impl SimMac {
    /// The adapter runs (created and not failed or crashed).
    pub fn running(&self) -> bool {
        self.running
    }

    /// This Mac as the desk sees it; Locked Use withdraws placement (R92,
    /// R94).
    pub fn member(&self) -> Member {
        Member::new(
            self.id,
            &self.availability,
            self.running && self.readiness.is_ready(),
            self.connected,
            self.placement,
        )
    }

    /// The console a person sees is locked.
    pub fn locked(&self) -> bool {
        !self.shim.console.usable()
    }
}

/// A Mac of a [`SimDesk`]: its id and its displays.
#[derive(Clone, Debug, PartialEq)]
pub struct SimMacSpec {
    pub id: DeviceId,
    pub displays: Vec<SimDisplay>,
}

/// The tick of [`SimDesk::step`].
pub const TICK_NS: u64 = 10 * MS;

/// Several Macs and the desk layer between them (see the module
/// documentation).
#[derive(Debug)]
pub struct SimDesk {
    pub clock: SimClock,
    pub macs: Vec<SimMac>,
    pub streams: Streams,
    pub sharing: Sharing,
    /// Every engine output, by the Mac that produced it.
    pub log: Vec<(DeviceId, Outgoing)>,
    pub events: Vec<SimEvent>,
    /// The desk-wide "lock together" setting, off by default.
    pub locks_together: bool,
    /// Desk-wide dimming restored after the chord (R90).
    pub dimming_restores: u32,
    /// Messages lost because the link was cut.
    pub undelivered: u64,
    /// The owner's saved arrangement: every panel ever seen, with its desk
    /// frame.
    layout: Vec<Panel>,
    epochs: u64,
    last_members: Vec<Member>,
}

fn epoch_for(n: u64) -> Epoch {
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes[15] = 0xD5;
    Epoch(bytes)
}

impl SimDesk {
    /// A desk of these Macs with the owner's layout from their displays'
    /// desk positions. Every adapter starts at time zero and is ready at
    /// once; sharing has not started.
    pub fn new(specs: Vec<SimMacSpec>) -> SimDesk {
        let clock = SimClock::new();
        let mut layout = Vec::new();
        let mut macs = Vec::new();
        for spec in specs {
            let displays: Vec<ShimDisplay> = spec
                .displays
                .iter()
                .zip(1u32..)
                .map(|(d, id)| d.shim(id))
                .collect();
            for d in &spec.displays {
                layout.push(Panel {
                    id: Panel::id_for(&spec.id, &d.uuid),
                    device: spec.id,
                    name: String::new(),
                    local: d.local,
                    frame: Rect::new(d.desk_x, d.desk_y, d.local.width, d.local.height),
                });
            }
            macs.push(SimMac {
                id: spec.id,
                shim: SimShim::new(clock.clone(), displays),
                source: SourceEngine::new(spec.id),
                target: TargetEngine::new(spec.id, TargetConfig::default()),
                cadence: Cadence::new(),
                readiness: Readiness::default(),
                availability: Availability::default(),
                inhibit: Inhibit::default(),
                activity: UserActivity::new(true),
                lock: LockTogether::default(),
                journal: CrashJournal::default(),
                crash_file: Vec::new(),
                crash_file_writes: 0,
                secure: SecureInputWatch::default(),
                liveness: Liveness::default(),
                tap_retry: TapRetry::default(),
                display_watch: DisplayWatch::default(),
                connected: true,
                placement: true,
                stalled: false,
                start_blocked: false,
                sleeping: false,
                armed: None,
                declared_activity: 0,
                desk_locks: 0,
                locked_use: None,
                running: false,
            });
        }
        let mut desk = SimDesk {
            clock,
            macs,
            streams: Streams::default(),
            sharing: Sharing::new(),
            log: Vec::new(),
            events: Vec::new(),
            locks_together: false,
            dimming_restores: 0,
            undelivered: 0,
            layout,
            epochs: 0,
            last_members: Vec::new(),
        };
        for i in 0..desk.macs.len() {
            desk.read_displays(i);
            desk.start_adapter_at(i);
        }
        desk.reconcile();
        desk
    }

    pub fn now(&self) -> u64 {
        self.clock.now()
    }

    pub fn index(&self, id: DeviceId) -> usize {
        self.macs
            .iter()
            .position(|m| m.id == id)
            .expect("a Mac of this desk")
    }

    pub fn mac(&mut self, id: DeviceId) -> &mut SimMac {
        let i = self.index(id);
        &mut self.macs[i]
    }

    pub fn members(&self) -> Vec<Member> {
        self.macs.iter().map(SimMac::member).collect()
    }

    /// The epoch every armed Mac shares, if any is armed.
    pub fn epoch(&self) -> Option<Epoch> {
        self.sharing.active()
    }

    /// Whether `id` is armed at the active epoch.
    pub fn armed(&self, id: DeviceId) -> bool {
        let mac = &self.macs[self.index(id)];
        mac.armed.is_some() && mac.armed == self.sharing.active()
    }

    pub fn take_log(&mut self) -> Vec<(DeviceId, Outgoing)> {
        std::mem::take(&mut self.log)
    }

    pub fn take_calls(&mut self, id: DeviceId) -> Vec<SimCall> {
        self.mac(id).shim.take_calls()
    }

    /// Reports the menu bar panel of `id` showed.
    pub fn reports(&self, id: DeviceId) -> Vec<Report> {
        self.events
            .iter()
            .filter_map(|e| match e {
                SimEvent::Report(mac, report) if *mac == id => Some(*report),
                _ => None,
            })
            .collect()
    }

    // -- sharing ----------------------------------------------------------

    /// The owner starts sharing.
    pub fn start(&mut self) {
        let members = self.members();
        let next = epoch_for(self.epochs + 1);
        let used = Cell::new(false);
        let commands = self.sharing.start(&members, || {
            used.set(true);
            next
        });
        if used.get() {
            self.epochs += 1;
        }
        self.last_members = members;
        self.execute(commands);
        self.reconcile();
    }

    /// The owner pauses: the desk is forgotten until started again.
    pub fn pause(&mut self) {
        let now = self.now();
        let commands = self.sharing.pause(PauseReason::Owner, false, now);
        self.execute(commands);
        self.reconcile();
    }

    /// A pause that keeps the desk to resume; it resumes at the next
    /// reconciliation ([`SimDesk::step`]).
    pub fn pause_preserving_intent(&mut self) {
        let now = self.now();
        let commands = self.sharing.pause(PauseReason::Availability, true, now);
        self.execute(commands);
    }

    fn execute(&mut self, commands: Vec<SharingCommand>) {
        for command in commands {
            match command {
                SharingCommand::Arm { epoch } => {
                    self.streams.reset();
                    for i in 0..self.macs.len() {
                        self.arm_mac(i, epoch);
                    }
                }
                SharingCommand::Disarm { trigger } => self.disarm_all(trigger),
                SharingCommand::RestoreDimming => self.dimming_restores += 1,
            }
        }
    }

    fn ensure_tap(&mut self, i: usize, option: TapOption) {
        // R87: after `TAP_REENABLE_FAILED` only the retry starts the tap.
        if self.macs[i].tap_retry.pending().is_some() {
            return;
        }
        let shim = &mut self.macs[i].shim;
        if shim.tap() == Some(option) {
            return;
        }
        if shim.tap().is_some() {
            let _ = shim.tap_stop();
        }
        let mask = match option {
            TapOption::Filter => capture_mask(26),
            TapOption::ListenOnly => LISTEN_ONLY_MASK,
        };
        let _ = shim.tap_start(TapLocation::Session, option, mask);
    }

    /// Arms one Mac per its state (R8 item 1, R93): a filtering tap for an
    /// available Mac, a listen-only tap for a pointer-only one, nothing
    /// otherwise.
    fn arm_mac(&mut self, i: usize, epoch: Epoch) {
        let member = self.macs[i].member();
        let option = if member.available() {
            TapOption::Filter
        } else if member.pointer_only() {
            TapOption::ListenOnly
        } else {
            self.macs[i].armed = None;
            return;
        };
        self.ensure_tap(i, option);
        let mac = &mut self.macs[i];
        mac.source.arm(&mut mac.shim, epoch, &self.streams);
        mac.armed = Some(epoch);
    }

    /// Every source disarms (its releases are delivered), every target
    /// releases what it injected, arbitration forgets every stream (R96).
    fn disarm_all(&mut self, trigger: ReleaseTrigger) {
        let now = self.now();
        let mut pending = Vec::new();
        for i in 0..self.macs.len() {
            let mac = &mut self.macs[i];
            mac.armed = None;
            if !mac.running {
                continue;
            }
            let mut out = Vec::new();
            mac.source
                .disarm(&mut mac.shim, &mut self.streams, trigger, now, &mut out);
            pending.extend(out.into_iter().map(|o| (mac.id, o)));
        }
        for (from, o) in pending {
            self.log.push((from, o.clone()));
            self.deliver(from, o);
        }
        for i in 0..self.macs.len() {
            let mac = &mut self.macs[i];
            if mac.running {
                mac.target.release_all_streams(&mut mac.shim, trigger);
            }
            self.journal(i);
        }
        self.streams.reset();
    }

    /// The desk layer's reconciliation: the arrangement, the destinations,
    /// a pause when membership changed, and the resume (Flowbar
    /// `resumeIfReady`).
    pub fn reconcile(&mut self) {
        let now = self.now();
        let topology = self.arrange();
        if topology != *self.streams.topology() {
            let commands = self.sharing.displays_changed(now);
            self.execute(commands);
            self.streams.set_topology(topology);
        }
        let members = self.members();
        if members != self.last_members {
            let lost = self.last_members.iter().any(|old| {
                old.connected
                    && members
                        .iter()
                        .any(|m| m.device == old.device && !m.connected)
            });
            let commands = if lost {
                self.sharing.peer_lost(now)
            } else {
                self.sharing.availability_changed(now)
            };
            self.execute(commands);
            self.last_members = members.clone();
        }
        apply_members(&mut self.streams, &members);
        let next = epoch_for(self.epochs + 1);
        let used = Cell::new(false);
        let commands = self.sharing.resume_if_ready(&members, || {
            used.set(true);
            next
        });
        if used.get() {
            self.epochs += 1;
        }
        self.execute(commands);
    }

    /// A stand-in for the arrangement of the saved layout (the desk
    /// arranger is not part of this crate): every current panel keeps its
    /// saved origin; a panel whose width changed moves the panels to its
    /// right on its row by the difference, so a resized display leaves no
    /// gap and the original layout returns with the original size; a
    /// panel never seen is appended at the right. Macs without displays
    /// contribute nothing; a disconnected Mac keeps its last panels.
    fn arrange(&mut self) -> Topology {
        let mut current: Vec<Panel> = Vec::new();
        for mac in &self.macs {
            current.extend(mac.display_watch.panels().iter().cloned());
        }
        let mut shifts: Vec<(f64, f64, f64, f64)> = Vec::new();
        for panel in &current {
            if let Some(saved) = self.layout.iter().find(|s| s.id == panel.id) {
                let d = panel.local.width - saved.local.width;
                if d != 0.0 {
                    shifts.push((saved.frame.max_x(), saved.frame.y, saved.frame.max_y(), d));
                }
            }
        }
        let mut panels = Vec::new();
        let mut right = self
            .layout
            .iter()
            .map(|p| p.frame.max_x())
            .fold(0.0f64, f64::max);
        for panel in current {
            let frame = match self.layout.iter().find(|s| s.id == panel.id) {
                Some(saved) => {
                    let dx: f64 = shifts
                        .iter()
                        .filter(|(edge, y0, y1, _)| {
                            saved.frame.x >= *edge
                                && saved.frame.y < *y1
                                && saved.frame.max_y() > *y0
                        })
                        .map(|(_, _, _, d)| d)
                        .sum();
                    Rect::new(
                        saved.frame.x + dx,
                        saved.frame.y,
                        panel.local.width,
                        panel.local.height,
                    )
                }
                None => {
                    let frame = Rect::new(right, 0.0, panel.local.width, panel.local.height);
                    right = frame.max_x();
                    self.layout.push(Panel {
                        frame,
                        ..panel.clone()
                    });
                    frame
                }
            };
            panels.push(Panel { frame, ..panel });
        }
        Topology::new(panels)
    }

    // -- the engine loop --------------------------------------------------

    /// Advances the desk by `ns` in ticks of [`TICK_NS`]: every Mac runs its
    /// engine loop, then the desk reconciles.
    pub fn step(&mut self, ns: u64) {
        let mut left = ns;
        loop {
            let tick = left.min(TICK_NS);
            self.clock.advance(tick);
            left -= tick;
            for i in 0..self.macs.len() {
                self.engine_loop(i);
            }
            self.reconcile();
            if left == 0 {
                break;
            }
        }
    }

    fn engine_loop(&mut self, i: usize) {
        let now = self.now();
        if let Some(report) = self.macs[i].readiness.poll(now) {
            self.report(i, report);
        }
        if !self.macs[i].running {
            return;
        }
        self.macs[i].shim.advance();
        if self.macs[i].stalled {
            return;
        }
        self.pump(i);
        if !self.macs[i].running {
            return;
        }
        let wanted = self.sharing.wanted();
        let due = self.macs[i].cadence.due(now, wanted);
        if due.secure_input {
            let mut out = Vec::new();
            let mac = &mut self.macs[i];
            let was = mac.secure.is_on();
            let on = mac.secure.poll(
                &mut mac.shim,
                &mut mac.source,
                &mut self.streams,
                now,
                &mut out,
            );
            let id = mac.id;
            self.settle(id, out);
            if on && !was {
                self.report(i, Report::SecureInputOn);
            }
        }
        if due.status {
            let mac = &mut self.macs[i];
            let tap_running = mac.shim.tap().is_some();
            if let Ok(status) = mac.shim.status() {
                if let Some(failure) = mac.liveness.observe(&status, tap_running, now) {
                    self.fail(i, failure);
                    return;
                }
            }
        }
        if due.displays {
            self.read_displays(i);
        }
        let mut out = Vec::new();
        let mac = &mut self.macs[i];
        mac.source.tick(now, &mut out);
        mac.target.tick(&mut mac.shim, now);
        let id = mac.id;
        self.settle(id, out);
        self.journal(i);
        // A Locked Use request the stalled engine could not acknowledge.
        if self.macs[i]
            .locked_use
            .is_some_and(|r| r.poll(now) == LockedUseWait::Waiting)
        {
            self.acknowledge_inhibit(i);
        }
        if self.macs[i].tap_retry.take_due(now) {
            let mac = &mut self.macs[i];
            let started =
                mac.shim
                    .tap_start(TapLocation::Session, TapOption::Filter, capture_mask(26));
            if started.is_err() {
                self.tap_reenable_failed(i);
            }
        }
        let mac = &mut self.macs[i];
        let locks = self.locks_together;
        if mac.lock.poll(now, mac.sleeping, locks, mac.connected) == Some(true) {
            self.lock_others(i);
        }
    }

    /// [`pump`] for one Mac, then delivery of what its source engine said.
    pub fn pump(&mut self, i: usize) {
        let mut clock = self.clock.clone();
        let mut buf = vec![ShimRecord::default(); DRAIN_BATCH];
        let mut out = Vec::new();
        let mac = &mut self.macs[i];
        let result = pump(
            &mut mac.shim,
            &mut mac.source,
            &mut self.streams,
            &mut mac.cadence,
            &mut clock,
            &mut buf,
            &mut out,
        );
        mac.liveness.lost(result.lost);
        let id = mac.id;
        self.settle(id, out);
        if let Some(failure) = result.error.and_then(AdapterFailure::from_error) {
            self.fail(i, failure);
        }
    }

    /// Hardware input at `id`'s own keyboard or mouse, drained at once.
    pub fn hardware(&mut self, id: DeviceId, event: Hardware) {
        let i = self.index(id);
        self.macs[i].shim.hardware(event);
        if self.macs[i].running && !self.macs[i].stalled {
            self.pump(i);
        }
    }

    /// Mouse motion by a raw delta at `id`.
    pub fn motion(&mut self, id: DeviceId, dx: f64, dy: f64) {
        self.hardware(id, Hardware::Motion { dx, dy });
    }

    /// Puts `id`'s cursor at a local point without an event.
    pub fn place_cursor(&mut self, id: DeviceId, x: f64, y: f64) {
        self.mac(id).shim.set_cursor(LocalPoint { x, y });
    }

    /// The desk layer admits `source`'s stream onto `device` at desk point
    /// `at` and seats it in arbitration (R149). The streams the seat ended
    /// are released where they were and their sources are told, as for a
    /// route that ends them (`Outgoing::Ended`, R96); then every engine is
    /// reconciled (R150). `None` when arbitration refuses the seat.
    pub fn seat(
        &mut self,
        source: DeviceId,
        device: DeviceId,
        at: DeskPoint,
    ) -> Option<Vec<(DeviceId, DeviceId)>> {
        let now = self.now();
        let ended = self.streams.seat(&source, &device, at, now)?;
        let out = ended
            .iter()
            .map(|(source, device)| Outgoing::Ended {
                source: *source,
                device: *device,
            })
            .collect();
        self.settle(device, out);
        Some(ended)
    }

    /// Reconciles every engine with arbitration, then delivers `out` and
    /// whatever the reconciliation produced (as the part 1 harness does).
    fn settle(&mut self, from: DeviceId, out: Vec<Outgoing>) {
        let now = self.now();
        let mut pending: Vec<(DeviceId, Outgoing)> = out.into_iter().map(|o| (from, o)).collect();
        for mac in &mut self.macs {
            if !mac.running {
                continue;
            }
            let mut out = Vec::new();
            mac.source
                .sync(&mut mac.shim, &mut self.streams, now, &mut out);
            pending.extend(out.into_iter().map(|o| (mac.id, o)));
        }
        for (from, o) in pending {
            self.log.push((from, o.clone()));
            self.deliver(from, o);
        }
    }

    fn link(&self, a: DeviceId, b: DeviceId) -> bool {
        a == b || (self.macs[self.index(a)].connected && self.macs[self.index(b)].connected)
    }

    fn panels_of(&self, id: DeviceId) -> Vec<Panel> {
        self.streams
            .topology()
            .panels
            .iter()
            .filter(|p| p.device == id)
            .cloned()
            .collect()
    }

    fn journal(&mut self, i: usize) {
        let mac = &mut self.macs[i];
        if let Some(bytes) = mac.journal.observe(CrashRecord::of(&mac.target)) {
            mac.crash_file = bytes;
            mac.crash_file_writes += 1;
        }
    }

    fn deliver(&mut self, from: DeviceId, o: Outgoing) {
        let now = self.now();
        let release = matches!(o, Outgoing::Release { .. });
        match o {
            Outgoing::Input { target, event } | Outgoing::Release { target, event } => {
                if !self.link(from, target) {
                    self.undelivered += 1;
                    return;
                }
                let panels = self.panels_of(target);
                let i = self.index(target);
                let mac = &mut self.macs[i];
                if !mac.running {
                    return;
                }
                let gates = mac.availability.gates(&mac.shim.console);
                mac.target.set_dissociated(mac.source.dissociated());
                // A release on the control path never opens a stream; an
                // event of an older generation is left to validation,
                // which drops it.
                let stale = mac
                    .target
                    .stream(&from)
                    .is_some_and(|s| s.epoch() == event.epoch && event.generation < s.generation());
                if !release && !stale {
                    let _ = mac.target.open_stream(
                        &mut mac.shim,
                        &from,
                        event.epoch,
                        event.generation,
                        now,
                    );
                }
                let posted =
                    mac.target
                        .receive(&mut mac.shim, &gates, &panels, &from, &event, 64, now);
                if posted == Ok(Posted::Done) && mac.activity.injected(now) {
                    mac.declared_activity += 1;
                }
                self.journal(i);
            }
            Outgoing::Place { target, at } => {
                if !self.link(from, target) {
                    self.undelivered += 1;
                    return;
                }
                let panels = self.panels_of(target);
                let mac = self.mac(target);
                if mac.running {
                    let allowed = mac.availability.accepts_placement() && mac.placement;
                    mac.target.place(&mut mac.shim, &panels, at, allowed);
                }
            }
            Outgoing::Ended { source, device } => {
                let i = self.index(device);
                let mac = &mut self.macs[i];
                if mac.running {
                    mac.target
                        .release_stream(&mut mac.shim, &source, ReleaseTrigger::TakenBack);
                }
                self.journal(i);
            }
            Outgoing::Escape(escape) => self.on_escape(from, escape),
            Outgoing::DisplaysChanged => {
                let i = self.index(from);
                self.read_displays(i);
            }
        }
    }

    fn report(&mut self, i: usize, report: Report) {
        let id = self.macs[i].id;
        self.events.push(SimEvent::Report(id, report));
    }

    fn on_escape(&mut self, from: DeviceId, escape: Escape) {
        let kind = escape.kind;
        let i = self.index(from);
        let now = self.now();
        match kind {
            EscapeKind::TapThreadExited => self.fail(i, AdapterFailure::TapThreadExited),
            EscapeKind::TapReenableFailed => self.tap_reenable_failed(i),
            EscapeKind::Locked => {
                // R135: the lock screen disabled the tap; this is the lock.
                let locked = self.macs[i].locked();
                self.macs[i].availability.set(Suspension::Lock, locked);
                self.reconcile();
                // The Mac's engine disarmed itself; an active desk keeps it
                // as what it now is.
                if let Some(epoch) = self.sharing.active() {
                    if self.macs[i].armed.is_none() || self.macs[i].source.mode() == Mode::Disarmed
                    {
                        self.arm_mac(i, epoch);
                    }
                }
            }
            _ => {
                let wanted = self.sharing.wanted();
                let commands = self.sharing.on_escape(&escape, now);
                self.execute(commands);
                if wanted && !self.sharing.wanted() {
                    if let Some(pause) = self.sharing.last_pause() {
                        let reason = pause.reason;
                        self.report(i, Report::SharingStopped(reason));
                    }
                }
            }
        }
    }

    fn tap_reenable_failed(&mut self, i: usize) {
        let now = self.now();
        match self.macs[i].tap_retry.failed(now) {
            TapRetryPlan::RetryAt(_) => {
                let _ = self.macs[i].shim.tap_stop();
                self.report(i, Report::TapRetrying);
            }
            TapRetryPlan::GiveUp => self.fail(i, AdapterFailure::TapReenableFailed),
        }
    }

    /// An adapter failure (R143): destroy, unavailable, pause preserving
    /// intent, report.
    pub fn fail(&mut self, i: usize, failure: AdapterFailure) {
        let now = self.now();
        let Some(actions) = self.macs[i].readiness.fail(failure) else {
            return;
        };
        let mac = &mut self.macs[i];
        if actions.destroy {
            mac.shim.destroy();
            mac.running = false;
            mac.armed = None;
            mac.inhibit.adapter_stopped();
            // What the destroyed handle injected was released with it.
            mac.target = TargetEngine::new(mac.id, TargetConfig::default());
        }
        if actions.mark_unavailable {
            mac.availability.set_failed(true);
        }
        self.journal(i);
        self.report(i, actions.report);
        if actions.pause_preserving_intent {
            let commands = self.sharing.adapter_failed(failure, now);
            self.execute(commands);
        }
        self.reconcile();
    }

    // -- adapter lifecycle (R143, R144) -----------------------------------

    fn start_adapter_at(&mut self, i: usize) {
        let now = self.now();
        if self.macs[i].readiness.start(now) {
            self.boot(i);
        }
    }

    /// Creates the handle and fresh engines (a new handle numbers its
    /// records from 1 again), hands the new source engine the current
    /// Secure Input state before anything arms it (R133; see
    /// [`SecureInputWatch::poll`]), then [`SimDesk::finish_start`].
    fn boot(&mut self, i: usize) {
        let now = self.now();
        let mac = &mut self.macs[i];
        if !mac.shim.alive() {
            mac.shim.create();
        }
        mac.source = SourceEngine::new(mac.id);
        mac.target = TargetEngine::new(mac.id, TargetConfig::default());
        mac.cadence.reset();
        mac.liveness.reset();
        mac.running = true;
        let was = mac.secure.is_on();
        let mut out = Vec::new();
        let on = mac.secure.poll(
            &mut mac.shim,
            &mut mac.source,
            &mut self.streams,
            now,
            &mut out,
        );
        // A fresh engine sends nothing, so this is empty in practice.
        if !out.is_empty() {
            let id = mac.id;
            self.settle(id, out);
        }
        if on && !was {
            self.report(i, Report::SecureInputOn);
        }
        self.finish_start(i);
    }

    /// The rest of an adapter start, unless [`SimMac::start_blocked`]:
    /// crash recovery before arming (R144), a recorded inhibit (R94), the
    /// measured capabilities (R103, R104) and readiness (R143).
    pub fn finish_start(&mut self, i: usize) {
        let mac = &mut self.macs[i];
        if mac.start_blocked || !mac.running {
            return;
        }
        let record = CrashRecord::decode(&mac.crash_file);
        recover(&mut mac.shim, record);
        mac.crash_file.clear();
        mac.journal.reset();
        if mac.inhibit.pending() {
            mac.inhibit.apply(&mut mac.shim, &mut mac.target);
        }
        let permissions = mac.shim.permissions().unwrap_or_else(|_| all_granted());
        let tap = mac
            .shim
            .tap_start(TapLocation::Session, TapOption::Filter, capture_mask(26));
        let capabilities = InputCapabilities::measure(&permissions, Some(&tap));
        mac.readiness.ready(capabilities);
    }

    /// The owner restarts `id`'s adapter (R143), also after a failure. The
    /// Mac is preparing input again, so an active desk pauses preserving
    /// intent while its old engines still run and their releases are
    /// delivered (R96 "the adapter stops"); a running adapter then stops in
    /// order (`destroy`, R144) and a new one starts with fresh engines,
    /// which join the desk when it resumes under a new epoch (R143).
    pub fn restart_by_owner(&mut self, id: DeviceId) {
        let i = self.index(id);
        let now = self.now();
        let mac = &mut self.macs[i];
        mac.readiness.restart_by_owner(now);
        mac.availability.set_failed(false);
        self.reconcile();
        let mac = &mut self.macs[i];
        if mac.running {
            mac.shim.destroy();
            mac.running = false;
            mac.armed = None;
            mac.inhibit.adapter_stopped();
            // What the destroyed handle injected was released with it.
            mac.target = TargetEngine::new(mac.id, TargetConfig::default());
            self.journal(i);
        }
        self.boot(i);
        self.reconcile();
    }

    /// `musterd` on `id` is killed (R144): nothing is restored, the link
    /// drops.
    pub fn crash(&mut self, id: DeviceId) {
        let i = self.index(id);
        let mac = &mut self.macs[i];
        mac.shim.crash();
        mac.running = false;
        mac.armed = None;
        mac.connected = false;
        mac.readiness.stop();
        // The shim's inhibit died with the handle; a Locked Use request
        // stays recorded and is applied again at the next start (R94).
        mac.inhibit.adapter_stopped();
        mac.journal = CrashJournal::default();
        self.reconcile();
    }

    /// `musterd` on `id` starts again: the adapter starts (recovering from
    /// the crash file) and the link comes back.
    pub fn relaunch(&mut self, id: DeviceId) {
        let i = self.index(id);
        self.start_adapter_at(i);
        self.macs[i].connected = true;
        self.reconcile();
    }

    // -- the world around the desk -----------------------------------------

    fn read_displays(&mut self, i: usize) {
        let mac = &mut self.macs[i];
        let displays = mac.shim.displays().unwrap_or_default();
        let id = mac.id;
        if let Some(panels) = mac.display_watch.observe(&id, &displays) {
            let empty = panels.is_empty();
            mac.availability.set(Suspension::Displays, empty);
        }
    }

    /// `id`'s displays change to `displays` (keeping their desk positions in
    /// the saved layout); the shim raises `DISPLAYS_CHANGED`.
    pub fn set_displays(&mut self, id: DeviceId, displays: Vec<SimDisplay>) {
        let shim_displays = displays
            .iter()
            .zip(1u32..)
            .map(|(d, n)| d.shim(n))
            .collect();
        let mac = self.mac(id);
        mac.shim.displays = shim_displays;
        mac.shim.displays_changed();
    }

    /// Sets or clears a suspension of `id` (Flowbar `setSessionSuspended`);
    /// lock and unlock also change the console the shim reports.
    pub fn suspend(&mut self, id: DeviceId, suspension: Suspension, on: bool) {
        let now = self.now();
        let i = self.index(id);
        let mac = &mut self.macs[i];
        match suspension {
            Suspension::Lock => mac.shim.console.screen_locked = on,
            Suspension::Sleep => {
                mac.sleeping = on;
                mac.lock.power_changed(now);
            }
            _ => {}
        }
        mac.availability.set(suspension, on);
        self.reconcile();
    }

    /// A person locks `id` (Flowbar `screenDidLock`).
    pub fn lock(&mut self, id: DeviceId) {
        let now = self.now();
        let i = self.index(id);
        let mac = &mut self.macs[i];
        let idle = mac.activity.person_idle_ns(mac.shim.idle_seconds, now);
        mac.lock.screen_did_lock(now, idle);
        self.suspend(id, Suspension::Lock, true);
    }

    pub fn unlock(&mut self, id: DeviceId) {
        self.mac(id).lock.screen_did_unlock();
        self.suspend(id, Suspension::Lock, false);
    }

    fn lock_others(&mut self, i: usize) {
        let now = self.now();
        let by = self.macs[i].id;
        let locks = self.locks_together;
        for j in 0..self.macs.len() {
            if j == i || !self.macs[j].connected {
                continue;
            }
            let already = self.macs[j].locked();
            if self.macs[j].lock.lock_requested(now, by, already, locks) {
                let id = self.macs[j].id;
                self.macs[j].desk_locks += 1;
                self.events.push(SimEvent::LockedForDesk(id));
                self.lock(id);
            }
        }
    }

    pub fn cut_link(&mut self, id: DeviceId) {
        self.mac(id).connected = false;
        self.reconcile();
    }

    pub fn restore_link(&mut self, id: DeviceId) {
        self.mac(id).connected = true;
        self.reconcile();
    }

    // -- Locked Use (R94) ----------------------------------------------------

    /// Locked Use on `id` asks the engine for inhibit.
    pub fn begin_locked_use(&mut self, id: DeviceId) {
        let i = self.index(id);
        let now = self.now();
        self.macs[i].locked_use = Some(LockedUseRequest::new(now));
        if !self.macs[i].running {
            self.macs[i].inhibit.record();
            if let Some(request) = self.macs[i].locked_use.as_mut() {
                request.acknowledge(now);
            }
            self.macs[i].availability.set_locked_use(true);
        } else if !self.macs[i].stalled {
            self.acknowledge_inhibit(i);
        }
        self.reconcile();
    }

    fn acknowledge_inhibit(&mut self, i: usize) {
        let now = self.now();
        let mac = &mut self.macs[i];
        let ack = mac.inhibit.apply(&mut mac.shim, &mut mac.target);
        if ack.acknowledges() {
            if let Some(request) = mac.locked_use.as_mut() {
                if request.acknowledge(now) {
                    mac.availability.set_locked_use(true);
                }
            }
        }
        self.journal(i);
    }

    /// What Locked Use on `id` may do now; a request that failed closed is
    /// reported and dropped.
    pub fn locked_use_poll(&mut self, id: DeviceId) -> Option<LockedUseWait> {
        let i = self.index(id);
        let now = self.now();
        let wait = self.macs[i].locked_use?.poll(now);
        if wait == LockedUseWait::FailClosed {
            self.macs[i].locked_use = None;
            self.report(i, Report::LockedUseFailedClosed);
        }
        Some(wait)
    }

    /// Locked Use on `id` ends; inhibit is cleared only when the console
    /// is relocked and the cover released. True when cleared.
    pub fn end_locked_use(&mut self, id: DeviceId, relocked: bool, cover_released: bool) -> bool {
        let i = self.index(id);
        let mac = &mut self.macs[i];
        let running = mac.running;
        let shim = running.then_some(&mut mac.shim);
        let cleared = mac.inhibit.clear(shim, relocked, cover_released);
        if cleared {
            mac.locked_use = None;
            mac.availability.set_locked_use(false);
        }
        self.reconcile();
        cleared
    }

    // -- Muster Remote (R146) ------------------------------------------------

    /// A Muster Remote host offer with REPLACE on `host` (owner decision
    /// 10): the desk visitor's stream is released and revoked, then Remote
    /// binds.
    pub fn remote_replace(&mut self, host: DeviceId) -> Option<DeviceId> {
        let i = self.index(host);
        let mac = &mut self.macs[i];
        let visitor =
            replace_desk_visitor(&mut mac.shim, &mut mac.target, &mut self.streams, &host);
        self.journal(i);
        if let Some(visitor) = visitor {
            self.events.push(SimEvent::Revoked {
                visitor,
                host,
                reason: RevokeReason::RemoteControlled,
            });
            // The visitor's engine learns that its stream ended.
            self.settle(host, Vec::new());
        }
        self.macs[i].availability.set_remote_bound(true);
        self.events.push(SimEvent::RemoteBound(host));
        self.reconcile();
        visitor
    }

    /// The Remote session on `host` ends.
    pub fn remote_unbind(&mut self, host: DeviceId) {
        self.mac(host).availability.set_remote_bound(false);
        self.reconcile();
    }

    /// Muster.app's Remote viewer on `id` starts or stops keyboard capture
    /// (R146).
    pub fn viewer_capture(&mut self, id: DeviceId, on: bool) {
        let now = self.now();
        let i = self.index(id);
        let mut out = Vec::new();
        let mac = &mut self.macs[i];
        mac.source
            .set_remote_viewer_capture(&mut mac.shim, &mut self.streams, on, now, &mut out);
        self.settle(id, out);
    }
}

#[cfg(test)]
mod tests;
