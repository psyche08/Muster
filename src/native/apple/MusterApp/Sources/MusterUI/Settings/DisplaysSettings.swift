#if os(macOS)
import MusterCore
import SwiftUI

/// Settings › Displays (ADR 0438 §4): this Mac's displays from
/// `MonitorsView`, read-only until the page's own slice (S18-3) adds the
/// brightness, DDC/CI and disconnect controls. Every string is Rust's.
struct DisplaysSettings: View {
    let monitors: Muster_App_MonitorsView

    var body: some View {
        if monitors.loading {
            Section {
                ProgressView().controlSize(.small)
                    .accessibilityIdentifier("settings-displays-loading")
            }
        }
        ForEach(monitors.groups, id: \.key) { group in
            Section {
                ForEach(group.rows, id: \.key) { row in
                    VStack(alignment: .leading, spacing: 3) {
                        Text(row.title).font(.headline)
                        if !row.detail.isEmpty {
                            Text(row.detail).font(.caption).foregroundStyle(.secondary)
                        }
                        if !row.methodText.isEmpty {
                            Text(row.methodText).font(.caption).foregroundStyle(.secondary)
                        }
                        if !row.stateText.isEmpty {
                            Text(row.stateText).font(.caption).foregroundStyle(SettingsTone.color(row.tone))
                        }
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("settings-\(row.key)")
                }
            } header: {
                HStack {
                    Text(group.title)
                    Spacer()
                    Text(group.summary)
                }
            }
        }
        if !monitors.notice.isEmpty || !monitors.emptyText.isEmpty {
            Section {
                if !monitors.notice.isEmpty {
                    Text(monitors.notice).foregroundStyle(SettingsTone.color(monitors.noticeTone))
                }
                if !monitors.emptyText.isEmpty {
                    Text(monitors.emptyText).foregroundStyle(.secondary)
                }
            }
        }
    }
}
#endif
