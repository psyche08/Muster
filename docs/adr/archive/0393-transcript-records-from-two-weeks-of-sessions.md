# ADR 0393: Read the transcript records found in two weeks of real sessions

- Date: 2026-12-07
- Status: Superseded by [ADR 0009](../0009-session-catalog.md) on 2026-12-18 (was: Accepted; source and tests verified, desktop diff view for Codex file changes pending)
- Domain: session-catalog
- Related: [ADR 0029](0029-bounded-conversation-projection.md), [ADR 0090](0090-reuse-transcript-heads-between-rescans.md), [ADR 0153](0153-large-session-history-costs.md), [ADR 0258](0258-windows-transcript-file-diffs.md), [ADR 0267](0267-catalog-failure-notices.md), [ADR 0302](0302-codex-transcript-question-cards.md), [ADR 0390](0390-daily-price-catalog-refresh.md)

## Context

A scan of two weeks of real Claude Code and Codex transcripts on the
development machines found records that Muster drops, shows as raw JSON, or
marks as partial:

- Claude: queued prompts, `!` shell commands and slash commands with
  arguments, their stdout and stderr echoes, API retry and Stop hook notices,
  model refusal fallbacks, `tool_reference` results, refusals as a stop
  reason, and subagents that workflows write under
  `<session>/subagents/workflows/<run>/`.
- Codex: reasoning items with only encrypted content, `mcpToolCall` and
  `commandExecution` results and statuses, `fileChange` items, replies to
  question cards, and archived rollouts stored only as `.jsonl.zst`.

The scan itself read private transcripts and stays outside the repository.
Every test added for these cases uses synthetic records.

## Decision

- **One mapping.** Transcript readers map each recognised record onto the
  message kinds that already exist: user text, a tool call and its result, or
  a system notice. Provider quirks stay in the provider hooks
  (`delivered_prompt`, `command_output`, `system_notice`), so the shared JSONL
  engine remains provider-neutral. No proto or shell change is needed.
- **Claude records.**
  - A queued prompt shows as the user's message when it is delivered. The
    identical `user` record that follows is deduplicated, and the pending list
    is cleared when the turn ends.
  - `<bash-input>` shows as `! cmd`. Bash stdout and stderr become a `Bash`
    tool result, and local command stdout becomes a `Command` result, with
    ANSI escapes removed; empty output is dropped. Wrappers that were hidden
    before, such as task notifications, stay hidden.
  - API retries, Stop hook errors and model refusal fallbacks become system
    notices. A Stop hook record without `hookErrors` shows nothing.
  - A `tool_reference` result appends `Loaded tools: …` to the tool output.
  - Workflow subagents are found under `subagents/workflows/<run>/agent-*.jsonl`
    and keep the `claude-subagent:{parent}:{agent}` session id. Each run's
    `journal.jsonl` and invalid run names are ignored.
  - `refusal` ends a turn in the Claude profile and in usage accounting. A
    null stop reason does not: in the scanned sessions it marked either a
    streamed fragment that a complete message with the same id replaced, or
    an interrupted reply followed by the user's next input.
- **Codex records.**
  - Reasoning with an empty summary is skipped instead of marking the turn
    partial. Partial is kept for items the reader cannot project, such as
    image generation, plan and review mode.
  - `mcpToolCall` writes a one-line result: its text, `[image: mime]` or
    `[resource: uri]`, and `tool (error): …` on failure. Status comes from the
    item status and exit code; a nonzero exit code is a failure.
  - A user message made only of answer blocks shows as the answer, or as
    `question: answer` lines when there are several.
  - `fileChange` becomes a synthetic `diff` tool call titled
    `Edited/Added/Deleted/Moved path`, relative to the session folder, with
    ` (declined)` when rejected. Its result is a unified patch with
    `diff --git` headers, capped at 32 KiB, which the existing diff parser
    reads. App-core titles a `diff` result by its first line.
- **Compressed rollouts.** Rollouts are decoded with `ruzstd`, which is
  already in the lockfile, including multi-frame files. Usage refresh streams
  a compressed file once. When both forms exist, the plain `.jsonl` wins.
  Decoding the head of each of about 5,000 compressed files took 15 seconds,
  so the Codex walker reads those heads from the `state_5.sqlite` registry and
  a scan takes about 0.4 seconds. Search and the viewer read compressed files
  too.

## Consequences

- More history becomes visible, including about 2,300 archived compressed
  Codex sessions, and fewer Codex turns show as partial.
- Desktop timelines put the new notices inside Worked, as they already do
  for fallback notices. They show a Codex file change as plain patch output
  until the Apple and Windows shells route `tool_name == "diff"` results to
  their diff views; the CLI already does.
- Signature-only thinking blocks still get no marker; there are too many and
  they carry nothing to read.
- About half of the model refusal fallbacks seen sit next to a fallback
  block, so that turn may show two notices.
- Pending questions inside compressed rollouts are not decoded, receipts do
  not handle `! cmd`, and workflow journals are not linked to their
  subagents.

## Device acceptance (2026-12-07)

Not done. Transcripts are read by musterd and muster-agent on the desktop,
and every desktop available ran Muster 1.5.0. An iPhone on `main` at
80f1b6fc cannot show these records until a desktop runs this release.

