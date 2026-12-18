# ADR 0411: Show a running turn's elapsed time and tokens on its Working block

- Date: 2026-12-09
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted; source tests recorded below, integration build and installed-device acceptance pending)
- Domain: conversation-ui
- Renumbered from 0398 (0396–0408 were already on main when this landed)
- Related: [ADR 0160](0160-turn-pages-and-work-on-demand.md), [ADR 0375](0375-turn-usage-for-new-conversations.md), [ADR 0389](0389-mobile-devices-sessions-voice-and-keyboard.md), ADR 0412 (zh/en localization, in progress)

## Context

While an agent works, the conversation shows a "Working" block: the running
turn's work group, or a bare marker when no step has arrived yet. It says
nothing about how long the turn has run or how much it has produced, so a
long turn and a stuck one look the same. Provider CLIs show both.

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

Each shell shows `title · tokens_label · clock` ("Working · 3.4k tokens ·
1:12"), leaving out empty parts, on one line. Only the clock is computed in
the shell, because it must tick each second between view models. It is a
stopwatch of whole seconds since `started_unix`, never negative: "0:45",
"1:12", "1:02:03". The stopwatch has no units to translate, matches what
Apple's system timer text draws, and grows a digit only at ten minutes and
at each hour boundary; its digits are tabular. The clock comes last, so its
small changes in width never move the token label.

- Apple (iOS and macOS share `WorkingGroup`): `DesignSystem/TurnProgressLabel`
  draws " · tokens · clock" after a title, with the clock as system timer text
  (`Text(_:style: .timer)`) over a hidden "0:00:00" that reserves its width.
  The system advances it, so a tick neither re-evaluates the row nor asks the
  recycled iOS/macOS rows ([ADR 0139](0139-cache-macos-transcript-row-measurements.md),
  [ADR 0365](0365-live-macos-transcript-items.md)) to measure again. One view
  serves the Working group, the DSH row title and the bare marker, and is
  there for a session header or list badge to reuse. A clock ahead of the
  device starts at the device's now, not as a countdown.
- Android: `rememberWorkingTitle` ticks with a `LaunchedEffect` aligned to the
  second; the title uses tabular digits.
- HarmonyOS: `view/WorkingTitle.ts` formats; `WorkingGroup` ticks with an
  interval only for an incomplete block; the title uses tabular digits.
- Windows: the text transcript writes the title when it renders; the UI timer
  re-renders the page when a shown clock has moved on (at most once a
  second), and not while the reader has a selection, which a render would
  drop.

### Waiting is not working

The session's live marker is complete when it waits on someone: "Needs you"
(the session waits for approval) and "Subagents need attention". Shells draw
a spinner only for an incomplete Working block, so these markers no longer
spin. A bare marker has nothing to open, so the DSH style draws it without a
disclosure chevron, and HarmonyOS draws no check mark beside it.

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
- The stopwatch is formatted in three shells by the same small rule and drawn
  by the system on Apple. It has no words to localize; the token label is
  Rust's.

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
- `timeline` and `render` tests also check that "Needs you" and "Subagents
  need attention" markers are complete and "Subagents working" is not.
- Shell tests: Apple `AgentRenderingTests` (stopwatch, title and a start
  ahead of the device), the Working blocks in `ConversationLayoutTests`,
  `RecycledConversationTests` and `MacConversationTests` now carry progress
  and keep their measured height while the clock ticks; Android
  `WorkingTitleTest`; HarmonyOS `tests/working-title.test.cjs`; Windows
  `TranscriptStepsTests` (title, rendered clock and one re-render per
  second).
- Per-platform build and test results are recorded in the pull request.

Not verified: a live Claude CLI, Codex app-server and desktop transcript turn
on installed apps; the count's cadence against each provider.
