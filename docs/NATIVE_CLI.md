# Native CLI sessions

Shared Rust owns the installed Codex and Claude CLI processes and their session
journal. The runtime speaks each provider's stdio protocol directly. The
journal and parts of the presentation originated in an Orca port. Its
[MIT notice](third-party/orca-MIT.txt) is retained.

## Use

In Muster's Agents view, choose **New session**, a device, Codex CLI or Claude Code CLI,
and an existing absolute directory on that device (type it, pick a recent or
project place, or browse the device's folders). The session works in that
directory; creation from the app does not create a Git branch/worktree or run
setup scripts.
Open it and send a message using Muster's normal composer. The CLI is started
lazily on the first message. Native Codex/Claude CLIs must already be installed on that device. Sessions using
the usual account require its normal sign-in. On macOS, the native CLI bundled with the installed ChatGPT desktop app is
preferred over standalone Codex installations, which can lag behind the models
configured by the desktop app. If that native executable is unavailable, lookup
falls back to absolute PATH entries and the usual native installation directories.
Script/Node launchers and non-executable files are not selected. Muster owns session management, not the providers' account setup.

On macOS and Linux the child, and every command the agent runs, gets the user's
directories on its PATH even when the daemon was started with launchd's bare
system PATH ([ADR 0329](adr/0329-cli-child-path.md)). The current nvm Node
(`nvm current`, when `~/.nvm` exists), `~/.local/bin`, `/opt/homebrew/bin` and
`/usr/local/bin` are put in front of the daemon's PATH if they exist and it
lacks them. A `PATH` in the session's own environment replaces this.

macOS, iOS and Windows render the same provider choices from Shared Rust.

A caller of `orca_create`, such as an external scheduler, may also ask for a
worktree, folder trust and Claude's auto mode
([ADR 0323](adr/0323-cli-session-worktree-trust-and-auto-mode.md)):

- `worktree` runs the session in `<main checkout>/.claude/worktrees/<name>` of
  the directory's repository. An existing worktree there is reused; a new one
  is added detached at `HEAD`, and `/.claude/worktrees/` is added to the
  repository's `info/exclude` unless already ignored. Muster never fetches, and
  never removes the worktree.
- `trust` (Claude) records the session directory as trusted in Claude's
  config, under Claude's own config lock, so the project's permission rules
  and settings apply as they would after accepting the trust dialog.
- `permission_mode` is `default` or, for Claude, `auto`. Modes that skip
  prompts are refused.

## Coding with a CatBoss model

In **New session**, choose the host and CLI, then enter a **CatBoss model ID**.
Use the exact ID of a tool-capable model from the gateway on that host
(`GET /v1/models`). Leave the field empty for the usual CLI account.
The CLI, workspace and gateway all run on the selected host, including when the
session was opened from a phone. The default endpoint is `127.0.0.1:3425`.
Set `MUSTER_CATBOSS_PORT` in the host daemon's environment for a custom port.

Codex uses the Responses API. Claude uses Messages and requires a CLI with
`--bare` support. Its built-in coding tools and permission prompts are
available. Bare mode skips personal hooks, plugin sync and automatic
`CLAUDE.md` discovery. Muster keeps the selected model and CLI profile with
the session across restarts. The gateway receives the application identifier
`catboss-muster`. To use a specific upstream account, select its provider/model
ID and check the gateway's routing policy. An unavailable gateway causes the
request to fail. See [ADR 0336](adr/0336-catboss-cli-sessions.md).

## Model and effort

The composer names the session's model and offers the CLI's own catalog in its
model menu, with an effort menu where the model has efforts
([ADR 0377](adr/0377-orca-style-composer-model-and-voice.md)). Opening the chat
reads the catalog only while the session's child is running
(`process_state` `running`), so opening a chat never starts a child
([ADR 0540](adr/0540-end-a-sessions-idle-process.md)). Opening the model menu
still reads it. If the CLI is not running, that read starts it with the same
handshake as a first send; no model request is made.

- Codex lists its models with `model/list`. The choice is sent as `model` and
  `effort` on each `turn/start`.
- Claude Code lists its models in the `initialize` reply. A choice is applied
  in place with `set_model` and `apply_flag_settings`. A restarted child gets
  `--model` and `--effort`.

The choice is journaled with the session and survives daemon restarts. Until
one is made, the session uses the model in the CLI's configuration. A CatBoss
session shows its model read-only. A daemon offers the choice only when it
advertises `agent.cli.options.v1`.

## Ownership and transport

- The CLI runtime runs in `musterd`. The agent service calls its Rust methods
  directly to obtain sessions and history and to submit typed actions.
- Codex uses its native `app-server --listen stdio://` protocol with explicit
  `workspace-write` sandbox and `on-request` approvals. Claude uses its native
  bidirectional stream-json protocol with stdio prompts, in the default
  permission mode unless the create asked for `auto`. Neither provider is
  launched with a permission-bypass flag.
- The daemon's private `orca/sessions.db` stores provider session IDs and journal
  rows. SQLite has one owner. Exclusive journal ownership and per-child
  generation checks reject stale callbacks after restart. No persisted
  PID is used to find or signal a process.
- Every child after the first continues the provider's conversation
  (ADR 0410). Muster names a Claude conversation with `--session-id` before
  its first child starts and journals that UUID, so later children start with
  `--resume <uuid>`, which keeps the ID. A Codex thread is resumed with
  `thread/resume` and `excludeTurns`, because Muster reads its own journal.
  When the CLI no longer has the conversation, for example after Claude Code
  deleted an old transcript, a session that never got an answer starts again
  under the same name. A session with answers refuses the send and says why.
  It never continues silently in a new conversation.
- A child runs until it exits, musterd stops, the person ends it, or Muster
  archives its idle session; there is no idle reaper. End process
  ([ADR 0540](adr/0540-end-a-sessions-idle-process.md)) stops one session's
  idle child under the runtime's `mutations` lock, as every other CLI
  operation does. It refuses while a turn runs or a prompt waits, never
  interrupts, and never starts a child: with no live child it answers
  `not_running`, and clears the generation of a child that is gone, so the
  catalog stops offering End for it. Otherwise it stops the child's process
  group (SIGTERM, 3 s grace, then SIGKILL; on Windows only the direct child is
  killed), closes the child's input so that a CLI exiting on EOF stops
  sooner, and waits up to 8 s until the child is reaped, still holding
  `mutations`. A child not reaped by then is an unknown outcome
  (`agent_errors::END_PROCESS_CLI_NO_EXIT`), never a refusal. The journal and
  the provider conversation are kept, so the next message resumes it as above.
  Each End is a ledgered operation with an operation ID, so a retry never
  signals twice. The catalog offers End (`process_endable`) only for a live
  child with no turn running and no prompt waiting.
- Only the CLI's own process group is signalled. Both CLIs start tool shells
  and helpers in their own sessions or process groups, which Muster never
  signals: they are left to the CLI's own shutdown, and they are orphaned if
  the CLI is SIGKILLed after 3 s. A background shell, dev server or long test
  the agent started therefore ends or is orphaned with the CLI, and the CLI's
  in-process loops and scheduled tasks stop. Archive in Muster ends an idle
  child the same way and leaves a busy one running. A session whose journal
  names no child generation is archived at once, without waiting for the
  runtime's lock.
- The UI receives Muster messages and question/approval cards, never provider
  JSON used to infer authority. Revisions update existing rows; Markdown,
  reasoning, tool calls/results, diffs and turn outcomes use typed Rust projections.
- Send is confirmed only by Codex's `turn/start` receipt or Claude's exact UUID
  echo. A pipe write alone is not delivery proof. Missing receipts stay unknown
  in Muster's existing durable operation ledger and are not automatically replayed.
- Approvals bind the shown revision and exact offered option. The journal consumes
  the callback atomically before writing a response. Unknown prompt shapes remain
  unavailable and can be interrupted; they are never silently approved.
- Remote clients need the selected native provider scope, `agents:codex-cli` or
  `agents:claude-cli`, with the Agents module (or a matching receiver grant).
  The historical `agents:orca` scope covers both native CLIs until narrowed.
  Holding every Desktop provider scope does not grant CLI sessions. Existing
  network identity, policy and lock-state authorization remain in force. This
  adapter does not drive Accessibility and needs no desktop unlock sequence.

## Current limits and verification

Text prompts, structured questions, approvals, interruption, revisioned history,
and resumption are supported. Attachments and file browsing are unavailable in this adapter. Ordinary sessions
use the model in the native CLI's configuration until one is chosen in the composer. History is bounded to 10000 items and individual
provider frames to 8 MiB. Source tests exercise both CLI protocols using a
subprocess fixture, including ambiguous delivery, persistence and expired prompts.

The ignored `installed_native_cli_handshakes_without_inference` test runs real
native CLI startup/initialization with isolated `CODEX_HOME` and
`CLAUDE_CONFIG_DIR`; it does not make model requests. The ignored
`installed_claude_resume_refusal_is_recognized_without_inference` test checks
the installed Claude Code's refusal of a missing `--resume` the same way. A successful handshake,
source tests and an Apple UI build do not establish signed distribution,
installation, or phone-to-host inference end-to-end acceptance.

## Session presentation

The native macOS and iOS timeline shows recorded reasoning and tool descriptions
inline. A tool row can be expanded to read its arguments and matched output.
Provider-recorded running, completed, failed and interrupted states are projected
by Rust; output arrival alone does not prove success. Settled turns do not retain
orphaned running indicators. Row IDs stay stable as streamed content changes.

Supplied unified diffs become file cards with addition/deletion counts, actual
hunk line numbers, colored rows and Copy. Invalid or missing ranges stay plain
metadata, without invented line numbers. Previews are capped at 1200 lines per
file; Copy retains the complete supplied patch, which can itself be bounded by
the provider. File browsing is still unavailable. Approval/question action
validation is unchanged. Older shells can show the retained plain message body.

The presentation references upstream `NativeChatReasoningRow`, `NativeChatToolRun`
and `NativeChatDiffCard` at Orca revision `8a1c63b381fc6f3fb9cf756b0aea2f7c7358f0ee` (the source snapshot used for the
adapter). This is a native rendering port: no React, webview or Node runtime.

Provider errors retain their bounded user-facing message, including model-version
requirements, in the native timeline and failed-turn details. Raw transport/debug
metadata is not rendered as an error.

## Side chat in a desktop Code conversation

On macOS, iOS, Windows or HarmonyOS, open a local Codex or Claude Code
conversation and choose **Side chat** (beside the composer on Apple devices,
at the end of the provider and device line on HarmonyOS). A bare `/btw` also
creates a child; sending `/btw Why did this step fail?` asks its first
question. The child opens in
the normal conversation view. Find it again in the parent's sub-sessions; side
chats do not appear in the session list or its search. While one answers, its
parent's row shows it working. Going back leaves the side chat open. **End
side chat** makes it permanently read-only. Its history remains available.
Completing an answer leaves the child open for follow-ups. Only a side chat
ends: an ordinary conversation whose app or worker process has exited still
takes a message, which tries to resume it. A host on an older Muster keeps
such a conversation read-only, and the composer asks you to update Muster
there (ADR 0383).

Each question uses a fresh temporary fork of the current parent and up to the
last eight successful exchanges from the child's journal. The host needs a
recent signed-in native CLI for that provider; a paired client also needs
Agent control for both the desktop provider and its corresponding native CLI.
Side prompts and answers are stored on the host by Muster. They never go to
the parent composer and do not appear in the provider application's sidebar.

A Claude fork starts in the parent's working folder, because Claude finds
the session from it. If that folder was deleted, the host refuses to create
a side chat or ask in one and says so. A Claude answer may take 60 seconds,
or longer for a long session: 2 seconds more per MiB of transcript over
10 MiB, at most 3 minutes. A refusal for a deleted folder logs
`side chat for session … refused: cwd missing`. When an admitted question
gets no answer, the host's `musterd.log` has a `side chat … no answer
from …` line with the reason, such as a timeout, the CLI's exit code and
the first line of its error output, or a folder removed after the question
was admitted. Neither line holds the question or the answer (ADR 0536).

## Continue on another device

A CLI session runs on the device selected at creation. Open **Agents** on
another authorized device and choose the same host. **Waiting for you**
groups pending replies. **Continue** lists up to six running sessions or
the most recently finished session with a recorded turn if none is running.
Use the ordinary catalog for older work. Reopening a running session keeps
its original process. An answer from one viewer retires the other viewers'
copy of the question. If another Codex instance owns the thread, continue in
that instance or wait for it to release the thread.

### Share an unsent draft

With updated Apple clients and session host, the two administrators can
use the arrows in the CLI composer. Both need access to operate that session.
Choose **Share draft text and reading position** on the first device.
The execution host receives the text and the last message ID on the open
page over the existing encrypted link. It holds them in memory for up to
ten minutes. Only share text you trust both the host and the named recipient
to handle. Saving again in the same direction replaces the pending copy.

On the other device open the same session with an empty composer and choose
**Receive draft and reading position**. The copy can be picked up once.
The original stays on the sending device. Review the text, add attachments
locally if needed and send from one device only. The reader restores the
page ending at the recorded message and checks up to eight older pages.
A missing page is reported separately. If the host restarts or a transfer
expires, share the original again.

Desktop-created ChatGPT, Dots and Claude sessions keep their desktop
routes. The CLI handoff menu is specific to conversations hosted by Muster.
See [ADR 0475](adr/0475-session-continuity.md).
