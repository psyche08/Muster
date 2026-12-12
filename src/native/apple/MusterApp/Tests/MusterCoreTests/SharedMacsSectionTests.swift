// The panel's Shared Macs section (ADR 0437 §7): its elements and reading
// order, what every control sends through the panel's slot, where the
// panel's inline confirmation can open, and that the panel has no
// one-click grant.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI
import XCTest
@testable import MusterUI

/// What the section and the mini map asked of the panel.
@MainActor
final class SharedMacsRecorder {
    struct Pressed: Equatable {
        var id: String
        var rowKey: String
    }

    var pressed: [Pressed] = []
    var desk: [Muster_App_DeskIntent.OneOf_Op] = []

    var send: SharedMacsSend {
        SharedMacsSend(press: { self.pressed.append(Pressed(id: $0.id, rowKey: $1)) },
                       desk: { self.desk.append($0) },
                       confirmation: { _, _ in AnyView(EmptyView()) })
    }
}

/// Lays a view out in an offscreen window at the panel's content width,
/// then hands over its hosting view.
@MainActor
func withHostedPanelContent<Content: View>(_ content: Content, width: CGFloat = 336,
                                           _ body: (NSHostingView<AnyView>) -> Void) {
    let host = NSHostingView(rootView: AnyView(content.frame(width: width)))
    host.frame = NSRect(origin: .zero, size: host.fittingSize)
    let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = host
    host.layoutSubtreeIfNeeded()
    defer { window.close() }
    body(host)
}

@MainActor
final class SharedMacsSectionTests: XCTestCase {
    private typealias Pressed = SharedMacsRecorder.Pressed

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

    /// The member switch's action: Share asks first, turning it off does not.
    static func shareSwitch(_ mac: String, on share: Bool) -> Muster_App_PanelAction {
        share
            ? action("share_off", "Share with \(mac)")
            : action("share_on", "Share with \(mac)", role: .primary, confirm: confirm(
                "Share with \(mac)?",
                "\(mac) will be able to use this Mac's keyboard and mouse and share its clipboard, and this "
                    + "Mac can move onto \(mac) again if \(mac) allows it. While this Mac is locked, \(mac) can "
                    + "only move its pointer. Items a password manager marks as concealed are never shared.",
                "Share"))
    }

    static func presenceText(_ presence: Muster_App_Presence) -> String {
        switch presence {
        case .online: "Online"
        case .reconnecting: "Reconnecting"
        case .offline: "Offline"
        case .unknown, .UNRECOGNIZED: ""
        }
    }

    static func member(_ id: String, _ name: String, share: Bool, presence: Muster_App_Presence = .online,
                       summary: Muster_App_AccessLine) -> Muster_App_DeskMemberRow {
        Muster_App_DeskMemberRow.with {
            $0.key = "desk.member.\(id)"
            $0.deviceID = id
            $0.name = name
            $0.presence = presence
            $0.presenceText = presenceText(presence)
            $0.colorSlot = 1
            $0.share = share
            $0.shareLabel = "Share with \(name)"
            $0.shareAction = shareSwitch(name, on: share)
            $0.summary = summary
            $0.menuActions = share ? [stopSharing(name)] : []
        }
    }

