// The panel's Displays section, this Mac only (ADR 0437 §7, ADR 0436 §6,
// menu-bar-ui §3.1, §4.7 and §4.9): each group's rows with a brightness
// slider that follows Rust's `apply`, the write states, Disconnect…
// confirmed inline, the Disconnected list with Reconnect and Forget, then
// Rust's notice and empty text. The share switch never gates it, and there
// is no Dim all or Restore here (S13).
#if os(macOS)
import MusterCore
import SwiftUI

struct MonitorsPanelSection: View {
    let view: Muster_App_MonitorsView
    var focus: FocusState<PanelFocusID?>.Binding
    let send: PanelSend

    var body: some View {
        PanelSection(title: String(localized: "Displays"), scope: view.scopeLabel, id: .displays) {
            if view.loading, view.groups.isEmpty {
                HStack(spacing: MusterSpace.m) {
                    ProgressView().controlSize(.small)
                    Text("Reading displays…")
                        .chatFont(.caption)
                        .foregroundStyle(MusterTokens.color(.textSecondary))
                }
                .accessibilityElement(children: .combine)
            }
            ForEach(view.groups, id: \.key) { group in
                MonitorGroupView(group: group, focus: focus, send: send)
            }
            if !view.disconnected.isEmpty {
                Text("Disconnected")
                    .chatFont(.caption).fontWeight(.semibold)
                    .foregroundStyle(MusterTokens.color(.textSecondary))
                    .accessibilityAddTraits(.isHeader)
                    .padding(.top, MusterSpace.xs)
                ForEach(view.disconnected, id: \.key) { row in
                    DisconnectedMonitorRow(row: row, focus: focus)
                }
            }
            if !view.notice.isEmpty {
                Text(view.notice)
                    .chatFont(.caption)
                    .foregroundStyle(MusterTokens.color(MusterTokens.tone(view.noticeTone).foreground))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("panel.displays.notice")
            }
            if !view.emptyText.isEmpty {
                Text(view.emptyText)
                    .chatFont(.caption)
                    .foregroundStyle(MusterTokens.color(.textTertiary))
            }
        }
    }
}

/// One Mac's displays: its title and summary, then its rows while Rust
/// keeps it expanded.
struct MonitorGroupView: View {
    let group: Muster_App_MonitorGroup
    var focus: FocusState<PanelFocusID?>.Binding
    let send: PanelSend

    var body: some View {
        VStack(alignment: .leading, spacing: MusterSpace.s) {
            HStack(spacing: MusterSpace.m) {
                Text(group.title)
                    .chatFont(.control).fontWeight(.medium)
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .lineLimit(1)
                Spacer(minLength: MusterSpace.m)
                if !group.summary.isEmpty {
                    Text(group.summary)
                        .chatFont(.caption)
                        .foregroundStyle(MusterTokens.color(.textSecondary))
                        .lineLimit(1)
                }
            }
            .accessibilityElement(children: .combine)
            if group.expanded {
                ForEach(group.rows, id: \.key) { row in
                    MonitorRowView(row: row, focus: focus, send: send)
                }
            }
        }
    }
}

/// One display: glyph, name, the percent (or why it cannot change), the
/// slider, a pending glyph, Rust's state line with its PRIMARY action
/// (Try Again), and the other actions behind "…".
struct MonitorRowView: View {
    let row: Muster_App_MonitorRow
    var focus: FocusState<PanelFocusID?>.Binding
    let send: PanelSend
    @State private var control = BrightnessControl()
    @State private var flush: Task<Void, Never>?

    var body: some View {
        let shown = BrightnessControl.shown(row, dragging: control.dragging)
        VStack(alignment: .leading, spacing: MusterSpace.xs) {
            HStack(alignment: .top, spacing: MusterSpace.xs) {
                slider(shown: shown)
                let more = row.actions.filter { $0.role != .primary }
                if !more.isEmpty {
                    PanelActionMenu(actions: more, rowKey: row.key)
                }
            }
            if let line = MonitorRowText.stateLine(row) {
                HStack(spacing: MusterSpace.m) {
                    Text(line)
                        .chatFont(.caption)
                        .foregroundStyle(MusterTokens.color(MusterTokens.tone(row.tone).foreground))
                        .lineLimit(2)
                    Spacer(minLength: 0)
                }
                .padding(.leading, MusterIcon.glyphBox + MusterSpace.m)
            }
            let inline = row.actions.filter { $0.role == .primary }
            if !inline.isEmpty {
                PanelActionButtons(actions: inline, rowKey: row.key)
                    .padding(.leading, MusterIcon.glyphBox + MusterSpace.m)
            }
            InlineConfirmSlot(actions: row.actions.filter { $0.role != .primary }, rowKey: row.key)
        }
        .id(PanelFocusID.monitor(row.key))
        .accessibilityIdentifier("panel.display.\(row.key)")
        .onDisappear { flush?.cancel() }
    }

