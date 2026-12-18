# ADR 0375: Show per-turn usage for new conversations

- Date: 2026-12-03
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted)
- Domain: conversation-ui
- Related: [ADR 0211](0211-release-apple-1-1-45.md), [ADR 0268](0268-windows-turn-summary.md), [ADR 0153](0153-large-session-history-costs.md)

## Context

Every finished turn used to end with a usage footer: input, output, cache hit
and an estimated USD cost. The footer comes from `usage::Tracker`, which reads
the provider's JSONL transcript. New conversations stopped showing it for two
reasons:

- **Codex Desktop threads in paginated history mode** are read from
  `thread_history_1.sqlite`. Those rows carry no token counts, so the viewer
  never produced a `turn_summary`, although the thread's rollout JSONL still
  records `token_usage_record` / `token_count` events keyed by the same turn
  ids.
- **Conversations Muster starts through the native CLI runtime** (Codex
  app-server, Claude stream-json) are projected from Muster's own journal. The
  translator dropped Codex `thread/tokenUsage/updated` notifications and the
  `usage` of Claude's `result`, so those turns never had usage either.

## Decision

- **Paginated Codex history reads usage from the bound rollout.** The viewer
  follows the rollout that `receipt_rollout` binds to the thread (same header
  check as receipts), incrementally from a byte offset, holding back a line
  still being written and starting over if the file shrinks. Each turn the
  existing `Tracker` finishes is placed directly after that turn's last SQLite
  item. A turn the rollout does not describe has no footer; nothing is guessed.
- **The CLI journal stores turn usage with the turn boundary, priced per
  request.** Transcript turns choose a price's context tier by each request's
  own input, so CLI turns do too: a turn's totals can cross a tier that no
  single request reached.
  - Codex: each `thread/tokenUsage/updated` for the session's own thread adds
    its `last` counts and that request's estimate to a `usage:<turn>` item;
    `turn/completed` copies the sum into the `turn:<id>` item. Codex repeats
    the thread's current totals, with the previous request as `last`, when
    rate limits update at the start of a response, under the new turn's id;
    the session keeps the last cumulative total it counted, so a repeat is
    never counted in any turn. The model and service tier come from the
    `thread/start` or `thread/resume` reply.
  - Claude: each response's usage (`message_start`, `message_delta`,
    `assistant`; the largest value of each count per message id) waits in a
    pending item until the turn's `result`, which prices each response,
    including 1-hour cache writes at their own rate, and clears it; a new
    process (`system/init`) also clears it. Cache reads and writes count as
    input, as in transcripts. A CLI that reports no response usage falls back
    to the `result` totals, priced only when that is exact: one response, or
    totals below every context tier of the model; otherwise the cost is
    "unavailable".
- **One accounting.** The projection turns that usage into the same
  `turn_summary` message with the same token and cache semantics and the sum
  of the per-request estimates (`cost_source` "estimated", or "unavailable"
  when a request had no price); the provider's own cumulative cost fields are
  not used. The CLI timeline shows it as the same summary block as transcript
  sessions.

## Alternatives

- Read `total_cost_usd` from Claude results: it is cumulative for a process
  that serves several prompts, and absent for Codex.
- Drop paginated SQLite history and always read the rollout: loses the
  edit-aware, bounded projection ADR 0153 relies on.
- Store usage only in daemon memory: lost on restart; the journal is already
  the CLI session's source of truth.

## Consequences

Usage appears for paginated Codex threads only where the rollout file exists
locally and names the thread. The viewer reads each rollout once and then only
its new bytes. Old CLI journal turns without usage still show no footer.
A turn's cost is estimated when its requests arrive; a later price snapshot
does not reprice it. If a Codex thread was continued outside Muster before a
resume, its first repeated total is new to the session and is counted once.
Codex `requests` counts distinct cumulative totals, which approximates model
requests.

## Verification

- Source/tests: `cargo test -p muster-agent` (Codex usage counted once per
  request across turn boundaries, kept to its own thread, and priced per
  request below a context tier the totals cross; Claude responses priced one
  by one with 1-hour cache writes, and result totals priced only where exact;
  the CLI projection's footer and unpriced turns; paginated history placing
  rollout usage after its turn and completing a half-written turn as an
  append) and `cargo test -p muster-app-core` (CLI timeline summary block).
- Not verified: a live Codex Desktop paginated thread, live Codex app-server
  and Claude CLI sessions, and the installed apps.

### Paired desktop verification, 2026-12-04

A paired Windows Codex Desktop thread and CLI session returned turn-scoped token counts and cache hits. On an installed Mac, a subsequent CLI turn after a model change carried its new model and an estimated USD cost. An unpriced model correctly reported an unknown cost.
