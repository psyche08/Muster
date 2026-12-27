# Native desktop sessions

Decisions: [ADR 0007](adr/0007-native-desktop-sessions.md).

A native desktop session is a Code-mode session in a desktop agent app on a
Mac: Codex in the ChatGPT app (provider `codex`) or Claude Code in the
Claude app (provider `claude`). The app owns the session. Muster finds it,
opens it, creates new ones, asks side questions about it and stops its idle
worker, always through the app and with the person's windows and drafts left
alone.

Related documents:

- Prompt delivery and the operation ledger: [DESKTOP_WRITERS.md](DESKTOP_WRITERS.md).
- The Accessibility executor and foreground admission:
  [AGENT_CONTROL_DESIGN.md](AGENT_CONTROL_DESIGN.md).
- Sessions Muster runs itself as CLI children: [NATIVE_CLI.md](NATIVE_CLI.md).
- Orca and DeepSeek Harness, which create sessions through their own
  interfaces: [ORCA_ADAPTER.md](ORCA_ADAPTER.md),
  [DEEPSEEK_HARNESS.md](DEEPSEEK_HARNESS.md).
- Running these operations on a locked Mac: [LOCKED_USE.md](LOCKED_USE.md).

## Identity and opening a session

| Provider | Listed ID | Exact route |
| --- | --- | --- |
| Codex | thread UUID | `codex://threads/<uuid>` |
| Claude Code | CLI session UUID | `claude://code/continue?session=local_<uuid>` |

The Claude route needs the desktop ID, which is the `local_<uuid>` file name
of the one active entry for that CLI session in the Claude app's session
registry (`~/Library/Application Support/Claude/claude-code-sessions`).
`claude::desktop_navigation_id` reads the registry again before every
navigation, because resuming a session can change the mapping. An
ambiguous, archived, malformed or oversized entry gives no route.

`native_sidebar::exact_session_route` builds the routes and accepts only a
canonical UUID. On macOS a route to an existing session goes once to
the running, signature-verified PID via a noninteractive Apple event
with a two-second dispatch budget and a sole-window guard. A dispatched
route is not proof that the session opened: the executor must then verify
the exact session surface before it attaches or writes. An uncertain dispatch
is never retried. The order in which the executor tries a visible session,
an exact route and the sidebar is in
[AGENT_CONTROL_DESIGN.md](AGENT_CONTROL_DESIGN.md).

Codex titles come from Shared Rust's scan of the app's catalog. A viewer
may replace only a generic placeholder title. Two sessions with the same
name stay ambiguous.

## Creating a session

### Use

In Agents, choose **New session**, pick a Mac, then **Claude Code** or
**Codex**, an absolute directory on that Mac and a first message. A model and
an effort are optional; empty keeps the app's current choice. The session
is created by its first message. The form offers the apps
`route::creatable()` returns, Claude first, then Codex. Orca follows on a
Mac where Orca is installed; see [ORCA_ADAPTER.md](ORCA_ADAPTER.md).

The Auto-translate switch also applies to this first message. If enabled,
a Chinese prompt goes through translation and review before creation.
An unsuccessful translation leaves the original in the form for retry.
The host receives only the reviewed prompt and checks it against the
native transcript. The viewer remembers the choice for the new session.

The app must already list the directory:

- Codex: a local project whose single root is the directory.
- Claude: a local environment whose main folder (`target.cwd`) is the
  directory, or the folder in the form's recent list under "This computer".
  When the picker groups Folders, Repositories and Environments, open
  Environments once and require a unique local preset inside that group.
  Recent entries and Other machines are not local preset choices.

Muster never opens a folder sheet or adds a project. An unlisted directory
fails with `Invalid` and nothing is submitted.

Muster never opens the Codex app. If no Codex process runs, the request is
refused with "The Codex app is not running on this Mac, and Muster does not
open it. Open the app, then try again. Nothing was created."
(`route::creation_needs_running_app`). Muster may open the Claude app to
create a Claude Code session.

### The operation

```mermaid
sequenceDiagram
    participant C as Client (Shared Rust)
    participant D as musterd
    participant P as macOS adapter
    participant A as Desktop app
    C->>D: AgentNativeCreate {op_id, provider, directory, prompt, model?, effort?}
    D->>D: validate, ledger agent.native_create
    D->>P: prepare (console, bundle, directory, window)
    P->>A: in-app control, picker or directory route
    P->>A: model/effort, first message, Send
    D->>D: receipt: one new session in the directory with the exact prompt
    D-->>C: Applied / Rejected / Unknown
```

