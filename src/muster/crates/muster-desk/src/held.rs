//! Held keys and buttons on both sides of a stream (docs/DESK_INPUT_SPEC.md
//! R96–R100, R120–R122).
//!
//! Three independent layers track what is held, so a lost message or a
//! stalled engine cannot leave a key down (R97): the source engine tracks
//! what it forwarded down per stream and target ([`Forwarded`]), the target
//! engine tracks what it injected per stream ([`InjectedHeld`]), and the
//! shim keeps its own bitmaps. Releases are best effort and idempotent at
//! every layer (R98). Every set here is a fixed-size bitmap or the bounded
//! [`HeldKeys`] (R100).

use muster_core::DeviceId;

use crate::event::{Button, KeyCode, Modifier, Modifiers, MomentumPhase, ScrollPhase};
use crate::keymap::macos;
use crate::validate::HeldKeys;

/// While anything is held on a target, the source sends `Held` at least this
/// often (R120).
pub const KEEPALIVE_INTERVAL_NS: u64 = 250_000_000;
/// A target that hears nothing from a stream holding something for this
/// long releases it (R120).
pub const KEEPALIVE_TIMEOUT_NS: u64 = 1_000_000_000;

/// Why a stream's held input was released on a target: the triggers of
/// R96, plus the display change of R73 and the Remote replacement of R146.
/// Diagnostic, not display text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ReleaseTrigger {
    /// The stream's position moved to another device.
    Moved,
    /// The stream returned to its source Mac.
    Returned,
    /// The target Mac's own hardware input took it back (Flowbar `claims`).
    TakenBack,
    /// The stream's generation changed.
    GenerationChanged,
    /// The desk was paused, stopped or re-armed with a new epoch.
    DeskStopped,
    /// The source or target locked, slept, its screens slept, its session
    /// resigned, or Locked Use started.
    Suspended,
    /// A chord, watchdog, tap-disabled or overflow notice arrived.
    Escape,
    /// Secure Event Input turned on at the source (R133).
    SecureInput,
    /// The PeerLink connection to either side dropped.
    PeerLost,
    /// Validation, rate limiting or a full queue reset the stream (R32).
    StreamReset,
    /// The keepalive expired (R120).
    KeepaliveExpired,
    /// The adapter stopped.
    AdapterStopped,
    /// This Mac's usable display set changed (R73).
    DisplaysChanged,
    /// A Muster Remote session replaced a desk visitor (R146).
    RemoteControlled,
}

impl ReleaseTrigger {
    pub const ALL: [ReleaseTrigger; 14] = [
        ReleaseTrigger::Moved,
        ReleaseTrigger::Returned,
        ReleaseTrigger::TakenBack,
        ReleaseTrigger::GenerationChanged,
        ReleaseTrigger::DeskStopped,
        ReleaseTrigger::Suspended,
        ReleaseTrigger::Escape,
        ReleaseTrigger::SecureInput,
        ReleaseTrigger::PeerLost,
        ReleaseTrigger::StreamReset,
        ReleaseTrigger::KeepaliveExpired,
        ReleaseTrigger::AdapterStopped,
        ReleaseTrigger::DisplaysChanged,
        ReleaseTrigger::RemoteControlled,
    ];
    pub const COUNT: usize = Self::ALL.len();

    /// This trigger's slot in per-trigger counters.
    pub fn index(self) -> usize {
        self as usize
    }
}

/// The modifier a macOS virtual key is, if it is one (R18). Caps Lock is a
/// lock, not a modifier.
pub fn modifier_of(vk: u16) -> Option<Modifier> {
    macos::forward(vk).and_then(Modifier::from_key_code)
}

/// A key or button whose hold matters to arbitration (Flowbar `heldCode`:
/// the identity of a held key or button is carried separately from event
/// bytes, so arbitration needs no platform event decoding).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeldInput {
    /// A macOS virtual key below 128 (modifier keys included).
    Key(u16),
    /// A CoreGraphics button number up to 31.
    Button(u8),
}

