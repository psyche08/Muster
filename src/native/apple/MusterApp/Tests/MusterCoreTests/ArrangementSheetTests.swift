// The arrangement sheet (ADR 0438 §5, ADR 0436 §10): how the canvas maps
// desk points, what every edit and button sends, the keyboard, what
// VoiceOver says, when the sheet shows and what closing it does, and that
// Apply follows the view's `enabled`.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI
import XCTest
@testable import MusterUI

final class ArrangementSheetTests: XCTestCase {
    /// What the sheet sent, and the confirmations it showed.
    private final class Recorder {
        var sent: [Intent.OneOf_It] = []
        var shown: [SettingsConfirmation] = []
        lazy var settings = SettingsActions(send: { self.sent.append($0) }, present: { self.shown.append($0) })
        lazy var actions = ArrangementActions(settings: settings)
    }

    private func rect(_ x: Double, _ y: Double, _ width: Double, _ height: Double) -> Muster_V1_DeskRect {
        Muster_V1_DeskRect.with {
            $0.x = x
            $0.y = y
            $0.width = width
            $0.height = height
        }
    }

    private func action(_ id: String, _ label: String, role: Muster_App_ActionRole = .secondary,
                        enabled: Bool = true, reason: String = "") -> Muster_App_PanelAction {
        Muster_App_PanelAction.with {
            $0.id = id
            $0.label = label
            $0.role = role
            $0.enabled = enabled
            $0.disabledReason = reason
        }
    }

    private func places(of mac: String, _ name: String, enabled: Bool) -> [Muster_App_DeskPlaceOption] {
        [(Muster_V1_DeskSide.right, "Right of"), (.left, "Left of"), (.above, "Above"), (.below, "Below")].map { side, words in
            Muster_App_DeskPlaceOption.with {
                $0.side = side
                $0.of = mac
                $0.label = "\(words) \(name)"
                $0.enabled = enabled
                $0.disabledReason = enabled ? "" : "Apply or revert the arrangement first"
            }
        }
    }

    /// A draft as app-core projects it: Mac-A (this Mac) with two displays,
    /// Mac-B beside it with the pointer, and Mac-C offline and touching
    /// nothing, so Apply is blocked; Mac-B's display is selected.
    private func draft(modified: Bool = true) -> Muster_App_DeskDraftView {
        Muster_App_DeskDraftView.with {
            $0.key = "desk.draft"
            $0.tiles = [
                Muster_App_DeskTileView.with {
                    $0.key = "desk.tile.a/a1"
                    $0.deviceID = "a"
                    $0.uuid = "a1"
                    $0.rect = rect(0, 0, 2560, 1440)
                    $0.title = "Studio Display"
                    $0.macLabel = "This Mac"
                    $0.colorSlot = 0
                    $0.thisMac = true
                    $0.state = .online
                    $0.a11YPosition = "Studio Display is left of Mac-B"
                    $0.labelTile = true
                    $0.places = places(of: "b", "Mac-B", enabled: !modified)
                },
                Muster_App_DeskTileView.with {
                    $0.key = "desk.tile.a/a2"
                    $0.deviceID = "a"
                    $0.uuid = "a2"
                    $0.rect = rect(0, 1440, 1512, 982)
                    $0.title = "Built-in Display"
                    $0.colorSlot = 0
                    $0.thisMac = true
                    $0.a11YPosition = "Built-in Display is below Studio Display"
                },
                Muster_App_DeskTileView.with {
                    $0.key = "desk.tile.b/b1"
                    $0.deviceID = "b"
                    $0.uuid = "b1"
                    $0.rect = rect(2560, 0, 2560, 1440)
                    $0.title = "LG UltraFine"
                    $0.macLabel = "Mac-B"
                    $0.colorSlot = 1
                    $0.pointerHere = true
                    $0.a11YPosition = "LG UltraFine is right of Mac-A"
                    $0.labelTile = true
                    $0.places = places(of: "a", "Mac-A", enabled: !modified)
                },
                Muster_App_DeskTileView.with {
                    $0.key = "desk.tile.c/c1"
                    $0.deviceID = "c"
                    $0.uuid = "c1"
                    $0.rect = rect(6000, 2000, 1920, 1080)
                    $0.title = "Display 1"
                    $0.macLabel = "Mac-C"
                    $0.colorSlot = 2
                    $0.state = .offline
                    $0.a11YPosition = "Display 1 touches no other display"
                    $0.labelTile = true
                },
            ]
            $0.extent = rect(0, 0, 7920, 3080)
            $0.issues = [
                Muster_App_DraftIssue.with {
                    $0.tileKeys = ["desk.tile.c/c1"]
                    $0.tone = .failed
                    $0.text = "Mac-C doesn't touch any other Mac"
                },
                Muster_App_DraftIssue.with {
                    $0.tileKeys = ["desk.tile.c/c1"]
                    $0.tone = .attention
                    $0.text = "Mac-C is offline; its displays may have changed"
                },
                Muster_App_DraftIssue.with {
                    $0.tileKeys = ["desk.tile.b/b1"]
                    $0.tone = .plain
                    $0.text = "The pointer is on Mac-B now; the new edges apply to your next move."
                },
            ]
            $0.selected = "desk.tile.b/b1"
            $0.selectedDetail = "LG UltraFine · Mac-B · 2560 × 1440"
            $0.selectedX = 2560
            $0.selectedY = 0
            $0.modified = modified
            $0.apply = action("apply", "Apply", role: .primary, enabled: false, reason: "Fix the issues above first")
            $0.revert = action("revert", "Revert", enabled: modified)
            $0.autoArrange = action("auto_arrange", "Auto Arrange")
            $0.cancel = action("cancel", "Cancel")
        }
    }