- Request: `AgentNativeCreateRequest` in `muster.proto` (`op_id`,
  `provider`, `directory`, `prompt`, `model`, `effort`). Services:
  `agent.native_create.v1`, and `agent.native_create.options.v1` for model
  and effort.
- Access: `Agent { provider, control: true }`. The operation writes the
  console, so it holds the provider queue and the console guard.
- Client: `muster-app-core/src/update/native_create.rs`. Applied opens the
  chat once the Mac lists it. Rejected keeps the draft. Unknown drops the
  draft and reloads the catalog. Nothing is resubmitted.
- Daemon: `musterd/src/native_create.rs`. On an unlocked Mac it waits up to
  15 s for the receipt. A Codex-managed Git worktree is eligible only for
  a new thread with the exact first message, explicit local host and
  project membership, a unique registered root and matching Git links in
  both directions. The session keeps its actual directory. The same
  checks apply after the console is released. No operation is replayed.
- Locked Mac: the request runs as Locked Use operation `native_create`.
  Validation runs before the unlock. Inside the lease the daemon looks for
  the receipt for 3 s (`scheduler::IN_LEASE_RECEIPT`). After relock,
  `locked_use/receipt.rs` reads transcripts every 500 ms for up to 45 s
  (`scheduler::AFTER_RECEIPT`) without touching the desktop.

### Admission and windows

`muster-platform/src/macos/native_create.rs` runs the OS side. It logs
content-free stage names (`Native creation stage: <name> elapsed_ms=…`).

1. Check the console, Accessibility and the signed bundle, and that the
   directory exists and the app lists it.
2. Classify the console (`NativeConsole`): covered by Locked Use, provider
   in front, another app in front, or no owner. A creation that started in
   the background goes on only while the provider stays in the background.
   Foreground work needs the quiet-window check in
   [AGENT_CONTROL_DESIGN.md](AGENT_CONTROL_DESIGN.md).
3. A hidden app is shown without activation and hidden again afterwards.
4. Pick the route, in order:
   - an already verified empty form for the directory;
   - the app's in-app control: Codex's project "Start new chat in" button,
     or Claude's sidebar "New" button in a Code window;
   - Codex only: the home form's project picker
     (`native_create/codex_picker.rs`), which searches for the exact
     project label and presses only a unique match. An empty home page
     may offer Choose project before any project is selected. That popup
     alone cannot establish the destination (ADR 0030);
   - the directory route (below), after a focus check.
5. Prove the form: the exact new-session page, local mode, the selected
   project or environment, the full directory and an empty composer.
6. Set the model and effort (`native_options::prepare_new`), read them back,
   write the first message and send it once.

A Codex sidebar button can have the same accessible name for a local
project and a remote one. Both direct and collapsed-section routes read
the enclosing project row and its menu. The create action must be a
direct child or the sole child of one intervening group. The only eligible row has the
exact registered local name in both label fields and no remote badge.
Every other match needs a host suffix confirmed by a remote globe
badge or a direct text child with the exact host name. If present,
that text must be unique and agree with the suffix. A missing local row, two local rows or unrecognized evidence stops
navigation. The controller rechecks the project and action before pressing.
A timeout during the project advisor turn permits a guarded Form read
for the heading or Location under [ADR 0030](adr/0030-native-ax-recovery.md).

On compact Codex forms the old selection can stay null. Muster pins
the registered project before the project-specific action and checks
the migrated local ID, unique name and single root in the app catalog.
The per-computer selections must have one local entry. Ignore other
computers only within that account and workspace. Remote selections
cannot supply the project or its execution mode.
With a null selection the same owner and account must report local
execution for this project. If the two old selectors still agree on a
local project, pin that context and verify the selected This computer
row of the live Location picker during Form recovery. Recheck after
option changes. A conflicting execution record always stops creation.
The home form must show the matching project and Location together in
the composer utility bar. These checks repeat before the draft and Send.
A pre-existing form or URL alone cannot supply the compact-form proof.

A window may take up to 90 s (`WINDOW_STARTUP`) to show its renderer. A
window qualifies only with no sheet or in-app dialog and exactly one empty
composer. Before navigation, AX recovery may dismiss Claude's notices of
finished changes (an automatic model upgrade, archived sessions) through
their Dismiss buttons, a whole stack in one creation, and must then verify
the window again. It presses none of them while any other dialog is open
(ADR 0032). The only open dialog allowed
is the verified Codex home project dialog (ADR 0031). On a failed route the AX Agent can request a fresh form read.
An existing empty search permits only an already visible exact project
selection, without typing, clearing or dismissing the dialog. Codex keeps
one Muster-allocated window per Codex process and
daemon run (`CODEX_WINDOW`), matched again before every reuse. Claude
prefers its unique main shell, found by the bundle's main-renderer URL.

