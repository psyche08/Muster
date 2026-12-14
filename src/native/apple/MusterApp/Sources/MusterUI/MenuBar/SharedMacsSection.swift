// ADR 0497. The panel exposes only the global switch. Settings owns the
// layout, permissions, members, and clipboard explanation.
#if os(macOS)
import MusterCore
import SwiftUI

struct SharedMacsSection: View {
    let view: Muster_App_DeskView
    var focus: FocusState<PanelFocusID?>.Binding?
    let send: PanelSend

    static func focusIDs(view: Muster_App_DeskView) -> [PanelFocusID] {
        !view.loading && view.switchEditable ? [.sharedMacs(view.key)] : []
    }

    @MainActor
    func switchToggled(_ on: Bool) {
        guard !view.loading, view.switchEditable else { return }
        send.desk(.setEnabled(on))
    }

    @ViewBuilder var body: some View {
        if !view.loading {
            Toggle(isOn: Binding(get: { view.enabled }, set: { switchToggled($0) })) {
                Text(view.switchLabel)
                    .chatFont(.control)
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .toggleStyle(.switch)
            .controlSize(.small)
            .disabled(!view.switchEditable)
            .focusable(view.switchEditable)
            .panelFocus(focus, .sharedMacs(view.key))
            .onKeyPress(keys: [.return, .space]) { _ in
                guard view.switchEditable else { return .ignored }
                switchToggled(!view.enabled)
                return .handled
            }
            .help(view.switchEditable ? String() : view.switchDisabledReason)
            .accessibilityHint(view.switchEditable ? String() : view.switchDisabledReason)
        } else {
            // Rust's "Checking sharing…" until musterd answers.
            HStack(spacing: MusterSpace.s) {
                Text(view.loadingText)
                    .chatFont(.control)
                    .foregroundStyle(MusterTokens.color(.textSecondary))
                    .lineLimit(1)
                    .fixedSize()
                ProgressView()
                    .controlSize(.mini)
                    .accessibilityHidden(true)
            }
        }
    }

    /// The presence dot's colour; Rust's `presence_text` says the same.
    static func presenceRole(_ presence: Muster_App_Presence) -> MusterColorRole {
        switch presence {
        case .online: .success
        case .reconnecting: .attention
        case .offline, .unknown, .UNRECOGNIZED: .neutral
        }
    }
}
#endif
