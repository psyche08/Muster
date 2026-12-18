# ADR 0503: Recognize voice input on the device by default

- Date: 2026-12-15
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted)
- Domain: conversation-ui
- Related: [0377](0377-orca-style-composer-model-and-voice.md) (this supersedes its rejection of Apple's Speech framework), [0389](0389-mobile-devices-sessions-voice-and-keyboard.md), [0412](0412-display-strings-in-english-and-chinese.md), [0454](0454-voice-preset-labels-and-hints-as-catalog-text.md)

## Context

Voice input did nothing for most owners. ADR 0377 sent every recording to a
speech-to-text service the owner configures. Until the owner found a
provider, pasted an API key and tested it, the microphone only opened
setup.

ADR 0377 rejected Apple's Speech framework for two reasons:

- quality and languages vary by device;
- transcription logic would live in Swift.

Both no longer hold. Apple's recognizer now runs on the device for English
and Chinese on current Macs and iPhones. Muster's effect pattern lets Shared
Rust keep every decision while the shell only calls the OS.

Three defects made voice input worse:

- the microphone stayed hidden for the whole run when the first
  voice-configuration request failed;
- the setup sheet hung on the microphone button, which disappears once
  voice works, so the sheet could linger;
- musterd stored its voice key under the label "Muster vision API key".

## Decision

- **An on-device provider by default.**
  - Shared Rust adds an `apple` provider (`muster_agent::voice::Format::Apple`).
    It needs no endpoint, model or key.
  - It is offered only where `voice::ON_DEVICE` holds (macOS and iOS), and
    is the enabled default when nothing is saved.
  - Saved cloud configurations are kept. DeepSeek, OpenAI and custom
    providers stay as options.
  - Android, Windows and HarmonyOS are unchanged.
- **Recognition is a shell effect.**
  - For an on-device recording, `muster-app-core` emits
    `Effect.transcribe_speech`: the audio, its file extension, a BCP 47
    locale, whether a server may help, and a timeout.
  - Rust picks the locale: the configured language when set, else the app
    language (zh-Hans → zh-CN, otherwise en-US).
  - The Apple shell (`SpeechTranscriber`) runs `SFSpeechRecognizer` on an
    `SFSpeechURLRecognitionRequest`. It requires on-device recognition
    whenever the recognizer supports it, and returns only `SpeechFacts`.
  - Rust turns those facts into the transcript, or into a localized error:
    permission refused or restricted, no recognizer for the language,
    recognizer unavailable, Siri and Dictation off, timeout, or another
    failure.
  - Apple's server is used only when on-device recognition is unsupported.
    Rust says so once per run.
- **Permissions before recording.** The shell asks for the microphone, then
  Speech Recognition, before it records an on-device clip
  (`ComposerVoiceView.on_device`), so a refusal is explained before anything
  is recorded. Both apps declare `NSSpeechRecognitionUsageDescription`.
- **musterd.** It answers `test` and `transcribe` for the on-device provider
  with fixed messages. Deleting a stored API key no longer turns on-device
  voice off.
- **Fixes.**
  - A failed first voice-configuration request is retried when a chat opens
    or the connection returns.
  - The setup sheet belongs to the composer and closes once voice works.
  - `muster_secret_set` takes the keychain label, so the voice key is
    "Muster voice input API key". Existing items are relabeled on the next
    save.

## Alternatives

- **Keeping a cloud provider as the only path.** Every owner would still
  need an account and a key before the microphone does anything.
- **Recognizing on Apple's server by default.** Audio would leave the device
  even where on-device recognition works.

## Consequences

- Voice input works on macOS and iOS without an account or key, and the
  audio stays on the device whenever the recognizer supports it.
- Quality and language coverage follow Apple's on-device models. A cloud
  provider remains for other needs.
- The first on-device recording shows the system Speech Recognition prompt.
  With Siri and Dictation off, recognition fails with an explanation.
- Shared protos gain:
  - `Effect.transcribe_speech`;
  - `TranscribeSpeech`;
  - `SpeechFacts`;
  - `ComposerVoiceView.on_device`;
  - `VoiceInputPreset.on_device`.

  Shells that never receive the effect only regenerate their protos.

## Verification

- `cargo test` for `muster-agent`, `muster-i18n`, `muster-app-core` and
  `musterd`. These cover:
  - provider defaults and offers;
  - locale choice;
  - the speech effect round trip;
  - Rust wording of every recognizer outcome;
  - the configuration retry;
  - the on-device preset marker.
- `swift test` for `VoiceInputTests`: a refused Speech permission never
  records.
- Not yet verified on a real Mac and iPhone:
  - Chinese and English recognition;
  - permission refused and restricted;
  - Siri and Dictation off.
