# ADR 0020: The mobile apps

- Date: 2026-12-18
- Status: Accepted
- Domain: mobile-apps
- Fact document: [MOBILE_APPS.md](../MOBILE_APPS.md)
- Related: [ADR 0003](0003-identity-and-access.md), [ADR 0006](0006-accessibility-control.md),
  [ADR 0007](0007-native-desktop-sessions.md),
  [ADR 0008](0008-native-cli-sessions.md), [ADR 0009](0009-session-catalog.md),
  [ADR 0010](0010-conversation-view.md), [ADR 0016](0016-remote-desktop.md),
  [ADR 0018](0018-mac-app.md), [ADR 0019](0019-windows-app.md),
  [ADR 0021](0021-updates-and-distribution.md)

## Context

Muster has three phone and tablet shells: iOS and iPadOS (SwiftUI, sharing
`MusterUI` with the Mac app), Android (Kotlin and Compose), and HarmonyOS
(ArkTS and ArkUI). Each embeds the Shared Rust core through its own bridge
and holds the device and presence keys in the platform's key store. A phone
runs the core inside the app, not a separate daemon, and needs no desktop
permissions; it reads and controls the sessions and desktops of the
devices it is paired with.

A phone screen is small and touch-first, so the same view models need a
compact presentation. The shells also have to stay thin (AGENTS.md,
"Cross-platform architecture"): the device list, session creation and key
mapping are decided in Rust and drawn the same way on every phone, and on
the desktops too where they share a feature.

This record consolidates the archived records listed under "Records it
replaces".

## Decision

Phone controllers choose only from the selected host’s approved CLI groups.
The shared Rust core validates host choices and rejects stale handles.
Personal CLI models and managed selections are mutually exclusive.

### 1. Thin shells over the embedded core

- Each shell implements the contract in
  [src/native/README.md](../../src/native/README.md): five callbacks, typed
  intents and effects from `app.proto`, and two platform keys (Secure
  Enclave, Android Keystore with StrongBox when present, HUKS). Decisions
  arrive in the view model; a shell never derives them from roles, kinds or
  states ([ADR 0003](0003-identity-and-access.md) owns the keys). (was
  0337, 0389)
- Strings follow [ADR 0018](0018-mac-app.md) §8: Apple
  `Localizable.xcstrings`, Android `values` and `values-zh-rCN`, HarmonyOS
  `base` and `zh_CN`. (was 0412)

### 2. One device picker

- Rust renders `ViewModel.device_picker` from the reachable service
  devices: this device first, then online, then offline, each by name, with
  a status detail and an online count. Above four devices it sets
  `overflow`. (was 0389)
- Without overflow, shells show every device as a chip. With overflow they
  show "All devices", the selected device, and a button with the online
  count that opens a searchable list. While one device is selected, "All
  devices" shrinks to its icon. Agents and Terminals both use it. Windows
  draws the same model as a device menu ([ADR 0019](0019-windows-app.md)
  §4). (was 0389)

### 3. One new-session form

- `AgentsView.new_session` is the only way to start a session on every
  shell. Rust owns the form: devices that offer a CLI provider or, on a
  Mac, a desktop app; each device's providers and whether one needs a first
  message; places (recent session folders, Codex projects, Claude
  environments, read from that device); folder browsing; and models. The
  form starts on the device the Agents screen shows. (was 0389)
- A desktop creation can carry a reasoning effort alongside the model.
  Rust supplies the choices per device, provider and model. A model
  change clears the previous effort. Blank fields keep the desktop
  defaults. The host must advertise native options for either choice.
  A refused draft preserves both fields.
- Folder browsing is the member RPC `DirectoryList`
  (`muster_agent::places`). It lists one absolute folder (or home), marks
  Git repositories, never lists hidden entries or files, returns at most
  500 entries, and carries a sequence number so a slow answer cannot
  overwrite a newer one. Hidden is a leading dot, and on Windows also the
  hidden attribute. The root of a Windows drive also lists the PC's other
  drives, since nothing is above it. It needs the agent-control grant that would let
  the member start a session there, and is advertised as
  `agent.directories.v1`. (was 0389)
- A CLI session's model travels in `OrcaCreate.model` and is validated like
  the other CLI options. A host without `agent.cli.create.model.v1` is
  refused with an update message rather than ignoring the model.
  `NewSessionCreate` routes a desktop app to native creation and a CLI
  provider to CLI creation, so trust and ledger rules are unchanged
  ([ADR 0007](0007-native-desktop-sessions.md),
  [ADR 0008](0008-native-cli-sessions.md)). (was 0389)
- Shells send only `NewSessionSelect`, `NewSessionBrowse` and
  `NewSessionCreate`. iOS and HarmonyOS open the form as a sheet; Android
  draws it in place of the Agents list, so its in-app keyboard is not
  covered. (was 0389)

### 4. Voice entry

- DeepSeek's speech-to-text is the first preset and the default for a
  device with nothing saved; OpenAI and a custom endpoint remain. When
  voice is supported but not set up, the composer shows the microphone as a
  setup button (`voice.setup`), so the entry is always visible. The rules
  live in `muster_agent::voice` ([ADR 0010](0010-conversation-view.md)).
  The API key stays in the device's key store. (was 0389)

