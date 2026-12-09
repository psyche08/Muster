// The display language (ADR 0412): English or Simplified Chinese, the
// system's by default. The choice is the app's AppleLanguages preference
// (AppLanguage); this file only renders the picker and applies a change to
// the running app: SwiftUI text through the environment locale, Rust-made
// text through Intent.set_locale. Text that Swift resolved itself
// (String(localized:)) and menus switch at the next launch.
#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// The language chosen in this run of the app, when it differs from the one
/// the process launched with.
@MainActor
final class LanguageState: ObservableObject {
    static let shared = LanguageState()

    @Published private(set) var choice = AppLanguage.choice()
    /// Set only after a change in this run; nil keeps the system's locale
    /// (with its region) for formatting.
    @Published private(set) var sessionLocale: Locale?

    func choose(_ choice: AppLanguage, core: MusterCore) {
        guard choice != self.choice else { return }
        self.choice = choice
        let tag = AppLanguage.save(choice)
        sessionLocale = tag == AppLanguage.launchTag ? nil : Locale(identifier: tag)
        core.setLocale(tag)
    }
}

/// Applies a language chosen in this run to everything below it.
struct SessionLanguage: ViewModifier {
    @ObservedObject private var language = LanguageState.shared

    func body(content: Content) -> some View {
        if let locale = language.sessionLocale {
            content.environment(\.locale, locale)
        } else {
            content
        }
    }
}

/// Settings › General › Language.
struct LanguageSettings: View {
    let core: MusterCore
    @ObservedObject private var language = LanguageState.shared

    var body: some View {
        Section {
            Picker("Language", selection: Binding(get: { language.choice }, set: { language.choose($0, core: core) })) {
                Text("System").tag(AppLanguage.system)
                // Each language is named in itself.
                Text(verbatim: "English").tag(AppLanguage.english)
                Text(verbatim: "简体中文").tag(AppLanguage.simplifiedChinese) // i18n: a language's own name
            }
        } header: {
            Text("Language")
        } footer: {
            Text("Muster uses the system language unless you choose one here. Menus and some text switch the next time Muster starts.")
        }
    }
}
#endif
