// The panel's mini map (ADR 0437 §7, ADR 0436 §10): fitting the desk into
// 56 pt, tile styles, the pointer and the arrow, the accessibility
// sentences, the tile context menu and the click that opens the
// arrangement; and the sharing attention rows, whose Allow is never one
// click.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI
import XCTest
@testable import MusterUI

final class SharedMacsMiniMapTests: XCTestCase {
    private typealias Fixture = SharedMacsSectionTests

    private final class Recorder {
        var sent: [Intent.OneOf_It] = []
        var presented: [Muster_App_Presentation] = []
        lazy var actions = SharedMacsActions(send: { self.sent.append($0.it!) },
                                             present: { self.presented.append($0) })
    }

    private func menuAction(_ row: String, _ id: String) -> Intent.OneOf_It {
        .menuAction(Muster_App_MenuAction.with { $0.rowKey = row; $0.actionID = id })
    }

    // MARK: Geometry

    /// The desk fits inside the padding with its aspect kept, centred, and
    /// touching tiles stay apart by the gap.
    func testFramesFitTheMapAndKeepTheAspect() {
        let layout = Fixture.layout()
        let size = CGSize(width: 336, height: SharedMacsMiniMap.height)
        let frames = SharedMacsMiniMap.frames(layout, in: size)
        XCTAssertEqual(frames.count, 4)
        let union = frames.reduce(CGRect.null) { $0.union($1) }
        let inner = CGRect(origin: .zero, size: size).insetBy(dx: SharedMacsMiniMap.padding, dy: SharedMacsMiniMap.padding)
        XCTAssertTrue(inner.insetBy(dx: -0.01, dy: -0.01).contains(union), "\(union) inside \(inner)")
        // 5992 × 2520 desk points into 328 × 48: the height binds.
        XCTAssertEqual(union.height + SharedMacsMiniMap.gap, 48, accuracy: 0.01)
        XCTAssertEqual(union.midX, size.width / 2, accuracy: 0.01)
        // This Mac's 1512 × 982 display keeps its shape.
        let this = frames[0].insetBy(dx: -SharedMacsMiniMap.gap / 2, dy: -SharedMacsMiniMap.gap / 2)
        XCTAssertEqual(this.width / this.height, 1512.0 / 982.0, accuracy: 0.001)
        // Mac-B sits right of this Mac, Mac-D above it, Mac-C left of it.
        XCTAssertLessThan(frames[0].maxX, frames[1].minX)
        XCTAssertLessThan(frames[3].maxY, frames[0].minY)
        XCTAssertLessThan(frames[2].maxX, frames[0].minX)
    }

    func testBoundsFallBackToTheTilesWithoutAnExtent() {
        var layout = Fixture.layout()
        layout.clearExtent()
        XCTAssertEqual(SharedMacsMiniMap.bounds(layout), CGRect(x: -1920, y: -1080, width: 5992, height: 2520))
    }

    /// The arrow runs from the source label tile's centre to the target's,
    /// and is absent while no input crosses.
    func testArrowRunsFromSourceToTarget() throws {
        var layout = Fixture.layout()
        let frames = SharedMacsMiniMap.frames(layout, in: CGSize(width: 336, height: 56))
        let arrow = try XCTUnwrap(SharedMacsMiniMap.arrow(layout, frames: frames))
        XCTAssertEqual(arrow.from, CGPoint(x: frames[0].midX, y: frames[0].midY))
        XCTAssertEqual(arrow.to, CGPoint(x: frames[1].midX, y: frames[1].midY))

        // Mac-B's visitor coming here reverses it.
        layout.arrow = Muster_App_DeskArrow.with { $0.fromTile = "desk.tile.b/2"; $0.toTile = "desk.tile.a/1" }
        let back = try XCTUnwrap(SharedMacsMiniMap.arrow(layout, frames: frames))
        XCTAssertEqual(back.from, arrow.to)

        layout.arrow = Muster_App_DeskArrow.with { $0.fromTile = "desk.tile.a/1"; $0.toTile = "desk.tile.z/9" }
        XCTAssertNil(SharedMacsMiniMap.arrow(layout, frames: frames), "a missing tile draws no arrow")
        layout.clearArrow()
        XCTAssertNil(SharedMacsMiniMap.arrow(layout, frames: frames))
    }

    // MARK: Tiles

