// What the panel's Shared Macs section sends (ADR 0437 §7, ADR 0436 §2.5).
// A control that carries a value sends its typed DeskIntent; a button sends
// Intent.menu_action with the key of the message that carries it, at once
// or after its inline confirmation. Swift never reads an action's id, and a
// grant is never one click (menu-bar-ui §4.4).
#if os(macOS)
import Foundation
import MusterCore

/// A press waiting for its inline confirmation. The panel opens no sheet
/// or alert (ADR 0437 §7), so the confirmation expands under the element
/// that asked; only its confirm button sends.
struct SharedMacsPending: Equatable {
    /// What confirming sends.
    enum Send: Equatable {
        /// A `PanelAction`, as `Intent.menu_action{row, id}`.
        case action(Muster_App_PanelAction)
        /// "Share with {mac}" turned on: `DeskIntent.set_share{device_id, on: true}`.
        case share(deviceID: String)
    }

    /// The section element the confirmation shows under.
    var anchor: String
    /// The key of the message that carries the action.
    var row: String
    var send: Send
    var title: String
    var message: [String]
    var confirmLabel: String
    var cancelLabel: String
    var destructive: Bool

    /// Rust's `Confirm` of an action.
    init(anchor: String, row: String, action: Muster_App_PanelAction) {
        let confirm = action.confirm
        self.anchor = anchor
        self.row = row
        self.send = .action(action)
        self.title = confirm.title
        self.message = confirm.message.isEmpty ? [] : [confirm.message]
        self.confirmLabel = confirm.confirmLabel.isEmpty ? action.label : confirm.confirmLabel
        self.cancelLabel = confirm.cancelLabel.isEmpty ? String(localized: "Cancel") : confirm.cancelLabel
        self.destructive = action.role == .destructive
    }

    /// Turning a member's share on: a grant, asked with Rust's own text
    /// ("Share with Mac-B", what the switch shares, the concealed note).
    init(anchor: String, share member: Muster_App_DeskMemberRow, in view: Muster_App_DeskView) {
        self.anchor = anchor
        self.row = member.key
        self.send = .share(deviceID: member.deviceID)
        self.title = member.shareLabel
        self.message = [view.switchCaption, view.concealedNote].filter { !$0.isEmpty }
        self.confirmLabel = String(localized: "Share")
        self.cancelLabel = String(localized: "Cancel")
        self.destructive = false
    }
}

/// Sends what the section's controls ask for.
struct SharedMacsActions {
    let send: (Intent) -> Void
    /// What an action's presentation asks for once it was sent, such as
    /// raising the main window (RAISE_MAIN_WINDOW).
    let present: (Muster_App_Presentation) -> Void

    /// A button. A disabled one sends nothing; one with a `Confirm` returns
    /// the confirmation to show and sends nothing yet; any other sends at
    /// once, then its presentation applies.
    @discardableResult
    func press(_ action: Muster_App_PanelAction, row: String, anchor: String) -> SharedMacsPending? {
        guard action.enabled else { return nil }
        if action.hasConfirm {
            return SharedMacsPending(anchor: anchor, row: row, action: action)
        }
        menuAction(action, row: row)
        return nil
    }

    /// The confirm button of an inline confirmation. The panel never offers
    /// "don't ask again" for a grant, so `dont_ask` stays false (ADR 0436
    /// §7, R12).
    func confirm(_ pending: SharedMacsPending) {
        switch pending.send {
        case .action(let action):
            menuAction(action, row: pending.row)
        case .share(let deviceID):
            desk(.setShare(Muster_App_DeskShare.with {
                $0.deviceID = deviceID
                $0.on = true
            }))
        }
    }

    /// "Share with other Macs".
    func setEnabled(_ on: Bool) {
        desk(.setEnabled(on))
    }

    /// "Share with {mac}" in the panel. Turning it on grants access, so it
    /// always asks first. Turning it off stops both directions and the
    /// clipboard, so it asks with the row's own confirmed action (Rust's
    /// "Stop Sharing with {mac}…") when the row offers one, and otherwise
    /// sends at once, as the Settings switch does (ADR 0436 §5).
    @discardableResult
    func setShare(_ member: Muster_App_DeskMemberRow, on: Bool, in view: Muster_App_DeskView,
                  anchor: String) -> SharedMacsPending? {
        if on {
            return SharedMacsPending(anchor: anchor, share: member, in: view)
        }
        if let stop = member.menuActions.first(where: { $0.enabled && $0.hasConfirm }) {
            return SharedMacsPending(anchor: anchor, row: member.key, action: stop)
        }
        desk(.setShare(Muster_App_DeskShare.with {
            $0.deviceID = member.deviceID
            $0.on = false
        }))
        return nil
    }

    private func desk(_ op: Muster_App_DeskIntent.OneOf_Op) {
        send(Intent.with { $0.it = .desk(Muster_App_DeskIntent.with { $0.op = op }) })
    }

    private func menuAction(_ action: Muster_App_PanelAction, row: String) {
        send(Intent.with {
            $0.it = .menuAction(Muster_App_MenuAction.with {
                $0.rowKey = row
                $0.actionID = action.id
            })
        })
        present(action.presentation)
    }
}
#endif
