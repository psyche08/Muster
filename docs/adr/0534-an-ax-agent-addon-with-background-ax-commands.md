# ADR 0534: An AX agent addon, driving owner-chosen apps through background `muster ax` commands

- Date: 2026-12-18
- Status: Proposed
- Related: [0507](0507-code-review-agent-addon.md) (addon precedent), [0116](0116-failure-screenshot-analysis.md) (write-only key, owner LLM endpoint), [0414](0414-align-accessibility-failures-with-orca-computer-use.md) (D10 amended here), [0528](0528-one-key-sender-and-a-measured-process-route.md) (key sender), [0343](0343-snapshot-first-accessibility-engine.md) (snapshot-first references), [0115](0115-target-scoped-local-input.md) (local input wins), [0131](0131-a-locked-screen-explains-the-missing-windows.md) (locked-screen reads), [0511](0511-standing-unlock-under-the-locked-use-cover.md) (cover)

## Context

The owner asked for an agent that drives desktop apps through
Accessibility. It is to be a dedicated AX agent built on the Claude Agent
SDK, with its API settings configurable. Earlier answers fixed the shape:

- a Python addon like `addons/code-review-agent`, using the Agent SDK;
- its tools are new `muster ax` background commands;
- the API base URL, key and model are set in the Mac app's settings, with
  the key in the Keychain.

What the code has today:

- Muster drives only four profiled desktop apps (Claude, Codex, DeepSeek,
  Orca), each with a pinned signing requirement and its own receipted
  controller. `muster debug ax-dump` and `ax-windows` read any app, but
  they run synchronously on the handler with no guards (no
  `control_guard`, no Locked Use write guard, no signature check).
- ADR 0414 D10 rejected Orca's `computer.*` methods, arbitrary hotkeys
  and LLM-facing indexes, "because they would drive arbitrary apps outside
  `control_guard` and Locked Use".
- The Agent SDK exists only for Python and TypeScript, so the agent loop
  cannot be Shared Rust (the ADR 0507 argument).
- ADR 0116 keeps an owner LLM key write-only: musterd creates a
  login-keychain item, the key is never returned, and a request never
  carries it outside musterd. The Agent SDK's Claude Code child needs an
  endpoint and a credential, so a key handed to the addon would break 0116.
- Every accepted connection on musterd's 0600 socket is the local owner
  (`Principal::Local`); same-user software is out of scope (SECURITY.md
  §2).

## Decision

### D1. Background `muster ax` commands, local only, for owner-chosen apps

A new request `AxRequest` (`muster.proto`), `Access::LocalOnly`, never
forwarded with `--target`. The CLI's `muster ax` subcommands send it and
print JSON. Verbs:

| Verb | CLI | Effect |
| --- | --- | --- |
| `APPS` | `muster ax apps` | Running regular apps: pid, bundle id, name, frontmost, allowed, and why not. Reads nothing inside apps. |
| `SNAPSHOT` | `muster ax snapshot <bundle-id> [--max-nodes N]` | Captures the app's focused window (else main, else first) and returns its nodes with references. |
| `PRESS` | `muster ax press <ref>` | `AXPress` on that element. |
| `FOCUS` | `muster ax focus <ref>` | Writes `AXFocused = true`. |
| `SET_VALUE` | `muster ax set-value <ref> [--text T]` (stdin when omitted) | Writes `AXValue`, then reads it back. |
| `KEY` | `muster ax key <ref> <key>` | One key from `native_key::Key`, through `app_keys::send` (ADR 0528), only when `<ref>` is the app's focused element. |

Every write verb takes `--op <id>` (generated when omitted) and
`--app <bundle-id>`, which, when given, must name the app the reference
was captured in. The reply is an outcome: `applied`, `rejected` (nothing
was done) or `unknown` (it may have been done). A repeated op id returns
the recorded outcome, even after its capture was replaced or the screen
locked, and never acts twice (I4); `unknown` is never retried.

