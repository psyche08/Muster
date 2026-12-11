// The panel's Shared Macs section (ADR 0437 §7): its elements and reading
// order, what every control sends, and that a grant is never one click.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI
import XCTest
@testable import MusterUI

final class SharedMacsSectionTests: XCTestCase {
    /// What the controls sent and the presentations they asked for.
    private final class Recorder {
        var sent: [Intent.OneOf_It] = []
        var presented: [Muster_App_Presentation] = []
        lazy var actions = SharedMacsActions(send: { self.sent.append($0.it!) },
                                             present: { self.presented.append($0) })
    }

    // MARK: Fixtures, shaped as app-core projects them (ADR 0436 §5, §7, §10)

    static func action(_ id: String, _ label: String, role: Muster_App_ActionRole = .secondary,
                       confirm: Muster_App_Confirm? = nil, enabled: Bool = true,
                       presentation: Muster_App_Presentation = .none) -> Muster_App_PanelAction {
        Muster_App_PanelAction.with {
            $0.id = id
            $0.label = label
            $0.role = role
            $0.enabled = enabled
            $0.presentation = presentation
            if let confirm { $0.confirm = confirm }
        }
    }

    static func confirm(_ title: String, _ message: String, _ label: String) -> Muster_App_Confirm {
        Muster_App_Confirm.with {
            $0.title = title
            $0.message = message
            $0.confirmLabel = label
            $0.cancelLabel = "Cancel"
        }
    }

    static func line(_ state: Muster_App_AccessState, _ tone: Muster_App_Tone, _ text: String) -> Muster_App_AccessLine {
        Muster_App_AccessLine.with { $0.state = state; $0.tone = tone; $0.text = text }
    }

    static func stopSharing(_ mac: String) -> Muster_App_PanelAction {
        action("stop_sharing", "Stop Sharing with \(mac)…", confirm: confirm(
            "Stop sharing with \(mac)?",
            "\(mac) will stop using this Mac's keyboard and mouse, this Mac will stop moving onto \(mac), "
                + "and the clipboard will stop going either way. \(mac) stays in Shared Macs.",
            "Stop Sharing"))
    }

    static func member(_ id: String, _ name: String, share: Bool, presence: Muster_App_Presence = .online,
                       summary: Muster_App_AccessLine) -> Muster_App_DeskMemberRow {
        Muster_App_DeskMemberRow.with {
            $0.key = "desk.member.\(id)"
            $0.deviceID = id
            $0.name = name
            $0.presence = presence
            $0.colorSlot = 1
            $0.share = share
            $0.shareLabel = "Share with \(name)"
            $0.summary = summary
            $0.menuActions = share ? [stopSharing(name)] : []
        }
    }

    static func tile(_ device: String, _ uuid: String, _ rect: (Double, Double, Double, Double), title: String,
                     mac: String = "", slot: UInt32 = 0, thisMac: Bool = false,
                     state: Muster_App_TileState = .online, pointer: Bool = false, position: String,
                     actions: [Muster_App_PanelAction] = []) -> Muster_App_DeskTileView {
        Muster_App_DeskTileView.with {
            $0.key = "desk.tile.\(device)/\(uuid)"
            $0.deviceID = device
            $0.uuid = uuid
            $0.rect = Muster_V1_DeskRect.with { $0.x = rect.0; $0.y = rect.1; $0.width = rect.2; $0.height = rect.3 }
            $0.title = title
            $0.macLabel = mac
            $0.labelTile = !mac.isEmpty
            $0.colorSlot = slot
            $0.thisMac = thisMac
            $0.state = state
            $0.pointerHere = pointer
            $0.a11YPosition = position
            $0.actions = actions
        }
    }

    static let arrange = action("arrange", "Arrange…", presentation: .raiseMainWindow)

    /// This Mac (A) controls Mac-B; Mac-C is offline; Mac-D is not shared.
    static func layout() -> Muster_App_DeskLayoutView {
        Muster_App_DeskLayoutView.with {
            $0.key = "desk.layout"
            $0.tiles = [
                tile("a", "1", (0, 0, 1512, 982), title: "Built-in Display", mac: "This Mac", thisMac: true,
                     position: "Built-in Display is left of Mac-B", actions: [arrange]),
                tile("b", "2", (1512, 0, 2560, 1440), title: "Studio Display", mac: "Mac-B", slot: 1,
                     pointer: true, position: "Studio Display is right of This Mac",
                     actions: [arrange, stopSharing("Mac-B")]),
                tile("c", "3", (-1920, 0, 1920, 1080), title: "Display 1", mac: "Mac-C", slot: 2, state: .offline,
                     position: "Display 1 is left of This Mac", actions: [arrange, stopSharing("Mac-C")]),
                tile("d", "4", (0, -1080, 1920, 1080), title: "Display 1", mac: "Mac-D", slot: 3, state: .paused,
                     position: "Display 1 is above This Mac", actions: [arrange]),
            ]
            $0.extent = Muster_V1_DeskRect.with { $0.x = -1920; $0.y = -1080; $0.width = 5992; $0.height = 2520 }
            $0.arrow = Muster_App_DeskArrow.with { $0.fromTile = "desk.tile.a/1"; $0.toTile = "desk.tile.b/2" }
            $0.arrange = arrange
        }
    }

