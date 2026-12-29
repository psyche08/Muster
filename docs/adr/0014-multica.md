# ADR 0014: Multica

- Date: 2026-12-18
- Status: Accepted
- Domain: multica
- Fact document: [multica.md](../architecture/multica.md)
- Related: [ADR 0003](0003-identity-and-access.md), [ADR 0004](0004-locked-use.md),
  [ADR 0005](0005-desktop-writers.md), [ADR 0007](0007-native-desktop-sessions.md),
  [ADR 0008](0008-native-cli-sessions.md), [ADR 0009](0009-session-catalog.md),
  [ADR 0012](0012-deepseek-harness.md)

## Context

Multica is an external task scheduler: a service, a daemon that claims tasks,
and a CLI. Muster lets a Mac serve as a Multica runtime. The Multica daemon
and its login run in an Apple container that Muster installs and supervises.
Provider work runs on the Mac itself, where the Codex and Claude apps and CLIs
are, behind a private bridge. Muster also shows Multica's workspaces in a
native workbench and lets the owner share them with other devices.

Several forces shaped this:

- The container is less trusted than the host. It can write its own data
  root, so nothing the host executes or trusts may live there.
- Apple's container runtime leaks resources for every `container exec` until
  the container stops, so supervision must spend few execs.
- A run often arrives while the Mac is locked or nobody is at it, and the
  provider apps can only be driven at an unlocked console or under Locked Use.
- A session a Multica task owns must not also be driven as an ordinary agent
  session.

This record consolidates the archived records listed under "Records it
replaces". The first integration, an ACP stdio shim, is history; only its
opt-in switch and its session environment field remain.

## Decision

Use host-issued versions for managed CLI tasks. A guest cannot supply a
managed pin. Revalidate authorization, program and scope on each launch.
Keep retired task destinations unavailable even when a new route exists.

### 1. Shared Rust owns Multica

- The management state machine lives in `musterd::multica`: install and
  adopt, configuration validation, keep-alive, the stopped, installed and
  unauthenticated states, and data-root acceptance. Installation diagnostics
  live in `musterd::multica::installation`, the bridge in
  `musterd::multica::bridge`, the provider protocol and task credentials in
  `muster-acp` (`native_host`, `scheduler`), destination choice in
  `muster_agent::native_runtime`, and install progress in
  `muster-app-core::update::multica`. The shells render the projection and do
  only OS lifecycle work. (was 0051, 0077, 0374)
- Administration is local-owner only, through `MulticaRequest` actions CHECK,
  SAVE, INSTALL, PROGRESS and ROUTE. Settings offers installation and
  configuration. The Multica tab appears when Rust observes an installed
  container or a shared remote service. (was 0051, 0072, 0077, 0161, 0374)

### 2. Container and data root

- Muster creates the container with Apple `container` from
  `debian:bookworm-slim` with `--init`, two CPUs and 2 GiB. The data root is
  mounted at `/muster`, its `config/` at `/root/.multica`, and its
  `workspaces/` at the same absolute path on host and guest. The guest gets
  `curl`, `ca-certificates`, `socat`, `git`, `openssh-client` and the Multica
  CLI from the operator's HTTPS installer. No private endpoint or credential
  is compiled in. Login stays a terminal step. (was 0051, 0060, 0156)
- The default data root is `~/Documents/Multica`; the owner may choose another
  absolute path. A new install refuses a non-empty directory that lacks
  Muster's `.muster-owned` marker. The root is mode 0700. (was 0051)
- An existing container is adopted without change: Muster reads its mounts and
  URLs and keeps its tools and login. Muster never silently replaces a
  container or erases its files. An app update never recreates a container;
  moving an existing one to `--init`, and the Apple runtime patch, are
  operator steps (`src/muster/deploy/container/`). (was 0051, 0156, 0456)
- A changed data root is accepted only after an attended offline migration:
  the old path is gone and every bind mount names the new root. Muster never
  creates a compatibility link and never rewrites Apple's private container
  metadata. While mounts and root disagree, `MulticaStatus.migration_required`
  is set and saves are refused. (was 0054, 0077)
- A data root is backed by an image when `<data root>.sparsebundle` exists
  beside it; the image is the only setting. Before a stopped container starts,
  and before an install prepares the root, `multica::image::prepare` attaches
  the image with `hdiutil attach -nomount` and mounts its APFS volume as the
  user with `/sbin/mount_apfs -o nobrowse,noowners`. A root that is already a
  mount point is left alone. An unmounted root that holds files is refused, so
  a mount never hides files. After a failed mount only a mount point that
  `prepare` created is removed. Any failure stops the start, and the next pass
  tries again. (was 0130, 0133)
