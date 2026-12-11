// What the panel's Shared Macs section asks of the panel (ADR 0437 §7,
// ADR 0436 §2.5). The section owns no confirmation and applies no
// presentation itself: every button goes through the panel's own press,
// which asks first when Rust's action carries a Confirm, sends
// Intent.menu_action{row_key, action_id} with the key of the message that
// carries the action, and then applies its presentation. The panel keeps the
// one open confirmation, clears it when the panel closes and cancels it on
// Esc before closing. A control that carries a value sends its typed
// DeskIntent. Swift never reads an action's id, and the panel has no
// one-click grant (menu-bar-ui §4.4). The panel builds its slot with
// `SharedMacsSend(panel:focus:)`; tests pass recorders.
#if os(macOS)
import MusterCore
import SwiftUI

/// The panel shell's slot for the Shared Macs section. Every member is
/// required, so a host cannot leave out a confirmation or a presentation.
struct SharedMacsSend {
    /// A button: the panel's press. A disabled action does nothing; one
    /// with a `Confirm` opens the panel's inline confirmation; any other is
    /// sent as `Intent.menu_action{row_key, action_id}`, and then its
    /// presentation applies (`RAISE_MAIN_WINDOW` closes the panel and raises
    /// the main window).
    let press: @MainActor (_ action: Muster_App_PanelAction, _ rowKey: String) -> Void
    /// A control that carries a value: its typed `DeskIntent`.
    let desk: @MainActor (_ op: Muster_App_DeskIntent.OneOf_Op) -> Void
    /// The panel's inline confirmation, drawn under the element whose
    /// actions are given: the open confirmation when it belongs to one of
    /// them under `rowKey`, otherwise nothing.
    let confirmation: @MainActor (_ rowKey: String, _ actions: [Muster_App_PanelAction]) -> AnyView
}

extension SharedMacsSend {
    /// The panel's own slot: its press and typed intents (`PanelSend`), and
    /// its inline confirmation, whose Cancel and confirm buttons join the
    /// panel's focus.
    init(panel: PanelSend, focus: FocusState<PanelFocusID?>.Binding) {
        self.init(press: panel.press, desk: panel.desk) { rowKey, actions in
            AnyView(InlineConfirmSlot(actions: actions, rowKey: rowKey, focus: focus))
        }
    }
}

/// One place an inline confirmation can open: a row key and the actions an
/// element offers under it.
struct SharedMacsConfirmationSlot: Equatable {
    var rowKey: String
    var actions: [Muster_App_PanelAction]
}
#endif
