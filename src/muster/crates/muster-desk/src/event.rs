//! The portable event model (docs/DESK_INPUT_SPEC.md section 3).
//!
//! These types are the only form in which Universal Control input crosses a
//! process or a machine (R5). Positions are logical points; pixel density
//! never enters the model (R12). The wire encoding belongs to muster-proto;
//! the source device of a stream comes from the authenticated PeerLink
//! connection and is never a payload field (R14).

/// A position in the desk plane: logical points, top-left origin, y grows
/// downward (R12, R14).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DeskPoint {
    pub x: f64,
    pub y: f64,
}

/// A position in one Mac's Quartz global display coordinates: points, origin
/// at the top-left of its main display, y grows downward (R12, R14).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LocalPoint {
    pub x: f64,
    pub y: f64,
}

/// A relative movement in points; +x right, +y down (R14).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Delta {
    pub dx: f64,
    pub dy: f64,
}

impl Delta {
    pub const ZERO: Delta = Delta { dx: 0.0, dy: 0.0 };

    pub fn is_zero(self) -> bool {
        self.dx == 0.0 && self.dy == 0.0
    }

    /// Component-wise sum, used when motion or scroll is coalesced (R30, R32).
    pub fn plus(self, other: Delta) -> Delta {
        Delta {
            dx: self.dx + other.dx,
            dy: self.dy + other.dy,
        }
    }
}

/// The source Mac's monotonic capture time in nanoseconds
/// (`CLOCK_UPTIME_RAW`, taken by the shim at callback entry). Only differences
/// between events of one stream mean anything; it is never compared with
/// another Mac's clock and never written into an injected event (R13, R132).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceTime(pub u64);

impl SourceTime {
    /// Nanoseconds from `earlier` to `self`, zero if `earlier` is later.
    pub fn since(self, earlier: SourceTime) -> u64 {
        self.0.saturating_sub(earlier.0)
    }
}

/// One desk activation, a UUID (R14). A new epoch fences every event of the
/// previous activation (R28 item 2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Epoch(pub [u8; 16]);

/// A mouse button by its CoreGraphics button number (R14): 0 left, 1 right,
/// 2 middle, 3..=31 others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    Left,
    Right,
    Middle,
    /// Valid for 3..=31 only (R28 item 5); [`Button::is_valid`] says whether
    /// a value received from elsewhere is.
    Extra(u8),
}

impl Button {
    /// The highest CoreGraphics button number (R14, R43).
    pub const MAX_NUMBER: u8 = 31;

    /// The button for a CoreGraphics button number, `None` above 31.
    pub fn from_number(number: u8) -> Option<Button> {
        match number {
            0 => Some(Button::Left),
            1 => Some(Button::Right),
            2 => Some(Button::Middle),
            3..=Self::MAX_NUMBER => Some(Button::Extra(number)),
            _ => None,
        }
    }

    /// The CoreGraphics button number.
    pub fn number(self) -> u8 {
        match self {
            Button::Left => 0,
            Button::Right => 1,
            Button::Middle => 2,
            Button::Extra(number) => number,
        }
    }

    /// `Extra(n)` is valid only for 3 ≤ n ≤ 31 (R28 item 5).
    pub fn is_valid(self) -> bool {
        match self {
            Button::Extra(number) => (3..=Self::MAX_NUMBER).contains(&number),
            _ => true,
        }
    }
}

/// The scroll gesture phase (R14), raw values of `kCGScrollWheelEventScrollPhase`
/// (field 99, `CGScrollPhase` in `CGEventTypes.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollPhase {
    None,
    MayBegin,
    Began,
    Changed,
    Ended,
    Cancelled,
}

impl ScrollPhase {
    /// Decodes field 99; only 0, 1, 2, 4, 8 and 128 are valid (R28 item 6).
    pub fn from_raw(raw: u8) -> Option<ScrollPhase> {
        match raw {
            0 => Some(ScrollPhase::None),
            1 => Some(ScrollPhase::Began),
            2 => Some(ScrollPhase::Changed),
            4 => Some(ScrollPhase::Ended),
            8 => Some(ScrollPhase::Cancelled),
            128 => Some(ScrollPhase::MayBegin),
            _ => None,
        }
    }

    pub fn raw(self) -> u8 {
        match self {
            ScrollPhase::None => 0,
            ScrollPhase::Began => 1,
            ScrollPhase::Changed => 2,
            ScrollPhase::Ended => 4,
            ScrollPhase::Cancelled => 8,
            ScrollPhase::MayBegin => 128,
        }
    }

    /// Phases that need an open gesture on the target (R28 item 6).
    pub fn needs_open_gesture(self) -> bool {
        matches!(
            self,
            ScrollPhase::Changed | ScrollPhase::Ended | ScrollPhase::Cancelled
        )
    }

