# ADR 0412. Display strings in English and Simplified Chinese

- Date: 2026-12-09
- Status: Accepted; slice 1 (infrastructure, Shared Rust ViewModels, Apple) implemented, slice 2 (Android, HarmonyOS, Windows) and daemon-originated text pending
- Related: [ARCHITECTURE §3.7](../architecture/runtime.md), [MODULES §2](../MODULES.md)
- Renumbered from 0399, which `main` had already used

## Context

Muster had no localization. Apple SwiftUI screens hardcoded their strings, some in Chinese and most in English. Shared Rust ViewModels in `muster-app-core` produced display text the same way, mixing both languages. Android had one `values/strings.xml`, HarmonyOS one `base/element/string.json`, and Windows used C# literals. A person therefore saw two languages on most screens, and no platform could show one language consistently.

Some literals must not be translated. These include text matched against another application's UI (AX labels and placeholders in `muster-agent`'s `profile.rs`, status words such as "Working" in `native_sidebar.rs`), protocol and wire literals, and log text.

## Decision

Muster supports English (`en`, the fallback) and Simplified Chinese (`zh-Hans`). One convention covers every surface:

1. **Rust display strings come from a keyed catalog.** The new foundation crate `muster-i18n` compiles `catalog/<domain>.toml` into typed key constants (`k::<domain>::<KEY>`) and one text table per locale. Each entry has `en` and `zh-Hans`, with optional `note` and `same = true` (identical on purpose). `build.rs` rejects a missing locale, mismatched `{name}` placeholders, malformed braces, and names that are not snake case. Code writes `t!(domain::KEY)` or `t!(domain::KEY, name = value)`, or `muster_i18n::text(k::…)` where it needs `&'static str`. Keys are semantic, so a wording change never orphans a translation.
2. **The platform chooses the locale and passes it through the existing ABI.** The `muster_core_new` configuration gains `"locale"`. Shells pass the language their native catalog resolved, so Rust and native text always agree. `Intent.set_locale` (field 360) carries a change made while the app runs. The display locale is process-wide (one process shows one language); `muster-ffi` sets it before the core starts. The desktop startup checks run before any core exists, so `muster_set_locale(tag)` sets the locale for them. The renderer drops its cached session rows and timeline when the locale changes. Text already stored in state, such as an open toast, keeps its language until it is produced again. Shells never branch on display text: where a view styles a row by its state, the ViewModel carries a language-neutral field for it, as `ChatBlock.tone` (field 40: empty, `attention` or `failed`) does for admitted sends; Apple previously chose the admitted row's colour from its Chinese title. Session `state`, `AgentCatalogRow.activity` and tool status are already such identifiers, and the shells' switches on them are unaffected; only the hint and title text beside them is translated. Queue actions (`Send now`, `Delete`) are protocol literals that `muster-agent` sends and the shells send back, and Apple picks the destructive style by the `Delete` literal; they stay untranslated until slice 3.
3. **Platform-only strings use native catalogs.** Apple uses an Xcode String Catalog, `Apps/Shared/Localizable.xcstrings`, compiled into both app targets with source language `en`. Each app also gets an `InfoPlist.xcstrings` for its usage descriptions. SwiftUI's localizable initializers (`Text("…")`, `Button("…")`, `.help("…")`, …) look up the main bundle, so the `MusterUI` package needs no per-call `bundle:`. Legacy Chinese literals stay as catalog keys with an explicit English value. This avoids rewriting hundreds of Swift lines while sibling work is in flight; new Swift literals are English. Display text that Swift builds as a `String` uses `String(localized:)`. Android uses `values` / `values-zh-rCN`, HarmonyOS `base` / `zh_CN` / `en_US`, and Windows `.resw` (slice 2).
4. **The in-app override is the system's per-app preference.** On Apple the choice in Settings › General › Language (System, English, 简体中文) is written to the app's own `AppleLanguages`. iOS Settings › Muster › Language and macOS System Settings › Language & Region › Applications write the same key, so the system UI and Muster cannot disagree. A change applies at once to SwiftUI text, through the environment locale, and to Rust text, through `set_locale`. Menus and `String(localized:)` text switch at the next launch, and the footer says so.
5. **Text that is not a display string stays out of the catalog.** This covers AX labels and placeholders, status words read from desktop apps, values compared against another process's output (for example musterd's blackout status), protocol literals, identifiers, file names, and log text. A line that keeps such a literal where the checker would flag it says why in a trailing `// i18n: <why>` comment.
6. **`scripts/check-i18n.py` enforces the convention** and runs in the Linux CI job next to `check-layers.py`:
   - It flags Rust catalog entries that are missing a language, untranslated (Chinese text with no Chinese characters or equal to the English, unless `same = true`), unused, or have mismatched placeholders.
   - It flags hardcoded Chinese literals, and English sentences outside log and assert macros, in the adopted Rust scopes (`muster-app-core`, `muster-ffi`).
   - It flags Apple catalog entries without a translated `en` and `zh-Hans` unit or with differing format specifiers (`shouldTranslate: false` exempts symbols and brand names).
   - It flags literals in localizable SwiftUI calls and `String(localized:)` that are missing from the catalog.
   - It flags Chinese literals in other Swift code.
   - It reports the platforms not yet adopted rather than failing on them.