### Directory routes and window rules

The apps register these new-session routes. They are observed in the
installed bundles, not documented APIs.

| Provider | Route | What the app does |
| --- | --- | --- |
| Codex (ChatGPT.app) | `codex://new?mode=codex&path=<encoded-absolute-directory>` | Checks the path is a directory, resolves its local project, opens the new-page composer in the focused window. |
| Claude Code (Claude.app) | `claude://code/new?folder=<encoded-absolute-directory>` | Opens the Code new-session page for the folder, in a new window or the main shell. |

Rules for using them:

- Dispatch to the verified application bundle, never to the default scheme
  handler. Percent-encode the directory. Reject other providers and
  relative or missing paths.
- A successful `open` is only dispatch evidence. Check the page, the full
  directory and local mode again after navigation.
- Never put tokens, credentials or private environment values in a route.
  Codex also accepts `prompt` (a prefill) and Claude `q`/`prompt`; Muster
  does not use them. It writes the first message through the guarded draft
  and Send path.
- Codex may create a saved project when it resolves a directory it does not
  know. Muster dispatches the route only for a directory the app already
  lists, so this does not happen.
- The main window, a newly created window and a target session's window are
  different things. Window position or title never authorizes input. A
  native file sheet belongs to its parent window.
- An installed app with no windows is not an absent app. Neither case
  permits a CLI fallback while the app is installed.
- A manual Locked Use transaction can own an unlocked console. Its owner
  must release it before anything else drives the desktop. A direct
  Accessibility script, another deep link, a different requester or a CLI
  fallback must not be used to get around it.

The `native_chat` New Chat action creates Chat-mode conversations and is not
Code-mode creation. `muster-acp` → `orca.create` creates CLI sessions
([NATIVE_CLI.md](NATIVE_CLI.md)), not desktop sessions.

### Model and effort

The new-session picker can offer the target's cached Codex display names
and per-model Power levels. They are suggestions. Only the live native
controls can confirm a requested choice. The Power item and its status
can be siblings of the track. In this layout the keyboard path can still
select and confirm levels, but the track is never clicked.

Both are set on the verified empty form before the first message, and both
must still be shown just before Send. Keys go to the app with a focus
read-back and no modifiers. Claude's effort submenu opens with Right Arrow.
Codex's Power slider moves one level per key and closes with Return on the
focused item. Menu waits use `native_step::Step::until`: a finished read
decides, closing has a 2 s budget. Refusals start with `invalid:` or
`unavailable:` and say that nothing was sent.

`AgentNativeCreate` names them in `model` and `effort` (service
`agent.native_create.options.v1`). A name the app does not offer, or a choice
it does not confirm, refuses the creation with an `invalid:` message; an app
that does not respond to a step refuses it as `unavailable:`.