    /// Phases that end a gesture. A scroll in one of them is a release in
    /// the sense of R31 only without a momentum phase
    /// ([`DeskBody::is_release`]).
    pub fn ends_gesture(self) -> bool {
        matches!(self, ScrollPhase::Ended | ScrollPhase::Cancelled)
    }
}

/// The momentum phase (R14), raw values of
/// `kCGScrollWheelEventMomentumPhase` (field 123, `CGMomentumScrollPhase`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MomentumPhase {
    None,
    Begin,
    Continue,
    End,
}

impl MomentumPhase {
    /// Decodes field 123; only 0..=3 are valid (R28 item 6).
    pub fn from_raw(raw: u8) -> Option<MomentumPhase> {
        match raw {
            0 => Some(MomentumPhase::None),
            1 => Some(MomentumPhase::Begin),
            2 => Some(MomentumPhase::Continue),
            3 => Some(MomentumPhase::End),
            _ => None,
        }
    }

    pub fn raw(self) -> u8 {
        match self {
            MomentumPhase::None => 0,
            MomentumPhase::Begin => 1,
            MomentumPhase::Continue => 2,
            MomentumPhase::End => 3,
        }
    }

    /// Phases that need open momentum on the target (R28 item 6).
    pub fn needs_open_momentum(self) -> bool {
        matches!(self, MomentumPhase::Continue | MomentumPhase::End)
    }
}

/// A key in the portable code space of R17: a USB HID usage page and usage,
/// or the Muster-defined page `0xFF01`. See [`crate::keymap`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyCode {
    pub page: u16,
    pub usage: u16,
}

impl KeyCode {
    pub const fn new(page: u16, usage: u16) -> KeyCode {
        KeyCode { page, usage }
    }
}

/// One physical modifier side (R19). The discriminant is the bit in
/// [`Modifiers`]; the eight sides follow the HID usages `0xE0..=0xE7`, then
/// Fn (R18).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Modifier {
    LeftControl = 0,
    LeftShift = 1,
    LeftAlt = 2,
    LeftGui = 3,
    RightControl = 4,
    RightShift = 5,
    RightAlt = 6,
    RightGui = 7,
    Fn = 8,
}

impl Modifier {
    pub const ALL: [Modifier; 9] = [
        Modifier::LeftControl,
        Modifier::LeftShift,
        Modifier::LeftAlt,
        Modifier::LeftGui,
        Modifier::RightControl,
        Modifier::RightShift,
        Modifier::RightAlt,
        Modifier::RightGui,
        Modifier::Fn,
    ];

    /// This side's bit in [`Modifiers`].
    pub fn bit(self) -> u16 {
        1 << (self as u8)
    }

    /// The modifier key's code (R18): `0x07:0xE0..=0xE7`, Fn `0xFF01:0x0001`.
    pub fn key_code(self) -> KeyCode {
        match self {
            Modifier::Fn => crate::keymap::FN,
            side => KeyCode::new(crate::keymap::PAGE_KEYBOARD, 0xE0 + side as u16),
        }
    }

    /// The modifier a key code names, `None` for every other key, Caps Lock
    /// included: Caps Lock is a lock, not a held modifier (R18).
    pub fn from_key_code(code: KeyCode) -> Option<Modifier> {
        if code == crate::keymap::FN {
            return Some(Modifier::Fn);
        }
        if code.page == crate::keymap::PAGE_KEYBOARD && (0xE0..=0xE7).contains(&code.usage) {
            return Some(Modifier::ALL[usize::from(code.usage - 0xE0)]);
        }
        None
    }
}

/// The held modifier sides, one bit per [`Modifier`] (R19).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers(u16);

impl Modifiers {
    pub const EMPTY: Modifiers = Modifiers(0);
    /// Every defined bit; anything above is not a modifier.
    pub const MASK: u16 = 0x01FF;

    /// The set for raw bits, `None` if an undefined bit is set.
    pub fn from_bits(bits: u16) -> Option<Modifiers> {
        (bits & !Self::MASK == 0).then_some(Modifiers(bits))
    }

    pub fn bits(self) -> u16 {
        self.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, modifier: Modifier) -> bool {
        self.0 & modifier.bit() != 0
    }

    #[must_use]
    pub fn with(self, modifier: Modifier) -> Modifiers {
        Modifiers(self.0 | modifier.bit())
    }

    #[must_use]
    pub fn without(self, modifier: Modifier) -> Modifiers {
        Modifiers(self.0 & !modifier.bit())
    }

    /// The set after a modifier key goes down or up (R15).
    #[must_use]
    pub fn after(self, modifier: Modifier, down: bool) -> Modifiers {
        if down {
            self.with(modifier)
        } else {
            self.without(modifier)
        }
    }

    /// The held sides, in [`Modifier::ALL`] order.
    pub fn iter(self) -> impl Iterator<Item = Modifier> {
        Modifier::ALL.into_iter().filter(move |m| self.contains(*m))
    }

