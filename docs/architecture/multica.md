# Multica Management

Decisions: [ADR 0014](../adr/0014-multica.md).

Part of the [Muster architecture](../ARCHITECTURE.md). Section numbers are shared across all parts, so a reference such as §3.6.2 means the same section wherever it appears.

## 3.6.5 Multica Management and the Native Runtime Bridge

Multica is an external task scheduler: a service, a daemon that claims tasks,
and a CLI. Muster runs the Multica daemon and CLI in a **managed Apple
container** on a Mac, and serves the provider work on the **Mac host** behind
a private bridge (`MUSTER_NATIVE_V1`). The daemon's login and scheduler state
stay in the container. Codex and Claude run on the host, as desktop apps or
native CLIs. The operator runbook (install, login, upgrade, migration) is
[deploy/multica/README.md](../../src/muster/deploy/multica/README.md).

```mermaid
flowchart LR
    D[Multica daemon<br/>in the container] -->|wrapper, TCP on the<br/>private gateway| B[musterd::multica::bridge]
    B --> H[muster-acp<br/>native_host / scheduler]
    H --> A[Codex or Claude<br/>desktop app]
    H --> C[native CLI route]
    W[Multica tab on this Mac] -->|local RPC| M[musterd::multica]
    R[Multica tab on another device] -->|PeerLink, multica.view| M
    M -->|one-shot exec| Q[container CLI]
```

The first integration, an ACP stdio shim (`deploy/multica/acp-bridge.py`,
`muster acp`, a kiro-cli alias), is history. `muster acp` still exists behind
the default-off `offer_tasks` policy; it is not the managed path.

Ownership of the state machine is entirely Shared Rust; the platform shells
render a projection and do only OS lifecycle work:

| Concern | Owner | Invariant |
|---|---|---|
| Container install/adopt, config validation, keep-alive, stopped/installed/unauthenticated classification, data-root acceptance | `musterd::multica` (`multica.rs`) | Local-owner-only administration; never silently replaces an existing container or erases its files; a changed root is adopted only after an attended offline migration with the old path absent |
| Guided install stages, bounded and redacted output, timeout, exclusivity | `musterd::multica::installation` | 64 KiB retained, bounded lines, control sequences removed, credential-bearing lines suppressed; one install at a time; an uncertain outcome is reported, never retried |
| Data image | `musterd::multica::image` | Mounted as the user before a stopped container starts; never hides files in an unmounted root |
| Guest checks | `musterd::multica::guest_shell` | One long-lived guest shell per container start; one-shot exec as fallback |
| Private gateway listener, token handshake, session key, provider dispatch | `musterd::multica::bridge` | Binds only the container's private gateway; host UDS never bridged; handshake requires the bridge token and a task-scoped key that includes `MULTICA_TASK_ID`; wrapper environment accepts only `MULTICA_*` names |
| Provider protocol translation, pending-session binding, task credentials | `muster-acp` (`native_host`, `scheduler`, `native_issue`) | Pinned destination per session; final answer only after the provider ends the turn; task credentials revoked at turn end and stale launchers at daemon start; no replay of an ambiguous outcome |
| Per-provider runtime routes | validation and destinations in `muster_agent::native_runtime`; storage, inventory and projection in `musterd::multica::routes` | Changed only by ROUTE; a route applies to unpinned tasks only; every routed or pinned program is a native executable outside the container-writable roots; an explicit route never falls back |
| Host-only state | `musterd::multica::host_state` | Everything the host runs or that carries a task credential lives beside `multica.json`, never under a mounted root |
| Locked or unattended first turns | `musterd::scheduler` (`multica_create`, `trusted_multica`) | One operation per run; the grant closes after the first turn |
| Workbench reads, writes, ownership, sharing | `musterd::multica` (`browse`, `operations`, `ownership`, `service`, `task_session`); registry in `muster-store` (`multica.rs`) | Host-only writes; owned sessions never reach ordinary agent paths; sharing is default off and view only |
| Install progress, reconnect recovery, status and remote projection | `muster-app-core::update::multica` | Polls only during an outstanding install; one request in flight; request generations drop late replies; the shell never infers success from logs |

### Container and data root