- There is no in-app Multica upgrade, image pull, stop or rollback.
  `MulticaStatus.version` shows the guest `multica --version` as a diagnostic
  only. Upgrades follow the manual runbook. (was 0077)
- Installation runs in a native sheet with Rust-owned stages and live output.
  App-core polls PROGRESS only while an installation is outstanding and
  recovers it after a reconnect. The daemon keeps the latest 64 KiB of output,
  bounds each line, removes control sequences and suppresses credential-bearing
  lines and URL values. One installation runs at a time, closing the sheet
  does not cancel it, and an uncertain outcome is reported, never retried.
  (was 0072)

### 3. Supervision

- Keep-alive is opt-in. The daemon's supervisor runs whether or not the app is
  open. It reads container state every 15 seconds with `container list` and
  starts a stopped container at once. It restarts only the container and the
  Multica daemon, never a task or a provider send. With keep-alive off and
  the bridge opted in, it reconciles only a running container's bridge and
  wrappers. (was 0051, 0077, 0456)
- Guest checks go through one long-lived shell per container start
  (`multica::guest_shell`), keyed by the container's name and start time. The
  daemon probe runs on every pass through it, as do wrapper reconciliation and
  the status read's checks. A request the shell cannot serve falls back to a
  one-shot exec. A failed shell is not reopened for that start for five
  minutes, and without a shell a daemon seen running is not probed again for
  five minutes. Starting the daemon, the version read, browsing, task sessions
  and Settings actions use one-shot execs. (was 0456)
- Wrapper reconciliation is cached per container start, configuration, bridge
  and provider destinations, and rechecked at most every five minutes. A
  failure is not cached. Both providers' steps go to the guest in one request.
  (was 0156, 0456)
- The daemon is running when its pid file names a live Multica process or,
  failing that, a `/proc/<pid>/exe` scan finds one. `running` means a process
  is present, not that it is logged in or healthy. A stopped container, a
  stopped daemon and a missing login are reported separately. (was 0051, 0078)

### 4. The runtime bridge

- The guest daemon launches Muster's wrappers, `/usr/local/bin/codex` and
  `/usr/local/bin/muster-native-claude` (`MULTICA_CODEX_PATH`,
  `MULTICA_NATIVE_CLAUDE_PATH`). Each wrapper connects over TCP to the host
  bridge, which binds only the container's private gateway address. musterd's
  own Unix socket is never bridged. (was 0051, 0064, 0077)
- The handshake is the bridge token, then `MUSTER_NATIVE_V1`, a provider
  (`codex` or `claude`), a bounded launch and the task's `MULTICA_*`
  environment. A connection without `MULTICA_TASK_ID` is rejected before any
  process starts, so anonymous connections cannot share a task's session key.
  Codex launches are accepted only as `app-server`,
  `app-server --listen stdio://` or no arguments; Claude only with
  stream-json. (was 0064, 0077, 0374)
- When the container's gateway changes, the bridge binds a new listener, mints
  a new token, ends the old listener and its connections, revokes the old
  bridge's task launchers, and rewrites the token and wrappers. A failed bind
  leaves the old bridge for the next pass. The guest daemon is not restarted.
  (was 0126)
- The wrapper (`runtime-command`) owns its transport: a five-second connect
  bound, and a failed transport ends the wrapper even while the scheduler
  keeps stdin open. There is no idle timeout on provider work. (was 0060)
- The provider protocol is translated in Shared Rust into real Codex
  app-server and Claude stream-json streams. A final answer is emitted only
  after the provider ends the turn; a failed or cancelled turn never yields
  one. Unsupported scheduler controls are refused. (was 0060, 0064)
- Each task's destination is chosen before creation and pinned (§5). A pending
  binding and a submit-attempted state are persisted before native dispatch
  and replaced by the confirmed provider id. Resume resolves that binding and
  never creates a new conversation after an ambiguous first turn. Completion
  needs provider transcript evidence. An unknown outcome is never replayed.
  (was 0064)
- Task credentials stay on the host. A task-scoped launcher supplies them
  only to the scheduler CLI child; the task sees only the launcher's path. The
  launcher is deleted when the turn ends; stale launchers are revoked at daemon
  start and before each new listener. No token enters a prompt, URL, global
  environment or app ABI. (was 0064, 0077, 0379)
