// Rust's menu bar, sharing and displays views as the panel tests use them,
// with a host that records what the panel asks of the app. Rust text is
// synthetic, in English and Chinese.
#if os(macOS)
import Foundation
import MusterCore
@testable import MusterUI

enum PanelFixtures {
    static func action(_ id: String, _ label: String, role: Muster_App_ActionRole = .secondary,
                       confirm: Muster_App_Confirm? = nil, enabled: Bool = true,
                       presentation: Muster_App_Presentation = .none) -> Muster_App_PanelAction {
        Muster_App_PanelAction.with {
            $0.id = id
            $0.label = label
            $0.role = role
            if let confirm { $0.confirm = confirm }
            $0.enabled = enabled
            $0.disabledReason = enabled ? "" : "Keep at least one display connected"
            $0.presentation = presentation
        }
    }

    static func confirm(_ title: String, message: String = "", confirm: String = "", cancel: String = "Cancel",
                        offerDontAsk: Bool = false) -> Muster_App_Confirm {
        Muster_App_Confirm.with {
            $0.title = title
            $0.message = message
            $0.confirmLabel = confirm
            $0.cancelLabel = cancel
            $0.offerDontAsk = offerDontAsk
        }
    }

    /// Mac-C's invite: Allow… asks first, with no checkbox.
    static let invite = Muster_App_MenuAttentionRow.with {
        $0.key = "desk.invite.mac-c"
        $0.kind = .attentionDeskInvite
        $0.tone = .attention
        $0.title = "Mac-C wants to share keyboard and mouse"
        $0.detail = "Allowing lets Mac-C move its pointer onto this Mac."
        $0.scopeLabel = "Mac-C"
        $0.actions = [
            action("allow", "Allow…", role: .primary,
                   confirm: confirm("Share with Mac-C?", message: "Items a password manager marks as concealed are never shared",
                                    confirm: "Allow")),
            action("decline", "Decline"),
        ]
    }

    static let permission = Muster_App_MenuAttentionRow.with {
        $0.key = "desk.permission.accessibility"
        $0.kind = .attentionPermission
        $0.tone = .failed
        $0.title = "辅助功能未对 musterd 开启"
        $0.detail = "共享这台 Mac 的键盘和鼠标需要它。"
        $0.scopeLabel = "这台 Mac"
        $0.actions = [action("request", "Request Access", role: .primary),
                      action("open_muster_settings", "Open Settings", presentation: .raiseMainWindow)]
    }

    static func session(_ key: String, kind: Muster_App_MenuSessionKind, title: String,
                        progress: Muster_App_ChatTurnProgress? = nil,
                        actions: [Muster_App_PanelAction] = []) -> Muster_App_MenuSessionRow {
        Muster_App_MenuSessionRow.with {
            $0.key = key
            $0.kind = kind
            $0.title = title
            $0.originLabel = "Codex · Mac-B"
            $0.hint = kind == .menuSessionWorking ? "Working" : "Waiting for approval"
            if let progress { $0.progress = progress }
            $0.actions = actions
        }
    }

    static let working = session("mac-b/codex/s1", kind: .menuSessionWorking, title: "Fix the login race",
                                 progress: .with { $0.startedUnix = 1_800_000_000; $0.tokensLabel = "3.4k tokens" })
    static let approval = session("mac-b/codex/s2", kind: .menuSessionNeedsApproval, title: "Migrate roster store")

    static let devices: [Muster_App_MenuDeviceRow] = [
        .with { $0.deviceID = "mac-a"; $0.name = "Mac-A (this Mac)"; $0.kind = .deviceKindMac; $0.presence = .online
            $0.presenceText = "Online"; $0.thisDevice = true },
        .with { $0.deviceID = "mac-b"; $0.name = "Mac-B"; $0.kind = .deviceKindMac; $0.presence = .offline
            $0.presenceText = "离线" },
    ]

    static func more(_ count: UInt32, _ label: String) -> Muster_App_More {
        .with { $0.count = count; $0.label = label }
    }

    static func menuBar(attention: [Muster_App_MenuAttentionRow] = [invite, permission],
                        sessions: [Muster_App_MenuSessionRow] = [approval, working],
                        service: Muster_App_ServiceState = .serviceReady,
                        focus: Muster_App_MenuFocus = .firstAttention, focusID: UInt64 = 1,
                        pauseAndQuit: String = "Pause Sharing and Quit") -> Muster_App_MenuBarView {
        Muster_App_MenuBarView.with {
            $0.supported = true
            $0.service = service
            $0.summary = "1 problem · 1 session needs you · 1 working"
            $0.iconLabel = "Muster: 1 problem"
            $0.attention = attention
            $0.attentionMore = more(2, "2 more in Muster")
            $0.sessions = sessions
            $0.sessionsMore = more(1, "1 more in Muster")
            $0.sessionsEmpty = sessions.isEmpty ? "No sessions need you" : ""
            $0.devices = devices
            $0.quitKeepsSharing = !pauseAndQuit.isEmpty
            $0.quitCaption = pauseAndQuit.isEmpty ? "" : "Sharing with your other Macs continues"
            $0.pauseAndQuitLabel = pauseAndQuit
            $0.focus = focus
            $0.focusID = focusID
        }
    }

