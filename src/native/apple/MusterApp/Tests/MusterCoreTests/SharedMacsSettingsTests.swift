// Settings › Shared Macs (archived ADR 0438 §2, §3, §5): which sections show, what
// each control sends, that a confirmed button asks before it sends and
// presents after, that the panel's mini map sends through the page, and that
// Arrange… brings the arrangement sheet over the page through Rust.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI
import XCTest
@testable import MusterUI

final class SharedMacsSettingsTests: XCTestCase {
    /// What a control sent, and the confirmations it showed.
    private final class Recorder {
        var sent: [Intent.OneOf_It] = []
        var shown: [SettingsConfirmation] = []
        lazy var actions = SettingsActions(send: { self.sent.append($0) }, present: { self.shown.append($0) })
    }

    private func action(_ id: String, _ label: String, role: Muster_App_ActionRole = .secondary,
                        confirm: Muster_App_Confirm? = nil, enabled: Bool = true) -> Muster_App_PanelAction {
        Muster_App_PanelAction.with {
            $0.id = id
            $0.label = label
            $0.role = role
            $0.enabled = enabled
            if let confirm { $0.confirm = confirm }
        }
    }

    private func line(_ state: Muster_App_AccessState, _ tone: Muster_App_Tone, _ text: String) -> Muster_App_AccessLine {
        Muster_App_AccessLine.with { $0.state = state; $0.tone = tone; $0.text = text }
    }

    /// The mini map's layout with Arrange…, as app-core projects it while a
    /// Mac is shared.
    private func layout(arrange enabled: Bool = true) -> Muster_App_DeskLayoutView {
        Muster_App_DeskLayoutView.with {
            $0.key = "desk.layout"
            $0.tiles = [Muster_App_DeskTileView.with {
                $0.key = "desk.tile.a/a1"
                $0.deviceID = "a"
                $0.uuid = "a1"
                $0.rect = Muster_V1_DeskRect.with { $0.width = 2560; $0.height = 1440 }
                $0.title = "Studio Display"
                $0.macLabel = "This Mac"
                $0.thisMac = true
                $0.labelTile = true
            }]
            $0.extent = Muster_V1_DeskRect.with { $0.width = 2560; $0.height = 1440 }
            $0.arrange = Muster_App_PanelAction.with {
                $0.id = "arrange"
                $0.label = "Arrange…"
                $0.role = .secondary
                $0.enabled = enabled
                $0.disabledReason = enabled ? "" : "Add a Mac first"
                $0.presentation = .raiseMainWindow
            }
        }
    }

    /// The arrangement draft Rust opens after Arrange….
    private func draft() -> Muster_App_DeskDraftView {
        Muster_App_DeskDraftView.with {
            $0.key = "desk.draft"
            $0.tiles = layout().tiles
            $0.extent = layout().extent
            $0.apply = action("apply", "Apply", role: .primary, enabled: false)
            $0.cancel = action("cancel", "Cancel")
            $0.revert = action("revert", "Revert", enabled: false)
            $0.autoArrange = action("auto_arrange", "Auto Arrange")
        }
    }

