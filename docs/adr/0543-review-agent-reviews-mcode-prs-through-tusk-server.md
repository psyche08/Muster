# ADR 0543: Review agent reviews MCode PRs through Tusk Server

- Date: 2026-12-18
- Status: Accepted; reviews of MCode PRs (fetch, post, resolve, approve) implemented and tested with a fake `tusk-mcode`; a live MCode PR pending; replies to comments and fixes on the owner's PRs are later steps
- Related: [0537](0537-review-agent-two-reviewers-sessions-knowledge-and-app.md) (two reviewers, sessions, knowledge), [0542](0542-review-agent-through-a-model-gateway-in-homes-of-its-own.md) (the model gateway)

## Context

The owner's company hosts code on MCode. Tusk Server, the owner's own
service on the M4mini, watches MCode's notices and runs trigger rules. Three
rules handled PRs:

- **pr-review.** It reviews a PR when it is opened or its source branch is
  updated. It posts line comments (待解决问题) tagged 【AI 审查·阻塞】,
  【AI 审查·建议】 or 【AI 审查·文档】, at most ten. It resolves the AI's own
  comments once they are fixed. On someone else's PR with no blocking
  problem, it comments 通过 and approves. The full result is sent to the
  owner as a direct message.
- **pr-reply.** It answers comment threads.
- **pr-fix.** It fixes the problems that the AI review raised on the owner's
  own PRs.

Each rule started a Codex or Claude Code session with a long prompt. That
prompt carried all the steps: fetching, checking the PR's state, the
`tusk-mcode` calls and their exit codes. The sessions ran through CatBoss.
On 2026-12-18 the OpenAI credit behind them ran out, so the three rules were
paused (`live: false`).

The owner decided that the review agent replaces them. It already has the
things these rules lacked:

- two reviewers that check each other's findings;
- one session per PR that later rounds resume;
- findings reconciled across rounds;
- a credit budget;
- signed, gateway-only operation (ADR 0542).

This ADR covers the first step, pr-review. Tusk Server gets a matching
runner in its own repository. It hands the agent an event and delivers the
agent's result.

## Decision

**MCode projects are made from the repository name.**

- An event names an MCode repository instead of a configured project:
  `{"project": "mcode", "repo": "<project>/<repo>", "pr": N, "head_sha": ...}`.
- `[mcode] repos` is a list of glob patterns, such as `"*/*"` or `"sec/*"`.
  A repository that matches gets a project named `mc-<project>-<repo>` the
  first time it is seen.
  - Long names are cut and end in a hash, so they fit the 40-character
    project name.
- The project's settings:
  - it is cloned from `mcode.git_url`;
  - PR heads are fetched from `refs/pull-requests/<N>/from`, through a new
    per-project `pr_ref`;
  - its reviews are written in `mcode.language` (simplified Chinese), through
    a new per-project `language`;
  - its review notes ask for documentation findings.
- The mapping from project name to repository is stored in the database's
  meta table. A worker that started before the repository was first seen
  therefore knows the project too.
- A repository that does not match is refused when the event is emitted.
- The corporate git host is not a default. It is written in the operator's
  configuration, which keeps it out of this public repository.

**MCode supplies the PR.**

- Before a round, `tusk-mcode view` supplies the PR's title, description,
  author, target branch and head.
  - A PR that is no longer open is recorded as merged or closed and skipped.
  - A PR whose head moved past the event's `head_sha` is skipped; a later
    notice reviews the newer head.
- People's new comments from `tusk-mcode list` are stored as PR comments, so
  that reviewers see them. The AI's own comments and the owner's are left
  out.
- A new finding category, `docs`, holds what the PR's ADRs or design
  documents leave out. On 2026-12-21 the owner dropped this requirement:
  MCode rounds no longer ask for ADRs or design documents, and a missing
  one is not a finding. The category stays for documentation bugs.

**An `mcode` publisher posts through `tusk-mcode`.** It runs after the
report is written, and only on a PR that is still open at the reviewed head.