Each command prints one JSON object on stdout. A refusal or a malformed
request prints nothing on stdout, one line on stderr, and exits non-zero.

| Command | stdout |
| --- | --- |
| `apps` | `{"apps": [{"pid", "bundle_id", "name", "frontmost", "allowed", "refused"}]}` |
| `snapshot` | `{"pid", "bundle_id", "capture": "c3", "window", "complete", "nodes": [{"ref": "c3.0", "depth", "role", "subrole", "title", "description", "value", "identifier", "placeholder", "enabled", "focused", "selected", "actions", "secure", "value_settable"}]}` |
| `press`, `focus`, `set-value`, `key` | `{"status": "applied" \| "rejected" \| "unknown", "op_id", "message", "took_foreground", "value", "repeated"}` |
| `session` | `{"base_url": "http://127.0.0.1:<port>", "token", "model", "expires_unix"}` |
| `status`, `config`, `allow`, `remove`, `test`, `clear-key` | `{"supported", "base_url", "model", "auth", "key_stored", "apps", "message"}` |

The settings commands are the CLI face of D3: `config [--base-url U]
[--model M] [--auth x-api-key|bearer] [--key-stdin]`, `allow <bundle-id>…`,
`remove <bundle-id>…`, `test` and `clear-key`.

No coordinate clicks, pointer events, activation, `AXRaise`, menus,
hotkey chords, clipboard or screenshots.

### D2. Admission, all decided in Shared Rust (`muster_agent::ax_agent`)

1. **The owner's app list.** `ax_agent.config.apps` holds bundle ids the
   owner chose, empty by default. It is separate from
   `LocalPolicy.ax_allowlist`, which also admits Locked Use, the scheduler
   and native creation; this list widens none of them.
2. **A fixed deny list** the owner's list cannot override: Muster itself,
   loginwindow, SecurityAgent, System Settings and System Preferences,
   Keychain Access, Passwords, Terminal and other terminals, the password
   managers Orca blocks, and the four profiled provider apps (they keep
   their own receipted controllers, I7 and I9).
3. **Signature.** The process must satisfy
   `identifier "<bundle-id>" and (anchor apple or anchor apple generic)`.
   Ad-hoc and unsigned apps are refused.
4. **Console.** Refused while the screen is locked, while the Locked Use
   cover is up (standing unlock, ADR 0511), and while a Locked Use
   transaction owns the console (`locked_use.writes`). The agent never
   opens a lease.
5. **Accessibility** must be granted to musterd.
6. **Local input wins** (I10, ADR 0115). A write waits up to 3 s for the
   target's input to be quiet, and is refused if the owner touched that app
   since the capture. Keys are refused while a modifier is held.
7. **Secure text is never touched.** A node whose role or subrole is
   `AXSecureTextField`, or that sits under one, has its value withheld
   from snapshots; focus, set-value and key on it are refused.
8. **References.** A reference is `<capture>.<index>`. musterd keeps the
   latest capture of at most 8 apps for 10 minutes. A write re-reads the
   element's role, subrole and identifier and refuses a reference whose
   capture was replaced, expired, or whose element changed (ADR 0343 D4).
9. **Serialization.** Writes take the desktop-tasks turn and the Locked
   Use write guard, and run their AX calls through `control_guard`'s
   blocking work so a relock waits for them to drain.

Snapshots cap at 2,000 nodes by default (at most 4,000) and 5 s, and
truncate each string to 400 characters.

### D3. The LLM endpoint, the key and a loopback gateway

`AxAgentRequest` (LocalOnly, the ADR 0116 shape: `GET`, `SAVE`, `TEST`,
`CLEAR_KEY`) holds:

- the base URL, checked by `muster_agent::vision::checked_base_url`
  (HTTPS, or HTTP to loopback; no credentials, query or fragment);
  default `https://api.anthropic.com`;
- the model, empty for the SDK's default;
- the auth style: `x-api-key` (Anthropic) or `bearer`;
- the app list (D2.1).

