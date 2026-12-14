// Shared Macs menu switch and rich Settings fixtures (ADR 0497).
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

    var send: PanelSend {
        PanelSend(press: { self.pressed.append(Pressed(id: $0.id, rowKey: $1)) },
                       desk: { self.desk.append($0) },
                       monitors: { _ in XCTFail("unexpected display intent") })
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
    /// members to exercise Settings-only data.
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

    func testThisMacSwitchSendsSetEnabled() {
        let recorder = SharedMacsRecorder()
        let section = SharedMacsSection(view: Self.sharing(), send: recorder.send)
        section.switchToggled(false)
        section.switchToggled(true)
        XCTAssertEqual(recorder.desk, [.setEnabled(false), .setEnabled(true)])
        XCTAssertTrue(recorder.pressed.isEmpty)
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

    func testOnlyTheGlobalSwitchIsFocusable() {
        var desk = Self.sharing()
        XCTAssertEqual(SharedMacsSection.focusIDs(view: desk), [.sharedMacs("desk")])
        desk.switchEditable = false
        let recorder = SharedMacsRecorder()
        for unavailable in [desk, Self.loading()] {
            XCTAssertTrue(SharedMacsSection.focusIDs(view: unavailable).isEmpty)
            SharedMacsSection(view: unavailable, send: recorder.send).switchToggled(true)
        }
        XCTAssertTrue(recorder.desk.isEmpty)
    }

    func testDetailsDoNotEnlargeTheMenuOrSendIntents() {
        func height(_ desk: Muster_App_DeskView) -> CGFloat {
            let recorder = SharedMacsRecorder()
            var height: CGFloat = 0
            withHostedPanelContent(SharedMacsSection(view: desk, send: recorder.send)) { host in
                XCTAssertEqual(host.fittingSize.width, 336, accuracy: 1)
                height = host.fittingSize.height
            }
            XCTAssertTrue(recorder.pressed.isEmpty)
            XCTAssertTrue(recorder.desk.isEmpty)
            return height
        }
        let full = Self.sharing()
        let bare = Muster_App_DeskView.with {
            $0.supported = true
            $0.switchLabel = full.switchLabel
            $0.enabled = true
            $0.switchEditable = true
        }
        let compact = height(bare)
        XCTAssertGreaterThan(compact, 0)
        XCTAssertLessThan(compact, 40)
        XCTAssertEqual(height(full), compact, accuracy: 1)
        XCTAssertGreaterThan(height(Self.loading()), 0)
    }
}
#endif