- **Container.** Apple `container` runs `debian:bookworm-slim` with `--init`,
  two CPUs and 2 GiB. Install adds `curl`, `ca-certificates`, `socat`, `git`,
  `openssh-client` and the Multica CLI from the operator's HTTPS installer.
  Login is a terminal command that Settings shows; the app never logs in.
- **Data root.** Default `~/Documents/Multica`, or another absolute path.
  It is mounted at `/muster`; `config/` is mounted at `/root/.multica`, and
  `workspaces/` at the same absolute path on host and guest, so task working
  directories are valid on both sides. A new root carries a `.muster-owned`
  marker and is mode 0700; a non-empty directory without the marker is
  refused. The data root holds only what the container needs: the bridge token
  and the provider wrappers (`runtime-command`, `runtime-codex`,
  `runtime-claude`).
- **Adoption.** An existing container is adopted as is: Muster reads its id,
  mounts and URLs and keeps its tools and login.
- **Migration.** A changed root is accepted only after an attended offline
  migration: the container is stopped, every bind mount names the new root and
  the old path is gone. There is no compatibility link. Until then
  `MulticaStatus.migration_required` is set and saves are refused.
- **Data image.** When `<data root>.sparsebundle` exists beside the root,
  `image::prepare` mounts it before a stopped container starts or an install
  prepares the root: `hdiutil attach -nomount`, then
  `/sbin/mount_apfs -o nobrowse,noowners` on the APFS volume. A root that is
  already a mount point is left alone; an unmounted root that holds files is
  refused; a failure stops the start until the next pass.
- **No in-app upgrade.** There is no upgrade, image pull, stop or rollback
  action. `MulticaStatus.version` is the guest `multica --version`, for
  diagnosis only. See [DESKTOP_UPDATES.md](../DESKTOP_UPDATES.md) and the
  runbook.
- **Runtime repair.** Apple's container runtime leaks resources per exec until
  the container stops. The pinned patch and the attended move of older
  containers to `--init` are operator steps in
  [deploy/container/README.md](../../src/muster/deploy/container/README.md).

### Supervision

Keep-alive opts the container and the Multica daemon into musterd's
supervisor, which runs whether or not the app is open.

1. Every 15 seconds it reads container state with `container list` and starts
   a stopped container.
2. Through the container's guest shell it probes the daemon and starts it when
   it is gone. The daemon counts as running when its pid file names a live
   Multica process or a `/proc/<pid>/exe` scan finds one; `running` does not
   mean logged in.
3. It reconciles the bridge listener, the token and both providers' wrappers.
   A successful reconciliation is cached per container start, configuration,
   bridge and destinations, and rechecked at most every five minutes.

The guest shell is one `container exec -i … sh -c` per container start, keyed
by the container's name and start time. A request it cannot serve falls back to
a one-shot exec. A failed shell is not reopened for that start for five
minutes (`DAEMON_RECHECK`); without a shell, a daemon seen running is not
probed again for five minutes. Starting the daemon, the version read,
browsing, task sessions and Settings actions use one-shot execs.

With keep-alive off and the bridge opted in, only a running container's bridge
and wrappers are reconciled; nothing is started. The supervisor restarts only
the container and the daemon, never a task or a provider send.

### Runtime bridge

The Multica daemon launches Muster's wrappers, `/usr/local/bin/codex` and
`/usr/local/bin/muster-native-claude` (`MULTICA_CODEX_PATH`,
`MULTICA_NATIVE_CLAUDE_PATH`). A wrapper:

1. reads the bridge host, port and token at each launch;
2. connects over TCP to the host bridge on the container's private gateway,
   with a five-second connect bound;
3. sends the token, `MUSTER_NATIVE_V1`, the provider, its working directory,
   arguments and `MULTICA_*` environment;
4. relays stdio until the transport ends, which ends the wrapper even while
   the scheduler keeps stdin open.

The bridge rejects a connection without `MULTICA_TASK_ID` before any process
starts. It accepts Codex launches only as `app-server`,
`app-server --listen stdio://` or no arguments, and Claude launches only with
stream-json input. It then hands the task to `muster-acp`, which translates the
provider protocol, binds the native session and holds task credentials:

