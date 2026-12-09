//! Validation of every inbound desk event on the target (R28, R29) and of
//! every record the macOS shim hands to Rust (R11).
//!
//! Nothing here panics or grows without bound on any input (R29): the held
//! sets are fixed arrays, counters are fixed-size, and every arithmetic path
//! is checked or saturating.

use crate::event::{
    Button, DeskBody, DeskEvent, DeskPoint, Epoch, KeyCode, LocalPoint, Modifier, Modifiers,
    MomentumPhase, ScrollPhase, SourceTime,
};
use crate::geometry::Panel;
use crate::keymap::macos;
use crate::rate::TargetLimiter;

/// Largest encoded event message (R28 item 11).
pub const MAX_MESSAGE_BYTES: usize = 512;
/// Largest absolute coordinate (R28 item 3).
pub const MAX_COORDINATE: f64 = 1_000_000.0;
/// Largest absolute pointer delta (R28 item 3).
pub const MAX_DELTA: f64 = 100_000.0;
/// Largest absolute fixed-point line delta per axis (R28 item 6).
pub const MAX_SCROLL_LINES: f64 = 100.0;
/// Largest absolute point delta per axis (R28 item 6).
pub const MAX_SCROLL_PIXELS: f64 = 10_000.0;
/// Keys held per stream (R28 item 8, R100).
pub const MAX_HELD_KEYS: usize = 64;
/// Buttons held per stream (R28 item 8, R100): every CoreGraphics button.
pub const MAX_HELD_BUTTONS: usize = 32;

/// Why an inbound event was dropped (R28). Each reason is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum DropReason {
    /// Item 11: the encoded message is over 512 bytes.
    TooLarge,
    /// Item 1: the PeerLink connection is not authenticated.
    NotAuthenticated,
    /// Item 1: the source device is not in the desk.
    NotInDesk,
    /// Item 1: this Mac's desk grant for the source lacks keyboard and mouse.
    NotGranted,
    /// Item 2: another desk activation.
    WrongEpoch,
    /// Item 2: another stream generation.
    WrongGeneration,
    /// Item 2: the sequence is not above the last accepted one.
    StaleSequence,
    /// Item 3: a number is NaN or infinite.
    NonFinite,
    /// Item 3: a coordinate or delta is out of bounds.
    OutOfRange,
    /// Item 4: a motion outside every display of this Mac, or a button or
    /// scroll outside with no panel to clamp into.
    OutsideDisplays,
    /// Item 5: `Extra(n)` outside 3..=31.
    InvalidButton,
    /// Item 5: a down for a button already held.
    ButtonAlreadyHeld,
    /// Item 5: an up for a button not held.
    ButtonNotHeld,
    /// Item 6: a scroll delta out of bounds.
    ScrollOutOfRange,
    /// Item 6: a scroll with both a gesture phase and a momentum phase
    /// ([`DeskBody::mixes_scroll_phases`]).
    ScrollPhaseMixed,
    /// Item 6: `Changed`, `Ended` or `Cancelled` without an open gesture.
    ScrollGestureNotOpen,
    /// Item 6: momentum `Continue` or `End` without open momentum.
    MomentumNotOpen,
    /// Item 7: the key code is not in the reverse table.
    UnknownKey,
    /// Item 7: a repeat flag on a key up.
    InvalidRepeat,
    /// Item 7: a repeat for a key this stream does not hold here.
    RepeatNotHeld,
    /// Item 7: a non-repeat down for a key already held.
    KeyAlreadyHeld,
    /// Item 7: an up for a key not held.
    KeyNotHeld,
    /// Item 8: 64 keys are already held.
    TooManyKeys,
    /// Item 10: the console is locked, not on console, or login is not done.
    PolicyLocked,
    /// Item 10: the displays are asleep or the Mac is going to sleep.
    PolicyAsleep,
    /// Item 10: a Locked Use transaction is in progress.
    PolicyLockedUse,
    /// Item 10: keyboard events are refused by policy.
    PolicyKeyboard,
    /// R31: over the target's token bucket for this class.
    RateLimited,
}

impl DropReason {
    pub const ALL: [DropReason; 28] = [
        DropReason::TooLarge,
        DropReason::NotAuthenticated,
        DropReason::NotInDesk,
        DropReason::NotGranted,
        DropReason::WrongEpoch,
        DropReason::WrongGeneration,
        DropReason::StaleSequence,
        DropReason::NonFinite,
        DropReason::OutOfRange,
        DropReason::OutsideDisplays,
        DropReason::InvalidButton,
        DropReason::ButtonAlreadyHeld,
        DropReason::ButtonNotHeld,
        DropReason::ScrollOutOfRange,
        DropReason::ScrollPhaseMixed,
        DropReason::ScrollGestureNotOpen,
        DropReason::MomentumNotOpen,
        DropReason::UnknownKey,
        DropReason::InvalidRepeat,
        DropReason::RepeatNotHeld,
        DropReason::KeyAlreadyHeld,
        DropReason::KeyNotHeld,
        DropReason::TooManyKeys,
        DropReason::PolicyLocked,
        DropReason::PolicyAsleep,
        DropReason::PolicyLockedUse,
        DropReason::PolicyKeyboard,
        DropReason::RateLimited,
    ];
    pub const COUNT: usize = Self::ALL.len();

    /// This reason's slot in [`Counters::drops`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// The facts validation needs that the engine owns elsewhere: the PeerLink
/// connection and grant (R28 item 1) and this Mac's policy state (item 10).
/// Every field must be true for input to be injected.
///
/// The policy gates apply to every event, releases, `Held` and `ReleaseAll`
/// included: R28 item 10 has no release exception, and R91 injects nothing
/// into a locked, asleep or Locked-Use-covered Mac. Nothing stays stuck
/// because the engine releases what a stream holds on this Mac before it
/// reports a gate closed: lock, sleep, display sleep, a resigned session and
/// Locked Use are triggers of R96, and any other refusal is a local exit
/// trigger of R97. It calls `release_all` (whose ups the shim posts even on
/// a locked console, R62, R63) and then [`StreamState::clear_held`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gates {
    /// The connection the event arrived on is authenticated.
    pub authenticated: bool,
    /// The source device is a member of the desk.
    pub source_in_desk: bool,
    /// This Mac's receiver-owned desk grant for the source includes keyboard
    /// and mouse (the clipboard grant is irrelevant).
    pub input_granted: bool,
    /// The console is unlocked, on console, and login is done.
    pub console_unlocked: bool,
    /// The displays are awake and the Mac is not going to sleep.
    pub displays_awake: bool,
    /// No Locked Use transaction is in progress.
    pub no_locked_use: bool,
    /// Keyboard events are not refused by policy.
    pub keyboard_allowed: bool,
}

impl Gates {
    /// Every gate open.
    pub const OPEN: Gates = Gates {
        authenticated: true,
        source_in_desk: true,
        input_granted: true,
        console_unlocked: true,
        displays_awake: true,
        no_locked_use: true,
        keyboard_allowed: true,
    };
}

/// What validation decided for an accepted event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Admission {
    /// For a positioned body: the index into the target's panels and the
    /// target-local point to inject at (R28 item 4).
    pub panel: Option<usize>,
    pub local: Option<LocalPoint>,
    /// A button or scroll outside every display was clamped into the panel
    /// the stream is on (R28 item 4).
    pub clamped: bool,
    /// The event failed only the epoch, generation or sequence check but
    /// releases something held, so it is applied without moving the last
    /// accepted sequence (R28 item 2).
    pub late_release: bool,
    /// `t_source`, clamped to the previous value if it went backwards
    /// (R28 item 9).
    pub t_source: SourceTime,
    pub t_source_clamped: bool,
    /// For a key: the engine's own modifier state after the transition,
    /// which wins over the event's `mods` (R28 item 7).
    pub mods: Option<Modifiers>,
    pub mods_mismatch: bool,
}

/// Drop and adjustment counters of one stream (R28: every drop counts its
/// reason; R100: fixed size).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub drops: [u64; DropReason::COUNT],
    pub accepted: u64,
    pub late_releases: u64,
    pub clamped_points: u64,
    pub t_source_clamped: u64,
    pub mods_mismatch: u64,
}

impl Counters {
    pub fn dropped(&self, reason: DropReason) -> u64 {
        self.drops[reason.index()]
    }
}

