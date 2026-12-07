# ADR 0389: One device picker, one new-session form, a voice entry and a direct Remote keyboard on mobile

- Date: 2026-12-07
- Status: Accepted; source, tests and Apple builds verified, device acceptance pending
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
- Android, HarmonyOS and Windows still have their previous device row, creation entries, voice entry and keyboard; they need their own shell work against the same view models. HarmonyOS's generated JavaScript protobuf code was not regenerated because its generator is not installed here; that shell sends none of the new intents.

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
