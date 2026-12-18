# ADR 0377: Name the model in the composer and add voice input

- Date: 2026-12-03
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted for implementation; device acceptance pending; Speech framework rejection superseded by [ADR 0503](0503-on-device-voice-recognition.md); amended by [ADR 0540](0540-end-a-sessions-idle-process.md): opening a chat reads models only while its CLI child is running, and the model menu still reads them)
- Domain: conversation-ui
- Related: [Native CLI identities](0322-native-cli-provider-identities.md), [CatBoss CLI sessions](0336-catboss-cli-sessions.md), [Failure screenshot analysis](0116-failure-screenshot-analysis.md), [NATIVE_CLI.md](../../NATIVE_CLI.md)

## Context

Orca's composer shows the session's model beside the send button and lets the
user change it there. Muster's composer showed only the provider label. Model
and effort were behind a header sheet, and that sheet existed only for desktop
app and Orca sessions. Native Codex and Claude Code CLI sessions always used
the model in the CLI's configuration. A CatBoss CLI session had no way to show
its fixed model.

Typing long prompts on a phone is slow. Owners already pay for
speech-to-text services such as OpenAI's transcription API or DeepSeek's ASR
tool, and want to bring their own key, as they do for failure analysis.

## Decision

### Composer toolbar

The composer card has one toolbar below the editor. It holds, in order:

- attach;
- side chat;
- the model menu;
- the effort menu;
- the microphone;
- Send or Stop.

The same order applies on macOS and iOS. The phone keeps its compact row and
keyboard switch. On the phone, the effort sits inside the model menu and is
shown in the model's label. Cmd+Return, the queue, suggestions, drafts and side
chat are unchanged.

The model menu always names the model when Rust knows it. It is disabled when
no choice can be made. The model header sheet remains a secondary entry on
both platforms, with descriptions and a refresh. Its choices are disabled for a
fixed model.

### What Rust projects

`ChatView` gains:

- `current_model` (field 45): the selected option once read, else the model
  the transcript last recorded for a turn;
- `current_effort` (46);
- `model_editable` (47): `can_choose_model` and the model is not fixed;
- `voice` (48): a `ComposerVoiceView`.

`AgentChatOptions.model_fixed` (6) marks a CatBoss session.

### When options load

Options load automatically when a chat opens only for a CLI session whose
provider profile offers `ModelOptions`. The host daemon serves those whether
or not its Mac is locked.

Every app session loads only when the user opens the model menu:

- A desktop app driven through Accessibility shows its own picker to be read.
- Even an app with its own local interface (a plugin route such as Orca IDE)
  is a Locked Use operation when a remote device asks a locked Mac. An
  unasked read would unlock that Mac under its cover just because a chat was
  opened.

### CLI model and effort

`ModelOptions` joins the CLI capability set for `codex-cli` and `claude-cli`
only. A daemon that implements it advertises the service
`agent.cli.options.v1`. The app does not offer the choice to a host that does
not advertise it.

The chosen model and effort are journaled in the CLI session (`model` and
`effort`, both empty by default) and survive restarts.

Codex:

- Reads the catalog with `model/list`: at most 8 pages, hidden models
  excluded. This needs only an initialized app-server.
- Never starts a thread to read options. Codex saves a thread only with its
  first turn, and resuming one that never had a turn fails with "no rollout
  found for thread id", so the thread is started or resumed by the first send.
- Sends the choice as `model` and `effort` on every `turn/start`. Codex applies
  them "for this turn and subsequent turns".
- Without a choice, the current model and effort are the ones the
  `thread/start` or `thread/resume` reply reports. Before the first send they
  come from `config/read` for the session's directory, which is what a thread
  would start with.
- If a resume is refused while the journal holds no turn and no message but
  the user's own for the session, the next send starts a new thread. Nothing
  is lost (at most the context of a first message whose turn never ran), and
  this also repairs a session left with an unsaved thread, including one whose
  first `turn/start` failed. Once the session has a conversation, a refused
  resume is still an error.

Claude Code:

- Takes the catalog from the `initialize` reply.
- Applies a model with the `set_model` control request and an effort with
  `apply_flag_settings {effortLevel}`.
- Reads the current values from `get_settings` (`applied.model`,
  `applied.effort`).
- Starts a restarted child with `--model` and `--effort`.

Every name is checked against the catalog before anything is written.

The current model is the journaled choice, else the row the CLI reports
running. A report is matched by value, else by the id a row resolves to,
the default row first. The CLI's default row stands in only when the CLI
reports nothing, never for a model it reports running. A model the session
runs that the catalog does not list is listed as it is, so the composer never
names another model: the journaled choice, which every turn is sent with, once
the catalog has dropped it; else a running model (a hidden Codex model, or a
Claude model set outside Muster by its full id). Once another model is
chosen, that row is no longer listed, since it could not be chosen again.

Both CLIs keep an effort across a model change, so it cannot simply be
dropped. An effort the new model offers is kept. Otherwise it is replaced by
the model's own default (Codex), or else by the nearest level the model offers
below it, or else by its lowest. The replacement is journaled and sent:

