#if os(macOS)
import MusterCore
import SwiftUI

/// The one "Shared Macs" tile on Settings › Member permissions and Settings ›
/// Access to this device (archived ADR 0438 §6): Rust's count of added Macs and
/// Manage…, which opens Settings › Shared Macs through Rust. Sharing is
/// edited only there, so the tile shows no switch. On the Access page it
/// also mirrors, read-only, what each added Mac may do on this Mac: its
/// name and Rust's inbound access line (ADR 0017 `DeskMemberRow.inbound`),
/// in that line's tone. Swift composes no access text.
struct SharedMacsTile: View {
    let desk: Muster_App_DeskView
    let actions: SettingsActions
    /// Whether the tile lists each Mac's access to this Mac (the Access
    /// page).
    var showsAccess = false

    /// One read-only line of the Access mirror.
    struct AccessLine: Equatable {
        /// The member row's key.
        let key: String
        let name: String
        let text: String
        let tone: Muster_App_Tone
    }

    /// The Access mirror: every added Mac in Rust's order, with its inbound
    /// line ("Mac-B can use this Mac", "Not shared with Mac-B"); a Mac
    /// whose line is empty is left out.
    static func accessLines(_ desk: Muster_App_DeskView) -> [AccessLine] {
        desk.members.compactMap { member in
            guard member.hasInbound, !member.inbound.text.isEmpty else { return nil }
            return AccessLine(key: member.key, name: member.name, text: member.inbound.text, tone: member.inbound.tone)
        }
    }

    /// Whether the Members and Access pages show the tile: while this core
    /// projects sharing (a macOS desktop, archived ADR 0436 §2.4), even while musterd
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
        VStack(alignment: .leading, spacing: 6) {
            header
            if showsAccess {
                ForEach(Self.accessLines(desk), id: \.key) { line in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(line.name).lineLimit(1).truncationMode(.tail)
                            .help(line.name)
                            .layoutPriority(1)
                        Spacer(minLength: 8)
                        Text(line.text).foregroundStyle(MusterTokens.foreground(line.tone))
                            .multilineTextAlignment(.trailing)
                    }
                    .font(.callout)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("settings-\(line.key)-access")
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-shared-macs-tile")
    }

    private var header: some View {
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
                // Rust's "Checking sharing…", spoken and on hover.
                ProgressView().controlSize(.small)
                    .help(desk.loadingText)
                    .accessibilityLabel(Text(desk.loadingText))
            }
            if desk.hasManage {
                SettingsActionButton(action: desk.manage, row: desk.key, actions: actions)
                    .accessibilityIdentifier("settings-shared-macs-manage")
            }
        }
    }
}
#endif
