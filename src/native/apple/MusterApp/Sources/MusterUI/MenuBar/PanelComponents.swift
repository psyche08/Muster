// The panel's building blocks (menu-bar-ui §3.1 and §8): a section with its
// title and scope label, a row's glyph box, Rust's buttons styled by role,
// and the inline confirmation. They draw Rust's text and send Rust's ids;
// they decide only how things look.
#if os(macOS)
import MusterCore
import SwiftUI

/// Whether the reader has moved focus in the panel with the arrow keys since
/// it opened. The panel focuses Rust's initial row on every open; that focus
/// is for the keyboard, not something to draw (ADR 0017).
struct PanelKeyboardFocusKey: EnvironmentKey { static let defaultValue = false }
extension EnvironmentValues {
    var panelKeyboardFocus: Bool {
        get { self[PanelKeyboardFocusKey.self] }
        set { self[PanelKeyboardFocusKey.self] = newValue }
    }
}

/// The panel draws no system focus ring (the accent-colored box around a
/// row). A row the reader reached with the keyboard gets a quiet wash, as a
/// menu highlights the item under the arrow keys.
private struct PanelFocusHighlight: ViewModifier {
    let focused: Bool
    @Environment(\.panelKeyboardFocus) private var keyboard
    func body(content: Content) -> some View {
        content
            .focusEffectDisabled()
            .background(
                RoundedRectangle(cornerRadius: MusterRadius.s, style: .continuous)
                    .fill(MusterTokens.color(.wash))
                    .padding(.horizontal, -MusterSpace.xs)
                    .opacity(focused && keyboard ? 1 : 0))
    }
}

extension View {
    /// `focused(_:equals:)` for a panel row, without the system focus ring.
    func panelFocused(_ focus: FocusState<PanelFocusID?>.Binding, equals id: PanelFocusID) -> some View {
        focused(focus, equals: id).modifier(PanelFocusHighlight(focused: focus.wrappedValue == id))
    }
}

/// A section: its title and scope label as one heading, then its rows.
struct PanelSection<Content: View>: View {
    let title: String
    var scope: String = ""
    let id: PanelSectionID
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: MusterSpace.s) {
            HStack(alignment: .firstTextBaseline, spacing: MusterSpace.m) {
                Text(title)
                    .chatFont(.caption).fontWeight(.semibold)
                    .foregroundStyle(MusterTokens.color(.textSecondary))
                    .lineLimit(1)
                    .layoutPriority(1)
                Spacer(minLength: MusterSpace.m)
                if !scope.isEmpty {
                    Text(scope)
                        .chatFont(.badge)
                        .foregroundStyle(MusterTokens.color(.textTertiary))
                        .lineLimit(1)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(PanelSpeech.heading(title, scope: scope))
            .accessibilityAddTraits(.isHeader)
            content
        }
        .padding(.horizontal, MusterSpace.l)
        .accessibilityIdentifier("panel.section.\(id.rawValue)")
    }
}

/// The hairline between sections.
struct PanelSeparator: View {
    var body: some View {
        Rectangle()
            .fill(MusterTokens.color(.separator))
            .frame(height: 1)
            .accessibilityHidden(true)
    }
}

/// A 16 pt glyph box in a role colour.
struct PanelGlyph: View {
    let symbol: String
    var role: MusterColorRole = .textSecondary

    var body: some View {
        Image(systemName: symbol)
            .font(.system(size: MusterIcon.control - 1))
            .foregroundStyle(MusterTokens.color(role))
            .frame(width: MusterIcon.glyphBox, height: MusterIcon.glyphBox)
            .accessibilityHidden(true)
    }
}

/// Rust's buttons for one row, styled only by `role` and sent by id with
/// the row's key. An action that asks first opens its confirmation inline
/// below the buttons; two buttons that do not fit side by side stack. Each
/// enabled button is in the panel's focus order after its row, with Full
/// Keyboard Access on or off.
struct PanelActionButtons: View {
    let actions: [Muster_App_PanelAction]
    let rowKey: String
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        if !actions.isEmpty {
            VStack(alignment: .leading, spacing: MusterSpace.s) {
                let model = model
                PanelActionRow(actions: actions, rowKey: rowKey, focus: focus) { model.press($0, rowKey: rowKey) }
                InlineConfirmSlot(actions: actions, rowKey: rowKey, focus: focus)
            }
        }
    }
}