- on Codex's next `turn/start`;
- to Claude at once, with `apply_flag_settings`, and as `--effort` after a
  restart.

The journal, the CLI and the composer then name the same effort. A model that
offers no effort choice (or a listed model whose efforts are unknown) keeps
the effort in the journal, as both CLIs keep it, so switching back runs it
again; the composer shows no effort for that model.

A CatBoss session returns its fixed model as the only option, selected, and
refuses any choice.

### Voice input

Swift records one clip after the microphone permission:

- format: 16 kHz mono 16-bit PCM WAV, which both formats accept;
- length: at most 120 s, about 3.8 MB;
- storage: a temporary file that is read once and deleted.

The clip goes to the core as a `VoiceTranscribe` intent (Intent 341). The core
asks the runtime that the shell talks to, using `TranscribeRequest` (Request
341). That runtime is musterd on a Mac and the embedded core on a phone.

`muster_agent::voice` owns the rules:

| | OpenAI-compatible | DeepSeek |
| --- | --- | --- |
| Endpoint | `{base}/audio/transcriptions` | `{base}/v1/tools/asr` |
| Multipart fields | `file`, `model`, `response_format=json`, an optional `language` | `file` only |

The rules also:

- accept an endpoint only over HTTPS, or HTTP to loopback, with no
  credentials, query or fragment;
- accept audio of at most 6 MiB;
- use a random multipart boundary;
- map 401/403, 404, 413 and 429 to messages;
- redact the key from service errors and bound their length;
- clean the transcript and cap it at 20000 characters.

musterd sends the request without following redirects and with a 90 s budget,
and keeps at most 1 MiB of the reply. It checks certificates with the
device's own trust store on a Mac and on an iPhone or iPad
(`rustls-platform-verifier`). A speech server behind a CA the owner trusts on
the device therefore works from either. This wider trust is scoped to voice
input; other clients keep theirs. musterd never formats a transport error,
because one could contain a header.

The transcript reaches only the chat and recording (`transcript_id`) it
answers. Swift appends it to the draft. If Send was pressed while recording,
Swift sends once the words are in. Errors show under the composer.

The core keeps a chat's voice slot when the same conversation is shown again,
so a transcript in flight still lands: a composer that opens on a chat with a
recording still being transcribed (reopened, or shown on another device)
takes that recording over and puts its words in the draft without sending
them. Every composer on the chat waits, but only the one that waited first
(the recorder, else the first to open) takes the words, so a second window
on the same chat never adds them again; if that composer goes away first,
the next takes its place. It empties the slot when another
conversation opens. When Swift sees its awaited slot emptied, it drops the
recording's pending Send and says the recording was discarded, so a later
transcript can never send on its behalf.

When the composer goes away it cancels the recorder. A cancel also stops a
start still waiting on the microphone permission prompt: allowing it
afterwards records nothing.

### Voice settings

Settings › General has a Voice input section (`VoiceInputSettings.swift`). It
offers the OpenAI, DeepSeek and Custom presets, and fields for the base URL,
the model, the language, a write-only key and the enabled switch. It has Save,
Test connection and Delete API Key actions.

`VoiceInputRequest` and `TranscribeRequest` (Request 340 and 341) are
`LocalOnly`. A remote member can neither read the settings nor spend the
owner's key.

The key is stored on the device that transcribes:

- **Mac:** musterd's own login-keychain item, service
  `dev.linsheng.musterd.voice`, as for the vision key.
- **iPhone or iPad:** the app's keychain, as a generic password with service
  `dev.linsheng.muster.voice`. The embedded core reads it through
  `security-framework`.

A phone that views a Mac's session transcribes with the phone's own key; the
words are then sent like typed text.

### Protocol numbers

| Message | Field or variant | Number |
| --- | --- | --- |
| `muster.proto` `Request` | `voice_input`, `transcribe` | 340, 341 |
| `muster.proto` `Response` | `voice_input`, `transcript` | 340, 341 |
| `app.proto` `Intent` | `voice_input`, `voice_transcribe` | 340, 341 |
| `app.proto` `ViewModel` | `voice_input` | 340 |

The new messages are `VoiceInputRequest`, `VoiceInputPreset`,
`VoiceInputStatus`, `TranscribeRequest`, `Transcript`, `VoiceTranscribe` and
`ComposerVoiceView`.

## Alternatives

- **Keep model choice in the header sheet only.** It hides the model, and the
  sheet is one more step on a phone.
- **Restart the CLI child with a new `--model` for every change.** That loses
  the live turn context. Both CLIs change models in place.
- **Record and transcribe with Apple's Speech framework.** That needs no key,
  but its quality and languages vary by device. It would also put transcription
  logic in Swift instead of Shared Rust.
- **Transcribe on the Mac for a phone viewer.** The phone's audio would have to
  travel to the Mac, and the Mac owner's key would serve another member.
- **Compressed audio (AAC or Opus).** DeepSeek's ASR accepts WAV or Ogg Opus,
  and AVAudioRecorder does not write Ogg. WAV is accepted by both formats and
  fits the bounds.