    static func desk(pausedForQuit: UInt64 = 0) -> Muster_App_DeskView {
        Muster_App_DeskView.with {
            $0.supported = true
            $0.key = "desk"
            $0.enabled = true
            $0.status = "Ready"
            $0.pausedForQuit = pausedForQuit
        }
    }

    static func monitorRow(_ uuid: String, title: String, apply: Muster_App_ApplyMode = .continuous,
                           applied: UInt32 = 64, target: UInt32? = nil, write: Muster_V1_MonitorWrite = .idle,
                           block: Muster_App_DisplayBlock = .none, stateText: String = "",
                           actions: [Muster_App_PanelAction] = []) -> Muster_App_MonitorRow {
        Muster_App_MonitorRow.with {
            $0.key = "monitors.\(uuid)"
            $0.uuid = uuid
            $0.title = title
            $0.apply = apply
            $0.previewIntervalMs = 50
            $0.hasLevel_p = true
            $0.appliedPercent = applied
            if let target { $0.hasTarget_p = true; $0.targetPercent = target }
            $0.write = write
            $0.block = block
            $0.tone = write == .failed ? .failed : (write == .deferred ? .progress : .plain)
            $0.stateText = stateText
            $0.actions = actions
            $0.a11YLabel = "\(title) brightness"
        }
    }

    static let disconnect = action("disconnect", "Disconnect…", role: .destructive,
                                   confirm: confirm("Disconnect Studio Display?",
                                                    message: "It turns off as if unplugged until you reconnect it here or restart this Mac.",
                                                    confirm: "Disconnect"))

    static func monitors() -> Muster_App_MonitorsView {
        Muster_App_MonitorsView.with {
            $0.supported = true
            $0.scopeLabel = "This Mac"
            $0.groups = [.with {
                $0.key = "monitors.group.mac-a"
                $0.deviceID = "mac-a"
                $0.title = "This Mac"
                $0.thisMac = true
                $0.expanded = true
                $0.summary = "2 displays"
                $0.rows = [
                    monitorRow("uuid-built-in", title: "Built-in Retina Display"),
                    monitorRow("uuid-studio", title: "Studio Display", apply: .onRelease, applied: 40, target: 55,
                               write: .pending, actions: [disconnect, action("refresh", "Refresh")]),
                ]
            }]
            $0.disconnected = [.with {
                $0.key = "monitors.disconnected.uuid-lg"
                $0.uuid = "uuid-lg"
                $0.title = "LG UltraFine"
                $0.actions = [action("reconnect", "Reconnect"), action("forget", "Forget")]
            }]
        }
    }
}

/// Records what the panel asks of the app, in order.
@MainActor
final class PanelRecorder {
    enum Event: Equatable {
        case menuAction(String, String)
        case desk(Muster_App_DeskIntent.OneOf_Op)
        case monitors(Muster_App_MonitorsIntent.OneOf_Op)
        case selectDevice(String)
        case openAgents(String)
        case showMain, showSettings, close, terminate
        case announce(String)
        case warn
    }

    var events: [Event] = []
    /// Delayed closures, run by `fire()`.
    var timers: [(TimeInterval, @MainActor () -> Void)] = []
    var nextID: UInt64 = 41

    var host: PanelHost {
        PanelHost(menuAction: { self.events.append(.menuAction($0, $1)) },
                  desk: { self.events.append(.desk($0)) },
                  monitors: { self.events.append(.monitors($0)) },
                  selectDevice: { self.events.append(.selectDevice($0)) },
                  openAgents: { self.events.append(.openAgents($0)) },
                  showMain: { self.events.append(.showMain) },
                  showSettings: { self.events.append(.showSettings) },
                  close: { self.events.append(.close) },
                  announce: { self.events.append(.announce($0)) })
    }

    var quit: PauseAndQuit.Host {
        PauseAndQuit.Host(send: { self.events.append(.desk(.pauseForQuit($0))) },
                          terminate: { self.events.append(.terminate) },
                          warn: { _ in self.events.append(.warn) },
                          after: { delay, run in self.timers.append((delay, run)) },
                          newID: { self.nextID += 1; return self.nextID })
    }

    func model() -> MenuPanelModel {
        MenuPanelModel(host: host, quit: quit)
    }

    func fire() {
        let due = timers
        timers = []
        for (_, run) in due { run() }
    }
}
#endif