/// The keys one stream holds on this target, at most 64 (R28 item 8),
/// without heap allocation (R29).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldKeys {
    codes: [KeyCode; MAX_HELD_KEYS],
    len: usize,
}

impl Default for HeldKeys {
    fn default() -> HeldKeys {
        HeldKeys {
            codes: [KeyCode::default(); MAX_HELD_KEYS],
            len: 0,
        }
    }
}

impl HeldKeys {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn as_slice(&self) -> &[KeyCode] {
        &self.codes[..self.len]
    }

    pub fn contains(&self, code: KeyCode) -> bool {
        self.as_slice().contains(&code)
    }

    /// Adds a key; false if it is already held or the set is full.
    pub fn insert(&mut self, code: KeyCode) -> bool {
        if self.contains(code) || self.len == MAX_HELD_KEYS {
            return false;
        }
        self.codes[self.len] = code;
        self.len += 1;
        true
    }

    /// Removes a key, keeping the press order of the rest.
    pub fn remove(&mut self, code: KeyCode) -> bool {
        let Some(i) = self.as_slice().iter().position(|c| *c == code) else {
            return false;
        };
        self.codes.copy_within(i + 1..self.len, i);
        self.len -= 1;
        true
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
}

/// The target engine's validation state of one stream on this Mac: the
/// fence of R28 item 2 and the held sets items 5–8 check against.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamState {
    epoch: Epoch,
    generation: u64,
    last_sequence: u64,
    last_t: Option<SourceTime>,
    keys: HeldKeys,
    mods: Modifiers,
    buttons: u32,
    gesture_open: bool,
    momentum_open: bool,
    panel: Option<usize>,
    counters: Counters,
}

impl StreamState {
    /// A stream of the active `epoch` at `generation`; the first accepted
    /// sequence must be at least 1.
    pub fn new(epoch: Epoch, generation: u64) -> StreamState {
        StreamState {
            epoch,
            generation,
            last_sequence: 0,
            last_t: None,
            keys: HeldKeys::default(),
            mods: Modifiers::EMPTY,
            buttons: 0,
            gesture_open: false,
            momentum_open: false,
            panel: None,
            counters: Counters::default(),
        }
    }

    pub fn epoch(&self) -> Epoch {
        self.epoch
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn last_sequence(&self) -> u64 {
        self.last_sequence
    }

    pub fn held_keys(&self) -> &HeldKeys {
        &self.keys
    }

    /// The engine's modifier state, derived from the held modifier keys.
    pub fn modifiers(&self) -> Modifiers {
        self.mods
    }

    /// Held buttons, bit `n` for CoreGraphics button `n`.
    pub fn held_buttons(&self) -> u32 {
        self.buttons
    }

    pub fn gesture_open(&self) -> bool {
        self.gesture_open
    }

    pub fn momentum_open(&self) -> bool {
        self.momentum_open
    }

    /// Whether anything is held: keys, buttons, an open gesture or momentum.
    pub fn holds_anything(&self) -> bool {
        !self.keys.is_empty() || self.buttons != 0 || self.gesture_open || self.momentum_open
    }

    pub fn counters(&self) -> &Counters {
        &self.counters
    }

    /// Forgets everything held, after the engine released it on this target
    /// (`release_all`, R96, R97). The fence is unchanged.
    pub fn clear_held(&mut self) {
        self.keys.clear();
        self.mods = Modifiers::EMPTY;
        self.buttons = 0;
        self.gesture_open = false;
        self.momentum_open = false;
    }

    /// A new stream generation: the old one's input was released (R96), and
    /// only events of `generation` pass from now on. Sequences keep counting
    /// within an epoch.
    pub fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
        self.clear_held();
        self.panel = None;
    }

    /// A new desk activation: the fence starts over.
    pub fn rearm(&mut self, epoch: Epoch, generation: u64) {
        let counters = self.counters;
        *self = StreamState::new(epoch, generation);
        self.counters = counters;
    }

    /// Checks one inbound event against every item of R28 without changing
    /// any state. `panels` are this Mac's current panels (desk frames and
    /// local display bounds); `encoded_len` is the size of the message the
    /// event arrived in.
    pub fn check(
        &self,
        gates: &Gates,
        panels: &[Panel],
        event: &DeskEvent,
        encoded_len: usize,
    ) -> Result<Admission, DropReason> {
        // Item 11.
        if encoded_len > MAX_MESSAGE_BYTES {
            return Err(DropReason::TooLarge);
        }
        // Item 1.
        if !gates.authenticated {
            return Err(DropReason::NotAuthenticated);
        }
        if !gates.source_in_desk {
            return Err(DropReason::NotInDesk);
        }
        if !gates.input_granted {
            return Err(DropReason::NotGranted);
        }
        // Items 3, 5, 6 and 7: what can be checked without any state.
        check_values(&event.body)?;
        // Item 2, with the release exception.
        let late_release = match self.fence(event) {
            Ok(()) => false,
            Err(_) if event.body.is_release() && self.holds_target_of(&event.body) => true,
            Err(reason) => return Err(reason),
        };
        // Item 10, for every event, releases included: the engine has
        // already released what the stream held when a gate closed (see
        // [`Gates`]).
        if !gates.console_unlocked {
            return Err(DropReason::PolicyLocked);
        }
        if !gates.displays_awake {
            return Err(DropReason::PolicyAsleep);
        }
        if !gates.no_locked_use {
            return Err(DropReason::PolicyLockedUse);
        }
        if event.body.is_keyboard() && !gates.keyboard_allowed {
            return Err(DropReason::PolicyKeyboard);
        }
        // Item 9.
        let (t_source, t_source_clamped) = match self.last_t {
            Some(last) if event.t_source < last && !late_release => (last, true),
            _ => (event.t_source, false),
        };
        let mut admission = Admission {
            panel: None,
            local: None,
            clamped: false,
            late_release,
            t_source,
            t_source_clamped,
            mods: None,
            mods_mismatch: false,
        };
        // Items 4 to 8.
        match event.body {
            DeskBody::Motion { at, .. } => {
                let (panel, local) = locate(panels, at).ok_or(DropReason::OutsideDisplays)?;
                admission.panel = Some(panel);
                admission.local = Some(local);
            }
            DeskBody::Button { button, down, at } => {
                let held = self.buttons & button_bit(button) != 0;
                if down && held {
                    return Err(DropReason::ButtonAlreadyHeld);
                }
                if !down && !held {
                    return Err(DropReason::ButtonNotHeld);
                }
                self.position(panels, at, &mut admission)?;
            }
            DeskBody::Scroll {
                at,
                phase,
                momentum,
                ..
            } => {
                if phase.needs_open_gesture() && !self.gesture_open {
                    return Err(DropReason::ScrollGestureNotOpen);
                }
                if momentum.needs_open_momentum() && !self.momentum_open {
                    return Err(DropReason::MomentumNotOpen);
                }
                self.position(panels, at, &mut admission)?;
            }
            DeskBody::Key {
                code,
                down,
                repeat,
                mods,
                ..
            } => {
                let held = self.keys.contains(code);
                if repeat && !held {
                    return Err(DropReason::RepeatNotHeld);
                }
                if down && !repeat && held {
                    return Err(DropReason::KeyAlreadyHeld);
                }
                if !down && !held {
                    return Err(DropReason::KeyNotHeld);
                }
                if down && !repeat && self.keys.len() >= MAX_HELD_KEYS {
                    return Err(DropReason::TooManyKeys);
                }
                let engine = match Modifier::from_key_code(code) {
                    Some(modifier) if !repeat => self.mods.after(modifier, down),
                    _ => self.mods,
                };
                admission.mods = Some(engine);
                admission.mods_mismatch = engine != mods;
            }
            DeskBody::Lock { .. } | DeskBody::Held | DeskBody::ReleaseAll => {}
        }
        Ok(admission)
    }