    /// A view as app-core projects it with two added Macs, one candidate, a
    /// missing permission and the layout.
    private func sharing() -> Muster_App_DeskView {
        let remove = Muster_App_Confirm.with {
            $0.title = "Remove Mac-B?"
            $0.message = "Mac-B will no longer be able to use this Mac's keyboard and mouse."
            $0.confirmLabel = "Remove"
            $0.cancelLabel = "Cancel"
        }
        let add = Muster_App_Confirm.with {
            $0.title = "Add Mac-C?"
            $0.message = "Mac-C will be able to use this Mac's keyboard and mouse."
            $0.confirmLabel = "Add"
            $0.cancelLabel = "Cancel"
        }
        let share = Muster_App_Confirm.with {
            $0.title = "Share with Mac-D?"
            $0.message = "Mac-D will be able to use this Mac's keyboard and mouse and share its clipboard."
            $0.confirmLabel = "Share"
            $0.cancelLabel = "Cancel"
        }
        return Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.mode = .ready
            $0.tone = .plain
            $0.status = "Ready · 2 Macs"
            $0.enabled = true
            $0.switchLabel = "Share with other Macs"
            $0.switchCaption = "Keyboard and mouse, and the clipboard"
            $0.switchEditable = true
            $0.concealedNote = "Items a password manager marks as concealed are never shared"
            $0.releaseChord = "⌃⌥⇧X"
            $0.releaseLine = "⌃⌥⇧X returns your keyboard and mouse to this Mac"
            $0.members = [
                Muster_App_DeskMemberRow.with {
                    $0.key = "desk.member.b"
                    $0.deviceID = "b"
                    $0.name = "Mac-B"
                    $0.presence = .online
                    $0.presenceText = "Online"
                    $0.share = true
                    $0.shareLabel = "Share with Mac-B"
                    $0.shareAction = action("share_off", "Share with Mac-B")
                    $0.inbound = line(.full, .success, "Mac-B can use this Mac")
                    $0.outbound = line(.full, .success, "This Mac can use Mac-B")
                    $0.summary = line(.full, .success, "Both ways")
                    $0.pathLabel = "Direct · 2 ms"
                    $0.actions = [action("remove", "Remove from Shared Macs…", role: .destructive, confirm: remove)]
                },
                Muster_App_DeskMemberRow.with {
                    $0.key = "desk.member.d"
                    $0.deviceID = "d"
                    $0.name = "Mac-D"
                    $0.presence = .offline
                    $0.presenceText = "Offline"
                    $0.share = false
                    $0.shareLabel = "Share with Mac-D"
                    $0.shareAction = action("share_on", "Share with Mac-D", role: .primary, confirm: share)
                    $0.inbound = line(.notShared, .plain, "Not shared with Mac-D")
                    $0.outbound = line(.notShared, .plain, "Not shared with Mac-D")
                },
            ]
            $0.panelMembers = 2
            $0.layout = layout()
            $0.candidates = [Muster_App_DeskCandidateRow.with {
                $0.key = "desk.candidate.c"
                $0.deviceID = "c"
                $0.name = "Mac-C"
                $0.detail = "Mac-C added this Mac"
                $0.invitedMe = true
                $0.add = action("add", "Add…", role: .primary, confirm: add)
            }]
            $0.permissions = [Muster_App_PermissionRow.with {
                $0.key = "desk.permission.accessibility"
                $0.kind = .accessibility
                $0.state = .missing
                $0.title = "Accessibility"
                $0.stateText = "Not allowed"
                $0.neededFor = "Needed to share this keyboard and mouse"
                $0.holderName = "musterd"
                $0.holderPath = "/Applications/Muster.app/Contents/MacOS/musterd"
                $0.instruction = "In System Settings, turn on musterd."
                $0.required = true
                $0.tone = .failed
                $0.fixes = [
                    action("request", "Request Access", role: .primary),
                    action("open_settings", "Open System Settings"),
                    action("copy_path", "Copy Path"),
                ]
            }]
            $0.allowRelay = false
            $0.interface = "auto"
            $0.interfaceOptions = [
                Muster_App_DeskChoice.with { $0.value = "auto"; $0.label = "Automatic"; $0.detail = "Prefers Thunderbolt" },
                Muster_App_DeskChoice.with { $0.value = "thunderbolt"; $0.label = "Thunderbolt" },
                Muster_App_DeskChoice.with { $0.value = "wifi"; $0.label = "Wi-Fi" },
                Muster_App_DeskChoice.with { $0.value = "ethernet"; $0.label = "Ethernet" },
                Muster_App_DeskChoice.with { $0.value = "peerlink"; $0.label = "PeerLink" },
            ]
        }
    }

    /// The view app-core sends before musterd answers (archived ADR 0436 §2.4).
    private func loading() -> Muster_App_DeskView {
        Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.loading = true
            $0.loadingText = "Checking sharing…"
            $0.switchLabel = "Share with other Macs"
            $0.switchEditable = false
            $0.concealedNote = "Items a password manager marks as concealed are never shared"
        }
    }

    // MARK: Sections

    func testSectionsInOrder() {
        XCTAssertEqual(SharedMacsSettings.sections(sharing()),
                       [.thisMac, .arrangement, .members, .candidates, .options, .release, .permissions])
    }

    func testLoadingShowsOnlyThisMac() {
        XCTAssertEqual(SharedMacsSettings.sections(loading()), [.thisMac])
    }

    func testEmptyListsLeaveTheirSectionsOut() {
        var desk = sharing()
        desk.members = []
        desk.candidates = []
        desk.permissions = []
        XCTAssertEqual(SharedMacsSettings.sections(desk), [.thisMac, .arrangement, .options, .release])
    }

    /// The Release line is Rust's sentence (archived ADR 0436 §2.7); without one,
    /// as before musterd answers, the section waits even with the chord
    /// known.
    func testReleaseShowsRustsLine() {
        var desk = sharing()
        XCTAssertTrue(SharedMacsSettings.sections(desk).contains(.release))
        desk.releaseLine = ""
        XCTAssertFalse(SharedMacsSettings.sections(desk).contains(.release))
    }

    // MARK: The mini map

    @MainActor
    func testMiniMapDrawsWhileRustProjectsATile() {
        var desk = sharing()
        XCTAssertTrue(SharedMacsSettings.drawsMap(desk))
        desk.layout.tiles = []
        XCTAssertFalse(SharedMacsSettings.drawsMap(desk))
        desk.clearLayout()
        XCTAssertFalse(SharedMacsSettings.drawsMap(desk))
    }

    /// The page's map is the panel's view at 160 pt, sending through the
    /// page: a click is Arrange… on the layout's key, and a tile's Stop
    /// Sharing asks through the page's alert first, then goes with the
    /// tile's key.
    @MainActor
    func testMiniMapSendsThroughThePage() throws {
        func menuAction(_ row: String, _ id: String) -> Intent.OneOf_It {
            .menuAction(Muster_App_MenuAction.with { $0.rowKey = row; $0.actionID = id })
        }
        let recorder = Recorder()
        let layout = SharedMacsSectionTests.layout()
        let map = SharedMacsMiniMap(layout: layout, press: { recorder.actions.press($0, row: $1) },
                                    height: SharedMacsMiniMap.settingsHeight)
        map.activate()
        XCTAssertEqual(recorder.sent, [menuAction("desk.layout", "arrange")])

        let tile = layout.tiles[1]
        XCTAssertEqual(SharedMacsMiniMap.menu(tile).map(\.label), ["Arrange…", "Stop Sharing with Mac-B…"])
        let stop = try XCTUnwrap(tile.actions.first { $0.hasConfirm })
        map.pressTile(stop, tile)
        XCTAssertEqual(recorder.sent.count, 1, "Stop Sharing asks first")
        let confirmation = try XCTUnwrap(recorder.shown.first)
        recorder.actions.confirm(confirmation)
        XCTAssertEqual(recorder.sent.last, menuAction("desk.tile.b/2", stop.id))
    }

    // MARK: Arrange…

    func testArrangeShowsOnlyWhileRustProjectsItsLayout() {
        var desk = sharing()
        XCTAssertEqual(SharedMacsSettings.arrange(desk)?.id, "arrange")
        // Disabled ("Add a Mac first") it still shows, with its reason.
        desk.layout = layout(arrange: false)
        XCTAssertEqual(SharedMacsSettings.arrange(desk)?.disabledReason, "Add a Mac first")
        XCTAssertTrue(SharedMacsSettings.sections(desk).contains(.arrangement))
        desk.layout.clearArrange()
        XCTAssertNil(SharedMacsSettings.arrange(desk))
        XCTAssertFalse(SharedMacsSettings.sections(desk).contains(.arrangement))
        desk.clearLayout()
        XCTAssertNil(SharedMacsSettings.arrange(desk))
        XCTAssertFalse(SharedMacsSettings.sections(desk).contains(.arrangement))
    }

    func testArrangeSendsMenuActionOnTheLayoutKey() throws {
        let recorder = Recorder()
        let desk = sharing()
        let arrange = try XCTUnwrap(SharedMacsSettings.arrange(desk))
        recorder.actions.press(arrange, row: desk.layout.key)
        XCTAssertTrue(recorder.shown.isEmpty)
        XCTAssertEqual(recorder.sent, [.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = "desk.layout"
            $0.actionID = "arrange"
        })])
        recorder.sent = []
        recorder.actions.press(try XCTUnwrap(SharedMacsSettings.arrange(Muster_App_DeskView.with {
            $0.layout = layout(arrange: false)
        })), row: "desk.layout")
        XCTAssertTrue(recorder.sent.isEmpty, "a disabled Arrange… sends nothing")
    }

    /// Rust answers Arrange… with the draft and a new target on Shared
    /// Macs; the page Swift shows follows the target and the sheet shows
    /// over it, from any page.
    func testRustsAnswerToArrangeShowsTheSheetOverSharedMacs() {
        let visible: [SettingsCategory] = [.general, .sharedMacs, .displays]
        var navigation = SettingsNavigation()
        navigation.apply(Muster_App_SettingsTarget.with { $0.section = .displays; $0.id = 1 })
        var desk = sharing()
        XCTAssertFalse(ArrangementPresentation.shows(desk, on: navigation.shown(in: visible)))

        desk.draft = draft()
        // The draft alone does not cover another page.
        XCTAssertFalse(ArrangementPresentation.shows(desk, on: navigation.shown(in: visible)))
        navigation.apply(Muster_App_SettingsTarget.with { $0.section = .sharedMacs; $0.id = 2 })
        XCTAssertEqual(navigation.shown(in: visible), .sharedMacs)
        XCTAssertTrue(ArrangementPresentation.shows(desk, on: navigation.shown(in: visible)))

        // Cancel, Escape or an accepted Apply: Rust drops the draft.
        desk.clearDraft()
        XCTAssertFalse(ArrangementPresentation.shows(desk, on: navigation.shown(in: visible)))
    }

    // MARK: What controls send

    /// "Share with {mac}" presses Rust's `share_action` either way: turning
    /// a share off is sent at once; turning one on shows Rust's Confirm,
    /// never "don't ask again", and only its confirm button sends. Nothing
    /// sends `set_share`, so Settings has no one-click grant.
    func testShareSwitchAsksBeforeSharingAndStopsAtOnce() throws {
        let recorder = Recorder()
        let members = sharing().members
        recorder.actions.flipShare(members[0])
        XCTAssertTrue(recorder.shown.isEmpty)
        XCTAssertEqual(recorder.sent, [.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = "desk.member.b"
            $0.actionID = "share_off"
        })])

        recorder.sent = []
        recorder.actions.flipShare(members[1])
        XCTAssertTrue(recorder.sent.isEmpty, "turning a share on asks first")
        let asked = try XCTUnwrap(recorder.shown.first)
        XCTAssertEqual(asked.title, "Share with Mac-D?")
        XCTAssertEqual(asked.confirmLabel, "Share")
        XCTAssertFalse(asked.action.confirm.offerDontAsk)
        XCTAssertFalse(asked.destructive)
        recorder.actions.confirm(asked)
        XCTAssertEqual(recorder.sent, [.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = "desk.member.d"
            $0.actionID = "share_on"
        })])

        // No action from Rust: the switch sends nothing.
        var bare = members[1]
        bare.clearShareAction()
        recorder.sent = []
        recorder.shown = []
        recorder.actions.flipShare(bare)
        XCTAssertTrue(recorder.sent.isEmpty && recorder.shown.isEmpty)
    }

    func testThisMacSwitchAndRelaySendTheirIntents() {
        let recorder = Recorder()
        recorder.actions.setEnabled(false)
        recorder.actions.setAllowRelay(true)
        XCTAssertEqual(recorder.sent, [
            .desk(Muster_App_DeskIntent.with { $0.op = .setEnabled(false) }),
            .desk(Muster_App_DeskIntent.with { $0.op = .setAllowRelay(true) }),
        ])
    }

    /// Every selection is sent as chosen, the selected value too: app-core
    /// alone drops a choice that changes nothing (archived ADR 0436 §5).
    func testInterfacePickerSendsEverySelection() {
        let recorder = Recorder()
        recorder.actions.setInterface("auto")
        recorder.actions.setInterface("thunderbolt")
        XCTAssertEqual(recorder.sent, [
            .desk(Muster_App_DeskIntent.with { $0.op = .setInterface("auto") }),
            .desk(Muster_App_DeskIntent.with { $0.op = .setInterface("thunderbolt") }),
        ])
    }

    func testInterfacePickerOffersEveryChoiceAndShowsTheChosenDetail() {
        var desk = sharing()
        XCTAssertEqual(desk.interfaceOptions.map(\.value), ["auto", "thunderbolt", "wifi", "ethernet", "peerlink"])
        XCTAssertEqual(SharedMacsSettings.interfaceDetail(desk), "Prefers Thunderbolt")
        desk.interface = "wifi"
        XCTAssertEqual(SharedMacsSettings.interfaceDetail(desk), "")
    }

    func testButtonWithoutConfirmSendsMenuActionWithItsRowKey() {
        let recorder = Recorder()
        let fix = sharing().permissions[0].fixes[2]
        recorder.actions.press(fix, row: "desk.permission.accessibility")
        XCTAssertTrue(recorder.shown.isEmpty)
        XCTAssertEqual(recorder.sent, [.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = "desk.permission.accessibility"
            $0.actionID = "copy_path"
        })])
    }

    func testConfirmedButtonAsksFirstAndSendsOnlyOnConfirm() throws {
        let recorder = Recorder()
        let member = sharing().members[0]
        recorder.actions.press(member.actions[0], row: member.key)
        XCTAssertTrue(recorder.sent.isEmpty)
        let confirmation = try XCTUnwrap(recorder.shown.first)
        XCTAssertEqual(confirmation.title, "Remove Mac-B?")
        XCTAssertEqual(confirmation.confirmLabel, "Remove")
        XCTAssertEqual(confirmation.cancelLabel, "Cancel")
        XCTAssertTrue(confirmation.destructive)

        recorder.actions.confirm(confirmation)
        XCTAssertEqual(recorder.sent, [.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = "desk.member.b"
            $0.actionID = "remove"
        })])
    }

    func testAddNeverSendsDontAsk() throws {
        let recorder = Recorder()
        var candidate = sharing().candidates[0]
        // Even if a Confirm offered it, Settings has no "don't ask again".
        candidate.add.confirm.offerDontAsk = true
        recorder.actions.press(candidate.add, row: candidate.key)
        let confirmation = try XCTUnwrap(recorder.shown.first)
        XCTAssertFalse(confirmation.destructive)
        recorder.actions.confirm(confirmation)
        guard case .menuAction(let sent)? = recorder.sent.first else { return XCTFail("no menu_action") }
        XCTAssertEqual(sent.rowKey, "desk.candidate.c")
        XCTAssertEqual(sent.actionID, "add")
        XCTAssertFalse(sent.dontAsk)
    }

    func testDisabledButtonSendsNothing() {
        let recorder = Recorder()
        recorder.actions.press(action("add", "Add…", enabled: false), row: "desk.candidate.c")
        XCTAssertTrue(recorder.sent.isEmpty)
        XCTAssertTrue(recorder.shown.isEmpty)
    }

    func testMissingCancelLabelFallsBackToCatalogText() {
        let confirmation = SettingsConfirmation(
            row: "desk", action: action("x", "Go", confirm: Muster_App_Confirm.with { $0.title = "Sure?" }))
        XCTAssertEqual(confirmation.cancelLabel, String(localized: "Cancel"))
        XCTAssertEqual(confirmation.confirmLabel, "Go")
    }

    /// A sent button does what its presentation asks, as the panel's do: a
    /// confirmed one only once confirmed, and a disabled one never.
    func testSentButtonPresentsAfterSending() throws {
        var log: [String] = []
        var asked: SettingsConfirmation?
        let actions = SettingsActions(send: { _ in log.append("send") }, present: { asked = $0 },
                                      raise: { log.append($0 == .raiseMainWindow ? "raise" : "none") })
        var manage = action("manage", "Manage…")
        manage.presentation = .raiseMainWindow
        actions.press(manage, row: "desk")
        XCTAssertEqual(log, ["send", "raise"])

        log = []
        actions.press(action("copy_path", "Copy Path"), row: "desk.permission.accessibility")
        XCTAssertEqual(log, ["send", "none"])

        log = []
        var asking = manage
        asking.confirm = Muster_App_Confirm.with { $0.title = "Open Settings?" }
        actions.press(asking, row: "desk")
        XCTAssertEqual(log, [], "nothing goes before the confirmation")
        actions.confirm(try XCTUnwrap(asked))
        XCTAssertEqual(log, ["send", "raise"])

        log = []
        manage.enabled = false
        actions.press(manage, row: "desk")
        XCTAssertEqual(log, [])
    }

    func testSidebarChoiceSendsOpenSettings() {
        let recorder = Recorder()
        recorder.actions.open(.sharedMacs)
        XCTAssertEqual(recorder.sent, [.openSettings(Muster_App_OpenSettings.with { $0.section = .sharedMacs })])
    }

    // MARK: Layout

    /// The page lays out at Settings width with every section, taller than
    /// the loading view, and laying it out sends nothing.
    @MainActor
    func testPageLaysOut() {
        func height(_ desk: Muster_App_DeskView) -> CGFloat {
            let recorder = Recorder()
            let page = VStack(alignment: .leading) { SharedMacsSettings(desk: desk, actions: recorder.actions) }
                .frame(width: 560)
            let host = NSHostingView(rootView: page)
            host.frame = NSRect(origin: .zero, size: host.fittingSize)
            let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = host
            host.layoutSubtreeIfNeeded()
            defer { window.close() }
            XCTAssertTrue(recorder.sent.isEmpty, "laying out sends nothing")
            XCTAssertTrue(recorder.shown.isEmpty, "laying out asks nothing")
            XCTAssertEqual(host.fittingSize.width, 560, accuracy: 1)
            return host.fittingSize.height
        }
        let waiting = height(loading())
        let full = height(sharing())
        XCTAssertGreaterThan(waiting, 0)
        XCTAssertGreaterThan(full, waiting)
    }

    /// app-core as far as Arrange… needs it: what Swift sent, the view and
    /// the page Rust holds.
    @MainActor
    private final class Core: ObservableObject {
        @Published var desk: Muster_App_DeskView
        @Published var navigation = SettingsNavigation()
        var sent: [Intent.OneOf_It] = []
        lazy var actions = SettingsActions(send: { self.sent.append($0) }, present: { _ in })

        init(_ desk: Muster_App_DeskView) {
            self.desk = desk
        }
    }

    /// The Settings detail as `SettingsView` wires it on a Mac: the page
    /// Rust holds, with the arrangement sheet attached over it.
    private struct SettingsHarness: View {
        static let visible: [SettingsCategory] = [.general, .sharedMacs]
        @ObservedObject var core: Core

        var body: some View {
            let page = core.navigation.shown(in: Self.visible)
            Form {
                if page == .sharedMacs {
                    SharedMacsSettings(desk: core.desk, actions: core.actions)
                }
            }
            .formStyle(.grouped)
            .arrangementSheet(core.desk, on: page, send: { core.sent.append($0) })
        }
    }

    /// Arrange… on the page sends its intent; Rust's answer (the draft and
    /// Shared Macs) puts the sheet over the window, sending nothing more;
    /// and the sheet goes when Rust drops the draft.
    @MainActor
    func testArrangeBringsTheSheetOverThePageAndRustClosesIt() throws {
        _ = NSApplication.shared
        let core = Core(sharing())
        core.navigation.apply(Muster_App_SettingsTarget.with { $0.section = .sharedMacs; $0.id = 1 })
        let host = NSHostingView(rootView: SettingsHarness(core: core))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 860, height: 740), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        window.makeKeyAndOrderFront(nil)
        defer {
            window.orderOut(nil)
            window.close()
        }
        func pump(until done: () -> Bool) {
            let deadline = Date(timeIntervalSinceNow: 2)
            repeat {
                RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05))
            } while !done() && Date() < deadline
        }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.2))
        XCTAssertNil(window.attachedSheet)
        XCTAssertTrue(core.sent.isEmpty, "showing the page sends nothing")

        let arrange = try XCTUnwrap(SharedMacsSettings.arrange(core.desk))
        core.actions.press(arrange, row: core.desk.layout.key)
        XCTAssertEqual(core.sent, [.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = "desk.layout"
            $0.actionID = "arrange"
        })])

        core.desk.draft = draft()
        core.navigation.apply(Muster_App_SettingsTarget.with { $0.section = .sharedMacs; $0.id = 2 })
        pump { window.attachedSheet != nil }
        XCTAssertNotNil(window.attachedSheet, "the sheet is over the Settings window")
        XCTAssertEqual(core.sent.count, 1, "showing the sheet sends nothing: \(core.sent)")

        core.desk.clearDraft()
        pump { window.attachedSheet == nil }
        XCTAssertNil(window.attachedSheet, "Rust's dropped draft closes the sheet")
        XCTAssertEqual(core.sent.count, 1, "closing the sheet sends nothing: \(core.sent)")
    }
}
#endif