- **Line comments.** New findings of `min_severity` (default minor) and
  above that have a line go to `post` in one call. They are sent blockers
  first, at most `max_comments` (default 10).
  - Each text starts with 【AI 审查·阻塞】 (blocker or major), 【AI 审查·建议】
    or 【AI 审查·文档】 and carries the whole finding: title, detail and
    suggestion. Until 2026-12-21 texts were clipped at 400 characters, which
    cut the reason and the fix off long findings.
  - `post` checks the PR's state, its head and each line against MCode's
    diff, and drops comments the PR already has.
  - The comment id that comes back is stored per finding.
  - Nits stay in the report.
- **Documentation findings without a line** become one general comment.
- **Resolving.** When a later round finds a posted finding fixed, its
  comment is resolved.
- **Approving.** The agent comments 通过 and then approves when all of these
  hold:
  - someone else wrote the PR;
  - the owner is one of its reviewers;
  - the PR is open, not a draft, and still at the reviewed head;
  - no blocker or major finding is open;
  - the verdict is not request changes.

  It never withdraws an approval and never rejects a PR.
- **No retries.** No call is retried, and none falls back to another way of
  posting. What happened goes into `details.published.mcode`. With
  `--format im` it also goes into a `MCode:` line of the result, which
  Tusk Server delivers to the owner.
- **Tusk Server passes notices on as they are.** `review-agent mcode-notice`
  reads the notice text on standard input and works out the event itself:
  the PR link gives the repository and number, a created PR is `pr.opened`,
  and an updated source branch is `pr.synchronize` with the `[新commit]` as
  its head. Tusk Server's re-sent notices count too. Any other notice is
  skipped with exit 0. Tusk Server passes `--delivery-id tusk-run-<run>`, so
  a run started twice queues one event. Tusk Server's side is its own
  ADR 0029 (`runner: review-agent`).
- **Comment threads (pr-reply).** On 2026-12-21 the owner chose to give the
  agent pr-reply's work instead of keeping the old rule on another model.
  - A notice about a comment becomes a `pr.thread` event, with the comment
    from the link's `commentId`. The notice can be a reply, a comment on a
    PR, or an issue created or updated.
  - The agent reads the whole thread with `tusk-mcode list --comment`. It
    skips its own comments, threads with nothing new since it last handled
    them, and deleted comments.
  - The PR's Claude session checks the others' words against the code at
    the PR's head.
  - In a thread the owner started, the agent may act. When the others are
    right, it resolves an open issue (`tusk-mcode resolve`) and marks the
    finding resolved. Otherwise it replies in the thread (`tusk-mcode
    reply`) with the lines that settle it.
  - In other threads it posts nothing.
  - The assessment goes to the owner either way.
  - Changing code and pushing for a comment, which the old rule did on the
    owner's PRs, is left out. That is pr-fix's work.
- **Fixing the AI review's issues (pr-fix).** Also on 2026-12-21 the owner
  moved pr-fix to the agent. They chose a checkout of its own for the fix,
  with the engine pushing.
  - Tusk Server's summary notice of the issues on the owner's PR becomes a
    `pr.fix` event, with the issues' `commentId`s.
  - Only the owner's own open PR is fixed. Issues that are deleted, no
    longer open, or already handled at the same head are skipped.
  - The review turns stay read-only. A fix turn gets Edit and Write, kept by
    the path guard inside a separate fix checkout and out of `.git`. It may
    also run commands there to test (`mcode.fix_exec`). This is the only
    place the agent writes code.
  - The engine commits when the tests passed or could not run, after
    checking that the PR is still open at the same head. It then pushes to
    the source branch without force. The model never commits or pushes.
  - Nothing is posted on the PR. The push starts the next round, which
    resolves what it finds fixed.

## Alternatives

- **Keep the Tusk rules and switch their model to Claude.** This would be
  the smallest change. But the rules would stay one-shot sessions. They
  would have no second reviewer, no findings carried across rounds and no
  budget, and every step would stay in a prompt that the model may misread.
