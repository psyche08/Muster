# ADR 0532: Review agent with two reviewers, PR sessions, a knowledge base and its own app

- Date: 2026-12-17
- Status: Accepted; source, tests and a Linux app build verified, live model runs pending; its macOS app replaced by [0534](0534-review-agent-native-macos-app.md)
- Related: [0507](0507-code-review-agent-addon.md) (amended: requirement reviews), [0508](0508-review-agent-on-a-personal-machine-via-chat.md), [0533](0533-review-agent-finding-checks-integration-environment-and-knowledge-repo.md) (extends this), [0534](0534-review-agent-native-macos-app.md) (native macOS app)

## Context

The owner asked for the next iteration of `addons/code-review-agent`:

- build in the official code skills: Anthropic's code-review,
  code-simplifier and code-modernization plugins, and OpenAI's equivalents;
- a flow of: the coding agent opens a PR, two reviewers (the Claude Agent
  SDK and the Codex SDK) review it at the same time, challenge each other,
  a summary is posted as the PR comment, and project knowledge, requirement
  knowledge and PR context are kept;
- PRs relate across projects, so a review needs the other projects' code and
  the knowledge base;
- no over-design, such as defensive code nobody needs;
- for a requirement, judge the architecture: what other approaches exist,
  and why this one;
- AI-written changes are often fragmented and needlessly duplicated, and the
  review must say so;
- comments are for developers and must be readable;
- the agent is built and deployed on its own, not shipped with Muster, as
  its own app with a Python runtime;
- a GUI that shows each task's session content and progress and takes user
  messages; one session per repository PR in which every change is reviewed;
  a memory that supports long-term iteration.

Relevant facts. OpenAI's `openai/skills` repository is deprecated and has no
code-review or simplifier skill; OpenAI's review guidance is the Codex
`/review` rubric (`codex-rs/prompts/templates/review/rubric.md`, Apache-2.0),
and its `security-best-practices` skill covers security review. Anthropic's
code-modernization plugin is a migration workflow; only its architecture
critic is about reviewing. The Codex Python SDK (`openai-codex` 0.178) runs
the Codex app server over stdio, with threads that can be resumed, a
read-only sandbox, an approval mode that denies everything, structured
output and skill inputs. Both engines read the open SKILL.md format.

ADR 0507 merged the reviews of a requirement's PRs into one `req:<id>`
review. That conflicts with one session per PR.

## Decision

- **One review session per PR.** A review is always `pr:<project>#<n>`.
  Every round on the PR and every operator question continues its Claude
  session and its Codex thread. `requirement.link` only groups PRs; it no
  longer moves findings. When a PR is reviewed, the other open PRs of its
  requirement (at their heads) and the project's new `related` projects (at
  their default branch) are checked out beside it as read-only context.
  Findings about another project are counted and left to that project's
  PR; the report goes only to the reviewed PR. `requirement.review` runs a
  round on each open PR in its own session. Existing `req:` reviews stay
  readable with `status` and `findings` but are not continued.
- **Review panel** (`panel.py`). With `review.engines = ["claude",
  "codex"]`: (1) both engines review in parallel; (2) each checks the
  other's findings (ids `C1…` and `X1…`) and marks them confirmed, refuted
  with evidence, or uncertain; refuted ones are dropped and listed in the
  report; (3) Claude merges the rest and names the candidates each final
  finding merges. Provenance (`claude+codex`, `codex; confirmed by claude`,
  `claude; disputed by codex`, …) is computed from those ids, not taken from
  the model. Claude's round budget is split 60/15/25. If Codex fails, the
  round continues with Claude alone and the report says so; if the merge
  fails, Claude's review without the refuted findings is used. `engines`
  defaults to `["claude"]`.
