//! The key code space, modifier state and the macOS key tables
//! (docs/DESK_INPUT_SPEC.md sections 3.3–3.5 and Appendix A).

use crate::event::{KeyCode, Modifier};

/// USB HID Keyboard/Keypad page (R17).
pub const PAGE_KEYBOARD: u16 = 0x0007;
/// USB HID Consumer page, reserved for media keys; the macOS adapter does
/// not emit it in this version (R17, R130).
pub const PAGE_CONSUMER: u16 = 0x000C;
/// Muster-defined page for keys with no HID usage (R17). Adding a usage
/// requires an ADR.
pub const PAGE_MUSTER: u16 = 0xFF01;

/// Fn / Globe, the only usage of [`PAGE_MUSTER`] (R17).
pub const FN: KeyCode = KeyCode::new(PAGE_MUSTER, 0x0001);
/// Caps Lock: a lock, not a held modifier (R18, R137).
pub const CAPS_LOCK: KeyCode = KeyCode::new(PAGE_KEYBOARD, 0x0039);

/// Whether a key code is a held modifier: `0x07:0xE0..=0xE7` and Fn (R18).
pub fn is_modifier(code: KeyCode) -> bool {
    Modifier::from_key_code(code).is_some()
}

/// macOS virtual key codes, event flags and the table of Appendix A (R20–R27).
pub mod macos {
    use crate::event::{KeyCode, LayoutClass, Locks, Modifier, Modifiers};

    /// `CGEventFlags` bits used by the model, values from `IOLLEvent.h` /
    /// `CGEventTypes.h` in macOS SDK 27.2 (R20).
    pub mod flags {
        /// `kCGEventFlagMaskAlphaShift` (`NX_ALPHASHIFTMASK`): Caps Lock state.
        pub const ALPHA_SHIFT: u64 = 0x0001_0000;
        /// `kCGEventFlagMaskShift`.
        pub const SHIFT: u64 = 0x0002_0000;
        /// `kCGEventFlagMaskControl`.
        pub const CONTROL: u64 = 0x0004_0000;
        /// `kCGEventFlagMaskAlternate` (Option).
        pub const ALTERNATE: u64 = 0x0008_0000;
        /// `kCGEventFlagMaskCommand`.
        pub const COMMAND: u64 = 0x0010_0000;
        /// `kCGEventFlagMaskNumericPad`.
        pub const NUMERIC_PAD: u64 = 0x0020_0000;
        /// `kCGEventFlagMaskHelp`: never set on injected events (R22).
        pub const HELP: u64 = 0x0040_0000;
        /// `kCGEventFlagMaskSecondaryFn`.
        pub const SECONDARY_FN: u64 = 0x0080_0000;
        /// `kCGEventFlagMaskNonCoalesced`: never set on injected events (R22).
        pub const NON_COALESCED: u64 = 0x0000_0100;

        /// `NX_DEVICELCTLKEYMASK`.
        pub const DEVICE_LEFT_CONTROL: u64 = 0x0000_0001;
        /// `NX_DEVICELSHIFTKEYMASK`.
        pub const DEVICE_LEFT_SHIFT: u64 = 0x0000_0002;
        /// `NX_DEVICERSHIFTKEYMASK`.
        pub const DEVICE_RIGHT_SHIFT: u64 = 0x0000_0004;
        /// `NX_DEVICELCMDKEYMASK`.
        pub const DEVICE_LEFT_COMMAND: u64 = 0x0000_0008;
        /// `NX_DEVICERCMDKEYMASK`.
        pub const DEVICE_RIGHT_COMMAND: u64 = 0x0000_0010;
        /// `NX_DEVICELALTKEYMASK`.
        pub const DEVICE_LEFT_ALTERNATE: u64 = 0x0000_0020;
        /// `NX_DEVICERALTKEYMASK`.
        pub const DEVICE_RIGHT_ALTERNATE: u64 = 0x0000_0040;
        /// `NX_DEVICERCTLKEYMASK`.
        pub const DEVICE_RIGHT_CONTROL: u64 = 0x0000_2000;
        /// Every device-dependent modifier bit of R20.
        pub const DEVICE_MODIFIERS: u64 = DEVICE_LEFT_CONTROL
            | DEVICE_LEFT_SHIFT
            | DEVICE_RIGHT_SHIFT
            | DEVICE_LEFT_COMMAND
            | DEVICE_RIGHT_COMMAND
            | DEVICE_LEFT_ALTERNATE
            | DEVICE_RIGHT_ALTERNATE
            | DEVICE_RIGHT_CONTROL;
        /// The four device-independent modifiers an escape chord matches on
        /// exactly (R89).
        pub const CHORD_MODIFIERS: u64 = SHIFT | CONTROL | ALTERNATE | COMMAND;
    }

    /// The `HIToolbox/Events.h` constants this crate's code names directly.
    /// Every other key is reached through [`KEYS`].
    pub mod vk {
        /// `kVK_ANSI_X`, the key of the default release chord (R89).
        pub const ANSI_X: u16 = 0x07;
        /// `kVK_ANSI_Backslash`, target of an inbound alias (R25).
        pub const ANSI_BACKSLASH: u16 = 0x2A;
        /// `kVK_Return`, target of an inbound alias (R25).
        pub const RETURN: u16 = 0x24;
        /// `kVK_Escape`.
        pub const ESCAPE: u16 = 0x35;
        /// `kVK_RightCommand`.
        pub const RIGHT_COMMAND: u16 = 0x36;
        /// `kVK_Command`.
        pub const COMMAND: u16 = 0x37;
        /// `kVK_Shift`.
        pub const SHIFT: u16 = 0x38;
        /// `kVK_CapsLock`, target of an inbound alias (R25).
        pub const CAPS_LOCK: u16 = 0x39;
        /// `kVK_Option`.
        pub const OPTION: u16 = 0x3A;
        /// `kVK_Control`.
        pub const CONTROL: u16 = 0x3B;
        /// `kVK_RightShift`.
        pub const RIGHT_SHIFT: u16 = 0x3C;
        /// `kVK_RightOption`.
        pub const RIGHT_OPTION: u16 = 0x3D;
        /// `kVK_RightControl`.
        pub const RIGHT_CONTROL: u16 = 0x3E;
        /// `kVK_Function` (Fn / Globe).
        pub const FUNCTION: u16 = 0x3F;
        /// `kVK_Help`, target of an inbound alias (R25).
        pub const HELP: u16 = 0x72;
    }