## Consequences

- Opening a CLI chat starts its CLI child, if it is not running, to read the
  catalog. This is the same handshake as the first send and makes no model
  request. For Codex it starts no thread, so a session that is opened and
  never sent to journals no thread id.
- Opening an app chat reads nothing. Its model menu names the transcript's
  last model until the user opens the menu.
- An older daemon does not advertise `agent.cli.options.v1`. Its CLI sessions
  keep the configured model and show the transcript's last model read-only.
- Audio and key privacy:
  - Audio leaves the device only to the service the owner configured.
  - Swift keeps the clip in a temporary file only until it is read, and
    neither layer stores or logs it.
  - The key is write-only, never returned, redacted from service errors and
    never logged.
  - A failed transport is reported by its cause only.
- The microphone needs `NSMicrophoneUsageDescription` in both Info.plists and
  `com.apple.security.device.audio-input` in the macOS entitlements, because
  the app uses the hardened runtime. These are also in `project.yml`.
- Model choice in the New CLI session sheet is not part of this change.

## Verification

Source and tests:

- `muster-agent` unit tests cover:
  - Codex and Claude catalog translation, selection, effort names and the
    fixed CatBoss view;
  - the running model winning over the CLI's default row, and a running model
    or a journaled choice missing from the catalog being listed;
  - an effort kept, or replaced by the new model's default, the nearest lower
    level or the lowest, and kept but not shown for a model with no effort
    choice;
  - an unsaved Codex thread replaced by a new one only while the session has
    no conversation (the user's own first message does not count);
  - a Codex turn on a chosen model priced at that model (ADR 0375);
  - a dropped choice listed until another model is chosen;
  - the route capability sets;
  - transcription request construction: the OpenAI and DeepSeek multipart
    bodies, the bearer header, the boundary and size refusals, the endpoint
    checks;
  - reply mapping: status messages, key redaction and transcript cleaning.
- The `native_cli` integration test drives both CLIs through a subprocess
  fixture. It covers the catalog, choosing a model and effort, journaling
  across a restart, Codex `turn/start` parameters, Claude argv after a restart,
  the Claude control requests, and a CatBoss session refusing a choice. It
  also checks that reading Codex options starts no thread (only
  `config/read`), and that a model change replaces an effort the new model
  lacks in the journal, in the CLI and in the options read back, for both
  CLIs.
- `muster-app-core` tests cover:
  - the ChatView projection: the current model from the options and the
    transcript fallback, a fixed model not being editable, the CLI choice gated
    on the host service, the legacy group and voice availability;
  - quiet auto-load eligibility for CLI sessions only, with a plugin-route app
    session excluded;
  - transcript routing by chat and recording, and a reopened chat keeping its
    recording in flight.
- A musterd test keeps both voice requests `LocalOnly`.
- `VoiceInputTests` (Swift) cover a cancel during the permission prompt and
  reading the voice slot only for the awaited recording, a new composer
  taking over a recording still in flight, and one composer taking a
  recording's words, the next taking over when it goes away first.

Results after `cargo clean -p` of the changed crates:

- `cargo test -p muster-agent -p muster-app-core --lib --tests` passed.
- `cargo test -p musterd --lib` passed, except two scheduler tests. Those two
  overflow the default 2 MiB test stack on the unmodified base commit too, and
  pass with `RUST_MIN_STACK=8388608`.
- `cargo clippy` of the changed crates reported nothing in changed files.
- `cargo check --target aarch64-apple-ios -p musterd` passed. The iOS
  `rustls-platform-verifier` dependency was already in `Cargo.lock` for
  macOS and added no package.

Builds:

- `MusterDev` built for macOS, and `swift test --filter VoiceInputTests`
  passed.
- The `MusterUI` target compiled for the iOS simulator.
- The Swift protos were regenerated.

Protocol probes of the installed CLIs, with temporary homes and no inference:

- A live Codex app-server answered `model/list`. The `model` and `effort`
  fields of `turn/start` come from the schema the same binary generated
  (`codex app-server generate-json-schema`), not from a live turn.
- Codex 0.146.0 and 0.173.0-alpha.4.1 answered `config/read` with the
  configured `model` and `model_reasoning_effort` before any thread existed.
  Both refused to resume a thread that had been started but never given a
  turn ("no rollout found for thread id"), including from a new app-server.
- A live Claude Code answered `initialize` with its model list and accepted
  `set_model`, `apply_flag_settings` and `get_settings`.

Not verified:

- a real transcription against OpenAI or DeepSeek (the DeepSeek ASR request
  follows its documentation);
- microphone permission and recording in an installed, signed app;
- the iOS keychain path at runtime;
- a model change taking effect in a real inference turn;
- the platform trust store answering for a speech server on a phone at
  runtime;
- signing, installation and paired-device acceptance.

### Paired desktop verification, 2026-12-04

In a dedicated CLI session on an installed Mac, the model catalog and reasoning choices loaded, the selected model changed, and the next provider reply and its usage reported the new model. Voice Input reported its configuration through the installed daemon. Recording and live transcription were not exercised.