/// Held keys and buttons as two bitmaps: virtual keys below 128 (R61) and
/// buttons 0..=31. Larger codes are ignored, so the set is bounded (R100).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HeldSet {
    keys: u128,
    buttons: u32,
}

impl HeldSet {
    pub const EMPTY: HeldSet = HeldSet {
        keys: 0,
        buttons: 0,
    };

    fn bit(input: HeldInput) -> Option<(bool, u128)> {
        match input {
            HeldInput::Key(vk) if vk < 128 => Some((true, 1u128 << vk)),
            HeldInput::Button(b) if b <= Button::MAX_NUMBER => Some((false, 1u128 << b)),
            _ => None,
        }
    }

    /// Marks `input` down or up; true if the set changed.
    pub fn set(&mut self, input: HeldInput, down: bool) -> bool {
        let Some((key, bit)) = Self::bit(input) else {
            return false;
        };
        let before = *self;
        if key {
            if down {
                self.keys |= bit;
            } else {
                self.keys &= !bit;
            }
        } else {
            // A button bit is below 32 by construction.
            let bit = bit as u32;
            if down {
                self.buttons |= bit;
            } else {
                self.buttons &= !bit;
            }
        }
        *self != before
    }

    pub fn contains(&self, input: HeldInput) -> bool {
        match Self::bit(input) {
            Some((true, bit)) => self.keys & bit != 0,
            Some((false, bit)) => u128::from(self.buttons) & bit != 0,
            None => false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.keys == 0 && self.buttons == 0
    }

    /// Bit `n` for virtual key `n`.
    pub fn keys(&self) -> u128 {
        self.keys
    }

    /// Bit `n` for button `n`.
    pub fn buttons(&self) -> u32 {
        self.buttons
    }

    pub fn clear(&mut self) {
        *self = HeldSet::EMPTY;
    }
}

/// This Mac's keyboard and mouse as the source engine saw them in hardware
/// records, whatever the shim did with each event: held keys and buttons
/// (for arbitration, R8 item 3, and the solid edge of R111) and the
/// modifier sides (for decoding flags-changed events, R21).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PhysicalHeld {
    held: HeldSet,
    mods: Modifiers,
}

impl PhysicalHeld {
    pub fn key(&mut self, vk: u16, down: bool) {
        self.held.set(HeldInput::Key(vk), down);
    }

    pub fn button(&mut self, button: Button, down: bool) {
        self.held.set(HeldInput::Button(button.number()), down);
    }

    /// A modifier side changed: both the modifier state and its key.
    pub fn modifier(&mut self, vk: u16, modifier: Modifier, down: bool) {
        self.mods = self.mods.after(modifier, down);
        self.key(vk, down);
    }

    pub fn mods(&self) -> Modifiers {
        self.mods
    }

    pub fn held(&self) -> HeldSet {
        self.held
    }

    /// Whether any mouse button is down (R111).
    pub fn any_button(&self) -> bool {
        self.held.buttons() != 0
    }

    pub fn clear(&mut self) {
        *self = PhysicalHeld::default();
    }
}

/// What the source engine forwarded down on its stream's current target and
/// not yet up (R97): keys by portable code, buttons by number. One target at
/// a time: when the stream moves, the source sends `ReleaseAll` to the old
/// target and starts over ([`Forwarded::retarget`]). Also the keepalive
/// clock of R120.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Forwarded {
    target: Option<DeviceId>,
    keys: HeldKeys,
    buttons: u32,
    last_sent_ns: Option<u64>,
}

impl Forwarded {
    pub fn target(&self) -> Option<&DeviceId> {
        self.target.as_ref()
    }

    /// The stream is now on `target`: whatever was held elsewhere was
    /// released there.
    pub fn retarget(&mut self, target: Option<DeviceId>) {
        *self = Forwarded {
            target,
            ..Forwarded::default()
        };
    }

    /// A key down is forwarded; false if it is already held or 64 keys are
    /// (R28 item 8): the target would drop it.
    pub fn key_down(&mut self, code: KeyCode) -> bool {
        self.keys.insert(code)
    }