- The destination is chosen before creation and pinned (see
  [routes](#runtime-routes)). A pending binding and a submit-attempted state
  are written before native dispatch and replaced by the confirmed provider id.
  Resume resolves that binding and never creates a new conversation after an
  ambiguous first turn.
- A final answer is emitted only after the provider ends the turn. A failed
  turn emits a terminal error; a cancelled turn has no final answer.
- For a managed assignment the adapter may add the issue's title and
  description, read with that run's task token (`native_issue.rs`).
- A task's credential is held in a launcher in the host-only store. Only the
  scheduler CLI child receives it; the task sees only the launcher's path. The
  launcher is deleted when the turn ends.

Desktop creation and sends themselves follow
[NATIVE_SESSIONS.md](../NATIVE_SESSIONS.md) and
[DESKTOP_WRITERS.md](../DESKTOP_WRITERS.md).

When the container's gateway changes, the bridge binds a new listener, mints a
new token, ends the old listener and its connections, revokes the old
launchers, and rewrites the token and wrappers. The guest daemon keeps running;
its next launch reads the new address.

### Runtime routes

Each provider has a route (`RouteKind`), stored in `multica.json` as
`routes.<provider>` and changed only by the ROUTE action:

| Route | Runs |
|---|---|
| `auto` (default) | The desktop app when installed, else the native CLI; an installed app that is stopped, windowless or locked never selects the CLI |
| `desktop` | The subscription desktop app |
| `cli` | The native CLI that `program::resolve` finds |
| `orca` | Codex only: the standalone native `codex` Orca would run, offered while Orca is installed |
| `muster_gateway` | The native CLI through the host model gateway with a route version, in a private profile `multica-gateway/<task key>`; personal provider credentials are cleared ([NATIVE_CLI.md](../NATIVE_CLI.md)) |
| `custom` | A chosen absolute native executable |

Every program a route runs or a pin names must be an absolute native Mach-O or
ELF executable outside the roots the container can write, by its name and by
the file it resolves to. An explicit route whose runtime is missing is
unavailable and new tasks are refused; it never falls back. A Codex launch
with no arguments runs `app-server` on the CLI routes. `MulticaStatus.routes`
projects each provider's stored route, every choice with its availability, and
what a new task would use; Settings shows it as "Runtime routing".

Pins are never re-routed. A pin lives in `multica-pins/<task key>`. A Muster gateway
pin is a JSON record that older daemons refuse as unreadable. A pin an older
daemon left at `<data root>/.runtime-sessions/<task key>/destination` is
verified against today's rules, copied once and not read again.

### Host-only state

Everything the bridge executes on the host, or that carries a task credential,
lives beside `multica.json` in the daemon's state directory:

| Path beside `multica.json` | Holds |
|---|---|
| `multica-bin/multica` | The host Multica CLI |
| `multica-credentials/multica-<random>` | One desktop task's launcher, for the length of its turn |
| `multica-installer/install.sh` | The downloaded installer, removed after it runs |
| `multica-sessions/<task>/` | One desktop task's session bindings |
| `multica-pins/<task key>` | One task's pinned destination |
| `multica-gateway/<task key>/` | One Muster gateway task's private CLI profile |
| `multica-trusted-dispatch.json` | The owner's trusted-dispatch enrollment, when present |

Each directory is mode 0700 and owned by the daemon user. A link, a foreign
owner or a place inside a container-writable root is refused before anything
is created (`host_state.rs`). A forwarded CLI's `PATH` is `multica-bin`
followed by the daemon's absolute entries outside every mounted root. Files
the host writes into the data root are created exclusively and renamed into
place; the host never reads them back. The container is never created or
started while a bind-mount source below the data root is anything but a plain
directory. Older daemons' `<data root>/bin` and
`<data root>/.runtime-sessions` bindings are never run or read.

### First turns on a locked or unattended Mac

A run's first turn goes through one scheduler operation
(`scheduler/multica_create.rs`), for Codex and Claude alike:

1. The run directory must be `<root>/<workspace>/<run[..8]>/workdir`. The
   session is created in the workspace folder, `<root>/<workspace>`, with a
   brief that names the run directory, followed by the run's first turn
   unchanged. The owner adds each workspace folder once to each app (a ChatGPT
   project, a Claude environment); Muster never adds one.
2. On an unlocked Mac the turn is created at once. A project the owner mapped
   in the trusted-dispatch enrollment (`unlocked_projects`) runs instead in
   its mapped directory with the issue text read from the service.
3. On a locked Mac a matching task grant admits the turn. Otherwise the daemon
   holds a proposal for up to one minute, showing the canonical directory, the
   SHA-256 of the exact first prompt and its text, for the owner to grant
   through the local-only grant RPC.
4. With a trusted-dispatch enrollment (`scheduler/trusted_multica.rs`), the
   host reads the service itself and grants a Codex run only for a new issue
   the owner created and assigned directly to the enrolled agent, on its first
   attempt, in the expected directory.
5. A run that arrives during a Locked Use transaction waits for it to end
   before it reads whether the Mac is locked.
6. The grant closes when the operation returns, whatever the outcome. A
   repeat answers the record; the task id is never granted again.

Grant and Locked Use rules in general are in [LOCKED_USE.md](../LOCKED_USE.md).

### Workbench, task ownership and sharing

#### Local workbench

The Multica tab is a native workbench over the container's logged-in CLI. It
shows workspaces, issues, issue details, runs, comments, agents and runtimes.

- **Reads** (`MulticaBrowse`, `browse.rs`) run allowlisted commands with
  bounded output, time and page size, project only explicit public fields,
  and never switch the CLI's default workspace or export its login.
- **Writes** (`MulticaMutation`, `operations.rs`) are for the host only:
  agent name, description, instructions, model and concurrency; issue create
  and edit (new issues are unassigned backlog); assignment and status with
  `--no-start`; plain comments; cancelling an exact run. Comments with `@` or
  a `mention:` link are refused, because a mention can start unbound work.
  Start and rerun are unavailable.
- Each write validates the workspace and exact resource, re-reads it and
  rejects a stale revision (a preflight, not an upstream compare-and-swap),
  runs one at a time, and is recorded in the operation ledger before its
  command runs. An identical repeat never reruns; a changed request with the
  same operation id conflicts; an uncertain result stays unknown.
- App-core keeps one Multica request in flight and a request generation that
  drops late replies after the device, workspace or selection changes.
- The experimental [GPUI desktop viewer](../CONVERSATION_WORKBENCH.md#experimental-gpui-desktop-client)
  uses this same projection. It discards editors when the selected host,
  workspace or edited revision changes. The host can confirm an exact run
  cancellation, request an attended DSH App session or change the shared
  workspace set. The viewer never retries a mutation on reconnect.

#### Task ownership

`muster-store` (`multica.rs`) keeps an ownership registry. A record names the
task (device, service, workspace, task id), the run, the role, the profile,
the native session (device, provider, store, session id), the canonical
working directory, the requester and the operation.

- The native session identity is reserved durably before any provider action.
  A record moves from `reserved` to `bound` on an exact receipt and to
  `ended` later. An unfinished reservation becomes `unconfirmed` after a
  restart; a receipt conflict keeps its evidence. Unknown outcomes are never
  replayed or removed.
- One native session belongs to one task. Ended sessions stay owned. Nothing
  is adopted, migrated or reassigned by directory, title or prompt.
- Owners are only ever added. `Store::multica_owner_set` caches the set until
  the count changes, and `multica::ownership::Ownership` checks a whole pass
  (a catalog page, a session's children, a watch) against one read.
- An owned session is refused at every ordinary agent boundary: catalog and
  search before pagination, children, direct session and managed-terminal
  requests, asynchronous reads before publication, and watches, which end when
  ownership changes. Missing discovery can only deny a known owned id. Clients
  clear revoked projections, and cached history is shown only after an
  authorized first watch event.

Today the only production writer is the DSH App task session below. Sessions
the bridge creates for Codex and Claude runs keep their bindings in
`multica-sessions/` and are not yet in the registry, so they still appear in
Agents.

#### DSH App task sessions

On the unlocked host Mac, an issue's detail offers "create task session in
DSH App" and "resume original session" (`task_session.rs`). These are attended
actions, not scheduler runs:

1. The CLI's authenticated principal is resolved to one workspace member and
   bound with the HTTPS service.
2. One session slot per issue is reserved in the registry with a fresh native
   id before the host is touched.
3. Create calls the DSH plugin's `task.create.v1` after verifying that the
   plugin runs inside the signed DSH App. Reopen uses `task.inspect.v1` and
   `task.resume.v1` on the persisted binding only.
4. Neither action sends a prompt, launches a CLI, adopts a personal session or
   reports an upstream run. A lost create reply is reconciled only when an
   explicit reopen observes the reserved id.

The plugin side is in [DEEPSEEK_HARNESS.md](../DEEPSEEK_HARNESS.md).

#### Sharing with other devices

Sharing is a host-local setting, off by default (`LocalPolicy.offer_multica`),
limited to workspaces the owner selects (`MulticaService` GET and SAVE; only
the host saves). Remote devices browse the same read-only workbench over
PeerLink:

| Request | The host checks |
|---|---|
| Service descriptor | Active roster member; returns the version and whether the host offers view or control to that member |
| Workspaces, issues, runs, comments | `offer_multica`, `multica.view`, the selected workspace set, policy and roster rechecked before returning |
| Edits, installation, routes, sharing | Local owner only; never opened by a remote scope |

- The descriptor and projections carry no host paths, installation logs or
  credentials. The workspace list is filtered before a workspace is chosen or
  queried.
- `multica.view` and `multica.control` are appended to the canonical scope
  order. They are issued only after every active roster member proves it
  parses them through the fixed-payload `roster-scopes` metadata service;
  offline or old members block issuance, and initial enrollment cannot include
  them. Control requires view, but the descriptor always reports control
  unavailable.
- Mac and iPhone show a Rust-owned device selector. The tab is visible when
  this Mac has Multica installed or a remote target offers it. An offline or
  revoked target clears its content, and backgrounding drops outstanding
  remote results.

#### Not built yet

- A DSH runtime for the scheduler (an executor that drives the DSH App for
  Multica runs), task credential delivery into DSH, and unattended DSH
  scheduling. When built, the DSH destination must not fall back to a CLI and
  needs its own grant type with defined limits; the Codex and Claude fallback
  policy does not apply to it.
- Registry entries for sessions the bridge creates, migration of older
  bindings, and task transcripts opened from the Multica tab.
- Remote control: prompts, approvals and interrupts from another device.

Isolated contract evidence for the DSH App host is in
[MULTICA-DSH-P0-2026-11-06.md](../validation/MULTICA-DSH-P0-2026-11-06.md).

### The legacy ACP entry

`muster acp` (crate `muster-acp`, served by `muster-cli`) speaks ACP on stdio
for an external scheduler. It and its probe refuse unless the owner turned on
`LocalPolicy.offer_tasks`, which is off by default. `acp-bridge.py` and the
kiro-cli alias are records only; the bridge removes a stale alias it wrote.
`OrcaCreateRequest.env` still carries a session-scoped provider environment,
held in memory only, with validated names and dynamic-linker names refused.
The daemon validation record of that era is
[MULTICA-DAEMON-2026-10-21.md](../validation/MULTICA-DAEMON-2026-10-21.md).

### Testing

- Rust unit tests in `musterd/src/multica.rs` and `musterd/src/multica/`
  (`bridge.rs`, `guest_shell.rs`, `host_state.rs`, `image.rs`, `routes.rs`,
  `browse.rs`, `operations.rs`, `task_session.rs`) use fake `container`,
  `hdiutil` and `mount_apfs` executables and temporary directories.
- `musterd/src/scheduler/multica_create.rs` and `trusted_multica.rs` cover
  grants, the workspace folder and trusted dispatch.
- `muster-store/src/multica.rs` covers the registry;
  `muster-net/src/scope_compat.rs` the scope proof;
  `muster-acp/src/scheduler.rs` terminal frames;
  `muster-app-core/tests/multica_install.rs` install progress and reconnect.
- `src/muster/deploy/multica/tests/test_runtime_command.py` drives the wrapper
  with a fake `socat`.
- Not covered by tests: a real container and installer, terminal login, a
  real scheduler task through each route, reboot and app-upgrade recovery, and
  sharing between real devices.

### Managed CLI destination

The owner selects an enabled route version per CLI. The host-only JSON pin
holds the program, the muster_gateway discriminator and the version, whose
prefix is the logical model. The task key selects a private profile. An
unknown or retired route, an old gateway pin or a gateway pin supplied by
the guest is unavailable. A resumed task rechecks the executable and gets
a fresh scoped lease. See [model migration](../MODEL_GATEWAY.md).
