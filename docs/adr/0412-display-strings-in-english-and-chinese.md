# ADR 0412. Display strings in English and Simplified Chinese

- Date: 2026-12-09
- Status: Accepted; slice 1 (infrastructure, Shared Rust ViewModels, Apple), slice 2 (Android, HarmonyOS, Windows) and slice 3a (keyed daemon text) implemented; slice 3b in progress: Claude card bodies and action labels implemented, daemon errors, queue and interaction actions and the trace span pending
- Related: [ARCHITECTURE §3.7](../architecture/runtime.md), [MODULES §2](../MODULES.md)
- Renumbered from 0399, which `main` had already used

## Context

Muster had no localization. Apple SwiftUI screens hardcoded their strings, some in Chinese and most in English. Shared Rust ViewModels in `muster-app-core` produced display text the same way, mixing both languages. Android had one `values/strings.xml`, HarmonyOS one `base/element/string.json`, and Windows used C# literals. A person therefore saw two languages on most screens, and no platform could show one language consistently.

Some literals must not be translated. These include text matched against another application's UI (AX labels and placeholders in `muster-agent`'s `profile.rs`, status words such as "Working" in `native_sidebar.rs`), protocol and wire literals, and log text.

## Decision

Muster supports English (`en`, the fallback) and Simplified Chinese (`zh-Hans`). One convention covers every surface:

1. **Rust display strings come from a keyed catalog.** The new foundation crate `muster-i18n` compiles `catalog/<domain>.toml` into typed key constants (`k::<domain>::<KEY>`) and one text table per locale. Each entry has `en` and `zh-Hans`, with optional `note` and `same = true` (identical on purpose). `build.rs` rejects a missing locale, mismatched `{name}` placeholders, malformed braces, and names that are not snake case. Code writes `t!(domain::KEY)` or `t!(domain::KEY, name = value)`, or `muster_i18n::text(k::…)` where it needs `&'static str`. Keys are semantic, so a wording change never orphans a translation.
2. **The platform chooses the locale and passes it through the existing ABI.** The `muster_core_new` configuration gains `"locale"`. Shells pass the language their native catalog resolved, so Rust and native text always agree: Apple passes its resolved app language, and Android, HarmonyOS and Windows read a catalog entry `core_locale` whose English text is `en` and whose Chinese text is `zh-Hans`. A system language the catalog lacks, such as Traditional Chinese or Japanese, therefore gets English from both. `Intent.set_locale` (field 360) carries a change made while the app runs. The display locale is process-wide (one process shows one language); `muster-ffi` sets it before the core starts. The desktop startup checks run before any core exists, so `muster_set_locale(tag)` sets the locale for them. The renderer drops its cached session rows and timeline when the locale changes. Text already stored in state, such as an open toast, keeps its language until it is produced again. Shells never branch on display text: where a view styles a row by its state, the ViewModel carries a language-neutral field for it, as `ChatBlock.tone` (field 40: empty, `attention` or `failed`) does for admitted sends; Apple previously chose the admitted row's colour from its Chinese title. Session `state`, `AgentCatalogRow.activity` and tool status are already such identifiers, and the shells' switches on them are unaffected; only the hint and title text beside them is translated. Queue actions (`Send now`, `Delete`) are protocol literals that `muster-agent` sends and the shells send back, and Apple picks the destructive style by the `Delete` literal; they stay untranslated until slice 3.
3. **Platform-only strings use native catalogs.** Apple uses an Xcode String Catalog, `Apps/Shared/Localizable.xcstrings`, compiled into both app targets with source language `en`. Each app also gets an `InfoPlist.xcstrings` for its usage descriptions. SwiftUI's localizable initializers (`Text("…")`, `Button("…")`, `.help("…")`, …) look up the main bundle, so the `MusterUI` package needs no per-call `bundle:`. Legacy Chinese literals stay as catalog keys with an explicit English value. This avoids rewriting hundreds of Swift lines while sibling work is in flight; new Swift literals are English. Display text that Swift builds as a `String` uses `String(localized:)`. Android uses `res/values` (English) and `res/values-zh-rCN`, read with `stringResource` / `getString`. HarmonyOS uses `resources/base` (English, the fallback) and `resources/zh_CN` `element/string.json`, read with `$r('app.string.…')`. Windows, a WinForms app, uses `Strings.resx` and `Strings.zh-Hans.resx`, compiled into a satellite assembly and read through `L.T("key")` / `L.F("key", …)`; an earlier draft named `.resw`, which is the WinUI format.
4. **The in-app override is the system's per-app preference.** On Apple the choice in Settings › General › Language (System, English, 简体中文) is written to the app's own `AppleLanguages`. iOS Settings › Muster › Language and macOS System Settings › Language & Region › Applications write the same key, so the system UI and Muster cannot disagree. A change applies at once to SwiftUI text, through the environment locale, and to Rust text, through `set_locale`. Menus and `String(localized:)` text switch at the next launch, and the footer says so. The other shells use their own platform's mechanism, each with System, English and 简体中文:
   - Android lists both languages in `locales_config.xml`, so Android 13 and later offer Muster in the system's per-app language settings; the in-app choice calls `LocaleManager.setApplicationLocales` and is hidden before Android 13, where Muster follows the system. The activity is recreated on a change and sends `set_locale` when it attaches to the core.
   - HarmonyOS sets the app's preferred language (`i18n.System.setAppPreferredLanguage`).
   - Windows has no per-app language setting, so the desktop stores the choice per Windows user beside its other preferences and applies it as the UI culture at startup. Rust text switches at once; the window's own text switches when Muster is reopened, and the menu says so.
