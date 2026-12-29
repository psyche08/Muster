# Module Map: Layers, Crates, and Where Business Logic Lives

Status: source review of `src/muster` on 2026-10-04. The target architecture
is [ARCHITECTURE.md](ARCHITECTURE.md); this document is the map of its
implementation: which layer each crate belongs to, what each layer may depend
on, which modules carry product state, and which product knowledge is data
rather than code. `src/muster/scripts/check-layers.py` enforces §2 in CI.

## 1. Layers

Product integration has three layers (architecture §0): desktop applications
→ Agent Halo and the terminal adapters → Muster Networking + Hardware
Security. The Rust workspace realizes them as six crate layers. Each layer
depends only on the layers below it, with the three exceptions named in §2.

```text
┌─ 6 Clients ──────────────────────────────────────────────────────────────┐
│ muster-app-core (Intent → State → ViewModel / Effect)   muster-ffi (C ABI) │
├─ 5 Composition ───────────────────────────────────────────────────────────┤
│ musterd (device daemon)      muster-provider    muster-cli / muster-acp   │
├─ 4 OS adapters ───────────────────────────────────────────────────────────┤
│ muster-platform (macOS: AX, lock state, SEP, NetHelper XPC, Locked Use)    │
├─ 3 Services (the integration layer) ──────────────────────────────────────┤
│ muster-agent (Agent Halo)   muster-terminal (iTerm2 / SSH)   muster-browser│
│ muster-web (the one-origin web window)   muster-monitors (display rules)   │
│ muster-desk (desk input model and engine)                                  │
├─ 2 Infrastructure ────────────────────────────────────────────────────────┤
│ muster-store  muster-rpc  muster-net  muster-relay  muster-apns muster-logs│
├─ 1 Foundation (no I/O, no runtime) ───────────────────────────────────────┤
│ muster-core (trust model, app registry)   muster-proto (schemas)   muster-paths │
└───────────────────────────────────────────────────────────────────────────┘
```