    /// ONLINE is solid, PAUSED dashed, OFFLINE hatched; the pointer glyph
    /// sits where Rust says; the fill follows the colour slot.
    func testTileStyles() {
        let tiles = Fixture.layout().tiles
        XCTAssertEqual(SharedMacsMiniMap.style(tiles[0]),
                       .init(dashed: false, hatched: false, pointer: false, identity: .identity0))
        XCTAssertEqual(SharedMacsMiniMap.style(tiles[1]),
                       .init(dashed: false, hatched: false, pointer: true, identity: .identity1))
        XCTAssertEqual(SharedMacsMiniMap.style(tiles[2]),
                       .init(dashed: false, hatched: true, pointer: false, identity: .identity2))
        XCTAssertEqual(SharedMacsMiniMap.style(tiles[3]),
                       .init(dashed: true, hatched: false, pointer: false, identity: .identity3))
    }

    /// Each tile is named by Rust's adjacency sentence, and the pointer's
    /// tile says so; a tile without a sentence falls back to its title.
    func testTileAccessibility() {
        var tiles = Fixture.layout().tiles
        XCTAssertEqual(SharedMacsMiniMap.accessibilityLabels(Fixture.layout()), [
            String(localized: "Arrangement of shared Macs"),
            "Built-in Display is left of Mac-B",
            "Studio Display is right of This Mac",
            "Display 1 is left of This Mac",
            "Display 1 is above This Mac",
        ])
        XCTAssertEqual(SharedMacsMiniMap.tileValue(tiles[1]), String(localized: "Pointer is here"))
        XCTAssertEqual(SharedMacsMiniMap.tileValue(tiles[0]), "")
        tiles[2].a11YPosition = ""
        XCTAssertEqual(SharedMacsMiniMap.tileLabel(tiles[2]), "Display 1")
    }

    /// A click on the map sends Arrange… with the layout's key and raises
    /// the main window, where Rust opens Settings › Shared Macs with the
    /// arrangement; a disabled Arrange… does nothing.
    func testClickSendsArrangeAndRaisesTheWindow() {
        let recorder = Recorder()
        var layout = Fixture.layout()
        XCTAssertNil(recorder.actions.press(layout.arrange, row: layout.key, anchor: "map"))
        XCTAssertEqual(recorder.sent, [menuAction("desk.layout", "arrange")])
        XCTAssertEqual(recorder.presented, [.raiseMainWindow])

        layout.arrange.enabled = false
        layout.arrange.disabledReason = "Add a Mac first"
        recorder.actions.press(layout.arrange, row: layout.key, anchor: "map")
        XCTAssertEqual(recorder.sent.count, 1)
    }

    /// The tile context menu's Stop Sharing with Mac-B… asks inline under
    /// the map, then goes back with the tile's key.
    func testTileStopSharingAsksThenSendsWithTheTileKey() throws {
        let recorder = Recorder()
        let tile = Fixture.layout().tiles[1]
        XCTAssertEqual(tile.actions.map(\.label), ["Arrange…", "Stop Sharing with Mac-B…"])
        let pending = try XCTUnwrap(recorder.actions.press(tile.actions[1], row: tile.key, anchor: "map"))
        XCTAssertTrue(recorder.sent.isEmpty)
        XCTAssertEqual(pending.anchor, "map")
        XCTAssertEqual(pending.title, "Stop sharing with Mac-B?")
        recorder.actions.confirm(pending)
        XCTAssertEqual(recorder.sent, [menuAction("desk.tile.b/2", "stop_sharing")])

        recorder.actions.press(tile.actions[0], row: tile.key, anchor: "map")
        XCTAssertEqual(recorder.sent.last, menuAction("desk.tile.b/2", "arrange"))
        XCTAssertEqual(recorder.presented.last, .raiseMainWindow)
    }

    // MARK: Attention rows

    private func invite() -> Muster_App_MenuAttentionRow {
        Muster_App_MenuAttentionRow.with {
            $0.key = "desk.invite.b"
            $0.kind = .attentionDeskInvite
            $0.tone = .attention
            $0.title = "Mac-B wants to share with this Mac"
            $0.detail = "Allowing lets Mac-B use this Mac's keyboard and mouse and share the clipboard with it. "
                + "Items a password manager marks as concealed are never shared."
            $0.scopeLabel = "Mac-B"
            $0.actions = [
                Fixture.action("allow", "Allow…", role: .primary, confirm: Fixture.confirm(
                    "Allow Mac-B?",
                    "Mac-B will be able to use this Mac's keyboard and mouse and share its clipboard. "
                        + "While this Mac is locked, Mac-B can only move its pointer. "
                        + "Items a password manager marks as concealed are never shared.",
                    "Allow")),
                Fixture.action("decline", "Decline"),
            ]
        }
    }

