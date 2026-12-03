# ADR 0374: Choose a runtime route for each Multica provider

- Date: 2026-12-03
- Status: Accepted; source and tests verified, live Multica tasks pending
- Related: [ARCHITECTURE §3.6.5](../architecture/multica.md), [ADR 0064](0064-multica-native-runtime.md), [ADR 0156](0156-container-process-resource-lifecycle.md), [ADR 0329](0329-cli-child-path.md), [ADR 0336](0336-catboss-cli-sessions.md)

## Context

The Multica bridge chooses one destination per provider with a fixed policy
(ADR 0064): the desktop application when it is installed, otherwise the
resolved CLI, otherwise nothing. The owner wants to map each Agent to any
runtime on the Mac instead: for Codex, the subscription desktop app or its CLI,
the `codex` Orca runs, a CLI routed through the local CatBoss gateway, or a
specific executable.

Orca bundles no Codex CLI. Its installed bundle contains no `codex`
executable; its terminal launch runs whatever `command -v codex` finds in the
user's shell, and it keeps no configured Codex path in its settings. On the
reference Mac that is a standalone native binary (Homebrew cask, 0.173.0)
while the subscription app bundles its own native copy.

## Decision

Shared Rust owns the routes. `muster_agent::native_runtime` defines
`RouteKind` (`auto`, `desktop`, `cli`, `orca`, `catboss`, `custom`), validates
a requested route against a host `Inventory`, and maps a stored route to a
`Destination`:

- `auto` is exactly the ADR 0064 policy and is the default for every provider.
- `desktop` is the subscription desktop application.
- `cli` is the CLI `program::resolve` finds, which prefers a desktop app's
  bundled native copy.
- `orca` (Codex only) is the standalone native `codex` in the user's
  directories (ADR 0329 order), skipping the app-bundled copy, offered only
  while Orca is installed and such a binary exists. It approximates Orca's
  shell lookup; Muster does not run the user's login shell.
- `catboss` is the resolved CLI with ADR 0336's gateway configuration and a
  model ID, in a private profile per task under the daemon's state directory
  (`multica-catboss/<task key>`, mode 0700), outside the data root the
  container mounts.
- `custom` is an absolute path to a native Mach-O or ELF executable; scripts
  and Node wrappers are refused, as for every other resolved CLI.

An explicit route whose runtime is missing is unavailable: its wrapper is
removed and new tasks are refused, never sent to another runtime. A stored
kind this daemon does not know is treated the same way, never as `auto`.

The daemon stores routes in `multica.json` as `routes.<provider>`; a missing
entry is `auto`, and an all-automatic configuration writes no `routes` key.
Only the new `MulticaRequest.ROUTE` action changes a route; `validate` carries
routes from the stored configuration, so a SAVE or INSTALL from an older shell
keeps them. ROUTE is refused before Multica is installed or adopted, because
creating `multica.json` changes how an existing container is adopted. After a
ROUTE, a running bridge reconciles its wrappers without starting anything;
the wrapper cache key already includes the destinations (ADR 0156).

Each new task reads the stored route when its destination is pinned. Pins
are never re-routed: `desktop` resumes only while the app is installed,
whatever route new tasks take; `cli:<path>` keeps its path. `orca` and
`custom` pin as `cli:<path>`, which older daemons also honour. A CatBoss pin is
a JSON record with the program and model; daemons before this ADR read it as
unreadable and refuse the task instead of resuming it with personal
credentials.

The relayed CatBoss launch clears personal provider credentials (ADR 0336).
Codex receives the model as `-c model="<id>"` because Muster cannot inject
`thread/start` parameters into relayed bytes; a model the Multica client names
in its own request still wins, so leave the Agent's model empty or set it to
the CatBoss ID. For Claude the route's model replaces any `--model` in
Multica's argv, so the gateway receives one model from its own catalog.

`MulticaStatus.routes` projects, per provider, the stored route, every choice
with availability and the resolved path or reason, what a new task would use,
and why the stored route cannot take tasks. Settings renders a "通道适配 /
Runtime routing" section with a picker per provider, a model field for
CatBoss and a path field for a custom executable, and sends ROUTE; Rust
validates and stores. New proto fields: `MulticaRequest.route = 8`,
`MulticaStatus.routes = 16`, and the `MulticaRoute`, `MulticaRouteChoice` and
`MulticaRouteStatus` messages. No shared top-level message changed.

## Alternatives

A route per Multica Agent rather than per provider needs the guest scheduler
to send an Agent identity Muster can trust; the wrappers and the handshake are
per provider today. Running the user's login shell to find Orca's `codex`
would reproduce Orca exactly but executes arbitrary shell startup files from
the daemon on every maintenance pass. Storing the route in a field of the SAVE
request would let any older shell erase it. Placing CatBoss profiles under the
task's session root would let the container plant configuration (for example
an MCP command) that the host CLI loads. Rewriting relayed Codex
`thread/start` frames would make the bridge parse and edit protocol traffic it
only forwards today.

## Consequences

Routes apply to tasks that have not been pinned; tasks in progress keep their
destination. A route change reaches the container wrappers within one
reconciliation. CatBoss routes need a running gateway on the configured port
and a model that supports the CLI's protocol and tools; the projection shows
the port but does not probe it. Downgrading to a daemon without this ADR
ignores stored routes (all automatic) and refuses CatBoss-pinned tasks. The
`orca` choice can differ from what Orca's interactive shell finds when the
user's PATH orders directories differently; the projected path shows which
binary is used, and `custom` can name another one. The HarmonyOS generated
proto bindings were not regenerated here.

## Verification

Source and tests: `muster-agent` tests cover route names, `auto` equal to the
ADR 0064 policy, explicit routes without fallback, validation of every kind
(including script and missing custom paths), CatBoss model IDs and the Claude
argv rewrite. `musterd` tests cover configuration compatibility (no routes,
unknown kinds, SAVE carrying routes, refused choices, no file before install),
pin compatibility (route changes, older-reader refusal of CatBoss pins,
tampered records), forwarding to a custom executable, and the CatBoss child's
profile, gateway environment and model arguments for both providers, and the
status projection. `cargo test` for `muster-agent`, `musterd` and
`muster-app-core` passed with `RUST_MIN_STACK=8388608`: at the default test
thread stack, `scheduler::tests::a_recorded_op_id_answers_its_record_and_never_runs_again`
overflows on the unchanged base commit as well, which aborts the `musterd`
unit test process. Clippy reports nothing in the touched files. Swift bindings
were regenerated and the `MusterDev` Swift product builds.

Not verified: a live Multica task on any route, a running CatBoss gateway,
Codex app-server and Claude stream-json through the CatBoss relay inside
Multica, the Settings section on an installed app, and signed release or
installation.