- Desktop creation and sends follow [ADR 0007](0007-native-desktop-sessions.md)
  and [ADR 0005](0005-desktop-writers.md). A Codex receipt matches either the
  exact composer input or its deterministic serialization. For a managed
  assignment, the adapter may add the issue's title and description, fetched
  with that run's task token after checking the issue, workspace, assignee and
  live run (`muster-acp/src/native_issue.rs`). (was 0064, 0191)

### 5. Runtime routes and pins

- Each provider has a route (`muster_agent::native_runtime::RouteKind`):
  `auto` (the default: the desktop app when installed, else the native CLI),
  `desktop`, `cli`, `orca` (Codex only: the standalone `codex` Orca would run),
  `muster_gateway` (the CLI through the host model gateway with a route version) and
  `custom` (a chosen executable). Routes are stored in `multica.json` as
  `routes.<provider>` and changed only by ROUTE, which is refused before
  Multica is installed or adopted. `MulticaStatus.routes` projects every
  choice with its availability. (was 0064, 0374)
- Every program a route runs or a pin names is an absolute native Mach-O or
  ELF executable outside the roots the container can write, by its name and
  by the file it resolves to. Scripts and Node wrappers serve no route. An
  explicit route whose runtime is missing is unavailable; it never falls back
  to another. A stored kind the daemon does not know is unavailable too.
  (was 0374)
- Pins are never re-routed. `desktop` resumes only while the app is
  installed; a CLI pin keeps its path; a Muster gateway pin is a JSON record that
  older daemons refuse as unreadable. Pins live in the host-only store
  (`multica-pins/<task key>`). A legacy pin from the data root is verified
  against the program rule and today's choices, copied once and not read
  again. (was 0374)
- The managed route runs the CLI with a private per-task profile
  (`multica-gateway/<task key>`) and clears personal provider credentials. The
  managed CLI itself is [ADR 0008](0008-native-cli-sessions.md). A Codex launch
  with no arguments runs `app-server` on the CLI routes. (was 0374)

### 6. What the host trusts stays out of the container's reach

- Everything the bridge executes on the host, or that carries a task
  credential, lives beside `multica.json`: `multica-bin/multica` (the host
  CLI), `multica-credentials/` (task launchers), `multica-installer/`
  (the downloaded installer, removed after it runs), `multica-sessions/<task>/`
  (desktop session bindings), `multica-pins/` and `multica-gateway/`. Each is a
  0700 directory owned by the daemon user. A link, a foreign owner, or a place
  inside a container-writable root is refused before anything is created.
  (was 0374, 0379)
- A forwarded CLI's `PATH` is `multica-bin` followed by the daemon's absolute
  entries outside every mounted root. The host CLI comes only from a local
  copy outside those roots or from the HTTPS installer run with
  `MULTICA_BIN_DIR` set to `multica-bin`. A copy left in `<data root>/bin`, or
  bindings left in `<data root>/.runtime-sessions`, are never run or read.
  (was 0379)
- Every host write into the data root (token, wrappers) goes to a new file
  created exclusively and renamed over the target. The host never reads back,
  executes or trusts these files. (was 0379)
- The container is never created or started while a bind-mount source below
  the data root is anything but a plain directory. (was 0379)

### 7. First turns while the Mac is locked or unattended

- A first turn uses one scheduler operation per run, for Codex and Claude
  alike. On a locked Mac a matching task grant admits it at once. Otherwise
  the daemon holds a proposal for up to one minute. Its status shows the
  canonical directory, the SHA-256 of the exact first prompt and the text, and
  the local owner or a trusted local scheduler grants it through the
  local-only grant RPC. The guest cannot mint, extend or revoke a grant. Grant
  and Locked Use rules in general are [ADR 0004](0004-locked-use.md).
  (was 0184, 0221)
- The owner may enroll trusted direct dispatch once
  (`multica-trusted-dispatch.json`): one HTTPS service, workspace, member,
  Codex agent, runtime, runtime daemon and host root. A private host
  credential lets musterd read the service itself. Only a new issue the owner
  created and assigned directly to that agent qualifies, on its first attempt,
  in the expected directory, with an unchanged creation time. Edited,
  ambiguous, stale or mismatched dispatches are refused. (was 0187)
- The enrollment may map a Multica project to a canonical local directory. On
  an unlocked Mac a verified initial assignment for that project runs in the
  mapped directory with the issue text read from the service. (was 0192, 0221)