    private func clipboardNotice() -> Muster_App_MenuAttentionRow {
        Muster_App_MenuAttentionRow.with {
            $0.key = "desk.clipboard_notice"
            $0.kind = .attentionClipboardNotice
            $0.tone = .attention
            $0.title = "The clipboard is now shared along with keyboard and mouse"
            $0.detail = "Items a password manager marks as concealed are never shared"
            $0.scopeLabel = "This Mac"
            $0.actions = [Fixture.action("dismiss", "Dismiss")]
        }
    }

    /// Allow… expands Rust's confirmation with no checkbox and sends only on
    /// Allow, never with `dont_ask`; Decline sends at once.
    func testInviteAllowIsNeverOneClick() throws {
        let recorder = Recorder()
        let row = invite()
        let pending = try XCTUnwrap(recorder.actions.press(row.actions[0], row: row.key, anchor: row.key))
        XCTAssertTrue(recorder.sent.isEmpty, "a grant is never one click")
        XCTAssertEqual(pending.title, "Allow Mac-B?")
        XCTAssertEqual(pending.confirmLabel, "Allow")
        XCTAssertEqual(pending.cancelLabel, "Cancel")
        recorder.actions.confirm(pending)
        guard case .menuAction(let sent)? = recorder.sent.first else { return XCTFail("no menu_action") }
        XCTAssertEqual(sent.rowKey, "desk.invite.b")
        XCTAssertEqual(sent.actionID, "allow")
        XCTAssertFalse(sent.dontAsk)

        XCTAssertNil(recorder.actions.press(row.actions[1], row: row.key, anchor: row.key))
        XCTAssertEqual(recorder.sent.last, menuAction("desk.invite.b", "decline"))
    }

    /// Even a Confirm that offers "don't ask again" sends without it.
    func testAllowNeverSendsDontAsk() throws {
        let recorder = Recorder()
        var allow = invite().actions[0]
        allow.confirm.offerDontAsk = true
        let pending = try XCTUnwrap(recorder.actions.press(allow, row: "desk.invite.b", anchor: "desk.invite.b"))
        recorder.actions.confirm(pending)
        guard case .menuAction(let sent)? = recorder.sent.first else { return XCTFail("no menu_action") }
        XCTAssertFalse(sent.dontAsk)
    }

    /// The clipboard notice's Dismiss is a plain action: one click clears it.
    func testClipboardNoticeDismissSendsAtOnce() {
        let recorder = Recorder()
        let row = clipboardNotice()
        XCTAssertNil(recorder.actions.press(row.actions[0], row: row.key, anchor: row.key))
        XCTAssertEqual(recorder.sent, [menuAction("desk.clipboard_notice", "dismiss")])
    }

    func testAttentionRowAccessibility() {
        XCTAssertEqual(SharedMacsAttentionRow.accessibilityLabels(invite()), [
            "Mac-B wants to share with this Mac, Allowing lets Mac-B use this Mac's keyboard and mouse and share "
                + "the clipboard with it. Items a password manager marks as concealed are never shared., Mac-B",
            "Allow…", "Decline",
        ])
        XCTAssertEqual(SharedMacsAttentionRow.accessibilityLabels(clipboardNotice()), [
            "The clipboard is now shared along with keyboard and mouse, "
                + "Items a password manager marks as concealed are never shared, This Mac",
            "Dismiss",
        ])
        XCTAssertNotEqual(SharedMacsAttentionRow.symbol(.attentionDeskInvite),
                          SharedMacsAttentionRow.symbol(.attentionClipboardNotice))
    }

    // MARK: Layout

    @MainActor
    func testMapAndRowsLayOutAndSendNothing() {
        let recorder = Recorder()
        let content = VStack(spacing: 6) {
            SharedMacsMiniMap(layout: Fixture.layout()) { action, row in
                recorder.actions.press(action, row: row, anchor: "map")
            }
            SharedMacsAttentionRow(row: invite(), send: { recorder.sent.append($0.it!) })
            SharedMacsAttentionRow(row: clipboardNotice(), send: { recorder.sent.append($0.it!) })
        }
        .frame(width: 336)
        let host = NSHostingView(rootView: content)
        host.frame = NSRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        defer { window.close() }
        XCTAssertTrue(recorder.sent.isEmpty)
        XCTAssertGreaterThan(host.fittingSize.height, SharedMacsMiniMap.height)
    }
}
#endif