    /// A key up may be forwarded only for a key whose down was (R97); true
    /// if it was held.
    pub fn key_up(&mut self, code: KeyCode) -> bool {
        self.keys.remove(code)
    }

    pub fn holds_key(&self, code: KeyCode) -> bool {
        self.keys.contains(code)
    }

    /// False if the button is already down here.
    pub fn button_down(&mut self, button: Button) -> bool {
        let bit = 1u32 << button.number();
        let fresh = self.buttons & bit == 0;
        self.buttons |= bit;
        fresh
    }

    /// True if the button was down here.
    pub fn button_up(&mut self, button: Button) -> bool {
        let bit = 1u32 << button.number();
        let held = self.buttons & bit != 0;
        self.buttons &= !bit;
        held
    }

    /// Whether any key or button is held on the target (R120).
    pub fn holds_anything(&self) -> bool {
        !self.keys.is_empty() || self.buttons != 0
    }

    pub fn keys(&self) -> &HeldKeys {
        &self.keys
    }

    pub fn buttons(&self) -> u32 {
        self.buttons
    }

    /// Something was sent to the target at `now_ns`.
    pub fn sent(&mut self, now_ns: u64) {
        self.last_sent_ns = Some(now_ns);
    }

    /// Whether a `Held` keepalive is due at `now_ns` (R120): something is
    /// held and nothing was sent for 250 ms.
    pub fn keepalive_due(&self, now_ns: u64) -> bool {
        self.target.is_some()
            && self.holds_anything()
            && self
                .last_sent_ns
                .is_none_or(|t| now_ns.saturating_sub(t) >= KEEPALIVE_INTERVAL_NS)
    }
}

/// One event of a `release_all` (R62), in the order the shim posts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReleaseStep {
    /// A non-modifier key up.
    Key(u16),
    /// A modifier key up (after every other key).
    Modifier(u16),
    /// A button up (after every key).
    Button(Button),
    /// A scroll with phase Cancelled and zero deltas, for an open gesture.
    ScrollCancel,
    /// A scroll with momentum End, for open momentum.
    MomentumEnd,
}

/// What was injected down on a target and not yet released: the target
/// engine's per-stream layer of R97, and the same bookkeeping the shim
/// keeps (R58, R59, R61), so [`InjectedHeld::release_plan`] is exactly
/// what the shim's `release_all` posts (R62). It also yields the modifiers
/// and buttons the crash-recovery file records (R144).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct InjectedHeld {
    keys: u128,
    buttons: u32,
    gesture_open: bool,
    momentum_open: bool,
}

impl InjectedHeld {
    /// Applies a posted key (R61). Returns whether the shim would post it:
    /// false for an up or a repeat of a key not held (`MI_NOOP`) and for
    /// codes of 128 and above.
    pub fn key(&mut self, vk: u16, down: bool, repeat: bool) -> bool {
        if vk >= 128 {
            return false;
        }
        let bit = 1u128 << vk;
        let held = self.keys & bit != 0;
        if !down || repeat {
            if !held {
                return false;
            }
            if !down {
                self.keys &= !bit;
            }
            return true;
        }
        self.keys |= bit;
        true
    }

    /// Applies a posted button (R58): false for a down of a held button or
    /// an up of a button not held (`MI_NOOP`).
    pub fn button(&mut self, button: Button, down: bool) -> bool {
        let bit = 1u32 << button.number();
        let held = self.buttons & bit != 0;
        if down == held {
            return false;
        }
        self.buttons ^= bit;
        true
    }

    /// Applies a posted scroll as the shim tracks it (R59): a gesture is
    /// open after Began or Changed until Ended or Cancelled; momentum is open
    /// after Begin or Continue until End.
    pub fn scroll(&mut self, phase: ScrollPhase, momentum: MomentumPhase) {
        match phase {
            ScrollPhase::Began | ScrollPhase::Changed => self.gesture_open = true,
            ScrollPhase::Ended | ScrollPhase::Cancelled => self.gesture_open = false,
            ScrollPhase::None | ScrollPhase::MayBegin => {}
        }
        match momentum {
            MomentumPhase::Begin | MomentumPhase::Continue => self.momentum_open = true,
            MomentumPhase::End => self.momentum_open = false,
            MomentumPhase::None => {}
        }
    }