    static func tile(_ device: String, _ uuid: String, _ rect: (Double, Double, Double, Double), title: String,
                     mac: String = "", slot: UInt32 = 0, thisMac: Bool = false,
                     state: Muster_App_TileState = .online, pointer: Bool = false, position: String,
                     value: String = "", actions: [Muster_App_PanelAction] = []) -> Muster_App_DeskTileView {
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
            $0.a11YValue = value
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
                     position: "Built-in Display is left of Mac-B", value: "This Mac", actions: [arrange]),
                tile("b", "2", (1512, 0, 2560, 1440), title: "Studio Display", mac: "Mac-B", slot: 1,
                     pointer: true, position: "Studio Display is right of This Mac",
                     value: "Mac-B, Pointer is here", actions: [arrange, stopSharing("Mac-B")]),
                tile("c", "3", (-1920, 0, 1920, 1080), title: "Display 1", mac: "Mac-C", slot: 2, state: .offline,
                     position: "Display 1 is left of This Mac", value: "Mac-C, Offline",
                     actions: [arrange, stopSharing("Mac-C")]),
                tile("d", "4", (0, -1080, 1920, 1080), title: "Display 1", mac: "Mac-D", slot: 3, state: .paused,
                     position: "Display 1 is above This Mac", value: "Mac-D, Not shared", actions: [arrange]),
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
                member("f", "Mac-F", share: true, presence: .reconnecting,
                       summary: line(.waiting, .attention, "Waiting for Mac-F to allow")),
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
                    $0.tone = .success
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
                    $0.tone = .failed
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
            $0.loadingText = "Checking sharing…"
            $0.switchLabel = "Share with other Macs"
            $0.switchEditable = false
            $0.concealedNote = "Items a password manager marks as concealed are never shared"
            $0.manage = action("manage", "Manage…", presentation: .raiseMainWindow)
        }
    }

    // MARK: Structure

    func testElementsInOrder() {
        let ids = SharedMacsSection.elements(Self.sharing()).map(\.id)
        XCTAssertEqual(ids, [
            "header", "caption", "note", "status", "release",
            "permission/desk.permission.accessibility", "permission/desk.permission.post_event",
            "map",
            "member/desk.member.b", "member/desk.member.e", "member/desk.member.f", "member/desk.member.d",
            "more",
        ])
    }

    /// While loading, the header shows Rust's loading text and no switch,
    /// so it never claims Off (ADR 0436 §2.4).
    func testLoadingShowsTheHeaderAndNoSwitchValue() {
        XCTAssertEqual(SharedMacsSection.elements(Self.loading()).map(\.id), ["header", "note"])
        XCTAssertFalse(SharedMacsSection.showsSwitch(Self.loading()))
        XCTAssertTrue(SharedMacsSection.showsSwitch(Self.sharing()))
        XCTAssertEqual(SharedMacsSection.accessibilityOrder(Self.loading()), [
            SharedMacsSection.heading, "Checking sharing…",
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
        XCTAssertEqual(Array(elements.map(\.id).prefix(8)),
                       ["header", "caption", "note", "status", "detail", "buttons", "empty", "notice"])
        XCTAssertEqual(elements[3], .status("Waiting for permission: Control by other Macs", .failed,
                                            fix: Self.action("fix", "Fix…")))
        XCTAssertEqual(elements[5], .buttons([Self.action("take_back", "Take Back"),
                                              Self.action("resume_desk", "Resume Sharing")]))
    }

    // MARK: Accessibility

    func testAccessibilityOrderIncludesTheMapSentencesAndPresence() {
        XCTAssertEqual(SharedMacsSection.accessibilityOrder(Self.sharing()), [
            // The heading reads its scope; the switch reads Rust's label.
            String(localized: "Shared Macs") + ", " + String(localized: "This Mac"),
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
            // Each member as one element (name, its one line and Rust's
            // presence), then its switch.
            "Mac-B, Controlling Mac-B, Online", "Share with Mac-B",
            "Mac-E, Both ways, Online", "Share with Mac-E",
            "Mac-F, Waiting for Mac-F to allow, Reconnecting", "Share with Mac-F",
            "Mac-D, Not shared with Mac-D, Online", "Share with Mac-D",
            "1 more in Muster",
        ])
    }

    /// Presence is spoken in Rust's words; with none, nothing is added.
    func testPresenceIsSpoken() {
        var row = Self.sharing().members[0]
        row.presenceText = "Offline"
        XCTAssertEqual(SharedMacsSection.memberLabel(row), "Mac-B, Controlling Mac-B, Offline")
        row.presence = .unknown
        row.presenceText = ""
        XCTAssertEqual(SharedMacsSection.memberLabel(row), "Mac-B, Controlling Mac-B")
    }

    /// A permission is shown whole until it is granted; its tone is Rust's.
    func testPermissionExpansion() {
        var row = Self.sharing().permissions[1]
        XCTAssertTrue(SharedMacsSection.permissionExpanded(row))
        row.state = .restartRequired
        XCTAssertTrue(SharedMacsSection.permissionExpanded(row))
        row.state = .granted
        XCTAssertFalse(SharedMacsSection.permissionExpanded(row))
    }

    // MARK: What the controls send

    func testThisMacSwitchSendsSetEnabled() {
        let recorder = SharedMacsRecorder()
        let section = SharedMacsSection(view: Self.sharing(), send: recorder.send)
        section.switchToggled(false)
        section.switchToggled(true)
        XCTAssertEqual(recorder.desk, [.setEnabled(false), .setEnabled(true)])
        XCTAssertTrue(recorder.pressed.isEmpty)
    }

    /// Every button goes through the panel's press with the key of the
    /// message that carries it; the panel then confirms, sends and applies
    /// the presentation.
    func testButtonsGoThroughThePanelsPress() {
        let recorder = SharedMacsRecorder()
        let desk = Self.sharing()
        let section = SharedMacsSection(view: desk, send: recorder.send)
        section.pressed(desk.switchAction, rowKey: desk.key)
        section.pressed(desk.manage, rowKey: desk.key)
        let row = desk.permissions[1]
        for fix in row.fixes { section.pressed(fix, rowKey: row.key) }
        XCTAssertEqual(recorder.pressed, [
            Pressed(id: "pause_sharing", rowKey: "desk"), Pressed(id: "manage", rowKey: "desk"),
            Pressed(id: "request", rowKey: "desk.permission.post_event"),
            Pressed(id: "open_settings", rowKey: "desk.permission.post_event"),
            Pressed(id: "copy_path", rowKey: "desk.permission.post_event"),
        ])
        XCTAssertTrue(recorder.desk.isEmpty)
    }

    /// The panel's inline confirmation can open under the element that
    /// offers the action, with the key it is sent with: a tile's under the
    /// map, a member's under its row.
    func testConfirmationSlotsFollowTheElements() {
        let desk = Self.sharing()
        let slots = Dictionary(uniqueKeysWithValues: SharedMacsSection.elements(desk).map {
            ($0.id, SharedMacsSection.confirmationSlots($0, in: desk))
        })
        XCTAssertEqual(slots["header"], [.init(rowKey: "desk", actions: [desk.switchAction])])
        XCTAssertEqual(slots["status"], [])
        XCTAssertEqual(slots["caption"], [])
        XCTAssertEqual(slots["permission/desk.permission.post_event"],
                       [.init(rowKey: "desk.permission.post_event", actions: desk.permissions[1].fixes)])
        XCTAssertEqual(slots["map"]?.map(\.rowKey),
                       ["desk.layout", "desk.tile.a/1", "desk.tile.b/2", "desk.tile.c/3", "desk.tile.d/4"])
        XCTAssertEqual(slots["member/desk.member.b"],
                       [.init(rowKey: "desk.member.b",
                              actions: [Self.stopSharing("Mac-B"), Self.shareSwitch("Mac-B", on: true)])])
        XCTAssertEqual(slots["member/desk.member.d"],
                       [.init(rowKey: "desk.member.d", actions: [Self.shareSwitch("Mac-D", on: false)])],
                       "nothing to stop on a Mac that is not shared, and Share asks under the row")
        XCTAssertEqual(slots["more"], [.init(rowKey: "desk", actions: [desk.manage])])
    }

    // MARK: Members

    /// A member row's switch and its Stop Sharing both go through the
    /// panel's press with Rust's actions, and the row never sends
    /// `set_share`, so the panel has no one-click grant: Share and Stop
    /// Sharing carry Rust's Confirm, turning a share off does not.
    func testMemberRowSendsOnlyThroughThePanelsPress() throws {
        let recorder = SharedMacsRecorder()
        let desk = Self.sharing()
        let member = desk.members[0]
        let notShared = desk.members[3]
        let section = SharedMacsSection(view: desk, send: recorder.send)
        XCTAssertEqual(SharedMacsSection.memberMenu(member).map(\.label), ["Stop Sharing with Mac-B…"])
        XCTAssertTrue(SharedMacsSection.memberMenu(member)[0].hasConfirm)
        section.pressed(SharedMacsSection.memberMenu(member)[0], rowKey: member.key)
        let off = try XCTUnwrap(SharedMacsSection.memberSwitch(member))
        XCTAssertFalse(off.hasConfirm)
        section.pressed(off, rowKey: member.key)
        let on = try XCTUnwrap(SharedMacsSection.memberSwitch(notShared))
        XCTAssertTrue(on.hasConfirm)
        XCTAssertFalse(on.confirm.offerDontAsk)
        section.pressed(on, rowKey: notShared.key)
        XCTAssertEqual(recorder.pressed, [
            Pressed(id: "stop_sharing", rowKey: "desk.member.b"),
            Pressed(id: "share_off", rowKey: "desk.member.b"),
            Pressed(id: "share_on", rowKey: "desk.member.d"),
        ])
        XCTAssertTrue(recorder.desk.isEmpty, "a member row never sends set_share")
        XCTAssertEqual(SharedMacsSection.accessibilityLabels(.member(member), in: desk),
                       ["Mac-B, Controlling Mac-B, Online", "Share with Mac-B"])
        var bare = member
        bare.clearShareAction()
        XCTAssertNil(SharedMacsSection.memberSwitch(bare), "no switch without Rust's action")
    }

    /// A disabled menu action shows disabled on right-click and is left out
    /// of the accessibility actions.
    func testMemberAccessibilityActionsAreTheEnabledOnes() {
        var member = Self.sharing().members[0]
        member.menuActions[0].enabled = false
        XCTAssertEqual(SharedMacsSection.memberMenu(member).count, 1)
        XCTAssertTrue(SharedMacsSection.memberAccessibilityActions(member).isEmpty)
    }

    // MARK: In the panel

    /// The section's controls join the panel's focus order top to bottom:
    /// the switch, the missing permission's fixes (a granted one shows no
    /// buttons), the map, the members the panel shows, then Manage….
    func testFocusOrderFollowsTheSection() {
        XCTAssertEqual(SharedMacsSection.focusIDs(view: Self.sharing(), pending: nil), [
            .sharedMacs("desk"),
            .action("desk.permission.post_event", "request"), .action("desk.permission.post_event", "open_settings"),
            .action("desk.permission.post_event", "copy_path"),
            .sharedMacs("desk.layout"),
            .sharedMacs("desk.member.b"), .memberShare("desk.member.b"),
            .sharedMacs("desk.member.e"), .memberShare("desk.member.e"),
            .sharedMacs("desk.member.f"), .memberShare("desk.member.f"),
            .sharedMacs("desk.member.d"), .memberShare("desk.member.d"),
            .action("desk", "manage"),
        ])
        XCTAssertEqual(SharedMacsSection.focusIDs(view: Self.loading(), pending: nil), [],
                       "while loading, nothing takes focus")
    }

    /// Disabled buttons, a switch that cannot change and a map whose
    /// Arrange… is disabled take no focus; Fix…, Take Back and Resume do.
    func testFocusOrderSkipsWhatCannotTakeFocus() {
        var desk = Self.sharing()
        desk.switchEditable = false
        desk.layout.arrange.enabled = false
        desk.statusFix = Self.action("fix", "Fix…", presentation: .raiseMainWindow)
        desk.takeBack = Self.action("take_back", "Take Back", role: .primary)
        desk.resume = Self.action("resume", "Resume", enabled: false)
        desk.permissions[1].fixes[1].enabled = false
        XCTAssertEqual(Array(SharedMacsSection.focusIDs(view: desk, pending: nil).prefix(5)), [
            .action("desk", "fix"), .action("desk", "take_back"),
            .action("desk.permission.post_event", "request"), .action("desk.permission.post_event", "copy_path"),
            .sharedMacs("desk.member.b"),
        ])
    }

    /// An open confirmation's Cancel and confirm buttons follow the element
    /// it opened under: a member's under its row, a tile's under the map.
    func testFocusOrderReachesTheConfirmationUnderItsElement() throws {
        let desk = Self.sharing()
        let member = PanelPending(rowKey: "desk.member.b", action: Self.stopSharing("Mac-B"))
        let withMember = SharedMacsSection.focusIDs(view: desk, pending: member)
        let row = try XCTUnwrap(withMember.firstIndex(of: .sharedMacs("desk.member.b")))
        XCTAssertEqual(Array(withMember[row...].prefix(5)),
                       [.sharedMacs("desk.member.b"), .memberShare("desk.member.b"), .confirmCancel, .confirmAction,
                        .sharedMacs("desk.member.e")])
        // Share asks under the same row.
        let sharing = PanelPending(rowKey: "desk.member.d", action: Self.shareSwitch("Mac-D", on: false))
        let withShare = SharedMacsSection.focusIDs(view: desk, pending: sharing)
        let switchAt = try XCTUnwrap(withShare.firstIndex(of: .memberShare("desk.member.d")))
        XCTAssertEqual(Array(withShare[switchAt...].prefix(3)), [.memberShare("desk.member.d"), .confirmCancel, .confirmAction])
        let tile = PanelPending(rowKey: "desk.tile.b/2", action: Self.stopSharing("Mac-B"))
        let withTile = SharedMacsSection.focusIDs(view: desk, pending: tile)
        let map = try XCTUnwrap(withTile.firstIndex(of: .sharedMacs("desk.layout")))
        XCTAssertEqual(Array(withTile[map...].prefix(3)), [.sharedMacs("desk.layout"), .confirmCancel, .confirmAction])
        XCTAssertEqual(withTile.filter { $0 == .confirmCancel }.count, 1)
        // A pending action the section does not offer opens nothing here.
        let elsewhere = PanelPending(rowKey: "desk.invite.mac-c", action: Self.stopSharing("Mac-C"))
        XCTAssertFalse(SharedMacsSection.focusIDs(view: desk, pending: elsewhere).contains(.confirmCancel))
    }

    /// The panel draws the section between Sessions and Displays while
    /// `supported`, and the switch takes focus when no session row does.
    func testPanelDrawsTheSectionAndFocusesTheSwitch() {
        let menuBar = PanelFixtures.menuBar(attention: [], sessions: [], focus: .none)
        let body = PanelLayout.body(menuBar: menuBar, desk: Self.sharing(), monitors: PanelFixtures.monitors())
        XCTAssertEqual(body, .sections([.sessions, .sharedMacs, .displays, .devices]))
        let order = PanelLayout.focusOrder(body: body, menuBar: menuBar, desk: Self.sharing(),
                                           monitors: PanelFixtures.monitors())
        let start = order.firstIndex(of: .sharedMacs("desk"))
        XCTAssertNotNil(start)
        XCTAssertLessThan(start ?? 0, order.firstIndex(of: .monitor("monitors.uuid-built-in")) ?? 0)
        XCTAssertEqual(PanelLayout.initialFocus(menuBar: menuBar, order: order), .sharedMacs("desk"))
        var unsupported = Self.sharing()
        unsupported.supported = false
        XCTAssertEqual(PanelLayout.body(menuBar: menuBar, desk: unsupported, monitors: nil), .sections([.sessions, .devices]))
    }

    /// Through the panel model: Stop Sharing asks inline with focus on
    /// Cancel, survives a desk push, sends `menu_action` with the member's
    /// key only on Confirm and gives focus back to the row; the switch
    /// sends `set_enabled`; Manage… sends, closes the panel and raises the
    /// window.
    func testThePanelModelConfirmsSendsAndPresents() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        var desk = Self.sharing()
        model.update(menuBar: PanelFixtures.menuBar(attention: [], sessions: [], focus: .none), desk: desk, monitors: nil)
        let panel = model.send
        let section = SharedMacsSection(view: desk, send: SharedMacsSend(press: panel.press, desk: panel.desk,
                                                                          confirmation: { _, _ in AnyView(EmptyView()) }))
        let member = desk.members[0]
        section.pressed(SharedMacsSection.memberMenu(member)[0], rowKey: member.key)
        XCTAssertTrue(recorder.events.isEmpty, "Stop Sharing asks first")
        XCTAssertEqual(model.pending?.rowKey, "desk.member.b")
        XCTAssertEqual(model.focusRequest?.target, .confirmCancel)
        XCTAssertTrue(model.focusOrder.contains(.confirmCancel))
        desk.status = "Ready"
        model.update(menuBar: model.menuBar, desk: desk, monitors: nil)
        XCTAssertEqual(model.pending?.rowKey, "desk.member.b", "the confirmation follows Rust's rows")
        model.confirmPending()
        XCTAssertEqual(recorder.events, [.menuAction("desk.member.b", "stop_sharing")])
        XCTAssertEqual(model.focusRequest?.target, .sharedMacs("desk.member.b"))
        recorder.events = []
        section.switchToggled(false)
        section.pressed(desk.manage, rowKey: desk.key)
        XCTAssertEqual(recorder.events, [.desk(.setEnabled(false)), .menuAction("desk", "manage"), .close, .showMain])
        // A member that stops being shared drops its open confirmation.
        section.pressed(SharedMacsSection.memberMenu(member)[0], rowKey: member.key)
        desk.members[0].menuActions = []
        model.update(menuBar: model.menuBar, desk: desk, monitors: nil)
        XCTAssertNil(model.pending)

        // The member switch: Share asks inline and sends only on Confirm;
        // turning a share off is sent at once.
        recorder.events = []
        let notShared = desk.members[3]
        section.pressed(Self.shareSwitch("Mac-D", on: false), rowKey: notShared.key)
        XCTAssertTrue(recorder.events.isEmpty, "Share asks first")
        XCTAssertEqual(model.pending?.rowKey, "desk.member.d")
        XCTAssertEqual(model.pending?.action.id, "share_on")
        model.update(menuBar: model.menuBar, desk: desk, monitors: nil)
        XCTAssertNotNil(model.pending, "the confirmation follows the member's switch")
        model.confirmPending()
        XCTAssertEqual(recorder.events, [.menuAction("desk.member.d", "share_on")])
        recorder.events = []
        section.pressed(Self.shareSwitch("Mac-B", on: true), rowKey: member.key)
        XCTAssertNil(model.pending)
        XCTAssertEqual(recorder.events, [.menuAction("desk.member.b", "share_off")])
    }

    /// A closing confirmation gives focus back to what opened it (ADR 0437
    /// §7): a tile's Stop Sharing to the map, a member's Share to its
    /// switch, the member's right-click Stop Sharing to its row, whether
    /// it closes by Cancel, Esc or Confirm, and the map still when Rust
    /// drops the tile meanwhile.
    func testClosingConfirmationGivesFocusBackToWhatOpenedIt() throws {
        let recorder = PanelRecorder()
        let model = recorder.model()
        var desk = Self.sharing()
        model.update(menuBar: PanelFixtures.menuBar(attention: [], sessions: [], focus: .none), desk: desk, monitors: nil)
        let tile = try XCTUnwrap(desk.layout.tiles.first { $0.key == "desk.tile.b/2" })
        let tileStop = try XCTUnwrap(tile.actions.first { $0.hasConfirm })

        model.press(tileStop, rowKey: tile.key)
        XCTAssertEqual(model.focusRequest?.target, .confirmCancel)
        model.cancelPending()
        XCTAssertEqual(model.focusRequest?.target, .sharedMacs("desk.layout"), "Cancel goes back to the map")
        model.press(tileStop, rowKey: tile.key)
        XCTAssertTrue(model.escape())
        XCTAssertEqual(model.focusRequest?.target, .sharedMacs("desk.layout"), "so does Esc")
        model.press(tileStop, rowKey: tile.key)
        model.confirmPending()
        XCTAssertEqual(model.focusRequest?.target, .sharedMacs("desk.layout"), "and Confirm")
        XCTAssertEqual(recorder.events, [.menuAction("desk.tile.b/2", "stop_sharing")])

        let notShared = desk.members[3]
        model.press(notShared.shareAction, rowKey: notShared.key)
        model.cancelPending()
        XCTAssertEqual(model.focusRequest?.target, .memberShare("desk.member.d"), "Share goes back to the switch")
        model.press(notShared.shareAction, rowKey: notShared.key)
        XCTAssertTrue(model.escape())
        XCTAssertEqual(model.focusRequest?.target, .memberShare("desk.member.d"))

        let member = desk.members[0]
        model.press(SharedMacsSection.memberMenu(member)[0], rowKey: member.key)
        model.cancelPending()
        XCTAssertEqual(model.focusRequest?.target, .sharedMacs("desk.member.b"), "the row's own menu goes back to the row")

        model.press(tileStop, rowKey: tile.key)
        desk.layout.tiles.removeAll { $0.key == tile.key }
        model.update(menuBar: model.menuBar, desk: desk, monitors: nil)
        XCTAssertNil(model.pending, "the tile went, and its confirmation with it")
        XCTAssertEqual(model.focusRequest?.target, .sharedMacs("desk.layout"), "focus still lands on the map")
    }

    /// The whole panel lays out with the section and an open confirmation
    /// in it, taller than without the section, and laying out sends
    /// nothing and keeps the confirmation.
    func testThePanelLaysOutWithTheSection() {
        func height(_ desk: Muster_App_DeskView?, confirming: Bool) -> CGFloat {
            let recorder = PanelRecorder()
            let model = recorder.model()
            model.update(menuBar: PanelFixtures.menuBar(attention: [], sessions: [], focus: .none), desk: desk, monitors: nil)
            if confirming, let desk {
                model.press(SharedMacsSection.memberMenu(desk.members[0])[0], rowKey: desk.members[0].key)
            }
            withHostedPanelContent(MenuPanelView(model: model), width: PanelFrame.width) { _ in
                RunLoop.main.run(until: Date().addingTimeInterval(0.05))
            }
            XCTAssertTrue(recorder.events.isEmpty, "laying out sends nothing")
            XCTAssertEqual(model.pending != nil, confirming)
            return model.contentHeight
        }
        let without = height(nil, confirming: false)
        let with = height(Self.sharing(), confirming: false)
        let asking = height(Self.sharing(), confirming: true)
        XCTAssertGreaterThan(without, 0)
        XCTAssertGreaterThan(with, without + SharedMacsMiniMap.height)
        XCTAssertGreaterThan(asking, with)
    }

    // MARK: Layout

    /// The section lays out at the panel's content width in every state, a
    /// full one taller than a loading one, and laying it out sends nothing.
    func testSectionLaysOutAndSendsNothing() {
        func height(_ desk: Muster_App_DeskView) -> CGFloat {
            let recorder = SharedMacsRecorder()
            var height: CGFloat = 0
            withHostedPanelContent(SharedMacsSection(view: desk, send: recorder.send)) { host in
                XCTAssertTrue(recorder.pressed.isEmpty, "laying out sends nothing")
                XCTAssertTrue(recorder.desk.isEmpty)
                XCTAssertEqual(host.fittingSize.width, 336, accuracy: 1)
                height = host.fittingSize.height
            }
            return height
        }
        let waiting = height(Self.loading())
        let full = height(Self.sharing())
        XCTAssertGreaterThan(waiting, 0)
        XCTAssertGreaterThan(full, waiting + SharedMacsMiniMap.height)
    }
}
#endif
