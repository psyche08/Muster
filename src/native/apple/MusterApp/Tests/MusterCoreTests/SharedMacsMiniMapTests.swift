// The mini map (archived ADR 0437 §7, archived ADR 0438 §5, archived ADR 0436 §10): fitting the desk
// into 56 pt in the panel and 160 pt in Settings, tile styles and fills,
// the pointer and the arrow, the accessibility sentences, the tile menus
// and the activation that opens the arrangement.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI
import XCTest
@testable import MusterUI

@MainActor
final class SharedMacsMiniMapTests: XCTestCase {
    private typealias Fixture = SharedMacsSectionTests
    private typealias Pressed = SharedMacsRecorder.Pressed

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

    /// A map with no room draws no tile and no arrow, and a tile too small
    /// for the gap is not inset into an infinite rectangle.
    func testNoRoomDrawsNothingAndTinyTilesStayFinite() {
        let layout = Fixture.layout()
        XCTAssertEqual(SharedMacsMiniMap.frames(layout, in: .zero), [])
        XCTAssertEqual(SharedMacsMiniMap.frames(layout, in: CGSize(width: 8, height: 56)), [])
        XCTAssertNil(SharedMacsMiniMap.arrow(layout, frames: []))
        var far = layout
        far.extent = Muster_V1_DeskRect.with { $0.x = -1920; $0.y = -1080; $0.width = 5_000_000; $0.height = 2520 }
        let frames = SharedMacsMiniMap.frames(far, in: CGSize(width: 336, height: 56))
        XCTAssertEqual(frames.count, 4)
        for frame in frames {
            XCTAssertFalse(frame.isNull)
            XCTAssertTrue([frame.minX, frame.minY, frame.width, frame.height].allSatisfy(\.isFinite), "\(frame)")
        }
        if let arrow = SharedMacsMiniMap.arrow(far, frames: frames) {
            XCTAssertTrue([arrow.from.x, arrow.from.y, arrow.to.x, arrow.to.y].allSatisfy(\.isFinite))
        }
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

    /// Each tile is named by Rust's adjacency sentence and valued by Rust's
    /// spoken value (its Mac, its state, the pointer); a tile without a
    /// sentence falls back to its title.
    func testTileAccessibility() {
        var tiles = Fixture.layout().tiles
        XCTAssertEqual(SharedMacsMiniMap.accessibilityLabels(Fixture.layout()), [
            String(localized: "Arrangement of shared Macs"),
            "Built-in Display is left of Mac-B",
            "Studio Display is right of This Mac",
            "Display 1 is left of This Mac",
            "Display 1 is above This Mac",
        ])
        XCTAssertEqual(tiles.map(SharedMacsMiniMap.tileValue),
                       ["This Mac", "Mac-B, Pointer is here", "Mac-C, Offline", "Mac-D, Not shared"])
        tiles[0].a11YValue = ""
        tiles[0].pointerHere = true
        XCTAssertEqual(SharedMacsMiniMap.tileValue(tiles[0]), "", "Swift adds no words of its own")
        tiles[2].a11YPosition = ""
        XCTAssertEqual(SharedMacsMiniMap.tileLabel(tiles[2]), "Display 1")
    }

    /// The fill drawn is the token the contrast tests check, in every
    /// appearance AppKit can draw in.
    func testTileFillIsTheToken() throws {
        for (name, appearance) in [(NSAppearance.Name.aqua, MusterAppearance.light), (.darkAqua, .dark)] {
            let drawing = try XCTUnwrap(NSAppearance(named: name))
            for slot in UInt32(0)..<6 {
                let expected = MusterTokens.tileFill(slot: slot, appearance)
                var drawn: NSColor?
                drawing.performAsCurrentDrawingAppearance {
                    drawn = SharedMacsMiniMap.tileFill(slot).usingColorSpace(.sRGB)
                }
                let color = try XCTUnwrap(drawn)
                XCTAssertEqual(color.redComponent, expected.red, accuracy: 0.002)
                XCTAssertEqual(color.greenComponent, expected.green, accuracy: 0.002)
                XCTAssertEqual(color.blueComponent, expected.blue, accuracy: 0.002)
                XCTAssertEqual(color.alphaComponent, 1, accuracy: 0.002)
            }
        }
    }

    // MARK: What the map sends

    /// Activating the map (a click, Return or Space, or the container's
    /// accessibility action) sends Arrange… with the layout's key; the
    /// panel's press raises the window. A disabled or missing Arrange… does
    /// nothing.
    func testActivatingSendsArrange() {
        let recorder = SharedMacsRecorder()
        var layout = Fixture.layout()
        SharedMacsMiniMap(layout: layout, press: recorder.send.press).activate()
        XCTAssertEqual(recorder.pressed, [Pressed(id: "arrange", rowKey: "desk.layout")])
        XCTAssertTrue(SharedMacsMiniMap.canArrange(layout))

        layout.arrange.enabled = false
        layout.arrange.disabledReason = "Add a Mac first"
        SharedMacsMiniMap(layout: layout, press: recorder.send.press).activate()
        layout.clearArrange()
        SharedMacsMiniMap(layout: layout, press: recorder.send.press).activate()
        XCTAssertEqual(recorder.pressed.count, 1)
        XCTAssertFalse(SharedMacsMiniMap.canArrange(layout))
    }

    /// A tile's menu items go back with the tile's own key; a disabled one
    /// shows disabled and is not an accessibility action.
    func testTileMenuSendsWithTheTileKey() {
        let recorder = SharedMacsRecorder()
        var tile = Fixture.layout().tiles[1]
        let map = SharedMacsMiniMap(layout: Fixture.layout(), press: recorder.send.press)
        XCTAssertEqual(SharedMacsMiniMap.menu(tile).map(\.label), ["Arrange…", "Stop Sharing with Mac-B…"])
        for action in SharedMacsMiniMap.menu(tile) { map.pressTile(action, tile) }
        XCTAssertEqual(recorder.pressed, [Pressed(id: "arrange", rowKey: "desk.tile.b/2"),
                                          Pressed(id: "stop_sharing", rowKey: "desk.tile.b/2")])

        tile.actions[1].enabled = false
        XCTAssertEqual(SharedMacsMiniMap.menu(tile).count, 2)
        XCTAssertEqual(SharedMacsMiniMap.accessibilityActions(tile).map(\.label), ["Arrange…"])
    }

    // MARK: Layout

    /// The map lays out at the panel's width, 56 pt tall, without sending.
    func testMapLaysOutAndSendsNothing() {
        let recorder = SharedMacsRecorder()
        withHostedPanelContent(SharedMacsMiniMap(layout: Fixture.layout(), press: recorder.send.press)) { host in
            XCTAssertTrue(recorder.pressed.isEmpty, "laying out sends nothing")
            XCTAssertEqual(host.fittingSize.height, SharedMacsMiniMap.height, accuracy: 0.5)
        }
    }

    /// Settings › Shared Macs draws the same view 160 pt tall, the desk
    /// fitted into it.
    func testMapLaysOutAtTheSettingsHeight() {
        let recorder = SharedMacsRecorder()
        let map = SharedMacsMiniMap(layout: Fixture.layout(), press: recorder.send.press,
                                    height: SharedMacsMiniMap.settingsHeight)
        withHostedPanelContent(map, width: 520) { host in
            XCTAssertTrue(recorder.pressed.isEmpty, "laying out sends nothing")
            XCTAssertEqual(host.fittingSize.height, SharedMacsMiniMap.settingsHeight, accuracy: 0.5)
        }
        let size = CGSize(width: 520, height: SharedMacsMiniMap.settingsHeight)
        let union = SharedMacsMiniMap.frames(Fixture.layout(), in: size).reduce(CGRect.null) { $0.union($1) }
        // 5992 × 2520 desk points into 512 × 152: the height binds.
        XCTAssertEqual(union.height + SharedMacsMiniMap.gap, 152, accuracy: 0.01)
    }
}
#endif