Slices:

- **Slice 1 (this change):** `muster-i18n` and the ABI; every display string in `muster-app-core` (about 420 literals); the Apple String Catalog (about 700 UI strings plus usage descriptions); the language picker; the checker.
- **Slice 2:** Android, HarmonyOS and Windows native catalogs, with their locale passed in the core configuration and `set_locale`.
- **Slice 3:** display text that `muster-agent` and `musterd` produce and send over RPC (for example blackout status, errors). Today it renders in the daemon's language. The target is to carry a key and arguments that the client's `muster-i18n` renders. Queue and interaction actions become `{id, label, role}`: shells show the label, style by role and send back the id. The stable AX recovery keys that ADR 0414 attaches to operation results render from a `recovery` domain.

## Alternatives

- **Fluent or gettext in Rust.** Both bring a runtime parser, a dependency and an untyped key lookup. The catalog needs neither plural rules nor gender, and compile-time keys catch typos where a string lookup would fail silently. Counts are phrased so one form works in English.
- **Literal-as-key in Rust**, as gettext does. It gives smaller diffs, but every wording fix would break the key and the Chinese source text would become the English lookup key.
- **Rewriting Swift's Chinese literals to English keys.** It is cleaner in the long run but touches several hundred lines that concurrent work also edits. String Catalog keys need not be English, so the rewrite can happen as files change.
- **A Rust-owned language preference.** The platform's native catalog has to know the language before the core exists, and Apple's per-app language setting already owns the choice. Rust receives the resolved language instead of storing a second copy.
- **Translating daemon text in place.** musterd runs as another process, often on another device with a different language. Localizing there would show the Mac's language on the phone, so keyed RPC text is deferred to slice 3 instead.

## Consequences

- A person sees one language on Apple screens and in Rust-produced text. Daemon-originated text (slice 3) and the Android, HarmonyOS and Windows shells (slice 2) still mix languages.
- Until slice 2, Android, HarmonyOS and Windows pass no locale, so Rust-produced text there is English, as most of their native text already is. Rust text that used to be Chinese on those shells is now English.
- New display text needs a catalog entry in both languages. The checker and `build.rs` fail the build or CI otherwise. Translations are reviewed in the catalog files rather than at call sites.
- Tests compare against catalog text (`t!(…)`), never against a hardcoded language, and never change the process-wide locale.
- A language change while the app runs leaves menus, `String(localized:)` text and existing toasts in the old language until relaunch or re-render.
- Swift literals that are not in a localizable initializer and are not `String(localized:)` render verbatim. The checker sees Chinese ones; English ones are found only by review (the slice 1 pass converted about 100).

## Verification

Run on m4mini before the branch was handed to the coordinating session for its serial merge-and-test pass:

- Passed: `muster-i18n` unit tests (tag mapping, both locales present, named placeholders, literal braces) and every `muster-app-core` and `muster-ffi` unit and integration test; `scripts/check-layers.py`; `cargo clippy --workspace --tests` and `cargo clippy -p musterd -p muster-platform` on macOS; `scripts/check-i18n.py` (469 Rust and 856 Apple entries; also under Python 3.9); `scripts/check-public-content.py`; the generated Swift protobuf code matches the schema (protoc-gen-swift 1.38.1); `MusterUI` builds for macOS and for the iOS Simulator with the localization extraction on.
- `cargo fmt --all --check` reports only three diffs that `main` already has.
- Failed under a load average of 40 to 260, unconfirmed: in `cargo test --workspace`, three tests timed out waiting 5 s (`muster-agent` `claude_queue_is_visible_and_retires_when_provider_dequeues_it`, and two in `muster-app-core/tests/questions.rs` whose waits do not involve text); in `swift test`, 157 of 160 passed, and the failures were two AppKit scroll-layout tests in `MacConversationTests` and one in `MermaidRenderingTests`, none of which this change touches. They need a rerun on an idle machine.
- Not yet run: the Linux container job; `scripts/build-ffi.sh` and the release Rust products; `xcodebuild` of the MusterMac and MusteriOS app targets with the String Catalogs; installed-device acceptance of the language picker and of each screen in both languages; GitHub Actions (disabled on the repository).