| Layer | Crates | Owns | Never contains |
|---|---|---|---|
| 1 Foundation | `muster-core`, `muster-proto`, `muster-paths`, `muster-fileguard`, `muster-i18n` | Device identity, the signed roster and its fold, scopes, local policy, the one `authorize()`, Locked Use proofs, the desktop app registry (`apps`); protobuf schemas; state-directory paths; file protection rules and their pure evaluation (ADR 0023); the English and Simplified Chinese display-string catalog and display locale (ADR 0018) | I/O, async, platform code, a dependency on any other workspace crate |
| 2 Infrastructure | `muster-store`, `muster-rpc`, `muster-net`, `muster-relay`, `muster-apns`, `muster-logs` | SQLite state and the OperationLedger; muster-rpc envelopes over any byte stream; the QUIC link, paths, gossip, pairing, forwarding, vnet; the dumb relay; the APNs provider; the hourly redacted log upload and its collector (ADR 0022) | Product semantics (what an agent session or a terminal is), authorization decisions beyond what `muster-core` exports |
| 3 Services | `muster-llm`, `muster-agent`, `muster-terminal`, `muster-browser`, `muster-web`, `muster-monitors`, `muster-desk` | Model protocol conversion (ADR 0033), Agent Halo: viewers, controllers, Chat mode, question cards, queues, receipts, **app profiles**; the iTerm2 client, VT grid, SSH client; the Chrome native host; the web window onto one foreign origin (ADR 0024); display brightness rules: control order and verification, the DDC breaker and frames, quiet rules, the restore record, disconnect bookkeeping (ADR 0017, pure) and when to reconnect a display once none is left active (ADR 0017, pure); Universal Control's portable input model, macOS key tables, input validation, rate limits and desk geometry (ADR 0017, [DESK_INPUT_SPEC](DESK_INPUT_SPEC.md)), its engine and simulator (ADR 0017), arrangement, layout document and run register (ADR 0017), the `desk.v1` wire codec and per-target admission (ADR 0017), clipboard sharing rules (ADR 0017) | OS calls (no Accessibility, no Apple Events, no XPC); knowledge of the daemon or the shells |
| 4 OS adapters | `muster-platform`, `muster-cua-ax` (Cua Driver's Accessibility core, macOS only, ADR 0024) | Traits for what only the OS provides, and their macOS implementations: Accessibility driving of the profiled apps, lock state, input counter, code signing, Secure Enclave signing, NetHelper XPC, Locked Use console helpers, the display monitors helper and its client (ADR 0017), the desk input shim and its binding to the desk engine (ADR 0017), the desk pasteboard helper and its client (ADR 0017), network interfaces and kernel network events for the desk lanes (ADR 0017) | Business decisions: it executes a profile's strategies and the engine's checks, it does not choose them; a dependency on `musterd` or `muster-app-core` |
| 5 Composition | `musterd`, `muster-cli`, `muster-acp`, `muster-provider` | The optional provider bridge runs independently under the owner account. The daemon composes identity, roster, link, services, authorization and the Locked Use actor; the CLI and its ACP runtime adapter speak muster-rpc to it | Logic that another layer should own (a provider branch belongs in a profile, a protocol rule in `muster-core` / `muster-net`) |
| 6 Clients | `muster-app-core`, `muster-ffi`, `muster-fileguard-ffi` | One reducer per feature, ViewModel projections, subscriptions, in-app SSH; nine C functions; the file protection extension's rule store and C ABI (ADR 0023) | Anything a shell could reconstruct business state from: the shell receives display-only ViewModels and sends Intents |

## 2. Dependency Rules

`scripts/check-layers.py` reads every crate's `[dependencies]` and
`[target.*.dependencies]` (dev-dependencies are test fixtures and do not
count) and fails CI when a crate depends on one the map does not allow.

```text
muster-core      → (none)                     muster-proto → (none)     muster-paths → (none)
muster-i18n      → (none) (display-string catalog, ADR 0018)
muster-store     → core                       muster-rpc   → proto, core
muster-net       → core                       muster-relay → core, net  muster-apns → (none)
muster-logs      → core
muster-llm       → (none) (model protocol adapters, ADR 0033)
muster-agent     → proto, core                muster-terminal → proto, core
muster-browser   → paths                      muster-web   → (none)
muster-monitors  → core (display brightness rules, ADR 0017)
muster-desk      → core, proto (Universal Control input model, engine, arrangement, wire and admission, clipboard, ADR 0017)
muster-secure-surface → local (Windows view-only helper, ADR 0016)
muster-platform  → local, proto, agent, store, core, monitors, desk, windows-tpm, linux-tpm, cua-ax (local creates the private directory of the Windows secret file)
muster-cua-ax    → (none) (vendored upstream code behind one facade, ADR 0024)
muster-linux-tpm → core (the Linux TPM device key, ADR 0003)
musterd          → llm, secure-surface, browser, web, core, net, proto, store, rpc, terminal, agent, platform, paths, acp, logs, monitors, desk, i18n
muster-acp       → agent, proto, rpc
muster-provider  → (none) (owner-run model provider bridge, ADR 0033)
muster-cli       → core (desktop app names), proto, rpc, paths, browser, acp
muster-vnet     → core, net, store (Windows network-only process)
muster-app-core  → local, agent, proto, rpc, musterd, terminal, core, net, fileguard, i18n, desk, monitors
muster-ffi       → app-core, paths, terminal, i18n
muster-fileguard → (none)                     muster-fileguard-ffi → fileguard (the system extension's C ABI)
```

Three edges cross the simple layer order on purpose:

- `muster-app-core → musterd`: phones embed the daemon in the app process
  (architecture §3.3); the desktop app talks to a separate `musterd` over
  its socket through the same code.
- `muster-platform → muster-agent`: the OS adapter implements the service's
  `Controller` trait and evaluates the service's profile selectors over live
  elements. The service never depends back on the adapter.
- `muster-platform → muster-monitors`: the monitors helper and its client
  (ADR 0017) turn what macOS reports into the service's display records,
  capabilities and write results, and verify writes with the service's
  tolerances. The service never depends back on the adapter.

Windows desktop RPC, browser and Web local endpoints use muster-local for owner-checked named pipes. Its `admin_switch` holds the choices for a PC that only an administrator can turn on (ADR 0021). Unix uses its existing local sockets. The muster-windows-tpm crate implements device signing for the Windows daemon and standalone vnet. The muster-linux-tpm crate implements the Linux daemon's: TPM 2.0 commands over `/dev/tpmrm0`, with no software fallback (ADR 0003).

Adding a dependency means editing the map in the script and this table in
the same change, so the direction stays a decision rather than an accident.

## 3. Where the Product State Machines Are

AGENTS.md requires every product state machine, protocol decision and
authorization decision to live in Shared Rust. This is where each one is:

| State or decision | Module | Notes |
|---|---|---|
| Roster fold, membership, revocation | `muster-core::roster` | Order-independent fold, property-tested |
| Authorization (`authorize`, `authorize_port`) | `muster-core::policy` | One function for service streams, forwarding streams and vnet packets |
| Locked Use proofs, TTL, nonce binding | `muster-core::locked_use` | Verified by the target; the platform only reports facts |
| Locked Use lifecycle (prepare, execute, relock, cancel) | `musterd::locked_use` (`mod.rs` owner API, `actor.rs` state machine) | Accepted on devices; see LOCKED_USE.md |
| Link paths, carriers, health, hysteresis | `muster-net::magicsock`, `secure_relay`, `node` | Phones use the lighter relay-only profile |
| Desk lanes: interface-bound connections, offers, dial schedule | `muster-net::lane` (`offer`, `schedule`, `socket`); `muster-platform::netif` (interface classification, `lane_candidates`, the kernel-event decoder and debounce) and `macos::netif` (the interface reader and event watcher); `musterd::lanes` (the adapter between them) | ADR 0017. Lanes live beside PeerLink in their own registry: endpoints per admitted interface, the offer exchange and the unsupported verdict, the burst-then-backoff schedule and the blocked probe, settling a second connection, lane events and status. The platform reports facts only; musterd installs the source and sets no lane wants until the desk binding lands |
| Pairing, gossip, forwarding, vnet filtering | `muster-net::pair`, `gossip`, `forward`, `vnet` | |
| Operation idempotency | `muster-store` OperationLedger, `musterd::handler::ledgered` | Applied / duplicate / conflict / unknown |
| Agent session catalog, viewers, change push | `muster-agent` (`service/*`, one module per concern of the agent service, state types in `lib.rs`; `provider`, the per-app drivers the service asks instead of comparing providers; `session_ref`, the session-id grammar and its five domains; `route`, what a session offers and the channel an operation takes (ADR 0013); `jsonl` engine over the profiles' record grammar with `codex` / `claude` / `deepseek` hooks, reading DeepSeek Harness's Zstandard-framed logs through `transcript`; `deepseek_app`, DeepSeek Harness driven through Muster's plugin, `deploy/deepseek-harness`) | |
| Session control through Accessibility | `muster-agent::controller` trait; `muster-platform::macos::native_app`, `native_chat` | Engine checks: process signature and start time, the target app's input generation (`muster-agent::local_input`), exact echo, one press per attempt, receipts |
| Background AX commands (`muster ax`) and their backend | `muster-agent::ax_agent` (the `Os` trait, admission, references, `BackendSetting`); `musterd::ax_agent` (order, quiet input, at most once), `musterd::ax_backend` (the switch); `muster-platform::macos::cua_ax` over `muster-cua-ax`, and `muster-platform::macos::ax_agent`, the native one | ADR 0024 §4. Both backends sit behind the same checks; an element one of them read is stale for the other |
| Desktop Chat mode parsing | `muster-agent::desktop_chat` | Interprets AX snapshots; the platform presses what it is given |
| Question cards, queued prompts, send receipts | `muster-agent::questions`, `queue`, `receipt`, `unconfirmed` | |
| Terminal rows, deltas, VT state, SSH | `muster-terminal` | iTerm2 and SSH sessions share the grid |
| Request admission (scope × policy × presence) | `musterd::handler` (`access_for`, `authorize_request`, `admit`) | Local principal by socket uid, remote by roster DeviceId |
| Multica container lifecycle, install and migration | `musterd::multica` (`mod.rs` manager, `installation.rs` bounded installer output, `browse.rs` read-only catalog) | Shared Rust owns config validation, guided-install stages/log limits, keep-alive supervision, data-root acceptance and the local-owner-only administration ABI; shells render the projection |
| Multica runtime bridge and provider routing | `musterd::multica::bridge`, `muster-acp::native_host`, `muster-acp::scheduler`; `muster-agent::native_runtime` for destination choice | Provider wrapper handshake over the container's private gateway (token + `MUSTER_NATIVE_V1`); session key requires `MULTICA_TASK_ID`; native app preferred, CLI fallback; task credentials revoked when a turn ends and stale launchers at daemon startup |
| Multica install progress and client state | `muster-app-core::update::multica` and the `update/mod.rs` dispatch | Polls progress only while an installation is outstanding, recovers a daemon-owned installation after reconnect, never replays an install; the shell only renders status/version/migration flags |
| File protection rules, decisions and settings | `muster-fileguard` (rules, `evaluate`, status), `muster-fileguard-ffi` (store, C ABI for the Endpoint Security extension), `muster-app-core::update::file_guard` (install states, editor, apply) | ADR 0023. The extension translates ES messages and answers with Rust's verdict; the Swift adapter only reports OSSystemExtension and XPC facts |
| Display brightness, dim and restore | `muster-monitors` (`control` method order, verification and the DDC breaker; `quiet` DDC pauses; `restore` record and dim/restore runs; `disconnect`; `recover`; `inventory`; `outcome`); the helper `muster-panel --monitors` (`muster-platform::macos::monitors_helper`, `Display/Monitors.m`) and musterd's client (`monitors_client`, protocol `monitors_wire`); musterd's single-writer actor `musterd::monitors` (helper supervision, the monitors records, quiet and cover wiring, the Flowbar brightness-sync check `muster-platform::macos::flowbar`, `MonitorsRequest` 347) | ADR 0017. Pure and sans-IO: the monitors helper performs DisplayServices, DDC/CI and gamma calls and musterd keeps the record; neither decides |
| Universal Control input: event model, key tables, inbound validation, rate limits, desk geometry | `muster-desk` (`event`, `keymap`, `validate`, `rate`, `geometry`) | ADR 0017, [DESK_INPUT_SPEC](DESK_INPUT_SPEC.md). Clean-room from the specification; the macOS shim only captures and injects. `geometry` is ported from Flowbar's MIT `DeskTopology` |
| Universal Control engine: modes, crossing, arbitration, held input, clicks, scroll, safety policy | `muster-desk` (`source`, `target`, `held`, `click`, `scroll`, `policy`, `shim` trait; `sim` for tests) | ADR 0017. Clean-room from the specification; it drives the shim only through the `Shim` trait. `policy`'s lock-together rule is ported from Flowbar's MIT `DeskLock` |
| Universal Control on macOS: capture, injection, cursor, watchdog | `MusterMacShim/Sources/Input/DeskInput.{h,m}` (OS calls only), `muster-platform::macos::desk_input` (the only `extern "C"` declarations; implements `muster_desk::Shim`) | ADR 0017. Clean-room from the specification; the shim decides per event from shim-local state, every policy decision stays in `muster-desk` |
| Desk arrangement, layout document and run register | `muster-desk` (`arrange`, `doc`, `run`) | ADR 0017. Open modules: last-writer-wins layout with inventory authority and an applied layer; the arranger is ported from Flowbar's MIT `DeskArranger` |
| Desk protocol codec and seat admission | `muster-desk` (`wire`, `admission`); the schema is `muster-proto/proto/desk.proto` (`muster_proto::desk::v1`) | ADR 0017. Open modules: `desk.v1` framing, frame bounds and the conversion to and from Rust, unknown frames ignored; per-target admission of `Enter` in the design's check order, the admitted generation, its liveness and the layout pinned per admission |
| Desk clipboard | `muster-desk::clipboard` (clips, the copies a Mac sends, no echo, transfers and both halves of the gate); the helper `muster-panel --desk-pasteboard` (`muster-platform::macos::pasteboard`, `Desk/Pasteboard.m`) and musterd's client (`pasteboard_client`, protocol and request loop `pasteboard_wire`); the clip payload is `desk.proto`'s `ClipPayload` | ADR 0017. Open module; the helper only adapts `NSPasteboard` and the client only polls and bounds each call. The value rules and the watcher are ported from Flowbar's MIT `DeskClipboard`, the isolated helper from `DeskClipboardWorker` |
| Desk service over PeerLink | `musterd::desk` (`service`, `engine`, `policy`, `diagnostics`, `fake`, `clip`; the input adapter's modules are the next row) | ADR 0017. The `desk.v1` gate at `Hello` (an active `Desktop` member, not this Mac, that advertises `desk.v1`; identity from the connection only), control and input streams bound by `link_nonce`, heartbeats and silence, bounded outboxes, per-target admission and the target engine driving the adapter through `Shim`; the replicated desk document persisted in kv `desk.doc`, invites that never grant, the owner's `DeskRequest` operations and per-link diagnostics; clip streams to peers that declared `CLIP`, both halves of the clipboard gate, and the pasteboard helper's lifetime (`clip`, ADR 0017). The acceptance CLI is `muster desk`. `desk.v1` is advertised only while the service runs with the macOS input adapter, or with a ready fake adapter under tests |
| Keyboard-and-mouse sharing on macOS: the input adapter in musterd | `musterd::desk` (`adapter`, `mac`, `capture`, `held`, `session`, `flowbar`); `muster-platform::macos::{desk_input, procs}` for the OS calls | ADR 0017. On macOS the daemon binary runs the desk service with the input adapter's engine thread (jobs, the per-stream inbound buffer, readiness, the tap retry, a thread that ends as an adapter failure) and the pasteboard helper's `clip::panel::PanelLauncher`, so it declares `CLIP` (ADR 0017), and advertises `desk.v1`; tests run the fake adapter in the task or on an engine thread. Availability from the session signals and the adapter's displays, release before the will-sleep acknowledgement, the `desk.held` crash record, the Locked Use inhibit, musterd's own input permissions (`DeviceState`, `DeskStatus.permissions`, the owner's requests), the update deferral that extends archived ADR 0417's, and the Flowbar Universal Control guard; the driven Mac shows no banner (owner decision, 2026-12-10). This Mac's own capture: the engine thread arbitrates and crosses at once (R30 coalescing, R107, own-hardware takeover via `Streams::seat`); `desk::capture` and the desk engine run §5.4 Entering/Sending/Pointing with restamped admissions, walls, holds, the resume wall, and R87 and the chord via `policy::Sharing` |
| Client state, retries, merging, ViewModels | `muster-app-core::state`, `update/*`, `render` | One module per feature in `update/`; shells never retry or merge |

## 4. Product Knowledge as Data (the Upper Layer's DSL)

The three desktop apps differ mostly in data: where sessions are read, what
the controls look like, what the app can do. That knowledge is written once
per app as a **profile** in `src/muster/crates/muster-agent/profiles/`
(TOML, schema in [APP_PROFILES.md](APP_PROFILES.md)) and compiled by the
crate's `build.rs` into the statics of `muster_agent::profile`. The engine
is shared; a profile can only narrow what it allows.

| Profile part | Describes | Read by |
|---|---|---|
| `[app]` | Provider (joins `muster_core::apps`), executable, which process shows windows, how a web area names a session, where history is read, the cross-process lock name | `musterd::agent_bridge` (scan, resolver, queues, locks), `muster-platform` (process lookup) |
| `[capabilities]` | send, respond, interrupt, files, model options; questions, queue and chat follow from the tables present | `musterd::handler` rejects an undeclared operation before any lock or ledger entry; `muster-app-core::render` projects `can_*` into `ChatView` |
| `[source]` | The record grammar of a JSONL source: state directory, timestamp and cwd fields, skipped records, bootstrap, message envelope and roles, text and media blocks, block numbering, tool calls and results, turn start and end | `muster-agent::jsonl` (the one transcript engine), `receipt`, `recency` |
| `[controls]` | Composer, send, stop, approval selectors; drafting strategy; session list strategy; queue and question-card controls | `muster-platform::macos::native_app`, `native_queue`, `native_questions`; `desktop_chat` over snapshots |
| `[chat]` | Chat mode: area, URL shape, mode switch, history rows, send / stop / new chat / dialog controls | `muster-agent::desktop_chat`, `muster-platform::macos::native_chat` |
| `[cloud]` | The provider's cloud sessions: API strategy, origin, label, poll cadence, where the CLI keeps its credentials, what a cloud session offers | `muster-agent::cloud` (the two strategies), `musterd::handler` (cloud operations), `muster-app-core::render` (label, `can_*`) |
| `vocabulary.toml` | Label lists shared by profiles (`$stop`, `$approve`, …) | Every profile |

What is still code per app (architecture §3.6.4): session discovery and
head metadata (`codex.rs`, `claude.rs`, `deepseek.rs`), the four named hooks of each JSONL
source (text cleaning, title records, usage, Claude's prompt queue), Orca's
store reader (`orca_ide/store.rs`), question-card protocols
(`questions.rs`), Chat mode's model and effort pickers, and the two resolver
implementations the `session_key` strategies name, and the two cloud
strategies `[cloud].api` names (`cloud.rs`).

Other closed sets the shells render but never decide: the `Intent` /
`Effect` / `ViewModel` schema (`muster-proto/proto/app.proto`), the scopes
grammar (`muster-core::scope`), and the app registry (`muster-core::apps`).

## 5. Adding a Desktop App

1. Register its identity in `muster_core::apps` (provider, labels, bundle id,
   signing team) and add the provider to the join defaults if it should be
   granted by default.
2. Write `profiles/<provider>.toml`; `muster-agent/build.rs` compiles every
   file in that directory. The build fails on an unknown field, an unknown
   strategy, an unresolved `$label` or a provider the registry does not
   name.
3. Record its idle, running and (if any) question-card trees with
   `muster debug ax-dump`, redact them with `scripts/redact-ax-dump.py`, and
   prove the selectors in `profile.rs` tests against the recordings.
4. Give it a driver (`muster_agent::provider::AppDriver`, one line in
   `provider/drivers.rs`) only for what the profile cannot say: where its
   sessions are found, its queue, question cards, sidebar files or a route
   other than Accessibility. Every method has a default, so an app whose
   profile says everything has no driver. Add a resolver if none of the
   `session_key` strategies fits.
5. Accept each declared capability on a device (LOCKED_USE.md).

No enum needs a new variant and no file under `muster-agent/src/service/`
needs an edit: the daemon's queues, locks, resolvers and capability checks
are built from `profile::APPS`, and the service asks the app's driver
(ADR 0013 records what still names an app, and why).

## 6. Size, for Orientation

Rust source on 2026-10-04 (tests included): about 67K lines across 16 crates.
The largest files are the places where a new behavior most likely belongs
and where a split pays first:

| File | Lines | What it is |
|---|---|---|
| `muster-agent/src/desktop_chat/` | 2.2K | Chat-mode snapshot interpretation, one submodule each: `tree`, `app`, `mode`, `history`, `pickers`, `conversation`, `transcript`; `mod.rs` re-exports them and holds the tests |
| `muster-platform/src/macos/native_app.rs` | 1.7K | The Accessibility controller engine |
| `muster-platform/src/macos/native_chat.rs` | 1.7K | The Chat-mode driver |
| `musterd/src/handler.rs` | 1.7K | Request admission and dispatch |
| `muster-agent/src/service/` | 3.0K in 16 files | The agent service, one module per concern; `lib.rs` (0.2K) keeps the module list and the state types |
| `muster-net/src/node.rs`, `magicsock.rs` | 1.5K, 1.3K | The link and its paths |
| `muster-core/src/roster.rs` | 1.5K | The roster fold |

Shells: the Apple SwiftUI package is about 4K handwritten lines plus 16K
generated protobuf; Android about 1.4K (stale, P4); HarmonyOS builds and
runs (see `src/native/README.md`).
