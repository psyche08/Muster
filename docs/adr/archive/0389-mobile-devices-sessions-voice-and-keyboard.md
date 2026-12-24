# ADR 0389: One device picker, one new-session form, a voice entry and a direct Remote keyboard on mobile

- Date: 2026-12-07
- Status: Superseded by [ADR 0020](../0020-mobile-apps.md) on 2026-12-18 (was: Accepted; source, tests, Apple, Android and Windows builds verified, HarmonyOS not compiled, iOS device acceptance partial against 1.5.0 desktops)
- Domain: mobile-apps
- Related: [ADR 0150](0150-remote-desktop-session-creation.md), [ADR 0181](0181-native-create-model-and-effort.md), [ADR 0230](0230-claude-environment-by-main-folder.md), [ADR 0297](0297-codex-background-project-picker.md), [ADR 0314](0314-mobile-remote-keyboard.md), [ADR 0336](0336-catboss-cli-sessions.md), [ADR 0349](0349-remote-key-forwarding-and-input-capture.md), [ADR 0377](0377-orca-style-composer-model-and-voice.md), [ADR 0387](0387-windows-remote-host-input-method.md)

## Context

Five problems showed up in daily use on the phone:

1. The Agents and Terminal screens showed every device as a chip in one horizontal row. With many devices the row no longer fits, the selected device scrolls away, and nothing says which devices are online.
2. Creating a session had two entries: a CLI sheet (Claude and Codex in a terminal) and a desktop sheet (the Claude, Codex and ChatGPT apps on a Mac). Each listed only some providers, neither could browse the target device's folders, the CLI sheet had no model choice, and neither offered the Codex projects or Claude environments the device already knows.
3. Voice input was implemented in Shared Rust (ADR 0377), but a phone with nothing configured showed no microphone at all, so there was no visible way in. The only built-in presets were OpenAI and a custom endpoint.
4. On the Remote screen the mobile keyboard collected text in a field and sent it on a button. The macOS and Windows viewers send each key as it is pressed.
5. The mobile keyboard's editing keys (copy, paste, arrows, PageUp/PageDown, Home/End) were missing or sat in the bottom row beside the space bar.

## Decision

### Device picker

Shared Rust renders `ViewModel.device_picker` from the reachable service devices: this device first, then online devices, then offline ones, each by name, with a status detail ("This device", "Online · version", "Reconnecting", "Offline") and an online count. When there are more than four devices it sets `overflow`. Shells show every device as a chip without overflow. With overflow they show "All devices", the selected device and a button labelled with the online count that opens a searchable list (a sheet on iOS, a popover on macOS). While one device is selected, "All devices" shrinks to its icon so the selected device's name fits on a phone. Both the Agents and Terminal screens use it.

### One new-session form

`AgentsView.new_session` replaces both entries. Shared Rust owns the form:

- Devices: this device and every reachable device that offers a CLI provider or, on a Mac, a desktop app it can create in. Opening the form starts on the device the Agents screen shows; with "All devices" it keeps the last choice.
- Providers: the CLI providers the host advertises and, on Mac hosts, the desktop apps `native_create` already lists. Each says whether it needs a first message.
- Places: the device's recent session folders, then its Codex projects (`local-projects` in Codex's global state) and its local Claude environments (ADR 0230). Muster gets these from the device itself.
- Folder browsing: a new member RPC, `DirectoryList`, returns the folder names in one absolute folder of the target (or its home), marks Git repositories, gives each entry's full path, and returns at most 500 entries. Hidden folders and files are never listed. It requires agent control for some provider, the same grant that lets a member start a session there, and it is advertised as `agent.directories.v1`. Answers carry a sequence number so a slow listing cannot overwrite a newer one.
- Models: the models the provider last reported for that device. When there are none the form suggests the Claude aliases, and any value can be typed. A CLI session's model is passed to `OrcaCreate.model`, validated like the other CLI options, and applied when the session starts. A host that does not advertise `agent.cli.create.model.v1` is refused with an update message rather than ignoring the model. CatBoss stays a separate toggle and cannot be combined with a model.

`NewSessionCreate` routes a desktop app to the existing native creation and a CLI provider to the existing CLI creation, so trust and ledger rules are unchanged. The shells render the form and send `NewSessionSelect`, `NewSessionBrowse` and `NewSessionCreate`.

### Voice entry

DeepSeek's speech-to-text endpoint becomes the first preset, and therefore the default for a device with nothing saved. OpenAI and a custom endpoint remain. When voice is supported but not configured, the composer renders `voice.setup` and shells show the microphone as a setup button that opens the voice settings, so the entry is always visible. The key stays in the device keychain as before.

### Remote keyboard

On iOS the Remote screen drops its text field and Send button. A hidden key-catcher view takes the focus, and each key goes to the host as it is typed, through a new `RemoteType` intent that Shared Rust turns into the session's keyboard inputs:

