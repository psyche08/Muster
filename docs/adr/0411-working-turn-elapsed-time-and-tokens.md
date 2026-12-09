# ADR 0411: Show a running turn's elapsed time and tokens on its Working block

- Date: 2026-12-09
- Status: Accepted; source and Rust tests verified, shell verification recorded below, installed-device acceptance pending
- Renumbered from 0398 (0396–0408 were already on main when this landed)
- Related: [ADR 0160](0160-turn-pages-and-work-on-demand.md), [ADR 0375](0375-turn-usage-for-new-conversations.md), [ADR 0389](0389-mobile-devices-sessions-voice-and-keyboard.md), ADR 0412 (zh/en localization, in progress)

## Context

While an agent works, the conversation shows a "Working" block: the running
turn's work group, or a bare marker when no step has arrived yet. It says
nothing about how long the turn has run or how much it has produced, so a
long turn and a stuck one look the same. Provider CLIs show both
("Working · 1m 12s · 3.4k tokens").

The data exists but never reached the conversation page:

- Turn usage (ADR 0375) is only published at a turn's end, as its
  `turn_summary` footer. While the turn runs, transcripts keep per-request
  counts in `usage::Tracker`, and the CLI journal keeps them in `usage:<turn>`
  (Codex `thread/tokenUsage/updated`) and `usage:claude-pending` (Claude
  stream-json `message_start` / `message_delta` / `assistant` usage).
- The turn's start is the prompt's record time in transcripts and the send's
  `user:` journal item in CLI sessions.

## Decision

### The host reports the running turn

`AgentSession.turn_progress` (new `TurnProgress`) carries the running turn as
the host observed it: `started_unix` (0 when unknown), `output_tokens`, and
`tokens_known` (a response reported usage; otherwise the count is unknown, not
zero). It is set only while the session is `running` or `waiting_approval`.

- Transcripts (Claude Code and Codex JSONL, paginated Codex Desktop history
  through its rollout): `Tracker::progress()` returns the active turn's start
  (the record that opened it) and the sum of each request's latest output
  count. A streamed request repeats with growing output and counts once.
  `Viewer::progress()` exposes it; the poll loop stores it with the open
  session and emits a `State` event when it changes, so a Codex `token_count`
  with no new message still updates the count.
- CLI sessions (`muster-agent::cli`): `render::progress(items)` reads the
  journal. The turn starts at the last `user:` item that no `turn:` item
  follows; tokens are the `output` of that turn's `usage:` items (Codex) plus
  the pending Claude responses' output counts. The session's two-second
  refresh already sends `State`.
- Other sources (Chat-mode conversations, DeepSeek, Catdesk, cloud) report
  none.

Output tokens are the measure: they are what the turn has generated
(reasoning included). Input counts repeat the whole context on every request
and would make the figure a multiple of the context size.

### Shared Rust decides what the Working block says

`ChatBlock.progress` (new `ChatTurnProgress { started_unix, tokens_label }`)
is set by `timeline::turn_progress` on exactly one block: the running turn's
incomplete Working group, else the session's live "Working" marker. "Needs
you" (waiting for approval) gets none; with approval pending, a Working group
keeps the clock. A session that is not running shows none, even if a host
reported a stale one.

- `started_unix` is the host's, else (an older host) the `ts_unix` of the
  loaded prompt that opened the running turn, else 0: no clock.
- `tokens_label` is Rust's text, "950 tokens", "3.4k tokens", "12k tokens",
  "1.2M tokens" (`timeline::tokens_label`), and empty when the count is
  unknown or zero. The label is one string so localization (ADR 0412) changes
  it in one place.
- A CLI timeline has no Working group, and the marker used to hide while a
  CLI tool group was running. It now follows the running tool group, so the
  clock is always visible. Transcript timelines are unchanged: their tool
  groups sit inside the Working group.
- `Renderer::prepare` caches the timeline by content revision and session
  state. Progress is applied to the cached copy on every render, so a new
  token count re-renders without rebuilding the timeline.

### Shells render and tick

Each shell shows `title · elapsed · tokens_label`, leaving out empty parts,
on one line. Only the elapsed clock is computed in the shell, because it must
tick each second between view models: whole seconds since `started_unix`,
never negative, as "45s", "1m 12s" under an hour and "2h 5m" after.

- Apple (iOS and macOS share `WorkingGroup`): `WorkingTitle` wraps the title in
  a one-second `TimelineView` only while there is a clock; the title has one
  line so recycled and measured rows keep their height.
- Android: `rememberWorkingTitle` ticks with a `LaunchedEffect` aligned to the
  second.
- HarmonyOS: `view/WorkingTitle.ts` formats; `WorkingGroup` ticks with an
  interval only for an incomplete block.
- Windows: the text transcript writes the title when it renders; the UI timer
  re-renders the page when a shown clock has moved on (at most once a
  second), and not otherwise.

## Alternatives

- **Elapsed time from loaded messages only.** Works with older hosts and is
  kept as the fallback, but a long turn's prompt can be paged out (ADR 0160).
- **Progress as a trailing timeline message.** It would change on every
  request while staying the tail, and any message after it would break the
  cached prefix proof and force a reload. A session field changes nothing in
  the message stream.
- **Per-second view models from Rust.** Exact, but re-encodes and re-renders
  the whole view model every second on every platform.
- **Input + output tokens.** Each request resends the context, so the sum is
  dominated by the context size, not the turn's work.
- **English text built in each shell ("{n} tokens").** Five places to
  localize; the label is Rust's.

## Consequences

- Running turns show how long they have run, and, where the provider reports
  usage while streaming, how much they have produced.
- Codex reports usage once per request, so its count moves in steps. A
  Claude response's output is reported at its start and end, not per token.
- A Working block whose host and messages give no start shows the title
  alone, as before.
- The clock uses the host's start time and the viewing device's clock. A
  skewed clock shows a skewed elapsed time, never a negative one.
- `turn_progress` also arrives in session list rows; list views do not show
  it.
- The elapsed units are formatted in four shells by the same small rule. If
  localization needs other units, Rust should supply them in
  `ChatTurnProgress` rather than each shell branching.

## Verification

Source and tests (on m4mini):

- `cargo test -p muster-agent -p muster-app-core`: a transcript turn's start
  and output so far, with a streamed response counted once and none after
  the turn ends (`usage`); the CLI journal's running turn for Codex and
  Claude, none for a closed turn and an unknown count before usage
  (`cli::render`); compact labels that never round into the next unit, the
  block that carries progress in transcript, CLI, approval, idle and
  older-host cases (`timeline`); and a progress change that re-renders
  without rebuilding the timeline (`render`).
- Shell tests: Apple `AgentRenderingTests` (clock and title), the Working
  blocks in `ConversationLayoutTests`, `RecycledConversationTests` and
  `MacConversationTests` now carry progress and keep their measured height
  while the clock ticks; Android `WorkingTitleTest`; HarmonyOS
  `tests/working-title.test.cjs`; Windows `TranscriptStepsTests` (title,
  rendered clock and one re-render per second).
- Per-platform build and test results are recorded in the pull request.

Not verified: a live Claude CLI, Codex app-server and desktop transcript turn
on installed apps; the count's cadence against each provider.