    /// The same draft after another Mac changed the layout.
    private func conflicted() -> Muster_App_DeskDraftView {
        var view = draft()
        view.issues = []
        view.conflict = "Mac-C changed the arrangement"
        view.apply = action("apply", "Apply", role: .primary, enabled: false, reason: "Mac-C changed the arrangement")
        view.applyMine = action("apply_mine", "Apply Mine", role: .primary)
        view.loadTheirs = action("load_theirs", "Load Theirs")
        return view
    }

    private func menuAction(_ id: String) -> Intent.OneOf_It {
        .menuAction(Muster_App_MenuAction.with {
            $0.rowKey = "desk.draft"
            $0.actionID = id
        })
    }

    private func moveTile(_ key: String, _ x: Double, _ y: Double) -> Intent.OneOf_It {
        .desk(Muster_App_DeskIntent.with {
            $0.op = .moveTile(Muster_App_MoveTile.with {
                $0.key = key
                $0.x = x
                $0.y = y
            })
        })
    }

    // MARK: Canvas

    func testCanvasFitsTheExtentWithPadding() {
        let wide = ArrangementCanvas(extent: rect(0, 0, 4000, 1000), size: CGSize(width: 848, height: 248))
        XCTAssertEqual(wide.scale, 0.2, accuracy: 1e-9)
        XCTAssertEqual(wide.rect(rect(0, 0, 4000, 1000)), CGRect(x: 24, y: 24, width: 800, height: 200))

        // The spare height is split evenly: the extent is centred.
        let tall = ArrangementCanvas(extent: rect(0, 0, 4000, 1000), size: CGSize(width: 848, height: 448))
        XCTAssertEqual(tall.scale, 0.2, accuracy: 1e-9)
        XCTAssertEqual(tall.rect(rect(0, 0, 4000, 1000)), CGRect(x: 24, y: 124, width: 800, height: 200))
        XCTAssertEqual(ArrangementCanvas.padding, 24)
    }

