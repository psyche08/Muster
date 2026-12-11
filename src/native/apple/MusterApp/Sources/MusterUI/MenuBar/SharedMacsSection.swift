// The slot for the panel's Shared Macs section (ADR 0437 §7, S17-5). The
// panel draws it between Sessions and Displays while `DeskView.supported`
// and `drawsContent`, with the separators around it; the section draws
// everything inside, its title ("Shared Macs") included. Until S17-5 lands
// it draws nothing, so the panel leaves the slot out.
//
// S17-5 joins the panel through three hooks: `drawsContent` turns the slot
// on; `focusIDs(view:pending:)` returns the section's focusable controls top
// to bottom as `PanelFocusID.sharedMacs(key)` (the switch first, then Fix…,
// Take Back, permission fixes and member rows), with `confirmCancel` and
// `confirmAction` after the control whose confirmation is open, and
// `PanelLayout.focusOrder` splices them in at the slot; the views bind each
// control with `.focused(focus, equals: .sharedMacs(key))`.
#if os(macOS)
import MusterCore
import SwiftUI

struct SharedMacsSection: View {
    let view: Muster_App_DeskView
    var focus: FocusState<PanelFocusID?>.Binding
    let send: PanelSend

    /// Whether the section draws anything. The stub does not.
    static let drawsContent = false

    /// The section's focusable controls, top to bottom. The stub has none.
    static func focusIDs(view: Muster_App_DeskView, pending: PanelPending?) -> [PanelFocusID] {
        []
    }

    var body: some View {
        EmptyView()
    }
}
#endif
