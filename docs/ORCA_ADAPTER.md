# Orca

Decisions: [ADR 0011](adr/0011-orca.md).

Orca (bundle `com.stablyai.orca`) is a desktop app that runs coding agents
as chats with a workspace and as agent CLIs in its own terminal panes.
Muster's provider for it is `orca-ide`, shown as "Orca". Muster drives Orca
through the runtime interface Orca serves while it runs, not through its
windows.

## The `orca` name in this repository

`orca` without `-ide` does not mean the Orca app. It names Muster's own CLI
sessions, whose journal and presentation came from a port of Orca's code:

| Name | What it is |
| --- | --- |
| `orca/sessions.db` | Muster's CLI session journal |
| `orca:<id>` | old CLI session IDs |
| `agents:orca` | historical scope covering `codex-cli` and `claude-cli` |
| `orca_create` / `OrcaCreateRequest` | the CLI session creation request |
| `muster-acp` → `orca.create` | Multica's runtime creating CLI sessions |

Those are described in [NATIVE_CLI.md](NATIVE_CLI.md). Everything below is
about the Orca app. A grant of `agents:orca` never covers `agents:orca-ide`,
and the reverse.

## Components

| Part | Where |
| --- | --- |
| App profile | `muster-agent/profiles/orca-ide.toml` (`[runtime] descriptor = "orca-runtime.json"`) |
| Registry entry and signing requirement | `muster-core/src/apps.rs` |
| Driver | `muster-agent/src/orca_ide.rs` |
| Runtime RPC client and method list | `muster-agent/src/orca_ide/rpc.rs` |
| Live link and controllers | `muster-agent/src/orca_ide/live.rs`, `live/reads.rs`, `live/terminal.rs` |
| Chat creation | `muster-agent/src/orca_ide/create.rs` |
| Terminal identity record | `muster-agent/src/orca_ide/identity.rs` |
| Accessibility fallback | `muster-agent/src/orca_ide/ax_fallback.rs`, `muster-platform/src/macos/orca_terminal.rs` |
| Claude config folder Orca launches with | `muster-agent/src/orca_ide/launch_env.rs` |
| Hidden start | `muster-agent/src/orca_ide/start.rs`, `muster-platform/src/macos/hidden_launch.rs`, `musterd/src/orca_start.rs` |
| Finding a CLI's pane by its process | `musterd/src/orca_pane.rs`, `muster-platform/src/macos/terminal_process.rs` |
| Store readers (fixtures only) | `muster-agent/src/orca_ide/store.rs`, `source.rs`, `journal.rs` |

## The runtime link

While Orca runs it writes `orca-runtime.json` in its data directory. The
file names a Unix socket, the serving pid and an `authToken`. The Rust
client sends one JSON line per request and reads one line back. It never
starts Orca's CLI or a Node process, and it can send only the methods in
`rpc::Method`.

Before any request, and after every reconnect, the link checks:

1. The runtime file is the user's own and not writable by others, and the
   socket lies inside Orca's data directory.
2. The socket's peer pid is the file's pid, and that process satisfies
   Orca's code-signing requirement.
3. `status.get` returns the same `runtimeId` and a protocol version from 2
   to 3 (`MIN_SERVER_PROTOCOL`, `MAX_SERVER_PROTOCOL`).

The token is kept in memory only. It is never logged, stored or sent off
the Mac. Sessions are bound by their UUID and the `runtimeId`. When Orca
restarts, the new `runtimeId` drops every live binding.

The link reads Orca every 2 seconds. Catalog, history and state come from
RPC only. If the runtime does not answer, Muster lists no live Orca chats;
it never falls back to Orca's local store. The store readers run only for
offline fixtures (`AgentConfig.offline_app_fixtures`).

The route is `Route::Plugin`: an app-owned local interface. It needs no
Accessibility permission and no desktop turn, and the app must be running.

## Desktop Agent control

Orca defaults on. To revoke control on this host, turn off Orca in Desktop
Agent control and save the policy. Upgrades retain the previous effective
access until changed. Every host with an agent service
advertises `agent.orca-ide.control.v1` (`muster_proto::ORCA_IDE_CONTROL`),
so older clients keep offering Orca's operations. `ApplicationAccessView`
field 3 is reserved; it was the old switch.

## Orca chats

| Operation | How |
| --- | --- |
| List, history, state | `agent.list`, `agentSession.history` |
| Send | `agentSession.send` with `delivery: "queue-if-active"`; an unknown send is looked up with `agentSession.sendRecorded`, never resent |
| Approvals, questions | `agentSession.respondToApproval` / `respondToQuestion` with `itemId` and `expectedRevision` |
| Interrupt | `agentSession.cancel` on the turn Muster last read |
| Queue | send now and delete (`queuedMessageSend`, `queuedMessageDelete`) |
| Model and effort | `agentSession.options`, `agentSession.setOption` |
| Attachments | file paths added to the prompt text |
| Archive | Muster's own archive; nothing changes in Orca |
| Files and Git | read by the daemon from the session's directory |

