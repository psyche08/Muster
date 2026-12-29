# The mobile apps

Decisions: [ADR 0020](adr/0020-mobile-apps.md).

This document describes how the iOS, Android and HarmonyOS apps work: what
each shell does, where state lives, and how the features that every phone
shares (device picker, new-session form, voice entry, Remote keyboard) are
split between Rust and the shells. Building, signing, releases and the
per-shell layout details are in the shell READMEs:

- iOS and iPadOS: [MusterApp README](../src/native/apple/MusterApp/README.md)
- Android: [Android README](../src/native/android/muster/README.md)
- HarmonyOS: [HarmonyOS README](../src/native/harmonyos/muster/README.md)
- The contract every shell implements: [native shells](../src/native/README.md)

## Shells

| Platform | Where | UI | Bridge | Keys |
|---|---|---|---|---|
| iOS, iPadOS | `src/native/apple/MusterApp` (`Apps/iOS`, shared `MusterUI`) | SwiftUI | `muster_ffi` C ABI, Swift protobuf checked in | Secure Enclave |
| Android | `src/native/android/muster` (`core`, `app`) | Compose | JNI (`muster_jni.c`), Kotlin protobuf generated at build | Android Keystore, StrongBox when present |
| HarmonyOS | `src/native/harmonyos/muster` (`entry`) | ArkUI | NAPI (`muster_napi.cpp`), protobufjs module checked in | HUKS |

A phone runs the core inside the app in embedded mode
(`MusterConfig.mode = embedded`): the app is a network node itself and
talks to the devices it is paired with over the link. There is no daemon
and no socket. The core's device kind is `phone`.

