// The buttons and the inline confirmation of the panel's Shared Macs
// section (ADR 0437 §7). A button is styled only by its role and drawn with
// the design tokens; a confirmation expands in place, with focus on Cancel,
// because the non-activating panel opens no sheet, alert or popover.
#if os(macOS)
import MusterCore
import SwiftUI

/// One `PanelAction` as a button: Rust's label, styled by its role, enabled
/// by Rust, with the reason it is disabled as its tooltip.
struct SharedMacsButton: View {
    let action: Muster_App_PanelAction
    let press: () -> Void

    var body: some View {
        Button(action.label, action: press)
            .buttonStyle(SharedMacsButtonStyle(role: action.role))
            .disabled(!action.enabled)
            .help(action.enabled ? String() : action.disabledReason)
            .accessibilityHint(action.enabled ? String() : action.disabledReason)
    }
}

/// A row of buttons that stacks when it does not fit, so no label is cut.
struct SharedMacsButtonRow: View {
    let actions: [Muster_App_PanelAction]
    let press: (Muster_App_PanelAction) -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: MusterSpace.s) { buttons }
            VStack(alignment: .leading, spacing: MusterSpace.s) { buttons }
        }
    }

    private var buttons: some View {
        ForEach(Array(actions.enumerated()), id: \.offset) { _, action in
            SharedMacsButton(action: action) { press(action) }
        }
    }
}

/// PRIMARY fills `accent` with an `onAccent` label; SECONDARY sits on
/// `wash`; DESTRUCTIVE does too, in `danger`.
struct SharedMacsButtonStyle: ButtonStyle {
    let role: Muster_App_ActionRole
    @Environment(\.isEnabled) private var isEnabled

    /// The label and fill roles a role draws with.
    static func colors(_ role: Muster_App_ActionRole) -> (label: MusterColorRole, fill: MusterColorRole) {
        switch role {
        case .primary: (.onAccent, .accent)
        case .destructive: (.danger, .wash)
        case .secondary, .UNRECOGNIZED: (.textPrimary, .wash)
        }
    }

    func makeBody(configuration: Configuration) -> some View {
        let colors = Self.colors(role)
        configuration.label
            .chatFont(.control)
            .lineLimit(1)
            .foregroundStyle(MusterTokens.color(colors.label))
            .padding(.horizontal, MusterSpace.m)
            .frame(minHeight: MusterIcon.minHit)
            .background(RoundedRectangle(cornerRadius: MusterRadius.m).fill(MusterTokens.color(colors.fill)))
            .overlay(RoundedRectangle(cornerRadius: MusterRadius.m)
                .strokeBorder(MusterTokens.color(.separator), lineWidth: role == .primary ? 0 : 1))
            .opacity(isEnabled ? (configuration.isPressed ? 0.8 : 1) : 0.5)
            .contentShape(RoundedRectangle(cornerRadius: MusterRadius.m))
    }
}

/// A confirmation expanded in place: Rust's title and message, then Cancel
/// and the confirm button. Esc cancels it before it closes the panel.
struct SharedMacsConfirmView: View {
    let pending: SharedMacsPending
    let cancel: () -> Void
    let confirm: () -> Void
    @FocusState private var cancelFocused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: MusterSpace.xs) {
            Text(pending.title)
                .chatFont(.control.weight(.semibold))
                .foregroundStyle(MusterTokens.color(.textPrimary))
                .accessibilityAddTraits(.isHeader)
            ForEach(Array(pending.message.enumerated()), id: \.offset) { _, line in
                Text(line)
                    .chatFont(.caption)
                    .foregroundStyle(MusterTokens.color(.textSecondary))
            }
            HStack(spacing: MusterSpace.s) {
                Spacer(minLength: 0)
                Button(pending.cancelLabel, action: cancel)
                    .buttonStyle(SharedMacsButtonStyle(role: .secondary))
                    .keyboardShortcut(.cancelAction)
                    .focused($cancelFocused)
                Button(pending.confirmLabel, action: confirm)
                    .buttonStyle(SharedMacsButtonStyle(role: pending.destructive ? .destructive : .primary))
            }
            .padding(.top, MusterSpace.xxs)
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(MusterSpace.m)
        .background(RoundedRectangle(cornerRadius: MusterRadius.m).fill(MusterTokens.color(.surface)))
        .overlay(RoundedRectangle(cornerRadius: MusterRadius.m).strokeBorder(MusterTokens.color(.separator)))
        .accessibilityElement(children: .contain)
        .onAppear { cancelFocused = true }
    }
}

/// A Rust tone's foreground as a SwiftUI colour.
func sharedMacsToneColor(_ tone: Muster_App_Tone) -> Color {
    MusterTokens.color(MusterTokens.tone(tone).foreground)
}
#endif
