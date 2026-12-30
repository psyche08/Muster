#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// A Settings page in the sidebar (archived ADR 0438 §1). The order is the sidebar's
/// (archived ADR 0436 §9), and each case is one `SettingsSection`, the page Rust
/// holds. `sharing` is "Access to this device".
enum SettingsCategory: CaseIterable, Hashable {
    case general
    case appearance
    case providers
    case agent
    case members
    case sharing
    case device
    case sharedMacs
    case displays
    case integrations
    case fileProtection

    /// The page Rust is asked for, and echoes in `settings_section`.
    var section: Muster_App_SettingsSection {
        switch self {
        case .general: .general
        case .appearance: .appearance
        case .providers: .providerRoutes
        case .agent: .llmApi
        case .members: .members
        case .sharing: .access
        case .device: .thisDevice
        case .sharedMacs: .sharedMacs
        case .displays: .displays
        case .integrations: .integrations
        case .fileProtection: .fileProtection
        }
    }

    /// The category of a section; nil for no choice (UNSPECIFIED) and for a
    /// value this build does not know.
    init?(section: Muster_App_SettingsSection) {
        // Older cores can still target the former AX page.
        if section == .axAgent { self = .agent; return }
        guard let category = Self.allCases.first(where: { $0.section == section }) else { return nil }
        self = category
    }

    var title: String {
        switch self {
        case .general: String(localized: "General")
        case .appearance: String(localized: "Appearance")
        case .providers: String(localized: "Provider & Route")
        case .agent: String(localized: "Agent")
        case .members: String(localized: "Member permissions")
        case .sharing: String(localized: "Access to this device")
        case .device: String(localized: "This device")
        case .sharedMacs: String(localized: "Shared Macs")
        case .displays: String(localized: "Displays")
        case .integrations: String(localized: "Integrations")
        case .fileProtection: String(localized: "文件保护")
        }
    }

    var icon: String {
        switch self {
        case .general: "gearshape.fill"
        case .appearance: "paintpalette.fill"
        case .providers: "point.3.connected.trianglepath.dotted"
        case .agent: "cpu.fill"
        case .members: "person.2.fill"
        case .sharing: "lock.shield.fill"
        case .device: "desktopcomputer"
        case .sharedMacs: "keyboard"
        case .displays: "display.2"
        case .integrations: "square.grid.2x2.fill"
        case .fileProtection: "lock.doc.fill"
        }
    }

    var tint: Color {
        switch self {
        case .general: .gray
        case .appearance: .indigo
        case .providers: .indigo
        case .agent: .teal
        case .members: .blue
        case .sharing: .green
        case .device: .orange
        case .sharedMacs: .teal
        case .displays: .cyan
        case .integrations: .purple
        case .fileProtection: .red
        }
    }

    static func visible(_ vm: ViewModel) -> [SettingsCategory] {
        allCases.filter { category in
            switch category {
            case .providers: !vm.embedded && vm.gateway.supported
            case .agent: vm.hasTranslationPreferences || (!vm.embedded && (vm.gateway.supported || AxAgentSettings.shows(vm)))
            case .sharing: vm.localDeviceHasServices
            case .sharedMacs: vm.desk.supported
            case .appearance: vm.hasWorkDisplay
            case .displays: vm.monitors.supported
            case .integrations: vm.multica.supported && !vm.embedded
            case .fileProtection: FileProtectionSettings.shows(vm)
            case .general, .members, .device: true
            }
        }
    }
}

/// Which Settings page shows (archived ADR 0438 §1). Rust holds the page: each new
/// `SettingsTarget.id` selects its section once, and a sidebar choice
/// selects at once and is sent as `OpenSettings`, whose echo selects the
/// same page again. A view that appears applies the current target, so
/// Settings reopens on the page last shown.
struct SettingsNavigation: Equatable {
    /// The chosen page; nil for no choice.
    private(set) var category: SettingsCategory?
    /// The last `SettingsTarget.id` applied; 0 before the first.
    private(set) var appliedID: UInt64 = 0

    /// Applies a target once per id. Returns whether it changed the page
    /// Swift holds.
    @discardableResult
    mutating func apply(_ target: Muster_App_SettingsTarget) -> Bool {
        guard target.id != appliedID else { return false }
        appliedID = target.id
        let next = SettingsCategory(section: target.section)
        defer { category = next }
        return next != category
    }

    /// A choice in the sidebar (nil: back to the list on iOS). Returns the
    /// section to send in `OpenSettings`.
    mutating func choose(_ category: SettingsCategory?) -> Muster_App_SettingsSection {
        self.category = category
        return category?.section ?? .unspecified
    }

    /// The page a Mac shows: the choice while it is visible, else General.
    func shown(in visible: [SettingsCategory]) -> SettingsCategory {
        category.flatMap { visible.contains($0) ? $0 : nil } ?? .general
    }

    /// The page a phone shows: the choice while it is visible, else the
    /// list (nil).
    func pushed(in visible: [SettingsCategory]) -> SettingsCategory? {
        category.flatMap { visible.contains($0) ? $0 : nil }
    }
}
#endif
