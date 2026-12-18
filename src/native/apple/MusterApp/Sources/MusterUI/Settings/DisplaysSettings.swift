#if os(macOS)
import MusterCore
import SwiftUI

/// Settings › Displays (archived ADR 0438 §4): this Mac's displays from
/// `MonitorsView`, until archived ADR 0433 adds other Macs'. Each display shows its
/// detail line, its brightness, how it is controlled, the DDC/CI switch and
/// Rust's actions; displays this Mac disconnected are listed with Reconnect
/// and Forget. Every string but the labels of the controls is Rust's.
///
/// "Ask before dimming" writes musterd's stored setting once the displays
/// are listed; Dim all, Restore and "Who can change these displays" wait
/// for a later monitors slice (ADR 0017): `MonitorsView` projects none of them yet.
struct DisplaysSettings: View {
    let monitors: Muster_App_MonitorsView
    let actions: SettingsActions

    /// The page's sections, in order.
    enum Part: Hashable {
        case loading
        /// A `MonitorGroup`, by its key.
        case group(String)
        case disconnected
        /// "Ask before dimming", while Rust labels it.
        case options
        case notice
    }

    /// Which sections show for a view (archived ADR 0438 §4).
    static func sections(_ monitors: Muster_App_MonitorsView) -> [Part] {
        var parts: [Part] = []
        if monitors.loading { parts.append(.loading) }
        parts += monitors.groups.map { .group($0.key) }
        if !monitors.disconnected.isEmpty { parts.append(.disconnected) }
        if !monitors.askBeforeDimLabel.isEmpty { parts.append(.options) }
        if !monitors.notice.isEmpty || !monitors.emptyText.isEmpty { parts.append(.notice) }
        return parts
    }

    /// Rust's answer to a refused request: app-core leaves every row as it
    /// was and sets a FAILED notice, so a slider that waits for its echo
    /// stops waiting when this changes. The Flowbar notice (ATTENTION) is
    /// not a refusal.
    static func refusal(_ monitors: Muster_App_MonitorsView) -> String {
        monitors.noticeTone == .failed ? monitors.notice : ""
    }

    var body: some View {
        ForEach(Self.sections(monitors), id: \.self) { part in
            switch part {
            case .loading:
                Section {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.small).accessibilityHidden(true)
                        Text(monitors.loadingText).foregroundStyle(.secondary)
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("settings-displays-loading")
                }
            case .group(let key):
                if let group = monitors.groups.first(where: { $0.key == key }) {
                    groupSection(group)
                }
            case .disconnected:
                disconnected
            case .options:
                options
            case .notice:
                notice
            }
        }
    }

    private func groupSection(_ group: Muster_App_MonitorGroup) -> some View {
        Section {
            ForEach(group.rows, id: \.key) { row in
                DisplaysSettingsRow(row: row, refusal: Self.refusal(monitors), actions: actions)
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
                // VoiceOver names the display before Reconnect and Forget.
                .accessibilityElement(children: .contain)
                .accessibilityLabel(display.title)
                .accessibilityIdentifier("settings-\(display.key)")
            }
        } header: {
            Text("Disconnected")
        }
    }

    /// musterd's stored "Ask before dimming"; nothing dims here until
    /// archived ADR 0433.
    private var options: some View {
        Section {
            Toggle(monitors.askBeforeDimLabel,
                   isOn: Binding(get: { monitors.askBeforeDim }, set: { actions.setAskBeforeDim($0) }))
                .toggleStyle(.switch)
                .accessibilityIdentifier("settings-displays-ask-before-dim")
        }
    }

    private var notice: some View {
        Section {
            if !monitors.notice.isEmpty {
                Text(monitors.notice).foregroundStyle(MusterTokens.foreground(monitors.noticeTone))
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
struct DisplaysSettingsRow: View {
    let row: Muster_App_MonitorRow
    /// `DisplaysSettings.refusal`: a change ends the slider's hold.
    let refusal: String
    let actions: SettingsActions
    @State private var slider = DisplayLevelSlider()

    /// What a row shows under its title, in order (archived ADR 0438 §4).
    enum Part: Hashable {
        case detail
        /// The "Brightness" slider.
        case brightness
        /// The percent beside the slider.
        case percent
        /// "Control" with `method_text`.
        case control
        case state
        /// "Use DDC/CI for this display".
        case ddc
        case actions
    }

    /// Which parts a row shows: the slider only with a level, the percent
    /// only while the slider takes input (a blocked row's state text says
    /// why instead), and the DDC/CI switch only while DDC/CI is available.
    static func parts(_ row: Muster_App_MonitorRow) -> [Part] {
        var parts: [Part] = []
        if !row.detail.isEmpty { parts.append(.detail) }
        if row.hasLevel_p {
            parts.append(.brightness)
            if DisplayLevelSlider.adjustable(row) { parts.append(.percent) }
        }
        if !row.methodText.isEmpty { parts.append(.control) }
        if !row.stateText.isEmpty { parts.append(.state) }
        if row.ddcAvailable { parts.append(.ddc) }
        if !row.actions.isEmpty { parts.append(.actions) }
        return parts
    }

    var body: some View {
        let parts = Self.parts(row)
        VStack(alignment: .leading, spacing: 6) {
            Text(row.title).font(.headline).lineLimit(1).truncationMode(.tail)
                .help(row.title)
            if parts.contains(.detail) {
                Text(row.detail).font(.caption).foregroundStyle(.secondary)
            }
            if parts.contains(.brightness) {
                brightness(percent: parts.contains(.percent))
            }
            if parts.contains(.control) {
                LabeledContent("Control") {
                    Text(row.methodText).multilineTextAlignment(.trailing)
                }
            }
            if parts.contains(.state) {
                Text(row.stateText).font(.caption).foregroundStyle(MusterTokens.foreground(row.tone))
                    .accessibilityIdentifier("settings-\(row.key)-state")
            }
            if parts.contains(.ddc) {
                Toggle("Use DDC/CI for this display", isOn: Binding(
                    get: { row.ddcEnabled },
                    set: { actions.setDdc(row, enabled: $0) }
                ))
                .toggleStyle(.switch)
                .accessibilityIdentifier("settings-\(row.key)-ddc")
            }
            if parts.contains(.actions) {
                HStack {
                    Spacer()
                    SettingsActionRow(actions: row.actions, row: row.key, sender: actions)
                }
            }
        }
        .padding(.vertical, 4)
        // VoiceOver names the display before its switch and buttons, which
        // read the same on every row.
        .accessibilityElement(children: .contain)
        .accessibilityLabel(row.title)
        .accessibilityIdentifier("settings-\(row.key)")
        .onChange(of: row) { old, new in slider.settle(new, from: old) }
        .onChange(of: refusal) { _, new in if !new.isEmpty { slider.release() } }
        .task(id: slider.chosenAt) {
            guard slider.chosenAt != nil else { return }
            try? await Task.sleep(for: .seconds(DisplayLevelSlider.holdLimit))
            guard !Task.isCancelled else { return }
            slider.expire(now: Date())
        }
    }

    private func brightness(percent showsPercent: Bool) -> some View {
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
            if showsPercent {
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
