#if canImport(SwiftUI)
import Foundation
import MusterCore
import SwiftUI

/// What a Settings control sends (archived ADR 0438 §2, §3). A control that carries
/// a value sends its typed intent; a button sends `menu_action` with the key
/// of the message that carries it, at once or after its confirmation, then
/// does what its `presentation` asks, as the panel does. Swift never reads
/// an action's id: it only sends it back.
struct SettingsActions {
    let send: (Intent.OneOf_It) -> Void
    /// Shows a confirmation; only its confirm button sends.
    let present: (SettingsConfirmation) -> Void
    /// What a sent button's `presentation` asks of the windows: Muster.app's
    /// `WindowPresenter` (`EnvironmentValues.presentAction`), nothing where
    /// no app hands one in.
    var raise: (Muster_App_Presentation) -> Void = { _ in }

    /// A button. A disabled one sends nothing; one with a Confirm asks first.
    func press(_ action: Muster_App_PanelAction, row: String) {
        guard action.enabled else { return }
        if action.hasConfirm {
            present(SettingsConfirmation(row: row, action: action))
        } else {
            menuAction(row: row, action: action)
        }
    }

    /// The confirm button of a confirmation. Settings never offers "don't
    /// ask again", so `dont_ask` stays false.
    func confirm(_ confirmation: SettingsConfirmation) {
        menuAction(row: confirmation.row, action: confirmation.action)
    }

    /// "Share with other Macs".
    func setEnabled(_ on: Bool) {
        desk(.setEnabled(on))
    }

    /// "Share with {mac}" flipped either way: Rust's `share_action`, which
    /// asks first when it turns a share on (archived ADR 0436 §5). Nothing here
    /// grants in one click.
    func flipShare(_ member: Muster_App_DeskMemberRow) {
        guard member.hasShareAction else { return }
        press(member.shareAction, row: member.key)
    }

    func setLockSource(_ value: String) {
        desk(.setLockSource(value))
    }

    /// "Allow sharing over relay connections".
    func setAllowRelay(_ allow: Bool) {
        desk(.setAllowRelay(allow))
    }

    /// "Connect over": every selection, as chosen. app-core writes only a
    /// real change, since every write forgets what a pair learned (ADR
    /// 0017, archived ADR 0436 §5), so the rule has one home.
    func setInterface(_ value: String) {
        desk(.setInterface(value))
    }

    /// A brightness slider's preview or commit (archived ADR 0438 §4).
    func setLevel(_ level: Muster_App_SetLevel) {
        monitors(.setLevel(level))
    }

    /// "Ask before dimming": musterd's stored setting (archived ADR 0438 §4).
    func setAskBeforeDim(_ ask: Bool) {
        monitors(.setAskBeforeDim(ask))
    }

    /// "Use DDC/CI for this display".
    func setDdc(_ row: Muster_App_MonitorRow, enabled: Bool) {
        monitors(.setDdc(Muster_App_SetDdc.with {
            $0.key = row.key
            $0.enabled = enabled
        }))
    }

    /// The page to show, sent by a sidebar choice (archived ADR 0436 §9).
    func open(_ section: Muster_App_SettingsSection) {
        send(.openSettings(Muster_App_OpenSettings.with { $0.section = section }))
    }

    private func desk(_ op: Muster_App_DeskIntent.OneOf_Op) {
        send(.desk(Muster_App_DeskIntent.with { $0.op = op }))
    }

    private func monitors(_ op: Muster_App_MonitorsIntent.OneOf_Op) {
        send(.monitors(Muster_App_MonitorsIntent.with { $0.op = op }))
    }

    private func menuAction(row: String, action: Muster_App_PanelAction) {
        send(.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = row
            $0.actionID = action.id
        }))
        raise(action.presentation)
    }
}

private struct PresentActionKey: EnvironmentKey {
    static let defaultValue: (Muster_App_Presentation) -> Void = { _ in }
}

extension EnvironmentValues {
    /// What a sent action's `presentation` asks of the windows. Muster.app
    /// hands in its `WindowPresenter.present(_:)` (archived ADR 0437 §2), so a
    /// Settings button that opens a page raises the main window the way the
    /// panel's and the status menu's do; MusterDev and the phone hand in
    /// nothing.
    public var presentAction: (Muster_App_Presentation) -> Void {
        get { self[PresentActionKey.self] }
        set { self[PresentActionKey.self] = newValue }
    }
}

/// A `PanelAction` waiting for its confirmation, shown as an alert with
/// Rust's text (archived ADR 0438 §3).
struct SettingsConfirmation: Identifiable {
    let id = UUID()
    let row: String
    let action: Muster_App_PanelAction

    var title: String { action.confirm.title }
    var message: String { action.confirm.message }
    var confirmLabel: String { action.confirm.confirmLabel.isEmpty ? action.label : action.confirm.confirmLabel }
    var cancelLabel: String {
        action.confirm.cancelLabel.isEmpty ? String(localized: "Cancel") : action.confirm.cancelLabel
    }
    var destructive: Bool { action.role == .destructive }
}
#endif
