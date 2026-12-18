#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// One `PanelAction` as a Settings button (archived ADR 0438 §3): Rust's label,
/// styled by its role, enabled by Rust, with the reason it is disabled as
/// its tooltip.
struct SettingsActionButton: View {
    let action: Muster_App_PanelAction
    /// The key of the message that carries the action.
    let row: String
    let actions: SettingsActions

    var body: some View {
        let button = Button(action.label, role: action.role == .destructive ? .destructive : nil) {
            actions.press(action, row: row)
        }
        .disabled(!action.enabled)
        .help(action.enabled ? String() : action.disabledReason)
        .accessibilityHint(action.enabled ? String() : action.disabledReason)
        if action.role == .primary {
            button.buttonStyle(.borderedProminent)
        } else {
            button.buttonStyle(.bordered)
        }
    }
}

/// A row of actions that stacks when it does not fit, so no label is cut.
struct SettingsActionRow: View {
    let actions: [Muster_App_PanelAction]
    let row: String
    let sender: SettingsActions

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) { buttons }
            VStack(alignment: .leading, spacing: 6) { buttons }
        }
    }

    private var buttons: some View {
        ForEach(Array(actions.enumerated()), id: \.offset) { _, action in
            SettingsActionButton(action: action, row: row, actions: sender)
        }
    }
}

extension View {
    /// Shows a pending confirmation as an alert with Rust's title, message
    /// and labels; only the confirm button sends.
    func settingsConfirmation(_ pending: Binding<SettingsConfirmation?>, actions: SettingsActions) -> some View {
        alert(
            pending.wrappedValue?.title ?? String(),
            isPresented: Binding(
                get: { pending.wrappedValue != nil },
                set: { if !$0 { pending.wrappedValue = nil } }
            ),
            presenting: pending.wrappedValue
        ) { confirmation in
            Button(confirmation.cancelLabel, role: .cancel) {}
            Button(confirmation.confirmLabel, role: confirmation.destructive ? .destructive : nil) {
                actions.confirm(confirmation)
            }
        } message: { confirmation in
            Text(confirmation.message)
        }
    }
}
#endif
