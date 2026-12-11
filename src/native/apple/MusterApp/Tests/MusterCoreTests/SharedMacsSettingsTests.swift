// Settings › Shared Macs (ADR 0438 §2, §3): which sections show, what each
// control sends, and that a confirmed button asks before it sends.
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

    /// A view as app-core projects it with two added Macs, one candidate and
    /// a missing permission.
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
            $0.members = [
                Muster_App_DeskMemberRow.with {
                    $0.key = "desk.member.b"
                    $0.deviceID = "b"
                    $0.name = "Mac-B"
                    $0.presence = .online
                    $0.share = true
                    $0.shareLabel = "Share with Mac-B"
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
                    $0.share = false
                    $0.shareLabel = "Share with Mac-D"
                    $0.inbound = line(.notShared, .plain, "Not shared with Mac-D")
                    $0.outbound = line(.notShared, .plain, "Not shared with Mac-D")
                },
            ]
            $0.panelMembers = 2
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

    /// The view app-core sends before musterd answers (ADR 0436 §2.4).
    private func loading() -> Muster_App_DeskView {
        Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.loading = true
            $0.switchLabel = "Share with other Macs"
            $0.switchEditable = false
            $0.concealedNote = "Items a password manager marks as concealed are never shared"
        }
    }

    // MARK: Sections

    func testSectionsInOrder() {
        XCTAssertEqual(SharedMacsSettings.sections(sharing()),
                       [.thisMac, .members, .candidates, .options, .release, .permissions])
    }

    func testLoadingShowsOnlyThisMac() {
        XCTAssertEqual(SharedMacsSettings.sections(loading()), [.thisMac])
    }

    func testEmptyListsLeaveTheirSectionsOut() {
        var desk = sharing()
        desk.members = []
        desk.candidates = []
        desk.permissions = []
        XCTAssertEqual(SharedMacsSettings.sections(desk), [.thisMac, .options, .release])
    }

    // MARK: What controls send

    func testShareSwitchSendsSetShareWithoutAsking() {
        let recorder = Recorder()
        let member = sharing().members[0]
        recorder.actions.setShare(member, on: false)
        XCTAssertTrue(recorder.shown.isEmpty)
        XCTAssertEqual(recorder.sent, [.desk(Muster_App_DeskIntent.with {
            $0.op = .setShare(Muster_App_DeskShare.with { $0.deviceID = "b"; $0.on = false })
        })])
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

    func testInterfaceIsSentOnlyOnARealChange() {
        let recorder = Recorder()
        recorder.actions.setInterface("auto", from: "auto")
        recorder.actions.setInterface("", from: "auto")
        XCTAssertTrue(recorder.sent.isEmpty)
        recorder.actions.setInterface("thunderbolt", from: "auto")
        XCTAssertEqual(recorder.sent, [.desk(Muster_App_DeskIntent.with { $0.op = .setInterface("thunderbolt") })])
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

    func testSidebarChoiceSendsOpenSettings() {
        let recorder = Recorder()
        recorder.actions.open(.sharedMacs)
        XCTAssertEqual(recorder.sent, [.openSettings(Muster_App_OpenSettings.with { $0.section = .sharedMacs })])
    }

    // MARK: Colours

    func testPermissionTone() {
        var row = sharing().permissions[0]
        XCTAssertEqual(SharedMacsSettings.tone(row), .failed)
        row.required = false
        XCTAssertEqual(SharedMacsSettings.tone(row), .attention)
        row.state = .restartRequired
        XCTAssertEqual(SharedMacsSettings.tone(row), .attention)
        row.state = .granted
        XCTAssertEqual(SharedMacsSettings.tone(row), .success)
        row.state = .unknown
        XCTAssertEqual(SharedMacsSettings.tone(row), .plain)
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
}
#endif