    /// Either Shift is held (R19).
    pub fn shift(self) -> bool {
        self.contains(Modifier::LeftShift) || self.contains(Modifier::RightShift)
    }

    /// Either Control is held (R19).
    pub fn control(self) -> bool {
        self.contains(Modifier::LeftControl) || self.contains(Modifier::RightControl)
    }

    /// Either Option (Alt) is held (R19).
    pub fn option(self) -> bool {
        self.contains(Modifier::LeftAlt) || self.contains(Modifier::RightAlt)
    }

    /// Either Command (GUI) is held (R19).
    pub fn command(self) -> bool {
        self.contains(Modifier::LeftGui) || self.contains(Modifier::RightGui)
    }

    /// Fn (Globe) is held.
    pub fn function(self) -> bool {
        self.contains(Modifier::Fn)
    }
}

/// Lock states (R14). Caps Lock travels as a state, never as a held key
/// (R18, R137).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Locks {
    pub caps: bool,
}

/// The physical layout class of the source keyboard, from `KBGetLayoutType`
/// (R14, R27).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LayoutClass {
    Ansi,
    Iso,
    Jis,
    #[default]
    Unknown,
}

/// The source event's keyboard type (field 10) and its layout class (R27).
/// The target sets field 10 of every injected key event to `raw`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyboardType {
    pub raw: u8,
    pub class: LayoutClass,
}

impl KeyboardType {
    /// The keyboard type for a raw field 10 value, `None` above 255 (R27,
    /// R28 item 7).
    pub fn from_raw(raw: u32, class: LayoutClass) -> Option<KeyboardType> {
        u8::try_from(raw)
            .ok()
            .map(|raw| KeyboardType { raw, class })
    }
}

/// What the source engine sends for one stream event (R14).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeskEvent {
    /// The desk activation.
    pub epoch: Epoch,
    /// The stream generation (Flowbar `DeskSession.generation`).
    pub generation: u64,
    /// Strictly increasing per stream; `Held` and `ReleaseAll` share the
    /// counter (R28 item 2).
    pub sequence: u64,
    pub t_source: SourceTime,
    pub body: DeskBody,
}

/// The payload of a [`DeskEvent`] (R14). Modifier keys travel as `Key`
/// events with `mods` equal to the state after the transition; there is no
/// flags-changed event on the wire (R15). Click counts, drag-versus-move,
/// event flags and timestamps of injected events are computed by the target
/// and never carried (R16).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DeskBody {
    Motion {
        at: DeskPoint,
        delta: Delta,
    },
    Button {
        button: Button,
        down: bool,
        at: DeskPoint,
    },
    Scroll {
        at: DeskPoint,
        continuous: bool,
        /// Fixed-point line deltas (axis 1 = dy, axis 2 = dx).
        lines: Delta,
        /// Point deltas; zero when not continuous.
        pixels: Delta,
        phase: ScrollPhase,
        momentum: MomentumPhase,
    },
    Key {
        code: KeyCode,
        down: bool,
        repeat: bool,
        mods: Modifiers,
        locks: Locks,
        kbd: KeyboardType,
    },
    /// A Caps Lock state change (R137).
    Lock {
        locks: Locks,
    },
    /// Keepalive while anything is held on the target (R120).
    Held,
    /// End of this stream's input on the target (R96).
    ReleaseAll,
}

impl DeskBody {
    /// The desk point of a positioned body.
    pub fn at(&self) -> Option<DeskPoint> {
        match *self {
            DeskBody::Motion { at, .. }
            | DeskBody::Button { at, .. }
            | DeskBody::Scroll { at, .. } => Some(at),
            _ => None,
        }
    }

    /// A release in the sense of R31: a key up, a button up, a scroll that
    /// ends a gesture or its momentum and begins or continues nothing, or
    /// `ReleaseAll`. Releases are never rate limited and survive a stale
    /// sequence while what they release is held (R28 item 2, R31). A scroll
    /// that carries both a gesture phase and a momentum phase is never a
    /// release, so it cannot borrow either exemption; validation drops it
    /// (R28 item 6, [`DeskBody::mixes_scroll_phases`]).
    pub fn is_release(&self) -> bool {
        match *self {
            DeskBody::Key { down, .. } | DeskBody::Button { down, .. } => !down,
            DeskBody::Scroll {
                phase, momentum, ..
            } => matches!(
                (phase, momentum),
                (
                    ScrollPhase::Ended | ScrollPhase::Cancelled,
                    MomentumPhase::None
                ) | (ScrollPhase::None, MomentumPhase::End)
            ),
            DeskBody::ReleaseAll => true,
            DeskBody::Motion { .. } | DeskBody::Lock { .. } | DeskBody::Held => false,
        }
    }

