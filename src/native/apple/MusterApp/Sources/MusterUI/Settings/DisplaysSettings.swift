#if os(macOS)
import MusterCore
import SwiftUI

/// Settings › Displays (ADR 0438 §4): this Mac's displays from
/// `MonitorsView`, until ADR 0433 adds other Macs'. Each display shows its
/// detail line, its brightness, how it is controlled, the DDC/CI switch and
/// Rust's actions; displays this Mac disconnected are listed with Reconnect
/// and Forget. Every string but the labels of the controls is Rust's.
///
/// Dim all, Restore, "Ask before dimming" and "Who can change these
/// displays" wait for ADR 0433: `MonitorsView` projects none of them yet.
struct DisplaysSettings: View {
    let monitors: Muster_App_MonitorsView
    let actions: SettingsActions

    /// The page's sections, in order.
    enum Part: Hashable {
        case loading
        /// A `MonitorGroup`, by its key.
        case group(String)
        case disconnected
        case notice
    }

    /// Which sections show for a view (ADR 0438 §4).
    static func sections(_ monitors: Muster_App_MonitorsView) -> [Part] {
        var parts: [Part] = []
        if monitors.loading { parts.append(.loading) }
        parts += monitors.groups.map { .group($0.key) }
        if !monitors.disconnected.isEmpty { parts.append(.disconnected) }
        if !monitors.notice.isEmpty || !monitors.emptyText.isEmpty { parts.append(.notice) }
        return parts
    }

    var body: some View {
        ForEach(Self.sections(monitors), id: \.self) { part in
            switch part {
            case .loading:
                Section {
                    ProgressView().controlSize(.small)
                        .accessibilityIdentifier("settings-displays-loading")
                }
            case .group(let key):
                if let group = monitors.groups.first(where: { $0.key == key }) {
                    groupSection(group)
                }
            case .disconnected:
                disconnected
            case .notice:
                notice
            }
        }
    }

    private func groupSection(_ group: Muster_App_MonitorGroup) -> some View {
        Section {
            ForEach(group.rows, id: \.key) { row in
                DisplayRow(row: row, actions: actions)
            }
        } header: {
            HStack {
                Text(group.title)
                Spacer()
                Text(group.summary)
            }
        }
    }

    private var disconnected: some View {
        Section {
            ForEach(monitors.disconnected, id: \.key) { display in
                HStack(alignment: .firstTextBaseline) {
                    Text(display.title).lineLimit(1).truncationMode(.tail)
                        .help(display.title)
                    Spacer()
                    SettingsActionRow(actions: display.actions, row: display.key, sender: actions)
                }
                .accessibilityIdentifier("settings-\(display.key)")
            }
        } header: {
            Text("Disconnected")
        }
    }

    private var notice: some View {
        Section {
            if !monitors.notice.isEmpty {
                Text(monitors.notice).foregroundStyle(SettingsTone.color(monitors.noticeTone))
                    .accessibilityIdentifier("settings-displays-notice")
            }
            if !monitors.emptyText.isEmpty {
                Text(monitors.emptyText).foregroundStyle(.secondary)
            }
        }
    }
}

/// One display: its name and detail line, the brightness slider, the
/// Control line with Rust's state, "Use DDC/CI for this display" and the
/// row's actions (Disconnect…, Refresh, Try Again).
private struct DisplayRow: View {
    let row: Muster_App_MonitorRow
    let actions: SettingsActions
    @State private var slider = DisplayLevelSlider()

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(row.title).font(.headline).lineLimit(1).truncationMode(.tail)
                .help(row.title)
            if !row.detail.isEmpty {
                Text(row.detail).font(.caption).foregroundStyle(.secondary)
            }
            if row.hasLevel_p {
                brightness
            }
            if !row.methodText.isEmpty {
                LabeledContent("Control") {
                    Text(row.methodText).multilineTextAlignment(.trailing)
                }
            }
            if !row.stateText.isEmpty {
                Text(row.stateText).font(.caption).foregroundStyle(SettingsTone.color(row.tone))
                    .accessibilityIdentifier("settings-\(row.key)-state")
            }
            if row.ddcAvailable {
                Toggle("Use DDC/CI for this display", isOn: Binding(
                    get: { row.ddcEnabled },
                    set: { actions.setDdc(row, enabled: $0) }
                ))
                .toggleStyle(.switch)
                .accessibilityIdentifier("settings-\(row.key)-ddc")
            }
            if !row.actions.isEmpty {
                HStack {
                    Spacer()
                    SettingsActionRow(actions: row.actions, row: row.key, sender: actions)
                }
            }
        }
        .padding(.vertical, 4)
        .accessibilityIdentifier("settings-\(row.key)")
        .onChange(of: row) { slider.settle() }
    }

    private var brightness: some View {
        let adjustable = DisplayLevelSlider.adjustable(row)
        let percent = Self.percentText(slider.shown(row))
        return HStack {
            Text("Brightness")
            Slider(value: Binding(
                get: { Double(slider.shown(row)) },
                set: { send(slider.move(to: $0, row: row)) }
            ), in: 0...100) { editing in
                if editing { slider.begin() } else { send(slider.end(row: row)) }
            }
            .disabled(!adjustable)
            .accessibilityLabel(row.a11YLabel)
            .accessibilityValue(percent)
            .accessibilityAdjustableAction { direction in
                switch direction {
                case .increment: send(slider.step(up: true, row: row))
                case .decrement: send(slider.step(up: false, row: row))
                @unknown default: break
                }
            }
            .accessibilityIdentifier("settings-\(row.key)-level")
            // A blocked row's state text says why; it replaces the percent.
            if adjustable {
                Text(percent).monospacedDigit().foregroundStyle(.secondary)
                    .frame(minWidth: 40, alignment: .trailing)
                    .accessibilityHidden(true)
            }
        }
    }

    private func send(_ level: Muster_App_SetLevel?) {
        if let level { actions.setLevel(level) }
    }

    /// A percent in the person's locale, such as "64%" or "64 %".
    static func percentText(_ percent: UInt32) -> String {
        (Double(percent) / 100).formatted(.percent.precision(.fractionLength(0)))
    }
}
#endif
