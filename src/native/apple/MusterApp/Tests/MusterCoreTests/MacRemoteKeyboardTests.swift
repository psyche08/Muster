#if os(macOS)
import AppKit
import XCTest
import MusterCore
@testable import MusterUI

@MainActor
final class MacRemoteKeyboardTests: XCTestCase {
    private typealias Input = Muster_V1_DesktopKeyboard.OneOf_Input

    private func stroke(_ code: UInt32, _ down: Bool, _ modifiers: UInt32 = 0) -> Input {
        .stroke(.with { $0.code = code; $0.down = down; $0.modifiers = modifiers })
    }

    func testKeyTableCoversShortcutsArrowsAndModifiers() {
        XCTAssertEqual(RemoteKeys.virtualKey(macKeyCode: 0), 0x41)      // A
        XCTAssertEqual(RemoteKeys.virtualKey(macKeyCode: 48), 0x09)     // Tab
        XCTAssertEqual(RemoteKeys.virtualKey(macKeyCode: 53), 0x1B)     // Escape
        XCTAssertEqual(RemoteKeys.virtualKey(macKeyCode: 55), 0x5B)     // Command
        XCTAssertEqual(RemoteKeys.virtualKey(macKeyCode: 58), 0xA4)     // Option
        XCTAssertEqual(RemoteKeys.virtualKey(macKeyCode: 59), 0xA2)     // Control
        XCTAssertEqual(RemoteKeys.virtualKey(macKeyCode: 123), 0x25)    // Left
        XCTAssertEqual(RemoteKeys.virtualKey(macKeyCode: 126), 0x26)    // Up
        XCTAssertEqual(RemoteKeys.virtualKey(macKeyCode: 122), 0x70)    // F1
        XCTAssertNil(RemoteKeys.virtualKey(macKeyCode: 63))             // Fn
        XCTAssertEqual(RemoteKeys.modifiers(flags: RemoteKeys.shift | RemoteKeys.command), 9)
        XCTAssertEqual(RemoteKeys.modifiers(flags: RemoteKeys.control | RemoteKeys.option), 6)
    }

    func testOnlyControlOptionShiftXReleases() {
        let chord = RemoteKeys.control | RemoteKeys.option | RemoteKeys.shift
        XCTAssertTrue(RemoteKeys.isReleaseChord(keyCode: 7, flags: chord))
        // Caps Lock and other device bits do not change the chord.
        XCTAssertTrue(RemoteKeys.isReleaseChord(keyCode: 7, flags: chord | 1 << 16 | 0x100))
        XCTAssertFalse(RemoteKeys.isReleaseChord(keyCode: 7, flags: chord | RemoteKeys.command))
        XCTAssertFalse(RemoteKeys.isReleaseChord(keyCode: 7, flags: RemoteKeys.control | RemoteKeys.option))
        XCTAssertFalse(RemoteKeys.isReleaseChord(keyCode: 8, flags: chord))
        XCTAssertFalse(RemoteKeys.isReleaseChord(keyCode: 53, flags: 0))
    }

    func testActivationClickRequiresAnAttachedPointerAction() {
        _ = NSApplication.shared
        let surface = MacPointer.Surface()
        XCTAssertFalse(surface.acceptsFirstMouse(for: nil))
        surface.action = { _, _, _ in }
        XCTAssertTrue(surface.acceptsFirstMouse(for: nil))
        XCTAssertFalse(surface.captured)
        surface.action = nil
        XCTAssertFalse(surface.acceptsFirstMouse(for: nil))
    }

    func testCapturedSurfaceForwardsEveryKeyUntilTheReleaseChord() throws {
        _ = NSApplication.shared
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 80, height: 60),
                              styleMask: [.titled], backing: .buffered, defer: false)
        let surface = MacPointer.Surface()
        window.contentView = surface
        var sent: [Input] = []
        XCTAssertFalse(surface.acceptsFirstResponder)

        // Without a keyboard grant nothing is captured or sent.
        surface.beginCapture(systemKeys: false)
        XCTAssertFalse(surface.captured)
        XCTAssertFalse(surface.key(0, .down, flags: 0))
        XCTAssertTrue(sent.isEmpty)

        surface.keyboardInput = { sent.append($0) }
        // A key event that arrives before capture stays local.
        XCTAssertFalse(surface.key(0, .down, flags: 0))
        surface.beginCapture(systemKeys: false)
        XCTAssertTrue(surface.captured)

        let command = RemoteKeys.command
        // Command+Tab: modifier down, Tab down and up, modifier up.
        XCTAssertTrue(surface.key(55, .flags, flags: command))
        XCTAssertTrue(surface.key(48, .down, flags: command))
        XCTAssertTrue(surface.key(48, .up, flags: command))
        XCTAssertTrue(surface.key(55, .flags, flags: 0))
        // Escape and an arrow are forwarded, not handled locally.
        XCTAssertTrue(surface.key(53, .down, flags: 0))
        XCTAssertTrue(surface.key(53, .up, flags: 0))
        XCTAssertTrue(surface.key(123, .down, flags: 0))
        XCTAssertTrue(surface.key(123, .up, flags: 0))
        // A key released without a forwarded press sends nothing; Fn is swallowed.
        XCTAssertTrue(surface.key(2, .up, flags: 0))
        XCTAssertTrue(surface.key(63, .flags, flags: 1 << 23))
        // Force Quit stays with the viewer's Mac.
        XCTAssertFalse(surface.key(53, .down, flags: command | RemoteKeys.option))
        XCTAssertEqual(sent, [
            stroke(0x5B, true, 8), stroke(0x09, true, 8), stroke(0x09, false, 8), stroke(0x5B, false),
            stroke(0x1B, true), stroke(0x1B, false), stroke(0x25, true), stroke(0x25, false),
        ])

        // The chord releases capture and lifts the modifiers it was typed with.
        sent = []
        let control = RemoteKeys.control, option = RemoteKeys.option, shift = RemoteKeys.shift
        XCTAssertTrue(surface.key(59, .flags, flags: control))
        XCTAssertTrue(surface.key(58, .flags, flags: control | option))
        XCTAssertTrue(surface.key(56, .flags, flags: control | option | shift))
        XCTAssertTrue(surface.key(7, .down, flags: control | option | shift))
        XCTAssertFalse(surface.captured)
        XCTAssertEqual(sent, [
            stroke(0xA2, true, 2), stroke(0xA4, true, 6), stroke(0xA0, true, 7),
            stroke(0xA0, false), stroke(0xA4, false), stroke(0xA2, false),
        ])
        XCTAssertFalse(surface.key(0, .down, flags: 0))

        // Losing the grant ends capture without sending anything further.
        surface.beginCapture(systemKeys: false)
        XCTAssertTrue(surface.key(0, .down, flags: 0))
        sent = []
        surface.keyboardInput = nil
        XCTAssertFalse(surface.captured)
        XCTAssertFalse(surface.acceptsFirstResponder)
        XCTAssertTrue(sent.isEmpty)
    }
}
#endif