    func testCanvasRoundTripsDeskPoints() {
        let canvas = ArrangementCanvas(extent: rect(-1512, -200, 5584, 1640), size: CGSize(width: 700, height: 420))
        for (x, y) in [(-1512.0, -200.0), (0.0, 0.0), (2560.0, 1440.0), (4072.0, 1440.0)] {
            let back = canvas.desk(canvas.point(x: x, y: y))
            XCTAssertEqual(back.x, x, accuracy: 1e-9)
            XCTAssertEqual(back.y, y, accuracy: 1e-9)
        }
        let fitted = canvas.rect(rect(-1512, -200, 5584, 1640))
        XCTAssertGreaterThanOrEqual(fitted.minX, 24 - 1e-9)
        XCTAssertGreaterThanOrEqual(fitted.minY, 24 - 1e-9)
        XCTAssertLessThanOrEqual(fitted.maxX, 700 - 24 + 1e-9)
        XCTAssertLessThanOrEqual(fitted.maxY, 420 - 24 + 1e-9)
    }

    func testAnEmptyExtentOrCanvasKeepsAPositiveScale() {
        XCTAssertEqual(ArrangementCanvas(extent: rect(0, 0, 0, 0), size: CGSize(width: 640, height: 440)).scale, 1)
        let unsized = ArrangementCanvas(extent: rect(0, 0, 2560, 1440), size: .zero)
        XCTAssertTrue(unsized.scale.isFinite)
        XCTAssertGreaterThan(unsized.scale, 0)
    }

    func testSnapGuidesAreDrawnAlongTheirLine() {
        let canvas = ArrangementCanvas(extent: rect(0, 0, 4000, 1000), size: CGSize(width: 848, height: 248))
        let vertical = canvas.line(Muster_App_SnapGuide.with { $0.vertical = true; $0.at = 2000; $0.from = 0; $0.to = 1000 })
        XCTAssertEqual(vertical.from, CGPoint(x: 424, y: 24))
        XCTAssertEqual(vertical.to, CGPoint(x: 424, y: 224))
        let horizontal = canvas.line(Muster_App_SnapGuide.with { $0.at = 500; $0.from = 1000; $0.to = 3000 })
        XCTAssertEqual(horizontal.from, CGPoint(x: 224, y: 124))
        XCTAssertEqual(horizontal.to, CGPoint(x: 624, y: 124))
    }

    // MARK: Dragging

    func testDragSendsCanvasScaleAndEndsOnRelease() {
        let recorder = Recorder()
        let view = draft()
        let canvas = ArrangementCanvas(extent: view.extent, size: CGSize(width: 1632, height: 664))
        XCTAssertEqual(canvas.scale, 0.2, accuracy: 1e-9)
        var drag = ArrangementDrag(tile: view.tiles[2], canvas: canvas)
        XCTAssertTrue(drag.move(by: CGSize(width: 20, height: -10)))
        recorder.actions.drag(drag, end: false)
        drag.move(by: CGSize(width: 30, height: -10))
        recorder.actions.drag(drag, end: true)

        func sent(_ x: Double, _ y: Double, end: Bool) -> Intent.OneOf_It {
            .desk(Muster_App_DeskIntent.with {
                $0.op = .dragTile(Muster_App_DragTile.with {
                    $0.key = "desk.tile.b/b1"
                    $0.x = x
                    $0.y = y
                    $0.end = end
                    $0.canvasScale = canvas.scale
                })
            })
        }
        XCTAssertEqual(recorder.sent.count, 2)
        guard case .desk(let first) = recorder.sent[0], case .dragTile(let moving) = first.op,
              case .desk(let last) = recorder.sent[1], case .dragTile(let ended) = last.op
        else { return XCTFail("not drags: \(recorder.sent)") }
        XCTAssertEqual(moving.x, 2660, accuracy: 1e-6)
        XCTAssertEqual(moving.y, -50, accuracy: 1e-6)
        XCTAssertFalse(moving.end)
        XCTAssertEqual(moving.canvasScale, 0.2, accuracy: 1e-9)
        XCTAssertEqual(ended.x, 2710, accuracy: 1e-6)
        XCTAssertEqual(ended.y, -50, accuracy: 1e-6)
        XCTAssertTrue(ended.end)
        XCTAssertEqual(recorder.sent[1], sent(ended.x, ended.y, end: true))
    }

