#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// A Rust `Tone` as a colour on the Settings pages (ADR 0438 §7). System
/// colours follow light, dark and Increase Contrast by themselves; ADR
/// 0437's design tokens replace this mapping when they land.
enum SettingsTone {
    static func color(_ tone: Muster_App_Tone) -> Color {
        switch tone {
        case .failed: .red
        case .attention: .orange
        case .progress: .accentColor
        case .success: .green
        case .plain, .UNRECOGNIZED: .secondary
        }
    }
}
#endif