5. **Text that is not a display string stays out of the catalog.** This covers AX labels and placeholders, status words read from desktop apps, values compared against another process's output (for example musterd's blackout status), protocol literals, identifiers, file names, and log text. A line that keeps such a literal where the checker would flag it says why in a trailing `// i18n: <why>` comment.
6. **`scripts/check-i18n.py` enforces the convention** and runs in the Linux CI job next to `check-layers.py`:
   - It flags Rust catalog entries that are missing a language, untranslated (Chinese text with no Chinese characters or equal to the English, unless `same = true`), unused, or have mismatched placeholders.
   - It flags hardcoded Chinese literals, and English sentences outside log and assert macros, in the adopted Rust scopes (`muster-app-core`, `muster-ffi`).
   - It flags Apple catalog entries without a translated `en` and `zh-Hans` unit or with differing format specifiers (`shouldTranslate: false` exempts symbols and brand names).
   - It flags literals in localizable SwiftUI calls and `String(localized:)` that are missing from the catalog.
   - It flags Chinese literals in other Swift code.
   - For Android, HarmonyOS and Windows, it flags keys missing from either language, untranslated Chinese text, differing format arguments, unused keys and keys the code names that do not exist. In their sources it flags Chinese literals, literals passed to display calls (`Text(…)`, menu items, tooltips, accessibility names) and English sentences outside log and exception calls.
   - It reports the work not yet adopted rather than failing on it.

Slices:

