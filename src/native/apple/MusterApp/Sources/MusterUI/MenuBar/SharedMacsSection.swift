// The slot for the panel's Shared Macs section (ADR 0437 §7, S17-5). The
// panel draws it between Sessions and Displays while `DeskView.supported`,
// with the separators around it; the section draws everything inside,
// its title ("Shared Macs") included. Until S17-5 lands it draws nothing.
#if os(macOS)
import MusterCore
import SwiftUI

struct SharedMacsSection: View {
    let view: Muster_App_DeskView
    let send: PanelSend

    /// Whether the section has a control the keyboard reaches first (its
    /// switch, bound to `PanelFocusID.sharedMacs`). The stub has none.
    static let takesFocus = false

    var body: some View {
        EmptyView()
    }
}
#endif