Every shell sends intents, performs effects and renders view models. It
never derives a decision from roles, kinds or states. Text from Rust is
already in the reader's language; the shell's own strings are in its
platform catalog ([MAC_APP.md](MAC_APP.md#display-strings)).

## Where state lives

| State | Where |
|---|---|
| Core store and link state | The app's private files: iOS Application Support `Muster/`, Android `filesDir/muster`, HarmonyOS `filesDir/muster` |
| Device and presence keys | The platform key store (table above) |
| Voice API key | The device's key store; the rules are in `muster_agent::voice` |
| Drafts, catalog, transcripts | The core's state |
| Workspace layout, keyboard choice | Shell preferences; see each README |

## Device picker

Rust builds `ViewModel.device_picker` (`render.rs`, `device_picker`) from
the reachable service devices. Order: this device, online devices, offline
devices, each by name. Each entry has a status detail and the picker has
an online count. Above four devices Rust sets `overflow`.

| Shell | Without overflow | With overflow |
|---|---|---|
| iOS, Android, HarmonyOS | One chip per device | "All devices", the selected device, and an online-count button that opens a searchable sheet |
| macOS | One chip per device | Same, with a popover |
| Windows | Device menu | Searchable list under the device button |

Agents and Terminals use the same picker.

## New-session form

`AgentsView.new_session` is drawn by every shell and is the only way to
start a session. Rust (`update/new_session.rs`) fills it:

- **Devices** that offer a CLI provider or, on a Mac, a desktop app.
- **Providers** for the chosen device, each saying whether it needs a first
  message.
- **Places** refresh when the form opens, the device or provider changes,
  or the user requests a refresh. Codex shows registered projects and Claude
  shows local environments. Each CLI, standalone DSH and Orca show their own
  recent folders. Named Orca agents share the Orca workspace list (ADR 0028).
  The optional `places_provider` field skips folder enumeration and reads
  only the selected app. Older hosts return a mixed listing that Rust filters.
  Browsing requires Agent control and can run during Standing Unlock.
- **Browse**: the `DirectoryList` member RPC lists one folder of the
  target, at most 500 entries, never hidden entries or files. The target
  must advertise `agent.directories.v1`.
- **Models and reasoning effort**. A scoped Codex project refresh also
  supplies visible model names and suggested Power levels. A model
  change resets the effort. The target verifies both choices in its
  native form before sending. A refused draft retains both names.
  Other model sources include the provider's last reported models, Claude aliases as
  suggestions, or any typed value. A CLI model needs
  `agent.cli.create.model.v1` on the host.

The shell sends `NewSessionSelect`, `NewSessionBrowse` and
`NewSessionCreate`. Rust routes the create to native or CLI creation. iOS
and HarmonyOS show the form as a sheet, Android in place of the Agents
list, Windows as a modal dialog.

## Voice entry

The composer's microphone uses the owner's speech-to-text service.
DeepSeek is the first preset and the default; OpenAI and a custom endpoint
remain. When voice is supported but not set up, Rust sets `voice.setup`
and the microphone opens the voice settings. Today only macOS and iOS
runtimes report voice as supported, so Android and HarmonyOS keep the
button hidden. See [CONVERSATION_WORKBENCH.md](CONVERSATION_WORKBENCH.md)
for the composer.

## Remote keyboard

On the Remote screen each key goes to the host as it is typed, through
the `RemoteType` intent. Rust (`update/remote_type.rs`) turns it into the
session's keyboard inputs:

| Input | Sent as |
|---|---|
| One character on a US keyboard | Windows virtual-key strokes, with Shift when needed |
| Other text (pinyin, dictation) | Text in runs of at most 512 bytes |
| Return, Tab | Those keys; other control characters are dropped |
| Named keys with `ctrl-`, `alt-`, `shift-`, `meta-` | Key chords |
| Copy, cut, paste, select all, undo, redo | Command chords on a macOS host, Control chords elsewhere |
| iOS hardware keyboard | Raw key down and up, HID usage mapped to virtual keys |

An intent that would overflow the host's input queue (24 inputs) is
refused whole with a toast. iOS and HarmonyOS have the Remote screen;
Android does not. The viewer and its session rules are in
[REMOTE_DESKTOP.md](REMOTE_DESKTOP.md).

The built-in Muster keyboard (pinyin and English, phone and Mac layouts)
has an edit row with copy, paste, Home, End, Page Up, Page Down and the
arrows. Its layouts and caret arithmetic are pure code with tests on each
platform; see the READMEs for the half-fold layouts.

## Catalog presentation

- iPhone catalog rows keep the status badge on the title line at its
  natural width (`AgentScreens.swift`, `SessionRow`).
- The iOS workspace switcher is one menu button (`WorkspaceSwitcher` in
  `TerminalScreens.swift`); macOS shows a segmented picker.
- HarmonyOS shows a title-first catalog with one header creation menu
  (`view/AgentViews.ets`, `view/NewSessionForm.ets`).

## Android packaging

The APK ships `lib/arm64-v8a/` only and must load on 16 KB-page devices:

- NDK r30 (`ndkVersion` in `core/build.gradle.kts`).
- `-Wl,-z,max-page-size=16384` on the JNI link
  (`core/src/main/cpp/CMakeLists.txt`).
- `abiFilters` set to `arm64-v8a` in `core` and `app`;
  `scripts/build-ffi.sh` builds `aarch64-linux-android` only.

Check a build with `zipalign -c -P 16 -v 4` on the APK and
`llvm-readelf -lW` on each library: every LOAD `Align` must be `0x4000` or
larger.

## Signing and upgrades

| Platform | Rule |
|---|---|
| Android | Every upgrade is signed with the same release certificate as the installed APK, and `versionCode` (`app/build.gradle.kts`) increases with each release. |
| HarmonyOS | The bridge links `libtime_service_ndk.so` (the core's time zone lookup calls `OH_TimeService_GetTimeZone`). An in-place upgrade needs a HAP signed with a release-type profile for the installed package, and `versionCode` in `AppScope/app.json5` increases with each release. |
| iOS | An archive for registered-device installation uses the team profile that lists every registered device. Compare its device list with the previous release before publishing. |

Signing materials stay outside version control. Publishing is described in
[DESKTOP_UPDATES.md](DESKTOP_UPDATES.md) and the READMEs.

## How to test

- Rust: `cargo test -p muster-app-core` covers the device picker, the
  new-session form and Remote typing
  (`tests/remote_workspace.rs`); `cargo test -p muster-agent` covers places
  and voice.
- iOS: `swift test` in `src/native/apple/MusterApp`
  (`RemoteHardwareKeysTests`, `KeyboardLayoutTests`, `VoiceInputTests`).
- Android: `./gradlew :app:testDebugUnitTest` (keyboard and workspace
  layout tests in `app/src/test`).
- HarmonyOS: `node --test tests/` in `src/native/harmonyos/muster`; the
  `tests/fakemac` fixture stands in for a desktop.

## Limits

- Typing on Remote reaches the host at once; there is no draft.
- Voice input runs only where the runtime supports it (macOS, iOS).
- Android has no Remote screen.
- Device acceptance is open for Android, HarmonyOS and the Windows form;
  Android has not booted a 16 KB-page kernel or built a release APK.

### Managed CLI selection

Phone controllers choose only from the selected host’s approved CLI groups.
The shared Rust core validates host choices and rejects stale handles.
Personal CLI models and managed selections are mutually exclusive.
See [model gateway](MODEL_GATEWAY.md).
