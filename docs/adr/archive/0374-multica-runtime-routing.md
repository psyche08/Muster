# ADR 0374: Choose a runtime route for each Multica provider

- Date: 2026-12-03
- Status: Superseded by [ADR 0014](../0014-multica.md) on 2026-12-18 (was: Accepted. Live Codex CLI and CatBoss tasks passed. Desktop task acceptance remains open.)
- Domain: multica
- Related: [ARCHITECTURE §3.6.5](../../architecture/multica.md), [ADR 0064](0064-multica-native-runtime.md), [ADR 0156](0156-container-process-resource-lifecycle.md), [ADR 0329](0329-cli-child-path.md), [ADR 0336](0336-catboss-cli-sessions.md)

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

- `auto` is the ADR 0064 policy over the native CLI and is the default for
  every provider.
- `desktop` is the subscription desktop application.
- `cli` is the native CLI `program::resolve` finds, which prefers a desktop
  app's bundled copy.
- `orca` (Codex only) is the standalone native `codex` in the user's
  directories (ADR 0329 order), skipping the app-bundled copy, offered only
  while Orca is installed and such a binary exists. It approximates Orca's
  shell lookup; Muster does not run the user's login shell.
- `catboss` is the native CLI with ADR 0336's gateway configuration and a
  model ID, in a private profile per task under the daemon's state directory
  (`multica-catboss/<task key>`, mode 0700), outside the data root the
  container mounts. It needs a valid configured gateway port; the port is
  read once into the `Inventory` that validation, new-task destinations and
  the projection share, so a bad port is unavailable everywhere.
- `custom` is an absolute path to a native Mach-O or ELF executable; scripts
  and Node wrappers are refused, as for every other resolved CLI.

Every program a route runs and every program a pin names follows one rule: an
absolute native executable outside the roots the container can write (the data
root, the path it is mounted at, and the workspaces root), both by the path it
is named by and by the file that path resolves to. ROUTE refuses a choice that
breaks it, a new task's destination is unavailable rather than such a program,
the projection shows the reason, and a pin naming one is refused. A CLI found
only as a script or Node wrapper therefore serves no route, `auto` included:
its pin could not be resumed under the same rule.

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
`custom` pin as `cli:<path>`. A CatBoss pin is a JSON record with the program
and model; daemons before this ADR read it as unreadable and refuse the task
instead of resuming it with personal credentials.

Pins are kept on the host only, beside `multica.json`: `multica-pins/<task
key>` in a mode 0700 directory that is never a link. A record is created
exclusively with mode 0600 and read without following links, bounded in size;
a link, FIFO or oversized record refuses the task. Daemons before this change
wrote the record to `<data root>/.runtime-sessions/<task key>/destination`,
which the container can write, so that legacy record is untrusted and is read
only while the task has no host-only record. `desktop` is accepted as is. A
`cli:` or CatBoss record must pass the program rule and also name a program
this host would run for the provider now: the native CLI it resolves (the only
CLI those daemons pinned) or the program the stored route selects. Anything
else refuses the task. An accepted record is copied to the host-only store, and
the legacy location is not read again for that task. The session root under
the data root remains only for the desktop host's session state.

The relayed CatBoss launch clears personal provider credentials (ADR 0336).
Codex receives the model as `-c model="<id>"` because Muster cannot inject
`thread/start` parameters into relayed bytes; a model the Multica client names
in its own request still wins, so leave the Agent's model empty or set it to
the CatBoss ID. For Claude the route's model replaces any `--model` in
Multica's argv, so the gateway receives one model from its own catalog.

