import Foundation

/// The display language (ADR 0412): English or Simplified Chinese.
///
/// The choice is the app's own `AppleLanguages` preference, the same one
/// the system's per-app language setting writes (iOS Settings › Muster ›
/// Language; macOS System Settings › General › Language & Region ›
/// Applications), so the system and Muster's Settings never disagree.
/// Foundation reads it at launch; the resolved language goes to Rust in
/// `MusterConfig.locale` and, after a change, in `Intent.set_locale`.
public enum AppLanguage: String, CaseIterable, Sendable {
    case system
    case english = "en"
    case simplifiedChinese = "zh-Hans"

    static let preferenceKey = "AppleLanguages"

    /// The catalog language for a language identifier: Chinese is
    /// Simplified Chinese, everything else English (the catalog's fallback).
    public static func catalogTag(for language: String) -> String {
        language.lowercased().hasPrefix("zh") ? AppLanguage.simplifiedChinese.rawValue : AppLanguage.english.rawValue
    }

    /// The person's choice for this app; `.system` when none is saved.
    public static func choice(_ defaults: UserDefaults = .standard) -> AppLanguage {
        guard let domain = Bundle.main.bundleIdentifier,
              let saved = defaults.persistentDomain(forName: domain)?[preferenceKey] as? [String],
              let first = saved.first
        else { return .system }
        return AppLanguage(rawValue: catalogTag(for: first)) ?? .system
    }

    /// Saves the choice for the next launch and returns the catalog
    /// language it resolves to now.
    @discardableResult
    public static func save(_ choice: AppLanguage, _ defaults: UserDefaults = .standard) -> String {
        if choice == .system {
            defaults.removeObject(forKey: preferenceKey)
            // Without the app's own entry this reads the system's list.
            return resolved(defaults.stringArray(forKey: preferenceKey) ?? [])
        }
        defaults.set([choice.rawValue], forKey: preferenceKey)
        return choice.rawValue
    }

    /// The catalog language this process resolved at launch.
    public static var launchTag: String {
        catalogTag(for: Bundle.main.preferredLocalizations.first ?? AppLanguage.english.rawValue)
    }

    /// The catalog language the bundle's localizations resolve to for a
    /// list of preferred languages.
    static func resolved(_ preferences: [String]) -> String {
        #if canImport(Darwin)
        let localizations = Bundle.main.localizations.filter { $0 != "Base" }
        if !localizations.isEmpty,
           let first = Bundle.preferredLocalizations(from: localizations, forPreferences: preferences).first {
            return catalogTag(for: first)
        }
        #endif
        return catalogTag(for: preferences.first ?? AppLanguage.english.rawValue)
    }
}