- **Slice 1 (this change):** `muster-i18n` and the ABI; every display string in `muster-app-core` (about 420 literals); the Apple String Catalog (about 700 UI strings plus usage descriptions); the language picker; the checker.
- **Slice 2:** Android, HarmonyOS and Windows native catalogs, with their locale passed in the core configuration and `set_locale`, and each shell's language choice.
- **Slice 3a:** display text that `muster-agent` and `musterd` write for a person and send over RPC travels as a catalog name, described below. It covers blackout status, the two results musterd wrote in Chinese (a send the person confirmed, answered questions), Multica installation stages, runtime routes and service access, the Chrome extension, Vision and Voice input status lines, the chat options note, cache lifetime estimates, and the headings and option text of Claude desktop's cards. The stable AX recovery keys that ADR 0414 attaches to operation results render from the `recovery` domain.
- **Slice 3b:** the rest of what the daemon writes. Its English error and refusal text (about 1,200 literals, through `fail()` and `settle`) gains names. Queue and interaction actions become `{id, label, role}`: shells show the label, style by role and send back the id. Claude card bodies, which are message text, gain a keyed form: `AgentMessage.text_text` carries the body's catalog form when Muster wrote its words (a task proposal's layout and status, a withdrawn proposal, an empty list of start targets), and app-core renders it before the timeline splits message text into parts. What Claude wrote in a card stays as Claude wrote it. The labels of options that run a Claude card action follow from the option's id (`action:<name>`, `claude_cards::action_label`), so they need no schema change. Trace spans gain a field for the user-message span: the Apple and Windows trace views find it by its title, `User message`, which therefore stays untranslated until then.

### Daemon text (slice 3)

The daemon has no way to know the client's language: one daemon serves phones and desktops in different languages, and the handshake carries no locale. So the client renders daemon text.

- `muster.v1.DisplayText` holds a catalog name (`<domain>.<key>`), its arguments, and `nested` arguments that are catalog text themselves, rendered first. Nesting is one level deep. `DisplayText.Part` has no nested field, so the message is not recursive, and text that nests text goes in as its English.
- A message carries it beside the plain-text field it describes: `OpResult.text` beside `message`, `<field>_text` beside `<field>`. These fields are numbered from 20 so concurrent schema changes keep their numbers. The plain field holds the English. Clients without the name show it: released apps, and a newer daemon's names in an older app. Where musterd used to write Chinese, released apps now show English.
- In `muster-agent`, `display_text::Text` pairs the English with the name. `display!(domain::KEY, name = value)` builds it, and `keyed_with` builds text with nested text. musterd and the `muster-agent` code it runs build text that way and write both fields.
- `muster-app-core` decides on the English, then renders. `daemon_text::view` replaces each plain field in the finished ViewModel with the name rendered in the app's language. Operation results are rendered where toasts and cards quote them. A name or argument this build cannot render leaves the English in place, so a peer's text never panics the client.
- A daemon state that clients compared as text keeps its old value in the plain field: blackout's off state still sends `已关闭`, which released apps match. New clients recognise it by name (`display_text::names`).
- What the client can derive from an identifier needs no schema change. The headings of Claude desktop's cards render from the tool name (`claude_cards::title`), and Multica issue statuses from their key (`multica_daemon.status_<key>`).
- Labels that the daemon matches in another app's UI, such as Claude desktop's button labels and history controls, are protocol literals in both languages. The checker skips them by an `// i18n: protocol` marker.

## Alternatives

- **Fluent or gettext in Rust.** Both bring a runtime parser, a dependency and an untyped key lookup. The catalog needs neither plural rules nor gender, and compile-time keys catch typos where a string lookup would fail silently. Counts are phrased so one form works in English.
- **Literal-as-key in Rust**, as gettext does. It gives smaller diffs, but every wording fix would break the key and the Chinese source text would become the English lookup key.
- **Rewriting Swift's Chinese literals to English keys.** It is cleaner in the long run but touches several hundred lines that concurrent work also edits. String Catalog keys need not be English, so the rewrite can happen as files change.
- **A Rust-owned language preference.** The platform's native catalog has to know the language before the core exists, and Apple's per-app language setting already owns the choice. Rust receives the resolved language instead of storing a second copy.
- **Translating daemon text in place.** musterd runs as another process, often on another device with a different language. Localizing there would show the Mac's language on the phone. Sending the client's language with each request would make a daemon reply differently per caller, and would still fail for text it pushes to every watcher. Keyed text renders once, on the screen that shows it.
- **Recursive nesting** (`map<string, DisplayText> nested`). Every message containing `DisplayText` would have joined a cycle, and the generated Swift moves cyclic messages to heap storage. One level covers every composite the daemon writes today.

## Consequences