Not offered: queue edit, reorder and resume, completions, compaction,
rename, delete, opening the chat in Orca's window, side chats. Orca shows
messages Muster sends as typed by an agent caller.

A change Orca rejects with `effectsApplied: false` counts as not sent. A
send on a locked Mac takes the Locked Use path of every app session
([LOCKED_USE.md](LOCKED_USE.md)).

## Creating a chat

A direct `AgentNativeCreate` request with provider `orca-ide` to an
unlocked Mac creates an Orca chat (`musterd/src/native_create.rs`). The
scheduler, dispatch and Locked Use never do.

1. `worktree.show` resolves the directory. A directory that is not an Orca
   workspace is refused; nothing is added to Orca.
2. The agent is the request's `orca_agent` if Orca offers it for that
   workspace, else Orca's saved default (`defaultTuiAgent`), else the first
   installed, enabled agent in Orca's order. No usable agent is a refusal.
3. `agent.launch` starts it with `surface: "chat"`,
   `presentation: "background"` and the first message. The operation ID is
   in Muster's ledger before the request is written.
4. The launch's answer is the receipt. A lost answer is asked again as the
   same request (`agent.launchReplay` where Orca requires it), never as a
   new one.

`orca_agent` is field 7 of `AgentNativeCreateRequest`: at most 64 bytes of
lowercase letters, digits and `-`. A client sends it only to a host that
advertises `agent.native_create.orca_agent.v1`. A model or an effort is
refused. If Orca is not running and starting is allowed, the creation starts
it hidden and waits up to 60 s for its runtime.

### From the New session form

In Agents, choose **New session**, a Mac, then **Orca**, an absolute
directory that is an Orca workspace on that Mac, and a first message. The
optional field names the Orca agent; leave it empty for Orca's default. The
form suggests Orca's agent IDs (`dsh`, `codex`, `claude` and others), and
the Mac checks that Orca offers the one chosen. Hosts with agent selection
also offer direct choices such as `orca-codex`, `orca-claude`, `orca-dsh`
and `orca-agent`. A prefixed ID works in the generic field too. The
standalone **DSH** entry creates in DeepSeek Harness ([ADR 0027](adr/0027-new-session-targets.md)).

Orca is listed after Claude and Codex, and only on a Mac that advertises
`agent.native_create.orca-ide.v1` (`muster_proto::ORCA_IDE_CREATE`). musterd
advertises it when Orca's data directory
(`~/Library/Application Support/orca`) existed at its start; a Mac that
installs Orca later is offered after musterd restarts. Only the Apple
shells label the field **Orca Agent**; the other shells show it as
**Model**, and what is typed still travels in `orca_agent`.

## Agent CLIs in Orca terminals

A Codex or Claude Code session that runs in an Orca terminal is still listed
from the provider's own files, but Muster sends to it through Orca.

### Which sessions

- **Named by Orca.** Orca's identity record
  (`agent-hooks/agent-identities.db`, read-only, `user_version` 1) links the
  conversation to one Orca session through one local link of the same
  agent, and `agent.list` shows that session as a terminal agent.
- **Adopted by process** (macOS). Orca's record does not name it, but
  exactly one of the user's processes holds the Codex thread (its rollout or
  `thread-writer-locks/<thread>.lock`) or is named by Claude's
  `sessions/<pid>.json`, and its environment carries `ORCA_PANE_KEY`,
  `ORCA_WORKTREE_ID` and an `ORCA_AGENT_HOOK_ENDPOINT` under the configured
  Orca's data directory. The environment is read with `KERN_PROCARGS2`;
  nothing is injected into the process.

A link or a private Orca home keeps the conversation on Orca even while
Orca is offline: it may stop another writer, but never authorizes control
by itself.

### A send

1. At most one unconfirmed prompt per session.
2. Checks that type nothing: exactly one pane shows the session;
   `terminal.agentId` names the same Orca session (named sessions);
   `terminal.resolvePane` gives a connected terminal; `terminal.agentStatus`
   is not at a permission prompt. An adopted session's process must still
   run with the same start time, hold the thread, carry the pane and be the
   foreground process group of its terminal.
3. `terminal.send` with `agentPrompt: true`,
   `client: {id: "muster", type: "desktop"}`, `enter: true`,
   `waitSubmitMs: 8000` and an `orchestrationRequestId` derived from the
   session and the operation. Only a host offering
   `terminal.prompt-delivery.v1` gets it.
4. Outcome: sent when Orca reports the turn started; not sent when Orca
   wrote nothing; otherwise unknown, held and never typed again.
5. Lookups resend the same request with `orchestrationContractVersion: 2`,
   which cannot type, only to a host offering
   `orchestration.replay-only-retry.v1`.

For Codex, a second proof is Orca's Enter receipt plus exactly one new user
entry with the whole prompt after a read-only `agent.read` baseline. A
running Codex terminal gets 500 ms to show a new turn. When the terminal
goes idle, the normal refresh checks at most one held submission, at most
twice per operation. An adopted session is confirmed from its own
transcript. When Orca sees no agent in an adopted pane, multi-line text is
refused before anything is typed.

