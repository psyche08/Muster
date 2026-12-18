# ADR 0507: An event-driven code review agent as an addon

- Date: 2026-12-16
- Status: Accepted; requirement reviews amended by [0537](0537-review-agent-two-reviewers-sessions-knowledge-and-app.md) (one session per PR); source and tests verified, live model runs and the Docker backend not yet run
- Related: [0105](0105-l4forwarder-addon.md) (addon precedent), [NATIVE_CLI](../NATIVE_CLI.md)

## Context

The owner asked for a code review agent built on the Claude Agent SDK, kept
as a submodule of Muster (an addon directory in this repository, chosen over
a separate repository or a Rust crate). It must:

- be triggered by events from an external CLI and then run;
- review a PR over several rounds;
- build and analyse the code in a complete simulated environment;
- review one requirement that spans several projects as a whole;
- keep a memory between reviews;
- run within the monthly allowance that comes with a Claude plan.

Two facts shape the design. The Agent SDK exists only for Python and
TypeScript, so this cannot live in Shared Rust. And since 2026-10-07, Max,
Ultra and Team plans include monthly API credits that cover the Agent SDK
when it runs with an API key from the Claude Console organization linked to
the plan; signed-in plan use of the SDK instead counts against the plan's
usage limits (support articles 17154008 and 15036540).

## Decision

Add `addons/code-review-agent/`, a Python package (`review_agent`, CLI
`review-agent`) with no dependency on Muster crates, beside
`addons/l4forwarder`.

- **Events.** `review-agent emit <type>` validates and queues an event in
  SQLite (idempotent by delivery id), then handles it in the same process,
  or leaves it to `review-agent worker` with `--no-wait`. Types: PR opened /
  synchronize / reopened / comment / closed, review feedback, requirement
  link and review, and a manual run. A newer queued event for the same PR
  supersedes an older one; a per-review lease keeps two workers apart.
- **Rounds.** A review is keyed `pr:<project>#<n>` or `req:<id>`. Each round
  fetches the PR heads into bare mirrors, checks them out as detached
  worktrees in one per-review directory reused across rounds, and works out
  the incremental range since the previous round's heads (a force push gives
  a full re-review). The database, not the agent session, is the source of
  truth: each prompt is rebuilt from open findings, dismissed findings,
  comments since the last round and memory. The SDK session is resumed as
  extra context and dropped if it cannot be resumed.
- **Findings.** The agent answers through a JSON-schema structured output.
  Results are reconciled by finding id and a fingerprint of project, file,
  category and normalized title. A finding dismissed by a person is never
  raised again under the same fingerprint.
- **Cross-project.** Linking PRs to a requirement moves their review and open
  findings into the requirement's review; any later event on one of them
  re-reviews the requirement with every project checked out side by side.
  A `cross-project-analyst` subagent checks the contracts between them.
- **Simulated environment.** Builds, tests and ad-hoc commands run in a fresh
  Docker container per command: no network (setup commands get their own
  network setting), resource limits, all capabilities dropped,
  no-new-privileges, the host uid, and named cache volumes. Integration
  profiles run Docker Compose across the projects' worktrees. A `local`
  backend exists for trusted repositories and tests.
- **Memory.** One SQLite table with FTS5 holds global, per-project and
  per-requirement memories (conventions, false positives, patterns,
  hotspots, contracts, decisions) from people, feedback and the agent.
  Agent-written memories stay pending until a person approves them by
  default, because the agent reads untrusted PR content.
- **Credits.** `auth.mode = "api_key"` uses the linked Console
  organization's key (monthly API credits first); `"subscription"` uses the
  signed-in plan. Each mode removes the other's credential variables before
  the SDK starts. A ledger sums the SDK's cost estimate per billing cycle,
  caps each round with `max_budget_usd`, and defers events to the next cycle
  when the allowance is spent.
- **Agent lockdown.** `setting_sources=[]`, `permission_mode="dontAsk"` with
  an allow list (Read, Grep, Glob, the three review subagents, the review's
  MCP tools), Bash, edits, web and other built-ins denied, built-in
  subagents disabled, subagents unable to spawn subagents, and a PreToolUse
  hook that keeps file access inside the review workspace. The review tools
  are loaded directly rather than behind tool search.
- **Defaults.** `claude-opus-5-5`, adaptive thinking, effort `high`.

## Alternatives

- **A Rust crate in the Muster workspace.** Fits the Shared Rust rule, but
  there is no Rust Agent SDK; it would reimplement the SDK over Claude
  Code's stream-json protocol. Rejected by the owner in favour of the SDK.
- **A separate repository as a git submodule.** Offered; the owner chose an
  in-repository directory.
- **TypeScript SDK.** Equivalent capability; Python matches the repository's
  existing tooling scripts and needs no build step.
- **Managed Agents.** Anthropic would host the loop and sandbox, but the
  owner asked for the Agent SDK, and the review needs project-specific
  Docker toolchains and Compose integration on the owner's machines.
- **Relying on SDK session resume for multi-round state.** Sessions can be
  cleaned up and grow without bound; rebuilding each prompt from the
  database keeps rounds reproducible.

## Consequences

- The addon is outside the Rust layering and the Muster core CI; it carries
  its own pytest suite, run by `.github/workflows/code-review-agent.yml`
  (ruff and pytest on Python 3.11 and 3.13, path-filtered like the
  l4forwarder workflow, and runnable on demand per ADR 0013). Muster's architecture rules do not apply to it, and nothing in
  Muster depends on it.
- The credit ledger is an estimate. The Console's billing is authoritative,
  so `monthly_usd` should sit below the plan's credit.
- Running PR code is confined to Docker; the `local` backend runs it with the
  operator's privileges and is documented as trusted-only.
- GitHub posting is opt-in and uses `gh`; other hosts receive only the local
  report until a publisher is added.
- Manual prerequisites: link a Console organization to the plan, create a
  key, install Docker, and write the project configuration.

## Verification

- Source and tests: `pytest` in `addons/code-review-agent` passes (26 tests):
  config validation, billing cycles and allowance, credential scrubbing,
  memory scope and search, fingerprints, the local sandbox (pass, failure,
  timeout), Docker command flags, the path guard, the SDK options, and full
  flows with a scripted agent against real git repositories: two rounds with
  incremental scope and resumed session, feedback suppression and learning,
  comment triggers, requirement linking across two projects with diff and
  sandbox tools, budget deferral to the next cycle, superseded events,
  failed rounds, and the CLI with exit codes. `ruff check` passes.
- SDK integration: with SDK 0.2.195 (Claude Code 2.1.348) in a clean
  environment against a local stub API that rejects every request (no model
  call, no cost), the CLI accepted the options; the session reported tools
  Read, Grep, Glob, StructuredOutput, Task and the six review MCP tools,
  only the three review subagents, `dontAsk` mode and `claude-opus-5-5`.
- Not run: a review with a real model (needs the owner's key and spends
  credits), the Docker and Compose backends (no Docker daemon in the
  development container), and GitHub posting.
