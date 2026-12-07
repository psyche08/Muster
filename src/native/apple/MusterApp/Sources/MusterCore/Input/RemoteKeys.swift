import Foundation

/// Translation of macOS key events, and of an iOS hardware keyboard's keys,
/// into the key transitions a Remote session carries: Windows virtual-key
/// codes and the GameStream modifier mask.
public enum RemoteKeys {
    /// Device-independent modifier bits, shared by `NSEvent.ModifierFlags` and `CGEventFlags`.
    public static let shift: UInt = 1 << 17
    public static let control: UInt = 1 << 18
    public static let option: UInt = 1 << 19
    public static let command: UInt = 1 << 20

    /// Shown wherever capture is active, so the way out is always on screen.
    public static let releaseChordLabel = "⌃⌥⇧X"

    /// Control+Option+Shift+X, and nothing else, releases captured input.
    public static func isReleaseChord(keyCode: UInt16, flags: UInt) -> Bool {
        keyCode == 7 && flags & (shift | control | option | command) == shift | control | option
    }

    /// Command+Option+Escape stays with the viewer's own Mac: Force Quit must
    /// keep working while input is captured.
    public static func isForceQuit(keyCode: UInt16, flags: UInt) -> Bool {
        keyCode == 53 && flags & (shift | control | option | command) == command | option
    }

    /// The GameStream modifier mask: 1 Shift, 2 Control, 4 Alt/Option, 8 Meta/Command.
    public static func modifiers(flags: UInt) -> UInt32 {
        (flags & shift != 0 ? 1 : 0) | (flags & control != 0 ? 2 : 0)
            | (flags & option != 0 ? 4 : 0) | (flags & command != 0 ? 8 : 0)
    }

    /// The flag a modifier key sets while held; nil for a key that is not a held modifier.
    public static func modifierFlag(keyCode: UInt16) -> UInt? {
        switch keyCode {
        case 56, 60: return shift
        case 59, 62: return control
        case 58, 61: return option
        case 54, 55: return command
        default: return nil
        }
    }

    /// Windows virtual-key code for a macOS virtual key code; nil for keys with
    /// no counterpart (Fn, media keys).
    public static func virtualKey(macKeyCode: UInt16) -> UInt32? { table[macKeyCode] }

    /// Windows virtual-key code for a USB HID keyboard usage, which is what
    /// iOS reports for a hardware keyboard (`UIKey.keyCode`); nil for keys
    /// with no counterpart.
    public static func virtualKey(hidUsage usage: Int) -> UInt32? {
        switch usage {
        case 0x04...0x1D: return UInt32(0x41 + usage - 0x04) // A–Z
        case 0x1E...0x26: return UInt32(0x31 + usage - 0x1E) // 1–9
        case 0x27: return 0x30
        case 0x3A...0x45: return UInt32(0x70 + usage - 0x3A) // F1–F12
        case 0x59...0x61: return UInt32(0x61 + usage - 0x59) // keypad 1–9
        case 0x68...0x73: return UInt32(0x7C + usage - 0x68) // F13–F24
        default: return hidTable[usage]
        }
    }

    /// The modifier mask while `held` (virtual keys) are down.
    public static func modifiers(held: Set<UInt32>) -> UInt32 {
        held.reduce(0) { mask, key in
            switch key {
            case 0xA0, 0xA1: mask | 1
            case 0xA2, 0xA3: mask | 2
            case 0xA4, 0xA5: mask | 4
            case 0x5B, 0x5C: mask | 8
            default: mask
            }
        }
    }