- A person sees one language on every shell's screens and in Rust-produced text, including the daemon text slice 3a names. Daemon errors (slice 3b) and the model-fallback notice are still English.
- Adding `DisplayText` fields moved a number of generated Swift messages, `Envelope` among them, to heap storage. SwiftProtobuf chooses this by message size. The Swift API is unchanged.
- The same fields grew Rust's `AgentMessage` to more than 840 bytes, so `muster_agent::Event::Message` became the enum's large variant and `clippy::large_enum_variant` fired at `event.rs`, a file slice 3a did not touch. `Event::Message` and `Event::State` now hold a `Box<AgentMessage>` and a `Box<AgentSession>`. Boxing only the message would leave `State` (about 608 bytes) more than 200 bytes above the next variant, `Interaction` (about 152).
- New display text needs a catalog entry in both languages. The checker and `build.rs` fail the build or CI otherwise. Translations are reviewed in the catalog files rather than at call sites.
- Tests compare against catalog text (`t!(…)`), never against a hardcoded language, and never change the process-wide locale.
- A language change while the app runs leaves menus, `String(localized:)` text and existing toasts in the old language until relaunch or re-render.
- Swift literals that are not in a localizable initializer and are not `String(localized:)` render verbatim. The checker sees Chinese ones; English ones are found only by review (the slice 1 pass converted about 100).

## Verification

### Slice 1

Run on m4mini before the branch was handed to the coordinating session for its serial merge-and-test pass:

- Passed: `muster-i18n` unit tests (tag mapping, both locales present, named placeholders, literal braces) and every `muster-app-core` and `muster-ffi` unit and integration test; `scripts/check-layers.py`; `cargo clippy --workspace --tests` and `cargo clippy -p musterd -p muster-platform` on macOS; `scripts/check-i18n.py` (469 Rust and 856 Apple entries; also under Python 3.9); `scripts/check-public-content.py`; the generated Swift protobuf code matches the schema (protoc-gen-swift 1.38.1); `MusterUI` builds for macOS and for the iOS Simulator with the localization extraction on.
- `cargo fmt --all --check` reports only three diffs that `main` already has.
- Failed under a load average of 40 to 260, unconfirmed: in `cargo test --workspace`, three tests timed out waiting 5 s (`muster-agent` `claude_queue_is_visible_and_retires_when_provider_dequeues_it`, and two in `muster-app-core/tests/questions.rs` whose waits do not involve text); in `swift test`, 157 of 160 passed, and the failures were two AppKit scroll-layout tests in `MacConversationTests` and one in `MermaidRenderingTests`, none of which this change touches. They need a rerun on an idle machine.
- Not yet run: the Linux container job; `scripts/build-ffi.sh` and the release Rust products; `xcodebuild` of the MusterMac and MusteriOS app targets with the String Catalogs; installed-device acceptance of the language picker and of each screen in both languages; GitHub Actions (disabled on the repository).

### Slice 2

Run on this Mac before the branch was handed to the coordinating session:

- Passed: `scripts/check-i18n.py` (471 Rust, 858 Apple, 346 Android, 394 HarmonyOS and 518 Windows entries; also under Python 3.9); `./gradlew :app:compileDebugKotlin :app:testDebugUnitTest` for Android; `dotnet build` of `Muster.csproj` and `tests/windows-agent-catalog` on macOS with Windows targeting, which produced the `zh-Hans` satellite assembly; both HarmonyOS `string.json` files parse and every `app.string.…` and `$string:…` reference resolves.
- Not yet run: the HarmonyOS build (no DevEco toolchain on this Mac; the APIs least certain on SDK 26 are `$r` at module scope, `$r` with arguments in `SelectOption` and `accessibilityText`, whether `UIAbility.onConfigurationUpdate` fires on an app-language change, and `Intl.DateTimeFormat` with `zh-Hans`) and its host tests; the Windows tests and a single-file publish (the portable build now fails if the satellite is left beside the executable); Android lint; installed-device acceptance of each shell's language choice and screens in both languages.