- A single character that exists on a US keyboard becomes Windows virtual-key strokes (with left Shift when needed), so the host's input method composes it as it does for the Windows viewer (ADR 0387).
- Text that is longer or not on a US keyboard (a pinyin commit, dictation) goes as text in runs of at most 512 bytes, so the host does not compose already-composed text again. Line breaks and tabs become Return and Tab; other control characters are dropped.
- Named keys take `ctrl-`, `alt-`, `shift-` and `meta-` prefixes. The commands copy, cut, paste-host, select-all, undo and redo become Command chords on a macOS host and Control chords elsewhere. Paste types the phone's clipboard on the host.
- An intent that would not fit the input queue (at most 24 inputs, musterd's per-peer queue) is refused whole with a toast instead of ending the session.
- A hardware keyboard on iOS sends raw key-down and key-up strokes, mapped from HID usages to Windows virtual keys; the host repeats keys.

Remote follows the existing setting that chooses Muster's built-in keyboard or the system keyboard; its label now names Remote too. macOS already sends each key as a stroke (ADR 0349) and is unchanged.

The built-in keyboard gets an edit row above the function keys: copy and paste, then Home, End, PageUp and PageDown, then the four arrows. Arrows and page keys repeat while held. The arrows leave the bottom row, which becomes fn, Control, Option, Command, space, Command, Option, Control. The keyboard is 35 pt taller (28 pt in the compact layout). In text fields the new keys move the caret, in terminals they send the key names and use the terminal's copy and paste, and on Remote they send chords.

## Alternatives

- Keep both creation sheets and add folder browsing to each. Users would still have to know which sheet offers which provider, and the browsing and model logic would be duplicated.
- Browse folders through a terminal session. That needs a shell grant, returns unstructured text and leaves parsing in the shells.
- Ship the folder browser without a capability and let older daemons fail. The form could not tell "empty folder" from "unsupported" and would show an error instead of hiding the button.
- Hide the microphone until voice is configured (the previous behaviour). The feature stayed undiscoverable.
- Send every typed character, including composed text, as key strokes. The host input method would compose the phone's pinyin output a second time.
- Keep the text field and send typed characters as they change. Deletions and caret moves would have to be inferred from text differences, and keys such as arrows would still need a separate path.

## Consequences

- Phones and Macs get one place to start any session the device supports, with a folder, project or environment and a model.
- Folder names on member devices become visible to members who already hold agent control there. File names and hidden folders are not exposed.
- Choosing a model for a CLI session needs a daemon with this change; older daemons are told to update.
- Typing on the phone reaches the host immediately, so a mistyped key is typed on the host too; there is no draft to review before sending.
- The taller keyboard leaves about 279 pt above it on a small iPhone in portrait.
- Android, HarmonyOS and Windows still have their previous device row, creation entries, voice entry and keyboard; they need their own shell work against the same view models. HarmonyOS's generated JavaScript protobuf code was not regenerated because its generator is not installed here; that shell sends none of the new intents. (Superseded by the follow-up below.)

## Verification

Source and tests:

- Shared Rust tests cover the device picker order, status and overflow; the new-session form's providers, places, models and routing to native and CLI creation; the voice setup flag and the DeepSeek default; the folder listing (hidden entries, repositories, sorting, relative paths refused); and parsing Codex projects and Claude environments with synthetic data.
- Remote typing tests cover the stroke and text mapping, prefixes, host commands per platform, line breaks, the 512-byte runs, the queue refusal, and an end-to-end order test through a desktop session. Swift tests cover the HID usage mapping and the keyboard layout widths.
- On macOS, `cargo test` for muster-proto, muster-agent, muster-app-core and musterd passed (muster-agent 792 unit tests, muster-app-core 261, musterd 217, plus their integration suites). Clippy reports no new warnings in the changed files, and `check-layers.py` and the public-content check pass.
- `swift test` ran 145 tests. All 29 failures are geometry assertions in `MacConversationTests`, which fail the same way on the unmodified base commit on this Mac.

Builds:

- `MusterUI` builds for macOS with `swift build` and for the iOS Simulator with `xcodebuild`.
- Swift protobuf sources were regenerated with the pinned `protoc-gen-swift` 1.38.1.

Runtime:

- A temporary, uncommitted fixture core ran the iOS Simulator app against seven synthetic devices (2026-12-07). It checked the overflow row and the searchable device sheet, that the offline device stays out of the form, the providers per device, the recent, project and environment places, the model suggestions, the remote folder browser (Up, Home, repository badges, "Use this folder"), that a host without `agent.directories.v1` hides browsing and places, the Claude app's first-message field, and the routing of a CLI create and an app create. It found two bugs, both fixed above: the form ignored the device the Agents screen showed, and in overflow the selected device's chip was clipped.
- DeepSeek's `POST /v1/tools/asr` transcribed a synthetic 16 kHz mono WAV sent in the multipart shape Muster uses (2026-12-07).

Pending device acceptance: creating sessions from the new form on an installed phone against a Mac and a Linux host, browsing a remote home, picking a model, recording through DeepSeek from the phone, and typing into a Remote desktop from the phone.

## Device acceptance: iOS (2026-12-07)

A wired iPhone ran a Debug build of `main` at 80f1b6fc (1.4.6 (165)),
driven through Xcode's Device Hub. All five desktops it saw ran Muster
1.5.0, which predates this ADR.

- **Device picker: passed.** Five devices overflow the chips. The count
  button opens the searchable sheet grouped "Online · 5", and a search with
  no match shows its empty state. Choosing a device shrinks "All devices" to
  its icon, marks the chip online and filters the session list. Terminals
  uses the same picker.
- **New-session form: passed as far as 1.5.0 hosts allow.**
  - It opens on the device the Agents screen shows and offers the four
    providers.
  - A recent place fills Folder, and Create stays disabled until a folder
    is set. Claude Code CLI offers its models and the CatBoss switch.
  - Creating with a chosen model is refused with "Update Muster on this
    device to choose a model when creating", as expected for a host
    without `agent.cli.create.model.v1`. The toast keeps the raw
    `unavailable:` prefix.
  - Browsing and project or environment places are hidden, as expected
    for hosts without `agent.directories.v1`. No session was created.
- **Voice entry: passed.** The composer's microphone opens the voice setup
  with DeepSeek first and Test disabled until a key is set. Settings ›
  General shows the same section. No recording was made, since no key was
  entered on the phone.
- **Remote keyboard: passed.** A Mac's Remote screen shows only Keyboard and
  Hide keyboard. The built-in keyboard has the edit row and the new bottom
  row. ⌘N, letters, digits, space, Backspace, Return, ⌘W and ⌘Q reached
  TextEdit on the Mac in order. The letters went through the Mac's own
  input method, as designed.

Still pending: creating a session, browsing a remote home and picking a
model against a desktop that runs this release; recording through DeepSeek
from the phone; and Android, HarmonyOS and Windows devices.

## Follow-up: Android, HarmonyOS and Windows (2026-12-07)

The three other shells now draw the same view models and send the same intents. Shared Rust is unchanged; each shell only draws and sends.

- **Device picker.** All three draw `ViewModel.device_picker` on Agents and Terminals. Android and HarmonyOS show chips, or with overflow the compact "All devices" icon, the selected device and an online-count button opening a searchable sheet grouped Online and Offline. Windows has no chip row: its device button opens a menu (separated by presence), or with overflow a searchable list below the button; its label adds "n/m online" with overflow.
- **New-session form.** All three replace their previous entries with one form from `AgentsView.new_session` and send `NewSessionSelect` (empty on open, so it starts on the Agents device), `NewSessionBrowse` and `NewSessionCreate`, restoring `agents.native_create_draft` when present. Android had no creation entry before. Its form is drawn in place of the Agents list rather than in a dialog, because the in-app keyboard is the scaffold's bottom bar and a dialog would cover it. HarmonyOS opens it as a sheet and Windows as a modal dialog that follows the live view and closes when Rust lists no device.
- **Voice.** None of these shells had voice settings. Each adds a minimal settings view (presets with DeepSeek first, URL, model and language for OpenAI, key, enabled, save, test and clear key) behind the setup button that `voice.setup` shows. Today musterd reports voice input as supported only on macOS and iOS, so on these platforms the setup button stays hidden until a daemon supports them. HarmonyOS and Windows label the button with text, since a microphone symbol name could not be verified for HarmonyOS without its SDK.
- **Remote keyboard.** HarmonyOS's Remote screen sends each key as it is pressed through `RemoteType`, with a hidden key catcher and the built-in keyboard's chords, copy and paste sent as host commands. Android has no Remote screen, and Windows uses the physical keyboard as before.
- **Edit row.** Android's and HarmonyOS's built-in Mac layout gets the edit row and the new bottom row described above; the arrows and page keys repeat while held. In fields they move the caret, in terminals they send key names and the terminal's copy and paste. HarmonyOS's phone layout adds copy and paste to its key strip on Remote.
- HarmonyOS's JavaScript protobuf code was regenerated with `protobufjs-cli` 1.3.3 through `scripts/gen-protos.sh`.

Verification of the follow-up:

- Android: `:app:compileDebugKotlin` and the JVM unit tests pass, including the keyboard layout test for the edit row and bottom row.
- Windows: `Muster.csproj` and `WindowsAgentCatalog.csproj` build on macOS with 0 warnings and 0 errors (the catalog with `EnableWindowsTargeting`). The catalog's new device picker, new-session form and voice dialog tests were not run, since they need Windows.
- HarmonyOS: not compiled, because this Mac has no DevEco Studio or HarmonyOS SDK. Names were checked against the regenerated `muster.d.ts`, and the host tests (`node --test tests/`, keyboard layout and caret arithmetic included) pass.
- Nothing ran on an Android, HarmonyOS or Windows device or emulator. Device acceptance for these shells is pending, as for iOS.
