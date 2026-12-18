# ADR 0534: An AX agent addon, driving owner-chosen apps through background `muster ax` commands

- Date: 2026-12-18
- Status: Superseded by [ADR 0024](../0024-add-ons.md) on 2026-12-18 (was: Accepted; source and tests verified, device acceptance pending)
- Domain: addons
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
| `SNAPSHOT` | `muster ax snapshot <bundle-id> [--max-nodes N]` | Captures the app's focused window (else main, else first) and returns its nodes with references. `complete` is false when the walk hit its node or time cap or could not read a node or a child list. |
| `PRESS` | `muster ax press <ref>` | `AXPress` on that element. |
| `FOCUS` | `muster ax focus <ref>` | Writes `AXFocused = true`. |
| `SET_VALUE` | `muster ax set-value <ref> [--text T]` (stdin when omitted) | Writes `AXValue`, then reads it back; `value_read` says whether it could. |
| `KEY` | `muster ax key <ref> <key>` | One key from `native_key::Key`, through `app_keys::send` (ADR 0528), only when `<ref>` is the app's focused element. |

Every write verb takes `--op <id>` (generated when omitted) and
`--app <bundle-id>`, which, when given, must name the app the reference
was captured in; the addon always gives it. The reply is an outcome:
`applied`, `rejected` (nothing was done) or `unknown` (it may have been
done). A repeated op id returns the recorded outcome, even after its
capture was replaced or the screen locked, and never acts twice (I4);
`unknown` is never retried. `UNKNOWN` is the zero value of
`AxOutcome.Status`, so a status left unset, or one a reader does not
know, reads as `unknown`, never as done; the CLI prints `unknown` for a
reply that carries no outcome at all.

What an outcome means is decided in Shared Rust:

- Press, focus and value writes wait up to ADR 0414's delivery timeout
  (1.5 s), and an Accessibility error is classified by 0414 D1's
  `failure::classify_status`: only the errors it counts as refused
  (`API_DISABLED`, `INVALID_ELEMENT` and its `ACTION_UNSUPPORTED`) are
  `rejected`; every other error is `unknown`.
- A value write that succeeded but could not be read back is `applied`
  with `value_read: false` and says so; one whose read-back differs from
  the text says that.
