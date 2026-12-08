// An iPhone or iPad hardware keyboard's keys as the key transitions a Remote
// session carries: the same Windows virtual keys the Mac viewer sends.
import XCTest
@testable import MusterCore

final class RemoteHardwareKeysTests: XCTestCase {
    func testHIDUsagesMapToTheirUSVirtualKeys() {
        let expected: [(Int, UInt32)] = [
            (0x04, 0x41), (0x1D, 0x5A),               // A, Z
            (0x1E, 0x31), (0x26, 0x39), (0x27, 0x30), // 1, 9, 0
            (0x28, 0x0D), (0x29, 0x1B), (0x2A, 0x08), (0x2B, 0x09), (0x2C, 0x20),
            (0x2D, 0xBD), (0x35, 0xC0), (0x38, 0xBF), // -, `, /
            (0x39, 0x14),                             // Caps Lock
            (0x3A, 0x70), (0x45, 0x7B), (0x68, 0x7C), (0x73, 0x87), // F1, F12, F13, F24
            (0x4A, 0x24), (0x4B, 0x21), (0x4C, 0x2E), (0x4D, 0x23), (0x4E, 0x22),
            (0x4F, 0x27), (0x50, 0x25), (0x51, 0x28), (0x52, 0x26),
            (0x59, 0x61), (0x61, 0x69), (0x62, 0x60), (0x58, 0x0D), // keypad 1, 9, 0, Enter
            (0xE0, 0xA2), (0xE1, 0xA0), (0xE2, 0xA4), (0xE3, 0x5B), // left Control, Shift, Option, Command
            (0xE4, 0xA3), (0xE5, 0xA1), (0xE6, 0xA5), (0xE7, 0x5C),
        ]
        for (usage, key) in expected {
            XCTAssertEqual(RemoteKeys.virtualKey(hidUsage: usage), key, String(usage, radix: 16))
        }
        XCTAssertNil(RemoteKeys.virtualKey(hidUsage: 0))
        XCTAssertNil(RemoteKeys.virtualKey(hidUsage: 0x90)) // a language key
    }

    func testTheMaskIsTheModifiersStillHeld() {
        XCTAssertEqual(RemoteKeys.modifiers(held: []), 0)
        XCTAssertEqual(RemoteKeys.modifiers(held: [0xA1, 0x41]), 1)
        XCTAssertEqual(RemoteKeys.modifiers(held: [0xA0, 0xA1, 0x5C]), 9)
        XCTAssertEqual(RemoteKeys.modifiers(held: [0xA3, 0xA4]), 6)
    }
}
