# ADR 0379: Keep what the Multica host trusts out of the container's reach

- Date: 2026-12-04
- Status: Superseded by [ADR 0014](../0014-multica.md) on 2026-12-18 (was: Accepted; source and tests verified, live Multica tasks pending)
- Domain: multica
- Related: [ADR 0374](0374-multica-runtime-routing.md) (its consequences name
  this risk), `src/muster/crates/musterd/src/multica/`

## Context

The Multica container mounts the runtime's data root read-write: at `/muster`
for an installed container, at the same path for an adopted one, together
with its `config` and `workspaces` children. Anything a task in the container
writes there, the host sees.

The host-side runtime bridge kept four things in that root that the host
executes or trusts:

- the host Multica CLI, copied or installed into `<data root>/bin/multica`;
- for desktop-routed tasks, a task launcher in
  `<data root>/.runtime-credentials/` that exports the task's Multica
  credentials and runs that CLI; the desktop agent is told to run the launcher
  instead of `multica`;
- for CLI and CatBoss routes, the forwarded CLI's `PATH`, which started with
  `<data root>/bin` ahead of the daemon's own `PATH`;
- for desktop-routed tasks, the session bindings in
  `<data root>/.runtime-sessions/<task>/`, which name the native session a
  task resumes and sends prompts to, and the directory a new native session
  opens in.

A task could therefore replace `bin/multica`, or plant `git`, `node` or any
other name in `bin`, and the next host CLI or desktop agent that ran it would
execute the task's code on the host as the daemon user. It could also rewrite
a live launcher. The bridge's installer download (`<data root>/install.sh`)
was run by the host's `bash` from the same root. By rewriting a binding, a task
could point its desktop session at another native session whose identifier it
knew, or open a new one in a host directory of its choosing.

The host also published the container's own files (`bridge-token`,
`runtime-command`, `runtime-<provider>`, `version-<provider>`, the
`.muster-owned` marker) by opening the path for writing, which follows a link.
A task could leave a link there and have the host overwrite a file of its
choosing. For an adopted container, whose wrapper runs
`<data root>/runtime-command` by its host path, a link from `runtime-codex`
to a shell startup file would also make the user's shells run a script the
task controls.

The container's bind-mount sources `<data root>/config` and
`<data root>/workspaces` sit inside the data root as well. Apple `container`
1.7.1 on this Mac follows a link at a mount source both when a container is
created (`container run`) and when an existing one is started
(`container start`): a throwaway container whose source directory was replaced
by a link to another host directory listed that directory's files after its
next start. A task could therefore get any host directory the daemon user can
read mounted read-write into the container at its next start.

## Decision

Everything the bridge executes on the host, or that carries a task
credential, lives in a host-only store beside the daemon's Multica
configuration (`multica.json`), next to the task pins and CatBoss profiles
ADR 0374 already keeps there:

| Path beside `multica.json` | Holds |
| --- | --- |
| `multica-bin/multica` | the host Multica CLI |
| `multica-credentials/multica-<random>` | one desktop task's launcher, for the length of its turn |
| `multica-installer/install.sh` | the downloaded installer, removed after it runs |
| `multica-sessions/<task>/` | one desktop task's session bindings |

Each directory is created with mode 0700 and must be a real directory owned
by the daemon user; a link, a foreign owner, or a location inside any root the
container can write (the data root, its shared mount path or the workspaces
root, by spelling or after resolving links) is refused before anything is
created. A data root chosen around Muster's own state therefore stops the
bridge instead of exposing the store.

The trust rules live in `musterd` (`multica/host_state.rs`):

- A forwarded CLI's `PATH` is `multica-bin` followed by the daemon's
  inherited entries that are absolute and outside every mounted root. An empty
  or relative entry is dropped too, because it would be searched from the
  task's workspace.
- A desktop task's launcher is created in `multica-credentials` and runs
  `multica-bin/multica`.
- The host CLI is provisioned only from an absolute copy outside the mounted
  roots: Install copies a local `multica` that answers as Multica, or runs the
  configured HTTPS installer with `MULTICA_BIN_DIR` set to `multica-bin`.
  When the bridge starts and `multica-bin/multica` is missing, it tries the
  same local copy without downloading anything; failing that it reports
  "Host Multica CLI is missing; use Install to provision it". A copy that a
  daemon before this decision left in `<data root>/bin` is never run, copied
  or trusted, and is left in place untouched.
- A desktop task's session bindings live in `multica-sessions`. Bindings a
  daemon before this decision wrote in `<data root>/.runtime-sessions/` are
  never read; ADR 0374's verified legacy pin records stay there and are only
  read under its rules.
- Stale launchers are revoked from `multica-credentials` and from the legacy
  `<data root>/.runtime-credentials` at daemon startup and before each new
  listener. The legacy directory is cleaned only when it is a real directory;
  a link there is not followed.
- Every host write into the data root goes to a new, randomly named file
  created exclusively (a link there refuses it), which is then renamed over the
  target. A rename replaces a link at the target instead of writing through it.
  The host never reads back, executes or trusts these files; only the
  container uses them.

- The container is never created or started while a bind-mount source below
  the data root (or the shared path it is mounted at) is anything but a plain
  directory: every path component from the root down to the source must be a
  directory that is not a link, and `..` is refused. Install checks
  `config` and `workspaces` before `container run`; maintenance checks the
  sources Apple `container` recorded for the container before
  `container start`. The data root and its shared path themselves may be links
  the user made, since the container cannot replace them. The container is
  stopped at both points, so no task can swap a source between the check and
  the start.