    /// The name, the trailing text and the slider, as one adjustable
    /// element for the keyboard and VoiceOver.
    private func slider(shown: UInt32) -> some View {
        VStack(alignment: .leading, spacing: MusterSpace.xxs) {
            HStack(spacing: MusterSpace.m) {
                PanelGlyph(symbol: row.builtIn ? "laptopcomputer" : "display")
                Text(row.title)
                    .chatFont(.control)
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .lineLimit(1).truncationMode(.tail)
                    .help(row.title)
                Spacer(minLength: MusterSpace.m)
                if MonitorRowText.pending(row) {
                    ProgressView().controlSize(.mini)
                        .frame(width: MusterIcon.inline, height: MusterIcon.inline)
                }
                Text(MonitorRowText.trailing(row, shown: shown))
                    .chatFont(.caption).monospacedDigit()
                    .foregroundStyle(MusterTokens.color(.textSecondary))
                    .lineLimit(1)
            }
            if row.hasLevel_p {
                Slider(value: Binding(get: { Double(shown) }, set: { moved(to: $0) }), in: 0...100) { editing in
                    if !editing { released() }
                }
                .controlSize(.small)
                .disabled(!BrightnessControl.adjustable(row))
                .focusable(false)
                .padding(.leading, MusterIcon.glyphBox + MusterSpace.m)
            }
        }
        .contentShape(Rectangle())
        .focusable()
        .focused(focus, equals: .monitor(row.key))
        .onKeyPress(.leftArrow) { step(-1) }
        .onKeyPress(.rightArrow) { step(1) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.a11YLabel.isEmpty ? row.title : row.a11YLabel)
        .accessibilityValue(MonitorRowText.accessibilityValue(row, shown: shown))
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: _ = step(1)
            case .decrement: _ = step(-1)
            @unknown default: break
            }
        }
    }

    private func moved(to value: Double) {
        let percent = UInt32(max(0, min(100, value.rounded())))
        let now = ProcessInfo.processInfo.systemUptime
        if let preview = control.drag(row, to: percent, at: now) {
            send.monitors(.setLevel(preview))
        }
        scheduleFlush()
    }

    /// A held preview goes out when its interval passes, if the drag is
    /// still on.
    private func scheduleFlush() {
        guard flush == nil, let due = control.throttle.due else { return }
        let wait = max(0, due - ProcessInfo.processInfo.systemUptime)
        flush = Task { @MainActor in
            try? await Task.sleep(for: .seconds(wait))
            flush = nil
            guard !Task.isCancelled else { return }
            if let preview = control.flush(row, at: ProcessInfo.processInfo.systemUptime) {
                send.monitors(.setLevel(preview))
            }
            scheduleFlush()
        }
    }

    private func released() {
        flush?.cancel()
        flush = nil
        if let commit = control.release(row) {
            send.monitors(.setLevel(commit))
        }
    }

    private func step(_ direction: Int) -> KeyPress.Result {
        guard let commit = BrightnessControl.step(row, direction: direction) else { return .ignored }
        send.monitors(.setLevel(commit))
        return .handled
    }
}

/// A display disconnected here, with Reconnect and Forget.
struct DisconnectedMonitorRow: View {
    let row: Muster_App_DisconnectedMonitor
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: MusterSpace.m) {
            PanelGlyph(symbol: "display", role: .neutral)
            Text(row.title)
                .chatFont(.control)
                .foregroundStyle(MusterTokens.color(.textSecondary))
                .lineLimit(1).truncationMode(.tail)
            Spacer(minLength: MusterSpace.m)
            PanelActionButtons(actions: row.actions, rowKey: row.key)
        }
        .focusable()
        .focused(focus, equals: .disconnected(row.key))
        .onKeyPress(.return) {
            guard let action = PanelTone.returnAction(row.actions) else { return .ignored }
            model.press(action, rowKey: row.key)
            return .handled
        }
        .id(PanelFocusID.disconnected(row.key))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("panel.disconnected.\(row.key)")
    }
}
#endif
