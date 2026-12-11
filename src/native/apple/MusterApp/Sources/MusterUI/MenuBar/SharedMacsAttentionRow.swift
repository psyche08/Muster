// One sharing attention row of the panel's Needs attention list (ADR 0437
// §7, ADR 0436 §7, menu-bar-ui §3.6 and §4.3): an invite with Allow… and
// Decline, the one-time clipboard notice with Dismiss, and the other desk
// kinds. Rows arrive in MenuBarView.attention, which Rust orders and caps,
// so the Needs attention section draws them; the Shared Macs section does
// not repeat them. The row is generic: title, detail, scope label and
// Rust's actions. "Allow…" carries a Confirm, so a grant is two deliberate
// clicks and never one, with no checkbox.
#if os(macOS)
import MusterCore
import SwiftUI

struct SharedMacsAttentionRow: View {
    let row: Muster_App_MenuAttentionRow
    let actions: SharedMacsActions
    @State private var pending: SharedMacsPending?

    init(row: Muster_App_MenuAttentionRow, send: @escaping (Intent) -> Void,
         present: @escaping (Muster_App_Presentation) -> Void = { _ in }) {
        self.row = row
        self.actions = SharedMacsActions(send: send, present: present)
    }

    /// What VoiceOver reads, in order: the row, then each button.
    static func accessibilityLabels(_ row: Muster_App_MenuAttentionRow) -> [String] {
        [rowLabel(row)] + row.actions.map(\.label)
    }

    /// Title, detail and scope, as one element (menu-bar-ui §11.1).
    static func rowLabel(_ row: Muster_App_MenuAttentionRow) -> String {
        [row.title, row.detail, row.scopeLabel].filter { !$0.isEmpty }.joined(separator: ", ")
    }

    /// The glyph of a kind; the title says the same.
    static func symbol(_ kind: Muster_App_AttentionKind) -> String {
        switch kind {
        case .attentionDeskInvite: "person.crop.circle.badge.plus"
        case .attentionClipboardNotice: "doc.on.clipboard"
        case .attentionPermission: "lock.shield"
        case .attentionDeskInterrupted: "pause.circle"
        case .attentionDeskEnded: "arrow.uturn.backward.circle"
        case .attentionRelayBlocked: "network"
        case .attentionNeedsUpdate: "arrow.down.circle"
        case .attentionDisplayFailed, .attentionReconnectFailed, .attentionDimResult: "display"
        case .attentionService, .attentionUnspecified, .UNRECOGNIZED: "exclamationmark.circle"
        }
    }

    var body: some View {
        HStack(alignment: .top, spacing: MusterSpace.m) {
            Image(systemName: Self.symbol(row.kind))
                .font(.system(size: MusterIcon.control))
                .foregroundStyle(sharedMacsToneColor(row.tone))
                .frame(width: MusterIcon.glyphBox, height: MusterIcon.glyphBox)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: MusterSpace.xs) {
                VStack(alignment: .leading, spacing: MusterSpace.xxs) {
                    Text(row.title).chatFont(.control).foregroundStyle(MusterTokens.color(.textPrimary))
                    if !row.detail.isEmpty {
                        Text(row.detail).chatFont(.caption).foregroundStyle(detailColor)
                    }
                    if !row.scopeLabel.isEmpty {
                        Text(row.scopeLabel).chatFont(.badge).foregroundStyle(MusterTokens.color(.textTertiary))
                    }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(Text(Self.rowLabel(row)))
                if pending == nil, !row.actions.isEmpty {
                    SharedMacsButtonRow(actions: row.actions) { action in
                        pending = actions.press(action, row: row.key, anchor: row.key)
                    }
                }
                if let pending {
                    SharedMacsConfirmView(
                        pending: pending,
                        cancel: { self.pending = nil },
                        confirm: {
                            self.pending = nil
                            actions.confirm(pending)
                        })
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    /// FAILED and ATTENTION details take the tone's colour; others stay quiet.
    private var detailColor: Color {
        switch row.tone {
        case .failed, .attention: sharedMacsToneColor(row.tone)
        default: MusterTokens.color(.textSecondary)
        }
    }
}
#endif