    /// The key-intrinsic flags of a key (R23): `function` adds
    /// `kCGEventFlagMaskSecondaryFn`, `numeric_pad` adds
    /// `kCGEventFlagMaskNumericPad`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Intrinsic {
        pub function: bool,
        pub numeric_pad: bool,
    }

    impl Intrinsic {
        /// The flag bits this key always carries (R23).
        pub fn flags(self) -> u64 {
            let mut bits = 0;
            if self.function {
                bits |= flags::SECONDARY_FN;
            }
            if self.numeric_pad {
                bits |= flags::NUMERIC_PAD;
            }
            bits
        }
    }

    const NONE: Intrinsic = Intrinsic {
        function: false,
        numeric_pad: false,
    };
    const FN: Intrinsic = Intrinsic {
        function: true,
        numeric_pad: false,
    };
    const NUMPAD: Intrinsic = Intrinsic {
        function: false,
        numeric_pad: true,
    };
    const FN_NUMPAD: Intrinsic = Intrinsic {
        function: true,
        numeric_pad: true,
    };

    /// One row of Appendix A (R24).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct MacKey {
        /// The `HIToolbox/Events.h` constant's name.
        pub name: &'static str,
        /// The macOS virtual key code.
        pub vk: u16,
        pub code: KeyCode,
        pub intrinsic: Intrinsic,
    }

    const fn row(
        name: &'static str,
        vk: u16,
        page: u16,
        usage: u16,
        intrinsic: Intrinsic,
    ) -> MacKey {
        MacKey {
            name,
            vk,
            code: KeyCode::new(page, usage),
            intrinsic,
        }
    }

    /// Number of named `kVK_*` constants in macOS SDK 27.2 `Events.h` (R24).
    pub const KEY_COUNT: usize = 120;

    /// Appendix A: every named `kVK_*` constant of macOS SDK 27.2
    /// `HIToolbox/Events.h` with its `KeyCode` (usages as named in
    /// `IOKit/hid/IOHIDUsageTables.h`) and intrinsic flags, ordered by
    /// virtual key code (R24). Changing a row requires changing Appendix A
    /// and the round-trip tests in the same change (R25 item 5).
    pub const KEYS: [MacKey; KEY_COUNT] = [
        row("kVK_ANSI_A", 0x00, 0x0007, 0x0004, NONE),
        row("kVK_ANSI_S", 0x01, 0x0007, 0x0016, NONE),
        row("kVK_ANSI_D", 0x02, 0x0007, 0x0007, NONE),
        row("kVK_ANSI_F", 0x03, 0x0007, 0x0009, NONE),
        row("kVK_ANSI_H", 0x04, 0x0007, 0x000B, NONE),
        row("kVK_ANSI_G", 0x05, 0x0007, 0x000A, NONE),
        row("kVK_ANSI_Z", 0x06, 0x0007, 0x001D, NONE),
        row("kVK_ANSI_X", 0x07, 0x0007, 0x001B, NONE),
        row("kVK_ANSI_C", 0x08, 0x0007, 0x0006, NONE),
        row("kVK_ANSI_V", 0x09, 0x0007, 0x0019, NONE),
        row("kVK_ISO_Section", 0x0A, 0x0007, 0x0064, NONE),
        row("kVK_ANSI_B", 0x0B, 0x0007, 0x0005, NONE),
        row("kVK_ANSI_Q", 0x0C, 0x0007, 0x0014, NONE),
        row("kVK_ANSI_W", 0x0D, 0x0007, 0x001A, NONE),
        row("kVK_ANSI_E", 0x0E, 0x0007, 0x0008, NONE),
        row("kVK_ANSI_R", 0x0F, 0x0007, 0x0015, NONE),
        row("kVK_ANSI_Y", 0x10, 0x0007, 0x001C, NONE),
        row("kVK_ANSI_T", 0x11, 0x0007, 0x0017, NONE),
        row("kVK_ANSI_1", 0x12, 0x0007, 0x001E, NONE),
        row("kVK_ANSI_2", 0x13, 0x0007, 0x001F, NONE),
        row("kVK_ANSI_3", 0x14, 0x0007, 0x0020, NONE),
        row("kVK_ANSI_4", 0x15, 0x0007, 0x0021, NONE),
        row("kVK_ANSI_6", 0x16, 0x0007, 0x0023, NONE),
        row("kVK_ANSI_5", 0x17, 0x0007, 0x0022, NONE),
        row("kVK_ANSI_Equal", 0x18, 0x0007, 0x002E, NONE),
        row("kVK_ANSI_9", 0x19, 0x0007, 0x0026, NONE),
        row("kVK_ANSI_7", 0x1A, 0x0007, 0x0024, NONE),
        row("kVK_ANSI_Minus", 0x1B, 0x0007, 0x002D, NONE),
        row("kVK_ANSI_8", 0x1C, 0x0007, 0x0025, NONE),
        row("kVK_ANSI_0", 0x1D, 0x0007, 0x0027, NONE),
        row("kVK_ANSI_RightBracket", 0x1E, 0x0007, 0x0030, NONE),
        row("kVK_ANSI_O", 0x1F, 0x0007, 0x0012, NONE),
        row("kVK_ANSI_U", 0x20, 0x0007, 0x0018, NONE),
        row("kVK_ANSI_LeftBracket", 0x21, 0x0007, 0x002F, NONE),
        row("kVK_ANSI_I", 0x22, 0x0007, 0x000C, NONE),
        row("kVK_ANSI_P", 0x23, 0x0007, 0x0013, NONE),
        row("kVK_Return", 0x24, 0x0007, 0x0028, NONE),
        row("kVK_ANSI_L", 0x25, 0x0007, 0x000F, NONE),
        row("kVK_ANSI_J", 0x26, 0x0007, 0x000D, NONE),
        row("kVK_ANSI_Quote", 0x27, 0x0007, 0x0034, NONE),
        row("kVK_ANSI_K", 0x28, 0x0007, 0x000E, NONE),
        row("kVK_ANSI_Semicolon", 0x29, 0x0007, 0x0033, NONE),
        row("kVK_ANSI_Backslash", 0x2A, 0x0007, 0x0031, NONE),
        row("kVK_ANSI_Comma", 0x2B, 0x0007, 0x0036, NONE),
        row("kVK_ANSI_Slash", 0x2C, 0x0007, 0x0038, NONE),
        row("kVK_ANSI_N", 0x2D, 0x0007, 0x0011, NONE),
        row("kVK_ANSI_M", 0x2E, 0x0007, 0x0010, NONE),
        row("kVK_ANSI_Period", 0x2F, 0x0007, 0x0037, NONE),
        row("kVK_Tab", 0x30, 0x0007, 0x002B, NONE),
        row("kVK_Space", 0x31, 0x0007, 0x002C, NONE),
        row("kVK_ANSI_Grave", 0x32, 0x0007, 0x0035, NONE),
        row("kVK_Delete", 0x33, 0x0007, 0x002A, NONE),
        row("kVK_Escape", 0x35, 0x0007, 0x0029, NONE),
        row("kVK_RightCommand", 0x36, 0x0007, 0x00E7, NONE),
        row("kVK_Command", 0x37, 0x0007, 0x00E3, NONE),
        row("kVK_Shift", 0x38, 0x0007, 0x00E1, NONE),
        row("kVK_CapsLock", 0x39, 0x0007, 0x0039, NONE),
        row("kVK_Option", 0x3A, 0x0007, 0x00E2, NONE),
        row("kVK_Control", 0x3B, 0x0007, 0x00E0, NONE),
        row("kVK_RightShift", 0x3C, 0x0007, 0x00E5, NONE),
        row("kVK_RightOption", 0x3D, 0x0007, 0x00E6, NONE),
        row("kVK_RightControl", 0x3E, 0x0007, 0x00E4, NONE),
        row("kVK_Function", 0x3F, 0xFF01, 0x0001, NONE),
        row("kVK_F17", 0x40, 0x0007, 0x006C, FN),
        row("kVK_ANSI_KeypadDecimal", 0x41, 0x0007, 0x0063, NUMPAD),
        row("kVK_ANSI_KeypadMultiply", 0x43, 0x0007, 0x0055, NUMPAD),
        row("kVK_ANSI_KeypadPlus", 0x45, 0x0007, 0x0057, NUMPAD),
        row("kVK_ANSI_KeypadClear", 0x47, 0x0007, 0x0053, NUMPAD),
        row("kVK_VolumeUp", 0x48, 0x0007, 0x0080, NONE),
        row("kVK_VolumeDown", 0x49, 0x0007, 0x0081, NONE),
        row("kVK_Mute", 0x4A, 0x0007, 0x007F, NONE),
        row("kVK_ANSI_KeypadDivide", 0x4B, 0x0007, 0x0054, NUMPAD),
        row("kVK_ANSI_KeypadEnter", 0x4C, 0x0007, 0x0058, NUMPAD),
        row("kVK_ANSI_KeypadMinus", 0x4E, 0x0007, 0x0056, NUMPAD),
        row("kVK_F18", 0x4F, 0x0007, 0x006D, FN),
        row("kVK_F19", 0x50, 0x0007, 0x006E, FN),
        row("kVK_ANSI_KeypadEquals", 0x51, 0x0007, 0x0067, NUMPAD),
        row("kVK_ANSI_Keypad0", 0x52, 0x0007, 0x0062, NUMPAD),
        row("kVK_ANSI_Keypad1", 0x53, 0x0007, 0x0059, NUMPAD),
        row("kVK_ANSI_Keypad2", 0x54, 0x0007, 0x005A, NUMPAD),
        row("kVK_ANSI_Keypad3", 0x55, 0x0007, 0x005B, NUMPAD),
        row("kVK_ANSI_Keypad4", 0x56, 0x0007, 0x005C, NUMPAD),
        row("kVK_ANSI_Keypad5", 0x57, 0x0007, 0x005D, NUMPAD),
        row("kVK_ANSI_Keypad6", 0x58, 0x0007, 0x005E, NUMPAD),
        row("kVK_ANSI_Keypad7", 0x59, 0x0007, 0x005F, NUMPAD),
        row("kVK_F20", 0x5A, 0x0007, 0x006F, FN),
        row("kVK_ANSI_Keypad8", 0x5B, 0x0007, 0x0060, NUMPAD),
        row("kVK_ANSI_Keypad9", 0x5C, 0x0007, 0x0061, NUMPAD),
        row("kVK_JIS_Yen", 0x5D, 0x0007, 0x0089, NONE),
        row("kVK_JIS_Underscore", 0x5E, 0x0007, 0x0087, NONE),
        row("kVK_JIS_KeypadComma", 0x5F, 0x0007, 0x0085, NUMPAD),
        row("kVK_F5", 0x60, 0x0007, 0x003E, FN),
        row("kVK_F6", 0x61, 0x0007, 0x003F, FN),
        row("kVK_F7", 0x62, 0x0007, 0x0040, FN),
        row("kVK_F3", 0x63, 0x0007, 0x003C, FN),
        row("kVK_F8", 0x64, 0x0007, 0x0041, FN),
        row("kVK_F9", 0x65, 0x0007, 0x0042, FN),
        row("kVK_JIS_Eisu", 0x66, 0x0007, 0x0091, NONE),
        row("kVK_F11", 0x67, 0x0007, 0x0044, FN),
        row("kVK_JIS_Kana", 0x68, 0x0007, 0x0090, NONE),
        row("kVK_F13", 0x69, 0x0007, 0x0068, FN),
        row("kVK_F16", 0x6A, 0x0007, 0x006B, FN),
        row("kVK_F14", 0x6B, 0x0007, 0x0069, FN),
        row("kVK_F10", 0x6D, 0x0007, 0x0043, FN),
        row("kVK_ContextualMenu", 0x6E, 0x0007, 0x0065, NONE),
        row("kVK_F12", 0x6F, 0x0007, 0x0045, FN),
        row("kVK_F15", 0x71, 0x0007, 0x006A, FN),
        row("kVK_Help", 0x72, 0x0007, 0x0049, FN),
        row("kVK_Home", 0x73, 0x0007, 0x004A, FN),
        row("kVK_PageUp", 0x74, 0x0007, 0x004B, FN),
        row("kVK_ForwardDelete", 0x75, 0x0007, 0x004C, FN),
        row("kVK_F4", 0x76, 0x0007, 0x003D, FN),
        row("kVK_End", 0x77, 0x0007, 0x004D, FN),
        row("kVK_F2", 0x78, 0x0007, 0x003B, FN),
        row("kVK_PageDown", 0x79, 0x0007, 0x004E, FN),
        row("kVK_F1", 0x7A, 0x0007, 0x003A, FN),
        row("kVK_LeftArrow", 0x7B, 0x0007, 0x0050, FN_NUMPAD),
        row("kVK_RightArrow", 0x7C, 0x0007, 0x004F, FN_NUMPAD),
        row("kVK_DownArrow", 0x7D, 0x0007, 0x0051, FN_NUMPAD),
        row("kVK_UpArrow", 0x7E, 0x0007, 0x0052, FN_NUMPAD),
    ];

    /// Inbound-only aliases (R25 item 2): never produced by [`forward`].
    pub const ALIASES: [(KeyCode, u16); 4] = [
        // Keyboard Non-US # and ~.
        (
            KeyCode::new(super::PAGE_KEYBOARD, 0x0032),
            vk::ANSI_BACKSLASH,
        ),
        // Keyboard Help.
        (KeyCode::new(super::PAGE_KEYBOARD, 0x0075), vk::HELP),
        // Keyboard Return.
        (KeyCode::new(super::PAGE_KEYBOARD, 0x009E), vk::RETURN),
        // Keyboard Locking Caps Lock.
        (KeyCode::new(super::PAGE_KEYBOARD, 0x0082), vk::CAPS_LOCK),
    ];

    /// Index into [`KEYS`] per virtual key code below 128; `u8::MAX` for codes
    /// without a named constant.
    const BY_VK: [u8; 128] = {
        let mut index = [u8::MAX; 128];
        let mut i = 0;
        while i < KEY_COUNT {
            index[KEYS[i].vk as usize] = i as u8;
            i += 1;
        }
        index
    };

    /// The Appendix A row of a virtual key code; `None` for codes without a
    /// named constant (R25 item 3), such as 0x34, 0x42 or anything ≥ 0x7F.
    pub fn key(vk: u16) -> Option<&'static MacKey> {
        let slot = *BY_VK.get(usize::from(vk))?;
        KEYS.get(usize::from(slot))
    }

    /// The Appendix A row for a constant's name.
    pub fn by_name(name: &str) -> Option<&'static MacKey> {
        KEYS.iter().find(|k| k.name == name)
    }

    /// macOS virtual key → `KeyCode`: total over the named constants and
    /// injective (R25 item 1). Unnamed codes are unmapped: the source
    /// suppresses them while sending, does not forward them and counts them
    /// (R25 item 3).
    pub fn forward(vk: u16) -> Option<KeyCode> {
        key(vk).map(|k| k.code)
    }

    /// `KeyCode` → macOS virtual key: the inverse of [`forward`] plus the
    /// inbound-only [`ALIASES`] (R25 item 2). A code not found here is
    /// rejected by validation (R25 item 4, R28 item 7).
    pub fn reverse(code: KeyCode) -> Option<u16> {
        KEYS.iter()
            .find(|k| k.code == code)
            .map(|k| k.vk)
            .or_else(|| ALIASES.iter().find(|(c, _)| *c == code).map(|(_, v)| *v))
    }

    /// The key-intrinsic flags of a virtual key, 0 for unmapped codes (R23).
    pub fn intrinsic_flags(vk: u16) -> u64 {
        key(vk).map_or(0, |k| k.intrinsic.flags())
    }

    /// Diagnostics of R23: whether a captured key event's intrinsic bits
    /// differ from the table. With Fn held the Fn bit says nothing about the
    /// key, so only the NumericPad bit is compared. `None` for unmapped keys.
    pub fn intrinsic_mismatch(vk: u16, captured: u64, fn_held: bool) -> Option<bool> {
        let row = key(vk)?;
        let mask = if fn_held {
            flags::NUMERIC_PAD
        } else {
            flags::NUMERIC_PAD | flags::SECONDARY_FN
        };
        Some(captured & mask != row.intrinsic.flags() & mask)
    }

    /// The device-independent and device-dependent bits of one modifier
    /// side (R20). Fn has no device-dependent bit.
    pub fn modifier_flags(modifier: Modifier) -> (u64, u64) {
        match modifier {
            Modifier::LeftControl => (flags::CONTROL, flags::DEVICE_LEFT_CONTROL),
            Modifier::RightControl => (flags::CONTROL, flags::DEVICE_RIGHT_CONTROL),
            Modifier::LeftShift => (flags::SHIFT, flags::DEVICE_LEFT_SHIFT),
            Modifier::RightShift => (flags::SHIFT, flags::DEVICE_RIGHT_SHIFT),
            Modifier::LeftAlt => (flags::ALTERNATE, flags::DEVICE_LEFT_ALTERNATE),
            Modifier::RightAlt => (flags::ALTERNATE, flags::DEVICE_RIGHT_ALTERNATE),
            Modifier::LeftGui => (flags::COMMAND, flags::DEVICE_LEFT_COMMAND),
            Modifier::RightGui => (flags::COMMAND, flags::DEVICE_RIGHT_COMMAND),
            Modifier::Fn => (flags::SECONDARY_FN, 0),
        }
    }

    /// The flags for a held-modifier set: both bits of every held side (R20).
    pub fn modifiers_to_flags(mods: Modifiers) -> u64 {
        mods.iter().fold(0, |bits, m| {
            let (independent, dependent) = modifier_flags(m);
            bits | independent | dependent
        })
    }

    /// The flags of an injected event, computed by the target and never
    /// copied from the source (R22): the bits of every modifier in the
    /// target's injected-held set, AlphaShift when the target's Caps Lock is
    /// on, and for key events the key's intrinsic bits. NonCoalesced and Help
    /// are never set.
    pub fn injected_flags(held: Modifiers, caps: bool, key_vk: Option<u16>) -> u64 {
        let mut bits = modifiers_to_flags(held);
        if caps {
            bits |= flags::ALPHA_SHIFT;
        }
        if let Some(vk) = key_vk {
            bits |= intrinsic_flags(vk);
        }
        bits & !(flags::NON_COALESCED | flags::HELP)
    }

    /// What a captured flags-changed event means (R21).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum FlagsChange {
        /// A modifier side went down or up; `mods` is the state after it.
        Modifier {
            modifier: Modifier,
            code: KeyCode,
            down: bool,
            mods: Modifiers,
        },
        /// Caps Lock changed state; it travels as a `Lock` event.
        Lock(Locks),
    }

    /// Decodes a captured flags-changed event from the changed key's virtual
    /// code and the event flags (R21). A side with a device-dependent bit is
    /// down when that bit is set. An event without any device-dependent bit
    /// (some synthetic or third-party sources) toggles relative to `held`,
    /// but only while the modifier's device-independent bit is set: with it
    /// clear no side of that modifier can be down, so the change is an up.
    /// That is also how hardware reports the last held modifier going up (no
    /// modifier bits at all), so a `held` set that missed the down cannot
    /// turn that up into a phantom down. Fn follows SecondaryFn; Caps Lock
    /// becomes a `Lock`. `None` for a key that is neither a modifier nor
    /// Caps Lock.
    pub fn decode_flags_changed(vk: u16, event_flags: u64, held: Modifiers) -> Option<FlagsChange> {
        if vk == vk::CAPS_LOCK {
            return Some(FlagsChange::Lock(Locks {
                caps: event_flags & flags::ALPHA_SHIFT != 0,
            }));
        }
        let code = forward(vk)?;
        let modifier = Modifier::from_key_code(code)?;
        let down = match modifier_flags(modifier) {
            (independent, 0) => event_flags & independent != 0,
            (independent, _) if event_flags & flags::DEVICE_MODIFIERS == 0 => {
                event_flags & independent != 0 && !held.contains(modifier)
            }
            (_, dependent) => event_flags & dependent != 0,
        };
        Some(FlagsChange::Modifier {
            modifier,
            code,
            down,
            mods: held.after(modifier, down),
        })
    }

    /// `kKeyboardANSI` ('ANSI') from `HIToolbox/Keyboards.h`.
    pub const LAYOUT_ANSI: u32 = u32::from_be_bytes(*b"ANSI");
    /// `kKeyboardISO` ('ISO ').
    pub const LAYOUT_ISO: u32 = u32::from_be_bytes(*b"ISO ");
    /// `kKeyboardJIS` ('JIS ').
    pub const LAYOUT_JIS: u32 = u32::from_be_bytes(*b"JIS ");

    /// The layout class for a `KBGetLayoutType` answer (R27).
    pub fn layout_class(ostype: u32) -> LayoutClass {
        match ostype {
            LAYOUT_ANSI => LayoutClass::Ansi,
            LAYOUT_ISO => LayoutClass::Iso,
            LAYOUT_JIS => LayoutClass::Jis,
            _ => LayoutClass::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::macos::{self, FlagsChange, KEY_COUNT, KEYS, flags, vk};
    use super::*;
    use crate::event::{LayoutClass, Locks, Modifiers};
    use std::collections::BTreeSet;

    /// Appendix A of the specification, read from the repository copy so the
    /// table and the document cannot drift apart (R25 item 5).
    const SPEC: &str = include_str!("../../../../../docs/DESK_INPUT_SPEC.md");

    /// (name, vk, page, usage, intrinsic Fn, intrinsic NumPad) per row.
    fn appendix_a() -> Vec<(String, u16, u16, u16, bool, bool)> {
        let hex = |s: &str| u16::from_str_radix(s.trim_start_matches("0x"), 16).unwrap();
        SPEC.lines()
            .filter(|line| line.starts_with("| `kVK_"))
            .map(|line| {
                let cells: Vec<&str> = line
                    .trim_matches('|')
                    .split('|')
                    .map(|c| c.trim().trim_matches('`'))
                    .collect();
                let (page, usage) = cells[2].split_once(':').unwrap();
                (
                    cells[0].to_string(),
                    hex(cells[1]),
                    hex(page),
                    hex(usage),
                    cells[4].contains("Fn"),
                    cells[4].contains("NumPad"),
                )
            })
            .collect()
    }

    /// R139 item 1: all 120 `Events.h` names are present and the count
    /// matches Appendix A row for row.
    #[test]
    fn keymap_forward_is_total_over_events_h() {
        let rows = appendix_a();
        assert_eq!(rows.len(), KEY_COUNT);
        assert_eq!(KEYS.len(), KEY_COUNT);
        for (row, key) in rows.iter().zip(KEYS.iter()) {
            assert_eq!(row.0, key.name);
            assert_eq!(row.1, key.vk, "{}", key.name);
            assert_eq!(
                (row.2, row.3),
                (key.code.page, key.code.usage),
                "{}",
                key.name
            );
            assert_eq!(
                (row.4, row.5),
                (key.intrinsic.function, key.intrinsic.numeric_pad),
                "{}",
                key.name
            );
        }
        let names: BTreeSet<_> = KEYS.iter().map(|k| k.name).collect();
        assert_eq!(names.len(), KEY_COUNT);
        for key in &KEYS {
            assert!(key.name.starts_with("kVK_"));
            assert_eq!(macos::forward(key.vk), Some(key.code), "{}", key.name);
            assert_eq!(macos::by_name(key.name), Some(key));
        }
        assert!(KEYS.windows(2).all(|w| w[0].vk < w[1].vk), "ordered by vk");
    }

    /// R139 item 2.
    #[test]
    fn keymap_forward_is_injective() {
        let codes: BTreeSet<_> = KEYS.iter().map(|k| k.code).collect();
        assert_eq!(codes.len(), KEY_COUNT);
    }

    /// R139 item 2, R26: the Mac-to-Mac round trip is the identity.
    #[test]
    fn keymap_round_trip_identity() {
        for v in 0..=u16::from(u8::MAX) {
            if let Some(code) = macos::forward(v) {
                assert_eq!(macos::reverse(code), Some(v), "vk {v:#04x}");
            }
        }
    }

    /// R139 item 3.
    #[test]
    fn keymap_aliases_map_inbound_only() {
        let expect = [
            (0x0032, vk::ANSI_BACKSLASH, "kVK_ANSI_Backslash"),
            (0x0075, vk::HELP, "kVK_Help"),
            (0x009E, vk::RETURN, "kVK_Return"),
            (0x0082, vk::CAPS_LOCK, "kVK_CapsLock"),
        ];
        for (usage, v, name) in expect {
            let code = KeyCode::new(PAGE_KEYBOARD, usage);
            assert_eq!(macos::reverse(code), Some(v));
            assert_eq!(macos::by_name(name).map(|k| k.vk), Some(v));
            assert!(
                KEYS.iter().all(|k| k.code != code),
                "{usage:#x} is forward-produced"
            );
            assert_ne!(macos::forward(v), Some(code));
        }
        assert_eq!(macos::ALIASES.len(), 4);
    }

    /// R139 item 4 (the validation half is in `validate::tests`).
    #[test]
    fn keymap_unmapped_codes() {
        for v in [
            0x34,
            0x42,
            0x44,
            0x46,
            0x4D,
            0x6C,
            0x70,
            0x7F,
            0x80,
            0xFF,
            0x1000,
            u16::MAX,
        ] {
            assert_eq!(macos::forward(v), None, "vk {v:#x}");
            assert_eq!(macos::key(v), None);
            assert_eq!(macos::intrinsic_flags(v), 0);
        }
        let named = (0..0x80u16)
            .filter(|v| macos::forward(*v).is_some())
            .count();
        assert_eq!(named, KEY_COUNT);
        assert_eq!(macos::reverse(KeyCode::new(PAGE_KEYBOARD, 0x0001)), None);
        assert_eq!(macos::reverse(KeyCode::new(PAGE_CONSUMER, 0x00E9)), None);
        assert_eq!(macos::reverse(KeyCode::new(PAGE_MUSTER, 0x0002)), None);
        assert_eq!(macos::reverse(FN), Some(vk::FUNCTION));
    }

    /// R139 item 5, R23.
    #[test]
    fn intrinsic_flags_table() {
        let fn_numpad = flags::SECONDARY_FN | flags::NUMERIC_PAD;
        for name in [
            "kVK_LeftArrow",
            "kVK_RightArrow",
            "kVK_DownArrow",
            "kVK_UpArrow",
        ] {
            assert_eq!(
                macos::by_name(name).unwrap().intrinsic.flags(),
                fn_numpad,
                "{name}"
            );
        }
        let function_keys = (1..=20).map(|n| format!("kVK_F{n}"));
        let navigation = [
            "kVK_Help",
            "kVK_ForwardDelete",
            "kVK_Home",
            "kVK_End",
            "kVK_PageUp",
            "kVK_PageDown",
        ];
        for name in function_keys.chain(navigation.iter().map(|s| s.to_string())) {
            let key = macos::by_name(&name).unwrap();
            assert_eq!(key.intrinsic.flags(), flags::SECONDARY_FN, "{name}");
        }
        let keypad: Vec<_> = KEYS.iter().filter(|k| k.name.contains("Keypad")).collect();
        assert_eq!(keypad.len(), 19);
        for key in keypad {
            assert_eq!(key.intrinsic.flags(), flags::NUMERIC_PAD, "{}", key.name);
        }
        for letter in 'A'..='Z' {
            let key = macos::by_name(&format!("kVK_ANSI_{letter}")).unwrap();
            assert_eq!(key.intrinsic.flags(), 0, "{letter}");
        }
        // Fn held: the Fn bit says nothing about the key itself.
        let a = macos::by_name("kVK_ANSI_A").unwrap().vk;
        assert_eq!(
            macos::intrinsic_mismatch(a, flags::SECONDARY_FN, true),
            Some(false)
        );
        assert_eq!(
            macos::intrinsic_mismatch(a, flags::SECONDARY_FN, false),
            Some(true)
        );
        let up = macos::by_name("kVK_UpArrow").unwrap().vk;
        assert_eq!(macos::intrinsic_mismatch(up, fn_numpad, false), Some(false));
        assert_eq!(
            macos::intrinsic_mismatch(up, flags::SECONDARY_FN, false),
            Some(true)
        );
        assert_eq!(macos::intrinsic_mismatch(0x34, 0, false), None);
    }

    /// R139 item 6, R20, R22.
    #[test]
    fn modifier_flags_compose() {
        for bits in 0..=Modifiers::MASK {
            let mods = Modifiers::from_bits(bits).unwrap();
            let got = macos::modifiers_to_flags(mods);
            for m in Modifier::ALL {
                let (independent, dependent) = macos::modifier_flags(m);
                if mods.contains(m) {
                    assert_eq!(got & (independent | dependent), independent | dependent);
                } else if dependent != 0 {
                    assert_eq!(got & dependent, 0);
                }
            }
            assert_eq!(got & flags::SHIFT != 0, mods.shift());
            assert_eq!(got & flags::CONTROL != 0, mods.control());
            assert_eq!(got & flags::ALTERNATE != 0, mods.option());
            assert_eq!(got & flags::COMMAND != 0, mods.command());
            assert_eq!(got & flags::SECONDARY_FN != 0, mods.function());
            assert_eq!(got & flags::ALPHA_SHIFT, 0);
            let with_caps = macos::injected_flags(mods, true, None);
            assert_eq!(with_caps, got | flags::ALPHA_SHIFT);
            assert_eq!(with_caps & (flags::NON_COALESCED | flags::HELP), 0);
        }
        // The exact R20 bits of each side.
        let side = |m| macos::modifiers_to_flags(Modifiers::EMPTY.with(m));
        assert_eq!(side(Modifier::LeftControl), 0x0004_0001);
        assert_eq!(side(Modifier::RightControl), 0x0004_2000);
        assert_eq!(side(Modifier::LeftShift), 0x0002_0002);
        assert_eq!(side(Modifier::RightShift), 0x0002_0004);
        assert_eq!(side(Modifier::LeftAlt), 0x0008_0020);
        assert_eq!(side(Modifier::RightAlt), 0x0008_0040);
        assert_eq!(side(Modifier::LeftGui), 0x0010_0008);
        assert_eq!(side(Modifier::RightGui), 0x0010_0010);
        assert_eq!(side(Modifier::Fn), 0x0080_0000);
        // Key events add the intrinsic bits.
        let up = macos::by_name("kVK_UpArrow").unwrap().vk;
        assert_eq!(
            macos::injected_flags(Modifiers::EMPTY, false, Some(up)),
            flags::SECONDARY_FN | flags::NUMERIC_PAD
        );
    }

    /// R139 item 7, R21.
    #[test]
    fn flags_changed_decoding() {
        let held = Modifiers::EMPTY;
        // Side detection with device-dependent bits.
        let left_down =
            macos::decode_flags_changed(vk::SHIFT, flags::SHIFT | flags::DEVICE_LEFT_SHIFT, held);
        let Some(FlagsChange::Modifier {
            modifier,
            down,
            mods,
            code,
        }) = left_down
        else {
            panic!("{left_down:?}")
        };
        assert_eq!(
            (modifier, down, code),
            (Modifier::LeftShift, true, Modifier::LeftShift.key_code())
        );
        let both = flags::SHIFT | flags::DEVICE_LEFT_SHIFT | flags::DEVICE_RIGHT_SHIFT;
        let right_down = macos::decode_flags_changed(vk::RIGHT_SHIFT, both, mods);
        let Some(FlagsChange::Modifier {
            modifier,
            down,
            mods,
            ..
        }) = right_down
        else {
            panic!("{right_down:?}")
        };
        assert_eq!((modifier, down), (Modifier::RightShift, true));
        assert!(mods.contains(Modifier::LeftShift) && mods.contains(Modifier::RightShift));
        // Releasing the left one while the right stays down.
        let left_up =
            macos::decode_flags_changed(vk::SHIFT, flags::SHIFT | flags::DEVICE_RIGHT_SHIFT, mods);
        let Some(FlagsChange::Modifier {
            modifier,
            down,
            mods,
            ..
        }) = left_up
        else {
            panic!("{left_up:?}")
        };
        assert_eq!((modifier, down), (Modifier::LeftShift, false));
        assert_eq!(mods, Modifiers::EMPTY.with(Modifier::RightShift));
        // Right-hand Control has its own bit.
        let rctl = macos::decode_flags_changed(
            vk::RIGHT_CONTROL,
            flags::CONTROL | flags::DEVICE_RIGHT_CONTROL,
            held,
        );
        assert!(matches!(
            rctl,
            Some(FlagsChange::Modifier {
                modifier: Modifier::RightControl,
                down: true,
                ..
            })
        ));

        // No device-dependent bits at all: toggle relative to the held set.
        let synthetic = macos::decode_flags_changed(vk::COMMAND, flags::COMMAND, held);
        let Some(FlagsChange::Modifier {
            modifier,
            down,
            mods,
            ..
        }) = synthetic
        else {
            panic!("{synthetic:?}")
        };
        assert_eq!((modifier, down), (Modifier::LeftGui, true));
        let again = macos::decode_flags_changed(vk::COMMAND, flags::COMMAND, mods);
        assert!(matches!(
            again,
            Some(FlagsChange::Modifier { down: false, .. })
        ));
        // The last modifier released by hardware carries no bits either.
        let last_up =
            macos::decode_flags_changed(vk::OPTION, 0, Modifiers::EMPTY.with(Modifier::LeftAlt));
        assert!(matches!(
            last_up,
            Some(FlagsChange::Modifier {
                modifier: Modifier::LeftAlt,
                down: false,
                ..
            })
        ));
        // Out of sync: the held set missed the down. With the modifier's
        // device-independent bit clear it is still an up, never a toggle
        // into a phantom down.
        for flags_word in [0, flags::NON_COALESCED, flags::COMMAND] {
            let missed = macos::decode_flags_changed(vk::SHIFT, flags_word, held);
            assert_eq!(
                missed,
                Some(FlagsChange::Modifier {
                    modifier: Modifier::LeftShift,
                    code: Modifier::LeftShift.key_code(),
                    down: false,
                    mods: Modifiers::EMPTY,
                }),
                "{flags_word:#x}"
            );
        }
        // The toggle needs the independent bit: the other side held, this
        // side's down from a source without device bits.
        let other_side = macos::decode_flags_changed(
            vk::SHIFT,
            flags::SHIFT,
            Modifiers::EMPTY.with(Modifier::RightShift),
        );
        assert!(matches!(
            other_side,
            Some(FlagsChange::Modifier {
                modifier: Modifier::LeftShift,
                down: true,
                ..
            })
        ));

        // Fn follows SecondaryFn set or clear.
        let fn_down = macos::decode_flags_changed(vk::FUNCTION, flags::SECONDARY_FN, held);
        assert!(
            matches!(fn_down, Some(FlagsChange::Modifier { modifier: Modifier::Fn, down: true, code, .. }) if code == FN)
        );
        let fn_up =
            macos::decode_flags_changed(vk::FUNCTION, 0, Modifiers::EMPTY.with(Modifier::Fn));
        assert!(matches!(
            fn_up,
            Some(FlagsChange::Modifier {
                modifier: Modifier::Fn,
                down: false,
                ..
            })
        ));

        // Caps Lock is a lock.
        assert_eq!(
            macos::decode_flags_changed(vk::CAPS_LOCK, flags::ALPHA_SHIFT, held),
            Some(FlagsChange::Lock(Locks { caps: true }))
        );
        assert_eq!(
            macos::decode_flags_changed(vk::CAPS_LOCK, 0, held),
            Some(FlagsChange::Lock(Locks { caps: false }))
        );
        // Anything else is not a flags change the model knows.
        assert_eq!(
            macos::decode_flags_changed(vk::ANSI_X, flags::SHIFT, held),
            None
        );
        assert_eq!(macos::decode_flags_changed(0x34, flags::SHIFT, held), None);
    }

    #[test]
    fn named_virtual_keys_match_the_table() {
        let named = [
            ("kVK_ANSI_X", vk::ANSI_X),
            ("kVK_ANSI_Backslash", vk::ANSI_BACKSLASH),
            ("kVK_Return", vk::RETURN),
            ("kVK_Escape", vk::ESCAPE),
            ("kVK_RightCommand", vk::RIGHT_COMMAND),
            ("kVK_Command", vk::COMMAND),
            ("kVK_Shift", vk::SHIFT),
            ("kVK_CapsLock", vk::CAPS_LOCK),
            ("kVK_Option", vk::OPTION),
            ("kVK_Control", vk::CONTROL),
            ("kVK_RightShift", vk::RIGHT_SHIFT),
            ("kVK_RightOption", vk::RIGHT_OPTION),
            ("kVK_RightControl", vk::RIGHT_CONTROL),
            ("kVK_Function", vk::FUNCTION),
            ("kVK_Help", vk::HELP),
        ];
        for (name, v) in named {
            assert_eq!(macos::by_name(name).map(|k| k.vk), Some(v), "{name}");
        }
        assert_eq!(macos::forward(vk::CAPS_LOCK), Some(CAPS_LOCK));
        // The modifier keys of R18 are exactly the table's modifier rows.
        let modifiers: Vec<_> = KEYS
            .iter()
            .filter(|k| is_modifier(k.code))
            .map(|k| k.vk)
            .collect();
        assert_eq!(modifiers.len(), 9);
        assert!(!is_modifier(CAPS_LOCK));
    }

    #[test]
    fn layout_classes_from_ostype() {
        assert_eq!(macos::layout_class(0x414E_5349), LayoutClass::Ansi);
        assert_eq!(macos::layout_class(0x4953_4F20), LayoutClass::Iso);
        assert_eq!(macos::layout_class(0x4A49_5320), LayoutClass::Jis);
        assert_eq!(
            macos::layout_class(u32::from_be_bytes(*b"????")),
            LayoutClass::Unknown
        );
        assert_eq!(macos::layout_class(0), LayoutClass::Unknown);
    }
}