    private static let hidTable: [Int: UInt32] = [
        // Editing and whitespace
        0x28: 0x0D, 0x29: 0x1B, 0x2A: 0x08, 0x2B: 0x09, 0x2C: 0x20, 0x49: 0x2D, 0x4C: 0x2E,
        // Punctuation, US positions; 0x64 is the ISO key beside left Shift.
        0x2D: 0xBD, 0x2E: 0xBB, 0x2F: 0xDB, 0x30: 0xDD, 0x31: 0xDC, 0x32: 0xDC, 0x33: 0xBA,
        0x34: 0xDE, 0x35: 0xC0, 0x36: 0xBC, 0x37: 0xBE, 0x38: 0xBF, 0x64: 0xE2,
        // Locks, system keys and the application (menu) key
        0x39: 0x14, 0x46: 0x2C, 0x47: 0x91, 0x48: 0x13, 0x53: 0x90, 0x65: 0x5D,
        // Navigation
        0x4A: 0x24, 0x4B: 0x21, 0x4D: 0x23, 0x4E: 0x22, 0x4F: 0x27, 0x50: 0x25, 0x51: 0x28, 0x52: 0x26,
        // Keypad operators, Enter and decimal point
        0x54: 0x6F, 0x55: 0x6A, 0x56: 0x6D, 0x57: 0x6B, 0x58: 0x0D, 0x62: 0x60, 0x63: 0x6E,
        // Modifiers: GUI (Command) is the Windows/Meta key, Option is Alt.
        0xE0: 0xA2, 0xE1: 0xA0, 0xE2: 0xA4, 0xE3: 0x5B, 0xE4: 0xA3, 0xE5: 0xA1, 0xE6: 0xA5, 0xE7: 0x5C,
    ]

    private static let table: [UInt16: UInt32] = [
        // Letters
        0: 0x41, 11: 0x42, 8: 0x43, 2: 0x44, 14: 0x45, 3: 0x46, 5: 0x47, 4: 0x48, 34: 0x49,
        38: 0x4A, 40: 0x4B, 37: 0x4C, 46: 0x4D, 45: 0x4E, 31: 0x4F, 35: 0x50, 12: 0x51,
        15: 0x52, 1: 0x53, 17: 0x54, 32: 0x55, 9: 0x56, 13: 0x57, 7: 0x58, 16: 0x59, 6: 0x5A,
        // Digits
        29: 0x30, 18: 0x31, 19: 0x32, 20: 0x33, 21: 0x34, 23: 0x35, 22: 0x36, 26: 0x37,
        28: 0x38, 25: 0x39,
        // Punctuation
        24: 0xBB, 27: 0xBD, 33: 0xDB, 30: 0xDD, 42: 0xDC, 41: 0xBA, 39: 0xDE, 43: 0xBC,
        47: 0xBE, 44: 0xBF, 50: 0xC0, 10: 0xE2,
        // Editing and whitespace
        36: 0x0D, 48: 0x09, 49: 0x20, 51: 0x08, 53: 0x1B, 117: 0x2E, 114: 0x2D,
        // Modifiers: Command is the Windows/Meta key, Option is Alt.
        55: 0x5B, 54: 0x5C, 56: 0xA0, 60: 0xA1, 59: 0xA2, 62: 0xA3, 58: 0xA4, 61: 0xA5,
        57: 0x14,
        // Navigation
        123: 0x25, 126: 0x26, 124: 0x27, 125: 0x28, 115: 0x24, 119: 0x23, 116: 0x21, 121: 0x22,
        // Function keys
        122: 0x70, 120: 0x71, 99: 0x72, 118: 0x73, 96: 0x74, 97: 0x75, 98: 0x76, 100: 0x77,
        101: 0x78, 109: 0x79, 103: 0x7A, 111: 0x7B, 105: 0x7C, 107: 0x7D, 113: 0x7E,
        106: 0x7F, 64: 0x80, 79: 0x81, 80: 0x82,
        // Keypad
        82: 0x60, 83: 0x61, 84: 0x62, 85: 0x63, 86: 0x64, 87: 0x65, 88: 0x66, 89: 0x67,
        91: 0x68, 92: 0x69, 67: 0x6A, 69: 0x6B, 78: 0x6D, 65: 0x6E, 75: 0x6F, 76: 0x0D,
        71: 0x90,
    ]
}
