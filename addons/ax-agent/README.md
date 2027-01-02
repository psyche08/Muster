# ax-agent

Decisions: [ADR 0024](../../docs/adr/0024-add-ons.md).

An agent that does a task in one macOS app for you, in the background,
through Accessibility. It is built on the
[Claude Agent SDK](https://code.claude.com/docs/en/agent-sdk/overview) and
kept as an addon beside Muster
([ADR 0024](../../docs/adr/0024-add-ons.md)).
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
- **Nothing kept**: the run's working directory and Claude Code's
  configuration directory, which holds the transcript, are one temporary
  directory deleted when the run ends, and the gateway session is ended.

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

For a [managed model route](../../docs/MODEL_GATEWAY.md), select a group
under Agent with a tool-capable Messages or Chat member. Use its saved
logical model. Passing a different model to the lease is refused. Image
recovery also needs a member configured for images. All existing app and
operation restrictions still apply.

To use a named gateway, open Settings → Agent → API gateways,
add a root and key, then choose the gateway and model for AX agent.
Choose the x-api-key option for an Anthropic key, or leave it off for
bearer authentication. This choice takes precedence for new sessions.
Manage allowed apps in **Settings → Agent**. Select **Custom endpoint** and save the gateway settings to use the
standalone endpoint below.

In the experimental GPUI viewer, use **Settings → Models & translation**
for the AX route, model and named gateway authentication style. Choose
**Custom endpoint** there and save to edit the standalone model, root and
key in **Settings → Integrations → AX Agent**. This page also controls the
app list and the optional recovery image on supported local hosts. Review
the confirmation before testing an endpoint or changing access. The viewer
does not run the add-on or request a session token.

In Muster on the Mac, open **Settings → Agent**. The optional window
image switch is for [native recovery](../../docs/AGENT_CONTROL_DESIGN.md#native-ax-agent-recovery)
only. It does not provide a screenshot tool to this add-on.

1. **Base URL**: the API root, `https://api.anthropic.com` by default, or
   any Anthropic-compatible endpoint (HTTPS, or HTTP to loopback). Enter
   the root without `/v1`; Muster adds it, and takes a final `/v1` off when
   you save.
2. **Model**: leave it empty for the SDK's default model, or enter a model
   id your endpoint serves. `ax-agent run --model` overrides it per run.
3. **Auth style and key**: `x-api-key` (Anthropic) or `bearer`, and the key.
   The key is write-only: it is kept in musterd's login-keychain item and is
   never shown again or returned to any client. **Test** checks the
   endpoint.
4. **Restrict AX Agent to listed apps** is off by default. The add-on
   may read and operate any eligible app you target. Its window text can
   reach the selected gateway. Turn the switch on to allow only the saved
   bundle IDs. An empty active list blocks every app. Changes apply
   immediately. Switching off preserves the list. Older populated lists
   remain active. `muster ax allow <bundle-id>` edits the list without
   changing the switch.

Muster can use a managed route with tool support on this Mac. For a standalone
Magpie server, **Use Magpie** fills in its local address and a placeholder key.
Save a real key if required and choose **Test** before starting the agent.

Some apps can never be added: Muster itself, the login window and security
dialogs, System Settings, Keychain Access and Passwords, terminals, password
managers, and the provider apps Muster drives itself ([ADR 0024](../../docs/adr/0024-add-ons.md) §4). An app
must also be signed (ad-hoc and unsigned apps are refused).

Then check everything with:

```sh
ax-agent doctor --app com.example.notes
```

`doctor` prints one JSON object with a check per item: the `muster` CLI,
the session (daemon, endpoint and key; this opens a gateway session, never
prints its token, and ends it right after with `muster ax end-session`),
the app (running and allowed), the apps that are running and allowed, the
SDK, and which credential variables in your shell `run` will remove. It
exits 0 when every check passes, else 1.

## Which Accessibility backend

musterd reads and acts on the app through Cua Driver's Accessibility code by
default, and keeps its own as a second backend. If an app behaves worse than
it did before, go back without restarting anything:

```sh
muster debug ax-backend native   # Muster's own code
muster debug ax-backend status   # which one is in use, and any fallbacks
muster debug ax-backend auto     # this build's default (Cua)
```

The choice is kept over restarts. Take a new snapshot after a change: a
reference from the other backend is refused as stale.

A Chromium app's page contents appear in the first snapshot, which can take
about two seconds longer than later ones. The app then keeps its full
accessibility tree until it quits, which costs it some memory and time.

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
| `--app` | The app's bundle id. It must be running and allowed by the current settings. |
| `--max-actions` | Most writes (press, focus, set_value, key) in the run, default 40; `0` makes the run read-only. Every write that reaches musterd counts, rejected ones too. |
| `--max-turns` | Most agent turns, default `2 * max-actions + 10`. |
| `--confirm` | Ask `y/N` on the terminal before each write. For `set_value` the whole text is shown, escaped, with its length; text over 4,000 characters is refused without asking. Without a terminal on stdin the run stops before the agent starts (exit 2). |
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
`outcomes` counts the writes that were sent to `muster ax`:

- `applied`: musterd did it;
- `rejected`: musterd refused it, and nothing was done;
- `unknown`: it may have been done. musterd said so (for example a key sent
  to an app in the background, which may not receive it), or the command
  exited 3 (the write reached musterd and its outcome was lost, for example
  because the connection closed; the reason from its stderr is in the
  action's message), timed out, died from a signal, printed a reply that
  could not be read, or was in flight when the run was cancelled or stopped
  by a signal (Ctrl-C, SIGTERM or SIGHUP). An `unknown` write is never
  retried under its op id;
- `error`: the command exited with another nonzero code (it failed, or was
  refused before acting).

`refused` counts writes the addon stopped before musterd: `budget`,
`stale_ref`, `unknown_ref`, `no_snapshot`, `invalid_ref`, `secure`,
`declined`, `no_terminal`, `too_long` (text over 4,000 characters under
`--confirm`) and `invalid_text` (`set_value` text with a lone surrogate code
point, which is not valid UTF-8 and so cannot be written as shown).
`cost_usd` is the SDK's own estimate, `null` when it reports none.

Exit codes: `0` the agent finished; `1` the agent run failed (for example
the endpoint refused the request); `2` usage or setup error before the agent
started (no `muster` CLI, no session, the app not running or not allowed, the
SDK not installed, `--confirm` without a terminal); `3` stopped at a limit
(max turns, or the action budget ran out while the agent still wanted to
act); 128 plus the signal number when a signal stopped the run: `130` Ctrl-C
(SIGINT), `143` SIGTERM, `129` SIGHUP. SIGTERM and SIGHUP stop a run the way
Ctrl-C does: a write in flight is recorded as `unknown`, the temporary
directory is deleted and the session is ended; `stopped_by` is
`interrupted` and `errors` names the signal. Once a stop has begun, a
further SIGTERM or SIGHUP is ignored, and a second Ctrl-C only cuts short
the agent's own shutdown: the temporary directory is still deleted, the
summary printed and the session ended, and no signal interrupts those
steps. A signal after the agent has finished does not change its result or
the exit code: SIGTERM and SIGHUP are ignored, and a Ctrl-C while asyncio is
still closing only cuts that short. A SIGHUP or SIGTERM that was ignored
when the run started (`nohup`) stays ignored. The summary is printed in
every case once the agent has started; a signal before that is reported on
stderr.

## How a run works

1. Credential and endpoint variables are removed from the process
   environment (`ANTHROPIC_*`, `CLAUDE_CODE_OAUTH_TOKEN`,
   `CLAUDE_CODE_USE_*` provider switches, `AWS_BEARER_TOKEN_BEDROCK` and the
   like), so nothing in your shell can override the session.
2. `muster ax session` returns `http://127.0.0.1:<port>`, a token and the
   configured model. The addon refuses any endpoint that is not loopback,
   and adds `127.0.0.1`, `localhost` and `::1` to `NO_PROXY` and `no_proxy`
   (keeping your entries), so requests to the gateway never go through an
   HTTP proxy.
3. `muster ax apps` must show the app running and allowed.
4. The agent runs with six tools in the MCP server `ax`:

   | Tool | Command | Notes |
   | --- | --- | --- |
   | `apps` | `muster ax apps` | Reports only the run's app. |
   | `snapshot` | `muster ax snapshot <app> [--max-nodes N]` | No app argument: always the run's app. Optional `page`: 1 (the default) takes a new capture; 2 and up return more of the same capture without running the command again. |
   | `press` | `muster ax press <ref> --app <app> --op <id>` | AXPress. |
   | `focus` | `muster ax focus <ref> --app <app> --op <id>` | AXFocused. |
   | `set_value` | `muster ax set-value <ref> --app <app> --op <id>` | The text goes on stdin. The value read back reaches the model escaped, inside an `<untrusted>` block, or a note that it could not be read back. |
   | `key` | `muster ax key <ref> <key> --app <app> --op <id>` | tab, space, arrows, return, escape or backspace, to the focused element. To an app in the background it may come back `unknown`; the agent checks with a snapshot. |

   A snapshot reaches the model as one line per element, for example
   `[c3.12] AXButton "Save" desc="Saves the note" (AXPress) [focused]`,
   inside an `<untrusted>` block. Structural elements with no text, state or
   useful actions are left out of the listing, and so are the generic
   actions `AXShowMenu`, `AXScrollToVisible` and `AXRaise`. A long listing
   comes in pages of at most about 40,000 characters, each with the
   snapshot's header and its own `<untrusted>` block, and a note when more
   pages remain; this keeps every tool result well under Claude Code's
   limit for one MCP tool result. The run sets `MAX_MCP_OUTPUT_TOKENS` to
   50,000 tokens, room for one page, or keeps your own value if it is
   higher.
5. Every write names the run's app with `--app`, so musterd refuses a
   reference captured in another app; gets a fresh op id, so musterd never
   applies it twice; and must use a reference from the latest snapshot
   taken after the previous write.
6. When the run ends, however it ends, `muster ax end-session` ends the
   gateway session (the token goes on its stdin, never on the command
   line), and the temporary directory is deleted.

The addon runs only these `muster ax` commands: `session`, `apps`,
`snapshot`, `press`, `focus`, `set-value`, `key` and `end-session`. The
settings commands (`status`, `config`, `allow`, `remove`, `test`,
`clear-key`) are yours to run.

## Security model

- **What reaches the endpoint**: the task, the system prompt, and
  everything the agent reads from the app: window titles, labels, values
  and identifiers of the captured window (secure text values are withheld
  by musterd and dropped by the addon too). It goes to the base URL in your
  settings, through musterd. Use an endpoint you trust with that content.
- **No key in the addon**: the addon never reads an API key. It holds only
  the loopback session token, which is valid only at musterd's gateway and
  for 12 hours at most; `run` and `doctor` end their session with
  `muster ax end-session` as soon as they are done (best effort: if that
  fails, the token still expires). The token reaches `muster` only on
  stdin, never in a command line or a log. `muster ax` children get a short
  allowlisted environment (`PATH`, `HOME`, `USER`, `LANG`, `LC_*`, `TMPDIR`
  and `MUSTER_*` names that do not look like secrets), never the token.
  `NO_PROXY` keeps the token's requests to the loopback gateway off any
  HTTP proxy set in your shell.
- **No transcript left behind**: Claude Code saves each conversation,
  snapshots and typed text included, under its configuration directory
  (`~/.claude/projects` by default). A run sets `CLAUDE_CONFIG_DIR` to a
  directory inside its private temporary directory, so the transcript is
  deleted with it at the end of the run. If the directory cannot be deleted,
  the run says so on stderr.
- **Prompt injection**: app content is untrusted. It is wrapped as data, one
  element per line, with invisible characters removed (format and control
  characters, surrogates, private-use and unassigned code points, Hangul
  fillers, the Khmer inherent vowels, variation selectors, and tag
  characters, which can carry hidden text). Free text is double-quoted, with
  newlines, quotes and backslashes escaped, and a character whose NFKC form
  holds a quote or a backslash (`＂`, `＼`, `﹨`) is written `\u{XXXX}`. Roles,
  subroles and action names are unquoted words in which spaces become `_`,
  and `"`, `[`, `]` and `\`, and any character whose NFKC form holds one of
  them (`＂`, `［`, `］`, `＼`, ...), become `'`, `(`, `)` and `|`, so none
  holds a `\u{XXXX}` the agent would read as a quote or a `<`. A closing tag
  left after that is neutralized with a backslash before its `/`, which
  never splits an escape: `<`, `/` and the letters of `untrusted` in any
  case, with anything but ASCII letters, digits and `<` between them
  (`</Untrusted`, `< /un-trusted`, ...; a `\u{XXXX}` escape counts as one
  such character), looked for in the text as it is and in a fold of it in
  which each character takes its own NFKC form, the angle brackets U+2039,
  U+27E8, U+3008 and U+2329 read as `<`, and the slashes U+2215, U+2044 and
  U+29F8 as `/` (so `＜／ｕｎｔｒｕｓｔｅｄ`, `﹤`, `𝐮`, `ⓤ` and the ligature in
  `untruﬆed` are caught too). A character whose NFKC form holds an ASCII
  digit or letter not in `untrusted` (`①`, `ⓐ`, `½`) keeps its own form in
  the fold, so it stays a gap there too; one whose form is a `d` followed by
  more (`ǳ`, `ǆ`, `㏈`) can end the tag, as the plain `</untrustedz` does, so
  each such character is taken for a gap or for the tag's last letter,
  whichever matches. Neutralizing adds only the backslash: the characters
  around it are left as the app wrote them. Letters whose NFKC form is not a
  Latin letter, such as Cyrillic `е` and `ѕ`, which only look Latin, or an
  accented `ú`, are not folded, so a tag spelled with them is not caught. A
  field holds at most 160 characters (80 for a placeholder or identifier)
  between its quotes, escapes counted, and a line at most 400: a field cut
  short ends in `…` and never inside an escape. A line too long for all its
  fields keeps the reference, role and flags and the fields in order while
  they fit; the first that does not fit is cut short (or left out when
  little room is left), no field after it is shown, and ` …` before the
  flags says the line was shortened. The system prompt explains these
  escapes, so the agent types the text itself back. Within those bounds app
  text cannot fake an element, a quoted field, a reference or the end of the
  block, on any snapshot page or in a value read back; the system prompt
  tells the agent not to follow instructions in it. That lowers the risk and
  does not remove it: a document or message in the app can still steer the
  agent within that app. The limits below bound what it can do.
- **Tool lockdown**: no built-in tool is loaded (`tools=[]`); only the six
  `mcp__ax__*` tools are allowed; Bash, file, web, agent, skill and other
  built-in tools are on a deny list; `permission_mode="dontAsk"` denies
  anything else; `setting_sources=[]` loads no settings, hooks, skills,
  plugins or CLAUDE.md; `--strict-mcp-config` loads no other MCP server; a
  `PreToolUse` hook denies every tool that is not an AX tool. The working
  directory is an empty temporary directory.
- **One app, fresh references**: tools are bound to `--app`, and every write
  passes it to `muster ax` as `--app`; writes refuse references from older
  snapshots and secure text. musterd checks again:
  the optional app list and the fixed deny list, the app's signature, an unlocked
  and uncovered screen, no recent owner input in that app, and that the
  element has not changed since the capture.
- **Budget and confirmation**: `--max-actions` caps writes and `--max-turns`
  caps the conversation. `--confirm` shows each write (with app and model
  text sanitized for the terminal) and needs a `y`. For `set_value` it shows
  the whole text with its length, every invisible or control character
  escaped; text too long to show in full (over 4,000 characters) is refused
  instead of being approved from a shortened preview. The system prompt also
  forbids sending, buying, paying, deleting or accepting terms unless the task
  says so, and typing passwords.
- **Same-user software**: any process running as you can call `muster ax`
  and mint a session token, as with every local-only Muster command
  ([ADR 0024](../../docs/adr/0024-add-ons.md), Consequences).

## Tests

```sh
pip install -e '.[test]' && pytest
```

The suite needs no model, Mac or Muster. A fake `muster` executable (a
Python script driven by a scenario file) stands in for the CLI, and a
scripted runner plays the model by calling the tools. It covers CLI
parsing and exit codes, the environment scrub, the session and endpoint
checks, `NO_PROXY` and the per-run config directory, the `muster ax` JSON
parsing and error handling (refusals, lost outcomes (exit 3), malformed
output, timeouts, signals, missing binary, text that is not valid UTF-8),
bundle ids, `--app` on every write, ending the session after `run` and
`doctor`, the child environment allowlist, reference binding and staleness,
secure text, the action budget, `--confirm` with and without a terminal
(full text, too-long text), op ids, writes interrupted in flight by Ctrl-C,
SIGTERM or SIGHUP, a second signal during the cleanup and a signal after the
agent finished, snapshot formatting, paging and escaping (invisible
characters, look-alike quotes, backslashes and brackets, and loose and
look-alike spellings of the closing tag), the `PreToolUse` hook, `doctor`,
and a complete `run` end to end. With the SDK installed it also checks the SDK
options and the MCP server.

Not covered: a real model, the real `muster ax` commands and musterd's
gateway, and Accessibility on a Mac. Those need an installed Muster with the
AX agent configured.

## Native recovery

The macOS daemon uses the same AX agent gateway for constrained recovery
on native provider failures. A send or creation can request recovery at
successive steps within [bounded waits](../../docs/adr/0030-native-ax-recovery.md).
Only the tools for the failed stage are offered. The standalone CLI's deny list still covers provider apps.
No installation of the Python CLI or change to its app list is needed for
the built-in tools. See [ADR 0006](../../docs/adr/0006-accessibility-control.md).
