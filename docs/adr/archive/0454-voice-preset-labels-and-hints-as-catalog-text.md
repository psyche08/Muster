# ADR 0454: Voice preset labels and hints as catalog text

- Date: 2026-12-10
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted; source tests verified on macOS, other platforms and
  installed-device acceptance pending)
- Domain: conversation-ui
- Related: [ADR 0377](0377-orca-style-composer-model-and-voice.md) (voice
  input), [ADR 0389](0389-mobile-devices-sessions-voice-and-keyboard.md)
  (presets, DeepSeek first), [ADR 0412](0412-display-strings-in-english-and-chinese.md)
  (display strings in English and Chinese)

## Context

Settings › Voice input offers three presets: DeepSeek, OpenAI and Custom.
Under the picker, each shell shows the chosen preset's hint. The label and
hint came from `muster_agent::voice::PRESETS` as English literals. musterd on
a desktop, or the embedded core on a phone, sent them in
`VoiceInputPreset.label` and `.hint`, and every shell showed them verbatim:
macOS and iOS (`VoiceInputSettings.swift`), Android (`VoiceInput.kt`),
HarmonyOS (`VoiceSettings.ets`) and Windows (`VoiceInputDialog.cs`). A
Chinese screen therefore showed this sentence in English:

> DeepSeek's ASR tool (POST /v1/tools/asr): no model or language to choose;
> recordings up to 120 s.

It also showed "Custom" and the other two hints in English. ADR 0412's
slice 3a covered the voice status line (`VoiceInputStatus.message_text`) but
not the presets. The DeepSeek hint also spoke in API terms, such as the HTTP
method.

DeepSeek's Speech to Text guide (api-docs.deepseek.com, `/guides/asr/`,
released 2026-11-13, read on 2026-12-10) confirms the limits the hint states:

- The request has one multipart field, `file`. There is no model, language,
  prompt or response-format field.
- The language is detected from the audio, out of 21 languages.
- One request takes at most 120 s and 8 MiB of 16-bit PCM WAV or Ogg Opus.
- There is no streaming and no long-audio mode.

So the hint is accurate, and the owner chose to translate and reword it while
keeping the 120 s recording limit.

## Decision

1. `voice::Preset.label` and `.hint` are catalog keys (`muster_i18n::Key`)
   instead of English literals. `Preset::label_text()` and `hint_text()`
   build the `display_text::Text` pair. The entries live in the `voice`
   domain:
   - `preset_deepseek` and `preset_openai` are brand names, so they are
     marked `same = true`.
   - `preset_custom` is 自定义 in Chinese.
   - `hint_deepseek`, `hint_openai` and `hint_custom` are the three hints.
     Endpoint paths and model names stay literal inside them.
2. `VoiceInputPreset` gains `DisplayText label_text = 20` and
   `DisplayText hint_text = 21`, following ADR 0412's convention of numbering
   from 20. musterd fills both, and `label` and `hint` keep the English.
3. `muster-app-core`'s `daemon_text::view` renders each preset's label and
   hint in the app's language, as it already does for the voice status line.
   The shells keep reading `label` and `hint`, so no shell source changes.
   Only the generated Swift and HarmonyOS protobuf code is regenerated, with
   additions only. Android and Windows generate theirs at build time.
4. The DeepSeek hint now reads: "DeepSeek's speech-to-text tool
   (/v1/tools/asr) detects the language itself and has no model to choose.
   Each recording can be up to 120 seconds." In Chinese it reads: "DeepSeek
   的语音转文字工具（/v1/tools/asr）会自动识别语言，没有可选的模型；每段录音最长
   120 秒。" The OpenAI and Custom hints keep their meaning, in both languages.

The recording limit (`voice::MAX_SECONDS`, 120 s, and the Apple recorder's
`maxSeconds`) and the request formats are unchanged.

## Alternatives

- **Translate in each shell's native catalog, keyed by preset id.** That
  would split the text between Rust and five shells. Rust owns the presets
  (ADR 0389), and ADR 0412 sends daemon text as catalog names for exactly this
  case.
- **Lift the 120 s limit.** Long recordings could be split into chunks of at
  most 120 s and 8 MiB in `muster-app-core`, and the transcripts joined.
  DeepSeek offers no long-audio mode. The owner chose to keep the limit, so
  the hint keeps stating it.
- **Add a language hint for DeepSeek.** The tool takes no language field, so
  there is nothing to send.
- **Drop the hint.** The limits it states are real, and a person choosing a
  service needs them.

## Consequences

- A Chinese screen shows the presets' hints and the Custom label in Chinese
  on every shell, through both musterd and the embedded core.
- An older app paired with a newer musterd shows the English, as before. A
  newer app paired with an older musterd also shows the English, because that
  daemon sends no names.
- Changing a hint's wording now means editing `voice.toml` in both languages.
  `muster-i18n`'s build and `scripts/check-i18n.py` enforce this.

## Verification

Source and tests, on this Mac:

- `cargo test -p muster-agent --lib voice::` passed, including the new
  `presets_send_their_label_and_hint_as_catalog_text`. That test checks that
  each preset sends its English and its catalog name, that every hint has a
  Chinese rendering, that Custom is 自定义, and that the DeepSeek hint states
  120 seconds without the HTTP method.
- `cargo test -p muster-app-core --lib daemon_text::` passed, including the
  new `voice_presets_show_their_named_label_and_hint`. It checks that named
  text replaces the plain fields and that text without a name is kept.
- `cargo test -p muster-i18n` passed, and `cargo check -p musterd --tests`
  passed. `cargo clippy` on `muster-agent`, `muster-app-core`, `musterd` and
  `muster-i18n` (with `--tests`) reports nothing in a changed file, and
  `rustfmt --check` is clean on the changed Rust files.
- The branch merges with `claude/i18n-slice3b` (49dd739f) without conflicts
  (`git merge-tree`).
- The Swift protos were regenerated with `protoc` 36.2 and the pinned
  `protoc-gen-swift` 1.38.1. The HarmonyOS protos were regenerated with the
  pinned `protobufjs-cli` 1.3.3. Both diffs add only the two new fields.
- `scripts/check-i18n.py`, `scripts/check-public-content.py`,
  `scripts/check-adr.sh origin/main` and `src/muster/scripts/check-layers.py`
  passed.

Not yet run:

- the Apple, Android, HarmonyOS and Windows app builds;
- the Linux container job;
- a look at Settings › Voice input on an installed device in both languages.