/// Rust's buttons for one row, side by side or stacked when they do not
/// fit, each focusable as `.action(rowKey, id)`. Pressing one calls
/// `press`; the caller draws the inline confirmation.
struct PanelActionRow: View {
    let actions: [Muster_App_PanelAction]
    let rowKey: String
    /// The panel's focus; nil where no panel hosts the row (tests).
    var focus: FocusState<PanelFocusID?>.Binding?
    let press: @MainActor (Muster_App_PanelAction) -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: MusterSpace.m) { buttons }
            VStack(alignment: .leading, spacing: MusterSpace.s) { buttons }
        }
    }

    @ViewBuilder private var buttons: some View {
        ForEach(Array(actions.enumerated()), id: \.offset) { _, action in
            PanelActionButton(action: action, focusID: .action(rowKey, action.id), focus: focus) {
                press(action)
            }
        }
    }
}

/// One of Rust's buttons, focusable under `focusID`; Return and Space press
/// it.
struct PanelActionButton: View {
    let action: Muster_App_PanelAction
    let focusID: PanelFocusID
    /// The panel's focus; nil where no panel hosts the button (tests).
    var focus: FocusState<PanelFocusID?>.Binding?
    let run: () -> Void

    var body: some View {
        styled
            .focusable(action.enabled)
            .panelFocus(focus, focusID)
            .onKeyPress(keys: [.return, .space]) { _ in
                guard action.enabled else { return .ignored }
                run()
                return .handled
            }
    }

    @ViewBuilder private var styled: some View {
        let button = Button(action: run) {
            Text(action.label).lineLimit(1).fixedSize()
        }
        .disabled(!action.enabled)
        .help(action.enabled ? "" : action.disabledReason)
        .accessibilityHint(action.enabled ? "" : action.disabledReason)
        switch PanelActionStyle(action.role) {
        case .primary:
            button.buttonStyle(MusterPrimaryButtonStyle())
        case .secondary:
            button.buttonStyle(.bordered).controlSize(.small).foregroundStyle(MusterTokens.color(.textPrimary))
        case .destructive:
            button.buttonStyle(.bordered).controlSize(.small).foregroundStyle(MusterTokens.color(.danger))
        }
    }
}

/// The open confirmation, when it belongs to one of these actions.
struct InlineConfirmSlot: View {
    let actions: [Muster_App_PanelAction]
    let rowKey: String
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        if let pending = model.pending, pending.rowKey == rowKey,
           actions.contains(where: { $0.id == pending.action.id }) {
            InlineConfirm(action: pending.action, focus: focus,
                          cancel: { model.cancelPending() },
                          confirm: { model.confirmPending() })
        }
    }
}

/// Rust's Confirm inside the row: title, message, then Cancel and the
/// confirm button. Both are in the panel's focus order after the row
/// (`confirmCancel`, `confirmAction`); the model moves focus to Cancel when
/// it opens and back to the row when it closes. Never a sheet, an alert or
/// a popover over the non-activating panel (archived ADR 0437 §7).
struct InlineConfirm: View {
    let action: Muster_App_PanelAction
    var focus: FocusState<PanelFocusID?>.Binding
    let cancel: () -> Void
    let confirm: () -> Void
    /// VoiceOver moves to the title when the confirmation opens, so a
    /// VoiceOver user hears that it asked.
    @AccessibilityFocusState private var titleFocused: Bool

