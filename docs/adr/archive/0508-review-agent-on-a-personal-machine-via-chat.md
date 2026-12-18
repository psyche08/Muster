# ADR 0508: Run the review agent on a personal machine from a chat

- Date: 2026-12-16
- Status: Superseded by [ADR 0024](../0024-add-ons.md) on 2026-12-18 (was: Accepted; source and tests verified, a live IM push and a live model run not yet done)
- Domain: addons
- Related: [0507](0507-code-review-agent-addon.md) (the review agent addon)

## Context

ADR 0507 added `addons/code-review-agent/` with a Docker sandbox as the
default and JSON output for CI jobs and webhook relays. The owner then
described the actual deployment:

- it runs on the owner's own computer, not on a server;
- an IM bot, which the owner has already written, turns chat messages into
  `review-agent emit ...` calls;
- runs are billed to the plan's monthly API credits (an API key from the
  linked Console organization), which 0507 already defaults to;
- that computer has no Docker, so builds and tests must run directly on it.

The owner asked for a short reply that fits a chat and for results to be
pushed to the IM when a review finishes. A round takes minutes, and events
can wait in the queue for a worker, for another round of the same review or
for next month's credits; nobody is waiting on stdout for those.

Running without Docker also changes what the local backend must guard. In
0507 it passed the agent's whole environment to build commands, which
includes the variable holding the Claude API key, and it offered the model a
"no network, isolated" `sandbox_exec` tool that was neither on the host.

## Decision

- **Chat output.** A global `--format im` (or `REVIEW_AGENT_FORMAT=im`, so
  the bot's command lines need not change) makes `emit`, `worker`,
  `findings`, `status`, `budget` and `retry` print a few lines meant to be
  posted as they are: verdict, new/open/resolved counts and cost, a clipped
  summary, the most severe open findings and the report path. `memory` and
  `sandbox-check` stay JSON. JSON remains the default.
- **Push to the IM.** `[notify] command` is an argv list (never a shell
  line) for the owner's own send program. After the worker handles an event,
  the agent writes the message to its stdin (`format = "im"`, or the outcome
  as JSON with a `text` field) and sets `REVIEW_AGENT_*` variables. An
  event's optional `reply_to` string, opaque to the agent, is passed as
  `REVIEW_AGENT_REPLY_TO` and substituted for `{reply_to}` in arguments, so
  the answer goes back to the chat that asked. `notify.on` filters by kind
  (default: finished rounds, failures, deferrals); deferrals while another
  worker holds the review are never pushed, since they retry in minutes.
  Results of an `emit` that waited are not pushed unless
  `notify.foreground = true`. A failed push is logged and does not fail the
  event. The send program does not receive Claude credentials.
- **Local backend without credentials.** Local commands get only an
  allowlist of variables (`PATH`, `HOME`, locale, toolchain homes, proxies),
  `sandbox.env_passthrough` additions, the project's `env` and `CI=1`.
  Configuration refuses passthrough of the Claude key or token variables.
- **Model-chosen commands off on the host.** `sandbox.allow_exec` now
  defaults to on for Docker and off for the local backend; configured steps
  still run. Tool descriptions state whether commands are isolated.
  Integration profiles require the Docker backend at configuration time.
- **Key from a secret store.** `auth.api_key_command` (for example the macOS
  Keychain's `security find-generic-password -w`) supplies the key when
  `api_key_env` is unset, so it need not sit in a shell profile or a launchd
  plist.
- **Examples.** `examples/personal.toml` (local backend, Keychain key,
  notify), `examples/notify/im-send.sh`, and a launchd agent and a systemd
  user unit for the worker in `examples/service/`.

## Alternatives

- **Make the local backend the default.** It fits this deployment, but
  Docker stays the default so that a new configuration does not run PR code
  on the host without saying so.
- **Detach a background process from `emit`.** It would answer the bot at
  once without a resident worker, but deferred events would still need a
  worker, so a worker service plus `--no-wait` covers both.
- **Push from the bot by polling `events`.** Keeps the agent unaware of the
  IM, but every bot would reimplement polling and state; a send command is a
  smaller contract.
- **macOS `sandbox-exec` profiles for the local backend.** Could restrict
  file and network access, but the tool is deprecated and profiles differ per
  toolchain; left for later.

## Consequences

- The bot can keep calling `emit` and post stdout; with `--no-wait` and a
  `reply_to` it answers at once and the worker pushes the result later.
- The local backend still runs PR code as the owner, with the owner's files
  and network: it remains for trusted repositories only, and the README and
  examples say so. Builds that need other variables must list them.
- Configurations that relied on `sandbox_exec` with the local backend must
  now set `allow_exec = true`.
- Manual prerequisites: store the key in the Keychain (or export it), copy
  and adapt `im-send.sh` to the bot's endpoint, and install the worker
  service.

## Verification

- Source and tests: 38 tests pass on Python 3.11 and 3.13, including chat
  output for every command that renders it, pushes from the worker with
  `reply_to` routing and no Claude key in the send program's environment,
  foreground suppression, budget-deferral pushes, a failing send program,
  `reply_to` validation, the local backend's environment allowlist and
  default `allow_exec`, `api_key_command`, configuration validation and both
  example configurations. `ruff check` passes.
- Not done: a push into a real IM, a live model run, the launchd and systemd
  examples on a real machine (the plist was only parsed), and CI, which did
  not run for 0507.
