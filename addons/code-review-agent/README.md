# review-agent

Decisions: [ADR 0024](../../docs/adr/0024-add-ons.md).

An event-driven code review agent built on the
[Claude Agent SDK](https://code.claude.com/docs/en/agent-sdk/overview), kept
as an addon beside Muster ([ADR 0024](../../docs/adr/0024-add-ons.md)).
It does not depend on any Muster crate.

- **Event-driven**: an external CLI, CI job, git hook or webhook relay calls
  `review-agent emit <event>`; events are queued in SQLite and handled at once
  or by a worker.
- **Multi-round**: each PR (or requirement) keeps its findings across rounds.
  Later rounds review the commits added since the last round, re-check every
  open finding, read new comments, and never repeat a finding a person
  dismissed. The agent session is resumed across rounds.
- **Cross-project**: one requirement can link PRs in several repositories.
  They are checked out side by side and reviewed together, with a subagent
  dedicated to the contracts between them.
- **Simulated environment**: builds, tests and ad-hoc commands run in
  disposable Docker containers without network, and several projects can be
  brought up together with Docker Compose for integration tests. Without
  Docker, the `local` backend builds in the PR checkouts on your machine.
- **Chat-driven**: `--format im` prints short chat-ready text, and a
  `[notify]` command pushes results that nobody is waiting for (queued,
  deferred) back to the chat that asked.
- **Memory**: conventions, known false positives, recurring pitfalls and
  cross-project contracts are kept per project and fed into later reviews.
- **Monthly credit budget**: spending is tracked per billing cycle and capped
  per round, so the agent fits inside a plan's monthly API credits.

## Using a Claude plan's monthly credits

Max, Ultra and Team plans include monthly API credits
([support article](https://support.claude.com/en/articles/17154008-monthly-api-credits-for-max-ultra-and-team-plans)).
They cover the Agent SDK when it runs with an **API key from the Claude Console
organization linked to the plan**. To use them:

1. On claude.ai, link a Console organization to your plan (Max/Ultra:
   Settings → Billing; Team: Organization settings → Billing). Only one
   organization can be linked and you cannot change it yourself.
2. Create an API key in that Console organization and export it, for example
   as `REVIEW_AGENT_ANTHROPIC_API_KEY`.
3. Keep `auth.mode = "api_key"` and set `budget.monthly_usd` a little below
   your plan's credit and `cycle_anchor_day` to its renewal day.

The credits are spent before purchased credits; when they run out, further
use is billed to purchased credits if you have any. Pro and Enterprise plans
have no monthly API credits. Amounts and eligibility are set by Anthropic and
can change: check the support article.

`auth.mode = "subscription"` instead uses your signed-in plan (`claude login`,
or a token from `claude setup-token` in `CLAUDE_CODE_OAUTH_TOKEN`), and runs
count against the plan's usage limits
([Agent SDK with your plan](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan)).
This is for your own use only: Anthropic does not allow offering claude.ai
login to other people's products built on the SDK.

Each mode removes the other mode's credentials from the environment before
the SDK starts, so an `ANTHROPIC_API_KEY` left in your shell cannot silently
bill the API while you meant to use the plan, or the reverse.

The budget uses the SDK's own cost estimate (`total_cost_usd`), which is not
an invoice. A round is capped with `max_budget_usd`, can overshoot it by its
last turn, and is not started when less than `min_round_usd` remains. Events
that hit the monthly limit are deferred to the next cycle.

## Install

```sh
cd addons/code-review-agent
python3 -m venv .venv && . .venv/bin/activate
pip install -e '.[test]'
cp examples/review-agent.toml review-agent.toml   # then edit projects and budget
export REVIEW_AGENT_ANTHROPIC_API_KEY=...          # key from the linked Console org
```

Requires Python 3.11+ and git; Docker for the isolated sandbox, or the
`local` backend without it. The SDK package bundles the Claude Code binary
it drives. On your own computer without Docker, start from
`examples/personal.toml` instead (next section).

## Running on your own computer from a chat

`examples/personal.toml` is set up for a machine without Docker that an IM
bot drives:

1. **Key**: keep `auth.mode = "api_key"` (the plan's monthly API credits)
   and store the key once in the macOS Keychain:
   `security add-generic-password -s review-agent -a "$USER" -w`. With
   `auth.api_key_command` set, the agent reads it from there when
   `api_key_env` is unset, so the key is in no shell profile or plist.
2. **Config**: copy the example to `~/.review-agent/review-agent.toml` and
   edit the projects. `sandbox.backend = "local"` builds and tests in the PR
   checkouts as you: review only repositories whose authors you trust.
3. **Worker**: run `review-agent worker` in the background so queued and
   deferred events are handled: `examples/service/` has a launchd agent for
   macOS and a systemd user unit for Linux.
4. **Bot**: have the bot call `review-agent --format im emit ...` (or set
   `REVIEW_AGENT_FORMAT=im`) and post what it prints. Put the chat's id in
   the payload as `reply_to`.
5. **Push**: set `notify.command` to a program that sends a message to your
   IM (`examples/notify/im-send.sh` posts it to an HTTP endpoint). After the
   worker handles an event, the agent runs it with the message on stdin.

The bot can wait or not:

```sh
# Wait for the round (minutes); stdout is the chat message.
review-agent --format im emit pr.opened --payload \
  '{"project": "api", "pr": 42, "head_sha": "...", "reply_to": "chat-1234"}'

# Answer at once; the worker reviews it and pushes the result to chat-1234.
review-agent --format im emit pr.opened --no-wait --payload '{...same...}'
#   📥 Queued as event 17 (api#42). The result will be sent here when it is done.
```

A finished round reads like this in the chat:

```text
❌ Request changes · pr:api#42 round 2
1 new · 2 open · 3 resolved · $1.84
The retry loop now holds the lock across the network call; ...
• blocker F-3fa9c1d2 Lock held across await (api/src/sync.rs:88) (new)
• major F-91b0e7aa Retry count not reset on success (api/src/sync.rs:120)
Report: ~/.review-agent/reports/pr-api-42/round-2.md
```

`findings`, `status`, `budget` and `retry` also print chat text with
`--format im`; `memory` and `sandbox-check` stay JSON.

The notify command is an argv list, not a shell line. It gets:

- on stdin, the chat text (`format = "im"`), or the outcome as JSON with a
  `text` field (`format = "json"`);
- `REVIEW_AGENT_REPLY_TO` (the event's `reply_to`, else
  `notify.default_reply_to`), `REVIEW_AGENT_KIND` (`round`, `done`,
  `skipped`, `deferred`, `failed`), `REVIEW_AGENT_STATUS`,
  `REVIEW_AGENT_EVENT_ID`, `REVIEW_AGENT_REVIEW`, `REVIEW_AGENT_ROUND`,
  `REVIEW_AGENT_VERDICT` and `REVIEW_AGENT_REPORT` in its environment, but
  not the Claude API key or OAuth token;
- `{reply_to}` in any argument replaced by the same value.

`notify.on` chooses what is pushed (default: finished rounds, failures and
budget deferrals; a round waiting a few minutes for another worker is not
pushed). Results of an `emit` that waited are not pushed, since the bot
already has them, unless `notify.foreground = true`. A failed push is logged
to stderr and does not fail the event.

## Events

```sh
review-agent emit <type> --payload '<json>' | --payload @event.json | < event.json
    [--delivery-id <id>]   # idempotency key, e.g. the webhook delivery id
    [--no-wait]            # only queue; a `review-agent worker` handles it
```

| Type | Payload | What happens |
|---|---|---|
| `pr.opened`, `pr.synchronize`, `pr.reopened` | `project`, `pr`, `head_sha`, optional `base_ref`, `head_ref`, `title`, `body`, `author`, `requirement` | Runs a round. A synchronize with no new commits is skipped; an older queued event for the same PR is superseded by a newer one. |
| `pr.comment` | `project`, `pr`, `body`, optional `author` | Stores the comment for the next round. A comment containing `/review` (configurable) starts a round now. |
| `review.feedback` | `finding`, `verdict` (`false_positive`, `wont_fix`, `acknowledged`, `resolved`, `open`), optional `note`, `author` | Updates the finding. Dismissals become project memory and are never raised again. No model call. |
| `requirement.link` | `requirement`, optional `title`, `description`, `prs: [{project, pr, head_sha?, base_ref?}]` | Groups PRs across projects. Their reviews and open findings move into `req:<requirement>`. |
| `requirement.review` | `requirement` | Runs a round over every open PR of the requirement. |
| `review.run` | `project` + `pr`, or `requirement` | Runs a round on demand. |
| `pr.closed` | `project`, `pr`, optional `merged` | Closes the review when no PR is left open; major findings fixed during a merged review become pattern memories. |

Exit codes: `0` done or skipped, `1` failed, `2` usage or configuration
error, `3` deferred (budget exhausted, or another worker holds the review).
Output is the outcome as JSON, including the round's verdict and report path.

Example from a CI job on a GitHub pull request:

```sh
review-agent emit pr.synchronize --delivery-id "$GITHUB_RUN_ID" --payload "$(jq -n \
  --arg sha "$PR_HEAD_SHA" --argjson pr "$PR_NUMBER" --arg title "$PR_TITLE" \
  '{project: "api", pr: $pr, head_sha: $sha, base_ref: "main", title: $title}')"
```

Other commands: `worker [--once]`, `status [<review>]`, `findings <review> [--all]`,
`events`, `retry <event>`, `budget`, `memory list|search|add|approve|archive`,
and `sandbox-check <project> --ref <commit>` to try a project's sandbox steps
without the model.

## How a round works

1. The review key is `pr:<project>#<n>`, or `req:<id>` for linked PRs.
   A lease keeps two workers off the same review.
2. Each PR head is fetched into a bare mirror (`<state>/mirrors`) and checked
   out as a detached worktree in `<state>/workspaces/<review>/<project>`. The
   directory is reused across rounds, which keeps the agent session's working
   directory stable and incremental build outputs warm.
3. The prompt is rebuilt from the database: scope (first round, incremental
   since the last reviewed head, or a full re-review after a force push), open
   findings to re-check, dismissed findings, comments since the last round,
   and relevant memories. PR text, comments and agent-written memories are
   wrapped as untrusted data.
4. The lead agent (Opus 5.5 by default, adaptive thinking, `effort = "high"`)
   reads the code and delegates to three subagents where useful:
   `project-reviewer` (deep pass over one project), `build-verifier` (sandbox
   builds and tests) and `cross-project-analyst` (contracts between
   projects). It answers with a JSON schema-checked result.
5. The result is reconciled: previous findings become resolved or stay open,
   new findings are matched to existing ones by id or fingerprint, repeats of
   dismissed findings are dropped, and memory suggestions are saved. The cost
   goes into the credit ledger and a Markdown/JSON report is written to
   `<state>/reports/<review>/round-<n>.md`; with `publish = ["file", "github"]`
   it is also posted to each PR with `gh`.

Every round keeps its prompt, tool-call transcript, CLI stderr and sandbox
logs in `<state>/workspaces/<review>/.review-logs/round-<n>/`.

## Sandbox

`sandbox.backend = "docker"` runs each command in a fresh container with the
project's worktree at `/workspace`: `--network none` (setup commands, which
fetch dependencies, get `setup_network`), CPU, memory and PID limits, all
capabilities dropped, `no-new-privileges`, and your uid so build outputs stay
removable. A project uses `image`, or a `dockerfile` that is built once per
content hash. `cache_volumes` keep package caches between rounds.

An `[integrations.<name>]` profile runs a Docker Compose file with
`REVIEW_WS_<PROJECT>` pointing at each worktree, and reports the exit code of
its test service. See `examples/integration/docker-compose.yml`.

`backend = "local"` runs commands on the host, in the PR's checkout, for a
machine without Docker. It is only for trusted repositories: PR code (build
scripts, tests, install hooks) then runs as you, with your files and
network. Two things are still kept from it:

- Commands get only a short list of variables from the agent's environment
  (`PATH`, `HOME`, locale, toolchain homes such as `CARGO_HOME` or
  `JAVA_HOME`, proxies), plus the project's `env` and `CI=1`. The Claude API
  key and OAuth token are never passed; add other names with
  `sandbox.env_passthrough`.
- `sandbox_exec`, which runs commands the model chooses, is off unless
  `allow_exec = true`. Configured steps still run.

Integration profiles need Docker Compose, so they require
`backend = "docker"`.

Setup commands run the PR's own dependency manifests with network access
(`setup_network`), and package managers can run install scripts from them.
Prefer commands that skip scripts (`npm ci --ignore-scripts`,
`cargo fetch --locked`), or set `setup_network = "none"` and bake
dependencies into the image.

## Memory

| Kind | Typical source |
|---|---|
| `convention` | People (`review-agent memory add ... --project api`) |
| `false_positive` | A `review.feedback` dismissal |
| `pattern` | Major findings fixed during a merged review |
| `hotspot`, `note` | Agent suggestions |
| `contract` | Cross-project contracts found while reviewing a requirement |
| `decision` | People |

Memories are searched with SQLite FTS5 and ranked by relevance, confidence
and use. People's memories for the projects in scope are always injected;
the agent can search the rest with `memory_search`. Because the agent reads
untrusted PR content, its own suggestions stay `pending` until approved with
`review-agent memory approve <id>` (`memory.agent_writes = "auto"` skips
this; `"off"` disables agent memories).

## Security model

The PR under review is untrusted input, so the agent is locked down:

- `setting_sources=[]`: no `.claude/` settings, hooks, skills or CLAUDE.md
  from the checked-out PRs (or your user settings) are loaded.
- `permission_mode="dontAsk"` with an allow list: Read, Grep, Glob, the
  three review subagents and the review's own tools. Bash, file edits, web
  access and other built-in tools are removed, and the built-in
  general-purpose subagents are disabled.
- A `PreToolUse` hook keeps file reads inside the review workspace, for the
  subagents too.
- Code runs only through the sandbox tools; subagents cannot start
  subagents; each round has a cost cap. With the `local` backend that code is
  not isolated from your machine (see Sandbox).
- Agent-written memories need approval by default, and GitHub posting is
  opt-in.

## Tests

```sh
pip install -e '.[test]' && pytest
```

The suite drives complete flows with a scripted agent against real git
repositories, SQLite and the local sandbox: multi-round reviews, feedback and
suppression, requirement linking across two projects, budget deferral,
superseded events, the CLI, chat output and IM pushes, and the local
sandbox's environment. It checks the SDK options and the path guard
but makes no model calls. The Docker backend is covered by its command line
only.