The key is write-only in musterd's own login-keychain item
`dev.linsheng.musterd.ax-agent` / `api-key`, never in the kv store, logs
or a reply. Muster.app sends it once in `SAVE`.

The addon never sees the key. `AxAgentRequest` action `SESSION` returns a
loopback endpoint `http://127.0.0.1:<port>` and a random per-session
token (32 bytes, 12 hours). musterd's gateway accepts only requests to
`/v1/...` that carry a live token (in `x-api-key` or
`Authorization: Bearer`), replaces it with the real credential, forwards
to the configured base URL without following redirects, and streams the
reply back. It binds 127.0.0.1 only and starts on the first `SESSION`.

### D4. The addon `addons/ax-agent`

A Python package `ax_agent` (CLI `ax-agent`), depending on no Muster
crate, like ADR 0507.

- `ax-agent run --app <bundle-id> [--max-actions N] [--confirm] "<task>"`
  asks musterd for a session (`muster ax session`), then runs the Agent
  SDK's `query()` with:
  - `tools=[]`, `allowed_tools` = the `mcp__ax__*` tools only, a
    built-in deny list, `permission_mode="dontAsk"`,
    `setting_sources=[]`, and a `PreToolUse` hook that denies any other
    tool;
  - `env`: the loopback `ANTHROPIC_BASE_URL`, the token as the
    credential, `ENABLE_TOOL_SEARCH=false`,
    `CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS=1`,
    `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`; conflicting
    `ANTHROPIC_*` and `CLAUDE_CODE_*` credentials are removed from
    `os.environ` first;
  - `max_turns` and an action budget (default 40 writes).
- The tools are `apps`, `snapshot`, `press`, `focus`, `set_value` and
  `key`. Each runs `muster ax …` (D1) with an allowlisted environment
  and is restricted to the `--app` the owner named. Snapshot text reaches
  the model wrapped as untrusted content.
- `--confirm` asks on the terminal before each write.
- `ax-agent doctor` checks the `muster` CLI, the daemon, the settings and
  the app list.

### D5. Mac settings

An "AX agent" section on the Integrations page (macOS only): base URL,
model, auth style, a write-only key field, Save, Test, Delete key, and
the app list with add and remove. Rust owns the state
(`AxAgentStatus` in the ViewModel); Swift renders it.

### D6. ADR 0414 D10

D10 is amended: arbitrary-app actions are allowed only inside D1 and D2
(local, owner-chosen apps, signature, unlocked and uncovered console,
local input wins, no secure text, snapshot-first references, recorded
outcomes). Hotkey chords, pointer input, clipboard and screenshots stay
rejected.

## Alternatives

- **Give the addon the key** (an env var, a key command, or an RPC that
  returns it). This breaks ADR 0116's write-only rule, and a Python
  interpreter cannot be identified by signature. The gateway keeps the key
  in musterd.
- **musterd spawns the addon and passes the key on a pipe.** The key still
  leaves musterd, into the Claude Code child's environment, and musterd
  would have to supervise a Python runtime.
- **Reuse `ax_allowlist`.** It also admits Locked Use, the scheduler and
  native creation; adding an app for the agent would widen those.
- **Reuse `DeviceDebug` as the transport.** It blocks a handler worker and
  applies no guards.
- **Orca's tool surface** (coordinate clicks, hotkeys, paste, screenshots,
  tree diffs). Rejected for the reasons in 0414 D10; the agent gets the
  smallest set of background actions.

## Consequences

- An LLM can drive apps the owner listed, in the background, without
  activating them, while the Mac is unlocked and uncovered and the owner
  is not using that app.
- Text read from those apps goes to the configured endpoint. The settings
  page says so.
- Prompt injection from app content can steer actions within the listed
  apps. The deny list, the action budget and `--confirm` limit the
  damage; none removes it.
- Any same-user process can call `muster ax` and the gateway (with a
  token from the socket), as it can every LocalOnly request today.
- macOS only in this build; other platforms answer Unavailable.

## Verification

To be filled in.