- **Codex runner** (`codex_runner.py`, extra `[codex]`). Read-only sandbox,
  approvals denied, `web_search="disabled"`, `project_doc_max_bytes=0`,
  `shell_environment_policy.inherit="core"`, and its own `CODEX_HOME`
  (`codex.home`, default `<state_dir>/codex`, created `0700`) so the
  operator's `~/.codex` MCP servers, skills, hooks and global instructions do
  not reach reviews. An override cannot remove MCP servers from the user's
  config (`-c mcp_servers={}` merges and keeps them, checked with the 0.178
  CLI), hence the separate home. `review-agent codex-login` signs that home
  in. A turn is bounded by `codex.timeout_s`; with token prices set, its
  spend is recorded in the credit ledger.
- **Review kit** (`review_kit/`, a Claude Code plugin). Six original skills
  that map to the requirements: `correctness-review`, `design-review`
  (approach, alternatives, why), `simplicity-review` (over-engineering,
  fragmented and duplicated changes), `comment-review` (developer-facing
  comments, and the review's own prose), `security-review` and
  `cross-project-review`. The official texts are vendored byte for byte
  under `references/` with their licenses and upstream commits in
  `UPSTREAM.md`. Claude loads the kit through the SDK `plugins` and
  `skills` options (`setting_sources` stays empty) and its subagents
  preload the relevant skills; the path guard also lets reads into the kit.
  Codex receives the skills as skill inputs on review turns.
- **Output.** The review schema gains a `design` assessment (approach,
  alternatives with trade-offs, verdict, rationale) and the categories
  design, duplication, over-engineering and comments; `review.language` sets
  the language of the prose.
- **Knowledge base** (`knowledge.py`). Project memories (with a `decision`
  kind, written from a merged PR's design assessment), requirement knowledge
  (its PRs and their latest review, contracts and decisions) and a PR
  context row per PR (summary, design, verdict, changed files; requirement,
  title and state are read from the PR row). Reviews get the latest review
  of the requirement's other PRs and the earlier PRs that touched the same
  files. `knowledge export` (or `knowledge.export_dir`, after every round)
  writes Markdown under `projects/`, `requirements/` and `prs/`.
- **Operator messages.** New event `session.message` (`ask` or `review`).
  `ask` answers in the PR's Claude session with a reply schema; `review`
  runs a round with the message as a trusted instruction. Messages are
  stored per review.
- **App.** `review-agent app` runs the worker in a thread and serves a
  single page (`web/index.html`, no external assets) on `127.0.0.1`: one
  entry per PR session with its rounds, messages, failed or deferred events
  and a live activity log (a JSONL file per round or message), findings with
  feedback buttons, knowledge, and memory approval. Every API call needs the
  token from the printed URL and the server's own `Host` header; the page
  sends a strict CSP and renders all text with `textContent`.
- **Reports** are redacted before publishing: private keys and the values
  of this process's variables named like KEY, TOKEN, SECRET, PASSWORD or
  CREDENTIAL. A `pr.comment` no longer overwrites the PR's description and
  author with the comment's.
- **Standalone app.** `packaging/build_app.py` builds
  `review-agent-<version>-<platform>/` with CPython 3.13.14 from
  python-build-standalone, fetched by a pinned uv 0.11.32 that checks the
  download against its recorded SHA-256, the package and both SDKs (which
  carry the Claude Code and Codex binaries) installed into it, a
  `bin/review-agent` launcher that runs it isolated (`-I`), and on macOS
  `Review Agent.app`, which reads `~/.config/review-agent/review-agent.toml`
  and logs to `~/Library/Logs/review-agent.log`. The workflow's `app` job
  builds Linux on every change and macOS arm64 on manual runs, as artifacts.
  No Muster package or update feed contains the app; Muster's Velopack rule
  for its own Mac packages does not apply to it.

## Alternatives

- **Codex reviewing alone, or the two in sequence.** One model misses what
  the other finds and is wrong in its own ways; a sequence would let the
  second anchor on the first. Parallel review with cross-challenge keeps
  them independent and still removes most false positives.
- **A third model as judge** (instead of Claude merging). Avoids
  self-preference, but adds a third cost and session for every round. The
  refutation and provenance are decided from the other engine's evidence,
  not by the merger, which bounds Claude's self-preference; a judge can be
  added later if dropped findings show bias.
- **Vendoring the official plugins as they are.** They are commands and
  agents for interactive Claude Code sessions (they post comments, run git,
  edit code); a read-only reviewer cannot run them. The kit keeps them as
  references and states the review rules once for both engines.
- **Keeping requirement reviews merged** (ADR 0507). It conflicts with one
  session per PR and posts one PR's problems on another. Context checkouts
  keep the cross-project view without merging sessions.
- **A desktop GUI toolkit or Electron.** A local web page needs no extra
  runtime, works the same on macOS and Linux and is served by the standard
  library.
- **PyInstaller.** Freezing would rewrite how both SDKs find their bundled
  CLIs and package data; a relocatable CPython with a normal
  `site-packages` keeps them unchanged.
- **Pinning python-build-standalone URLs and hashes by hand.** uv already
  records and checks them per release; pinning uv pins the runtime.
- **Other architectures offered to the owner**: specialist reviewers per
  lens fanned out and merged; generate-then-verify per finding; giving the
  coding agent the same kit and knowledge base so problems are prevented
  before review (and reviewing plans before code); keeping the knowledge
  base as a git repository changed through PRs; using hosted reviewers
  (Claude Code GitHub Action, Codex code review) as the baseline and this
  agent for cross-repository context, design and knowledge only.

## Consequences

- Two reviewers cost roughly twice per round, and a round takes as long as
  the slower engine plus a challenge and a merge. `engines` defaults to
  Claude alone.
- Codex's read-only sandbox can read outside the workspace; redaction is a
  backstop, and untrusted repositories should be reviewed with Codex on a
  machine without other secrets. Codex spend is in the ledger only when
  token prices are set.
- Codex needs a sign-in into its own home (`review-agent codex-login`).
- The vendored guidance must be refreshed by hand from the commits in
  `UPSTREAM.md`.
- The app archive is about 370 MB (900 MB unpacked), mostly the two bundled
  CLIs. The binaries are not code-signed; on macOS a downloaded copy needs
  its quarantine flag cleared or the operator's own signature.
- The `req:` reviews of existing installs are no longer continued.

## Verification

- Source and tests: `ruff check src tests packaging` clean; `pytest`
  passes 62 tests on Python 3.11 and 3.13, including the two-engine panel
  (refutation, provenance, budget split, Codex failure and merge-failure
  fallbacks), the
  Codex runner against a stand-in SDK (sandbox, approvals, overrides,
  skills, resume, cost, failure, timeout, `CODEX_HOME`, `codex-login`),
  linked PRs and related projects as context, operator messages, knowledge
  carried to later PRs and exported, the app's HTTP API (token, `Host`,
  path checks, messages, feedback, failure display), the kit and redaction.
- Codex SDK shapes: the runner's event handling was run against real
  `openai-codex` 0.178.0 notification models (commands, commentary, final
  answer, token usage, failed turn), and the thread, turn, input and config
  signatures were checked against that package.
- App build: `build_app.py` built `review-agent-0.2.0-linux-x86_64` here
  (its smoke test passed); the archive was unpacked to another path, where
  `bin/review-agent` ran and the bundled `claude` (2.1.351) and `codex`
  (0.178.0) CLIs resolved and started. The page was loaded in headless
  Chromium from that build against scripted review data: sessions, findings,
  knowledge and memory rendered with no console errors. Two fixes found
  there (the contrast of the operator's message header, and showing a failed
  message's error in the session) were checked the same way from source,
  and the app was rebuilt from the final source.
- The wheel contains the web page and all 28 kit files, including
  `.claude-plugin/plugin.json`.
- Pending: live review rounds with Claude and Codex, `codex-login` against a
  real account, the macOS build and `Review Agent.app` (CI manual run), and
  the Docker backend (unchanged since ADR 0507).