### 5. Remote keyboard

- The Remote screen sends each key as it is typed through the
  `RemoteType` intent. There is no text field and no Send button. Rust
  (`update/remote_type.rs`) maps the keys: a character that exists on a US
  keyboard becomes Windows virtual-key strokes, so the host's input method
  composes it; other text goes as text in runs of at most 512 bytes; named
  keys take `ctrl-`, `alt-`, `shift-` and `meta-` prefixes; copy, cut,
  paste, select-all, undo and redo become Command chords on a macOS host
  and Control chords elsewhere. (was 0389)
- An intent that would not fit the input queue (24 inputs) is refused whole
  with a toast; the session stays. A hardware keyboard on iOS sends raw key
  down and up, mapped from HID usages to virtual keys. (was 0389)
- The built-in Muster keyboard has an edit row: copy and paste, Home, End,
  Page Up, Page Down and the arrows, which repeat while held. It is 35 pt
  taller (28 pt compact). In fields the keys move the caret; in terminals
  they send key names; on Remote they send chords. (was 0389)
- iOS and HarmonyOS have the Remote screen; Android has none. The viewer,
  its lease and takeover rules belong to
  [ADR 0016](0016-remote-desktop.md). On HarmonyOS the viewer is embedded,
  decodes H.264 with the OS decoder, keys its surface by session, and shows
  a list of paired desktops, then a compact toolbar with the keyboard
  controls at the bottom. (was 0337, 0338, 0389)

### 6. Catalog and workspace presentation

- The catalog's sections, rows, actions and creation choices come from
  Rust ([ADR 0009](0009-session-catalog.md)); every shell sends the same
  intents as iOS. (was 0337, 0339)
- On iPhone a catalog row keeps its status badge on the title line at its
  natural width, respects Dynamic Type, and keeps its meaning available to
  VoiceOver. (was 0180)
- On iOS and iPadOS the workspace switcher is one native menu button
  showing the current workspace; it shrinks to a symbol when the title does
  not fit or at accessibility text sizes. macOS keeps the segmented picker.
  Visibility and navigation come from the view model. (was 0305)
- HarmonyOS shows a title-first catalog: one header action groups the
  creation modes, the title leads each row with source and launch details
  grouped below it, and each creation field is labeled in a scrolling
  sheet. (was 0339)

### 7. Packages and signing

- The Android build pins NDK r30 (`ndkVersion = "30.0.16248370"`) in both
  the core and the app module, and links `libmuster_jni.so` with
  `-Wl,-z,max-page-size=16384`. The Rust core is a static archive, so the JNI
  link decides the alignment. The app strips the native libraries it packages
  with its own NDK; left to the plugin's default version, which need not be
  installed, it packages them unstripped. (was 0420)
- The APK ships `arm64-v8a` only: the core and app `abiFilters` and
  `scripts/build-ffi.sh` build that one ABI. The Compose BOM stays at
  `2024.12.01`, whose graphics library is already 16 KB aligned; a bump
  needs a newer Android Gradle plugin and compile SDK. (was 0420)
- Invariant: every `.so` in the APK is under `lib/arm64-v8a/`, every LOAD
  segment is aligned to `0x4000` or more, and each library sits at a 16 KB
  zip offset. (was 0420)
- An Android upgrade must be signed with the same release certificate as
  the installed APK; otherwise Android refuses it and the person has to
  uninstall, losing the app's data. (was 0466)
- The HarmonyOS bridge links `libtime_service_ndk.so`: the Rust core's
  time zone lookup calls `OH_TimeService_GetTimeZone`, and without the
  library the HAP does not link. (was 0523)
- A HarmonyOS in-place upgrade needs a HAP signed with a release-type
  profile that authorizes the installed package; a provision-type mismatch
  is refused, and uninstalling would discard the app's data. The
  HarmonyOS `versionCode` and the Android `versionCode` increase with
  every release, so an installed build can always be replaced.
  (was 0335, 0402)
- An iOS archive for registered-device (OTA) installation is signed with
  the team profile that lists every registered device. Automatic signing
  can pick an older profile with fewer devices, so the profile's device
  list is compared with the previous release before publishing.
  (was 0541)

### 8. Phone actions on desktop sessions

These rules are Shared Rust for Accessibility control. They were filed
here because the phone exposed them; they belong with
[ADR 0006](0006-accessibility-control.md).

- A side chat never makes its parent's title ambiguous: title uniqueness
  counts only sessions with their own row. A Codex rollout with
  `attached_thread` (or `attached_thread_parent_id` in the registry) is a
  side chat of its parent. (was 0461)
- Question card commands are ordered label lists: the first label that
  names a control in the card decides. `back` adds "Previous question"
  and "上一题"; `next` keeps "Next" before "Next question". (was 0461)
- The permission card name is a prefix list,
  `permission_card_prefixes`. Claude's approval vocabulary includes the
  access card's allow buttons, which must still be enabled and inside the
  named card. (was 0461)

## Alternatives

