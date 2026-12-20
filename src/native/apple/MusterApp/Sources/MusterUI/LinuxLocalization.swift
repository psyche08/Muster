// `String(localized:)` for the Linux Swift job (ADR 0018). Foundation on
// Linux has no string catalogs and no such initializer, so code built there
// (TraceModel) would not compile. There the English key, the catalog's
// source language, is the text. Apple platforms use Foundation's own.
#if !canImport(Darwin)
extension String {
    init(localized key: String) {
        self = key
    }
}
#endif
