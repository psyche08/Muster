#if os(macOS)
import MusterCore
import SwiftUI

/// The one "Shared Macs" tile on Settings › Member permissions and Settings ›
/// Access to this device (ADR 0438 §6): Rust's count of added Macs and
/// Manage…, which opens Settings › Shared Macs through Rust. Sharing is
/// edited only there, so this tile shows no switch and no per-Mac access:
/// ADR 0436 projects no read-only access text, and Swift composes none.
struct SharedMacsTile: View {
    let desk: Muster_App_DeskView
    let actions: SettingsActions

    /// Whether the Members and Access pages show the tile: while this core
    /// projects sharing (a macOS desktop, ADR 0436 §2.4), even while musterd
    /// restarts, since Manage… is navigation and not a claim.
    static func shows(_ vm: ViewModel) -> Bool {
        vm.desk.supported
    }

    /// Rust's count ("Shared Macs: 2"), which already names the tile; the
    /// bare title while musterd has not answered and the count is empty.
    static func title(_ desk: Muster_App_DeskView) -> String {
        desk.membersTile.isEmpty ? String(localized: "Shared Macs") : desk.membersTile
    }

    var body: some View {
        HStack(alignment: .center, spacing: 8) {
            Image(systemName: "keyboard")
                .foregroundStyle(desk.enabled ? Color.accentColor : .secondary)
                .accessibilityHidden(true)
            Text(Self.title(desk))
                .font(.subheadline.weight(.semibold))
                .lineLimit(1)
                .truncationMode(.tail)
                .help(Self.title(desk))
                .accessibilityIdentifier("settings-shared-macs-tile-title")
            Spacer(minLength: 4)
            if desk.loading {
                ProgressView().controlSize(.small)
            }
            if desk.hasManage {
                SettingsActionButton(action: desk.manage, row: desk.key, actions: actions)
                    .accessibilityIdentifier("settings-shared-macs-manage")
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-shared-macs-tile")
    }
}
#endif