- **Per-shell creation entries** (separate CLI and desktop-app buttons).
  Replaced by one Rust-owned form, so every shell offers the same choices.
  (was 0389)
- **A text field with Send on the Remote screen.** Replaced by per-key
  typing: the host's input method composes as it does for the desktop
  viewer. (was 0389)
- **Keep x86_64 for emulators, or ship ABI splits.** Rejected: emulators on
  Apple silicon run arm64 images, x86_64 roughly doubled the native payload,
  and releases publish one APK. A developer can widen the filters locally.
  (was 0420)
- **Bump the Compose BOM, or only add the linker flag on NDK 27.** Not
  done: the BOM's graphics library is already aligned and a bump needs the
  Android Gradle plugin 9 migration; NDK r30 makes 16 KB the default for
  everything built with it. (was 0420)
- **Package native libraries compressed.** Rejected: it avoids zip
  alignment but not ELF alignment, and large libraries would extract at
  install time. (was 0420)

## Consequences

- Typing on Remote reaches the host at once; there is no draft to review.
  (was 0389)
- Folder names on member devices become visible to members who already
  hold agent control there. File names and hidden folders are not exposed.
  (was 0389)
- Choosing a model for a CLI session needs an updated host daemon.
  (was 0389)
- Voice input is supported by the runtime on macOS, iOS and Windows; on
  Android and HarmonyOS the setup button stays hidden until it is.
  (was 0389)
- The taller keyboard leaves less room above it on a small phone in
  portrait. (was 0389)
- Release signing materials (the Android certificate, the HarmonyOS
  release profile, the iOS team profile) stay outside version control; a
  release depends on the publisher holding them. (was 0335, 0466, 0541)

## Verification

- Rust: `render.rs` `the_device_picker_orders_by_presence_and_overflows`;
  `update/tests.rs`
  `the_new_session_form_offers_every_provider_and_routes_the_creation`;
  `update/remote_type.rs` unit tests and `tests/remote_workspace.rs`
  `native_keyboard_types_through_the_session_in_order`; `muster-agent`
  places, voice and question-card tests.
- Swift: `RemoteHardwareKeysTests.swift`, `KeyboardLayoutTests.swift`,
  `VoiceInputTests.swift`.
- Android: JVM unit tests in `app/src/test` (keyboard layout, workspace
  layout). The 16 KB check is `zipalign -c -P 16 -v 4` on the APK and
  `llvm-readelf -lW` on each library, as the Android README describes.
- HarmonyOS: `node --test tests/` in `src/native/harmonyos/muster`.
- Open acceptance: the iOS device picker, form, voice entry and Remote
  keyboard passed on a physical iPhone against older hosts; creating
  sessions against current hosts is still open. Android, HarmonyOS and
  Windows have not run the device picker, form or voice settings on a
  device. Android has not booted a 16 KB-page kernel or built a release
  APK. HarmonyOS's catalog and Remote layouts are unverified on a device.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0180](archive/0180-compact-ios-catalog-status.md) | Keep status on the title line of iPhone catalog rows | In force: §6 |
| [0305](archive/0305-ios-workspace-navigation-menu.md) | Switch iOS workspaces from a navigation menu | In force: §6 |
| [0337](archive/0337-harmony-agent-and-remote.md) | Present the Agent catalog and paired Remote workspace on HarmonyOS | In force: §5, §6 (viewer: ADR 0016) |
| [0338](archive/0338-harmony-remote-presentation.md) | Divide the HarmonyOS Remote workspace into device selection and a compact viewer | In force: §5 |
| [0339](archive/0339-harmony-agent-catalog-layout.md) | Give HarmonyOS agent sessions a title-first catalog | In force: §6 |
| [0389](archive/0389-mobile-devices-sessions-voice-and-keyboard.md) | One device picker, one new-session form, a voice entry and a direct Remote keyboard on mobile | In force: §2, §3, §4, §5 |
| [0420](archive/0420-android-16-kb-page-size-compatibility.md) | Android 16 KB page-size compatibility and arm64-only packages | In force: §7 |
| [0461](archive/0461-phone-actions-on-side-chats-question-pagers-and-access-cards.md) | Phone actions on side chats, question pagers and access cards | In force: §8 (misfiled; belongs with ADR 0006) |

## Amendments

- 2026-12-29. Use shared managed selections to prevent account fallback. Verify form state and platform build checks. Hardware acceptance remains separate.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-27. Let folder browsing on a Windows PC leave the drive that
  holds the home folder, and leave out folders its file manager hides. Read
  Claude's environments there too. Offer voice input on Windows. Verify with
  the `muster-agent` `places::` tests on Windows.

- 2026-12-21, §7: the app module pins the same NDK as the core. The 1.9.4
  release build had no NDK for the plugin's default version, so Gradle
  reported "Unable to strip" and the APK carried a 375 MB unstripped
  `libmuster_jni.so` (428 MB in all; 1.8.1 was 89 MB). Verified by rebuilding
  the release APK and reading its library size and alignment.
- 2026-12-23. Project reasoning levels alongside desktop models and
  carry them through the new-session intent. Test refresh isolation,
  draft retention and the existing host capability gate.