- Otherwise a first turn is created in the run's workspace folder,
  `<root>/<workspace>`. A run directory that is not
  `<workspace>/<run[..8]>/workdir` is invalid. The submitted turn is a brief
  that names the run directory, then the run's own first turn unchanged;
  follow-up turns are unchanged. The grant still names the run directory and
  the unchanged text. The owner adds each workspace folder once to each app
  (a ChatGPT project, a Claude environment). Muster never adds one; a Codex
  first turn whose folder is not a ChatGPT project fails before anything is
  reserved. (was 0221)
- A run that arrives while a Locked Use transaction holds the console waits
  for it to end before it reads whether the Mac is locked. A Claude first turn
  waits while Claude is the active app. (was 0221)
- A run's grant closes once its first turn's operation returns, whatever the
  outcome (`multica_create::run_once`). A repeat of a recorded operation
  answers its record. A task id is never granted again; a failed run needs a
  new dispatch. (was 0225)

### 8. Workbench, ownership and sharing

- The Multica tab is a native, read-only workbench over a local query ABI
  (`MulticaBrowse`, `musterd/src/multica/browse.rs`). It reuses the container's
  logged-in CLI without exporting its login or switching its default
  workspace. Commands and arguments are allowlisted, output, time and page
  size are bounded, only explicit public fields are projected, and raw CLI
  errors are not shown. (was 0053)
- The host may edit through typed mutations (`MulticaMutation`,
  `musterd/src/multica/operations.rs`): agent name, description, instructions,
  model and concurrency; issue create and edit (new issues are unassigned
  backlog); assignment and status with `--no-start`; plain comments; and
  cancelling an exact run. Comments with `@` or a `mention:` link are refused,
  because mentions can start unbound work. Start and rerun are unavailable.
  Each write checks the workspace and exact resource, rejects a stale
  revision, is serialized and is recorded before its command runs; a repeat
  never reruns and an uncertain result stays unknown. (was 0162)
- `muster-store` keeps an ownership registry. A native session identity is
  reserved durably before any provider action and moves from `reserved` to
  `bound` to `ended`; after a restart an unfinished reservation is
  `unconfirmed`, and a receipt conflict is kept as evidence. A session belongs
  to one task, ended sessions stay owned, and nothing is adopted by directory
  or title. (was 0149)
- Owned sessions are hidden from ordinary agent paths: catalog and search
  before pagination, children, direct session and managed-terminal requests,
  asynchronous reads before publication, and watches, which end when
  ownership changes. Missing discovery can only deny a known owned id. The
  catalog side is [ADR 0009](0009-session-catalog.md). (was 0161)
- Sharing is host-local, off by default (`offer_multica`) and limited to
  workspaces the owner selects (`MulticaService`). A remote device needs
  `multica.view`; the workspace list is filtered and policy and roster are
  rechecked before data is returned. The descriptor carries no host paths,
  logs or credentials. Control is always reported unavailable, and remote
  devices never edit. (was 0161, 0162)
- `multica.view` and `multica.control` are appended to the canonical scope
  order. They are issued only after every active roster member proves it
  parses them, through the fixed-payload `roster-scopes` service; control
  needs view. Scope issuance in general is [ADR 0003](0003-identity-and-access.md).
  (was 0161)
- The workbench can create and reopen one attended DSH App session per issue;
  this is the registry's only production writer. Its plugin side is
  [ADR 0012](0012-deepseek-harness.md). (was 0163)

### 9. The legacy ACP entry

- `muster acp` still serves ACP on stdio for an external scheduler, but only
  while the owner turns on `LocalPolicy.offer_tasks`, which is off by
  default; the probe and the server refuse together. `acp-bridge.py` and the
  kiro-cli alias are records only, and the bridge removes a stale alias it
  wrote. (was 0009, 0015, 0077, 0126)
- `OrcaCreateRequest.env` carries a session-scoped environment for a provider
  child: held in memory only, names must match `[A-Za-z_][A-Za-z0-9_]*`, and
  dynamic-linker names are refused. (was 0009)

## Alternatives

- **Run providers inside the container.** The desktop apps and their logins
  are on the Mac. (was 0009, 0064)
- **Bridge musterd's Unix socket into the container.** It authenticates the
  local owner by peer uid, so any reachable container would gain the owner's
  authority. (was 0051)
- **Silently switch a desktop task to the CLI.** An installed app that is
  stopped, windowless or locked never selects the CLI, and an explicit route
  never falls back, because the destination decides which account and
  credentials do the work. (was 0053, 0060, 0064, 0374)
