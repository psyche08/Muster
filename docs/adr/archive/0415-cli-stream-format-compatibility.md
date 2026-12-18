# ADR 0415. Read every frame current Claude Code and Codex CLIs send

- Date: 2026-12-09
- Status: Superseded by [ADR 0008](../0008-native-cli-sessions.md) on 2026-12-18 (was: Accepted)
- Domain: cli-sessions
- Renumbered from 0402 (main had taken 0396–0408 when this landed)
- Related: [0375](0375-turn-usage-for-new-conversations.md), [0377](0377-orca-style-composer-model-and-voice.md), ADR 0416 (history and desktop readers)

## Context

An audit compared what Claude Code 2.1.339 (`--output-format stream-json
--include-partial-messages`) and Codex CLI 0.174 (`app-server`, schema from
`codex app-server generate-json-schema`) emit on a current Mac with what the
CLI translator (`muster-agent/src/cli/runtime/translate.rs`) and its projection
(`cli/render.rs`) read. Several shapes were lost or shown wrongly:

- Claude Code now sends one `assistant` frame per content block. Each frame's
  block was keyed `{message.id}:0`, so a later block overwrote an earlier one:
  a tool call replaced the text before it, and the same call then existed under
  two keys, so its result never paired. A recorded run with synthetic content
  confirmed the per-block frames (`[text]`, then `[tool_use]` for one message).
- Subagent frames (`parent_tool_use_id`) joined the main timeline, and a
  subagent's `message_start` replaced the main message's stream key.
- `system` frames other than `init` were dropped (compaction, retries, slash
  command output); a failed `result` showed only "Turn: failed"; a
  `tool_result` of `tool_reference` parts (a tool search) produced no result,
  so its call never completed.
- Control requests other than `can_use_tool` were journaled but never
  answered, so the turn waited until interrupted.
- Codex: `webSearch`, `contextCompaction`, `imageGeneration`,
  `enteredReviewMode` and `exitedReviewMode` items printed their whole JSON
  (an image generation can carry megabytes of base64), and the arm for
  `collabAgentToolCall` was misspelled `collabToolCall`.
- Codex MCP and dynamic tool output showed raw JSON or the string `null`,
  file changes showed a JSON array, and string inputs (commands) were shown
  JSON-quoted.
- Codex requests other than command/file approvals and `requestUserInput`
  (permission grants, MCP elicitations, `item/tool/call`, …) were journaled
  as "unsupported" and never answered; requests from a subagent thread were
  dropped unanswered, so the subagent waited forever.
- Codex warnings, configuration and deprecation notices, model reroutes, plan
  updates and streamed command output were ignored; each retried error
  (`willRetry`) added another error line; async agent questions
  (`agentMessage.questions`, `delivery: async`) were dropped.

## Decision

All of it stays in Shared Rust; shells see the same `AgentMessage` rows.

Claude (`translate::claude`):

- Number an `assistant` frame's blocks per message id across frames, starting
  at 0 on `message_start` (the session keeps the counts of its last 16
  messages), so each block lands on the item its stream already wrote. Blocks
  the translator skips (`redacted_thinking`) still count. A frame never
  replaces a different block at that key (another call id, or text over a
  call): it is written beside it instead.
- A frame with `parent_tool_use_id` is a subagent's. It never touches the
  main stream. Its assistant steps fold into one status item per subagent
  (`subagent:{parent}`), tagged with `agentId` (the starting call's
  `description` or `subagent_type`) and showing its latest step and step count;
  `render` now reads `agentId` from the item body, where `read_items` keeps it.
- `system` frames: `compact_boundary`, `api_retry` and `informational` use
  `claude::system_notice`, which now reads both the transcripts' camelCase and
  stream-json's snake_case fields. `local_command_output` is shown as a system
  line. Progress frames (`hook_*`, `status`, `task_started`, `task_progress`,
  `files_persisted`) and records with nothing to show are ignored. Any other
  subtype is shown by name only ("Claude Code: {subtype}"), never its payload.
- A failed `result` carries its `errors` (else its `result` text) as the turn's
  error. Tool results use `jsonl::output_text`, so `tool_reference` parts read
  "Loaded tools: …"; results are clipped to 64 KiB.
- A control request other than `can_use_tool` gets an immediate
  `control_response` error, and a status line says Muster declined it.

Codex (`translate::codex`):

- Items without streaming state go through `codex_history::project_all` with
  any `result` field removed first; an item it does not know shows "Unsupported
  Codex item: {type}" without its payload. ADR 0416 adds the history arms
  (`collabAgentToolCall`, `imageGeneration`, plan, review mode), which this
  path then uses as they are.
- MCP calls use `codex_history::mcp_result` (output only once there is one;
  `error` and `isError` fail the call); dynamic calls show their
  `contentItems`; file changes use `codex_history::file_change` and show as
  the history reader shows them: a `diff` call titled with the edits and the
  unified patch as its result. `render` shows a string input as it is.