Claude, in Code mode: the form's picker is described as `Model: <model>
<effort>` (for example `Model: Opus 5.5 Extra`) and opens a group titled the
same way. The current model carries `AXValue` 1 and a `✓` mark rather than
`AXSelected`. The group also offers `Effort <level>`, `More models` and a
paid fast-mode toggle, which is never offered as a model. The effort names
are the picker's own: `High` for `--effort=high`, `Extra` for
`--effort=xhigh`. The levels open on hover only: `AXPress` leaves them closed
and `AXShowMenu` opens the web view's own context menu. So the daemon focuses
the exact `Effort` entry, reads back the focused element and window, and
posts one application-directed Right Arrow. The group that opens lists the
levels, whose titles may carry a badge (`Medium Recommended`), then toggles
such as `Ultracode`, which are never levels. A request names a level as the
picker shows it (`Medium`) or by its whole title; the daemon presses it and
confirms it from the `Effort` entry, which names the level without badge or
toggles.

ChatGPT, on the new Codex form: Power is walked one level per
application-directed Left or Right Arrow on the focused `Power` item, the
status is read after every key, and each key must move exactly one level.
If the background app reports no focus value, require the exact focused
window and one focused element in the entire form, the enabled Power
menu item. Repeat the proof before dispatch. A conflicting focus or any
other read error stops the operation.
The form's popup names model and level (`GPT-6 Astra High`); the status names
the slider's own words (`GPT-6 Astra Extended, 3 of 5.`), which differ from
the popup's (`Standard` and `Extended` on the slider are `Medium` and `High`
on the popup). A request names a level as the status does, with or without
the model words every level shares (`Light`, `Extended`); the popup's words
are refused. The whole name stops the walk where it is read; a short name is
looked up after every level was read. A name that fits no single level walks
back to the starting level before the creation is refused. Once the slider
has moved, the app ignores a press on the popup, so the panel is closed with
one Return on the focused `Power` item, never on the composer. Model and
effort in an existing conversation follow
[CONVERSATION_WORKBENCH.md](CONVERSATION_WORKBENCH.md#model-and-reasoning-effort).

## When the app is not running

An operation on a desktop session whose app has no process stops before
anything is typed. `route::app_not_running(provider, launch)` words the
refusal and ends with "Nothing was changed." For a session started from the
command line, the words say that Orca's terminals are the one terminal
route Muster has. Prompt delivery to a closed Codex app is in
[DESKTOP_WRITERS.md](DESKTOP_WRITERS.md).

## Organizing sessions

Pin, Unpin and Archive run in the app through Accessibility, in the exact
verified session's window, and succeed only when the app's files show the
change. Claude's pin state is read from `isStarred`. The protocol still has
section and project actions (`AgentOrganizeRequest.Action`), but clients
send only Pin, Unpin and Archive (`muster-app-core/src/update/catalog.rs`).
Code: `muster-agent/src/organization.rs`,
`muster-agent/src/native_organization.rs`,
`muster-platform/src/macos/native_organization.rs`.

## Side chats

### Use

On macOS, iOS, Windows or HarmonyOS, open a local Codex or Claude Code
conversation and choose **Side chat** (beside the composer on Apple devices,
at the end of the provider and device line on HarmonyOS). A bare `/btw`
also creates one; `/btw Why did this step fail?` asks its first question.
The side chat opens in the normal conversation view. Find it again in the
parent's sub-sessions; side chats are not in the session list or its
search. While one answers, its parent's row shows it working. **End side
chat** makes it read-only for good; its history stays.

Only a side chat ends. An ordinary conversation whose app or worker exited
shows idle and still takes a message, which resumes it. A host on an older
Muster keeps such a conversation read-only, and the composer asks you to
update Muster there.

### How it works

- `muster-agent/src/side_chat.rs`. A side chat's ID is `btw:<parent>:<n>`.
  The host keeps questions and answers in Muster's store. They never reach
  the parent composer or the app's sidebar.
- Each question uses a fresh temporary fork of the parent and at most the
  last eight exchanges (`MAX_EXCHANGES`). Codex uses an ephemeral read-only
  app-server fork. Claude uses `--resume --fork-session` in print mode
  without tools or persistence, with fixed instructions to answer only the
  side question.
- The host needs a recent, signed-in native CLI for the provider. A paired
  client needs Agent control for both the desktop provider and its CLI.
- A Claude fork starts in the parent's working folder. If the folder is
  gone, the host refuses to create a side chat or ask in one.
- A Claude answer may take 60 s, plus 2 s per MiB of transcript over
  10 MiB, at most 3 minutes.
- When an admitted question gets no answer, `musterd.log` has one
  `side chat … no answer from …` line with the reason, such as a timeout,
  the exit code and the first line of the CLI's error output, or a folder
  removed after admission. A refused question logs
  `side chat for session … refused: cwd missing`. Neither line holds the
  question or the answer.
- A conversation from Orca's own Claude config folder gets no side chat.

## Worker processes

The daemon reads the evidence below every three seconds on macOS and
Windows (`musterd/src/agent_bridge.rs`: `native_apps`, `app_workers`) and
hands it to `AgentService::observe_runtime`. It never drives an app with it.

### Claude Code workers

Claude Code runs one worker for each open desktop session. The worker
registers itself in `~/.claude/sessions/<pid>.json`, which
`muster-agent/src/claude_runtime.rs` parses:

| Field | macOS | Windows |
|---|---|---|
| `pidDomain` | `darwin` | `win32:<host name>`, in lower case |
| `procStart` | `ps lstart` in UTC | the process's creation FILETIME, in decimal |
| `messagingSocketPath` | `/tmp/cc-socks/<pid>.sock` | a named pipe |
| `status` | `busy`, `waiting`, `idle` | the same |

The registration counts for the process with that pid, that launch and
Claude Code's signature: `claude_runtime_sessions` in
`muster-platform/src/macos/procs.rs` and
`muster-platform/src/windows/procs.rs`. An exited worker shows the session
idle. A registration of another host, or one that cannot be read or
verified, leaves the activity unconfirmed. Windows checks each worker
executable's signature once while the file stays the same.

### Codex desktop workers

`muster-platform/src/macos/procs.rs` (`desktop_codex_workers`) lists the
ChatGPT app's Codex workers from kernel process rows. A `codex` executable
inside the app bundle is a worker only if its launch line reaches the same
bundle's main executable within three launchers, through the app's own
helpers or Muster's relay `Contents/Helpers/muster-codex-desktop`. While a
worker holds a thread's rollout, the rollout decides the thread's state;
the window's approval prompt still outranks it. Otherwise the window's
evidence is shown.

On Windows, `codex_threads` in `muster-platform/src/windows/procs.rs` finds
a loaded thread by its writer lock
(`<CODEX_HOME>/thread-writer-locks/<thread id>.lock`). The process holding
the lock must be a `codex.exe` in the official app package's folder, started
by that app's `ChatGPT.exe` directly or through `muster-codex-desktop.exe`
beside the daemon. `AgentService::codex_rollouts` finds the thread's
rollout, which then decides its state as on a Mac.

### End process for a Claude desktop worker

On macOS, a Claude Code desktop session offers End process
(`claude.toml`: `end_process = true`). `service::end_process::end_desktop_process`
signals only a worker that:

- is named by `~/.claude/sessions/<pid>.json` for this session;
- has been idle for at least 600 s;
- has only file-monitor children;
- reads the same on two reads.

It sends one SIGTERM and waits 5 s. A worker still alive is an unknown
outcome (`END_PROCESS_NO_EXIT`) and gets no second signal. The operation
holds the provider queue and the desktop lock. The request, ledger and
client confirmation are the same as for CLI sessions
([NATIVE_CLI.md](NATIVE_CLI.md)). The signal itself is in
`muster-platform/src/macos/terminate.rs`.

## Idle compaction

Off until the Mac's owner runs `muster debug idle-compact on` (local key
`agent.idle_compact`; `off` and `status` also work). Claude Code only.

- A conversation idle 30 to 60 minutes gets `/compact` once per idle period,
  one conversation per tick, through the same provider queue, navigation and
  native write as a send. A draft is kept. Claude's command record confirms
  it.
- Missing Accessibility or a manual Locked Use lease skips the tick.
- An unlocked Mac shows a notice at the top right, waits for a pause in
  local input, and keeps the notice until Claude records the compaction.
- A locked Mac compacts under its own unattended Locked Use lease, only when
  the owner allows locked control.

Code: `muster-agent/src/idle_compact.rs`, `musterd/src/idle_compact.rs`.

## Composer suggestions

For a Claude Code session, `musterd/src/composer_suggestion.rs`
(`DesktopFirst`) reads Claude Desktop's own composer suggestion before
forking a prediction. It reads only when the Mac has been unattended for
30 s, is unlocked, Accessibility is granted, the desktop task turn is free
and the session is already on screen. A skipped or blank read falls back to
the fork (`muster-agent/src/prediction.rs`, which skips transcripts over
32 MiB). Codex always uses the fork.

## ChatGPT Dots

Each verified ChatGPT catalog identity has one Dots home row, deduplicated
across devices with the local host preferred. Opening it dispatches
`codex://dots` to the running app's bundle and waits for the page to
confirm (`muster-platform/src/native_chat.rs`).

## Subagents

Shared Rust derives each desktop subagent's state from the agent service's
turn evidence (`service/projection.rs`, `subagent_turn`) and groups them as
Waiting, Working, Done and Status unknown (`render.rs`, `subagent_groups`).

## Limits

- The apps' routes, registry files and Accessibility trees are observed
  behavior and can change with an app update. Mismatches fail closed.
- Creation needs the directory to be listed by the app already.
- Codex creation needs the Codex (ChatGPT) app running.
- Side chats need the provider's native CLI on the host.
- End process stops only an idle Claude desktop worker with no background
  work.

## Testing

Run from `src/muster`:

```sh
cargo test -p muster-agent --lib native_runtime
cargo test -p muster-agent --lib native_sidebar
cargo test -p muster-agent --lib side_chat
cargo test -p muster-agent --lib idle_compact
cargo test -p muster-agent --lib end_process
cargo test -p muster-agent --lib route
cargo test -p musterd --lib native_create
cargo test -p musterd --lib composer_suggestion
cargo test -p muster-platform --lib procs
```

Device acceptance needs an unlocked Mac with the app running, a listed
scratch directory and the person's approval to send one test message from a
new session. Test on a Mac where no Locked Use lease is held, and leave the
person's other windows and drafts untouched.