- A write that musterd fails on after the AX call began (the worker
  panicked or was cancelled) is `unknown` ("musterd failed while the
  action ran"), never a plain error that reads as nothing done. One that
  fails before it is a refusal.
- A key sent through the target process (ADR 0528's process route) is
  `applied`. A key that went through `AXUIElementPostKeyboardEvent` is
  `applied` only when the app was frontmost; to an app in the background
  it is `unknown`, because 0528 measured that route delivering nothing to
  background AppKit windows (`ax_agent::key_sent`).

Each command prints one JSON object on stdout. A refusal or a malformed
request prints nothing on stdout, one line on stderr, and exits non-zero.
A write verb whose connection to musterd closed after the request was
sent exits 3 with the op id on stderr: the outcome was lost, the write
may have happened, and the caller must snapshot rather than retry.

| Command | stdout |
| --- | --- |
| `apps` | `{"apps": [{"pid", "bundle_id", "name", "frontmost", "allowed", "refused"}]}` |
| `snapshot` | `{"pid", "bundle_id", "capture": "c3", "window", "complete", "nodes": [{"ref": "c3.0", "depth", "role", "subrole", "title", "description", "value", "identifier", "placeholder", "enabled", "focused", "selected", "actions", "secure", "value_settable"}]}` |
| `press`, `focus`, `set-value`, `key` | `{"status": "applied" \| "rejected" \| "unknown", "op_id", "message", "took_foreground", "value", "value_read", "repeated"}` |
| `session` | `{"base_url": "http://127.0.0.1:<port>", "token", "model", "expires_unix"}` |
| `status`, `config`, `allow`, `remove`, `test`, `clear-key`, `end-session` | `{"supported", "base_url", "model", "auth", "key_stored", "apps", "message", "settings": "readable" \| "store_failed" \| "unknown_form" \| "unknown"}` |

Any `settings` but `"readable"` (`"unknown"` is a value this build does
not know) comes with empty fields, which are not the defaults; `settings`
means something only when `supported` is true.

The settings commands are the CLI face of D3: `config [--base-url U]
[--model M] [--auth x-api-key|bearer] [--key-stdin]`, `allow <bundle-id>…`,
`remove <bundle-id>…`, `test`, `clear-key`, and `end-session`, which
reads a session token from stdin. `--key-stdin` with nothing on stdin is
refused rather than saving an empty key.

A snapshot sets `AXManualAccessibility` on the app, once per process
(a pid with its start time, so a reused pid is a new process), so
Chromium and Electron apps expose their web contents. A set that fails is
tried again on the next snapshot; an app that answers that it has no such
attribute is not asked again. This is a write the app keeps until it
quits: it goes on building its accessibility tree, as it does for a
screen reader. It moves no focus and shows nothing.

Text and action names are read from Core Foundation as UTF-16, and an
unpaired surrogate (an app that cut text in the middle of a pair)
becomes U+FFFD rather than failing the read.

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
   target's input to be quiet, then is refused with nothing done; it is
   also refused if the owner touched that app since the capture. A
   snapshot keeps the app's input sampled for as long as a write may name
   its capture (`local_input::keep_until`), so input elsewhere is still
   told apart from input to the app after ADR 0115's 20 s watch. Keys are
   refused while a modifier is held.
7. **Secure text is never touched.** A node whose role or subrole is
   `AXSecureTextField`, or that sits under one, has its value withheld
   from snapshots; focus, set-value and key on it are refused.
8. **References.** A reference is `<capture>.<index>`. musterd keeps the
   latest capture of at most 8 apps for 10 minutes. Capture ids start at
   a random point below 2^24 each time musterd starts, so a reference
   kept from before a restart names no capture of this run. A write
   re-reads the element's role, subrole and identifier and refuses a
   reference whose capture was replaced, expired, or whose element
   changed (ADR 0343 D4).
9. **Serialization.** A repeated op id is answered at once, before the
   write waits for anything. Other writes take the desktop-tasks turn
   and the Locked Use write guard, read the app list again after the
   wait, and run their AX calls through `control_guard`'s blocking work
   so a relock waits for them to drain.

Snapshots cap at 2,000 nodes by default (at most 4,000) and 5 s, and
truncate each string to 400 characters.

### D3. The LLM endpoint, the key and a loopback gateway

`AxAgentRequest` (LocalOnly, the ADR 0116 shape: `GET`, `SAVE`, `TEST`,
`CLEAR_KEY`, plus `SESSION`, `END_SESSION`, `ALLOW` and `REMOVE`) holds:

- the base URL, checked by `muster_agent::vision::checked_base_url`
  (HTTPS, or HTTP to loopback; no credentials, query or fragment);
  default `https://api.anthropic.com`;
- the model, empty for the SDK's default;
- the auth style: `x-api-key` (Anthropic) or `bearer`;
- the app list (D2.1).

`SAVE` sets only the fields it carries (base URL, model and auth style
are `optional`; an empty base URL is the default) and the key when one
is given, and never the app list; `ALLOW` and `REMOVE` add or take away
only the apps they name. A change therefore never undoes a field it does
not carry (the Mac page's one exception is in D5). Every action but
`GET`, `TEST` and `END_SESSION` runs under one settings lock in musterd,
so two changes, or a change and a new session, never interleave. A change
(`SAVE`, `CLEAR_KEY`, `ALLOW`, `REMOVE`) runs in a task of its own that
holds the lock until its last keychain call has returned: when its client
gives up while a keychain dialog is up, the request is dropped but the
change still runs to its end, so no later change or session runs in
between and none of its steps is skipped. A change or a new session
answers with the settings it leaves, read before the lock passes on, so
its reply never pairs its own message with a later change's settings.
`END_SESSION` takes no lock, so a change waiting on a keychain dialog
never keeps a run from ending its session. `TEST` reads the settings and key as one
pair under the lock and probes after letting it go; a key read that needs
the owner (a locked keychain) is asked for outside the lock, and its
answer is used only if the endpoint and auth style are still the same.
`TEST` reports a missing key or an invalid base URL as such, and a
non-2xx answer by its status.

Settings that cannot be read (a store error, or a record this build
cannot decode) are never taken for the defaults: a change built on the
defaults would overwrite the stored endpoint and app list, and a session
would pair the stored key with the default endpoint. Every action that
needs them (`SAVE`, `ALLOW`, `REMOVE`, `SESSION`, `TEST` and every
`muster ax` command) is refused before it does anything, and says so.
`GET` answers with no settings, `AxAgentStatus.settings` saying which
failure it was (`STORE_FAILED` or `UNKNOWN_FORM`) and a message saying
why. Empty fields are not the defaults, so the Mac page loads none of
them into what it shows or sends back, offers no Save, Test or Add while
they cannot be read, and explains why; `END_SESSION` and `CLEAR_KEY`,
which need no settings, run and say what they did and that the settings
could not be read. A record this build cannot decode (one a later build
wrote, or a damaged one) is reset to the defaults by `CLEAR_KEY` once the
key is gone: with no key, the defaults pair no key with an endpoint and
allow no app, and the owner can save again. The page offers that reset
as Reset AX Agent Settings, with or without a stored key. A failing store
is never reset.

A key stays with the endpoint it was saved for. A `SAVE` that moves the
API root while a key is stored, and carries no new key, is refused ("A
new API base URL needs its API key"), so an endpoint the owner typed by
mistake, or one another process set, never receives the old key. Roots
are compared as the gateway uses them (parsed, without a trailing slash),
so another spelling of the same root is no move. A `SAVE` first ends the
sessions it affects, then, when the root moves, deletes the stored key
(without first asking whether there is one, which a locked keychain
cannot answer; if it cannot be deleted, nothing is saved), then writes
the settings, and stores the new key last; if the key cannot be stored,
the settings are put back and a deleted key stays deleted.
Wherever this stops (a keychain failure, musterd quitting), no stored
state pairs the old key with the new endpoint, and no session outlives
the change. `CLEAR_KEY` likewise ends every session before it deletes
the key.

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

- **Paths.** A path is forwarded only when it starts with `/v1/`, holds
  only unreserved and sub-delimiter ASCII other than `;` (no percent
  escapes, backslashes, spaces or path parameters, which some servers
  read as `..;` = `..`) and has no segment that starts with `.`. The upstream
  URL is then parsed and must keep the base URL's scheme, host and port,
  sit under its path's `/v1/`, and carry no user info; otherwise the
  request is refused.
- **Sessions.** `END_SESSION` ends the session its token names; the addon
  ends its own when a run or doctor check is over. At most 32 sessions
  live at once; opening one more ends the session used least recently.
  Expired sessions are dropped whenever one opens or ends.
  Saving a new key, base URL or auth style, or deleting the key, ends
  every session; a new model name does not.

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
  `key`. Each runs `muster ax …` (D1) with an allowlisted environment and
  is restricted to the `--app` the owner named. A bundle id follows
  musterd's rule, except that one starting with `-` is refused so it is
  never read as an option. Snapshot text reaches the model wrapped as
  untrusted content. Invisible characters are removed by Unicode category
  (control, format, surrogate, private-use and unassigned code points,
  line and paragraph separators, variation selectors, fillers and the
  other default-ignorable characters). Free text is double-quoted with
  `\`, `"` and newlines escaped, and a character whose own NFKC form holds
  `"` or `\` (`＂`, `＼`) is written `\u{XXXX}`; roles, subroles and action
  names are unquoted words in which `"`, `[`, `]` and `\`, and what folds
  to them, become `'`, `(`, `)` and `|`, so no escape stands outside the
  quotes. A field holds at most 160 characters (80 for a placeholder or
  identifier) between its quotes, escapes counted, and is never cut inside
  an escape. A line over 400 characters keeps the reference, role and
  flags and its fields in order while they fit; the first that does not
  fit is cut short, or left out when little room is left, no field after
  it is shown, so a placeholder never stands where a value was left out,
  and ` …` before the flags marks the line as shortened. A closing tag
  left in the text (`<`, `/` and the letters of `untrusted` in any case,
  with anything but ASCII letters, digits and `<` between them, a
  `\u{XXXX}` escape counting as one such character) is neutralized with a
  backslash before its `/`, which never splits an escape and matches in
  linear time. It is looked for in the text as it is and in a fold in
  which each character takes its own NFKC form, U+2039, U+27E8, U+3008 and
  U+2329 count as `<`, and U+2215, U+2044 and U+29F8 as `/` (full-width,
  small, mathematical and circled forms and ligatures are caught), and a
  character whose form holds an ASCII digit or letter not in `untrusted`
  (`①`, `ⓐ`) keeps its own form, so it stays a gap; one whose form is a
  `d` followed by more (`ǳ`, `ǆ`) is taken for a gap or for the tag's last
  letter, whichever matches; the backslash goes into the text, whose
  characters are otherwise left as the app wrote them. Letters whose NFKC
  form is not a Latin letter (Cyrillic, Greek or Armenian look-alikes,
  precomposed accented letters) and other look-alike angle brackets and
  slashes are not folded, so a tag spelled with them is not caught. The
  system prompt explains the escapes.
- `set_value` refuses text that is not valid Unicode (a lone surrogate)
  before asking the owner or spending the budget, and the text goes to
  the CLI as strict UTF-8.
- `--confirm` asks on the terminal before each write and shows what it
  would do in full; a value longer than 4,000 characters is refused
  under `--confirm` rather than approved from a preview.
- A snapshot is returned in pages of about 40,000 characters, so one
  tool result stays within Claude Code's MCP output limit, which the run
  sets to at least 50,000 tokens (a higher inherited value stays); later pages
  come from the same capture without reading the app again. Generic
  actions (`AXShowMenu`, `AXScrollToVisible`, `AXRaise`) are left out of
  the listing.
- The Claude Code child runs with `CLAUDE_CONFIG_DIR` in the run's
  temporary directory, so its transcript (snapshots, typed text) and any
  user hooks or MCP servers stay out of the run, and the transcript is
  deleted with the directory. `NO_PROXY` covers the loopback gateway.
- A write interrupted while in flight (Ctrl-C, a cancelled task, a CLI
  killed by a signal) is recorded as `unknown`, and so is a write whose
  CLI exits 3 (its reply was lost, D1).
- SIGTERM and SIGHUP stop a run the way Ctrl-C does, and the run exits
  128 plus the signal's number. A signal after the agent has finished
  does not change its result or the exit code (a Ctrl-C while asyncio is
  still closing only cuts that short). Once the agent has stopped,
  further signals are ignored until the temporary directory is deleted,
  the summary printed and the session ended.
- `ax-agent doctor` checks the `muster` CLI, the daemon, the settings and
  the app list.

### D5. Mac settings

An "AX agent" section on the Integrations page (macOS only): base URL,
model, auth style, a write-only key field, Save, Test, Delete key, and
the app list with add and remove. Rust owns the state
(`AxAgentStatus` in the ViewModel); Swift renders it. Adding or removing
an app sends `ALLOW` or `REMOVE` with that app alone; the app core strips
every other field from them. Save sends the fields the owner edited and,
once, the key; a Save with a key also sends the API URL and auth style
the page shows (below). A field the owner has not edited follows each
new status; an
edited one keeps the typing until a status holds that value (an empty
API URL matches the default one), so a refused Save leaves it next to its
error. A typed key is sent with the API URL and auth style the page
shows, edited or not, so it is stored for the endpoint the owner saw even
if another client moved it since; that Save replaces such a move. A key
field holding only white space is no key, as musterd reads it. After a
failed request other than `GET`, the app core reads the settings again
and shows them next to the failure, so a key deleted before the failure
(a moved root, D3) no longer reads as saved. A status whose settings
could not be read (D3) changes no field: the page keeps what it last
loaded (and shows no fields if it loaded none), disables the fields,
Save, Test and Add, hides the empty-list hint, and shows the message; when the record is in a form this build
cannot decode it offers Reset AX Agent Settings (`CLEAR_KEY`) in place of
Delete key. The app core refuses
`SESSION` and `END_SESSION` from the shell: they are the addon's.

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
- A snapshot leaves Chromium and Electron apps building their
  accessibility tree until they quit (D1), which costs them some memory
  and CPU.
- `failure::classify_status` names `-25205` `ACTION_UNSUPPORTED`;
  `AXError.h` calls `-25205` `kAXErrorAttributeUnsupported` and `-25206`
  `kAXErrorActionUnsupported`. The agent follows 0414 as written, so a
  press that meets `-25206` is `unknown`, not `rejected`. A write checks
  first that the element offers the action, so this should be rare;
  correcting the table belongs to 0414.
- A key to an app in the background is often `unknown` (D1); the agent
  must snapshot again to see whether it landed.
- macOS only in this build; other platforms answer Unavailable.

## Verification

Source and unit tests, on a development Mac:

- `cargo test --offline --workspace --no-fail-fast`, after rebasing on
  `main`: 3262 passed, 43 ignored, 1 failed. The failure is
  `monitors_helper::reports_name_and_point_size_for_every_online_display`,
  which needs a display this run's session could not read; it fails the
  same way without this change. In a run before the rebase, two
  `muster-net` relay tests failed once each under the parallel load; they
  passed alone (one of them five times out of five) and the whole
  `muster-net` library passed with `--test-threads=1`. This change does
  not touch `muster-net` or anything it depends on. The AX agent's own
  tests:
  - `muster_agent::ax_agent` (14): admission against the owner's list and
    the deny list, bundle ids that cannot escape the code requirement,
    reference round trips, secure text that has no value and takes no
    write, the one-change-at-a-time list, op ids that act once, and the
    gateway forwarding only the versioned API without the caller's
    credentials.
  - `musterd::ax_agent` (17): nothing runs while locked, covered or under
    Locked Use; unlisted, denied or unsigned apps are never read; the
    owner's input since the snapshot stops a write; a changed element or a
    stale capture is refused; an ambiguous result is `unknown` and never
    repeated; settings that cannot be read are never taken for the
    defaults, and deleting the key keeps settings that can be read. The
    tests keep the key in memory and never touch the Keychain item.
  - `musterd::ax_gateway` (3): a session token is swapped for the owner's
    key; no token, a wrong path or a browser gets nothing; a full gateway
    ends the session used least recently.
  - `muster_cli::ax` (4), including the JSON keys the addon reads and a
    missing or unknown status that reads as `unknown`.
  - `muster_app_core::update::ax_agent` (9), the settings page's update
    and projection.
  - `muster_platform::macos::ax_agent` (2 run, 1 ignored; see below).
- `cargo clippy --tests` with `-D warnings`, and `cargo fmt --check`, on
  muster-agent, muster-platform, musterd, muster-cli and muster-app-core:
  clean.
- `addons/ax-agent`, `pytest` under Python 3.12: 84 passed,
  2 skipped. The two skipped tests import `claude_agent_sdk`, which was
  not installed here; the rest use a fake `muster` executable and a
  scripted agent, with no model call and no credentials. Mutation checks:
  with `prompts.py` from earlier review rounds, the tests for long lines,
  look-alike closing tags, a tag that holds one d-form (`ǳ`, `ǆ`, `㏈`) as
  a gap and another as its last letter, and escapes in roles fail. A
  comparison with five earlier versions over 481,440 generated
  closing-tag spellings found no position an earlier version neutralized
  that this one does not, no backslash anywhere but before a character
  that is or folds to `/`, and running time linear in the input; all
  11,900 spellings with a d-form as a gap and any ending were caught.
- `MusterCoreTests` (`xcodebuild test`, macOS): 393 tests passed,
  including the 10 in `AxAgentSettingsTests` (drafts that keep the
  owner's edits, unreadable settings that change nothing) and the
  settings navigation tests. This and the builds below ran before the
  rebase on `main`, which changed no Swift or proto file.
- `scripts/check-i18n.py` reports the same 22 problems as `main`;
  `scripts/check-layers.py`, `scripts/check-public-content.py` and
  `git diff --check` pass.

Builds:

- `muster-ffi` (debug) and the `MusterUI` scheme for macOS and iOS
  (`xcodebuild build`, generic destinations): succeeded.
- The Swift protos were regenerated with `scripts/gen-protos.sh`. The
  HarmonyOS protos were not: HarmonyOS sends no AX request, and its
  generated code already leaves out other messages it does not use, such
  as `agent_handoff`.

Signing, installation and runtime: not done. No build of this change was
signed, installed or run as an app.

Device acceptance: none.

- No `muster ax` command ran against a real app, and the addon never ran
  a live agent: the Claude Agent SDK was not installed and no endpoint or
  key was configured.
- The ignored test
  `muster_platform::macos::ax_agent::captures_the_frontmost_window` was
  not run: it sets `AXManualAccessibility` on whatever app is
  frontmost, and that app was the owner's own.
- The paired Agent harness (`tests/harness`) was not run: its AX rows
  drive the Claude and Codex apps through the installed viewer, and no
  build of this change was installed.

Not verified:

- `ruff`, which the `ax-agent` CI workflow runs, was not run here.
- Windows and Linux: nothing was built or run there. On those platforms
  `muster ax` and the settings are meant to answer that the feature is
  macOS only; the unit tests ran on macOS.
- The Mac settings page on a device: only its draft logic is unit tested.

The change went through nine rounds of adversarial review by separate
agents, each finding checked by a second agent before it was fixed; the
fix for the ninth round's one finding (`ǆ` and its capitals) was checked
by the scripts above, not by a tenth round.