The handshake accepts exactly the Codex launches the desktop route's adapter
serves: `app-server`, `app-server --listen stdio://`, and no arguments at all.
Apart from the CatBoss changes above (Claude's own `--model` replaced, the
gateway's arguments and `-c` overrides added), the CLI and CatBoss routes
forward a launch's arguments unchanged, except that a Codex launch with no
arguments runs `app-server`, whose transport defaults
to stdio. The bare CLI would start its terminal UI instead, which exits at
once with `stdin is not a terminal`, so such a task would get no protocol
output on those routes while the desktop route served it.

`MulticaStatus.routes` projects, per provider, the stored route, every choice
with availability and the resolved path or reason, what a new task would use,
and why the stored route cannot take tasks. It is sent only while ROUTE can
store a route, that is once `multica.json` exists; an adopted container
without one gets an empty list. Settings shows a "通道适配 / Runtime
routing" section whenever the list is not empty, with a picker per provider, a
model field for CatBoss and a path field for a custom executable, and sends
ROUTE; Rust validates and stores. New proto fields: `MulticaRequest.route = 8`,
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
only forwards today. Keeping pins in the mounted session root, or trusting any
legacy `cli:` record that names a native executable outside the mounts, would
let the container choose a host program: a planted `cli:/bin/sh` runs Codex's
`app-server` argument as a script from the task's writable workspace.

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

A task pinned by an older daemon to a script CLI, or to a CLI this host no
longer resolves and the stored route does not select, is refused and has to be
started again. A legacy `desktop` record is still accepted unverified, so a
container can send a task that has no host-only pin yet to the installed
desktop application despite an explicit route; it names no host program. The
forwarded CLI's `PATH` still begins with `<data root>/bin`, and the desktop
route's task credential still runs the host Multica CLI from
`<data root>/bin/multica`; both are container-writable and outside this
decision.

## Verification

Source and tests: `muster-agent` tests cover route names, `auto` equal to the
ADR 0064 policy over a native CLI, explicit routes without fallback,
validation of every kind (including script and missing custom paths), CatBoss
refused with a script CLI or a bad gateway port in validation and new-task
destinations, CatBoss model IDs and the Claude argv rewrite. `musterd` tests
cover configuration compatibility (no routes, unknown kinds, SAVE carrying
routes, refused choices including a custom program in a mounted root, no file
before install), routes projected only once `multica.json` exists, the
host-only pin store (mode, route changes, older-reader refusal of CatBoss pins,
tampered records, script and in-mount programs), legacy pins (planted
`cli:/bin/sh`, CatBoss, script, in-mount, relative, oversized, link and FIFO
records refused and never copied; valid `cli:`, CatBoss and `desktop` records
migrated once; a planted record or a link in the store cannot override a host
pin), program resolution against links into and out of the mounted roots,
forwarding to a custom executable, the CatBoss child's profile, gateway
environment and model arguments for both providers, a Codex launch with no
arguments reaching the child as `app-server` on the CLI and CatBoss routes
(`an_argumentless_codex_launch_runs_the_app_server_on_cli_routes`), and the
status projection with its reasons. `cargo test` for `muster-agent`, `musterd` and
`muster-app-core` passed with `RUST_MIN_STACK=8388608`: at the default test
thread stack, `scheduler::tests::a_recorded_op_id_answers_its_record_and_never_runs_again`
overflows on the unchanged base commit as well, which aborts the `musterd`
unit test process. Clippy reports nothing in the touched files. Swift bindings
were regenerated and the `MusterDev` Swift product builds.

Not verified: a live Multica task on any route, a running CatBoss gateway,
Codex app-server and Claude stream-json through the CatBoss relay inside
Multica, the Settings section on an installed app, and signed release or
installation.

Live CatBoss routing, 2026-12-04, on a Mac with the CatBoss gateway on the
default loopback port 3425 and native Claude Code and Codex CLIs. The three
tests below are ignored and run only with `MUSTER_LIVE_CATBOSS=1`; none of
them sends a model request:

- `muster-agent` `a_catboss_route_resolves_to_the_native_cli_and_the_gateway_port`
  in `tests/catboss_live.rs`, run alone with
  `MUSTER_LIVE_CATBOSS=1 cargo test -p muster-agent --test catboss_live -- --ignored a_catboss_route_resolves`:
  for both providers, `Inventory::probe` finds a native CLI and port 3425; a
  CatBoss route on `claude/claude-haiku-5-5` or `codex/gpt-5.6-luna`
  validates unchanged; `route_destination` gives `Destination::Gateway` with
  the discovered CLI and the route's model; and the gateway on that port
  lists the model. The file's other two tests,
  `a_claude_catboss_session_answers_through_the_gateway` and
  `a_codex_catboss_session_answers_through_the_gateway`, are ADR 0336's model
  turns: each sends a prompt through the gateway, and running the file
  without the filter runs them too.
- `musterd` `catboss_live_inventory_offers_and_resolves_the_gateway_route`:
  over the daemon's own inventory, `statuses` reports the CatBoss choice
  available for both providers with the gateway port and CLI in its detail;
  a stored CatBoss route is effective with no message; `resolve` gives the
  gateway destination.
- `musterd` `catboss_live_relay_starts_the_native_clis_on_the_route_model`:
  a CatBoss route resolved by the bridge's `destination` and relayed by
  `forward_cli` with a temporary profile. Codex app-server (the copy bundled
  with the ChatGPT desktop app, 0.173.0-alpha.4.1) answered `thread/start`,
  which named no model, with model `codex/gpt-5.6-luna` and provider
  `catboss`, both for `app-server --listen stdio://` and for a launch with no
  arguments, which the relay ran as `app-server`. Claude Code 2.1.335
  answered `initialize` with the relayed argv, its own `--model` replaced by
  the route's.

Both `musterd` tests run with
`MUSTER_LIVE_CATBOSS=1 cargo test -p musterd --lib catboss_live -- --ignored`.
ADR 0336 records model turns through the same gateway for both CLIs. The
first live run covered only `app-server --listen stdio://`; review then found
that the CLI and CatBoss routes ran an argumentless Codex launch as the bare
CLI, which the `app-server` mapping above fixes. Still not verified: a Multica task inside the
container on any route, a model turn through the relay, the Settings section
on an installed app, and signed release or installation.

### Installed Mac verification, 2026-12-05

A signed Muster 1.4.6 host (`b547d177`) ran Multica 0.3.72 in its existing
container. CatBoss v26.11.30.2102 passed strict code-signature verification
on both the source and destination Macs, with matching code directory hashes.
After local enrollment, the gateway listed 24 models from `catpaw-cli`.

| Codex route | Observed result |
| --- | --- |
| Native CLI | The assigned task completed. Its result, run messages and issue comment all contained the expected marker. |
| CatBoss with `catpaw-cli/MiniMax-M3.1-Flash` | A direct Responses request returned the marker. The first Multica attempt timed out after 220 seconds. A fresh task completed on the assigned runtime. Its working directory and run ID matched the host pin for the selected model, the gateway recorded successful inference, and the result, run messages and issue comment all contained the new marker. The first timeout remains unexplained. |
| CatBoss with GPT models | The task pinned `catpaw-cli/gpt-6.1-sol`, but the gateway returned HTTP 502. The upstream reported no matching route or fallback. Direct probes of `gpt-6-sol`, `gpt-5.6-sol` and `gpt-6-luna` returned the same error. The other catalog entries were not exercised. |
| Desktop | The task pinned the desktop route. The native adapter could not identify a unique composer and stopped before sending. A successful desktop reply remains outstanding. |

The test issues and agents were archived. The host reported the original
automatic Codex route and zero active tasks after verification.