### Slice 3a

Run on this Mac after merging `main` at 1158aca1, before the branch was handed to the coordinating session:

- Passed: `cargo test` of `muster-i18n`, `muster-agent`, `musterd`, `muster-app-core` and `muster-ffi`, including the doctests; `cargo check --workspace --tests`; `cargo clippy --workspace --tests`, with no warning in a changed file (one warning it caused in an unchanged file, `event.rs`, was missed here and fixed afterwards; see below); `scripts/check-i18n.py` (613 Rust, 859 Apple, 346 Android, 394 HarmonyOS and 540 Windows entries), which now also rejects Chinese literals in `muster-agent` and `musterd`; `scripts/check-layers.py`; `scripts/check-public-content.py`; `swift build --target MusterCore` with the regenerated Swift protos.
- `cargo fmt --all --check` reports only the three diffs that `main` already has.
- Swift protos regenerated with `protoc` 36.2 and `protoc-gen-swift` 1.38.1. HarmonyOS protos regenerated with `protobufjs-cli` 1.3.3, adding lines only. Android and Windows generate theirs at build time.
- Reported on `main` 1158aca1: Settings › Runtime routing on an English Mac showed Chinese values from `musterd/src/multica/routes.rs`, such as "自动（桌面 App 优先，其次 CLI）" and "当前：Codex 桌面 App". Those values are now named text. MulticaView's own bilingual-looking literals, such as "通道适配 / Runtime routing", are String Catalog keys with an English and a Chinese value, so each renders one language.
- Not yet run: the HarmonyOS, Android and Windows builds against the new schema; app builds and installed-device acceptance of daemon text in both languages, including Runtime routing on an English Mac, a released app against this daemon (English where it showed Chinese), and blackout's off state on a released app; the Linux container job; GitHub Actions (disabled on the repository).

### `Event::Message` and `Event::State` boxed

- Round 20's clippy (macOS and Linux) reported `clippy::large_enum_variant` at `muster-agent/src/event.rs:7`: `Event::Message` was at least 840 bytes against 608 for `State`.
- On this Mac, with only `Message` boxed, `cargo check -p muster-agent -p musterd --tests` passed, but `cargo clippy --workspace --tests` still reported the lint at `event.rs:7`, now for `State`. Boxing `State` as well was done by reading every construction and match site (15 sends and pushes, one `map`, `handler.rs` and one test), with `rustfmt --check` on the touched files. Per the coordinating session's rule, sessions other than it no longer compile, so the compile, clippy and tests of this change run there.

### Slice 3b: card bodies and action labels

- By the coordinating session's rule only it compiles, so this part was checked here without a build: `rustfmt --check` on the touched Rust files; the catalog against the rules `muster-i18n/build.rs` enforces (TOML shape, both locales, matching placeholders, snake-case names), with a script; `scripts/check-i18n.py` (631 Rust entries); `scripts/check-public-content.py`; `scripts/check-adr.sh`. Every `model::Message` literal without `..` gained `text_text`; `to_proto` was the one exhaustive `AgentMessage` literal.
- Swift protos regenerated with `protoc-gen-swift` 1.38.1, HarmonyOS protos with `protobufjs-cli` 1.3.3 (additions only).
- New tests: `claude_cards::tests::the_words_muster_writes_in_a_card_body_are_catalog_text` and `daemon_text::tests::card_bodies_and_action_labels_show_in_this_app`; two card tests now expect the English statuses.
- Once builds to `/Volumes/BuildCache` were allowed: `cargo test` of `muster-i18n`, `muster-agent`, `muster-app-core` and `muster-proto` passed, including the new tests; `cargo clippy -p muster-agent -p muster-app-core -p musterd --tests` warned only in files this part does not touch; `swift build --target MusterCore` built the regenerated Swift protos.
- Not yet run: the Android, HarmonyOS and Windows builds, the app builds, and a look at a task proposal card and an action option in both languages.