- **Relocate the data root and keep a compatibility link at the old path.**
  The attended offline migration replaced it; no old path is left behind.
  (was 0051; replaced by 0054)
- **Mount the data image with `diskutil`.** Disk Arbitration refused the
  daemon's mount and asked for an administrator password, which an unattended
  start cannot answer. (was 0133)
- **Keep host state under the data root.** The container can write there, so a
  planted CLI, launcher or binding could run with host authority. (was 0379)
- **Embed Multica's web app in WebKit.** It needed its own login; the owner
  asked for native, typed views instead. (was 0051; replaced by 0053)
- **Only probe less often to save execs.** Five-minute probes still leaked
  memory every day and delayed restarting a daemon by up to five minutes. One
  guest shell keeps the 15-second cadence instead. (was 0156, 0456)
- **Keep a run's grant live until it expires.** It admits nothing more after
  the first turn, yet it blocks every later run, because grants exclude each
  other. (was 0225)
- **Restart the container on a schedule.** It frees the runtime's memory but
  interrupts tasks and hides the cause. (was 0156, 0456)

## Consequences

- The owner installs Multica once, logs in from a terminal, adds each
  workspace folder to the ChatGPT and Claude apps, and, for locked-Mac runs
  without review, enrolls trusted dispatch. (was 0187, 0221)
- Apple's container runtime still leaks resources per exec until the patched
  runtime is installed by hand; one guest shell keeps the cost low until then.
  Existing containers keep running without `--init` until migrated by hand.
  (was 0156, 0456)
- Upgrades, stops, rollbacks and cross-volume data moves are manual. Muster
  does not verify an upgrade and offers no downgrade. (was 0054, 0077)
- Sessions that the bridge creates for Codex and Claude runs are not yet
  registered in the ownership store, so they still appear in Agents. Legacy
  binding migration, task transcripts in the Multica tab and remote control
  are not built. (was 0141, 0161)
- There is no DSH runtime for the scheduler: no `dsh_app` executor, no task
  credential delivery into DSH, no unattended DSH scheduling. When built, it
  must not fall back to a CLI and needs its own grant type with defined
  limits. (was 0141)
- Trusted dispatch names one Codex agent; Claude runs on a locked Mac always
  wait for the owner's review. (was 0187, 0221)
- 0060 asked for a release fingerprint of the native bridge; no such check
  exists in the repository's scripts, so it is not in force. (was 0060)

## Verification

- `musterd/src/multica.rs` tests: install, adoption, configuration,
  migration acceptance and supervision with a fake `container` executable.
- `musterd/src/multica/bridge.rs`: `bridge_requires_token_provider_directory_and_bounded_launch`,
  `handshake_accepts_exactly_the_adapter_launch_shapes`,
  `session_keys_require_a_task_identity_and_separate_tasks`,
  `bridge_follows_a_changed_container_gateway`,
  `a_pinned_task_keeps_its_destination_when_the_route_changes`,
  `an_argumentless_codex_launch_runs_the_app_server_on_cli_routes`,
  `a_task_launcher_lives_on_the_host_and_runs_only_the_host_multica`,
  `host_writes_into_the_data_root_never_follow_a_planted_link`.
- `musterd/src/multica/guest_shell.rs`: `one_exec_serves_every_request_of_a_container_start`;
  `host_state.rs`, `image.rs`, `routes.rs`, `browse.rs`, `operations.rs`,
  `task_session.rs` unit tests.
- `musterd/src/scheduler/multica_create.rs`:
  `a_runs_grant_closes_after_its_one_operation_whoever_issued_it`,
  `both_providers_create_in_the_workspace_folder_under_the_runs_grant`,
  `a_run_reads_the_lock_only_once_locked_use_gives_the_console_back`;
  `musterd/src/scheduler/trusted_multica.rs` unit tests.
- `muster-store/src/multica.rs` registry tests; `muster-net/src/scope_compat.rs`;
  `muster-acp/src/scheduler.rs`
  (`codex_terminal_frames_never_turn_failure_or_cancellation_into_a_final_answer`);
  `muster-app-core/tests/multica_install.rs`;
  `src/muster/deploy/multica/tests/test_runtime_command.py`.
- Open: a real scheduler task end to end through each route on an installed
  Mac, a locked-Mac run under each grant path, reboot and app-upgrade
  recovery, and Mac-to-Mac and iPhone-to-Mac sharing on real devices.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0009](archive/0009-task-contract-and-runtime-manifest.md) | Provide Muster as a Multica runtime behind a shim command | Obsolete: shim replaced by the bridge; session env in force: §9 |