    /// Applies an event [`StreamState::check`] admitted: the fence moves
    /// forward (unless it is a late release) and the held sets follow it.
    pub fn commit(&mut self, event: &DeskEvent, admission: &Admission) {
        if !admission.late_release {
            self.last_sequence = event.sequence;
            self.last_t = Some(admission.t_source);
            if admission.panel.is_some() {
                self.panel = admission.panel;
            }
        }
        match event.body {
            DeskBody::Button { button, down, .. } => {
                if down {
                    self.buttons |= button_bit(button);
                } else {
                    self.buttons &= !button_bit(button);
                }
            }
            DeskBody::Scroll {
                phase, momentum, ..
            } => {
                match phase {
                    ScrollPhase::MayBegin | ScrollPhase::Began => self.gesture_open = true,
                    ScrollPhase::Ended | ScrollPhase::Cancelled => self.gesture_open = false,
                    ScrollPhase::None | ScrollPhase::Changed => {}
                }
                match momentum {
                    MomentumPhase::Begin => self.momentum_open = true,
                    MomentumPhase::End => self.momentum_open = false,
                    MomentumPhase::None | MomentumPhase::Continue => {}
                }
            }
            DeskBody::Key {
                code, down, repeat, ..
            } => {
                if down && !repeat {
                    self.keys.insert(code);
                } else if !down {
                    self.keys.remove(code);
                }
                if let Some(mods) = admission.mods {
                    self.mods = mods;
                }
            }
            DeskBody::ReleaseAll => self.clear_held(),
            DeskBody::Motion { .. } | DeskBody::Lock { .. } | DeskBody::Held => {}
        }
    }

    /// Validation, the target's rate limit and commit in one step, with
    /// every drop and adjustment counted (R28, R31). `now_ns` is this Mac's
    /// monotonic arrival time.
    pub fn admit(
        &mut self,
        gates: &Gates,
        panels: &[Panel],
        event: &DeskEvent,
        encoded_len: usize,
        limiter: &mut TargetLimiter,
        now_ns: u64,
    ) -> Result<Admission, DropReason> {
        let checked = self
            .check(gates, panels, event, encoded_len)
            .and_then(|admission| {
                if limiter.admit(&event.body, now_ns) {
                    Ok(admission)
                } else {
                    Err(DropReason::RateLimited)
                }
            });
        let admission = match checked {
            Ok(admission) => admission,
            Err(reason) => {
                let slot = &mut self.counters.drops[reason.index()];
                *slot = slot.saturating_add(1);
                return Err(reason);
            }
        };
        self.commit(event, &admission);
        let c = &mut self.counters;
        c.accepted = c.accepted.saturating_add(1);
        c.late_releases = c
            .late_releases
            .saturating_add(u64::from(admission.late_release));
        c.clamped_points = c
            .clamped_points
            .saturating_add(u64::from(admission.clamped));
        c.t_source_clamped = c
            .t_source_clamped
            .saturating_add(u64::from(admission.t_source_clamped));
        c.mods_mismatch = c
            .mods_mismatch
            .saturating_add(u64::from(admission.mods_mismatch));
        Ok(admission)
    }

    /// R28 item 2: active epoch, current generation, sequence above the last
    /// accepted one.
    fn fence(&self, event: &DeskEvent) -> Result<(), DropReason> {
        if event.epoch != self.epoch {
            return Err(DropReason::WrongEpoch);
        }
        if event.generation != self.generation {
            return Err(DropReason::WrongGeneration);
        }
        if event.sequence <= self.last_sequence {
            return Err(DropReason::StaleSequence);
        }
        Ok(())
    }

    /// Whether a release releases something this stream holds here.
    fn holds_target_of(&self, body: &DeskBody) -> bool {
        match *body {
            DeskBody::Key {
                code, down: false, ..
            } => self.keys.contains(code),
            DeskBody::Button {
                button,
                down: false,
                ..
            } => self.buttons & button_bit(button) != 0,
            DeskBody::Scroll {
                phase, momentum, ..
            } => {
                (phase.ends_gesture() && self.gesture_open)
                    || (momentum == MomentumPhase::End && self.momentum_open)
            }
            DeskBody::ReleaseAll => self.holds_anything(),
            _ => false,
        }
    }

    /// R28 item 4 for a button or scroll: inside a display, or clamped into
    /// the panel the stream is on so a press and its release stay paired.
    fn position(
        &self,
        panels: &[Panel],
        at: DeskPoint,
        admission: &mut Admission,
    ) -> Result<(), DropReason> {
        if let Some((panel, local)) = locate(panels, at) {
            admission.panel = Some(panel);
            admission.local = Some(local);
            return Ok(());
        }
        let index = self.panel.ok_or(DropReason::OutsideDisplays)?;
        let panel = panels.get(index).ok_or(DropReason::OutsideDisplays)?;
        let (x, y) = panel.frame.clamp(at.x, at.y);
        let local = panel.local_point(DeskPoint { x, y });
        if !panel.local.contains(local.x, local.y) {
            return Err(DropReason::OutsideDisplays);
        }
        admission.panel = Some(index);
        admission.local = Some(local);
        admission.clamped = true;
        Ok(())
    }
}

/// The panel whose desk frame contains `at` and the target-local point
/// inside its display bounds (R12, R28 item 4).
fn locate(panels: &[Panel], at: DeskPoint) -> Option<(usize, LocalPoint)> {
    panels.iter().enumerate().find_map(|(i, panel)| {
        if !panel.frame.contains(at.x, at.y) {
            return None;
        }
        let local = panel.local_point(at);
        panel.local.contains(local.x, local.y).then_some((i, local))
    })
}

fn button_bit(button: Button) -> u32 {
    1u32.checked_shl(u32::from(button.number())).unwrap_or(0)
}

fn finite_within(value: f64, bound: f64) -> Result<(), DropReason> {
    if !value.is_finite() {
        return Err(DropReason::NonFinite);
    }
    if value.abs() > bound {
        return Err(DropReason::OutOfRange);
    }
    Ok(())
}

fn point_ok(at: DeskPoint) -> Result<(), DropReason> {
    finite_within(at.x, MAX_COORDINATE)?;
    finite_within(at.y, MAX_COORDINATE)
}

/// Items 3, 5, 6 and 7 as far as they need no stream state.
fn check_values(body: &DeskBody) -> Result<(), DropReason> {
    match *body {
        DeskBody::Motion { at, delta } => {
            point_ok(at)?;
            finite_within(delta.dx, MAX_DELTA)?;
            finite_within(delta.dy, MAX_DELTA)
        }
        DeskBody::Button { button, at, .. } => {
            point_ok(at)?;
            if button.is_valid() {
                Ok(())
            } else {
                Err(DropReason::InvalidButton)
            }
        }
        DeskBody::Scroll {
            at, lines, pixels, ..
        } => {
            if body.mixes_scroll_phases() {
                return Err(DropReason::ScrollPhaseMixed);
            }
            point_ok(at)?;
            for value in [lines.dx, lines.dy, pixels.dx, pixels.dy] {
                if !value.is_finite() {
                    return Err(DropReason::NonFinite);
                }
            }
            if lines.dx.abs() > MAX_SCROLL_LINES
                || lines.dy.abs() > MAX_SCROLL_LINES
                || pixels.dx.abs() > MAX_SCROLL_PIXELS
                || pixels.dy.abs() > MAX_SCROLL_PIXELS
            {
                return Err(DropReason::ScrollOutOfRange);
            }
            Ok(())
        }
        DeskBody::Key {
            code, down, repeat, ..
        } => {
            if macos::reverse(code).is_none() {
                return Err(DropReason::UnknownKey);
            }
            if repeat && !down {
                return Err(DropReason::InvalidRepeat);
            }
            Ok(())
        }
        DeskBody::Lock { .. } | DeskBody::Held | DeskBody::ReleaseAll => Ok(()),
    }
}

// ---------------------------------------------------------------------------
// Shim records (R11, R50–R54)
// ---------------------------------------------------------------------------

/// One record drained from the shim's ring (`mi_event`, R50–R53), as plain
/// Rust values. `muster-platform` copies its `repr(C)` mirror into this and
/// validates it here before any field is used (R11).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShimRecord {
    pub seq: u64,
    pub t_capture_ns: u64,
    pub t_cg: u64,
    pub flags: u64,
    pub mode_gen: u64,
    pub x: f64,
    pub y: f64,
    pub dx: f64,
    pub dy: f64,
    pub udx: f64,
    pub udy: f64,
    pub line_dy: f64,
    pub line_dx: f64,
    pub px_dy: f64,
    pub px_dx: f64,
    pub kind: u32,
    pub cg_type: u32,
    pub keyboard_type: u32,
    pub notice_arg: u32,
    pub wheel_dy: i32,
    pub wheel_dx: i32,
    pub lost_motion: u32,
    pub keycode: u16,
    pub notice: u16,
    pub button: u8,
    pub origin: u8,
    pub autorepeat: u8,
    pub click_state: u8,
    pub continuous: u8,
    pub scroll_phase: u8,
    pub momentum_phase: u8,
    pub disposition: u8,
}