    func testADragKeepsItsCanvasAndDrawsTheRawPosition() {
        let view = draft()
        let canvas = ArrangementCanvas(extent: view.extent, size: CGSize(width: 1632, height: 664))
        var drag = ArrangementDrag(tile: view.tiles[2], canvas: canvas)
        drag.move(by: CGSize(width: 10, height: 4))
        // The tile follows the pointer on the canvas it started on, whatever
        // extent Rust answers with.
        let start = canvas.rect(view.tiles[2].rect)
        XCTAssertEqual(drag.rect.minX, start.minX + 10, accuracy: 1e-9)
        XCTAssertEqual(drag.rect.minY, start.minY + 4, accuracy: 1e-9)
        XCTAssertEqual(drag.rect.size, start.size)
        XCTAssertEqual(drag.canvas, canvas)
    }

    func testAnUnchangedDragPositionIsNotSentAgain() {
        let view = draft()
        var drag = ArrangementDrag(tile: view.tiles[0], canvas: ArrangementCanvas(extent: view.extent, size: CGSize(width: 800, height: 400)))
        XCTAssertTrue(drag.move(by: CGSize(width: 5, height: 5)))
        XCTAssertFalse(drag.move(by: CGSize(width: 5, height: 5)))
    }

    // MARK: Keyboard

    func testArrowKeysNudgeTheSelectedTileByOneOrTenWithShift() {
        let view = draft()
        let expected: [(ArrangementNudge, Bool, Double, Double)] = [
            (.left, false, 2559, 0), (.right, false, 2561, 0), (.up, false, 2560, -1), (.down, false, 2560, 1),
            (.left, true, 2550, 0), (.right, true, 2570, 0), (.up, true, 2560, -10), (.down, true, 2560, 10),
        ]
        for (direction, shift, x, y) in expected {
            let recorder = Recorder()
            recorder.actions.nudge(view, direction, shift: shift)
            XCTAssertEqual(recorder.sent, [moveTile("desk.tile.b/b1", x, y)], "\(direction) shift: \(shift)")
        }
        XCTAssertEqual(ArrangementNudge.step(shift: false), 1)
        XCTAssertEqual(ArrangementNudge.step(shift: true), 10)
    }

    func testNudgeWithNothingSelectedSendsNothing() {
        let recorder = Recorder()
        var view = draft()
        view.selected = ""
        recorder.actions.nudge(view, .right, shift: false)
        XCTAssertTrue(recorder.sent.isEmpty)
    }

    func testArrowKeysAreTheOnlyNudges() {
        XCTAssertEqual(ArrangementNudge(KeyEquivalent.leftArrow), .left)
        XCTAssertEqual(ArrangementNudge(KeyEquivalent.rightArrow), .right)
        XCTAssertEqual(ArrangementNudge(KeyEquivalent.upArrow), .up)
        XCTAssertEqual(ArrangementNudge(KeyEquivalent.downArrow), .down)
        XCTAssertNil(ArrangementNudge(KeyEquivalent.return))
        XCTAssertNil(ArrangementNudge(KeyEquivalent.tab))
    }

    func testReturnPressesApplyOnlyWhileRustEnablesIt() {
        let recorder = Recorder()
        var view = draft()
        recorder.actions.returnKey(view)
        XCTAssertTrue(recorder.sent.isEmpty, "a blocked Apply is not pressed")

        view.issues = []
        view.apply = action("apply", "Apply", role: .primary)
        recorder.actions.returnKey(view)
        XCTAssertEqual(recorder.sent, [menuAction("apply")])

        // While an inspector field is edited, Return commits the field.
        XCTAssertTrue(ArrangementPresentation.returnApplies(editingField: false))
        XCTAssertFalse(ArrangementPresentation.returnApplies(editingField: true))
    }

    // MARK: Intents

    func testClickSelectsAndTheBackgroundClears() {
        let recorder = Recorder()
        recorder.actions.select("desk.tile.a/a2")
        recorder.actions.select("")
        XCTAssertEqual(recorder.sent, [
            .desk(Muster_App_DeskIntent.with { $0.op = .selectTile("desk.tile.a/a2") }),
            .desk(Muster_App_DeskIntent.with { $0.op = .selectTile("") }),
        ])
    }