    /// Bit `n` for virtual key `n`.
    pub fn keys(&self) -> u128 {
        self.keys
    }

    pub fn buttons(&self) -> u32 {
        self.buttons
    }

    pub fn gesture_open(&self) -> bool {
        self.gesture_open
    }

    pub fn momentum_open(&self) -> bool {
        self.momentum_open
    }

    /// The injected modifier sides (R144 records these and the buttons).
    pub fn modifiers(&self) -> Modifiers {
        (0..128u16)
            .filter(|vk| self.keys & 1u128 << vk != 0)
            .filter_map(modifier_of)
            .fold(Modifiers::EMPTY, |mods, m| mods.with(m))
    }

    pub fn is_empty(&self) -> bool {
        self.keys == 0 && self.buttons == 0 && !self.gesture_open && !self.momentum_open
    }

    pub fn clear(&mut self) {
        *self = InjectedHeld::default();
    }

    /// The events a `release_all` posts, in order (R62): ups of every
    /// non-modifier key, then of every modifier (Muster's existing release
    /// order: other keys first, then modifiers), then button ups, then a
    /// Cancelled scroll for an open gesture and a momentum End for open
    /// momentum. Each step carries the flags of the shrinking held set,
    /// ending at 0 plus AlphaShift when Caps Lock is on (`caps`).
    pub fn release_plan(&self, caps: bool) -> Vec<(ReleaseStep, u64)> {
        let mut mods = self.modifiers();
        let lock = if caps { macos::flags::ALPHA_SHIFT } else { 0 };
        let flags = |mods: Modifiers| macos::modifiers_to_flags(mods) | lock;
        let held: Vec<u16> = (0..128u16)
            .filter(|vk| self.keys & 1u128 << vk != 0)
            .collect();
        let mut plan = Vec::with_capacity(held.len() + 34);
        for &vk in held.iter().filter(|vk| modifier_of(**vk).is_none()) {
            plan.push((ReleaseStep::Key(vk), flags(mods)));
        }
        for &vk in &held {
            if let Some(modifier) = modifier_of(vk) {
                mods = mods.without(modifier);
                plan.push((ReleaseStep::Modifier(vk), flags(mods)));
            }
        }
        for number in 0..=Button::MAX_NUMBER {
            if self.buttons & 1u32 << number != 0 {
                if let Some(button) = Button::from_number(number) {
                    plan.push((ReleaseStep::Button(button), flags(mods)));
                }
            }
        }
        if self.gesture_open {
            plan.push((ReleaseStep::ScrollCancel, flags(mods)));
        }
        if self.momentum_open {
            plan.push((ReleaseStep::MomentumEnd, flags(mods)));
        }
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::macos::{flags, vk};

    const A: u16 = 0x00;
    const Z: u16 = 0x06;

    /// R139 item 8 (order half): non-modifier keys before modifiers before
    /// buttons before scroll end; flags shrink to Caps Lock only; a second
    /// release finds nothing (R98).
    #[test]
    fn release_all_order() {
        let mut held = InjectedHeld::default();
        assert!(held.key(vk::SHIFT, true, false));
        assert!(held.key(Z, true, false));
        assert!(held.key(vk::COMMAND, true, false));
        assert!(held.key(A, true, false));
        assert!(held.button(Button::Right, true));
        assert!(held.button(Button::Left, true));
        held.scroll(ScrollPhase::Began, MomentumPhase::None);
        let plan = held.release_plan(true);
        let steps: Vec<ReleaseStep> = plan.iter().map(|(s, _)| *s).collect();
        assert_eq!(
            steps,
            [
                ReleaseStep::Key(A),
                ReleaseStep::Key(Z),
                ReleaseStep::Modifier(vk::COMMAND),
                ReleaseStep::Modifier(vk::SHIFT),
                ReleaseStep::Button(Button::Left),
                ReleaseStep::Button(Button::Right),
                ReleaseStep::ScrollCancel,
            ]
        );
        let both = flags::SHIFT
            | flags::DEVICE_LEFT_SHIFT
            | flags::COMMAND
            | flags::DEVICE_LEFT_COMMAND
            | flags::ALPHA_SHIFT;
        assert_eq!(plan[0].1, both);
        assert_eq!(
            plan[2].1,
            flags::SHIFT | flags::DEVICE_LEFT_SHIFT | flags::ALPHA_SHIFT
        );
        assert_eq!(plan[3].1, flags::ALPHA_SHIFT);
        assert_eq!(plan.last().unwrap().1, flags::ALPHA_SHIFT);
        held.clear();
        assert!(held.release_plan(false).is_empty());
        held.scroll(ScrollPhase::None, MomentumPhase::Begin);
        assert_eq!(held.release_plan(false), [(ReleaseStep::MomentumEnd, 0)]);
    }

    /// R58, R61: ups and repeats of what was not injected are no-ops;
    /// a down of a held button is a no-op; codes ≥ 128 are refused.
    #[test]
    fn injected_bookkeeping_matches_the_shim() {
        let mut held = InjectedHeld::default();
        assert!(!held.key(A, false, false));
        assert!(!held.key(A, true, true));
        assert!(held.key(A, true, false));
        assert!(held.key(A, true, true));
        assert!(held.key(A, false, false));
        assert!(!held.key(128, true, false));
        assert!(held.button(Button::Extra(5), true));
        assert!(!held.button(Button::Extra(5), true));
        assert!(held.button(Button::Extra(5), false));
        assert!(!held.button(Button::Extra(5), false));
        assert!(held.is_empty());
        held.key(vk::RIGHT_OPTION, true, false);
        held.key(vk::FUNCTION, true, false);
        assert_eq!(
            held.modifiers(),
            Modifiers::EMPTY.with(Modifier::RightAlt).with(Modifier::Fn)
        );
    }

    /// R120: a keepalive is due only while something is held and nothing
    /// was sent for 250 ms.
    #[test]
    fn keepalive_cadence() {
        let target = DeviceId([2; 32]);
        let mut fwd = Forwarded::default();
        fwd.retarget(Some(target));
        assert!(!fwd.keepalive_due(0));
        assert!(fwd.key_down(KeyCode::new(0x07, 0x04)));
        assert!(!fwd.key_down(KeyCode::new(0x07, 0x04)));
        fwd.sent(1_000);
        assert!(!fwd.keepalive_due(1_000 + KEEPALIVE_INTERVAL_NS - 1));
        assert!(fwd.keepalive_due(1_000 + KEEPALIVE_INTERVAL_NS));
        assert!(fwd.key_up(KeyCode::new(0x07, 0x04)));
        assert!(!fwd.key_up(KeyCode::new(0x07, 0x04)));
        assert!(!fwd.keepalive_due(u64::MAX));
        assert!(fwd.button_down(Button::Left));
        assert!(!fwd.button_down(Button::Left));
        fwd.retarget(None);
        assert!(!fwd.holds_anything());
    }

    #[test]
    fn held_sets_are_bounded() {
        let mut set = HeldSet::EMPTY;
        assert!(set.set(HeldInput::Key(127), true));
        assert!(!set.set(HeldInput::Key(128), true));
        assert!(!set.set(HeldInput::Button(32), true));
        assert!(set.set(HeldInput::Button(31), true));
        assert!(set.contains(HeldInput::Button(31)));
        assert!(!set.contains(HeldInput::Key(126)));
        assert!(set.set(HeldInput::Key(127), false));
        assert!(set.set(HeldInput::Button(31), false));
        assert!(set.is_empty());
        let mut physical = PhysicalHeld::default();
        physical.modifier(vk::RIGHT_SHIFT, Modifier::RightShift, true);
        assert!(physical.mods().shift());
        assert!(physical.held().contains(HeldInput::Key(vk::RIGHT_SHIFT)));
        physical.button(Button::Middle, true);
        assert!(physical.any_button());
    }
}