/// `MI_REC_*`: what a record carries. The shim's header uses these values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum RecordKind {
    Event = 0,
    Notice = 1,
}

/// `MI_ORIGIN_*` (R48). Only hardware events are recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Origin {
    Ours = 0,
    Hardware = 1,
    OtherSynthetic = 2,
}

/// The shim's per-event decision (R50).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Disposition {
    Passed = 0,
    Suppressed = 1,
    PassedPreheld = 2,
}

impl Disposition {
    pub fn from_raw(raw: u8) -> Option<Disposition> {
        match raw {
            0 => Some(Disposition::Passed),
            1 => Some(Disposition::Suppressed),
            2 => Some(Disposition::PassedPreheld),
            _ => None,
        }
    }
}

/// `MI_NOTICE_*` (R54); 0 means "no notice" on an event record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum Notice {
    TapDisabledTimeout = 1,
    TapDisabledUser = 2,
    TapReenableFailed = 3,
    TapThreadExited = 4,
    /// `notice_arg` is the chord index, below 4.
    Chord = 5,
    WatchdogExpired = 6,
    Overflow = 7,
    DisplaysChanged = 8,
    /// `notice_arg` is the restore id.
    Restored = 9,
}

impl Notice {
    pub fn from_raw(raw: u16) -> Option<Notice> {
        Some(match raw {
            1 => Notice::TapDisabledTimeout,
            2 => Notice::TapDisabledUser,
            3 => Notice::TapReenableFailed,
            4 => Notice::TapThreadExited,
            5 => Notice::Chord,
            6 => Notice::WatchdogExpired,
            7 => Notice::Overflow,
            8 => Notice::DisplaysChanged,
            9 => Notice::Restored,
            _ => return None,
        })
    }
}

/// At most four chords are configured (`mi_config.chords`, section 4.2).
pub const MAX_CHORDS: u32 = 4;

/// The `CGEventType` values a tap may be asked for (R43); anything else in
/// a record is invalid.
pub const RECORDABLE_TYPES: [u32; 24] = [
    1, 2, 3, 4, 5, 6, 7, 10, 11, 12, 22, 25, 26, 27, 23, 24, 18, 29, 30, 31, 32, 33, 34, 40,
];

/// Why a shim record was refused (R11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordError {
    /// `seq` did not move forward.
    SequenceRegressed {
        last: u64,
        got: u64,
    },
    /// An event record without a sequence number.
    MissingSequence,
    UnknownKind(u32),
    UnknownNotice(u16),
    ChordIndex(u32),
    UnknownType(u32),
    NotHardware(u8),
    UnknownDisposition(u8),
    NonFinite,
    OutOfRange,
    Button(u8),
    KeyboardType(u32),
    Flag,
    ScrollPhase(u8),
    MomentumPhase(u8),
    /// A mode generation Rust never published.
    FutureGeneration(u64),
}

/// A record that passed [`RecordValidator::check`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    Event {
        disposition: Disposition,
        scroll_phase: ScrollPhase,
        momentum_phase: MomentumPhase,
    },
    Notice {
        notice: Notice,
        arg: u32,
    },
}

/// The outcome of one record check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordCheck {
    pub record: Checked,
    /// Records lost since the previous one (a `seq` gap); the engine decides
    /// whether it can reconcile it (R143).
    pub lost: u64,
    /// `t_capture_ns` went backwards (counted, not refused).
    pub t_regressed: bool,
}

/// Validates the shim's records in drain order (R11): sequence gaps, enum
/// values and numeric ranges. Ring records carry `seq` from 1 upward; a
/// sticky notice that `drain` emits from the notice bitmask (R54) carries
/// `seq` 0 and is exempt from the sequence check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecordValidator {
    last_seq: u64,
    last_t: u64,
    published_generation: u64,
}

impl RecordValidator {
    pub fn new() -> RecordValidator {
        RecordValidator::default()
    }

