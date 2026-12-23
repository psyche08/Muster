# ADR 0544: Review agent falls back to Claude desktop sessions when its budget runs short

- Date: 2026-12-22
- Status: Accepted; source and tests verified; dispatch grant, a live desktop step and its continuation, and installation verified on the M4mini; a fallback inside a real round pending
- Related: [0542](0542-review-agent-through-a-model-gateway-in-homes-of-its-own.md) (Claude through the gateway, the monthly budget), [0199](0199-local-dispatch-grant-for-locked-use.md) (the dispatch grant), [0543](0543-review-agent-reviews-mcode-prs-through-tusk-server.md) (MCode tasks)

## Context

On the M4mini the review agent's Claude steps run through the Agent SDK on
the model gateway, and every step is paid from `budget.monthly_usd`. On
2026-12-22, $79.66 of $100 was spent, with $23.89 spent that day. When the
budget runs out, every task waits for the next billing cycle. A task also
fails when a step reaches its cap partway through.

The owner wants the Agent SDK to stay the default. When the budget runs
short, Claude's steps should run in a Claude desktop Code session that
Muster starts. That session uses the desktop app's own Claude sign-in.

## Decision

- **`[desktop]` config**, off by default. It holds:
  - the Muster command line;
  - the dispatch grant's name (`review-agent`);
  - the session's model and effort, as the app's picker names them;
  - `min_allowance_usd`;
  - a turn timeout and a poll interval.
- **When a step runs on the desktop.** The orchestrator wraps the Agent SDK
  runner in a `FallbackRunner`. A Claude step runs on the desktop in either
  case:
  - Before the step, too little budget is left: none, or less than
    `min_allowance_usd`.
  - The SDK step stops at its cap (`error_max_budget_usd`). The step then
    runs again on the desktop, and the SDK's cost so far is still recorded.

  With desktop sessions on, a task never waits for the next cycle.
  Per-finding checks have no budget left, so they are marked unverified.
  The Codex reviewers are paid from their own quota and run as before.