Installation no longer creates `<data root>/bin`; the container never used it.

## Alternatives

- Keep the files in the data root and check them before use (hash, owner,
  mode): the container writes as root inside its VM and could swap a file
  between the check and the `exec`, and a `PATH` search cannot be checked at
  all.
- Mount the data root read-only and give the container a separate writable
  mount: the container must write its Multica configuration and workspaces, and
  this changes the bind mounts of installed containers, which only the
  attended offline migration of [ADR 0077](0077-multica-runtime-state-and-manual-upgrade.md)
  may change. The host-only store needs no container change.
- Migrate the existing `<data root>/bin/multica` into the store on upgrade:
  that copies exactly the file a task could have replaced.
- Drop the host `multica` from forwarded CLIs' `PATH`: Multica's tooling
  expects to call it, and the host-only copy is safe to offer.
- Migrate legacy session bindings after checking them: a binding's session
  could be confirmed against the scheduler's creation record for the run, but
  its directory and phase cannot, and only tasks interrupted across the
  upgrade would benefit.
- Recreate a replaced mount source as a directory automatically: that would
  hide whatever the task did and could discard files a user moved there; a
  refusal names the path instead.

## Consequences

The container can no longer place code that the host bridge or a desktop
agent runs, choose the native session or directory a desktop task uses, have a
host directory mounted into itself through Muster, or redirect host writes
through links in the data root.

An upgraded installation whose host CLI came from the installer URL, rather
than from a local `multica` on this Mac, has no host-only copy: the bridge
reports the CLI as missing until the user runs Install once, which downloads
it into the store. Installations with `~/.local/bin/multica`,
`/opt/homebrew/bin/multica` or `/usr/local/bin/multica` migrate on the next
maintenance pass. The old `<data root>/bin` remains on disk, unused.

Desktop agents now run task launchers from Muster's own state directory
instead of the Multica data root; the launcher path in the task brief changes
accordingly.

A desktop-routed task that was interrupted across the upgrade cannot resume:
its binding is in the old location, so resuming it fails closed ("Native
binding is missing") and it has to be started again. A new binding for the
same run would send a first message under the same operation ID with a
different brief (it names a new launcher path); the scheduler answers a reused
operation ID with different content as a conflict
(`scheduler::tests::a_recorded_op_id_answers_its_record_and_never_runs_again`),
so the run is not started twice. This path was not exercised end to end here.

If a task has replaced `config` or `workspaces`, Multica stops with a message
naming the path until the user restores it as a directory. Starting the
container outside Muster (`container start` by hand) is not checked. The
legacy pin records ADR 0374 verifies remain in the data root.

## Verification

Source and tests: `musterd` tests cover the host-only store (mode 0700, a
loosened mode tightened, a link refused and never followed, a store inside a
mounted root by spelling, by a link or by name refused before creation), the
forwarded `PATH` (host `bin` first; mounted, empty and relative entries
dropped), a forwarded CLI that calls `multica` from its workspace running the
host-only copy while planted `multica` files in `<data root>/bin` and in the
workspace never run, a desktop task launcher created only in the host store
and running only the host-only CLI (none without it, removed with its turn),
the bridge refusing to start when the only offered CLI is the planted copy in
the data root, Install placing the CLI in `multica-bin` and creating no
`<data root>/bin`, local provisioning skipping copies inside the data root and
relative paths, stale launchers revoked from both locations, and host writes
replacing planted links to `bridge-token`, `runtime-command` and
`runtime-codex` without touching their targets or leaving temporary files.
They also cover a desktop task whose planted ready binding in
`<data root>/.runtime-sessions/` is neither resumed nor reused (a fresh
binding is created in the 0700 store, which is refused inside a mounted root),
and mount sources: a missing source, a linked `config`, a link or file deeper
under `workspaces`, and a `..` source are refused while a data root reached
through the user's own link is accepted; maintenance never runs
`container start` and Install never runs `container run` over a linked
`config`, leaving the link's target untouched, and the container starts again
once `config` is a directory.

Behavior of Apple `container` 1.7.1, checked on this Mac with a throwaway
`debian:bookworm-slim` container that was removed afterwards: a mount source
that is a link to another directory exposed that directory's files both on
`container run` and on `container start` of a container created over a real
directory whose source was then replaced by a link.
`cargo test -p musterd -p muster-acp --no-fail-fast` with
`RUST_MIN_STACK=8388608` (see ADR 0374): every unit, integration and doc test
binary passes except the `pair` integration test
`create_invite_join_approve_call_and_remove`, which intermittently times out
waiting for a pending join (`tests/pair.rs:249`): it failed in two of three
full runs and in two of three runs on its own, and passed otherwise. It
exercises device pairing; its daemons have no `multica.json`, so Multica
startup and maintenance return before touching any of the code changed here.
It was not run on the base commit for comparison. `cargo clippy -p musterd
--tests` reports nothing in the Multica modules.

Not verified: a live Multica task on the desktop, CLI or CatBoss route after
upgrade, a desktop agent running a launcher from the new location under its
own sandbox, the migration of an installed Mac's host CLI, and signed release
or installation. GitHub Actions is disabled (ADR 0016), so no CI ran.