- **Let the model call `tusk-mcode` as a tool.** This is closer to the old
  rules. But it hands a session that reads untrusted PR code the power to
  post, resolve and approve as the owner. Here the model only produces
  findings, and fixed code decides what is posted.
- **Configure each MCode repository as a project.** The owner reviews PRs
  in many repositories and is added to new ones without notice. Every new
  one would need a configuration change before its first review.
- **Talk to MCode's API directly.** `tusk-mcode` already holds the
  owner's sign-in. It also carries the checks that keep posting safe: the
  PR's state, the head, lines in the diff, duplicates, and a canary that
  confirms the first comment landed. Copying those checks would mean
  keeping two implementations in step.

## Consequences

- Reviewing MCode needs Tusk Server on the same computer: its `tusk-mcode`
  and its sign-in. Without it, `view` fails and the event fails.
- A PR's first round clones the whole repository over ssh into
  `<state>/mirrors`. Large repositories cost disk on the state volume.
- MCode reviews spend from the same monthly credit budget as other reviews.
  The old rules ran on almost every notice. If the budget runs out, events
  are deferred to the next cycle.
- A fix pushes to the owner's branch as the owner, with the commands of
  its tests run on this computer as the owner. The rule only acts on the
  owner's own PRs, whose code is theirs, and the push is never forced. A
  wrong fix is undone like any commit, and the next round reviews it.
- A comment by a person that holds on the owner's PR is still only
  reported: pr-fix acts on the AI review's issues only.

## Verification

- `tests/test_mcode.py` uses a fake `tusk-mcode`, which answers from a JSON
  file and logs every call, and a local repository with MCode's PR ref
  layout. It covers:
  - project names;
  - the configuration checks;
  - refusal of unlisted repositories;
  - PR data taken from `view`;
  - people's comments in the prompt;
  - posting, with tags, the severity floor and the docs comment;
  - resolving and approving in a second round, and no approval while a
    blocker is open;
  - skipping a stale head and a merged PR;
  - a worker that did not know the project yet;
  - no approval on the owner's own PR;
  - reading created, updated and re-sent notices, and skipping others,
    directly and through `mcode-notice`.
- The engine suite passes, except
  `test_shell_mode_reports_ready_and_ends_with_its_app`. That test reads
  `/proc` and fails on macOS without this change too.
- Thread tests cover:
  - reading every kind of comment notice;
  - resolving the owner's thread when the others are right, then skipping
    the same notice;
  - replying when they are wrong;
  - only reporting on a thread the owner did not start;
  - skipping the agent's own comment and a deleted one.
- Live, 2026-12-21, through Tusk Server's runner:
  - Four new PRs were reviewed. The first rounds failed on a Codex answer
    off the schema (see ADR 0542). After the fix, the rounds were rerun:
    one requested changes, two were approved with minor findings, and one
    PR had been declined meanwhile.
  - On one PR, two findings whose lines were outside the diff were skipped
    by `tusk-mcode post`. They were posted by hand as one general comment.
    Such findings now go into that comment.
- Fix tests cover reading the notice, fixing and pushing on the owner's
  PR then skipping the same issue at that head, leaving the branch alone
  when tests fail, and skipping someone else's PR. A kit test keeps Edit and
  Write inside the fix checkout and out of `.git`.
- On 2026-12-21 the ledger showed $99.76 for the month and deferred every
  event, while Anthropic's own usage was about $21. Each resumed Claude
  turn had been charged with the whole session's cost so far: Claude Code
  restores that total on resume. A thread check on a long PR session was
  charged about $2.30 for a turn of a few cents. The runner now charges
  only the difference from the session's last total. The month's rows
  were recomputed the same way, after a backup of the database, to $16.35.
- Live pr-reply, 2026-12-21: four threads on one PR were checked before
  the ledger stopped them. Two that held were plain comments, not issues,
  so they could not be resolved and nothing was posted, as designed.
- Not verified yet: a reply or resolve on a live thread, and pr-fix on a
  live PR.
