# review-agent

Decisions: [ADR 0024](../../docs/adr/0024-add-ons.md).

An event-driven code review agent built on the
[Claude Agent SDK](https://code.claude.com/docs/en/agent-sdk/overview), with
optional further reviewers on the
[Codex SDK](https://developers.openai.com/codex/sdk), kept as an addon beside
Muster ([ADR 0024](../../docs/adr/0024-add-ons.md)). It does not depend on any
Muster crate, and it is built and released as its own app: no Muster package
contains it.

- **Event-driven**: an external CLI, CI job, git hook or webhook relay calls
  `review-agent emit <event>`; events are queued in SQLite and handled at once
  or by a worker.
- **One session per PR**: every round on a PR, and every question you ask
  about it, continues the same agent session. Later rounds review the commits
  added since the last round, re-check every open finding, read new comments
  and your messages, and never repeat a finding a person dismissed. What the
  reviewers refuted is remembered too, so it is not found and refuted again.
- **Two reviewers**: with `engines = ["claude", "codex"]`, Claude and Codex
  review the same change in parallel, each challenges the other's findings
  against the code, refuted findings are dropped, and Claude merges the rest.
  Each finding says who found it and whether the other confirmed it.
- **Generate, then verify**: each new blocker or major finding is then
  checked on its own, in a fresh session that tries to reproduce it by
  running code. Findings the check refutes are dropped; the others are
  published with the evidence and the reproduction. Models of your choice can
  check every finding before that, and all of them debate the contested ones.
- **Quoted code**: every finding quotes the code it is about, and a script
  looks the quotes up in the commits. What cannot be found costs a finding
  severity, and a refutation its vote.
- **Outcomes**: Review Agent records what became of each finding, and
  `review-agent stats` gives the rates by model, severity and category.
- **Review kit**: both reviewers load the same skills, built on Anthropic's
  official code-review, code-simplifier and architecture guidance and
  OpenAI's Codex review rubric and security guide. Beyond bugs, they look at
  the design choice and its alternatives, over-engineering, fragmented or
  duplicated AI-written code, and comments written for the developers who
  maintain the code.
- **Cross-project**: a requirement links PRs in several repositories, and a
  project can name related projects. When one PR is reviewed, the others are
  checked out beside it as read-only context, with a subagent dedicated to
  the contracts between them; each PR keeps its own findings and session.
- **Knowledge base**: project memories, requirement knowledge (its PRs and
  decisions) and each PR's context (what it does, its design decision, the
  files it touches) are kept, fed into later reviews, and can be exported as
  Markdown. Curated knowledge can live in a git repository: reviews read it
  as trusted memory, and what they learn is proposed back as a pull request.
- **App**: on macOS, a native app (SwiftUI) shows each PR's session, live
  progress and findings, takes your messages, and keeps reviewing from the
  menu bar; elsewhere `review-agent app` serves the same in the browser. The
  app is built with its own Python runtime, so a machine needs nothing else
  installed.
- **Simulated environment**: builds, tests and ad-hoc commands run in
  disposable Docker containers without network, and several projects can be
  brought up together with Docker Compose, either to run integration tests
  or as an environment that stays up for the round, where reviewers send
  requests and read service logs to reproduce a problem. Without Docker, the
  `local` backend builds in the PR checkouts on your machine.
- **Chat-driven**: `--format im` prints short chat-ready text, and a
  `[notify]` command pushes results that nobody is waiting for (queued,
  deferred) back to the chat that asked.
- **Memory**: conventions, known false positives, recurring pitfalls and
  cross-project contracts are kept per project and fed into later reviews.
- **Monthly credit budget**: spending is tracked per billing cycle and capped
  per round, so the agent fits inside a plan's monthly API credits.
  `budget.per_round_usd = 0` removes the cap per round: a round may then
  use what is left of the month.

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

The ledger charges each Claude turn for what that turn cost. Claude Code
restores a session's cost when it is resumed, so the agent keeps each
session's last total (`review-agent-session-costs.json` in the Claude home)
and charges a resumed turn only the difference.

The ledger's figures are the SDK's own estimates. Anthropic's API has no
endpoint for an organization's credit balance. The Usage and Cost
Analytics API reports spend, not the balance, and needs an Admin API key,
which an individual Console account cannot create. With
`auth.mode = "gateway"` and a gateway that reads the balance (CatBoss's
`/v1/catboss/quotas` lists it as the `anthropic` entry of kind `balance`),
set `budget.source = "gateway"`. The ledger then counts what was spent as
`monthly_usd` minus that balance, plus what it recorded after the balance
was read, and falls back to its own estimates when the gateway gives no
reading. `review-agent budget` names the balance it used:

```text
💳 2026-12-01 → 2027-01-01: $72.81 of $200.00 used, $127.19 left (gateway); calibrated to the gateway's balance $127.19 at 2026-12-22 16:19 +0800
```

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

`auth.mode = "gateway"` sends both reviewers through a model gateway of your
own, for example CatBoss on this computer at `http://127.0.0.1:3425`, and
needs no Claude or OpenAI sign-in:

```toml
[auth]
mode = "gateway"
gateway_url = "http://127.0.0.1:3425"          # without /v1
# gateway_key_env = "REVIEW_AGENT_GATEWAY_KEY" # only if the gateway wants a key

[model]
name = "anthropic/claude-opus-5-5"             # the gateway's model ids

[codex]
model = "openai/gpt-6.3-astra"
```

Claude Code gets the gateway as `ANTHROPIC_BASE_URL` (the Anthropic
Messages API) with its nonessential traffic (telemetry, error reports,
update checks) turned off; Codex gets a model provider of its own for the
gateway's Responses API at `<gateway_url>/v1`. The gateway's key, if it
wants one, comes from `gateway_key_env` or `gateway_key_command`; without
one, Claude Code sends a placeholder. The costs in the ledger are the SDKs'
own estimates at list prices, not what the gateway bills.

Each mode removes the other modes' credentials from the environment before
the SDK starts, so an `ANTHROPIC_API_KEY` left in your shell cannot silently
bill the API while you meant to use the plan, or the reverse, and never
reaches a gateway.

Each reviewer runs in a home of its own under `state_dir` (default
`~/.code-review-agent`): Claude Code in `claude/` (`model.home`, its
`CLAUDE_CONFIG_DIR`) and Codex in `codex/` (`codex.home`, its `CODEX_HOME`).
Their sign-ins, settings and session transcripts stay there, apart from
your own `~/.claude` and `~/.codex`, whose MCP servers, skills, hooks and
global instructions do not reach reviews. In subscription mode without a
`CLAUDE_CODE_OAUTH_TOKEN`, sign Claude in once into its home with
`review-agent claude-login` (or from the app's Settings).

The budget uses the SDK's own cost estimate (`total_cost_usd`), which is not
an invoice. A round is capped with `max_budget_usd`, can overshoot it by its
last turn, and is not started when less than `min_round_usd` remains. Events
that hit the monthly limit are deferred to the next cycle.

## Install

The app (see [Building the app](#building-the-app)) is a folder with its own
Python: unpack `review-agent-<version>-<platform>.tar.gz` and run
`bin/review-agent`; on macOS, open `Review Agent.app` (next section). Or
install the package into a Python 3.11+ of your own:

```sh
cd addons/code-review-agent
python3 -m venv .venv && . .venv/bin/activate
pip install -e '.[codex,test]'                    # leave out codex for Claude only
cp examples/review-agent.toml review-agent.toml   # then edit projects and budget
export REVIEW_AGENT_ANTHROPIC_API_KEY=...          # key from the linked Console org
review-agent codex-login                          # only with engines = ["claude", "codex"]
```

Requires git; Docker for the isolated sandbox, or the `local` backend
without it. The SDK packages bundle the Claude Code and Codex binaries they
drive. On your own computer without Docker, start from
`examples/personal.toml` instead (next section).

## The app

```sh
review-agent app [--port 8765] [--no-browser]
```

runs the worker and serves a page on `127.0.0.1` that opens in your browser.
The list on the left has one entry per reviewed PR. A PR's page shows:

- **Session**: its rounds (verdict, summary, design assessment, findings
  dropped after cross-review) and your messages with the agent's replies, in
  order, plus failed or deferred events with the reason. While something
  runs, its activity (stages, tool calls, each engine's progress) streams in.
- **Findings**: open and closed findings, with buttons that send
  `review.feedback` (false positive, won't fix, acknowledged, resolved).
- **Knowledge**: what is kept about this PR, the other PRs of its
  requirement, earlier PRs that touched the same files, and the memories for
  the project.

The box at the bottom writes to the PR's session: **Ask** gets an answer in
the same session (the agent reads the code if needed and may propose a
memory); **Send + review** runs a round with your message as an instruction.
**Review now** runs a round without one. The Memory page lists the
memories waiting for approval.

Only this machine can connect: every API call needs the token in the URL the
app prints, and requests with another `Host` header are refused.

### The macOS app

`Review Agent.app` ([ADR 0024](../../docs/adr/0024-add-ons.md),
source in [`macos/`](macos)) is the same app in native windows, for macOS 14
or later. It runs the engine inside it (`Contents/Resources/engine`) as
`review-agent app --shell` and shows what the engine's API serves; the
reviews themselves happen in the engine.

- **First start**: without a config the window offers to write a starter
  one (`review-agent init`) to `~/.config/review-agent/review-agent.toml`,
  or to choose an existing file. Add your projects to it and restart the
  engine (Review menu, or Settings).
- **Main window**: the PRs on the left; for the selected one, **Session**
  (rounds, messages, failed events, live activity, and the composer: **Ask**
  ⌘↩, **Send + Review** ⇧⌘↩), **Findings** (a table; the inspector shows the
  finding, what running its check showed, and the feedback buttons) and
  **Knowledge**. **Review Now** (⌘R) runs a round; **New Review** (⌘N)
  starts on a PR the engine has not seen.
- **Memory** (⇧⌘M): memories waiting for approval, active and archived, and
  the knowledge repository with **Sync Now** and **Propose Now**.
- **Settings**: the config file, the engine (status, version, restart, log),
  the Claude reviewer's sign-in (`claude-login`, for a plan) and the Codex
  reviewer's (`codex-login`, with ChatGPT in the browser or an API key,
  which goes to `codex login` and is not kept by the app). Neither is
  needed with `auth.mode = "gateway"`.
- Closing the window keeps reviewing; the menu bar item shows what runs and
  a notification says when a review is done. Quitting stops the engine; a
  round it interrupts is run again at the next start.

The engine gets the PATH of your login shell (plus `/opt/homebrew/bin` and
`/usr/local/bin`), so `git`, `gh`, `docker` and `codex` installed there are
found, and `GIT_TERMINAL_PROMPT=0`. It logs to
`~/Library/Logs/Review Agent/engine.log`. The interface is in English or
Simplified Chinese, following the system.

To work on the app, run it against a development engine:

```sh
cd macos
REVIEW_AGENT_ENGINE=$PWD/../.venv/bin/review-agent swift run ReviewAgent
```

## Running on your own computer from a chat

`examples/personal.toml` is set up for a machine without Docker that an IM
bot drives:

1. **Key**: keep `auth.mode = "api_key"` (the plan's monthly API credits)
   and store the key once in the macOS Keychain:
   `security add-generic-password -s review-agent -a "$USER" -w`. With
   `auth.api_key_command` set, the agent reads it from there when
   `api_key_env` is unset, so the key is in no shell profile or plist.
2. **Config**: copy the example to `~/.code-review-agent/review-agent.toml` and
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
Report: ~/.code-review-agent/reports/pr-api-42/round-2.md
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
| `session.message` | `project`, `pr`, `body`, optional `author`, `mode` (`ask` or `review`) | Adds an operator message to the PR's session. `ask` answers it in the session; `review` runs a round with it as an instruction. The app sends these. |
| `review.feedback` | `finding`, `verdict` (`false_positive`, `wont_fix`, `acknowledged`, `resolved`, `open`), optional `note`, `author` | Updates the finding. Dismissals become project memory and are never raised again. No model call. |
| `requirement.link` | `requirement`, optional `title`, `description`, `prs: [{project, pr, head_sha?, base_ref?}]` | Groups PRs across projects. Each keeps its own review; reviewing one checks out the others as context. |
| `requirement.review` | `requirement` | Runs a round on every open PR of the requirement, each in its own session. |
| `review.run` | `project` + `pr`, or `requirement` | Runs a round on demand. |
| `pr.closed` | `project`, `pr`, optional `merged` | Closes the PR's review. For a merged PR, major findings fixed during the review become pattern memories and its design decision a decision memory. |
| `maintenance.close` | none | Closes the reviews of PRs that are merged or declined and frees their space ([housekeeping](#housekeeping)). No model call. |
| `maintenance.archive` | none | Archives the desktop sessions of closed PRs that `schedule.archive_model` picks. |
| `maintenance.memory` | none | Merges and archives memories with one step of the lead reviewer. |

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
`knowledge export [--dir <dir>]`, `claude-login [status]`, `codex-login [status] [--with-api-key]`,
`app`, and `sandbox-check <project> --ref <commit>` to try a project's
sandbox steps without the model.

## How a round works

1. The review key is `pr:<project>#<n>`. A lease keeps two workers off the
   same review.
2. The PR head is fetched into a bare mirror (`<state>/mirrors`) and checked
   out as a detached worktree in `<state>/workspaces/<review>/<project>`.
   Beside it go the other open PRs of its requirement (at their heads) and
   the project's `related` projects (at their default branch), as read-only
   context. The directory is reused across rounds, which keeps the session's
   working directory stable and incremental build outputs warm.
3. The prompt is rebuilt from the database: scope (first round, incremental
   since the last reviewed head, or a full re-review after a force push), open
   findings to re-check, dismissed findings, the newest 50 findings that
   earlier rounds refuted with the evidence, comments and operator messages
   since the last round, relevant memories, the latest review of the
   requirement's other PRs, and earlier PRs that changed the same files. PR
   text, comments and agent-written memories are wrapped as untrusted data.
4. The review panel runs (see [Two reviewers](#two-reviewers)). Claude
   (Opus 5.5 by default, adaptive thinking, `effort = "high"`) reads the code
   with the review kit's skills and delegates to three subagents where
   useful: `project-reviewer` (deep pass over one project), `build-verifier`
   (sandbox builds and tests) and `cross-project-analyst` (contracts between
   projects). Every turn answers with a JSON schema-checked result.
   Changed files no reviewer opened get one more turn (see
   [Files nobody opened](#files-nobody-opened)).
   The code the findings quote is looked up (see
   [Quoted code](#quoted-code)).
5. New blocker and major findings are checked one at a time (see
   [Checking findings](#checking-findings)); refuted ones are dropped, and
   those whose quotes were not found go down one severity.
   Integration environments started in the round are stopped.
6. The result is reconciled: previous findings become resolved or stay open,
   new findings are matched to existing ones by id or fingerprint (project,
   file, category and the words of the title, in any language), repeats of
   dismissed findings are dropped, findings about another project are left
   to that project's PR, and memory suggestions are saved. The cost goes into
   the credit ledger, the PR's context goes into the knowledge base, and a
   Markdown/JSON report is written to `<state>/reports/<review>/round-<n>.md`;
   with `publish = ["file", "github"]` it is also posted to the PR with `gh`,
   and with `"mcode"` the findings go to an MCode PR (see
   [PRs on MCode](#prs-on-mcode)).

A PR gets at most `max_rounds` completed rounds (20 by default). The first
push after that is answered with one comment on the PR, if the publisher of
its host is on: no more automatic reviews, the last reviewed commit and what
is still open. Raising the limit resumes the reviews.

Every round keeps its prompt, tool-call transcripts (`verify-<n>.jsonl` for
each check), activity log, CLI stderr and sandbox logs in
`<state>/workspaces/<review>/.review-logs/round-<n>/`.

## PRs on MCode

The agent also reviews PRs on MCode, the code host Tusk
Server watches. It needs Tusk Server on the same computer: its `tusk-mcode`
command, signed in as you, reads PRs and posts on them. Configure which
repositories may be reviewed and add the publisher:

```toml
[review]
publish = ["file", "mcode"]

[mcode]
repos = ["*/*"]                 # <project>/<repo> globs, such as "sec/*"
git_url = "ssh://git@git.example.com/{repo}.git"   # your MCode git host
# tool = "~/Library/Application Support/Tusk Server/bin/tusk-mcode"
# language = "简体中文"           # MCode reviews; review.language stays for the rest
# max_comments = 10
# min_severity = "minor"        # nits stay in the report
# approve = true
```

An event names the repository instead of a configured project:

```sh
review-agent --format im emit pr.synchronize \
  -p '{"project": "mcode", "repo": "sec/api", "pr": 7, "head_sha": "c162993e"}'
```

The first event of a repository makes a project for it, `mc-<project>-<repo>`
(`mc-sec-api`), cloned over ssh with PR heads from
`refs/pull-requests/<N>/from`; it is kept in the database for later runs.
Before a round, `tusk-mcode view` supplies the PR's title, description,
author, target branch and head; a PR that is no longer open, or whose head
moved past the event's `head_sha`, is skipped. People's new comments (from
`tusk-mcode list`) go into the round like PR comments. MCode rounds do not
ask for ADRs or design documents; a missing one is not a finding.

After the round:

- New findings of `min_severity` and above that have a line are posted with
  `tusk-mcode post` as line comments (待解决问题), blockers first, at most
  `max_comments`, tagged 【AI 审查·阻塞】 (blocker, major), 【AI 审查·建议】
  or 【AI 审查·文档】. `post` itself skips lines outside the PR's diff and
  comments the PR already has. Documentation findings without a line, and
  findings whose line is outside the diff, become one general comment
  (each with its place). Every comment carries the whole finding: title,
  detail and suggestion, never clipped.
- Comments of findings this round found fixed are resolved.
- On someone else's PR that lists you as a reviewer, open, at the reviewed
  head, with no blocker or major finding open and a verdict other than
  request changes, the agent comments 通过 and approves. It never withdraws
  an approval or rejects a PR.

None of these calls is retried; what happened is in the result
(`details.published.mcode`, and a `MCode:` line with `--format im`).

Tusk Server hands its MCode PR notices to the agent with its
`runner: review-agent` rules. Each run pipes the notice text in:

```sh
review-agent -c review-agent.toml --format im mcode-notice --delivery-id tusk-run-42 < notice.txt
```

`mcode-notice` finds the PR link (`…/repo-detail/<project>/<repo>/pr/<N>`)
and the notice kind: a created PR is `pr.opened`, and an updated source
branch, with the `[新commit]` it names, is `pr.synchronize`, Tusk Server's
re-sent notices (`Tusk补发：…`) included. A notice about a comment (a reply
to a comment, a comment on a PR, an issue (待解决问题) created or updated) is
`pr.thread`, with the comment from the link's `commentId`. Any other message
prints that it was skipped and exits 0. Otherwise it works like `emit`, with
the same exit codes.

A `pr.thread` event reads the comment's whole thread (`tusk-mcode list
--comment`):

- It is skipped when the comment is the agent's own, or when nothing in the
  thread has changed since it was last handled. A deleted comment ends it.
- Otherwise the PR's Claude session checks what the others say against the
  code at the PR's head, and decides whether it holds.
- **In a thread the operator started** (its first comment is theirs, as the
  AI review comments are):
  - If the others are right, an open issue is resolved, and the finding it
    came from is marked resolved.
  - If they are wrong, or right only in part, the agent replies in the
    thread with the lines that settle it.
- **In any other thread** nothing is posted.
- Either way, the assessment goes to the operator, for example through Tusk
  Server's `deliver: self`.
- The agent never changes code or pushes for a comment.

Tusk Server's own notice that the AI review left issues on the operator's
PR (`AI 审查在您的Pull request上提了 N 个待解决问题`, with each issue's
`commentId`) is `pr.fix`:

- It is skipped on a PR that is not the operator's or is no longer open, and
  for issues that are deleted, no longer open, or already handled at the
  same head with no new reply.
- A fix turn of Claude checks each issue against the code and fixes those
  that hold, in a checkout of its own (`<state>/workspaces/<key>-fix`). In
  that turn only, Edit and Write are allowed, inside that checkout and
  outside `.git`. With `mcode.fix_exec` (default on) it may also run
  commands there (`sandbox_exec`) to test the change: on the local backend
  they run on this computer as you, against your own PR's code.
- The engine, not the model, commits and pushes. It commits only when the
  tests passed or could not run, and the PR is still open at the head that
  was fixed. It pushes to the PR's source branch (`mcode.git_url` with the
  source repository), never with force. Commits are by `mcode.git_author`
  ("Name <email>"), or git's own `user.name` and `user.email`; with
  neither, nothing is committed. Failed tests leave the branch alone;
  the diff goes into the result.
- Nothing is posted on the PR. The push starts a new round, which resolves
  the issues it finds fixed.

## Two reviewers

With `review.engines = ["claude", "codex"]` a round has three steps:

1. **Review**: Claude and Codex review the change in parallel, each in its
   own session for the PR (Codex threads are resumed like Claude sessions).
   Codex runs with a read-only sandbox, approvals denied, web search off,
   project instruction files ignored and its own Codex home, and gets the
   kit's skills with every review turn.
2. **Challenge**: each checks the other's findings against the code and
   marks them confirmed, refuted (with evidence) or uncertain. Refuted
   findings are dropped and listed under "Dropped after checking".
3. **Synthesis**: Claude merges the remaining candidates, naming which ones
   it merged; from those ids each finding gets its provenance:
   `claude+codex` (both found it), `codex; confirmed by claude`,
   `claude; disputed by codex`, and so on.

### Several models through Codex

Through a gateway, Codex can carry several models, each a reviewer of its
own:

```toml
[codex]
models = ["vendor/model-a", "vendor/glm-5", "vendor/kimi-k3"]
```

Each model gets its own Codex thread per PR and is named after the model's
last path segment up to the first `-` (`model`, `glm`, `kimi`; the whole
segment when two would share a name). The three steps work the same:

- **Review**: Claude and all the models review in parallel.
- **Challenge**: each reviewer checks everyone else's findings. A finding
  is dropped when more reviewers refute it than confirm it. Its author's
  word does not count.
- **Synthesis**: Claude merges the candidates. Provenance names every
  reviewer that found a finding, then who confirmed, disputed or refuted
  it, for example `kimi; confirmed by claude; disputed by glm`.

Every reviewer's answer is checked against the output schema. Plain slips,
such as a renamed or missing optional field, are patched. So is a verdict,
design verdict or check status that is missing or off its values: it gets a
value that claims nothing (`comment`, `n/a`, `skipped`). Otherwise the
reviewer is asked once more. A reviewer that still fails, or fails in any
other way, drops out of that round; the report names it, and the round
goes on with the rest.

If Codex fails or is not signed in, the round goes on with Claude alone and
the report says so. Claude's per-round budget is split 60/15/25 over the
three steps, after the share kept for checking findings. A step that
reaches its cap fails the round; the error names the step, its cap and
how the round's budget was split. Codex has no per-turn cost cap; `codex.timeout_s` bounds a turn,
and with token prices set its spend is recorded in the same ledger.

Sign Codex in once, into its own home (`codex.home`, default
`<state>/codex`, so your `~/.codex` settings, MCP servers and skills do not
reach reviews): `review-agent codex-login` for a ChatGPT plan, or
`printenv OPENAI_API_KEY | review-agent codex-login --with-api-key`. With
`auth.mode = "gateway"` it needs no sign-in; set `codex.model` to the
gateway's model id.

## What each task used

Times shown to people (chat results, the app, its live log) are this
computer's local time; the database keeps UTC.

Every task (a round, a thread check, a fix) records what each agent used:
its tokens per model, priced in USD, and, when you say so, an amount in a
unit of your own, such as the quota a gateway counts. Tell the engine how
with `[meters]` rules, one per model glob; the first that matches applies:

```toml
# Codex reviewers on the gateway's catpaw-cli models: their own quota,
# about 1,700 units per priced USD, kept out of the monthly budget.
[meters."catpaw-cli/*"]
input_usd_per_mtok = 1.0
cached_input_usd_per_mtok = 0.1
output_usd_per_mtok = 4.0
unit = "额度"
per_usd = 1700
show = "both"      # cost, units or both
budget = false     # not counted against budget.monthly_usd
```

A rule with no prices keeps the agent's own figure (Claude reports its
cost; Codex is priced with the `[codex]` prices). Without any rule, nothing
changes but the record.

The round's report ends with a "Use:" line, each round in the app shows it,
and a chat result shows it when a task ran several agents or a rule shows
its own unit:

```text
Use: claude $0.61 · gemini $0.30 ≈ 510 额度 · kimi $0.12 ≈ 204 额度 (budget $0.61)
```

For Codex the engine counts only the tokens the turn added, so a resumed
reviewer thread is not charged again for its earlier turns. Uses are
stored with each ledger row (`spend.uses`).

## When the budget runs short: Claude desktop sessions

The Agent SDK runs Claude's steps by default, paid from
`budget.monthly_usd`. With `[desktop]` on, a Claude step runs in a Claude
desktop Code session that Muster starts. This happens when too little
budget is left for the step, or when the SDK step stops at its cap. The
desktop session uses the desktop app's own Claude sign-in and costs nothing
against the budget. Tasks then keep running instead of waiting for the next
billing cycle.

```toml
[desktop]
enabled = true
grant = "review-agent"        # Muster's dispatch grant for this service
directory = ""                # the sessions' folder; "" is <state_dir>/workspaces
model = ""                    # as the app's picker names it, e.g. "Opus 5.5"; "" keeps the app's choice
effort = ""
always = false                # true: every step but the finding checks runs on the desktop, whatever is left
min_allowance_usd = 3.0       # also fall back when less than this is left; 0: only when the budget is spent
turn_timeout_s = 3600
busy_wait_s = 1800            # keep asking this long while the Claude window is busy; 0: fail at once
busy_retry_s = 60
unarchive_wait_s = 60         # wait this long for the app to restore an archived session
transcripts = "~/.claude/projects"   # where Claude Code keeps the app's session records
```

Muster never types over what is in the Claude window. While the window holds a
draft or a dialog, it refuses and sends nothing, and the step asks again every
`busy_retry_s` for up to `busy_wait_s`. An answer that leaves open whether the
turn started is never repeated. The step's instructions go into a file under
the task's `.review-logs/desktop/`, and the message only names that file: the
app can change a long prompt in its composer, and the unsent text would then
block every later session.

While a turn runs, everything it does is copied from the record Claude Code
keeps of the session under `transcripts`: tool calls and text go to the
progress view and the round's transcript, opened files count for coverage
(so the catch-up turn works here too, in the same session), and tokens are
shown per model as `desktop/<model>` without counting against the budget.
Subagents are included. The record's format is Claude Code's own. If it
cannot be read, the step still succeeds and the report says that the file
reads are unknown.

The Mac's owner grants the service once, for at most 30 days. The grant's
roots must hold `<state_dir>/workspaces`:

```bash
echo '{"agent_dispatch":{"action":{"grant":{"name":"review-agent","providers":["claude"],"roots":["/path/to/state_dir/workspaces"],"ttl_seconds":2592000}}}}' | muster rpc --request -
```

Muster never adds a folder to the Claude app. In the app, make an
environment whose main folder is that folder (for example "Review Agent"
on `<state_dir>/workspaces`). Every session opens there, and the prompt
names the task's own workspace below it.

One desktop session serves a task: its first step creates the session,
and later steps continue it. A new round tries the Agent SDK first, and when
the budget is used up it continues the pull request's desktop session. The
first message asks for a title that names
the pull request, such as "api PR 12 review" (or "fix"), so the session can
be found in the app's list. That folder gets a `.claude/settings.json`
that starts the session in auto permission mode,
because nobody answers its prompts. Review Agent's own tools (sandbox runs,
memory, integration environments) are not available there, so the session
reviews from the code. The checks of single findings do not continue it: each
needs a fresh session, so with `always` they still run on the Agent SDK, and
only without budget does each open a desktop session of its own. The gateway's
own spend cap counts as no budget. The session ends its
final message with the step's JSON. A session that waits 5 minutes on a
prompt, or runs past `turn_timeout_s`, is interrupted and the step fails. A
new round goes back to the Agent SDK once there is budget again. Codex
reviewers are not affected.

You may archive or delete these sessions in the app. When a step needs an
archived session, or its session is archived while it runs, Review Agent asks
the app to restore it and continues there. The app then shows that session in
its window. After `unarchive_wait_s`, or when the session was deleted, the
step runs in a new session.

## Checking findings

A reviewer reports its findings from one pass over the whole change, and a
confident finding can still be wrong. So after the panel, each new finding of
the PR under review with a severity in `verify.severities` (blocker and major
by default, at most `verify.max_findings`, most severe first) gets its own
turn: a fresh Claude session that sees only that finding, not the reviewer's
reasoning, so it does not simply agree with it. It reads the code at the
location and, for a claim about behavior, tries to reproduce it: a focused
test or script with `sandbox_exec`, a project step with `sandbox_run`, or a
request against the started services with `integration_exec`. Findings
about design, duplication or comments are judged by reading.

| Verdict | What happens |
|---|---|
| confirmed | Published with the evidence and the reproduction ("Reproduced: ...") |
| refuted | Dropped, and listed under "Dropped after checking" with the evidence |
| unverified | Published, marked "Not reproduced", with the reason |

The checkouts are reset before each check, so files one check writes do not
reach the next. `verify.share` (0.35) of the round's budget is kept back for
the checks; whatever the panel left is shared by them, and a check that
would get less than $0.15 is skipped and marked unverified. One check may
spend at most `verify.max_usd` ($2; 0 leaves only the share as a limit). A
finding that repeats an open or dismissed one is not checked again.
`max_findings = 0` turns these checks off.

### Quoted code

A finding cites one to three places: file, line and the text there. After the
review, a script looks each quote up in the head commit, or in the base for
lines the change removed; no model is asked, and whitespace does not matter.
A quote found on another line of the file counts, and the line is corrected.

- A new finding without a quote that is there goes back to its reviewer once,
  to quote the code again or withdraw the finding.
- If it still has none, its severity goes down by one (blocker to major,
  major to minor), unless the check above confirmed it. It is published with
  a note that says so.
- A reviewer or checker that refutes another's finding must quote code too.
  Without a quote that is there, its refutation counts as "uncertain".

The report and the app show the quotes. `[review] check_evidence = false`
turns this off.

### Checking with other models

```toml
[codex]
models = ["vendor/model-a"]                    # reviews beside Claude

[verify]
models = ["vendor/glm-5", "vendor/model-b"]    # check, and do not review
```

With `verify.models`, these models look at every finding first, and the
checks above follow for what is left:

1. **Review**: Claude and the reviewers in `[codex] models`, as before.
2. **Check**: each checker, in a fresh Codex session, judges every finding of
   every severity against the code. It knows the change, not the review.
3. **Debate**: the reviewers see the checkers' evidence. Each judges the
   others' findings again and answers for its own that a checker contests;
   the checkers go over the findings they disagree on. The last word of each
   counts. A finding is dropped when more refute it than confirm it; its
   author can withdraw it, but not save it with its own word.
4. **Synthesis**: Claude merges the rest.
5. **Reproduction**: Claude checks the new blocker and major findings one at a
   time by running code, as described above, within the same limits.

The checkers run in Codex's read-only sandbox, so they judge by reading; only
the last step reproduces. That step never moves to a Claude desktop session,
which cannot run code: when the budget or the gateway's spend cap is used up,
its findings are published as "Not reproduced" with the reason. The checkers
leave Claude's budget alone. A checker that fails is named in the report and the others go on;
without any finding none runs.

## What became of the findings

```sh
review-agent stats                          # JSON; --format im for a chat
review-agent stats --project api --days 90
```

Each finding ends with an outcome:

| Outcome | When |
|---|---|
| `fixed` | A later round, a person or a settled MCode thread says so |
| `false_positive` | A person says so, or a thread is settled because it was no problem |
| `wont_fix` | A person says so, or a thread is settled as accepted |
| `unaddressed` | Still open when the PR was merged at the commit last reviewed |
| `obsolete` | The code it was about is gone |
| `not_merged` | Still open when the PR was closed without merging |
| `unclear` | The PR was merged with commits nobody reviewed, or an old record does not say |

Rates use only merged PRs, where nothing is waiting any more. `fix_rate` is
the share of `fixed`, and `false_positive_rate` that of `false_positive`,
among findings that ended `fixed`, `false_positive`, `wont_fix` or
`unaddressed`. Most wrong findings are ignored and not called wrong, so read
`false_positive_rate` as a lower bound. The rates are given by severity,
category, the reviewer that found it, the round it was first seen in, and
whether it was reproduced and quoted. Findings from before this was recorded
get their outcome from their notes once, when the database is opened.

## Large changes

A change with more than `review.group_over_files` files (50), or more than
5000 changed lines, is split into groups before the review: at most
`review.group_files` files (20) and about 3000 lines each, by directory, with
a Maven or Gradle test beside the code it tests. Claude starts one
`project-reviewer` subagent per group and itself looks at what crosses the
groups. The other reviewers share the groups out: each reads its own in full
first. A later round is split only when its own changes are that large. Set
`group_over_files = 0` to never split.

## Files nobody opened

A reviewer picks what it reads, and on a large change it skips files without
saying so. The engine therefore fixes the list of files before the round (all
changed files, or those changed since the last round) and records from the
reviewers' tool calls which were opened: Claude's `Read` and `get_diff`, and
the files Codex's commands read or print a diff of. Listing or searching a
file (`ls`, `rg`, `git diff --stat`) does not count. Deleted files, lock
files, images and other binaries are not expected to be read.

When the parallel reviews are done and files are left, Claude continues its
session for one more turn that names them, within what its review step has
left of the budget (at least $0.25). Its new findings join the others before
the challenge. The report says how many files were opened, and lists the ones
still unopened; those are in scope again in the next round. "Opened" is the
least that can be measured: it does not prove a file was reviewed well.

A Claude desktop session is covered the same way, from its own record: its
`Read` calls and shell commands count. If that record cannot be read, the
round has no extra turn and its report says so. `review.catch_up = false` turns the
extra turn off; the report still lists the files.

## The review kit

`src/review_agent/review_kit/` is a Claude Code plugin with six Agent Skills
that both engines load (Claude through the SDK's `plugins` option, Codex as
skill inputs):

| Skill | Looks for |
|---|---|
| `correctness-review` | Bugs, broken edge cases, missing tests; built on Anthropic's code-review command and the Codex `/review` rubric |
| `design-review` | Whether the approach fits the requirement and the architecture, the realistic alternatives and why this one is right or not |
| `simplicity-review` | Over-engineering (needless defensive code, abstractions, configuration), duplicated or fragmented changes; built on Anthropic's code-simplifier |
| `comment-review` | Comments and messages that a maintainer can read and act on; also how the review itself is written |
| `security-review` | Exploitable issues, with OpenAI's security best-practices guides per language |
| `cross-project-review` | Contracts between the PR and the other projects in the workspace |

The official guidance is vendored unchanged under each skill's `references/`,
with the licenses and the upstream commits in `review_kit/UPSTREAM.md`.
Anthropic's code-modernization plugin is a migration workflow, not a review,
so only its architecture critic is used.

### Rules by file type

`review_kit/rules/` holds a short list per file type of what often goes wrong
in it (Java, Go, Rust, C and C++, Swift, Python, shell, SQL and MyBatis
mappers, configuration, docs). A round's prompt gets only the lists for the
files it changes. Most are adapted from Alibaba's open-code-review; see
`review_kit/UPSTREAM.md`.

Add your own as Markdown files in `rules/` beside the config file (or
`review.rules_dir`):

```markdown
---
paths: *.thrift, api/*.proto
projects: api
---
- A field id is never reused or renumbered.
```

A pattern without a slash matches the file name, one with a slash the path
from the project's root. `projects` is optional. A file with the name of a
built-in one, such as `java.md`, replaces it; with no text after the header
it turns it off. Changes apply from the next round. Rules in the reviewed
repository are not read, because the PR's author controls them.

## Knowledge base

Three layers, all in the SQLite store:

- **Project knowledge**: memories (next section), including the design
  decision of every merged PR.
- **Requirement knowledge**: the requirement, its PRs with their latest
  review, and the contracts and decisions recorded for it.
- **PR context**: for each PR, the summary, design assessment, verdict and
  changed files of its latest round.

Reviews read them back: memories by relevance, the other PRs of the
requirement, and the earlier PRs that touched the same files, so a reviewer
can tell when a change duplicates an earlier mechanism or contradicts an
earlier decision. `review-agent knowledge export --dir <dir>` (or
`knowledge.export_dir`, updated after every round) writes it as Markdown in
`projects/`, `requirements/` and `prs/`, for people and for the coding
agents that write the next change.

### A git repository for curated knowledge

What every later review is told should not be changed by a reviewer that
reads untrusted PR content, nor by one person's CLI command that nobody else
saw. With `knowledge.repo` set, a git repository holds the curated part:

```
memory/_global.md              rules for every project
memory/<project>.md            one project's knowledge
memory/requirements/<id>.md    a requirement's contracts and decisions ("- [web] ..." scopes an item)
```

Each file has a section per kind (`## Conventions`, `## Recurring
problems`, `## Known false positives`, `## Decisions`, `## Contracts`,
`## Hotspots`, `## Notes`) with one list item per memory; other text, and
files of projects this agent does not review, are ignored.

- **Sync** (before handling an event, at most every
  `knowledge.sync_interval_min` minutes, or `review-agent knowledge sync`):
  the base branch's items become active `repo` memories, trusted like a
  person's. A line removed from the repository archives its memory.
- **Propose** (after each handled event with `auto_propose`, or
  `review-agent knowledge propose`): memories learned here (feedback,
  people's CLI memories, merged-PR decisions, agent suggestions) that the
  repository does not have are committed to a `review-agent/knowledge-<time>`
  branch, and with `knowledge.github = "owner/name"` a pull request is opened
  with `gh`. One proposal is open at a time; later memories are added to it.
- **Review**: people merge what is right and edit or delete the rest. On the
  next sync the merged lines become `repo` memories; once the PR is closed
  (or, without `github`, the branch is deleted) the memories that were not
  merged are archived. Agent suggestions stay `pending`, unused in reviews,
  until their line is merged.

`review-agent knowledge status` and the app's Memory page show the last
sync, the open proposal and any error. Errors of the repository (unreachable,
rejected push) are recorded and never fail a review.

## Sandbox

`sandbox.backend = "docker"` runs each command in a fresh container with the
project's worktree at `/workspace`: `--network none` (setup commands, which
fetch dependencies, get `setup_network`), CPU, memory and PID limits, all
capabilities dropped, `no-new-privileges`, and your uid so build outputs stay
removable. A project uses `image`, or a `dockerfile` that is built once per
content hash. `cache_volumes` keep package caches between rounds.

An `[integrations.<name>]` profile runs a Docker Compose file with
`REVIEW_WS_<PROJECT>` pointing at each worktree. It is offered to a round
when all its projects are in the workspace, and can be used two ways:

- `integration_run` brings everything up and reports the exit code of its
  `test_service` (for example an end-to-end suite), then tears it down.
- With a `probe_service` and `sandbox_exec` allowed, `integration_exec`
  starts every service but the test service under a separate compose
  project, waits until they are healthy (`up --wait`, Compose 2.1 or later),
  and runs the reviewer's command in the probe service: a `curl` against
  the API, a `psql` query, a script that replays the failing sequence.
  `integration_logs` shows a service's recent log. The environment starts on
  first use, is shared by the round's reviewers and checks, and is stopped
  (`down -v`) when the round or the answer ends. A command that times out
  is abandoned, but what it started in the container runs until then.

See `examples/integration/docker-compose.yml`. The services run PR code:
keep them on an `internal` network and give them test data and test
credentials only.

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
| `decision` | People, and the design decision of a merged PR |

Memories are searched by words and, in Chinese, Japanese and Korean, by pairs
of characters, and ranked by relevance (BM25), confidence and use. People's memories for the projects in scope are always injected;
the agent can search the rest with `memory_search`. Because the agent reads
untrusted PR content, its own suggestions stay `pending` until approved with
`review-agent memory approve <id>` (`memory.agent_writes = "auto"` skips
this; `"off"` disables agent memories). With a knowledge repository, merging
the proposal PR is the approval, and its content is the `repo` source.

## Housekeeping

```toml
[schedule]
close_prs = ["12:00", "18:00", "22:00"]     # every day, local time
archive_model = "catpaw-cli/gemini-4-neon"  # after close_prs; "" only lists the sessions
tidy_memory = ["2026-12-25 00:00"]          # once; "HH:MM" repeats daily
```

The running app queues each entry as an event when its time comes. After it
was not running, only the latest missed slot is made up for, and a one-time
entry only within 24 hours. Both can also be started by hand:
`review-agent emit maintenance.close -p '{}'`.

`close_prs` is for hosts that send no `pr.closed` event. It asks MCode, or
GitHub through `gh`, for the state of every PR with an open review or a
checkout. A merged or declined one is handled like `pr.closed`, and its
checkouts are removed. The database, reports and `.review-logs` stay. A
checkout with uncommitted changes, and a fix checkout with a commit that was
never pushed, are kept and named in the result.

The desktop sessions that belong only to closed PRs and are not archived yet
are written to `<state_dir>/closed-sessions.json` (`session_id`, `title`,
`pr`). With `archive_model`, a `maintenance.archive` event then archives them.
The model runs on the Codex SDK like `codex.models`, never on Claude, and only
says which sessions to archive. The code skips a session that is running,
used in the last 30 minutes, pinned, in another folder or used by an open PR,
and a list older than two hours. Muster archives the rest by working the Claude app's window, so the app
must be open. A refusal is tried again up to three times, and the app's own
record decides whether a session counts as archived. What is left is tried
again after the next `close_prs`.

`tidy_memory` gives the lead reviewer every active and pending memory: on the
Agent SDK, or in a desktop session when the budget is used up. The code
applies its answer within limits. Pending entries of one scope can be merged
into a new pending one, so nothing becomes active without a person's
approval. An active entry is archived only when another active one covers it.
Entries written by people or handled in the knowledge repository are not
touched. Nothing is deleted, the database is copied to `backups/` first, and
`reports/memory/` lists every change, what was refused and what the owner
should decide.

## Security model

The PR under review is untrusted input, so the agent is locked down:

- `setting_sources=[]`: no `.claude/` settings, hooks, skills or CLAUDE.md
  from the checked-out PRs (or your user settings) are loaded.
- `permission_mode="dontAsk"` with an allow list: Read, Grep, Glob, the
  three review subagents and the review's own tools. Bash, file edits, web
  access and other built-in tools are removed, and the built-in
  general-purpose subagents are disabled.
- A `PreToolUse` hook keeps file reads inside the review workspace (and the
  read-only review kit), for the subagents too.
- Code runs only through the sandbox tools; subagents cannot start
  subagents; each round has a cost cap. With the `local` backend that code is
  not isolated from your machine (see Sandbox).
- Agent-written memories need approval by default (with a knowledge
  repository, a merged pull request), and GitHub posting is opt-in.
- An integration environment runs PR code with the network the compose file
  gives it; the probe service is where the model's commands run. Use an
  internal network and test credentials (see Sandbox).
- A finding check starts a fresh session with only the finding, wrapped as
  untrusted data; it can refute a finding, never add one.
- Codex runs in its read-only sandbox with approvals denied, web search off,
  a core set of environment variables for its commands, no project
  instruction files and its own Codex home. Its sandbox can still read files
  outside the workspace, so every report is redacted before it is written or
  posted: private keys and the values of this process's variables whose
  names contain KEY, TOKEN, SECRET, PASSWORD or CREDENTIAL are removed, and
  the home directory is shown as `~`, so a comment on a public PR does not
  name the account.
  Review untrusted repositories with Codex on a machine without other
  secrets.
- The app listens on `127.0.0.1` only, and its API needs the token it
  prints and the right `Host` header.

## Building the app

```sh
python3 packaging/build_app.py [--out dist] [--no-codex] [--sign "Developer ID Application: …"]
```

builds `dist/review-agent-<version>-<platform>/` and a `.tar.gz` of it on
macOS or Linux, for the machine's own platform: CPython from
python-build-standalone (fetched with a pinned `uv`, which checks each
download against its recorded SHA-256), with the package, the Claude Agent
SDK and the Codex SDK installed into it, and `bin/review-agent`, which runs
that Python isolated (`-I`). On macOS it also builds the native app with
`swift build` (Xcode or the Command Line Tools) and adds `Review Agent.app`,
with that tree as its engine. The build runs a smoke test of the launcher,
the SDK imports and the package data, and checks the app's signature.

The script itself needs Python 3.11 or later. The `python3` that comes with
Xcode's Command Line Tools is 3.9; with uv installed, run it as
`uv run --no-project --python 3.13 python packaging/build_app.py`.

The `app` job of the `code-review-agent` workflow builds it for Linux on
every change, and for macOS (arm64) as well when the workflow is run by
hand; the archives are kept as workflow artifacts. The app is signed ad hoc:
on macOS, clear the quarantine flag of a downloaded copy
(`xattr -dr com.apple.quarantine "Review Agent.app"`). With `--sign`, every
binary inside is signed with that Developer ID, the hardened runtime and
`macos/Bundle/ReviewAgent.entitlements` (JIT and unsigned executable memory
for the Claude Code CLI and Python, other teams' libraries for the bundled
wheels); notarize the result with `xcrun notarytool submit --wait` and
`xcrun stapler staple`.
On a computer you keep using the app on, build it with `--sign` even
without notarizing: macOS ties the permissions you grant (for example to
files on a removable volume) to the app's bundle ID
(`dev.linsheng.muster.review-agent`) and Developer ID team, so they stay
across rebuilds, while an ad hoc signature changes with every build and
the permissions are asked for again. When the keychain has several
certificates of the same name, give `--sign` the certificate's SHA-1 hash.
This app is not a Muster package and is not published through Muster's
update feed.

## Tests

```sh
pip install -e '.[test]' && pytest
```

The suite drives complete flows with scripted agents against real git
repositories, SQLite and the local sandbox: multi-round reviews, feedback and
suppression, linked PRs and related projects as context, operator messages,
the two-reviewer panel (challenge, refutation, provenance, fallbacks),
per-finding checks (verdicts, budget, worktree reset), quoted code, outcomes
and their statistics, the knowledge base,
its export and its git repository (sync, proposals, closed proposals) with
`gh` stubbed, the integration environment against a stand-in `docker`
binary, the app's HTTP API, budget deferral,
superseded events, the CLI, chat output and IM pushes, and the local
sandbox's environment. It checks the SDK options, the review kit and the
path guard, and drives the Codex runner through a stand-in for the Codex
SDK, but makes no model calls. The Docker backend is covered by its command
line only.

The macOS app's core (`macos/Sources/ReviewAgentCore`) is Foundation only
and is tested on macOS or Linux:

```sh
cd macos && swift test && python3 scripts/check-strings.py
```

Its tests decode API answers captured from the engine, drive the client,
the engine process and the app model against a fake engine
(`Tests/Fixtures/fake-engine.py`), and check that the engine ends with the
app. With `REVIEW_AGENT_LIVE_ENGINE` and `REVIEW_AGENT_LIVE_CONFIG` set they
also run against a real engine. `check-strings.py` checks that every text
the app shows is translated.