    /// A sharing Mac controlling Mac-B, with a missing permission and five
    /// members of which the panel shows four.
    static func sharing() -> Muster_App_DeskView {
        Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.mode = .sending
            $0.tone = .progress
            $0.status = "Controlling Mac-B"
            $0.enabled = true
            $0.switchLabel = "Share with other Macs"
            $0.switchCaption = "Keyboard and mouse, and the clipboard"
            $0.switchEditable = true
            $0.switchAction = action("pause_sharing", "Pause Sharing")
            $0.concealedNote = "Items a password manager marks as concealed are never shared"
            $0.sendingTo = "Mac-B"
            $0.releaseHint = "Press ⌃⌥⇧X to return"
            $0.releaseChord = "⌃⌥⇧X"
            $0.members = [
                member("b", "Mac-B", share: true, summary: line(.active, .progress, "Controlling Mac-B")),
                member("e", "Mac-E", share: true, summary: line(.full, .success, "Both ways")),
                member("f", "Mac-F", share: true, summary: line(.waiting, .attention, "Waiting for Mac-F to allow")),
                member("d", "Mac-D", share: false, summary: line(.notShared, .plain, "Not shared with Mac-D")),
                member("c", "Mac-C", share: true, presence: .offline, summary: line(.offline, .plain, "Mac-C is offline")),
            ]
            $0.panelMembers = 4
            $0.membersMore = Muster_App_More.with { $0.count = 1; $0.label = "1 more in Muster" }
            $0.permissions = [
                Muster_App_PermissionRow.with {
                    $0.key = "desk.permission.accessibility"
                    $0.kind = .accessibility
                    $0.state = .granted
                    $0.title = "Accessibility"
                    $0.stateText = "Allowed"
                    $0.neededFor = "Needed to share this keyboard and mouse"
                    $0.holderName = "musterd"
                    $0.holderPath = "/Applications/Muster.app/Contents/MacOS/musterd"
                    $0.instruction = "In System Settings, turn on musterd."
                    $0.required = true
                    $0.fixes = [action("open_settings", "Open System Settings", role: .primary),
                                action("copy_path", "Copy Path")]
                },
                Muster_App_PermissionRow.with {
                    $0.key = "desk.permission.post_event"
                    $0.kind = .postEvent
                    $0.state = .missing
                    $0.title = "Control by other Macs"
                    $0.stateText = "Not allowed"
                    $0.neededFor = "Needed for other Macs to use this Mac"
                    $0.holderName = "musterd"
                    $0.holderPath = "/Applications/Muster.app/Contents/MacOS/musterd"
                    $0.instruction = "In System Settings, turn on musterd. If it isn't listed, click ＋ and add the program above."
                    $0.required = true
                    $0.fixes = [action("request", "Request Access", role: .primary),
                                action("open_settings", "Open System Settings"),
                                action("copy_path", "Copy Path")]
                },
            ]
            $0.layout = layout()
            $0.manage = action("manage", "Manage…", presentation: .raiseMainWindow)
        }
    }

    /// The view before musterd answers (ADR 0436 §2.4).
    static func loading() -> Muster_App_DeskView {
        Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.loading = true
            $0.switchLabel = "Share with other Macs"
            $0.switchEditable = false
            $0.concealedNote = "Items a password manager marks as concealed are never shared"
            $0.manage = action("manage", "Manage…", presentation: .raiseMainWindow)
        }
    }

    private func menuAction(_ row: String, _ id: String) -> Intent.OneOf_It {
        .menuAction(Muster_App_MenuAction.with { $0.rowKey = row; $0.actionID = id })
    }

    private func setShare(_ id: String, _ on: Bool) -> Intent.OneOf_It {
        .desk(Muster_App_DeskIntent.with {
            $0.op = .setShare(Muster_App_DeskShare.with { $0.deviceID = id; $0.on = on })
        })
    }

    // MARK: Structure

    func testElementsInOrder() {
        let ids = SharedMacsSection.elements(Self.sharing()).map(\.id)
        XCTAssertEqual(ids, [
            "title", "switch", "caption", "note", "status", "release",
            "permission/desk.permission.accessibility", "permission/desk.permission.post_event",
            "map",
            "member/desk.member.b", "member/desk.member.e", "member/desk.member.f", "member/desk.member.d",
            "more",
        ])
    }

    func testLoadingShowsOnlyTheSwitchAndItsNote() {
        XCTAssertEqual(SharedMacsSection.elements(Self.loading()).map(\.id), ["title", "switch", "note"])
        XCTAssertEqual(SharedMacsSection.accessibilityOrder(Self.loading()), [
            "Shared Macs", "Share with other Macs",
            "Items a password manager marks as concealed are never shared",
        ])
    }

    /// The panel shows `members[..panel_members]` in Rust's order, then the
    /// remainder's row, which opens Settings through `manage`.
    func testPanelShowsOnlyItsMembersThenMore() {
        let elements = SharedMacsSection.elements(Self.sharing())
        let names = elements.compactMap { element -> String? in
            if case .member(let row) = element { return row.name }
            return nil
        }
        XCTAssertEqual(names, ["Mac-B", "Mac-E", "Mac-F", "Mac-D"])
        guard case .more(let more, let manage)? = elements.last else { return XCTFail("no more row") }
        XCTAssertEqual(more.label, "1 more in Muster")
        XCTAssertEqual(manage?.label, "Manage…")

        var desk = Self.sharing()
        desk.clearMembersMore()
        XCTAssertFalse(SharedMacsSection.elements(desk).map(\.id).contains("more"))
    }

    /// The status line carries Fix… beside it; Take Back and Resume follow
    /// the hints; the empty text carries its action; a notice shows last.
    func testStatusFixTakeBackResumeEmptyAndNotice() {
        var desk = Self.sharing()
        desk.mode = .needsPermission
        desk.tone = .failed
        desk.status = "Waiting for permission: Control by other Macs"
        desk.statusFix = Self.action("fix", "Fix…")
        desk.releaseHint = ""
        desk.detail = "Typing stays on this Mac while a password field is focused"
        desk.takeBack = Self.action("take_back", "Take Back")
        desk.resume = Self.action("resume_desk", "Resume Sharing")
        desk.emptyText = "Add a Mac to share this keyboard and mouse"
        desk.emptyAction = Self.action("add_a_mac", "Add a Mac…", presentation: .raiseMainWindow)
        desk.notice = "Couldn't change sharing: refused"
        desk.noticeTone = .failed
        let elements = SharedMacsSection.elements(desk)
        XCTAssertEqual(Array(elements.map(\.id).prefix(9)),
                       ["title", "switch", "caption", "note", "status", "detail", "buttons", "empty", "notice"])
        XCTAssertEqual(elements[4], .status("Waiting for permission: Control by other Macs", .failed,
                                            fix: Self.action("fix", "Fix…")))
        XCTAssertEqual(elements[6], .buttons([Self.action("take_back", "Take Back"),
                                              Self.action("resume_desk", "Resume Sharing")]))
    }

    // MARK: Accessibility

    func testAccessibilityOrderIncludesTheMapSentences() {
        XCTAssertEqual(SharedMacsSection.accessibilityOrder(Self.sharing()), [
            "Shared Macs",
            "Share with other Macs",
            "Keyboard and mouse, and the clipboard",
            "Items a password manager marks as concealed are never shared",
            "Controlling Mac-B",
            "Press ⌃⌥⇧X to return",
            // A granted permission keeps one line; a missing one reads whole.
            "Accessibility, Allowed",
            "Control by other Macs, Not allowed",
            "Needed for other Macs to use this Mac",
            "musterd",
            "/Applications/Muster.app/Contents/MacOS/musterd",
            "In System Settings, turn on musterd. If it isn't listed, click ＋ and add the program above.",
            "Request Access", "Open System Settings", "Copy Path",
            // The mini map, then each tile's adjacency sentence in Rust's order.
            "Arrangement of shared Macs",
            "Built-in Display is left of Mac-B",
            "Studio Display is right of This Mac",
            "Display 1 is left of This Mac",
            "Display 1 is above This Mac",
            // Each member: name and its one line, then its switch.
            "Mac-B, Controlling Mac-B", "Share with Mac-B",
            "Mac-E, Both ways", "Share with Mac-E",
            "Mac-F, Waiting for Mac-F to allow", "Share with Mac-F",
            "Mac-D, Not shared with Mac-D", "Share with Mac-D",
            "1 more in Muster",
        ])
    }

    func testPermissionToneAndExpansion() {
        var row = Self.sharing().permissions[1]
        XCTAssertEqual(SharedMacsSection.permissionTone(row), .failed)
        XCTAssertTrue(SharedMacsSection.permissionExpanded(row))
        row.required = false
        XCTAssertEqual(SharedMacsSection.permissionTone(row), .attention)
        row.state = .restartRequired
        XCTAssertEqual(SharedMacsSection.permissionTone(row), .attention)
        XCTAssertTrue(SharedMacsSection.permissionExpanded(row))
        row.state = .granted
        XCTAssertEqual(SharedMacsSection.permissionTone(row), .success)
        XCTAssertFalse(SharedMacsSection.permissionExpanded(row))
        row.state = .unknown
        XCTAssertEqual(SharedMacsSection.permissionTone(row), .plain)
    }

    // MARK: What the controls send

    func testThisMacSwitchSendsSetEnabled() {
        let recorder = Recorder()
        recorder.actions.setEnabled(false)
        recorder.actions.setEnabled(true)
        XCTAssertEqual(recorder.sent, [
            .desk(Muster_App_DeskIntent.with { $0.op = .setEnabled(false) }),
            .desk(Muster_App_DeskIntent.with { $0.op = .setEnabled(true) }),
        ])
    }

    /// Fix…, Take Back, Resume and the switch's Pause Sharing go back as
    /// `menu_action` with the sharing view's key; nothing raises a window.
    func testStatusButtonsSendMenuActionWithTheDeskKey() {
        let recorder = Recorder()
        for (id, label) in [("fix", "Fix…"), ("take_back", "Take Back"), ("resume_desk", "Resume Sharing"),
                            ("pause_sharing", "Pause Sharing")] {
            XCTAssertNil(recorder.actions.press(Self.action(id, label), row: "desk", anchor: "status"))
        }
        XCTAssertEqual(recorder.sent, [menuAction("desk", "fix"), menuAction("desk", "take_back"),
                                       menuAction("desk", "resume_desk"), menuAction("desk", "pause_sharing")])
        XCTAssertEqual(recorder.presented, [.none, .none, .none, .none])
    }

    /// "Add a Mac…" and the More row's Manage… open Settings: sent first,
    /// then the main window is raised.
    func testSettingsActionsRaiseTheMainWindowAfterSending() {
        let recorder = Recorder()
        let desk = Self.sharing()
        recorder.actions.press(desk.manage, row: desk.key, anchor: "more")
        recorder.actions.press(Self.action("add_a_mac", "Add a Mac…", presentation: .raiseMainWindow),
                               row: desk.key, anchor: "empty")
        XCTAssertEqual(recorder.sent, [menuAction("desk", "manage"), menuAction("desk", "add_a_mac")])
        XCTAssertEqual(recorder.presented, [.raiseMainWindow, .raiseMainWindow])
    }

    /// Copy Path goes back as the permission row's action; Rust answers
    /// with the copy_text effect, which MusterModel puts on the clipboard.
    func testPermissionCopySendsTheRowsAction() {
        let recorder = Recorder()
        let row = Self.sharing().permissions[1]
        for fix in row.fixes {
            XCTAssertNil(recorder.actions.press(fix, row: row.key, anchor: "permission/\(row.key)"))
        }
        XCTAssertEqual(recorder.sent, [menuAction("desk.permission.post_event", "request"),
                                       menuAction("desk.permission.post_event", "open_settings"),
                                       menuAction("desk.permission.post_event", "copy_path")])
    }

    func testDisabledActionSendsNothing() {
        let recorder = Recorder()
        XCTAssertNil(recorder.actions.press(Self.action("fix", "Fix…", enabled: false), row: "desk", anchor: "status"))
        XCTAssertTrue(recorder.sent.isEmpty)
        XCTAssertTrue(recorder.presented.isEmpty)
    }

    // MARK: Members and confirmations

    /// Right-click › Stop Sharing with Mac-B… expands Rust's confirmation
    /// under the row and sends only on Confirm.
    func testStopSharingAsksInlineThenSends() throws {
        let recorder = Recorder()
        let member = Self.sharing().members[0]
        let pending = try XCTUnwrap(recorder.actions.press(member.menuActions[0], row: member.key,
                                                           anchor: "member/\(member.key)"))
        XCTAssertTrue(recorder.sent.isEmpty)
        XCTAssertEqual(pending.anchor, "member/desk.member.b")
        XCTAssertEqual(pending.title, "Stop sharing with Mac-B?")
        XCTAssertEqual(pending.confirmLabel, "Stop Sharing")
        XCTAssertEqual(pending.cancelLabel, "Cancel")
        XCTAssertFalse(pending.destructive)
        recorder.actions.confirm(pending)
        XCTAssertEqual(recorder.sent, [menuAction("desk.member.b", "stop_sharing")])
    }

    /// Turning a member's switch off asks with the same Stop Sharing
    /// confirmation, since it stops both directions and the clipboard.
    func testShareSwitchOffAsksWithStopSharing() throws {
        let recorder = Recorder()
        let desk = Self.sharing()
        let pending = try XCTUnwrap(recorder.actions.setShare(desk.members[1], on: false, in: desk,
                                                              anchor: "member/desk.member.e"))
        XCTAssertTrue(recorder.sent.isEmpty)
        XCTAssertEqual(pending.title, "Stop sharing with Mac-E?")
        recorder.actions.confirm(pending)
        XCTAssertEqual(recorder.sent, [menuAction("desk.member.e", "stop_sharing")])
    }

    /// Without a confirmed action on the row, the switch only takes access
    /// away, so it sends at once, as the Settings switch does.
    func testShareSwitchOffWithoutAConfirmSendsAtOnce() {
        let recorder = Recorder()
        let desk = Self.sharing()
        var member = desk.members[1]
        member.menuActions = []
        XCTAssertNil(recorder.actions.setShare(member, on: false, in: desk, anchor: "member/desk.member.e"))
        XCTAssertEqual(recorder.sent, [setShare("e", false)])
    }

    /// Turning a member's switch on is a grant: it asks first, with Rust's
    /// words for what is shared, and sends `set_share` only on Confirm.
    func testShareSwitchOnIsNeverOneClick() throws {
        let recorder = Recorder()
        let desk = Self.sharing()
        let member = desk.members[3]
        XCTAssertFalse(member.share)
        let pending = try XCTUnwrap(recorder.actions.setShare(member, on: true, in: desk,
                                                              anchor: "member/desk.member.d"))
        XCTAssertTrue(recorder.sent.isEmpty, "a grant is never one click")
        XCTAssertEqual(pending.title, "Share with Mac-D")
        XCTAssertEqual(pending.message, ["Keyboard and mouse, and the clipboard",
                                         "Items a password manager marks as concealed are never shared"])
        XCTAssertEqual(pending.confirmLabel, String(localized: "Share"))
        XCTAssertEqual(pending.cancelLabel, String(localized: "Cancel"))
        XCTAssertFalse(pending.destructive)

        recorder.actions.confirm(pending)
        XCTAssertEqual(recorder.sent, [setShare("d", true)])
    }

    func testMissingConfirmLabelsFallBack() {
        let pending = SharedMacsPending(anchor: "x", row: "desk",
                                        action: Self.action("x", "Go", confirm: Muster_App_Confirm.with { $0.title = "Sure?" }))
        XCTAssertEqual(pending.confirmLabel, "Go")
        XCTAssertEqual(pending.cancelLabel, String(localized: "Cancel"))
        XCTAssertEqual(pending.message, [])
    }

    // MARK: Layout

    /// The section lays out at the panel's content width in every state, a
    /// full one taller than a loading one, and laying it out sends nothing.
    @MainActor
    func testSectionLaysOutAndSendsNothing() {
        func height(_ desk: Muster_App_DeskView) -> CGFloat {
            let recorder = Recorder()
            let section = SharedMacsSection(view: desk, send: { recorder.sent.append($0.it!) },
                                            present: { recorder.presented.append($0) })
                .frame(width: 336)
            let host = NSHostingView(rootView: section)
            host.frame = NSRect(origin: .zero, size: host.fittingSize)
            let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = host
            host.layoutSubtreeIfNeeded()
            defer { window.close() }
            XCTAssertTrue(recorder.sent.isEmpty, "laying out sends nothing")
            XCTAssertTrue(recorder.presented.isEmpty)
            XCTAssertEqual(host.fittingSize.width, 336, accuracy: 1)
            return host.fittingSize.height
        }
        let waiting = height(Self.loading())
        let full = height(Self.sharing())
        XCTAssertGreaterThan(waiting, 0)
        XCTAssertGreaterThan(full, waiting + SharedMacsMiniMap.height)
    }
}
#endif