    /// A scroll that carries both a gesture phase and a momentum phase
    /// (R28 item 6). A scroll belongs to a gesture or to the momentum after
    /// it, never to both: such an event would close one state and open the
    /// other in one step, so validation drops it.
    pub fn mixes_scroll_phases(&self) -> bool {
        matches!(
            *self,
            DeskBody::Scroll { phase, momentum, .. }
                if phase != ScrollPhase::None && momentum != MomentumPhase::None
        )
    }

    /// Whether this is keyboard input in the sense of the policy gate of
    /// R28 item 10 (a key or a Caps Lock change).
    pub fn is_keyboard(&self) -> bool {
        matches!(self, DeskBody::Key { .. } | DeskBody::Lock { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_numbers_round_trip() {
        for n in 0..=31u8 {
            let button = Button::from_number(n).unwrap();
            assert_eq!(button.number(), n);
            assert!(button.is_valid());
        }
        assert_eq!(Button::from_number(32), None);
        assert!(!Button::Extra(2).is_valid());
        assert!(!Button::Extra(32).is_valid());
    }

    #[test]
    fn phase_raw_values_round_trip() {
        for raw in 0..=255u8 {
            if let Some(phase) = ScrollPhase::from_raw(raw) {
                assert_eq!(phase.raw(), raw);
            }
            if let Some(phase) = MomentumPhase::from_raw(raw) {
                assert_eq!(phase.raw(), raw);
            }
        }
        let valid: Vec<u8> = (0..=255u8)
            .filter(|r| ScrollPhase::from_raw(*r).is_some())
            .collect();
        assert_eq!(valid, [0, 1, 2, 4, 8, 128]);
        assert_eq!(MomentumPhase::from_raw(4), None);
    }

    #[test]
    fn modifier_codes_and_predicates() {
        for m in Modifier::ALL {
            assert_eq!(Modifier::from_key_code(m.key_code()), Some(m));
        }
        assert_eq!(Modifier::from_key_code(crate::keymap::CAPS_LOCK), None);
        assert_eq!(Modifiers::from_bits(0x0200), None);
        let mods = Modifiers::EMPTY
            .with(Modifier::RightShift)
            .with(Modifier::LeftGui);
        assert!(mods.shift() && mods.command() && !mods.control() && !mods.option());
        assert_eq!(
            mods.iter().collect::<Vec<_>>(),
            [Modifier::LeftGui, Modifier::RightShift]
        );
        assert!(mods.after(Modifier::RightShift, false).command());
        assert!(!mods.after(Modifier::RightShift, false).shift());
    }

    #[test]
    fn keyboard_type_is_bounded() {
        assert_eq!(
            KeyboardType::from_raw(255, LayoutClass::Iso).map(|k| k.raw),
            Some(255)
        );
        assert_eq!(KeyboardType::from_raw(256, LayoutClass::Iso), None);
    }

    #[test]
    fn releases_are_classified() {
        let at = DeskPoint::default();
        assert!(
            DeskBody::Button {
                button: Button::Left,
                down: false,
                at
            }
            .is_release()
        );
        assert!(DeskBody::ReleaseAll.is_release());
        assert!(!DeskBody::Held.is_release());
        let scroll = |phase, momentum| DeskBody::Scroll {
            at,
            continuous: true,
            lines: Delta::ZERO,
            pixels: Delta::ZERO,
            phase,
            momentum,
        };
        assert!(scroll(ScrollPhase::Ended, MomentumPhase::None).is_release());
        assert!(scroll(ScrollPhase::Cancelled, MomentumPhase::None).is_release());
        assert!(scroll(ScrollPhase::None, MomentumPhase::End).is_release());
        assert!(!scroll(ScrollPhase::Changed, MomentumPhase::None).is_release());
        assert!(!scroll(ScrollPhase::None, MomentumPhase::Begin).is_release());
        // A scroll that ends one half and begins or continues the other is
        // not a release (R31), and is a mixed scroll (R28 item 6).
        for (phase, momentum) in [
            (ScrollPhase::Began, MomentumPhase::End),
            (ScrollPhase::Cancelled, MomentumPhase::Begin),
            (ScrollPhase::Ended, MomentumPhase::Continue),
            (ScrollPhase::Ended, MomentumPhase::End),
            (ScrollPhase::MayBegin, MomentumPhase::End),
        ] {
            let mixed = scroll(phase, momentum);
            assert!(!mixed.is_release(), "{mixed:?}");
            assert!(mixed.mixes_scroll_phases(), "{mixed:?}");
        }
        assert!(!scroll(ScrollPhase::Ended, MomentumPhase::None).mixes_scroll_phases());
        assert!(!scroll(ScrollPhase::None, MomentumPhase::End).mixes_scroll_phases());
        assert!(!DeskBody::ReleaseAll.mixes_scroll_phases());
    }
}