The send keeps the provider queue, desktop lock, device grants, Locked Use,
delivery guard and ledger. Only the desktop window preflight is skipped.

### What stays in Orca

Approvals, questions, interrupt, model and effort for terminal agents are
refused with "answer it there" or "stop it there". State comes from
`agent.list`:

| Orca state | Muster state |
| --- | --- |
| `working` | Running |
| `waiting`, `blocked` | WaitingApproval |
| `done` | Idle |

A session that no pane shows any more goes back to its provider's route.

### The Accessibility fallback

If a prompt to an Orca terminal session finds the runtime unreachable before
anything was dispatched, Muster may type it once through Accessibility:

- It needs a mark from a successful runtime read in the last five minutes,
  the agent alone in its tab, idle, the same Orca process and an unchanged
  transcript.
- It finds the worktree's sidebar row by its DOM ID
  (`worktree-list-option-…`), the terminal tab and the `xterm`. It presses
  at most the row and the tab, and types only when that terminal has the
  focus. Orca's tree names no selected tab, so a worktree with more than
  one tab, or a tab with more than one pane, is refused. Anything not
  unique, or a modifier key held down, is refused as not sent.
- It types one line without control characters through `AXSelectedText`,
  then an app-directed Return. It never uses the clipboard.
- The provider's transcript must show the exact message within 12 s.
  Otherwise the outcome is unknown and nothing is typed again.

The reply carries the same notice as other Accessibility fallbacks. The
owner's Accessibility diagnostics (`muster debug ax-dump`, `ax-windows`,
`ax-sessions`) also read Orca.

## Histories Orca keeps apart

- **Orca's Claude config folder.** At startup musterd reads
  `agentDefaultEnv.claude.CLAUDE_CONFIG_DIR` from Orca's active profile
  (one value, read-only) into `AgentConfig::orca_claude_home`. The Claude
  driver scans `projects/` there as well as in its own home. These
  conversations get no composer suggestion and no side chat. A changed Orca
  setting takes effect when the daemon restarts.
- **Private CLI homes.** `~/.orca/codex` and `~/.orca/claude` are
  recognized when Orca is present.
- **Separate history setting.** A Mac-local setting
  (`ApplicationAccessView.orca_separate_history`, default off). On first
  enable, Muster prepares the private homes and appends a fixed, guarded
  fragment to the user's zsh startup file, active while a private marker
  exists. It applies to new interactive Orca panes. Turning it off removes
  the marker only.
  On a Mac with Orca installed, the experimental GPUI viewer offers
  **Settings → Access → Separate Orca CLI history**. Review the effects
  on `~/.zshrc`, `~/.orca/codex` and `~/.orca/claude` and confirm
  separately from application access. Return and Escape cancel. Existing
  terminals and history stay in place.
- **Orca's runtime Codex home.** The Codex watcher also reads
  `codex-runtime-home/home` in Orca's data directory and publishes a row
  only with a local Codex identity. For duplicate IDs the original history
  wins, then the private home, then the runtime home.

## Starting Orca

When no Orca process runs, Muster may start it hidden:

```sh
/usr/bin/open -g -j -b com.stablyai.orca --args --orca-background-open
```

`orca_ide::start::Starter` decides when:

- once per daemon run, after Orca has been absent for 30 s;
- never on its own after an Orca it saw running went away;
- on request for a creation, which waits up to 60 s for the runtime and
  then fails with `agent_errors.orca_started_did_not_answer`.

A running Orca is never launched again. The owner's switch is
`muster debug orca-start on|off|status` (key `agent.orca_start`; absent
means on).

## When Orca is not running

With Orca closed, its runtime does not answer, so Muster lists no Orca
chats and creates none, except through the hidden start above. A Codex or
Claude Code session in an Orca terminal goes back to its provider's route.
For a session started from the command line whose desktop app is also not
running, the refusal says that Orca's terminals are the only terminals
Muster reaches, and only while Orca runs
([NATIVE_SESSIONS.md](NATIVE_SESSIONS.md#when-the-app-is-not-running)).

## Limits

- The request and result shapes come from Orca's installed code. Some are
  not yet confirmed against a running instance; [ADR 0011](adr/0011-orca.md#to-confirm-on-a-running-instance) lists them.
- Live Orca chats list no sub-agent rows; only the fixture store reader
  builds them.
- Terminal-agent approvals and questions must be answered in Orca.
- The Accessibility fallback cannot read the terminal's text before Return.

## Testing

Run from `src/muster`:

```sh
cargo test -p muster-agent --lib orca_ide::
cargo test -p muster-agent --lib route
cargo test -p musterd --lib orca_start
cargo test -p musterd --lib orca_pane
cargo test -p musterd --lib native_create
cargo test -p muster-platform --lib hidden_launch
cargo test -p muster-platform --lib terminal_process
cargo test -p muster-core --lib policy
```

The `orca_ide::live` tests run a scripted Orca over a socket. Device checks
need an installed Muster and Orca on a Mac; testing the hidden start needs
Orca quit first.