| [0015](archive/0015-offering-a-task-runtime-is-opt-in.md) | Offering this machine as a task runtime is opt-in | In force: §9 |
| [0051](archive/0051-multica-management-and-live-catalog.md) | Manage Multica containers and subscribe to session catalogs | In force: §1–§4; link relocation replaced by 0054; WebKit tab replaced by 0053; catalog watches belong to ADR 0009 |
| [0052](archive/0052-targeted-multica-deployment.md) | Deploy Multica management and relocate the existing workspace root | Release or fix record: no lasting decision; relocation method replaced by 0054 |
| [0053](archive/0053-multica-native-workbench-and-runtime-routing.md) | Native read-only Multica workbench | In force: §8; routing amended by 0064, 0374 |
| [0054](archive/0054-native-multica-targeted-installation.md) | Targeted installation of the native Multica workbench | In force: §2 (offline migration); rest is a deployment record |
| [0060](archive/0060-multica-runtime-recovery.md) | Recover native Multica runtimes across release upgrades | In force: §2, §4; bridge fingerprint not in force |
| [0064](archive/0064-multica-native-runtime.md) | Desktop-first Multica runtimes | In force: §4; amended by 0374: §5; desktop creation details in ADR 0007 |
| [0072](archive/0072-multica-install-dialog.md) | Guided Multica installation with live logs | In force: §2 |
| [0077](archive/0077-multica-runtime-state-and-manual-upgrade.md) | Multica support: current state, version visibility and manual upgrade | In force: §1–§4, §9 |
| [0078](archive/0078-multica-daemon-detection-without-pid-file.md) | Detect the guest Multica daemon without a pid file | In force: §3 |
| [0126](archive/0126-multica-bridge-follows-the-container-gateway.md) | The Multica runtime bridge follows the container gateway | In force: §4; wrapper timing amended by 0156 |
| [0130](archive/0130-mount-the-multica-data-image-before-the-container-starts.md) | Mount the Multica data image before the container starts | Amended by 0133: §2 |
| [0133](archive/0133-mount-the-multica-data-image-as-the-user.md) | Mount the Multica data image as the user, not through diskutil | In force: §2 |
| [0141](archive/0141-multica-service-and-dsh-app-bridge-design.md) | Design a separate Multica service and a DSH App runtime bridge | Partly built by 0149, 0161, 0162, 0163: §8; the rest is open: Consequences |
| [0149](archive/0149-multica-ownership-reservations.md) | Reserve exact native identities for Multica task ownership | In force: §8 |
| [0156](archive/0156-container-process-resource-lifecycle.md) | Bound container exec resources and wrapper reconciliation | In force: §2, §3; probing amended by 0456 |
| [0161](archive/0161-multica-task-session-isolation.md) | Enforce registered task ownership and expose scoped Multica browsing | In force: §8 |
| [0162](archive/0162-multica-workbench-operations.md) | Edit Multica agents and operate issues through the host workbench | In force: §8 |
| [0184](archive/0184-multica-task-authorized-codex-creation.md) | Authorize a locked Codex creation for one Multica run | In force: §7; amended by 0221, 0225 |
| [0187](archive/0187-trusted-multica-dispatch.md) | Let the host authorize the owner's direct Multica assignment | In force: §7 |
| [0191](archive/0191-native-multica-receipts.md) | Match native composer records and include the assigned issue | In force: §4 |
| [0192](archive/0192-unlocked-multica-project-directory.md) | Run an enrolled Multica project in its registered Codex directory | In force: §7 |
| [0221](archive/0221-multica-workspace-folder-sessions.md) | Create Multica sessions in the run's workspace folder | In force: §7 (rules 1–6); rule 7 replaced by archived 0230; rules 8–10 belong to ADR 0007 |
| [0225](archive/0225-multica-run-grant-closes-after-its-first-turn.md) | A Multica run's grant closes after its first turn | In force: §7 |
| [0374](archive/0374-multica-runtime-routing.md) | Choose a runtime route for each Multica provider | In force: §5 |
| [0379](archive/0379-multica-host-only-launchers.md) | Keep what the Multica host trusts out of the container's reach | In force: §6 |
| [0456](archive/0456-multica-supervision-through-one-guest-shell.md) | Supervise the Multica container through one guest shell | In force: §3 |

## Amendments

- 2026-12-29. Pin the authorized host route to prevent implicit reassignment. Verify private pins, guest rejection and CLI forwarding.
