# ADR 0379: Keep the Multica bridge's host launchers out of the container's reach

- Date: 2026-12-04
- Status: Accepted; source and tests verified, live Multica tasks pending
- Related: [ADR 0374](0374-multica-runtime-routing.md) (its consequences name
  this risk), `src/muster/crates/musterd/src/multica/`

## Context

The Multica container mounts the runtime's data root read-write: at `/muster`
for an installed container, at the same path for an adopted one, together
with its `config` and `workspaces` children. Anything a task in the container
writes there, the host sees.

The host-side runtime bridge kept three things in that root that the host
executes or trusts:

- the host Multica CLI, copied or installed into `<data root>/bin/multica`;
- for desktop-routed tasks, a task launcher in
  `<data root>/.runtime-credentials/` that exports the task's Multica
  credentials and runs that CLI; the desktop agent is told to run the launcher
  instead of `multica`;
- for CLI and CatBoss routes, the forwarded CLI's `PATH`, which started with
  `<data root>/bin` ahead of the daemon's own `PATH`.

A task could therefore replace `bin/multica`, or plant `git`, `node` or any
other name in `bin`, and the next host CLI or desktop agent that ran it would
execute the task's code on the host as the daemon user. It could also rewrite
a live launcher. The bridge's installer download (`<data root>/install.sh`)
was run by the host's `bash` from the same root.

The host also published the container's own files (`bridge-token`,
`runtime-command`, `runtime-<provider>`, `version-<provider>`, the
`.muster-owned` marker) by opening the path for writing, which follows a link.
A task could leave a link there and have the host overwrite a file of its
choosing. For an adopted container, whose wrapper runs
`<data root>/runtime-command` by its host path, a link from `runtime-codex`
to a shell startup file would also make the user's shells run a script the
task controls.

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
- Stale launchers are revoked from `multica-credentials` and from the legacy
  `<data root>/.runtime-credentials` at daemon startup and before each new
  listener. The legacy directory is cleaned only when it is a real directory;
  a link there is not followed.
- Every host write into the data root goes to a new, randomly named file
  created exclusively (a link there refuses it), which is then renamed over the
  target. A rename replaces a link at the target instead of writing through it.
  The host never reads back, executes or trusts these files; only the
  container uses them.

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

## Consequences

The container can no longer place code that the host bridge or a desktop
agent runs, and cannot redirect host writes through links in the data root.

An upgraded installation whose host CLI came from the installer URL, rather
than from a local `multica` on this Mac, has no host-only copy: the bridge
reports the CLI as missing until the user runs Install once, which downloads
it into the store. Installations with `~/.local/bin/multica`,
`/opt/homebrew/bin/multica` or `/usr/local/bin/multica` migrate on the next
maintenance pass. The old `<data root>/bin` remains on disk, unused.

Desktop agents now run task launchers from Muster's own state directory
instead of the Multica data root; the launcher path in the task brief changes
accordingly.

Not covered here, and still container-writable: the desktop route's session
bindings in `<data root>/.runtime-sessions/<task>/` (which name the native
session a task resumes), the legacy pin records ADR 0374 already verifies, and
the bind-mount sources `<data root>/config` and `<data root>/workspaces`,
which a task could replace with links before the container is next created
or started.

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
`cargo test -p musterd -p muster-acp --no-fail-fast` passed with
`RUST_MIN_STACK=8388608` (see ADR 0374): every unit, integration and doc
test binary reported no failures. In an earlier run the `pair` integration
test (device pairing, which does not touch Multica) timed out once waiting for
a pending join and passed on the rerun. `cargo clippy -p musterd --tests`
reports nothing in the Multica modules.

Not verified: a live Multica task on the desktop, CLI or CatBoss route after
upgrade, a desktop agent running a launcher from the new location under its
own sandbox, the migration of an installed Mac's host CLI, and signed release
or installation. GitHub Actions is disabled (ADR 0016), so no CI ran.