    func testInspectorSendsMoveTileOnlyOnAChange() {
        let recorder = Recorder()
        let view = draft()
        recorder.actions.setX(2560, in: view)
        recorder.actions.setY(0, in: view)
        XCTAssertTrue(recorder.sent.isEmpty)
        recorder.actions.setX(3008.5, in: view)
        recorder.actions.setY(-120, in: view)
        XCTAssertEqual(recorder.sent, [moveTile("desk.tile.b/b1", 3008.5, 0), moveTile("desk.tile.b/b1", 2560, -120)])
    }

    func testMoveNeedsATileAndFiniteValues() {
        let recorder = Recorder()
        recorder.actions.move("", x: 1, y: 2)
        recorder.actions.move("desk.tile.a/a1", x: .nan, y: 2)
        recorder.actions.move("desk.tile.a/a1", x: 1, y: .infinity)
        XCTAssertTrue(recorder.sent.isEmpty)
    }

    func testToolbarButtonsSendMenuActionOnTheDraftKey() {
        let recorder = Recorder()
        let view = conflicted()
        for button in [view.autoArrange, view.revert, view.loadTheirs, view.applyMine] {
            recorder.actions.press(button, in: view)
        }
        recorder.actions.close(.cancel, view)
        XCTAssertTrue(recorder.shown.isEmpty)
        XCTAssertEqual(recorder.sent, ["auto_arrange", "revert", "load_theirs", "apply_mine", "cancel"].map(menuAction))
    }

    func testApplyFollowsTheViewsEnabledState() {
        let recorder = Recorder()
        var view = draft()
        recorder.actions.press(view.apply, in: view)
        XCTAssertTrue(recorder.sent.isEmpty, "Rust blocked Apply: nothing is sent")

        view.apply = action("apply", "Apply", role: .primary)
        recorder.actions.press(view.apply, in: view)
        XCTAssertEqual(recorder.sent, [menuAction("apply")])

        // Revert of an unmodified draft is disabled too.
        let clean = draft(modified: false)
        recorder.sent = []
        recorder.actions.press(clean.revert, in: clean)
        XCTAssertTrue(recorder.sent.isEmpty)
    }

    func testPlacePutsTheLabelTilesMacBesideAnother() {
        let recorder = Recorder()
        let view = draft(modified: false)
        let tile = view.tiles[2]
        let options = ArrangementPresentation.places(tile)
        XCTAssertEqual(options.map(\.label), ["Right of Mac-A", "Left of Mac-A", "Above Mac-A", "Below Mac-A"])
        recorder.actions.place(tile, options[0])
        recorder.actions.place(tile, options[3])
        XCTAssertEqual(recorder.sent, [
            .desk(Muster_App_DeskIntent.with {
                $0.op = .place(Muster_V1_DeskPlace.with { $0.deviceID = "b"; $0.side = .right; $0.of = "a" })
            }),
            .desk(Muster_App_DeskIntent.with {
                $0.op = .place(Muster_V1_DeskPlace.with { $0.deviceID = "b"; $0.side = .below; $0.of = "a" })
            }),
        ])
    }

    func testPlacesAreEnabledAsTheViewSays() {
        let recorder = Recorder()
        let view = draft(modified: true)
        let tile = view.tiles[2]
        let options = ArrangementPresentation.places(tile)
        XCTAssertFalse(options.isEmpty)
        for option in options {
            XCTAssertFalse(option.enabled)
            recorder.actions.place(tile, option)
        }
        XCTAssertTrue(recorder.sent.isEmpty)
    }

    func testOnlyLabelTilesOfferPlaces() {
        var tile = draft().tiles[1]
        XCTAssertTrue(ArrangementPresentation.places(tile).isEmpty)
        // Even if a tile that is not its Mac's label carried places.
        tile.places = draft().tiles[0].places
        XCTAssertTrue(ArrangementPresentation.places(tile).isEmpty)
    }