    var body: some View {
        let text = InlineConfirmText(action)
        VStack(alignment: .leading, spacing: MusterSpace.xs) {
            if !text.title.isEmpty {
                Text(text.title)
                    .chatFont(.control).fontWeight(.semibold)
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityFocused($titleFocused)
            }
            if !text.message.isEmpty {
                Text(text.message)
                    .chatFont(.caption)
                    .foregroundStyle(MusterTokens.color(.textSecondary))
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: MusterSpace.m) {
                Spacer(minLength: 0)
                Button(action: cancel) { Text(text.cancel).lineLimit(1).fixedSize() }
                    .buttonStyle(.bordered).controlSize(.small)
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .focusable()
                    .panelFocused(focus, equals: .confirmCancel)
                    .onKeyPress(keys: [.return, .space]) { _ in
                        cancel()
                        return .handled
                    }
                    .id(PanelFocusID.confirmCancel)
                    .accessibilityIdentifier("panel.confirm.cancel")
                PanelActionButton(action: text.confirmAction, focusID: .confirmAction, focus: focus, run: confirm)
                    .accessibilityIdentifier("panel.confirm.action")
            }
            .padding(.top, MusterSpace.xs)
        }
        .padding(MusterSpace.m)
        .background(MusterTokens.color(.wash), in: RoundedRectangle(cornerRadius: MusterRadius.m, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: MusterRadius.m, style: .continuous)
            .strokeBorder(MusterTokens.color(.separator)))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("panel.confirm")
        .onExitCommand(perform: cancel)
        .onAppear {
            // A turn later, like keyboard focus: focus set on the first
            // frame is often dropped on macOS.
            DispatchQueue.main.async { titleFocused = true }
        }
    }
}

extension View {
    /// Binds this control to the panel's focus as `id`, and names it `id`
    /// for the scroll view. Without a panel (tests), only the name.
    @ViewBuilder
    func panelFocus(_ focus: FocusState<PanelFocusID?>.Binding?, _ id: PanelFocusID) -> some View {
        if let focus {
            panelFocused(focus, equals: id).id(id)
        } else {
            self.id(id)
        }
    }
}

/// What an inline confirmation shows: Rust's Confirm, with the action's
/// own label and role for the confirm button.
struct InlineConfirmText: Equatable {
    var title: String
    var message: String
    var cancel: String
    /// The confirm button: the action relabelled with `confirm_label`.
    var confirmAction: Muster_App_PanelAction

    init(_ action: Muster_App_PanelAction) {
        let confirm = action.confirm
        title = confirm.title
        message = confirm.message
        cancel = confirm.cancelLabel.isEmpty ? String(localized: "Cancel") : confirm.cancelLabel
        var button = action
        button.label = confirm.confirmLabel.isEmpty ? action.label : confirm.confirmLabel
        button.clearConfirm()
        confirmAction = button
    }
}

/// Spoken text the panel puts together from Rust's fields.
enum PanelSpeech {
    /// Spoken parts as one list, the empty ones left out, punctuated as
    /// the language punctuates a list: "Mac-B, Offline" in English,
    /// "Mac-B，离线" in Chinese. The String Catalog's "%@, %@" is Swift's
    /// copy of Rust's `desk.a11y_join` (archived ADR 0436 §2.7, §10).
    static func join(_ parts: [String]) -> String {
        parts.filter { !$0.isEmpty }.reduce("") { list, item in
            list.isEmpty ? item : String(localized: "\(list), \(item)")
        }
    }

    /// "Sessions, All devices".
    static func heading(_ title: String, scope: String) -> String {
        join([title, scope])
    }

    /// A session row: its title, origin and hint, and on a WORKING row
    /// Rust's token count and the clock (ADR 0010): "Fix the login race,
    /// Codex · Mac-B, Working, 3.4k tokens, 4:12". NEEDS_* rows have no
    /// progress.
    static func session(_ row: Muster_App_MenuSessionRow, now: Date) -> String {
        let progress = row.hasProgress ? TurnProgress.parts(row.progress, now: now) : []
        return join([row.title, row.originLabel, row.hint] + progress)
    }

    /// An attention row: title, detail and scope.
    static func attention(_ row: Muster_App_MenuAttentionRow) -> String {
        join([row.title, row.detail, row.scopeLabel])
    }

    /// A device row: name and presence.
    static func device(_ row: Muster_App_MenuDeviceRow) -> String {
        join([row.name, row.presenceText])
    }
}
#endif
