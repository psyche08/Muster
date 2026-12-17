# ax-agent

An agent that does a task in one macOS app for you, in the background,
through Accessibility. It is built on the
[Claude Agent SDK](https://code.claude.com/docs/en/agent-sdk/overview) and
kept as an addon beside Muster
([ADR 0534](../../docs/adr/0534-an-ax-agent-addon-with-background-ax-commands.md)).
It does not depend on any Muster crate: its only tools are the
`muster ax` background commands, run through the `muster` CLI.

- **One app per run**: you name the app with `--app`; every tool acts on
  that app only.
- **Background only**: no app is launched or brought to the front, and
  there are no pointer clicks, hotkey chords, clipboard or screenshots. The
  agent reads the app's focused window as a list of elements and acts on
  them with AXPress, AXFocused, AXValue and single keys.
- **No key in the addon**: the API base URL, model and key are set in
  Muster's settings, and the key stays in musterd. The addon gets a
  loopback endpoint and a short-lived token from musterd, which forwards the
  agent's requests to your endpoint with the real key.
- **Bounded**: an action budget (40 writes by default), a turn limit, and
  `--confirm` to approve each write at the terminal.

## Install

```sh
cd addons/ax-agent
python3 -m venv .venv && . .venv/bin/activate
pip install -e '.[test]'
```

Requires Python 3.11+ and a Mac running Muster (musterd with Accessibility
granted). The SDK package bundles the Claude Code binary it drives.

The addon finds the `muster` CLI at `$MUSTER_CLI`, else `muster` on `PATH`,
else `/Applications/Muster.app/Contents/Helpers/muster`.

## Setup

In Muster on the Mac, open the Integrations page and its **AX agent**
section:

1. **Base URL**: the API root, `https://api.anthropic.com` by default, or
   any Anthropic-compatible endpoint (HTTPS, or HTTP to loopback).
2. **Model**: leave it empty for the SDK's default model, or enter a model
   id your endpoint serves. `ax-agent run --model` overrides it per run.
3. **Auth style and key**: `x-api-key` (Anthropic) or `bearer`, and the key.
   The key is write-only: it is kept in musterd's login-keychain item and is
   never shown again or returned to any client. **Test** checks the
   endpoint.
4. **Apps**: the bundle ids the agent may act on. The list is empty by
   default. You can also add an app from a shell:
   `muster ax allow <bundle-id>`.

Some apps can never be added: Muster itself, the login window and security
dialogs, System Settings, Keychain Access and Passwords, terminals, password
managers, and the provider apps Muster drives itself (ADR 0534 D2). An app
must also be signed (ad-hoc and unsigned apps are refused).

Then check everything with:

```sh
ax-agent doctor --app com.example.notes
```

`doctor` prints one JSON object with a check per item: the `muster` CLI,
the session (daemon, endpoint and key; this mints a session token, which
it never prints), the app (running and allowed), the apps that are running
and allowed, the SDK, and which credential variables in your shell `run`
will remove. It exits 0 when every check passes, else 1.

## Usage

```sh
ax-agent run --app <bundle-id> [--max-actions N] [--max-turns N] [--confirm] [--model M] "<task>"
```

```sh
# Start the app yourself first; the agent never launches or activates apps.
ax-agent run --app com.example.notes "Rename the open note to 'Weekly plan'"
ax-agent run --app com.example.notes --confirm --max-actions 5 "Tick the first three items in the list"
ax-agent run --app com.example.notes --max-actions 0 "Summarize what the open window shows"
```

| Option | Meaning |
| --- | --- |
| `--app` | The app's bundle id. It must be running and on your app list. |
| `--max-actions` | Most writes (press, focus, set_value, key) in the run, default 40; `0` makes the run read-only. Every write that reaches musterd counts, rejected ones too. |
| `--max-turns` | Most agent turns, default `2 * max-actions + 10`. |
| `--confirm` | Ask `y/N` on the terminal before each write. Without a terminal on stdin the run stops before the agent starts (exit 2). |
| `--model` | The model id for this run; default the model in Muster's settings, else the SDK's default. |

Progress lines go to stderr. At the end a JSON summary goes to stdout:

```json
{
  "ok": true,
  "exit_code": 0,
  "app": "com.example.notes",
  "model": null,
  "result": "Renamed the note to 'Weekly plan' and checked the title in a new snapshot.",
  "subtype": "success",
  "stopped_by": null,
  "actions": [
    {"tool": "set_value", "ref": "c2.14", "op_id": "…", "status": "applied", "message": "",
     "took_foreground": false, "repeated": false, "chars": 11}
  ],
  "outcomes": {"applied": 1, "rejected": 0, "unknown": 0, "error": 0},
  "refused": {},
  "actions_used": 1,
  "max_actions": 40,
  "snapshots": 3,
  "turns": 6,
  "cost_usd": 0.03,
  "duration_ms": 21450,
  "session_id": "…",
  "errors": []
}
```

The text the agent typed is not in the summary, only its length (`chars`).
`outcomes` counts what musterd answered: `applied`, `rejected` (nothing was
done), `unknown` (it may have been done; it is never retried) and `error`
(the command failed or was refused). `refused` counts writes the addon
stopped before musterd: `budget`, `stale_ref`, `unknown_ref`, `no_snapshot`,
`invalid_ref`, `secure`, `declined` and `no_terminal`. `cost_usd` is the SDK's
own estimate, `null` when it reports none.

Exit codes: `0` the agent finished; `1` the agent run failed (for example
the endpoint refused the request); `2` usage or setup error before the agent
started (no `muster` CLI, no session, the app not running or not allowed, the
SDK not installed, `--confirm` without a terminal); `3` stopped at a limit
(max turns, or the action budget ran out while the agent still wanted to
act); `130` interrupted. The summary is printed in every case once the agent
has started.

## How a run works

1. Credential and endpoint variables are removed from the process
   environment (`ANTHROPIC_*`, `CLAUDE_CODE_OAUTH_TOKEN`,
   `CLAUDE_CODE_USE_*` provider switches, `AWS_BEARER_TOKEN_BEDROCK` and the
   like), so nothing in your shell can override the session.
2. `muster ax session` returns `http://127.0.0.1:<port>`, a token and the
   configured model. The addon refuses any endpoint that is not loopback.
3. `muster ax apps` must show the app running and allowed.
4. The agent runs with six tools in the MCP server `ax`:

   | Tool | Command | Notes |
   | --- | --- | --- |
   | `apps` | `muster ax apps` | Reports only the run's app. |
   | `snapshot` | `muster ax snapshot <app> [--max-nodes N]` | No app argument: always the run's app. |
   | `press` | `muster ax press <ref> --op <id>` | AXPress. |
   | `focus` | `muster ax focus <ref> --op <id>` | AXFocused. |
   | `set_value` | `muster ax set-value <ref> --op <id>` | The text goes on stdin and is read back. |
   | `key` | `muster ax key <ref> <key> --op <id>` | tab, space, arrows, return, escape or backspace, to the focused element. |

   A snapshot reaches the model as one line per element, for example
   `[c3.12] AXButton "Save" desc="Saves the note" (AXPress) [focused]`,
   inside an `<untrusted>` block. Structural elements with no text, state or
   actions are left out of the listing.
5. Every write gets a fresh op id, so musterd never applies one twice, and
   must use a reference from the latest snapshot taken after the previous
   write.

## Security model

- **What reaches the endpoint**: the task, the system prompt, and
  everything the agent reads from the app: window titles, labels, values
  and identifiers of the captured window (secure text values are withheld
  by musterd and dropped by the addon too). It goes to the base URL in your
  settings, through musterd. Use an endpoint you trust with that content.
- **No key in the addon**: the addon never reads an API key. It holds only
  the loopback session token, which is valid for 12 hours at most and only
  at musterd's gateway. `muster ax` children get a short allowlisted
  environment (`PATH`, `HOME`, `USER`, `LANG`, `LC_*`, `TMPDIR` and
  `MUSTER_*` names that do not look like secrets), never the token.
- **Prompt injection**: app content is untrusted. It is wrapped as data, with
  newlines, quotes and control characters escaped so it cannot fake an
  element, a reference or the end of the block, and the system prompt tells
  the agent not to follow instructions in it. That lowers the risk and does
  not remove it: a document or message in the app can still steer the agent
  within that app. The limits below bound what it can do.
- **Tool lockdown**: no built-in tool is loaded (`tools=[]`); only the six
  `mcp__ax__*` tools are allowed; Bash, file, web, agent, skill and other
  built-in tools are on a deny list; `permission_mode="dontAsk"` denies
  anything else; `setting_sources=[]` loads no settings, hooks, skills,
  plugins or CLAUDE.md; `--strict-mcp-config` loads no other MCP server; a
  `PreToolUse` hook denies every tool that is not an AX tool. The working
  directory is an empty temporary directory.
- **One app, fresh references**: tools are bound to `--app`; writes refuse
  references from older snapshots and secure text. musterd checks again:
  the owner's list and the fixed deny list, the app's signature, an unlocked
  and uncovered screen, no recent owner input in that app, and that the
  element has not changed since the capture.
- **Budget and confirmation**: `--max-actions` caps writes and `--max-turns`
  caps the conversation. `--confirm` shows each write (with app and model
  text sanitized for the terminal) and needs a `y`. The system prompt also
  forbids sending, buying, paying, deleting or accepting terms unless the task
  says so, and typing passwords.
- **Same-user software**: any process running as you can call `muster ax`
  and mint a session token, as with every local-only Muster command
  (ADR 0534 Consequences).

## Tests

```sh
pip install -e '.[test]' && pytest
```

The suite needs no model, Mac or Muster. A fake `muster` executable (a
Python script driven by a scenario file) stands in for the CLI, and a
scripted runner plays the model by calling the tools. It covers CLI
parsing and exit codes, the environment scrub, the session and endpoint
checks, the `muster ax` JSON parsing and error handling (refusals, malformed
output, timeouts, missing binary), the child environment allowlist,
reference binding and staleness, secure text, the action budget,
`--confirm` with and without a terminal, op ids, snapshot formatting and
escaping, the `PreToolUse` hook, `doctor`, and a complete `run` end to end.
With the SDK installed it also checks the SDK options and the MCP server.

Not covered: a real model, the real `muster ax` commands and musterd's
gateway, and Accessibility on a Mac. Those need an installed Muster with the
AX agent configured.
