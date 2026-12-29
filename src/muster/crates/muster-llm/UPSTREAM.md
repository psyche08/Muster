# Model protocol adapters

The files carrying the source notice under `src/wire` are adapted from
[CC Switch c4c6674d53fcbe511d9880bd089f2ee062ab169a](https://github.com/farion1231/cc-switch/tree/c4c6674d53fcbe511d9880bd089f2ee062ab169a/src-tauri/src/proxy).
Retain the [MIT notice](LICENSE-CC-Switch) in source and distributions.
The notice is also compiled into this crate.

Paths are relative to upstream `src-tauri/src/proxy`. The directory structure
under `wire` mirrors upstream, except for the following extractions.

- `reasoning.rs` contains CodexChatReasoningConfig from `../provider.rs`.
  `providers/codex.rs` contains the two configuration-update effort helpers.
  `thinking_optimizer.rs` keeps the default adaptive model check.
- `providers/codex_compaction.rs` keeps only Chat conversion helpers through
  compaction_incomplete_reason. Use the workspace random generator for IDs.
- `transform`, `streaming`, `transform_codex_chat` and `streaming_codex_chat`
  implement the Messages and Responses clients over Chat. Keep their tool,
  history, media, reasoning, sequence and JSON helpers. Drop unused adapter
  functions, compile test-only helpers for tests only, bound an SSE event
  at 2 MiB, omit dynamic log values and use Rust 2024 match ergonomics.
- Use futures-util and Tokio, the local private error type and the workspace
  formatter. Test the converted usage ID directly. Omit cross-adapter tests
  requiring Gemini or the separate Codex-to-Anthropic adapter.

For an update, diff these paths against the exact revision, review new
dependencies and unsupported fields, and rerun the crate tests and both
installed CLI tests. Do not import accounts, settings, databases or GUI code.