    /// The highest mode generation Rust has passed to `set_mode`.
    pub fn set_published_generation(&mut self, generation: u64) {
        self.published_generation = self.published_generation.max(generation);
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    pub fn check(&mut self, r: &ShimRecord) -> Result<RecordCheck, RecordError> {
        let kind = match r.kind {
            0 => RecordKind::Event,
            1 => RecordKind::Notice,
            other => return Err(RecordError::UnknownKind(other)),
        };
        let sticky = kind == RecordKind::Notice && r.seq == 0;
        let mut lost = 0;
        if !sticky {
            if r.seq == 0 {
                return Err(RecordError::MissingSequence);
            }
            if r.seq <= self.last_seq {
                return Err(RecordError::SequenceRegressed {
                    last: self.last_seq,
                    got: r.seq,
                });
            }
            lost = r.seq - self.last_seq - 1;
            self.last_seq = r.seq;
        }
        if kind == RecordKind::Notice {
            let notice = Notice::from_raw(r.notice).ok_or(RecordError::UnknownNotice(r.notice))?;
            if notice == Notice::Chord && r.notice_arg >= MAX_CHORDS {
                return Err(RecordError::ChordIndex(r.notice_arg));
            }
            return Ok(RecordCheck {
                record: Checked::Notice {
                    notice,
                    arg: r.notice_arg,
                },
                lost,
                t_regressed: false,
            });
        }
        let t_regressed = r.t_capture_ns < self.last_t;
        self.last_t = self.last_t.max(r.t_capture_ns);
        if !RECORDABLE_TYPES.contains(&r.cg_type) {
            return Err(RecordError::UnknownType(r.cg_type));
        }
        if r.origin != Origin::Hardware as u8 {
            return Err(RecordError::NotHardware(r.origin));
        }
        let disposition = Disposition::from_raw(r.disposition)
            .ok_or(RecordError::UnknownDisposition(r.disposition))?;
        if r.mode_gen > self.published_generation {
            return Err(RecordError::FutureGeneration(r.mode_gen));
        }
        let finite = [
            r.x, r.y, r.dx, r.dy, r.udx, r.udy, r.line_dy, r.line_dx, r.px_dy, r.px_dx,
        ];
        if finite.iter().any(|v| !v.is_finite()) {
            return Err(RecordError::NonFinite);
        }
        if r.x.abs() > MAX_COORDINATE
            || r.y.abs() > MAX_COORDINATE
            || [r.dx, r.dy, r.udx, r.udy]
                .iter()
                .any(|v| v.abs() > MAX_DELTA)
            || r.line_dy.abs() > MAX_SCROLL_LINES
            || r.line_dx.abs() > MAX_SCROLL_LINES
            || r.px_dy.abs() > MAX_SCROLL_PIXELS
            || r.px_dx.abs() > MAX_SCROLL_PIXELS
        {
            return Err(RecordError::OutOfRange);
        }
        if r.button > Button::MAX_NUMBER {
            return Err(RecordError::Button(r.button));
        }
        if r.keyboard_type > u32::from(u8::MAX) {
            return Err(RecordError::KeyboardType(r.keyboard_type));
        }
        if r.autorepeat > 1 || r.continuous > 1 {
            return Err(RecordError::Flag);
        }
        let scroll_phase = ScrollPhase::from_raw(r.scroll_phase)
            .ok_or(RecordError::ScrollPhase(r.scroll_phase))?;
        let momentum_phase = MomentumPhase::from_raw(r.momentum_phase)
            .ok_or(RecordError::MomentumPhase(r.momentum_phase))?;
        Ok(RecordCheck {
            record: Checked::Event {
                disposition,
                scroll_phase,
                momentum_phase,
            },
            lost,
            t_regressed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Delta, KeyboardType, LayoutClass, Locks};
    use crate::geometry::Rect;
    use crate::keymap::{PAGE_KEYBOARD, macos::vk};
    use crate::rate::RateClass;
    use muster_core::DeviceId;

    const EPOCH: Epoch = Epoch([7; 16]);

    /// Mac-B's one display, placed right of Mac-A's on the desk.
    fn panels() -> Vec<Panel> {
        vec![Panel {
            id: "mac-b:display-1".into(),
            device: DeviceId([2; 32]),
            name: "Mac-B".into(),
            local: Rect::new(0.0, 0.0, 100.0, 100.0),
            frame: Rect::new(100.0, 0.0, 100.0, 100.0),
        }]
    }

    fn ev(sequence: u64, body: DeskBody) -> DeskEvent {
        DeskEvent {
            epoch: EPOCH,
            generation: 1,
            sequence,
            t_source: SourceTime(sequence * 1_000_000),
            body,
        }
    }

    fn p(x: f64, y: f64) -> DeskPoint {
        DeskPoint { x, y }
    }

    fn motion(x: f64, y: f64) -> DeskBody {
        DeskBody::Motion {
            at: p(x, y),
            delta: Delta { dx: 1.0, dy: 0.0 },
        }
    }

    fn button(button: Button, down: bool, x: f64) -> DeskBody {
        DeskBody::Button {
            button,
            down,
            at: p(x, 50.0),
        }
    }

    fn scroll(phase: ScrollPhase, momentum: MomentumPhase) -> DeskBody {
        DeskBody::Scroll {
            at: p(150.0, 50.0),
            continuous: true,
            lines: Delta { dx: 0.0, dy: 1.0 },
            pixels: Delta { dx: 0.0, dy: 10.0 },
            phase,
            momentum,
        }
    }

    fn key_code(name: &str) -> KeyCode {
        macos::by_name(name).unwrap().code
    }

    fn key(code: KeyCode, down: bool, repeat: bool, mods: Modifiers) -> DeskBody {
        DeskBody::Key {
            code,
            down,
            repeat,
            mods,
            locks: Locks::default(),
            kbd: KeyboardType {
                raw: 40,
                class: LayoutClass::Ansi,
            },
        }
    }

    fn letter(down: bool) -> DeskBody {
        key(key_code("kVK_ANSI_A"), down, false, Modifiers::EMPTY)
    }

    /// A harness: one stream, open gates, Mac-B's panels, a limiter that is
    /// fed one millisecond per event so it never limits.
    struct H {
        state: StreamState,
        limiter: TargetLimiter,
        gates: Gates,
        panels: Vec<Panel>,
        seq: u64,
        now: u64,
    }

    impl H {
        fn new() -> H {
            H {
                state: StreamState::new(EPOCH, 1),
                limiter: TargetLimiter::new(),
                gates: Gates::OPEN,
                panels: panels(),
                seq: 0,
                now: 0,
            }
        }

        fn send(&mut self, body: DeskBody) -> Result<Admission, DropReason> {
            self.seq += 1;
            self.send_event(ev(self.seq, body), 64)
        }

        fn send_event(&mut self, event: DeskEvent, len: usize) -> Result<Admission, DropReason> {
            self.now += 1_000_000_000;
            self.state.admit(
                &self.gates,
                &self.panels,
                &event,
                len,
                &mut self.limiter,
                self.now,
            )
        }
    }

    /// R139 item 10: one positive and one negative case for each item of R28.
    #[test]
    fn validation_rules() {
        // Item 1: authenticated, in the desk, granted.
        for (gate, reason) in [
            (0, DropReason::NotAuthenticated),
            (1, DropReason::NotInDesk),
            (2, DropReason::NotGranted),
        ] {
            let mut h = H::new();
            match gate {
                0 => h.gates.authenticated = false,
                1 => h.gates.source_in_desk = false,
                _ => h.gates.input_granted = false,
            }
            assert_eq!(h.send(motion(150.0, 50.0)), Err(reason));
            assert_eq!(h.state.counters().dropped(reason), 1);
        }
        assert!(H::new().send(motion(150.0, 50.0)).is_ok());

        // Item 2: epoch, generation, sequence.
        let mut h = H::new();
        let mut other = ev(1, motion(150.0, 50.0));
        other.epoch = Epoch([8; 16]);
        assert_eq!(h.send_event(other, 64), Err(DropReason::WrongEpoch));
        let mut old = ev(1, motion(150.0, 50.0));
        old.generation = 0;
        assert_eq!(h.send_event(old, 64), Err(DropReason::WrongGeneration));
        assert!(h.send_event(ev(5, motion(150.0, 50.0)), 64).is_ok());
        assert_eq!(
            h.send_event(ev(5, motion(150.0, 50.0)), 64),
            Err(DropReason::StaleSequence)
        );
        assert_eq!(
            h.send_event(ev(4, motion(150.0, 50.0)), 64),
            Err(DropReason::StaleSequence)
        );
        assert!(h.send_event(ev(6, motion(150.0, 50.0)), 64).is_ok());

        // Item 3: finite and bounded.
        let mut h = H::new();
        assert_eq!(h.send(motion(f64::NAN, 50.0)), Err(DropReason::NonFinite));
        assert_eq!(
            h.send(motion(1_000_001.0, 50.0)),
            Err(DropReason::OutOfRange)
        );
        let far_delta = DeskBody::Motion {
            at: p(150.0, 50.0),
            delta: Delta {
                dx: 0.0,
                dy: -100_001.0,
            },
        };
        assert_eq!(h.send(far_delta), Err(DropReason::OutOfRange));
        let edge_delta = DeskBody::Motion {
            at: p(150.0, 50.0),
            delta: Delta {
                dx: 100_000.0,
                dy: -100_000.0,
            },
        };
        assert!(h.send(edge_delta).is_ok());

        // Item 4: motion inside is mapped to the target-local point; outside
        // it is dropped; a button outside is clamped into the stream's panel.
        let mut h = H::new();
        let inside = h.send(motion(150.0, 50.0)).unwrap();
        assert_eq!(inside.local, Some(LocalPoint { x: 50.0, y: 50.0 }));
        assert_eq!(inside.panel, Some(0));
        assert_eq!(h.send(motion(50.0, 50.0)), Err(DropReason::OutsideDisplays));
        let clamped = h.send(button(Button::Left, true, 250.0)).unwrap();
        assert!(clamped.clamped);
        let local = clamped.local.unwrap();
        assert!(local.x < 100.0 && local.x > 99.0 && local.y == 50.0);
        let fresh = H::new().send(button(Button::Left, true, 250.0));
        assert_eq!(fresh, Err(DropReason::OutsideDisplays));

        // Item 5: Extra(n) range; down of a held button; up of a free one.
        let mut h = H::new();
        assert_eq!(
            h.send(button(Button::Extra(2), true, 150.0)),
            Err(DropReason::InvalidButton)
        );
        assert_eq!(
            h.send(button(Button::Extra(32), true, 150.0)),
            Err(DropReason::InvalidButton)
        );
        assert!(h.send(button(Button::Extra(3), true, 150.0)).is_ok());
        assert!(h.send(button(Button::Extra(31), true, 150.0)).is_ok());
        assert_eq!(
            h.send(button(Button::Extra(3), true, 150.0)),
            Err(DropReason::ButtonAlreadyHeld)
        );
        assert_eq!(
            h.send(button(Button::Right, false, 150.0)),
            Err(DropReason::ButtonNotHeld)
        );
        assert!(h.send(button(Button::Extra(3), false, 150.0)).is_ok());
        assert_eq!(h.state.held_buttons(), 1 << 31);

        // Item 6: scroll bounds, open gesture, open momentum.
        let mut h = H::new();
        let big = |lines: f64, pixels: f64| DeskBody::Scroll {
            at: p(150.0, 50.0),
            continuous: true,
            lines: Delta { dx: lines, dy: 0.0 },
            pixels: Delta {
                dx: 0.0,
                dy: pixels,
            },
            phase: ScrollPhase::None,
            momentum: MomentumPhase::None,
        };
        assert_eq!(h.send(big(101.0, 0.0)), Err(DropReason::ScrollOutOfRange));
        assert_eq!(
            h.send(big(0.0, -10_001.0)),
            Err(DropReason::ScrollOutOfRange)
        );
        assert!(h.send(big(-100.0, 10_000.0)).is_ok());
        assert_eq!(
            h.send(scroll(ScrollPhase::Changed, MomentumPhase::None)),
            Err(DropReason::ScrollGestureNotOpen)
        );
        assert_eq!(
            h.send(scroll(ScrollPhase::None, MomentumPhase::Continue)),
            Err(DropReason::MomentumNotOpen)
        );
        for (phase, momentum) in [
            (ScrollPhase::Began, MomentumPhase::None),
            (ScrollPhase::Changed, MomentumPhase::None),
            (ScrollPhase::Ended, MomentumPhase::None),
            (ScrollPhase::None, MomentumPhase::Begin),
            (ScrollPhase::None, MomentumPhase::Continue),
            (ScrollPhase::None, MomentumPhase::End),
        ] {
            assert!(
                h.send(scroll(phase, momentum)).is_ok(),
                "{phase:?} {momentum:?}"
            );
        }
        assert!(!h.state.gesture_open() && !h.state.momentum_open());
        assert_eq!(
            h.send(scroll(ScrollPhase::Ended, MomentumPhase::None)),
            Err(DropReason::ScrollGestureNotOpen)
        );
        assert_eq!(
            h.send(scroll(ScrollPhase::Began, MomentumPhase::Begin)),
            Err(DropReason::ScrollPhaseMixed)
        );

        // Item 7: code in the reverse table, repeat only while held, no
        // second down, no up of a free key, the engine's mods win.
        let mut h = H::new();
        let unknown = key(
            KeyCode::new(PAGE_KEYBOARD, 0x0001),
            true,
            false,
            Modifiers::EMPTY,
        );
        assert_eq!(h.send(unknown), Err(DropReason::UnknownKey));
        let alias = key(
            KeyCode::new(PAGE_KEYBOARD, 0x009E),
            true,
            false,
            Modifiers::EMPTY,
        );
        assert!(
            h.send(alias).is_ok(),
            "an inbound alias is in the reverse table"
        );
        let a = key_code("kVK_ANSI_A");
        assert_eq!(
            h.send(key(a, true, true, Modifiers::EMPTY)),
            Err(DropReason::RepeatNotHeld)
        );
        assert_eq!(
            h.send(key(a, false, true, Modifiers::EMPTY)),
            Err(DropReason::InvalidRepeat)
        );
        assert_eq!(h.send(letter(false)), Err(DropReason::KeyNotHeld));
        assert!(h.send(letter(true)).is_ok());
        assert!(h.send(key(a, true, true, Modifiers::EMPTY)).is_ok());
        assert_eq!(h.send(letter(true)), Err(DropReason::KeyAlreadyHeld));
        let shift = Modifier::LeftShift.key_code();
        let claimed = Modifiers::EMPTY.with(Modifier::RightGui);
        let admitted = h.send(key(shift, true, false, claimed)).unwrap();
        assert!(admitted.mods_mismatch);
        assert_eq!(
            admitted.mods,
            Some(Modifiers::EMPTY.with(Modifier::LeftShift))
        );
        assert_eq!(
            h.state.modifiers(),
            Modifiers::EMPTY.with(Modifier::LeftShift)
        );
        let honest = h.send(key(shift, false, false, Modifiers::EMPTY)).unwrap();
        assert!(!honest.mods_mismatch);
        assert_eq!(h.state.counters().mods_mismatch, 1);

        // Item 8: at most 64 held keys; ups are always processed.
        let mut h = H::new();
        let codes: Vec<KeyCode> = macos::KEYS
            .iter()
            .map(|k| k.code)
            .filter(|c| Modifier::from_key_code(*c).is_none())
            .take(65)
            .collect();
        for code in &codes[..64] {
            assert!(h.send(key(*code, true, false, Modifiers::EMPTY)).is_ok());
        }
        assert_eq!(
            h.send(key(codes[64], true, false, Modifiers::EMPTY)),
            Err(DropReason::TooManyKeys)
        );
        assert!(
            h.send(key(codes[0], false, false, Modifiers::EMPTY))
                .is_ok()
        );
        assert!(
            h.send(key(codes[64], true, false, Modifiers::EMPTY))
                .is_ok()
        );

        // Item 9: a decreasing t_source is clamped and counted, not dropped.
        let mut h = H::new();
        let mut first = ev(1, motion(150.0, 50.0));
        first.t_source = SourceTime(5_000);
        assert!(h.send_event(first, 64).is_ok());
        let mut earlier = ev(2, motion(150.0, 50.0));
        earlier.t_source = SourceTime(4_000);
        let admitted = h.send_event(earlier, 64).unwrap();
        assert!(admitted.t_source_clamped);
        assert_eq!(admitted.t_source, SourceTime(5_000));
        assert_eq!(h.state.counters().t_source_clamped, 1);
        let mut later = ev(3, motion(150.0, 50.0));
        later.t_source = SourceTime(6_000);
        assert!(!h.send_event(later, 64).unwrap().t_source_clamped);

        // Item 10: policy gates, for every event. Releases, keepalives and
        // `ReleaseAll` are dropped too; what the stream held when the gate
        // closed is released by the engine (`release_all`, R96), which
        // `clear_held` stands for here.
        let mut h = H::new();
        assert!(h.send(letter(true)).is_ok());
        assert!(h.send(button(Button::Left, true, 150.0)).is_ok());
        h.gates.console_unlocked = false;
        for body in [
            motion(150.0, 50.0),
            button(Button::Right, true, 150.0),
            letter(false),
            button(Button::Left, false, 150.0),
            DeskBody::Held,
            DeskBody::ReleaseAll,
        ] {
            assert_eq!(h.send(body), Err(DropReason::PolicyLocked), "{body:?}");
        }
        assert_eq!(h.state.counters().dropped(DropReason::PolicyLocked), 6);
        assert!(h.state.held_keys().contains(key_code("kVK_ANSI_A")));
        h.state.clear_held();
        assert!(!h.state.holds_anything());
        h.gates = Gates {
            displays_awake: false,
            ..Gates::OPEN
        };
        assert_eq!(h.send(motion(150.0, 50.0)), Err(DropReason::PolicyAsleep));
        assert_eq!(h.send(DeskBody::ReleaseAll), Err(DropReason::PolicyAsleep));
        h.gates = Gates {
            no_locked_use: false,
            ..Gates::OPEN
        };
        assert_eq!(
            h.send(motion(150.0, 50.0)),
            Err(DropReason::PolicyLockedUse)
        );
        assert_eq!(h.send(DeskBody::Held), Err(DropReason::PolicyLockedUse));
        h.gates = Gates {
            keyboard_allowed: false,
            ..Gates::OPEN
        };
        assert_eq!(h.send(letter(true)), Err(DropReason::PolicyKeyboard));
        assert_eq!(
            h.send(DeskBody::Lock {
                locks: Locks { caps: true }
            }),
            Err(DropReason::PolicyKeyboard)
        );
        assert!(
            h.send(motion(150.0, 50.0)).is_ok(),
            "pointer input is not keyboard"
        );
        // With every gate open the same kinds of event pass.
        h.gates = Gates::OPEN;
        for body in [
            letter(true),
            letter(false),
            button(Button::Left, true, 150.0),
            DeskBody::Held,
            DeskBody::ReleaseAll,
        ] {
            assert!(h.send(body).is_ok(), "{body:?}");
        }

        // Item 11: the encoded message is at most 512 bytes.
        let mut h = H::new();
        assert_eq!(
            h.send_event(ev(1, motion(150.0, 50.0)), 513),
            Err(DropReason::TooLarge)
        );
        assert!(h.send_event(ev(1, motion(150.0, 50.0)), 512).is_ok());
    }

    /// R28 item 2 (R139 item 27): a `ReleaseAll` that overtakes an earlier
    /// key down makes the down stale; a release that arrives late is still
    /// applied while its key is held and does not move the fence back.
    #[test]
    fn release_all_fences_in_flight_downs_and_late_releases_apply() {
        let mut h = H::new();
        assert!(h.send_event(ev(1, letter(true)), 64).is_ok());
        // Sequence 2 (a key up) and 3 (a down) are in flight when the
        // ReleaseAll with sequence 4 arrives first on the control path.
        assert!(h.send_event(ev(4, DeskBody::ReleaseAll), 64).is_ok());
        assert!(!h.state.holds_anything());
        let b = key_code("kVK_ANSI_B");
        assert_eq!(
            h.send_event(ev(3, key(b, true, false, Modifiers::EMPTY)), 64),
            Err(DropReason::StaleSequence)
        );
        assert_eq!(
            h.send_event(ev(2, letter(false)), 64),
            Err(DropReason::StaleSequence)
        );

        // A late up of a key that is still held is applied.
        assert!(h.send_event(ev(5, letter(true)), 64).is_ok());
        assert!(h.send_event(ev(6, motion(150.0, 50.0)), 64).is_ok());
        let late = h.send_event(ev(5, letter(false)), 64).unwrap();
        assert!(late.late_release);
        assert!(!h.state.held_keys().contains(key_code("kVK_ANSI_A")));
        assert_eq!(h.state.last_sequence(), 6);
        // A late button up and a late ReleaseAll likewise.
        assert!(
            h.send_event(ev(7, button(Button::Left, true, 150.0)), 64)
                .is_ok()
        );
        assert!(h.send_event(ev(8, motion(150.0, 50.0)), 64).is_ok());
        let mut stale_generation = ev(9, button(Button::Left, false, 150.0));
        stale_generation.generation = 0;
        assert!(h.send_event(stale_generation, 64).unwrap().late_release);
        assert_eq!(h.state.held_buttons(), 0);
        assert_eq!(
            h.send_event(ev(8, DeskBody::ReleaseAll), 64),
            Err(DropReason::StaleSequence)
        );
        assert_eq!(h.state.counters().late_releases, 2);
    }

    /// R28 item 6 and R31: a scroll with both a gesture phase and a
    /// momentum phase is dropped whatever the stream holds. It is not a
    /// release, so it gets neither the rate-limit exemption nor the late
    /// release of item 2, and it cannot alternate between opening one half
    /// and closing the other to scroll without limit.
    #[test]
    fn mixed_scroll_phases_are_dropped() {
        for (i, reason) in DropReason::ALL.iter().enumerate() {
            assert_eq!(reason.index(), i, "{reason:?}");
        }
        let mut h = H::new();
        assert!(
            h.send(scroll(ScrollPhase::Began, MomentumPhase::None))
                .is_ok()
        );
        assert!(
            h.send(scroll(ScrollPhase::None, MomentumPhase::Begin))
                .is_ok()
        );
        let cycle = |dy: f64| {
            [
                (ScrollPhase::Began, MomentumPhase::End),
                (ScrollPhase::Cancelled, MomentumPhase::Begin),
            ]
            .map(|(phase, momentum)| DeskBody::Scroll {
                at: p(150.0, 50.0),
                continuous: true,
                lines: Delta::ZERO,
                pixels: Delta { dx: 0.0, dy },
                phase,
                momentum,
            })
        };
        for _ in 0..100 {
            for body in cycle(10_000.0) {
                assert_eq!(RateClass::of(&body), Some(RateClass::Scroll));
                assert_eq!(h.send(body), Err(DropReason::ScrollPhaseMixed));
            }
        }
        assert!(h.state.gesture_open() && h.state.momentum_open());
        assert_eq!(
            h.state.counters().dropped(DropReason::ScrollPhaseMixed),
            200
        );
        // Not a late release with a stale sequence while momentum is open.
        let stale = ev(h.state.last_sequence(), cycle(0.0)[0]);
        assert_eq!(h.send_event(stale, 64), Err(DropReason::ScrollPhaseMixed));
        assert_eq!(h.state.counters().late_releases, 0);
        // Not through a closed gate either.
        h.gates.console_unlocked = false;
        assert_eq!(h.send(cycle(0.0)[1]), Err(DropReason::ScrollPhaseMixed));
        // The pure forms still end each half.
        h.gates = Gates::OPEN;
        assert!(
            h.send(scroll(ScrollPhase::Cancelled, MomentumPhase::None))
                .is_ok()
        );
        assert!(
            h.send(scroll(ScrollPhase::None, MomentumPhase::End))
                .is_ok()
        );
        assert!(!h.state.holds_anything());
    }

    #[test]
    fn generation_and_epoch_changes_reset_the_stream() {
        let mut h = H::new();
        assert!(h.send(letter(true)).is_ok());
        h.state.set_generation(2);
        assert!(!h.state.holds_anything());
        assert_eq!(
            h.send(motion(150.0, 50.0)),
            Err(DropReason::WrongGeneration)
        );
        let mut next = ev(h.seq + 1, motion(150.0, 50.0));
        next.generation = 2;
        assert!(h.send_event(next, 64).is_ok());
        let new_epoch = Epoch([9; 16]);
        h.state.rearm(new_epoch, 1);
        let mut first = ev(1, motion(150.0, 50.0));
        first.epoch = new_epoch;
        assert!(
            h.send_event(first, 64).is_ok(),
            "a new epoch restarts the fence"
        );
        assert_eq!(h.state.counters().dropped(DropReason::WrongGeneration), 1);
    }

    /// R139 item 4: an unknown `KeyCode` is rejected; so is each unnamed
    /// virtual code's absence from the forward table.
    #[test]
    fn unknown_key_codes_are_rejected() {
        let mut h = H::new();
        for code in [
            KeyCode::new(PAGE_KEYBOARD, 0x0000),
            KeyCode::new(PAGE_KEYBOARD, 0x00E8),
            KeyCode::new(crate::keymap::PAGE_CONSUMER, 0x00E2),
            KeyCode::new(crate::keymap::PAGE_MUSTER, 0x0002),
            KeyCode::new(0xFFFF, 0xFFFF),
        ] {
            assert_eq!(
                h.send(key(code, true, false, Modifiers::EMPTY)),
                Err(DropReason::UnknownKey)
            );
        }
        let fn_key = key(
            crate::keymap::FN,
            true,
            false,
            Modifiers::EMPTY.with(Modifier::Fn),
        );
        assert!(h.send(fn_key).is_ok());
        assert!(h.state.modifiers().function());
        assert_eq!(
            macos::forward(vk::CAPS_LOCK),
            Some(crate::keymap::CAPS_LOCK)
        );
    }

    /// R139 item 11 (validation side): a flood of downs is limited, every up
    /// of a held key passes, and `ReleaseAll` always passes.
    #[test]
    fn rate_limits_never_drop_releases() {
        let mut state = StreamState::new(EPOCH, 1);
        let mut limiter = TargetLimiter::new();
        let panels = panels();
        let codes: Vec<KeyCode> = macos::KEYS
            .iter()
            .map(|k| k.code)
            .filter(|c| Modifier::from_key_code(*c).is_none())
            .take(60)
            .collect();
        let mut seq = 0;
        let mut send = |state: &mut StreamState, limiter: &mut TargetLimiter, body| {
            seq += 1;
            // Everything arrives at the same instant.
            state.admit(&Gates::OPEN, &panels, &ev(seq, body), 64, limiter, 1_000)
        };
        let mut held = Vec::new();
        for code in &codes {
            match send(
                &mut state,
                &mut limiter,
                key(*code, true, false, Modifiers::EMPTY),
            ) {
                Ok(_) => held.push(*code),
                Err(reason) => assert_eq!(reason, DropReason::RateLimited),
            }
        }
        assert_eq!(held.len(), 50, "the down bucket's burst");
        assert_eq!(state.counters().dropped(DropReason::RateLimited), 10);
        for code in &held {
            assert!(
                send(
                    &mut state,
                    &mut limiter,
                    key(*code, false, false, Modifiers::EMPTY)
                )
                .is_ok()
            );
        }
        assert!(state.held_keys().is_empty());
        for _ in 0..1_000 {
            assert!(send(&mut state, &mut limiter, DeskBody::ReleaseAll).is_ok());
        }
    }

    // -----------------------------------------------------------------
    // Shim records (R11)
    // -----------------------------------------------------------------

    fn record(seq: u64, cg_type: u32) -> ShimRecord {
        ShimRecord {
            seq,
            t_capture_ns: seq * 1_000,
            cg_type,
            origin: Origin::Hardware as u8,
            keyboard_type: 40,
            ..ShimRecord::default()
        }
    }

    #[test]
    fn shim_records_are_validated() {
        let mut v = RecordValidator::new();
        v.set_published_generation(3);
        let ok = v.check(&record(1, 5)).unwrap();
        assert_eq!(ok.lost, 0);
        assert!(matches!(
            ok.record,
            Checked::Event {
                disposition: Disposition::Passed,
                ..
            }
        ));
        // A gap is reported, a regression refused.
        assert_eq!(v.check(&record(4, 10)).unwrap().lost, 2);
        assert_eq!(
            v.check(&record(4, 10)),
            Err(RecordError::SequenceRegressed { last: 4, got: 4 })
        );
        assert_eq!(v.check(&record(0, 10)), Err(RecordError::MissingSequence));
        // A sticky notice from drain carries seq 0 and is exempt.
        let sticky = ShimRecord {
            kind: RecordKind::Notice as u32,
            notice: Notice::Restored as u16,
            notice_arg: 12,
            ..ShimRecord::default()
        };
        assert_eq!(
            v.check(&sticky).unwrap().record,
            Checked::Notice {
                notice: Notice::Restored,
                arg: 12
            }
        );
        // Enum values and ranges.
        let mut seq = 4;
        let mut next = |change: fn(&mut ShimRecord)| {
            seq += 1;
            let mut r = record(seq, 22);
            change(&mut r);
            r
        };
        type Mutation = fn(&mut ShimRecord);
        let cases: [(Mutation, RecordError); 14] = [
            (|r| r.kind = 2, RecordError::UnknownKind(2)),
            (|r| r.cg_type = 19, RecordError::UnknownType(19)),
            (
                |r| r.origin = Origin::OtherSynthetic as u8,
                RecordError::NotHardware(2),
            ),
            (|r| r.disposition = 3, RecordError::UnknownDisposition(3)),
            (|r| r.mode_gen = 4, RecordError::FutureGeneration(4)),
            (|r| r.dx = f64::NAN, RecordError::NonFinite),
            (|r| r.y = -1_000_001.0, RecordError::OutOfRange),
            (|r| r.line_dy = 101.0, RecordError::OutOfRange),
            (|r| r.button = 32, RecordError::Button(32)),
            (|r| r.keyboard_type = 256, RecordError::KeyboardType(256)),
            (|r| r.autorepeat = 2, RecordError::Flag),
            (|r| r.scroll_phase = 3, RecordError::ScrollPhase(3)),
            (|r| r.momentum_phase = 4, RecordError::MomentumPhase(4)),
            (
                |r| {
                    r.kind = RecordKind::Notice as u32;
                    r.notice = Notice::Chord as u16;
                    r.notice_arg = 4;
                },
                RecordError::ChordIndex(4),
            ),
        ];
        for (change, expected) in cases {
            assert_eq!(v.check(&next(change)), Err(expected));
        }
        let unknown_notice = ShimRecord {
            kind: RecordKind::Notice as u32,
            notice: 10,
            ..ShimRecord::default()
        };
        assert_eq!(
            v.check(&unknown_notice),
            Err(RecordError::UnknownNotice(10))
        );
        // Every type a tap may request is accepted; a time going backwards
        // is flagged, not refused.
        for t in RECORDABLE_TYPES {
            let mut r = next(|_| {});
            r.cg_type = t;
            r.t_capture_ns = 1;
            assert!(v.check(&r).unwrap().t_regressed);
        }
    }

    // -----------------------------------------------------------------
    // R29: validation never panics (R139 item 10, property test)
    // -----------------------------------------------------------------

    mod props {
        use super::*;
        use proptest::prelude::*;

        fn any_f64() -> impl Strategy<Value = f64> {
            prop_oneof![
                -2_000_000.0..2_000_000.0f64,
                any::<f64>(),
                Just(f64::NAN),
                Just(f64::INFINITY),
                Just(0.0),
                Just(150.0),
            ]
        }

        fn any_point() -> impl Strategy<Value = DeskPoint> {
            (any_f64(), any_f64()).prop_map(|(x, y)| DeskPoint { x, y })
        }

        fn any_delta() -> impl Strategy<Value = Delta> {
            (any_f64(), any_f64()).prop_map(|(dx, dy)| Delta { dx, dy })
        }

        fn any_button() -> impl Strategy<Value = Button> {
            prop_oneof![
                Just(Button::Left),
                Just(Button::Right),
                Just(Button::Middle),
                any::<u8>().prop_map(Button::Extra),
            ]
        }

        fn any_code() -> impl Strategy<Value = KeyCode> {
            prop_oneof![
                (0..120usize).prop_map(|i| macos::KEYS[i].code),
                (any::<u16>(), any::<u16>()).prop_map(|(page, usage)| KeyCode { page, usage }),
            ]
        }

        fn any_body() -> impl Strategy<Value = DeskBody> {
            let scroll_phase = (0..6usize).prop_map(|i| {
                [
                    ScrollPhase::None,
                    ScrollPhase::MayBegin,
                    ScrollPhase::Began,
                    ScrollPhase::Changed,
                    ScrollPhase::Ended,
                    ScrollPhase::Cancelled,
                ][i]
            });
            let momentum = (0..4u8).prop_map(|r| MomentumPhase::from_raw(r).unwrap());
            prop_oneof![
                (any_point(), any_delta()).prop_map(|(at, delta)| DeskBody::Motion { at, delta }),
                (any_button(), any::<bool>(), any_point())
                    .prop_map(|(button, down, at)| DeskBody::Button { button, down, at }),
                (
                    any_point(),
                    any::<bool>(),
                    any_delta(),
                    any_delta(),
                    scroll_phase,
                    momentum
                )
                    .prop_map(
                        |(at, continuous, lines, pixels, phase, momentum)| {
                            DeskBody::Scroll {
                                at,
                                continuous,
                                lines,
                                pixels,
                                phase,
                                momentum,
                            }
                        }
                    ),
                (
                    any_code(),
                    any::<bool>(),
                    any::<bool>(),
                    0..=Modifiers::MASK,
                    any::<u8>()
                )
                    .prop_map(|(code, down, repeat, bits, raw)| DeskBody::Key {
                        code,
                        down,
                        repeat,
                        mods: Modifiers::from_bits(bits).unwrap(),
                        locks: Locks { caps: down },
                        kbd: KeyboardType {
                            raw,
                            class: LayoutClass::Unknown,
                        },
                    }),
                any::<bool>().prop_map(|caps| DeskBody::Lock {
                    locks: Locks { caps }
                }),
                Just(DeskBody::Held),
                Just(DeskBody::ReleaseAll),
            ]
        }

        fn any_event() -> impl Strategy<Value = DeskEvent> {
            (
                prop_oneof![Just(EPOCH), Just(Epoch([0; 16]))],
                0..3u64,
                prop_oneof![0..64u64, any::<u64>()],
                any::<u64>(),
                any_body(),
            )
                .prop_map(|(epoch, generation, sequence, t, body)| DeskEvent {
                    epoch,
                    generation,
                    sequence,
                    t_source: SourceTime(t),
                    body,
                })
        }

        fn any_record() -> impl Strategy<Value = ShimRecord> {
            (
                (
                    any::<u64>(),
                    any::<u64>(),
                    any::<u64>(),
                    any_f64(),
                    any_f64(),
                ),
                (any_f64(), any_f64(), any_f64(), any_f64()),
                (
                    0..3u32,
                    prop_oneof![0..41u32, any::<u32>()],
                    any::<u32>(),
                    any::<u32>(),
                ),
                (any::<u16>(), 0..12u16, any::<u8>(), 0..3u8, any::<u8>()),
                (any::<u8>(), any::<u8>(), 0..4u8),
            )
                .prop_map(|(a, b, c, d, e)| ShimRecord {
                    seq: a.0 % 1_000,
                    t_capture_ns: a.1,
                    mode_gen: a.2 % 4,
                    x: a.3,
                    y: a.4,
                    dx: b.0,
                    dy: b.1,
                    line_dy: b.2,
                    px_dx: b.3,
                    kind: c.0,
                    cg_type: c.1,
                    keyboard_type: c.2,
                    notice_arg: c.3,
                    keycode: d.0,
                    notice: d.1,
                    button: d.2,
                    origin: d.3,
                    scroll_phase: d.4,
                    momentum_phase: e.0,
                    autorepeat: e.1 % 3,
                    disposition: e.2,
                    ..ShimRecord::default()
                })
        }

        proptest! {
            #[test]
            fn validation_never_panics(
                events in prop::collection::vec((any_event(), 0..600usize, any::<u64>()), 1..64),
                gates in prop::array::uniform7(any::<bool>()),
            ) {
                let panels = panels();
                let gates = Gates {
                    authenticated: gates[0] || gates[1],
                    source_in_desk: true,
                    input_granted: gates[2] || gates[3],
                    console_unlocked: gates[4] || gates[5],
                    displays_awake: true,
                    no_locked_use: true,
                    keyboard_allowed: gates[6],
                };
                let mut state = StreamState::new(EPOCH, 1);
                let mut limiter = TargetLimiter::new();
                for (event, len, now) in events {
                    let _ = state.admit(&gates, &panels, &event, len, &mut limiter, now);
                    prop_assert!(state.held_keys().len() <= MAX_HELD_KEYS);
                }
                let total: u64 = state.counters().drops.iter().sum::<u64>() + state.counters().accepted;
                prop_assert!(total >= 1);
            }

            #[test]
            fn shim_record_validation_never_panics(
                records in prop::collection::vec(any_record(), 1..64),
                published in 0..4u64,
            ) {
                let mut validator = RecordValidator::new();
                validator.set_published_generation(published);
                for r in &records {
                    let _ = validator.check(r);
                }
            }
        }
    }
}
