// Settings › Access to this device and Member permissions (ADR 0438 §6):
// the Access draft ignores sharing, and the one Shared Macs tile shows
// Rust's count and sends Manage….
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI
import XCTest
@testable import MusterUI

final class AccessAndMembersSettingsTests: XCTestCase {
    private final class Recorder {
        var sent: [Intent.OneOf_It] = []
        var shown: [SettingsConfirmation] = []
        lazy var actions = SettingsActions(send: { self.sent.append($0) }, present: { self.shown.append($0) })
    }

    private func policy(terminals: Bool, share: Bool) -> Muster_V1_Policy {
        Muster_V1_Policy.with {
            $0.offerAgent = true
            $0.offerTerminal = terminals
            $0.openPorts = ["tcp/22"]
            $0.desk = Muster_V1_DeskPolicy.with {
                $0.enabled = true
                $0.grants = [Muster_V1_DeskGrant.with { $0.deviceID = "b"; $0.share = share }]
            }
        }
    }

    private func manage() -> Muster_App_PanelAction {
        Muster_App_PanelAction.with {
            $0.id = "manage"
            $0.label = "Manage…"
            $0.role = .secondary
            $0.enabled = true
            $0.presentation = .raiseMainWindow
        }
    }

    private func sharing() -> Muster_App_DeskView {
        Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.enabled = true
            $0.switchLabel = "Share with other Macs"
            $0.switchEditable = true
            $0.membersTile = "Shared Macs: 2"
            $0.manage = manage()
        }
    }

    /// The view app-core sends before musterd answers: Manage… stays, the
    /// count is empty (ADR 0436 §2.4).
    private func loading() -> Muster_App_DeskView {
        Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.loading = true
            $0.switchLabel = "Share with other Macs"
            $0.manage = manage()
        }
    }

    // MARK: The Access draft

    func testSharingChangeLeavesSaveDisabled() {
        let saved = policy(terminals: true, share: true)
        let shareOff = policy(terminals: true, share: false)
        XCTAssertFalse(AccessPolicyDraft.edited(saved, saved: shareOff))
        XCTAssertTrue(AccessPolicyDraft.edited(policy(terminals: false, share: true), saved: shareOff))
    }

    func testSharingChangeKeepsTheDraftsEditsAndTakesTheNewDesk() {
        let old = policy(terminals: true, share: true)
        let new = policy(terminals: true, share: false)
        var draft = old
        draft.offerTerminal = false
        draft.openPorts.append("tcp/80")

        let next = AccessPolicyDraft.next(draft, old: old, new: new)
        XCTAssertFalse(next.offerTerminal, "the edit stays")
        XCTAssertEqual(next.openPorts, ["tcp/22", "tcp/80"], "the edit stays")
        XCTAssertEqual(next.desk, new.desk, "the draft carries musterd's sharing")
        XCTAssertTrue(AccessPolicyDraft.edited(next, saved: new), "Save stays enabled for the edit")
    }

    func testChangeOutsideSharingResetsTheDraft() {
        let old = policy(terminals: true, share: true)
        var new = old
        new.offerAgent = false
        var draft = old
        draft.offerTerminal = false
        XCTAssertEqual(AccessPolicyDraft.next(draft, old: old, new: new), new)
    }

    func testSharingClearedClearsTheDraftsDesk() {
        let old = policy(terminals: true, share: true)
        var new = old
        new.clearDesk()
        let next = AccessPolicyDraft.next(old, old: old, new: new)
        XCTAssertFalse(next.hasDesk)
        XCTAssertFalse(AccessPolicyDraft.edited(next, saved: new))
    }

    // MARK: The Shared Macs tile

    func testTileShowsOnlyWhileSharingIsProjected() {
        var vm = ViewModel()
        XCTAssertFalse(SharedMacsTile.shows(vm))
        vm.desk = loading()
        XCTAssertTrue(SharedMacsTile.shows(vm), "Manage… stays while musterd restarts")
    }

    func testTileTitleIsRustsCountOrTheBareTitleWhileLoading() {
        XCTAssertEqual(SharedMacsTile.title(sharing()), "Shared Macs: 2")
        XCTAssertEqual(SharedMacsTile.title(loading()), String(localized: "Shared Macs"))
    }

    func testManageSendsMenuActionOnTheDeskKey() {
        let recorder = Recorder()
        let desk = sharing()
        recorder.actions.press(desk.manage, row: desk.key)
        XCTAssertTrue(recorder.shown.isEmpty)
        XCTAssertEqual(recorder.sent, [.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = "desk"
            $0.actionID = "manage"
        })])
    }

    /// The tile lays out at Settings width, loading or not, and laying it
    /// out sends nothing.
    @MainActor
    func testTileLaysOut() {
        for desk in [loading(), sharing()] {
            let recorder = Recorder()
            let host = NSHostingView(rootView: SharedMacsTile(desk: desk, actions: recorder.actions).frame(width: 520))
            host.frame = NSRect(origin: .zero, size: host.fittingSize)
            host.layoutSubtreeIfNeeded()
            XCTAssertEqual(host.fittingSize.width, 520, accuracy: 1)
            XCTAssertGreaterThan(host.fittingSize.height, 0)
            XCTAssertTrue(recorder.sent.isEmpty, "laying out sends nothing")
        }
    }
}
#endif
