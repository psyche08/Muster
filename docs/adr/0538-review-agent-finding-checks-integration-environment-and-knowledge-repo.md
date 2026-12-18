# ADR 0538: Review agent checks findings by reproducing them, in an integration environment, with a knowledge repository

- Date: 2026-12-17
- Status: Accepted; source and tests verified, live model and Docker runs pending
- Related: [0507](0507-code-review-agent-addon.md), [0537](0537-review-agent-two-reviewers-sessions-knowledge-and-app.md) (extended), [0539](0539-review-agent-native-macos-app.md)

## Context

ADR 0537 listed other architectures for the review agent. The owner chose
two of them and added a third requirement:

- generate, then verify: check each finding on its own before it is
  published;
- keep the knowledge base in a git repository, so that changes to knowledge
  go through pull request review;
- an integration test environment in which problems are reproduced by
  actually running them.

What existed: the panel's reviewers verify their own candidates in the same
pass, and with two engines the other engine challenges them by reading.
Integration profiles (ADR 0507) only run a compose file to its test
service's exit code and tear it down, so a reviewer cannot send its own
request to the running services. Memories live in SQLite; agent suggestions
wait for `memory approve`, and people's CLI memories and feedback memories
take effect at once, seen by nobody else.

## Decision

- **Per-finding checks** (`verify.py`, `[verify]`). After the panel, each
  new finding of the PR under review with a severity in `verify.severities`
  (blocker and major) gets its own turn, most severe first, at most
  `verify.max_findings` (6). The turn is a fresh Claude session (no resume)
  with a verifier system prompt and only the finding, wrapped as untrusted
  data, so it does not inherit the reviewer's reasoning. It reads the code
  and, for a claim about behavior, reproduces it with `sandbox_exec`,
  `sandbox_run` or `integration_exec`; it answers `confirmed`, `refuted` or
  `unverified` with evidence and the reproduction (commands and output).
  Refuted findings are dropped and listed under "Dropped after checking"
  (`refuted_by: verification`); the others keep a `verification` note
  (new findings column), shown in the report and the app. `verify.share`
  (0.35) of the round's budget is kept back from the panel; the checks
  share what the panel left, and a check below $0.15 is skipped and marked
  unverified. The checkouts are reset (`checkout --force`, `clean -ffd`)
  before each check. A finding that repeats an open or dismissed one is not
  checked again, and a later round keeps the earlier note. Each check is a
  separate ledger entry; the round's cost includes them.
- **Integration environment.** An integration profile may name a
  `probe_service`. With `sandbox_exec` allowed, the tools
  `integration_exec(profile, command)` and `integration_logs(profile,
  service, tail)` start the profile under its own compose project
  (`<round project>-env`) with `up --build --detach --wait --scale
  <test_service>=0` on first use, run the command with `exec -T
  <probe_service> sh -lc`, and read `logs --tail`. The environment is shared
  by the round's reviewers and checks and is stopped with `down -v
  --remove-orphans` when the round or an operator answer ends, also on
  failure. Answers to operator messages get the profiles too. The example
  compose file puts every service on an `internal` network and adds a probe
  service with `curl` and `psql`. `integration_run` is unchanged.
- **Knowledge repository** (`knowledge_repo.py`, `knowledge.repo`, `branch`,
  `github`, `sync_interval_min`, `auto_propose`). The repository holds
  `memory/_global.md`, `memory/<project>.md` and
  `memory/requirements/<id>.md`, each with a section per memory kind and one
  list item per memory; items of a requirement file can be scoped with
  `[project]`. Files of projects this agent does not review are ignored.
  - Sync (before an event when due, `knowledge sync`, or the app): fetch the
    base branch and adopt its items as active memories with the new source
    `repo` (an equal local memory becomes that memory); `repo` memories
    whose line is gone are archived.
  - Propose (after each `done` event with `auto_propose`, `knowledge
    propose`, or the app): active and pending memories that are not `repo`
    and not proposed yet are appended to their files on one open proposal
    branch `review-agent/knowledge-<time>`, committed as `review-agent` and
    pushed; with `github` set, `gh api` opens one pull request listing each
    memory, its source and whether an agent wrote it. Proposed memories
    record the branch (new `proposal` column).
  - Closing: a proposal is finished when its PR is closed (with `github`) or
    its branch is deleted (without). Its state is read before the fetch, so
    a merge that lands in between is not mistaken for a rejection; after
    importing, its memories that did not become `repo` memories are
    archived.
  - Git and `gh` run in worker threads under a file lock shared with CLI
    commands; the database is used on the caller's thread. Failures are
    recorded (`knowledge status`, the app's Memory page) and never fail an
    event. A small `meta` table keeps the last sync, the open proposal and
    the last error.

## Alternatives

- **Verifying in the reviewer's own session** (ask it to double-check). The
  session that wrote a finding tends to confirm it; a fresh session that
  sees only the claim does not.
- **Verifying every finding, or with Codex too.** Minor findings and nits
  rarely justify a session each, and most are about readability, which
  cannot be run. Codex's sandbox is read-only, while the point of a check is
  to run code; it already challenges Claude's findings in the panel.
- **A fresh environment per command or per check.** Stronger isolation
  between checks, but a compose stack takes minutes to build and start; one
  environment per round, reset worktrees and `down -v` at the end are the
  trade-off. A check that corrupts the shared database can still affect a
  later check in the same round.
- **Exec into any service.** Running commands inside the API container
  would let a reviewer read its secrets and modify it; a separate probe
  service sees what a client sees.
- **Knowledge as Markdown with front matter or one file per memory.** One
  list item per line keeps diffs and reviews readable, and a section per
  kind matches how people write such documents. Metadata (confidence, hits)
  stays in SQLite.
- **Editing the repository's base branch directly.** That skips the review
  that is the point of the repository.
- **Treating repository lines removed after a merge as rejections only on
  explicit marks.** The repository is the reviewed source; a line that is
  not there is not knowledge.

## Consequences

- A round with severe findings costs more and takes longer: up to
  `max_findings` extra sessions, bounded by the kept-back share.
- With a knowledge repository, people's CLI memories and feedback memories
  stay active locally but are archived if the proposal is closed without
  them: the repository decides.
- An integration environment runs PR code with the network the compose file
  gives it, and the probe service runs commands the model chooses; the
  operator's compose file must keep it internal and use test credentials.
  A timed-out `exec` leaves its process in the container until `down`.
- `integration_exec` needs Docker Compose 2.1 or later (`up --wait`).
- The agent needs push access to the knowledge repository, and `gh`
  credentials to open its pull requests.

## Verification

- Source and tests: `ruff check src tests packaging` clean; `pytest` passes
  76 tests on Python 3.11 and 3.13, including:
  - checks: severity order, budget per check, fresh sessions with the
    verify schema, refuted findings dropped and reported, confirmed and
    unverified notes stored and rendered, checkouts reset between checks,
    known findings not checked again, failed and unaffordable checks;
  - the integration environment against a stand-in `docker` binary: one
    `up` per round with the worktree variables, `exec` in the probe
    service, `logs` with service-name validation, `down` after the round,
    nothing run when `up` fails, tools withheld without exec or a probe
    service, and the config check;
  - the knowledge repository against a local upstream repository with `gh`
    stubbed: parsing, import and archiving, adoption of equal memories,
    proposals (branch, files, one PR, later additions to it), a closed PR
    with lines left out, a deleted branch without GitHub, proposals after
    feedback in a real round, unreachable repositories, and the CLI.
- Not run here: model calls, Docker Compose against real services, and
  `gh` against GitHub.