    // MARK: Showing and closing

    func testTheSheetShowsOverSharedMacsWhileTheDraftIsOpen() {
        var desk = Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.draft = draft()
        }
        XCTAssertTrue(ArrangementPresentation.shows(desk, on: .sharedMacs))
        XCTAssertFalse(ArrangementPresentation.shows(desk, on: .displays))
        desk.clearDraft()
        XCTAssertFalse(ArrangementPresentation.shows(desk, on: .sharedMacs))
    }

    func testCancelAndEscapeCloseTheDraft() {
        let recorder = Recorder()
        recorder.actions.close(.cancel, draft())
        XCTAssertEqual(recorder.sent, [menuAction("cancel")])
    }

    func testClosingTheWindowKeepsTheDraft() {
        let recorder = Recorder()
        let desk = Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.draft = draft()
        }
        recorder.actions.close(.window, desk.draft)
        XCTAssertTrue(recorder.sent.isEmpty, "the draft survives a closed window")
        XCTAssertTrue(ArrangementPresentation.shows(desk, on: .sharedMacs), "and the sheet is back with the window")
    }

    // MARK: Accessibility and drawing

    func testTilesSpeakRustsAdjacencySentence() {
        let view = draft()
        XCTAssertEqual(view.tiles.map(ArrangementPresentation.spokenLabel), [
            "Studio Display is left of Mac-B",
            "Built-in Display is below Studio Display",
            "LG UltraFine is right of Mac-A",
            "Display 1 touches no other display",
        ])
        var unplaced = view.tiles[1]
        unplaced.a11YPosition = ""
        XCTAssertEqual(ArrangementPresentation.spokenLabel(unplaced), "Built-in Display")
    }

    func testSpokenValueNamesTheMacAndThePointer() {
        let view = draft()
        XCTAssertEqual(ArrangementPresentation.spokenValue(view.tiles[0]), "This Mac")
        XCTAssertEqual(ArrangementPresentation.spokenValue(view.tiles[1]), "")
        XCTAssertEqual(ArrangementPresentation.spokenValue(view.tiles[2]),
                       "Mac-B, " + String(localized: "Pointer is here"))
    }

    func testIssuesOutlineTheirTilesInTheWorstTone() {
        let view = draft()
        XCTAssertEqual(ArrangementPresentation.issueTone("desk.tile.c/c1", in: view), .failed)
        XCTAssertNil(ArrangementPresentation.issueTone("desk.tile.b/b1", in: view), "a PLAIN issue only informs")
        XCTAssertNil(ArrangementPresentation.issueTone("desk.tile.a/a1", in: view))
        var attention = view
        attention.issues.removeFirst()
        XCTAssertEqual(ArrangementPresentation.issueTone("desk.tile.c/c1", in: attention), .attention)
        XCTAssertEqual(ArrangementPresentation.symbol(.failed), "xmark.octagon.fill")
        XCTAssertEqual(ArrangementPresentation.symbol(.attention), "exclamationmark.triangle.fill")
        XCTAssertEqual(ArrangementPresentation.symbol(.plain), "info.circle")
    }

    func testIdentitySlotsWrapAfterSix() {
        XCTAssertEqual(ArrangementPalette.rgb(0, dark: false), 0x3F4BA8)
        XCTAssertEqual(ArrangementPalette.rgb(1, dark: true), 0x5CCFCF)
        XCTAssertEqual(ArrangementPalette.rgb(7, dark: false), ArrangementPalette.rgb(1, dark: false))
    }

    // MARK: Structure

    func testSheetPartsInOrder() {
        XCTAssertEqual(ArrangementPresentation.parts(draft()), [.header, .canvas, .issues, .footer])
        XCTAssertEqual(ArrangementPresentation.parts(conflicted()), [.header, .conflict, .canvas, .footer])
    }

    func testButtonsAreTheDraftsOwnInTheirBars() {
        let view = draft()
        let buttons = ArrangementPresentation.buttons(view, editingField: false)
        XCTAssertEqual(buttons.map(\.id), ["arrangement-auto-arrange", "arrangement-revert",
                                           "arrangement-cancel", "arrangement-apply"])
        XCTAssertEqual(buttons.map(\.bar), [.header, .header, .footer, .footer])
        XCTAssertEqual(buttons.map(\.action), [view.autoArrange, view.revert, view.cancel, view.apply])
        // Escape is Cancel and Return is Apply.
        XCTAssertEqual(buttons.map(\.shortcut), [.none, .none, .cancelAction, .defaultAction])
        // Pressing Cancel is closing the draft.
        let pressed = Recorder()
        pressed.actions.press(buttons[2].action, in: view)
        let closed = Recorder()
        closed.actions.close(.cancel, view)
        XCTAssertEqual(pressed.sent, closed.sent)
    }

    func testReturnLeavesApplyWhileAFieldIsEdited() {
        let buttons = ArrangementPresentation.buttons(draft(), editingField: true)
        XCTAssertEqual(buttons.first(where: { $0.id == "arrangement-apply" })?.shortcut, ArrangementButton.Shortcut.none)
        XCTAssertEqual(buttons.first(where: { $0.id == "arrangement-cancel" })?.shortcut, .cancelAction)
    }

    func testConflictBannerOffersLoadTheirsAndApplyMine() {
        let view = conflicted()
        let buttons = ArrangementPresentation.buttons(view, editingField: false)
        let banner = buttons.filter { $0.bar == .conflict }
        XCTAssertEqual(banner.map(\.id), ["arrangement-load-theirs", "arrangement-apply-mine"])
        XCTAssertTrue(banner.allSatisfy(\.action.enabled))
        // Apply waits: the conflict is its reason.
        XCTAssertEqual(ArrangementPresentation.applyReason(view), "Mac-C changed the arrangement")
        // Without a conflict there is no banner, whatever else is set.
        var settled = view
        settled.conflict = ""
        XCTAssertTrue(ArrangementPresentation.buttons(settled, editingField: false).allSatisfy { $0.bar != .conflict })
    }

    func testApplyIsDrawnAsRustEnablesIt() {
        var view = draft()
        var apply = ArrangementPresentation.buttons(view, editingField: false).last
        XCTAssertEqual(apply?.id, "arrangement-apply")
        XCTAssertEqual(apply?.action.enabled, false)
        XCTAssertEqual(ArrangementPresentation.applyReason(view), "Fix the issues above first")

        view.issues = []
        view.apply = action("apply", "Apply", role: .primary)
        apply = ArrangementPresentation.buttons(view, editingField: false).last
        XCTAssertEqual(apply?.action.enabled, true)
        XCTAssertEqual(ArrangementPresentation.applyReason(view), "")

        // An unmodified draft's Apply is disabled without a reason.
        view.apply = action("apply", "Apply", role: .primary, enabled: false)
        XCTAssertEqual(ArrangementPresentation.applyReason(view), "")
    }

    /// The sheet lays out in a window at its minimum size and at a larger
    /// one, with and without a conflict, and laying out sends nothing.
    @MainActor
    func testSheetLaysOutAndSendsNothing() {
        let minimum = ArrangementSheet.minimumSize
        for view in [draft(), conflicted(), draft(modified: false)] {
            for size in [minimum, CGSize(width: 960, height: 640)] {
                let recorder = Recorder()
                let host = NSHostingView(rootView: ArrangementSheet(draft: view, send: { recorder.sent.append($0) }))
                let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled],
                                      backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false
                window.contentView = host
                host.frame = NSRect(origin: .zero, size: size)
                host.layoutSubtreeIfNeeded()
                XCTAssertGreaterThanOrEqual(host.fittingSize.width, minimum.width - 1)
                XCTAssertGreaterThanOrEqual(host.fittingSize.height, minimum.height - 1)
                XCTAssertTrue(recorder.sent.isEmpty, "laying out sends nothing")
                XCTAssertTrue(recorder.shown.isEmpty)
                window.close()
            }
        }
    }
}
#endif