- **One folder for every session.** Muster never adds a folder or an
  environment to the Claude app (ADR 0220, ADR 0230). A new folder per task
  would fail, as the first live try on 2026-12-22 did ("Claude offers no
  This computer environment"). Every session therefore opens in
  `[desktop] directory`, by default `<state_dir>/workspaces`. That folder
  must be the main folder of one of the app's environments, and the prompt
  names the task's workspace below it.
- **One session per task.** Muster creates the session through the grant:
  `muster rpc` `agent_dispatch.create` in that folder. The task's
  later steps (challenge, synthesis) go to the same session through
  `agent_dispatch.send`. Its id is stored as `desktop:<id>`. A new round
  goes back to the Agent SDK once there is budget again.
- **No one to answer prompts.** That folder is not a repository. Its
  `.claude/settings.json` sets `permissions.defaultMode = "auto"`. The
  prompt says the following:
  - Nobody watches the session.
  - Review Agent's own tools are missing.
  - The session may write files only on a fix task.
  - It must not use interactive tools.
  - It must end its final message with one fenced JSON object that matches
    the step's schema.

  A turn that waits on a prompt for 5 minutes, or runs past
  `turn_timeout_s`, is interrupted and fails the step.
- **The answer.** When the session is idle again, the engine reads the
  session's final assistant message after the one it sent, through
  `agent_messages`. The answer is the last JSON object in that message that
  has the schema's required keys. The step's use is recorded with model
  `desktop/<model>`, no cost, and `budget = false`.

## Alternatives

- **Wait for the next cycle.** This was the behavior until now. Reviews stop
  for up to a month.
- **Raise the budget.** That is the owner's decision; the fallback does not
  replace it.
- **Run every Claude step on the desktop.** It loses the SDK's tools
  (sandbox_exec, memory, integration), path guard, structured output and
  cost cap. It also crowds the owner's session list.
- **Start `claude -p` with the plan's sign-in.** That needs the plan's
  credentials in the engine's home, which ADR 0542 keeps out.

## Consequences

- Tasks keep running when the budget runs out. Their Claude steps lose
  sandbox runs and per-finding checks, and the report says what was not
  checked.
- Desktop sessions appear in the owner's Claude app and Muster's session
  list, one per task that fell back.
- The step's JSON comes from free text, so a malformed answer fails the
  step instead of being repaired.
- Manual prerequisites:
  - The owner grants `review-agent` with roots holding
    `<state_dir>/workspaces`, for at most 30 days, and renews it.
  - The owner makes a Claude app environment on that folder.
  - Muster needs Accessibility to drive the Claude app.

## Verification

- Source and tests: `tests/test_desktop_runner.py`, run against a fake
  daemon, checks:
  - creating a session, the auto-mode settings and the prompt;
  - continuing a session and reading only the new answer;
  - refusals, prose answers and timeouts;
  - which runner the fallback picks, and the cost kept after an SDK cap.

  `tests/test_flow.py` checks that a round runs on the desktop instead of
  waiting when the budget is spent. The full suite passes, except the known
  Linux-only shell test.
- Live on the M4mini, 2026-12-22:
  - The owner granted `review-agent` on `<state_dir>/workspaces` for
    30 days and made the Claude environment "Review Agent" on that folder.
  - A smoke step in a scratch workspace created desktop session `26de245f`.
    It answered with schema-valid JSON in 80 s.
  - A second step continued the same session in about 5 s and left the
    file unchanged.
  - The build was installed and `codesign --verify --deep --strict`
    passed. `[desktop]` was turned on with `min_allowance_usd = 3`.
- Pending: a fallback inside a real round, once the month's budget drops
  below $3.

## Amendment, 2026-12-23: a busy window and long prompts

The first real rounds on the desktop all failed before anything was sent.
Two causes:

- Muster refuses to create or send while the Claude window holds a draft or a
  dialog, and the step failed at once. A refusal that says nothing was sent is
  now repeated every `busy_retry_s` (60 s) for up to `busy_wait_s` (30 min).
  Every other answer still fails the step, because repeating an unknown
  outcome could start a turn twice.
- A full review prompt did not read back from the composer as written. Muster
  submitted nothing and left the text there, and that draft then blocked every
  later session. The instructions now go into a file under the task's
  `.review-logs/desktop/`, and the message only names it.

Someone has to clear a draft that is already in the window: Review Agent
cannot, and Muster does not remove its own text after a failed echo.

## Amendment, 2026-12-23: the task on the desktop, the checks on the SDK

- The owner wants a task's own session on the desktop, not only when money
  runs out. `[desktop] always = true` does that for every step except the
  checks of single findings. Each check needs a fresh session that has not
  seen the review, and on the desktop that filled the session list.
- The gateway's own spend cap can be reached while the balance still shows
  money. Its "spend cap reached" refusal now moves the step to the desktop,
  as an SDK cap already did. Other API errors still fail the step.

## Amendment, 2026-12-23: a desktop turn is copied back in full

Only the final message of a desktop turn came back, so its tool calls, opened
files and tokens were unknown, and a round on the desktop had no catch-up turn
(ADR 0545).

- `desktop_transcript.py` follows the session's own record under
  `[desktop] transcripts` while the turn runs. It returns the same things as
  the Agent SDK runner, so the rest of the engine does not care which of the
  two ran a step.
- Tokens are recorded per model and never count against the budget.
- The format is Claude Code's own and may change. Unknown lines are skipped,
  and a missing record only makes the coverage unknown.
- Rejected: a virtual model provider that answers the Agent SDK's API calls
  from a desktop session. The session runs its own tools, so the SDK would
  still see only the final answer; the SDK repeats failed calls, which could
  start a session twice; and an app sign-in would serve as an API.
- Review Agent's own tools and its folder guard are still missing on the
  desktop. A copy cannot add them.
- Verified on the records of six finished desktop rounds: calls, text and
  tokens were read from all six. In the five full-PR rounds, every changed
  file (4 to 29 per PR) was found opened. The sixth reviewed only new commits
  and was not compared.