- Requests: `item/permissions/requestApproval` is an approval (allow for the
  turn, for the session, or deny = nothing granted). `mcpServer/elicitation/
  request` in `url` mode is an approval (done / decline / cancel); in `form`
  mode it is a question when every field is a string, number, integer,
  boolean or enum, and the answers are returned typed; any other mode or field
  is declined at once with a status line. A request from a subagent thread is
  shown with a "Subagent:" title and answered like the root's. Any other
  request method gets an immediate JSON-RPC error (-32601) and a status line.
- Immediate replies travel back from `translate::event` (now
  `Result<Option<Value>>`) to the child's reader loop, which writes them.
- Notifications: `warning`/`guardianWarning`, `configWarning`,
  `deprecationNotice` (one line per distinct notice) and `model/rerouted` are
  status lines; `turn/plan/updated` is the turn's plan card (a `provider_card`
  with Claude Desktop's plan tool name and the same ✓ ◉ ○ list);
  `item/commandExecution/outputDelta` appends to the running call's output.
  Command output keeps its last 64 KiB, so one long command never exceeds the
  4 MiB journal item limit (which would end the child's reader).
- An `error` with `willRetry` is one "Reconnecting… (…)" notice per turn
  (`retry:{turn}`), cleared when the turn ends; Claude's `api_retry` frames
  share the same mechanism. A cleared notice is an empty status, which
  `render` skips.
- An `agentMessage` with `questions` adds an async question (`async: true`,
  state `open`). It does not block sending and survives the turn's end; it is
  pending until the next message. Answering it sends that next message in the
  form Codex Desktop uses,
  `<send_user_message_question_reply>[{questionItemId, question, answer}]…`,
  with `questionItemId` `["request_user_input_async", <item id>, <index>]`;
  `render` shows such a message as its answers (`questions::reply_text`).

## Alternatives

- Keying Claude assistant blocks by the stream index alone would need the
  stream to precede every frame; frames also arrive without partial messages
  (older CLIs, resumed output), so the per-message count keeps both paths on
  one key.
- Showing subagent frames in full (or hiding them, as the transcript reader
  does with sidechains) was weighed: in full they interleave with the parent's
  turn, hidden they leave a long Agent call silent. One status line per
  subagent shows progress without either.
- Answering unsupported requests with a decline result instead of a JSON-RPC
  error would need a per-method response shape; an error is valid for every
  method and Codex reports it to the model.
- Re-encoding the async answer as a structured request was not possible:
  app-server has no request for it; Codex Desktop sends the tagged message.

## Consequences

CLI sessions now show the same content as Codex Desktop history and Claude
transcripts for these shapes, never print provider payloads for unknown ones,
and no longer stall on requests Muster cannot show. Subagent detail is a
summary line, not the subagent's messages. Elicitation forms with nested or
`openai/*` schemas are declined, not shown. The async-answer `questionItemId`
uses the agent message's item id; a live Codex CLI run that asks async
questions has not been recorded, so that id choice is unverified against a real
app-server turn. Which other Claude control request subtypes occur, and the
exact `api_retry` field names, were not observed in a recorded run; both are
handled defensively.

## Verification

- Source tests (`muster-agent`, in `cli/runtime/translate.rs` and `claude.rs`):
  per-block Claude frames keep text, reasoning and one paired tool call; a
  frame out of step keeps both blocks; subagent frames become one tagged line
  and leave the main stream key alone; system notices, failed results and
  loaded tools; unsupported control requests are answered at once; Codex items
  without stream state (including a 2 MiB `result`) never put payloads in the
  journal; MCP, dynamic, command and file-change rows; output streaming, plan
  cards and notices; one retry notice cleared by the turn's end; permissions,
  elicitation (url, typed form, declined form), subagent and unsupported
  requests; async questions open after the turn and answered by the next
  message. Transcript-shaped and stream-shaped `compact_boundary`,
  `api_retry` and `informational` notices are tested through `system_notice`.
- Field names were checked against `codex app-server generate-json-schema`
  (0.174.0) and a recorded `claude -p --output-format stream-json --verbose
  --include-partial-messages` run (2.1.339, synthetic prompt, not committed).
- Formatting, `clippy -D warnings` and `cargo test -p muster-agent` ran
  on the build Mac (macOS). The Linux build container did not start there
  (its container service needs a GUI login session), so the Linux checks
  are pending. GitHub Actions is disabled for this repository, so no GitHub
  CI ran. Results are recorded in the pull request.
- Windows follow-up: on Windows the session directory is canonical
  (`\\?\D:\…`) while Codex reports changed paths without that prefix and
  sometimes joined with `/`, so a file change showed its full path and
  `codex_tool_outputs_and_file_changes_are_readable` failed there.
  `codex_history::file_change` now compares paths as Windows does
  (verbatim prefix, separators and letter case ignored) and keeps the
  separators the path was written with in what it shows;
  `changed_paths_are_shown_under_the_session_directory` covers the
  normalization on every platform.
- Not verified: installed-app and paired-device rendering, a live Codex
  elicitation or async-question turn, and a live Claude subagent run.
