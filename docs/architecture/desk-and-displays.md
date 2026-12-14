# Flowbar Universal Control and Displays in Muster: Architecture

> **Clean-room slices S2–S4: do not read on.** Their authors and reviewers work only from their brief and the sources input-spec R3 allows; this document derives from material R3 forbids them.

Part of the [Muster architecture](../ARCHITECTURE.md), §3.6.6. Section numbers are shared across all parts; this part's own sections (§1–§14) are local to it and are cited from elsewhere as "desk-and-displays §*n*" (older citations, including comments in `muster-monitors`, say "architecture §*n*").

- Status: design approved by the owner on 2026-12-09 and recorded in [ADR 0421](../adr/0421-desk-displays-and-menu-bar-design.md). It is a design, not a record of implementation or device acceptance: each slice's ADR records what is built and accepted.
- Companions: [menu-bar-ui.md](menu-bar-ui.md) (the UI design, cited as "menu-bar-ui §*n*"), [desk-plan.md](desk-plan.md) (slices, ADR numbers and checks; canonical for slice scope), and the clean-room input specification [DESK_INPUT_SPEC.md](../DESK_INPUT_SPEC.md) (added unchanged by slice S2), cited as "input-spec", with its requirements R*n*, open items OPEN-*n* and device steps D*n*. Owner decisions D1–D12 are recorded in ADR 0421.
- History: the design was cross-checked against the UI design, the input spec and the code on 2026-12-09, then revised the same day in a review round and an owner round. Those rounds set the ADR block to 0421–0441 (21 slices, the desk-plan.md numbering); split `muster-desk` into clean-room and open modules; moved desk display enumeration into the input shim and the monitors inventory into the `muster-panel --monitors` helper, with session signals on their own run-loop thread; rechecked the muster.proto and app.proto field numbers; added the desk gate at `Hello`, feature bits, heartbeat generations, the stream binding order, the forward-compatibility rules and per-link diagnostics; derived `PointerPlacement` from the input grant and gave restore its own access path; fenced the clipboard with the run epoch; gave `desktop_occupancy` occupant kinds and made Remote capture a held request; added the DDC worker with deadlines, guarded pre-dim capture, arrival-order application and locked-target restore rules; kept an applied layout layer so replugged displays return; extended ADR 0417's update deferral; and applied owner decisions D9–D12 (Secure Input keeps the source's edges solid, Muster Remote may replace a desk visitor, ⌃⌥⇧X is the only release chord, and the remaining defaults as designed). The item-by-item change lists are not kept; this document states the result.

Inputs:
- Owner decisions D1–D12 (ADR 0421). These are fixed.
- A critique of the first drafts, whose corrections are folded in below.
- Three architecture proposals: trust-first (the base), incremental and latency-first.
- Three UI proposals: native, attention-first and spatial.
- The clean-room shim contract, `DESK_INPUT_SPEC.md`, cited as R*n*.

None of the proposals or the critique is committed; this document carries what was kept from them.

Path prefixes:
- `C:` is `src/muster/crates/`.
- `A:` is `src/native/apple/`.
- `P:` is `src/muster/crates/muster-proto/proto/`.
- `F:` is the Flowbar repository's `Sources/Flowbar/`. `Sources/FlowbarInput` was not opened.

Line numbers are those of the design base `d415ac43`, unless a citation names `origin/main`. `origin/main` moved to `6f4a3db5` on 2026-12-09, changing 102 of the cited files, so every slice re-anchors its citations at its own base (desk-plan §0.1).

Where this design departs from the proposals:
- **From the trust-first proposal (the base):**
  - Flowbar test 27 is kept, as R145 requires. Trust had changed it.
  - Positions on the wire are desk coordinates (R12), not target-local points.
  - The display crate and its messages are named "monitors", so they do not collide with `app.proto`'s `Screen` enum.
  - The release chord restores the desk-wide dim that this Mac requested (R90).
  - muster-net's `ServiceHandler` trait is unchanged.
- **From the incremental proposal:** the desk branch in `RemoteService::handle`, the DDC read budget, typed dim outcomes, the N-Mac simulation harness, and Remote/desk exclusion through `desktop_occupancy`.
- **From the latency-first proposal:** the DDC circuit breaker, desired-versus-applied monitor state, and the atomic re-read of the display list before a disconnect. Its datagram format is kept as a conditional slice.
- **Rejected:** the latency-first proposal's bulk gate, its 50 ms heartbeat, its 500 ms monitors fence and its replicated lock-together switch; the 1 s Auto-sync polling (D6); a Keep Awake tile in the panel; an uncapped attention list; DDC writes during a slider drag; display control tied to the keyboard grant.


---

## 1. Summary

Two new pure Rust crates own all of the logic:
- `muster-desk`: geometry, the arranger, the source and target engines, admission, the event model of input-spec §3, validation, clipboard rules and lock policy.
- `muster-monitors`: control order, DDC framing, quiet rules, the restore record, and disconnect bookkeeping.

`musterd` composes them:
- A `desk.v1` PeerLink service is dispatched in `RemoteService::handle` (`C:musterd/src/lib.rs:1247-1281`), next to `web`. It has no muster-net change.
- The clean-room input adapter runs on its own threads inside `musterd` (R6), so it keeps musterd's Accessibility grant (ADR 0164).
- Display I/O (DisplayServices, DDC, gamma, display names) runs on the main thread of a long-lived `muster-panel --monitors` helper. This is this design's decision: musterd's main thread serves the window server (ADR 0164), and a gamma table lives only as long as its process (ADR 0223 decision 4). ADR 0128 gives the helper its identity.
- Pasteboard I/O runs in `muster-panel --desk-pasteboard`.

How the desk works:
- **No coordinator.** Each Mac admits visitors to its own seat (`Enter`, then `Admit` or `Refuse`).
- **Receiver-owned grants.** A target admits a visitor under its own `DeskGrant{share}` (ADR 0455; before it, `{input, clipboard, displays}`), which no roster scope can grant.
- **Locked and covered targets.** A locked target is pointer-only. A target under a privacy cover, Locked Use or blackout is unavailable.
- **Shared layout.** The layout is a last-writer-wins (LWW) register that members replicate. Each Mac is authoritative about its own displays only.
- **Run state.** Whether a Mac takes part is `DeskPolicy.enabled && run.active`. `enabled` is local. `run` is a replicated register with no authority.

Muster.app (D4):
- It gains an `NSStatusItem` with a non-activating panel. The panel renders three Rust-projected views: `MenuBarView`, `DeskView` and `MonitorsView`. The arrangement editor is a sheet over Settings › Shared Macs, drawn from `DeskView.draft`; there is no new `Screen` (menu-bar-ui §4.5).
- `musterd` hands the app off at login (`open -n -g`, guarded so a running app or an app the person quit is never relaunched; extending ADR 0185). The app is still not a login item, so ADR 0405 is honoured, not superseded.
- An ambient attention watch keeps the panel live while the main window is closed.

Delivery is 21 slices, ADR 0421–0441 (provisional). `desk-plan.md` is canonical, and §12 summarizes it. The last slice, a motion datagram, is built only if measurements require it. Slices S2–S4 are clean-room (input-spec R1, R3): their authors do not read this document.

---

## 2. Crates and layering

### 2.1 New crates

| Crate | Contents (modules) | I/O | Depends on |
|---|---|---|---|
| `muster-desk` | **Clean-room modules** (slices S2–S3, written only from `DESK_INPUT_SPEC.md` and its R2 sources):<br>- `geometry` (`DeskRect`, panels, R12 mapping, validation, edge traversal R109; ported MIT from `F:Universal/DeskTopology.swift`);<br>- `event` (R14–R16), `keymap` (R17–R27, Appendix A), `validate` (R28, R29), `rate` (R30–R32);<br>- `source` and `target` (R8 modes, crossing order R112/R113, arbitration and takeover, R145);<br>- `held` (R96–R100, R120–R122);<br>- `policy`: chord, Secure Input, lock and Locked Use input policy, lock-together policy (Flowbar `DeskLock`), interruptions (R87) and readiness (R143);<br>- `click` (R118), `scroll` (R127);<br>- `sim` (in-memory N-Mac harness, behind the `sim` feature).<br>**Open modules** (S5, S8, S11):<br>- `arrange` (deterministic arranger; port of `F:Universal/DeskArranger.swift`);<br>- `doc` (LWW layout and inventory authority, §5.10) and `run` (run register, §5.9);<br>- `admission` (the §5.5 checks around the target's occupancy answer);<br>- `clipboard` (value rules and chunking);<br>- `wire` (proto↔Rust conversion and bounds for `muster.desk.v1`). | none | `muster-core` (`DeviceId`); `muster-proto` from S8 (`wire`) |
| `muster-monitors` | `inventory` (display records keyed by UUID, refresh coalescing); `control` (DisplayServices, then DDC, then gamma; verification; latest-wins per panel; circuit breaker); `ddc` (VCP 0x10 frames and checksums, chip address 0x37/0xB7); `quiet` (DDC pause rules, §7.3); `restore` (the record and its state machine); `disconnect` (guard and reconcile); `recover` (when and which display to reconnect once none is left active, ADR 0448); `outcome` (typed dim/restore results) | none | `muster-core` |

Both crates build and test on Linux CI and on macOS. The ported Swift is MIT (D7): each ported file carries a header citing `docs/third-party/flowbar-MIT.txt`, which S1 adds. `orca-MIT.txt` is the precedent. Open-module authors may read the clean-room code; clean-room authors read only the input spec and its R2 sources.

New or changed modules in existing crates:

| Crate | Module | Purpose |
|---|---|---|
| `muster-proto` | `proto/desk.proto` (package `muster.desk.v1`); additions in `P:muster.proto` and `P:app.proto`; `pub const DESK: &str = "desk.v1"` beside the existing service constants (`C:muster-proto/src/lib.rs:23-48`) | wire and RPC schema |
| `muster-core` | `policy.rs`: `Permission::Desk(DeskRight)`, `DeskPolicy`, `DeskGrant`, `TargetState.covered` and `.host` | receiver-owned authorization (§6) |
| `muster-platform` | `macos/desk_input.rs` (R7; clean-room slice S4); `macos/session_signals.rs` (sleep and wake from the IOKit power port; lock, unlock, login done and on-console edges polled from `lock::session_state()` about every 250 ms; screens asleep from `CGDisplayIsAsleep`; its own thread with a `CFRunLoop`; shared by desk and monitors; S7, §3); `macos/monitors_client.rs` and `macos/pasteboard_client.rs` (helper pipes); `bin/muster-panel.rs` modes `--monitors` and `--desk-pasteboard`, next to today's blackout, notice and watchdog modes (`C:muster-platform/src/bin/muster-panel.rs:14-20`) | OS adapters |
| `A:MusterMacShim` | `Sources/Input/DeskInput.{h,m}` (R7; S4); `Sources/Display/Monitors.m` (display enumeration with names, reconfiguration callback, DisplayServices, IOAV I2C, gamma scale, display configuration; S12, S14); `Sources/Desk/Pasteboard.m` (S11) | ObjC shims compiled into `libmuster_console.a` |
| `musterd` | `desk/` (`service.rs` streams and links; `engine.rs` engine thread glue; `policy.rs` lease resolution; `store.rs`); `monitors/` (helper supervision, restore-record writer, fan-out); `login_handoff.rs` (the policy; the launch itself extends `muster_platform::macos::handoff`) | composition |
| `muster-app-core` | `update/desk.rs`, `update/monitors.rs`, `update/menu_bar.rs` (with the ambient session feed); projections in `view/` | ViewModels and intents |

### 2.2 Edges and `check-layers.py`

Changes to `ALLOWED` (`src/muster/scripts/check-layers.py`, not the repository-root `scripts/`; `origin/main` lines 46–90, HEAD lines 44–88). Each edge lands in the slice that first needs it:

```python
"muster-monitors": {"muster-core"},                      # S1; pure
"muster-desk": {"muster-core"},                          # S2; pure, like muster-agent (:46); "muster-proto" joins in S8 (wire)
"muster-platform": {..., "muster-desk"},                 # :53; S4 (desk_input.rs); "muster-monitors" joins in S12
"musterd": {..., "muster-desk"},                         # :56; S8; "muster-monitors" joins in S12
"muster-app-core": {..., "muster-desk"},                 # :79; S16; arranger and geometry for the editor
```

- `muster-ffi`, `muster-net`, `muster-rpc` and `muster-store` do not change.
- `docs/MODULES.md` gains the two crates in the layer table. Its list of edges that cross the layer order (`docs/MODULES.md:66-73`) gains `muster-platform → muster-desk` and `muster-platform → muster-monitors`. They have the same justification as `muster-platform → muster-agent`: the adapter converts OS records into the service's types and runs the service's frame codec. The service never depends back on the adapter.
- The script and MODULES.md change in the same PR (`docs/MODULES.md:77-78`).

### 2.3 cfg gates

| Target | `muster-desk`, `muster-monitors` | `musterd::desk`, `musterd::monitors` | `desk.v1` advertised | app-core desk/monitors/menu views | Universal Control (owner, 2026-12-11) |
|---|---|---|---|---|---|
| macOS | yes | yes; adapter = `muster-platform::macos::desk_input` | yes | populated | supported: keyboard and mouse, the clipboard, displays, the menu bar panel's Shared Macs and Displays sections and the Settings pages |
| Linux, Windows (`musterd`) | compiled and linked into musterd (plain dependencies) | compiled; the desk and monitors services are never registered without a test adapter | no | absent | future work, not built yet: no desk code or UI; the build is a compile check only |
| iOS, Android, HarmonyOS (embedded `musterd` via `muster-app-core → musterd`, `docs/MODULES.md:68-70`) | compiled through musterd's and muster-platform's plain dependencies, but unreferenced once `musterd::desk` and `musterd::monitors` are cfg'd out | `#[cfg(not(any(target_os = "ios", target_os = "android", target_env = "ohos")))]` excludes it | no | fields left unset | does not apply: no desk or displays UI (`supported = false`); the build is a compile check only, run when the shared protos (`app.proto`, `muster.proto`) change |

Platform scope (owner, 2026-12-11): Universal Control is macOS only for now. Windows and Linux desk support is future work and is not built yet: no Windows or Linux desk code or UI is written. iOS, Android and HarmonyOS have no Universal Control: they get no desk or displays UI, and their only requirement is to keep compiling when the shared protos change. Every slice ADR lists those builds as compile checks, not as feature acceptance.

Cargo:
- `musterd` and `muster-platform` take `muster-desk` and `muster-monitors` as plain dependencies. musterd's integration tests run the desk service with a fake adapter on Linux CI.
- `muster-app-core` takes `muster-desk` under `[target.'cfg(target_os = "macos")'.dependencies]`. This gate only keeps app-core's own desk views off other targets; phones still compile both pure crates through musterd. Phone and release Linux/Windows builds therefore grow by two small pure crates, which no code there calls.
- If the owner wants them out of those builds entirely, the one option that works is: optional dependencies of musterd and muster-platform under `[target.'cfg(target_os = "macos")'.dependencies]`, plus a non-default `desk-sim` feature that enables them elsewhere, with the L job running `cargo test -p musterd --features desk-sim`. `cfg(test)` is not usable in a Cargo target table (Cargo does not evaluate it).
- `check-layers.py`'s `PATH_DEP` regex matches target-specific sections too.

---

## 3. Process placement

| Concern | Process and thread | Why | TCC attribution |
|---|---|---|---|
| Desk state machines, admission, policy, links, layout, run register | `musterd`, tokio runtime (`musterd-runtime` thread, ADR 0164) plus one dedicated **desk engine thread** (R7) | Shared Rust owns the logic. The engine thread drains the adapter queue and heartbeats every 200 ms (R83) without waiting on tokio. | none |
| Event tap, injection, cursor, Secure Input and console reads | `musterd`, shim threads T1/T2 created by the adapter (R6, R42, R56). **Never the main thread**, which serves the window server (ADR 0164). | Keeps musterd's own Accessibility entry (`A:MusterApp/Sources/MusterUI/DesktopSetupView.swift:60-64`; signed `dev.linsheng.musterd`, `A:MusterApp/project.yml:105`). musterd already posts HID events for Remote (`A:MusterMacShim/Sources/Display/Remote.m:106-120`). | Accessibility: musterd's entry. Input Monitoring: open (OPEN-7; device step A1). Post Event: preflighted by musterd (R103). Screen Recording is unaffected and remains the bundle's (ADR 0125). |
| Desk panel geometry (IDs, UUIDs, bounds, mirror sets) | `musterd` engine thread, through the shim's handle-less `muster_input_displays` (R72, R37). It is re-read at least once per second while the desk is active, and on every `DISPLAYS_CHANGED` (R73). Since ADR 0451 musterd keeps the engine thread polling for its whole run, sharing on or off, so a paused or stopped Mac's display changes still reach its peers; which displays are built in is read from the same handle on the same thread at start and after every change. | One enumeration path for the desk. CG queries are not window-server UI work. | none |
| Monitors inventory (names, built-in, control method, online, asleep) | `muster-panel --monitors` main thread, reported to musterd over the helper pipe | display names come from `NSScreen.localizedName`, and the helper already holds the main thread that the display calls need | none |
| DisplayServices, DDC/CI, gamma scale, display (dis)connect | **`muster-panel --monitors`**, a long-lived child of musterd running on its own **main thread**. This is this design's decision: musterd's main thread serves the window server (ADR 0164). Superseded ADR 0222 (decision 5) put Locked Use's display calls in a helper for the same reason, and ADR 0223 decision 6 removed that helper. JSON lines on stdin/stdout. | A gamma table lives only as long as the process that set it (ADR 0223 decision 4), so a long-lived owner is needed. IOAV I2C runs on a serial DDC worker thread inside the helper with a per-operation deadline, and musterd pings the helper's main thread and SIGKILLs it on a miss (§7.2), so a stuck I2C call stalls neither musterd nor the helper's other displays. | none; identity `dev.linsheng.muster.panel` (`project.yml:119-121`, ADR 0128) |
| Clipboard read and write | **`muster-panel --desk-pasteboard`**, its main thread, alive only while this Mac takes part (`enabled && run.active`, no stop reason) and this Mac shares with some Mac it added (§6.3, ADR 0455) | A stalled pasteboard owner cannot block the input path. Flowbar isolated the same risk in `F:Universal/DeskClipboardWorker.swift`. | spawned by musterd with ordinary responsibility, like the other panel modes (`locked_use.rs:111`, `blackout.rs:113`), so a pasteboard privacy prompt or grant is expected to go to musterd's responsible identity (the Muster bundle per ADR 0125/0128, or musterd's own entry if A1 shows that), not to `muster.panel`, which has no bundle id. A14 records the identity shown (§14 item 5) |
| Lock, sleep, wake, screens and session signals; `muster_console_lock` | `musterd`: `macos/session_signals.rs` on its own run-loop thread (S7). That thread holds the IOKit power notification port and a ~250 ms timer that polls the existing `lock::session_state()` (`C:muster-platform/src/macos/lock.rs:124`) for lock, unlock, login done and on-console edges, and `CGDisplayIsAsleep` for screens asleep. Login and console changes also arrive through `notify_register_dispatch` (`kCGNotifyGUISessionUserChanged`, `kCGNotifyGUIConsoleSessionChanged`). Muster-issued locks go through the self-lock ledger (§5.8) | musterd has no sleep or wake observer today (only `Display/Blackout.m` in the helper has one). Distributed notifications and `NSWorkspace` notifications are delivered only on a main run loop (musterd's AppEvents loop) and not at all in unbundled runs, so the poll is the source of truth; an optional `com.apple.screenIsLocked`/`screenIsUnlocked` hint, if kept, runs on musterd's main thread and only stores an atomic | none |
| Menu bar icon, panel, Settings › Shared Macs and › Displays, arrangement sheet | **Muster.app**: `NSStatusItem` plus a non-activating `NSPanel`, all SwiftUI views over ViewModels | D4: presentation only | none |
| Login launch | `musterd` hands off to the app with `/usr/bin/open -n -g -a <this_app()> --args --launched-at-login` (§8.5). A plain `open` resolves to musterd's own Launch Services record (`C:muster-platform/src/macos/handoff.rs:12-16`). | `musterd` already starts at login from the system LaunchAgent (ADR 0227 §1; the app is not a login item, ADR 0405:16) and already hands requests to the app (ADR 0185, `C:muster-platform/src/macos/handoff.rs:15, 375-395`) | Launch Services launch: the app is its own responsible process |

Constraints carried into every slice:
- **ADR 0164.** Nothing new runs on musterd's main thread. The `CGDisplayRegisterReconfigurationCallback` callback only sets a flag (R73). The optional `com.apple.screenIsLocked` hint, if kept, runs in musterd's AppEvents loop and only stores an atomic (§3).
- **ADR 0164 / ADR 0223.** (ADR 0222 is superseded. Its DDC link-reset evidence, recorded in ADR 0223's context, is still the reason for §7.3.)
  - musterd never calls DisplayServices, DDC or gamma itself.
  - No DDC traffic is sent while the console is locking, locked or unlocking, or near a wake (§7.3).
  - Locked Use's gamma cover is the only gamma writer while it is up (§7.4).
- **ADR 0227.** A `restart_required` capability (R104) is answered with the existing full restart (`launchctl kickstart -k`). It is never a `SIGTERM` loop. Orderly exits call `muster_input_destroy` (R144).
- **ADR 0115.** Injected input counts as a person at the Mac (R95). Agent guards on a desk target therefore defer while a visitor types. This is intended.

---

## 4. Network protocol

### 4.1 Service, capability, admission

- **Service.** `Hello.service = "desk.v1"`, `Hello.version = 1`, using muster-net's service admission.
  - Members only. muster-net refuses non-members (`C:muster-net/src/node.rs:1552`). That admits any active member, including phones and controlled-only `Server` members (`node.rs:1543-1562`), so musterd adds the desk gate below.
  - It requires the local Mac to be a service host (`:1557-1559`, `is_service_host` at `:591`).
  - It is dispatched in `RemoteService::handle` before the muster-rpc fallthrough, as `web` is (`C:musterd/src/lib.rs:1259-1264`).
  - **muster-net is unchanged.**
- **Desk gate at `Hello` (S8).** Before processing any frame of a desk.v1 control stream, musterd's desk service looks the peer up in the local signed roster. The peer must be a **candidate** (§5.1): an active member with `kind == Desktop` (which excludes controlled-only `Server` members by construction, `C:muster-core/src/roster.rs:76-78`, and phones), not this Mac, and listing `desk.v1` in its services. Otherwise it sends `Refuse{NOT_MEMBER}`, closes the stream and logs the peer's short id. This is how the target applies ADR 0404 to desk.v1, as `handler.rs:624-630` does for RPCs. Input and clip streams bind to a control stream (§4.2), so they are covered. `platform == "macos"` is self-reported and is a compatibility filter only, not a security check. Per-frame rules on top of the gate:
  - `Inventory` and `Invite`: the gate is enough; no entry here and no `authorize` call is required (an invite always precedes the grant, §6.5).
  - `DeskDoc` (layout and run register): also requires that this Mac holds an entry for the **connection peer** (§5.9, §5.10). Content authored by other Macs still arrives transitively through such peers.
  - `Enter`, `LockRequest` and clipboard: `authorize(peer, Desk(..))` as before (§6.2), which denies controlled-only subjects (`C:muster-core/src/policy.rs:447`).
- **Feature bits.** Desk `Hello` carries `uint64 features` (§4.3): `LOCK = 1` (S10), `CLIP = 2` (S11), `MOTION_DATAGRAM = 4` (S21). Each side records the peer's set per link. A sender never sends `LockRequest`, never opens a clip stream and never sends a tag-0x02 datagram unless the peer declared that bit; without `MOTION_DATAGRAM`, motion stays on the input stream.
- **Capability.** `"desk.v1"` (constant `muster_proto::DESK`) is pushed into `DeviceInfo.services` by `C:musterd/src/network.rs` next to `"locked.device.v1"` (`:335`). It is pushed only on macOS desktops, and only once the real adapter is wired (S9). In S8 the service runs on macOS only with the fake adapter for tests and is neither registered nor advertised in a shipped build; a fake adapter reports `Status{UNAVAILABLE, [ADAPTER_DOWN]}` and refuses every `Enter`.
  - app-core already caches `platform` and `services` per member (`KnownHost`, `C:muster-app-core/src/state.rs:398-401`). The "Add Mac" list offers only members whose `services` contain `desk.v1`.
- **Monitors capability.** `"monitors.v1"` (constant `muster_proto::MONITORS`) is pushed beside `desk.v1` from S13, the slice that adds the remote `MonitorsRequest` operations. A desk-wide dim includes only members that advertise it.
- **Old peers.** On a peer without the branch, muster-net admits the service and writes `ACK_OK` (`C:muster-net/src/node.rs:1575`). Then musterd's handler logs the unknown service and drops the stream (`C:musterd/src/lib.rs:1265-1273`). If no `Hello` reply arrives within 2 s, the opener marks the peer `incompatible` for 60 s, and the UI shows "update Muster on <name>".

### 4.2 Streams and roles

Between members X and Y there are two independent **links**: X→Y, where X is the source and Y the target, and Y→X. Each link is opened by its source with `Node::open` (`C:muster-net/src/node.rs:818-825`) and consists of these streams:

| Stream | First frame | Carries | quinn priority |
|---|---|---|---|
| control (one per link) | `Hello{role: CONTROL, link_nonce}` | everything except `Input`, `Held` and clipboard bytes | 2 (highest) |
| input (one per link) | `Hello{role: INPUT, link_nonce}` | `InputBatch` (events and `Held`) | 1 |
| clip (one per transfer) | `Hello{role: CLIP, link_nonce}` | one clipboard transfer | 0 |

- **Why two streams.** R28 item 2 and R32 require `ReleaseAll` to overtake queued input, on a control path that is not subject to the input bound. A single ordered stream cannot do that.
- **Binding.** The input stream and clip streams bind to the control stream that has the same `link_nonce`. Ordering:
  1. The target sends its control `Hello` reply only after it has registered the control slot for that `link_nonce`.
  2. The source opens the input stream, and any clip stream, only after it has received that reply. The source already waits up to 2 s for it to detect old peers (§4.1), so this adds no round trip in steady state.
  3. As defence in depth, the target parks an input or clip stream whose `link_nonce` matches no slot for about 500 ms before closing it. A nonce older than the current slot is closed at once.
  4. If the source's input stream is closed, the source closes and reopens the whole link with the 1/2/4/8 s backoff (§4.6), never the input stream alone.
- **Both directions.** On a link the target also sends frames back over the same control stream: `Status`, `Admit`, `Refuse`, `Revoke`, `Inventory` and `Layout`.
- **Framing.** Each frame is a `u32` big-endian length followed by a prost `Frame`. Limits:
  - control frames ≤ 64 KiB;
  - `InputBatch` ≤ 64 events and ≤ 32 KiB, with each encoded event ≤ 512 B (R28 item 11);
  - clip chunks ≤ 1 MiB.
- **Over-limit frames.** Exceeding a length limit is a protocol error. Eight protocol errors on one link close it. Protocol errors are only malformed or over-limit frames and frames on the wrong stream.
- **Unknown content (forward compatibility, `muster-desk::wire`, S8).** A `Frame` with an unknown or empty oneof is ignored and logged once; it is never a protocol error. A stream whose `Hello.role` is unknown is reset with a dedicated code, without counting toward the eight-error close.

### 4.3 `P:desk.proto` (package `muster.desk.v1`)

```proto
syntax = "proto3";
package muster.desk.v1;

// No frame names its sender: the sender is the authenticated connection peer (§4.8).
message Frame {
  oneof f {
    Hello hello = 1;
    Heartbeat heartbeat = 2;
    Inventory inventory = 3;      // sender's own panels; authoritative about itself only
    DeskDoc doc = 4;              // replicated LWW layout and run register; never an authorization input
    Status status = 5;            // target → source: availability, occupancy, rights summary
    Enter enter = 6;              // source → target
    Admit admit = 7;              // target → source
    Refuse refuse = 8;            // target → source
    InputBatch input = 9;         // input stream only
    ReleaseAll release_all = 10;  // source → target, control stream (R32)
    Leave leave = 11;             // source → target
    Revoke revoke = 12;           // target → source
    LockRequest lock = 13;        // lock-together (§5.11)
    Invite invite = 14;           // "add me", never a grant (§6.5)
    ClipHeader clip_header = 15;  // clip stream only
    ClipChunk clip_chunk = 16;    // clip stream only
  }
}

enum Role { ROLE_UNKNOWN = 0; CONTROL = 1; INPUT = 2; CLIP = 3; }
message Hello {
  uint32 version = 1;             // 1
  Role role = 2;
  fixed64 link_nonce = 3;         // random per link; a new nonce from the same peer replaces its slot
  uint64 inventory_rev = 4;
  LayoutStamp layout = 5;
  RunStamp run = 6;
  uint64 features = 7;            // LOCK = 1 (S10), CLIP = 2 (S11), MOTION_DATAGRAM = 4 (S21); §4.1
}
// generation: the admission the source is sending under, 0 when Home or Entering (§4.6)
// echo_held_us: µs from receiving `echo` to queueing this heartbeat; present whenever echo != 0 (ADR 0449)
// rtt_us: the sender's own RTT, informational; receivers ignore it
message Heartbeat {
  uint64 seq = 1; uint64 echo = 2; uint32 rtt_us = 3; uint64 generation = 4;
  optional uint32 echo_held_us = 5;
}

message Rect  { double x = 1; double y = 2; double w = 3; double h = 4; }
message Point { double x = 1; double y = 2; }
message Panel { string uuid = 1; string name = 2; Rect local = 3; bool built_in = 4; }
message Inventory { uint64 rev = 1; repeated Panel panels = 2; }            // ≤ 16 panels; rev only drops duplicates within a link (§4.6)

// author: exactly DeviceId length; an unauthenticated tie-break, never an identity (§4.8).
// lamport: < 2^62 or the frame is dropped; local stamps use checked_add (§5.10).
message LayoutStamp { uint64 lamport = 1; bytes author = 2; }
message Tile { bytes device = 1; string uuid = 2; Rect frame = 3; }         // frame in desk coordinates
message AppliedTile { bytes device = 1; string uuid = 2; Rect frame = 3; Rect local = 4; } // remembered at Apply (§5.10)
message RunStamp { uint64 lamport = 1; bytes author = 2; }
message Run { RunStamp stamp = 1; bool active = 2; bytes epoch = 3; Reason reason = 4; }  // epoch = 16-byte UUID
message DeskDoc {
  LayoutStamp layout = 1; repeated Tile tiles = 2; Run run = 3;   // ≤ 64 tiles, ≤ 16 devices
  repeated AppliedTile applied = 4;   // written only by Apply; ≤ 64; exempt from inventory and overlap checks (§5.10)
}

enum Availability { AVAILABILITY_UNKNOWN = 0; AVAILABLE = 1; POINTER_ONLY = 2; UNAVAILABLE = 3; }
enum Reason {
  REASON_NONE = 0; LOCKED = 1; ASLEEP = 2; SCREENS_ASLEEP = 3; NOT_ON_CONSOLE = 4; NO_DISPLAYS = 5;
  COVERED = 6; LOCKED_USE = 7; BLACKOUT = 8; REMOTE_CONTROLLED = 9; ADAPTER_DOWN = 10; PREPARING = 11;
  PAUSED = 12; STOPPED = 13; NOT_GRANTED = 14; RELAY_PATH = 15; NOT_MEMBER = 16; BUSY = 17;
  STALE_GEOMETRY = 18; STALE_EPOCH = 19; RATE_LIMITED = 20; LOCAL_INPUT = 21; SILENCE = 22;
  OVERLOADED = 23; GRANT_REVOKED = 24; RELEASED = 25; DISPLAY_CHANGED = 26; CHORD = 27;
  SECURE_INPUT = 28; INTERRUPTED = 29; INCOMPATIBLE = 30;
  INTERFACE_DOWN = 31;   // the pair's desk is bound to a lane that is down (ADR 0452)
}
enum Occupancy { FREE = 0; LOCAL_ACTIVE = 1; REMOTE = 2; }
message Rights { bool input = 1; bool clipboard = 2; bool displays = 3; bool relay = 4; } // informational
message Status {
  Availability availability = 1; repeated Reason reasons = 2;
  Occupancy occupancy = 3; Rights rights_for_you = 4; bool accepts_placement = 5;
  uint64 lock_token = 6;              // ADR 0498, zero withdraws the offer
}

message Enter {
  uint64 request = 1; bytes epoch = 2; LayoutStamp layout = 3;
  Point at = 4;                   // desk coordinates (R12)
  bool pointer_only = 5;
}
message Admit  { uint64 request = 1; uint64 generation = 2; bool pointer_only = 3; }
message Refuse { uint64 request = 1; Reason reason = 2; Occupancy occupancy = 3; }
message Leave  { uint64 generation = 1; uint64 sequence = 2; Reason reason = 3; }
message Revoke { uint64 generation = 1; Reason reason = 2; }
message ReleaseAll { uint64 generation = 1; uint64 sequence = 2; Reason reason = 3; }

// R14 event body; field shapes are fixed by input-spec §3.2–§3.4.
message InputBatch { bytes epoch = 1; uint64 generation = 2; repeated Event events = 3; }
message Event {
  uint64 sequence = 1; uint64 t_source = 2;
  oneof body {
    Motion motion = 3; Button button = 4; Scroll scroll = 5; Key key = 6;
    Locks lock = 7; Held held = 8;   // ReleaseAll travels as its own Frame (R32)
  }
}
message Motion { Point at = 1; double dx = 2; double dy = 3; }
message Button { uint32 button = 1; bool down = 2; Point at = 3; }      // 0..31 (R14)
message Scroll {
  Point at = 1; bool continuous = 2; double line_dx = 3; double line_dy = 4;
  double px_dx = 5; double px_dy = 6; uint32 phase = 7; uint32 momentum = 8;
}
message Key {
  uint32 page = 1; uint32 usage = 2; bool down = 3; bool repeat = 4;
  uint32 mods = 5; Locks locks = 6; uint32 kbd_raw = 7; uint32 kbd_class = 8;
}
message Locks { bool caps = 1; }
message Held {}

message LockRequest { uint64 id = 1; }
message Invite { uint64 id = 1; }
message ClipHeader { uint64 id = 1; uint64 total_len = 2; uint32 item_count = 3; bytes epoch = 4; }  // ≤ 8 MiB, ≤ 32 items; epoch = sender's run epoch (§6.3)
message ClipChunk { uint64 offset = 1; bytes data = 2; bool last = 3; }
```

Notes:
- **Desk coordinates on the wire (R12).** `Enter` pins `(epoch, layout stamp)`. If the target's run epoch or layout stamp differs, it refuses with `STALE_EPOCH` or `STALE_GEOMETRY`, and both sides resync (§4.6). The target converts every point to local coordinates and validates it (R28 item 4).
- **Codec placement.** Conversion and bounds checks live in `muster-desk::wire`. Validation never panics (R29).

### 4.4 muster.proto and constants

Free numbers on `origin/main`. They were rechecked at `6f4a3db5` and on every local and remote branch on 2026-12-09: no branch uses `Request`/`Response` 346–359, `Event` 346–347, `DeviceState` 22–24 or `Policy` 10.
- `Request` (max 345) and `Response` (max 344);
- `Event` (max 155);
- `DeviceState` (max 21);
- `Policy` (max 9, `P:muster.proto:742-757`).

The table numbers below are reserved. They are rechecked at merge.

| Field | Message | Access (`C:musterd/src/handler.rs:56`) |
|---|---|---|
| `DeskPolicy desk = 10;` | `Policy` | written only through `DeskRequest`; `PolicySet` carries it over (§6.6) |
| `string input_monitoring = 22; string post_event = 23;` | `DeviceState` | read; same vocabulary as `accessibility = 7` |
| `bool open_app_at_login = 24;` | `DeviceState` | read; written only through `DesktopAppRequest` (§8.5) |
| `DeskRequest desk = 346;` / `DeskStatus desk = 346;` | `Request` / `Response` | every op `LocalOnly` |
| `MonitorsRequest monitors = 347;` / `MonitorsStatus monitors = 347;` | `Request` / `Response` | per op, §7.7 |
| `DeskStatus desk = 346; MonitorsStatus monitors = 347;` | `Event.ev` | the watch streams: the handler sends `Ev::Desk`/`Ev::Monitors` on every change and ends with `Resp::Ack` on cancel, like `TerminalSessions` (`handler.rs:1949-1969`). An `Event` field takes the number of the `Request` field whose call streams it (`network_status` 20/20, `agent_watch` 41/41, `desktop_session` 153/153). Desk in S6, monitors in S12 |
| `DeviceRequestInputMonitoringRequest device_request_input_monitoring = 348;` | `Request` | `LocalOnly`, like `DeviceRequestAccessibility` (`handler.rs:95`) |
| `DesktopAppRequest desktop_app = 350;` (`{bool open_at_login}`) | `Request` | `LocalOnly` (§8.5) |

`Request`/`Response` 349 stays free: the ambient session feed reuses the existing catalog watch (§8.4).

```proto
message DeskPolicy {
  bool enabled = 1; bool follow_desk_locks = 2; bool allow_relay = 3;
  reserved 4;                        // send_clipboard, folded into enabled (ADR 0455)
  repeated DeskGrant grants = 5; string stopped_reason = 6;
  string lock_source = 10;           // ADR 0498, own ID publishes, peer ID follows
  bool clipboard_notice = 9;         // the one-time notice after the ADR 0455 upgrade
}
// ADR 0455: one right per Mac. Field 2 was `input`; 3 and 4 were clipboard and displays.
message DeskGrant { string device_id = 1; bool share = 2; reserved 3, 4; }

// Every DeskRequest operation is LocalOnly. musterd answers with DeskStatus (codes, never text).
message DeskRequest { oneof op {
  bool watch = 1;                    // DeskStatus pushed while subscribed (app-core keeps one, §8.4)
  bool set_enabled = 2;
  DeskGrant add_member = 3;          // stores this Mac's entry and sends Invite (§6.5)
  DeskGrant set_rights = 4;
  string remove_member = 5;
  DeskGrant accept_invite = 6;       // grants the inviting Mac only (§6.5)
  string decline_invite = 7;
  bool release = 8;                  // Take Back (§5.6 rule 7)
  bool resume = 9;                   // after a chord stop: run.active = true, new epoch (§5.9)
  DeskOptions set_options = 10;      // follow_desk_locks, lock_source, allow_relay, interface (send_clipboard reserved, ADR 0455)
  DeskLayoutApply apply_layout = 11; // tiles + force; musterd validates, publishes lamport + 1
  bool remote_capture = 12;          // held request: RemoteViewerCapture holds while this call is open (R146, §5.8)
  bool restart_adapter = 13;
  uint32 request_permission = 14;    // input-spec mi_request value (R105)
  bool dismiss_clipboard_notice = 17; // clears DeskPolicy.clipboard_notice (ADR 0455)
} }
message MonitorsRequest { oneof op {
  bool watch = 1; bool list = 2;     // watch and list: remote-capable under Displays (§7.7)
  SetLevel set_level = 3;            // key, percent, commit (false = PREVIEW, §7.7; menu-bar-ui §9.3)
  uint64 dim = 4; uint64 restore = 5;            // correlation ids (§5.3), never compared for order; remote-capable (§7.7)
  DeskTargets dim_desk = 6; DeskTargets restore_desk = 7;   // targets computed by app-core (§7.5)
  string disconnect = 8; string connect = 9; string forget = 10; string refresh = 11;
  MonitorDdc set_ddc = 12;           // key, enabled: the per-display "Use DDC/CI" switch
  bool set_ask_before_dim = 13;
} }
message DeskTargets { repeated string device_ids = 1; }   // members advertising monitors.v1 (KnownHost.services)

// Pushed on Event.ev 346 while DeskRequest.watch is open. Codes and numbers only, never text.
message DeskStatus {
  DeskPolicy policy = 1;                       // this Mac's switch, options, grants (stopped_reason included)
  DeskMode mode = 2; repeated Reason reasons = 3;
  repeated DeskPeerStatus peers = 4;           // per candidate or member: entry, rights_for_you, Status, path, presence
  repeated DeskInvite invites = 5;             // pending, one per peer (§4.7)
  DeskDocSummary doc = 6;                      // tiles, applied, stamps, run (author = delivering peer, §5.9)
  repeated PermissionState permissions = 7;    // input monitoring, post event, restart_required (R104)
  DeskDiagnostics diagnostics = 8;             // §4.6
  map<string, uint32> color_slots = 9;
  repeated DeskInterface interfaces = 10;     // ADR 0452
  string sending_to = 11; string visitor = 12; // where this Mac's input is, and who is here (ADR 0436)
  DeskEnd end = 13;                            // why this Mac's input last came home (ADR 0436)
}
message DeskDiagnostics {
  repeated LinkDiagnostics links = 1;          // per link and direction
  uint64 window_started_unix_ms = 2;           // reset by `muster desk status --json --reset`
}
message LinkDiagnostics {
  string peer = 1; uint32 rtt_us = 2; uint32 path = 3;     // the heartbeat RTT (§4.6; 0 when not measured) and PeerInfo.path
  Percentiles crossing_ms = 4;                 // source: edge contact → Admit
  Percentiles enter_admit_ms = 5;
  Percentiles motion_interarrival_ms = 6;      // target, on arrival
  Percentiles one_way_variation_ms = 7;        // target: arrival − t_source − min(arrival − t_source) over the window
  repeated CrossingRecord last_crossings = 8;  // ring of 32: target, reason, result
  repeated HistoryEvent history = 9;           // ring of 64: pause, interruption, lock, revoke
  repeated DropCount drops = 10;               // per §4.7 bucket
}
message Percentiles { uint32 p50 = 1; uint32 p99 = 2; uint32 max = 3; uint64 samples = 4; }

// Pushed on Event.ev 347 while MonitorsRequest.watch is open (local or remote, §7.7). One Mac's displays only.
message MonitorsStatus {
  repeated MonitorPanel panels = 1;
  repeated MonitorPanel disconnected = 2;      // kv monitors.disconnected, by UUID
  bool ask_before_dim = 3;
  DimResult last_result = 4;                   // per-display outcome codes (§7.5)
  uint64 rev = 5;
  bool flowbar_brightness_sync = 6;
  bool listed = 7;                             // listed once in this run of musterd (ADR 0436)
}
message MonitorPanel {
  string uuid = 1; string name = 2; bool built_in = 3; bool main = 4;
  uint32 method = 5; bool has_level = 6; float level = 7; bool has_target = 8; float target = 9;
  uint32 write = 10; Reason block = 11; bool dimmed = 12; bool ddc_available = 13; bool ddc_enabled = 14;
  uint32 points_w = 15; uint32 points_h = 16; uint32 pixels_w = 17; uint32 pixels_h = 18;
  float refresh_hz = 19; uint32 width_mm = 20; uint32 height_mm = 21;   // Settings detail line (menu-bar-ui §6.7)
  uint64 read_unix_ms = 22;
}
```

The pairing binding (§6.1) is never on the wire. `DeskStatus` and `MonitorsStatus` carry codes only; app-core renders text (menu-bar-ui §9.1 rule 5). The helper types (`DeskPeerStatus`, `DeskInvite`, `DeskDocSummary`, `CrossingRecord`, `HistoryEvent`, `DropCount`, `DimResult`) are sketched in S6, S8 and S12; `DeskMode` mirrors menu-bar-ui §9.3.

### 4.5 Datagrams

- **v1 sends no datagrams.** Motion travels on the input stream. Consecutive motion is coalesced to at most one event per 4 ms (R30). Button and scroll events carry an absolute point, so a lost motion sample cannot misplace a click.
- **Tag 0x02 is reserved for slice S21.** Tag 0x01 is media and 0x4X is vnet IPv4, both routed in the datagram loop (`C:muster-net/src/node.rs:1438-1448`).
- **The S21 datagram.** If built, it carries only coalesced `Motion` and uses the latency-first proposal's 36-byte format: tag, generation, sequence, `t_source` and absolute desk point. It also needs a desk route in that loop, beside `media_routes`.
- **When S21 is built.** Only if device step A13 measures any of the following on the owner's LAN:
  - a p99 inter-arrival gap of more than 16 ms for 125 Hz motion;
  - a one-way p99 of more than 25 ms, estimated as RTT/2 plus the p99 one-way delay variation (`LinkDiagnostics.one_way_variation_ms`, §4.4), which needs no clock sync;
  - a degradation of more than 2× in either while vnet bulk traffic runs.

  quinn sends DATAGRAM frames before STREAM frames, and the 4 MiB datagram buffers (`C:muster-net/src/tls.rs:331-332`) bound the queue.

### 4.6 Heartbeat, liveness, reconnect and re-sync

QUIC alone detects a dead peer late: keepalive is 5 s and the idle timeout is 15 s (`tls.rs:326-330`). The desk therefore runs its own liveness:

| Condition | Interval / deadline | Action |
|---|---|---|
| A stream is admitted on the link | `Heartbeat` every **250 ms** each way on control | — |
| The source is entering on the link | every **250 ms** from the source; the target keeps **1 s** until it admits | — |
| Otherwise | every **1 s** | — |
| Target receives no `Heartbeat` or `InputBatch` carrying the admitted generation for **1 s** | — | end the admission whether or not anything is held: `release_all`, `Revoke{SILENCE}`, generation +1 (matches R120's 1 s and R83's 1 s watchdog; §5.7 uses the same rule). Link heartbeats with another generation never keep an admission alive |
| Target receives a `Heartbeat` whose `generation` is not the admitted one | — | end that admission at once as a `Leave`: `release_all`, generation +1 |
| Source hears nothing for **1 s** while Sending or Pointing | — | return Home (R113); local control restored |
| Either side hears nothing for **3 s** | — | close the link and reopen with backoff 1/2/4/8 s |
| `Enter` unanswered for **2 × the link's RTT, at least 300 ms and at most 1 s** (ADR 0449) | — | treated as `Refuse`; the cursor slides along the edge. The RTT term keeps relay paths (allowed by §5.5 check 2) from timing out on every crossing; the cap keeps a timed-out `Enter` shorter than the silence rules even on a slow path. The source's 1 s silence rule does not apply while Entering: before its `Admit` the target heartbeats only every second, so the gap since the source last heard it passes 1 s for a moment each second. At the deadline the `Enter` counts as a lost link (a wall until the target's `Status`, step 5) if the link has been silent for 1 s by then, otherwise as a refusal (a 2 s hold) |
| Source receives an `Admit` whose `request` is not its current pending `Enter` (late, or for an older request) | — | send `ReleaseAll{gen}` and then `Leave{gen}` on control at once, so the target's seat frees within one RTT |

Per-link round-trip time (RTT) comes from `Heartbeat.echo` (ADR 0449): **RTT = now − sent(echo) − echo_held_us**, the last sample, unsmoothed. Each side echoes the peer's latest `seq` in its next periodic heartbeat, so without the hold a sample would add up to a whole peer interval (250 ms or 1 s). A sample whose hold is longer than the round trip is dropped. A peer older than ADR 0449 sends no `echo_held_us`: its round trip is not measured (`rtt_us` 0), and its unadjusted sample only sets the `Enter` timeout, as it did before. A link's first heartbeat leaves at the next tick after link-up, so its RTT is known about a second after link-up. The path kind (direct or relay) comes from `Node::peers()` (`PeerInfo.path`; `C:muster-net/src/node.rs:91-103, 546`). quinn's own `PeerInfo.rtt` is per connection and mixes every PeerLink service; it misses the desk engine's own queueing and is not used.

**Reconnect and connection replacement.** A replaced connection closes every stream on it (`node.rs:783`, `close(.., b"replaced")`). Recovery:
1. **Target.** A control stream that ends is treated as `Leave`. The target releases everything injected for that source and bumps the generation.
2. **Source.** If it was Entering, Sending or Pointing, it returns Home and marks the peer `reconnecting`.
3. **Slot replacement.** Each Mac keeps one inbound slot per peer, keyed by `link_nonce`. A `Hello{CONTROL}` with a new nonce ends the old slot's admissions first, so a frame from a superseded link can never act after its successor starts.
   - This is why the design does not need `Node::is_current`, which is `pub(crate)` at `node.rs:395`.
   - If device step A12 shows a stale frame acting, `is_current` is made `pub` in a separate change.
4. **Exchange state.** Both sides send `Hello`. Each side then sends its own `Inventory` unconditionally (≤ 16 panels, so it is cheap), and again on every display change. The `Hello` stamp comparison is for `DeskDoc` only: a side whose layout or run stamp is older receives the `DeskDoc`. The target sends `Status`. **No admission survives a link.**
   - **Inventory order.** A receiver replaces its cached entry for device D with the most recent `Inventory` that D itself sent on the current control link. The control stream is ordered and slot replacement fences older links, so the receiver never compares that `rev` against a cached or persisted value from an earlier link. `Inventory.rev` is a counter persisted by its owner in kv `desk.inventory_rev` (§9) and is used only to drop duplicates within a link and for diagnostics.
5. **Resume.** If the stream was on that target before the drop and the person is still pushing into the target's tile, the source sends a new `Enter`. Its new generation fences everything from before. This is a Muster rule with its own test, `desk_service::resume_only_previous_target_after_reconnect` (§11, S8), not a Flowbar port.

### 4.7 Bounded queues

| Queue | Bound | On overflow |
|---|---|---|
| Adapter ring → engine | shim ring (R99) | the shim's overflow escape (R10 item c) returns local control; the engine counts an interruption |
| Source outbound input, per link | 256 events or 256 KiB (R32) | coalesce motion. If a discrete event cannot be queued: `ReleaseAll` on control, go Home, reason "peer cannot keep up". |
| Control outbound, per link | 64 frames. `Status`, `Inventory`, `DeskDoc` and `Heartbeat` are latest-wins slots. At most one pending `ReleaseAll` per stream. | if blocked for more than 1 s, close the link |
| Target inbound input, per stream | 256 events (R32) | drop motion first. Releases are always admitted. A down that cannot be queued resets the stream. |
| Target token buckets | motion 500/s, scroll 250/s, downs 100/s, locks 10/s (R31) | drop and count; releases are never limited |
| `Enter` per peer | 20/s | `Refuse{RATE_LIMITED}` |
| `Invite` per peer | from candidates only (§4.1); 1/min; pending for 24 h; one pending per peer, a newer one replaces it. There is no global cap below the roster's candidate count, so no peer can crowd out another's invite | drop |
| `LockRequest` per peer | 1 per 5 s | drop |
| Clipboard per pair and direction | 1 in flight plus 1 pending (newest replaces) | — |
| `Inventory` / `DeskDoc` application | at most every 100 ms per peer, latest wins | — |
| Protocol errors | 8 per link | close the link and log the peer's short id |

### 4.8 Sender identity

- **Identity.** The source of every frame is the `peer: DeviceId` that muster-net passes to `ServiceHandler::handle` (`C:muster-net/src/node.rs:81-88`). That value is authenticated by the PeerLink TLS identity and by roster membership.
- **Payloads.** No payload carries a device identity that is trusted. `Tile.device` in a `DeskDoc` names layout content, not the sender; see the inventory authority rule in §5.10.
- **Stamps.** `LayoutStamp.author` and `RunStamp.author` are an unauthenticated LWW tie-break that must be exactly a DeviceId's length. They are never shown as who did something: a run stop is attributed to the connection peer that delivered it (§5.9). Signing stamps with the author's device key is a possible later hardening, not v1 (§14 item 21).
- **Attribution.** Invites, lock requests and clipboard transfers are attributed to the connection's peer (R14 note).

### 4.9 Carriers: PeerLink or a desk lane (ADR 0452)

- **Lanes.** A desk lane is a QUIC connection to one member on a socket bound to one interface, beside PeerLink (`muster_net::lane`). It carries `desk.v1` only; the relay never carries one. A pair without Thunderbolt and without an explicit binding opens none and behaves exactly as above.
- **Binding.** `DeskPolicy.interface` (`muster desk options --interface`) is per Mac: `auto` (default), `thunderbolt`, `wifi`, `ethernet`, `peerlink` (alias `vnet`) or a BSD name. An explicit binding at either end makes the pair strict: its desk runs only over a lane. Under `auto` a pair prefers a Thunderbolt lane while one is up, and learns it, strict for the rest of the musterd run on both Macs, when a desk control link completes its `Hello` over it. An `--interface` write or a musterd restart on either Mac forgets; so does the peer, while PeerLink is up, when one Mac stops its desk or removes the other from it (its lane offer then says `peerlink`).
- **Carrier per link.** Each link runs on PeerLink or on one lane, and its input and clip streams open on the same one; the target resets a stream on another carrier. A strict pair's control link over PeerLink is refused with `Refuse{INTERFACE_DOWN}`, and a strict pair whose lane is down is not dialed.
- **Lane down.** Its links close: the source comes home with `INTERFACE_DOWN` (history `INTERRUPTION`) and recalls its capture, the target releases what it injected, and neither counts toward R87. Nothing moves to another path; the peer reads unavailable with `INTERFACE_DOWN` until the lane returns, and the pair links at once when it does.
- **Moving onto a lane.** A Mac's own link over PeerLink moves onto the pair's Thunderbolt lane once neither its crossing nor a visit from that peer is on it.
- **Status.** `DeskPeerStatus.lane` (binding, learned, state, interface, the peer's binding and interface, lane RTT, `required`: the pair's, an explicit binding at either end or a learned mark), `DeskLinkDiagnostics.carrier` and `DeskStatus.interfaces` (as the lane driver last read them; status never reads the system).

---

## 5. Desk model and arbitration

### 5.1 Membership from the roster

**Candidates.** A candidate on Mac X is an active roster member that meets all of these:
- `kind == Desktop` and not controlled-only (ADR 0404);
- not X itself;
- `platform == "macos"`;
- `desk.v1` is in its `services`.

The desk gate at `Hello` (§4.1) applies this predicate to every desk.v1 peer. `kind` comes from the admin-signed roster and is the security check; `platform` is self-reported and only filters for compatibility.

**Entries.** X's owner adds candidates one by one (D5). Adding Y stores X's `DeskGrant` for Y (§6), shared (ADR 0455). That **entry** is X's half of the pair. A **pair** exists when both X and Y hold entries for each other.

**The desk.** The desk seen from X is the connected component of the pair graph that contains X.
- The layout (`DeskDoc`) is replicated within the component.
- Crossing from X into Mac T always needs T's own grant for X, and X's own entry for T must share (ADR 0455): a Mac X does not share with is a wall for X. A tile whose owner shares but does not share with X is a wall for X: X sends it no `Enter` (capture wall (e), from its `Status`), and the member row says so. A tile whose owner's sharing is off is crossed like an offline one (§5.8). An `Enter` that races a revoked grant is refused `NOT_GRANTED`, and one from a Mac without an entry `NOT_MEMBER`.

**Membership is not replicated.** Each Mac's entries are local policy. When a member leaves the roster, `enforce_membership` closes its links (`C:muster-net/src/node.rs:1261`), and its entry is void (§6.1).

### 5.2 Who arbitrates: per-target admission

Each Mac admits visitors to its own seat. This is Flowbar's invariant ("a destination is exclusive", `F:Universal/DeskStreams.swift`), with the destination itself as arbiter. Compared with an elected coordinator:
- **Fewer parties see input.** Only the source and the target see a keystroke.
- **No misrouting.** No third Mac can route anyone's input.
- **No failover.** No successor or primary probe is needed: a missing Mac is an offline tile.
- **One hop per event.**
- **The cost** is one RTT per crossing, during which the cursor holds at the edge. `Status.occupancy` lets sources treat known-busy seats as walls, so a stale view costs one refused `Enter`.

### 5.3 Counters

| Counter | Minted by | Scope | Purpose |
|---|---|---|---|
| `run.epoch` (UUID, R14 `epoch`) | the Mac that writes `run.active = true` | desk-wide (`DeskDoc.run`) | events and `Enter`s from another activation are refused (`STALE_EPOCH`) |
| layout stamp `(lamport, author)` | the author of a `DeskDoc` revision | desk-wide LWW | `Enter` pins it; a mismatch gives `STALE_GEOMETRY` |
| `link_nonce` | the source, per link | link | replaces superseded links (§4.6) |
| `generation` (u64) | the **target**, monotonic per musterd run | seat | bumped on every admit, revoke, leave, release-all and silence. Every event carries it (R28 item 2). Only a new `Enter` can create one. |
| `sequence` (u64) | the source | stream (one admission) | strictly increasing. `Held` and `ReleaseAll` share the counter (R28 item 2). Restarts at 1 for each `generation`. |
| `request` (u64) | the source | — | matches `Admit` or `Refuse` to `Enter`. An `Admit` for anything but the pending `Enter` is answered with `ReleaseAll` + `Leave` (§4.6) |
| monitors request id (u64) | the requester's musterd, random per request | — | correlation only: `DeskDimResult.id`, outcome reporting and `origin.request` (§7.5, §7.8). The target never compares ids, across requesters or across restarts, and applies requests in arrival order |
| `Inventory.rev` (u64) | the owner, persisted in kv `desk.inventory_rev` | link | drops duplicates within a link; diagnostics. Never compared across links (§4.6) |

### 5.4 State machines (`muster-desk::source`, `::target`)

Source (one per Mac, for its own keyboard and pointer; R8 item 1 modes):

```
Home ──claiming exit into tile of T (T not known busy/unavailable)──▶ Entering(T, request)
Entering ──Admit(gen, full)──▶ Sending(T, gen)
Entering ──Admit(gen, pointer_only)──▶ Pointing(T, gen)
Entering ──Refuse / Enter timeout (§4.6)──▶ Home (clamped; slide along the edge)
any state ──Admit(request ≠ pending Enter)──▶ ReleaseAll+Leave(that gen); state unchanged
Sending/Pointing ──position leaves T into U──▶ ReleaseAll+Leave(T); Entering(U)
Sending/Pointing ──position returns to own tiles──▶ ReleaseAll+Leave(T); Home (R113)
Sending/Pointing ──Revoke / 1 s silence / link end / chord / own unavailability / pause──▶ Home
```

- **Claiming.** Only a claiming event can start an `Enter`: non-zero motion, a button down, a scroll, or a non-repeat key down. Ups, repeats, flags changes and stale generations never claim (R8 item 3; Flowbar `canClaim`).
- **No crossing with a button held** (R111). Secure Input makes the edges solid (R133). So does Remote viewer capture on this Mac (R146).
- **Pointing.** Only motion crosses. Keys typed while pointing are suppressed at the source and dropped (R92).
- **Crash recovery.** Every exit sends `ReleaseAll` first (R96). The source also keeps forwarded-down bookkeeping (R97).

Target (one per Mac). The occupant is one of:
- `Free`;
- `LocalActive{last, held}`;
- `Remote{source, generation, link_nonce, held, pointer_only, last_frame}`.

### 5.5 Admission (checked in order; the first failure answers `Refuse{reason}`)

1. **Link.** The link is current for the peer (§4.6) and the peer is a candidate (§4.1, §5.1) with an entry here. Otherwise `NOT_MEMBER`.
2. **Carrier and path.** A pair bound to a lane (§4.9) admits only over the lane, else `INTERFACE_DOWN`. Over PeerLink the path is direct, or this Mac's `allow_relay` is on; otherwise `RELAY_PATH`. A lane is never relayed.
3. **Stamps.** `epoch` equals the local `run.epoch`, else `STALE_EPOCH`. The layout stamp matches, else `STALE_GEOMETRY`.
4. **Grant.** `authorize(peer, Desk(Input))`, or `Desk(PointerPlacement)` when locked, on a fresh `TargetState`. Otherwise `NOT_GRANTED`.
5. **Availability** (§5.8). `AVAILABLE`; or `POINTER_ONLY` with `pointer_only` requested and `accepts_placement`. Otherwise the first suspension reason.
6. **Occupancy.**
   - `Remote{source == this peer}` → the new `Enter` is an implicit `Leave` of the old admission: `release_all`, bump the generation, then evaluate the new `Enter` normally. This frees a seat whose `Admit` the source never saw.
   - `Remote{other source}` → `BUSY`. A visitor keeps the seat until it leaves; Flowbar test 24 requires this.
   - `LocalActive` with activity in the last **1.5 s**, or anything held → `BUSY`.
   - A `RemoteHost` occupant in `desktop_occupancy` (`C:musterd/src/lib.rs:266`; the Remote desktop host is controlling this Mac) → `REMOTE_CONTROLLED`. The test is on the occupant kind, not on `occupied()`, so the desk's own marker never reads as Remote control.
7. **Point.** The converted local point lies inside a live panel. Otherwise `STALE_GEOMETRY`.

On success the target:
- bumps `generation`;
- sets `occupant = Remote{…}`;
- marks a **desk occupant** of kind `Desk{source}` in `desktop_occupancy`, so that a Remote host session can start under a visitor only through Remote's REPLACE path, which revokes the visitor first (below);
- sends `Admit`;
- publishes `Status{REMOTE}` on its other links.

**Remote may replace a desk visitor; a desk visitor never replaces Remote** (owner decision 10; S10).
- `Occupant` in `C:musterd/src/desktop_session/occupancy.rs` gains a kind: `RemoteHost` or `Desk{source}`. Each admission marks a new `Desk` occupant (a new occupancy generation).
- **Remote over a visitor uses Remote's existing REPLACE path** (`C:musterd/src/desktop_session/host.rs`): `reserve(None)` fails, `host.rs` sends `BUSY` naming the occupant's peer (the source Mac), the viewer shows its existing takeover prompt for up to 90 s, and only `REPLACE` goes on. There is no new viewer reply.
- **The visitor is revoked first.** `reserve(Some(&observed))` replaces only the observed `Desk` occupant; if the admission changed during the prompt, the viewer gets `CHANGED`, as today. Replacing it cancels the `Desk` occupant's `stop` token, and the desk actor on T then, in order: runs `release_all` for the visitor's stream, bumps the generation, sends `Revoke{REMOTE_CONTROLLED}`, sets `occupant = Free`, and acknowledges the release to `host.rs`.
- **Remote binds only after the acknowledgement.** `host.rs` waits for it before `desktop_slot.acquire()` and the engine bind, so desk injection and the Remote engine never overlap on T. The wait is bounded (2 s). If it expires, the takeover fails closed: the desk ends the admission anyway (the visitor's streams are dropped and the shim's local restore releases anything still held, R84), the Remote engine does not bind, and the viewer gets the existing "still closing" error and may retry.
- **A desk visitor never replaces Remote.** From the moment `reserve` installs the `RemoteHost` occupant, including the wait above, admission check 6 answers `REMOTE_CONTROLLED`; the desk has no REPLACE path.
- Effect: the owner's phone can take a Mac from a parked visitor after confirming Remote's prompt. The person at the target can still end a visit with their own mouse (§5.6 rule 1), Take Back (rule 7) or the chord.

**Updates while sharing (S9, extending ADR 0417's deferral set).** `Daemon::update_deferral` returns its own desk reason ("keyboard and mouse are being shared with <Mac>") while this Mac's source is Sending or Pointing, or its target has a `Desk` occupant whose input was seen in the last 5 min or that holds anything. A pointer parked on another Mac for longer than that no longer holds an update. The reason is distinct from the Remote desktop one because the occupant kind is.

### 5.6 Takeover rules

1. **Own hardware wins when this Mac is Home** (test 26).
   - On T, a claiming hardware event while `occupant = Remote{S}` and T's own source is **Home** causes the following, immediately:
     - release everything injected for S;
     - bump the generation;
     - send `Revoke{LOCAL_INPUT}`;
     - set `occupant = LocalActive`.
   - Hardware classification is the shim's origin rule (R48), so injected input never takes a Mac back.
   - So moving T's own mouse takes T back only while T is Home. While T is Sending, rule 2 applies (R145).
2. **Sending while receiving (R145, test 27 kept).**
   - While T's own source is Sending to U, T's hardware drives T's stream and does **not** revoke the visitor on T.
   - T's own stream cannot enter T's tiles while the visitor reserves them: the edge is a wall, with reason `BUSY`.
3. **The chord is always local and always wins.** A chord on T (R88–R90) does all of the following:
   - ends T's outgoing stream;
   - revokes any visitor on T with `CHORD`;
   - returns the cursor home;
   - writes `run.active = false` with `reason = CHORD` (§5.9);
   - restores the desk-wide dim that T requested, if it is still in effect (§7.5).

   The one release chord is ⌃⌥⇧X, Muster Remote's release chord (ADR 0349; owner decision 11, OPEN-6 resolved). ⌃⌥⌘Esc is not a release chord.
4. **A remote occupant reserves the seat.** It keeps T until it leaves, falls silent, is revoked, or rule 1 or 3 fires. A second remote `Enter` gets `BUSY` (test 24).
5. **Idle local yields.** A local occupant yields after 1.5 s idle with nothing held. Held keys block takeover, and releases never claim (test 25).
6. **Held state never transfers** between occupants. It is released at T (R96).
7. **Take Back.** The person at T can press Take Back in T's panel (`DeskRequest.release`, LocalOnly). T releases the visitor's input, bumps the generation and sends `Revoke{RELEASED}`. Sharing stays on.

### 5.7 Held-key release: every path

The target calls `release_all` for a stream on each of these:
- `Leave`, `ReleaseAll` or `Revoke`;
- a link end or slot replacement;
- 1 s with no `Heartbeat` or input carrying the admitted generation, whether or not anything is held (R120; the same rule as §4.6);
- a grant change (§6.7);
- a lock, Locked Use inhibit or cover transition;
- sleep or screens asleep. On will-sleep the target's `release_all` is a registered will-sleep hook: `session_signals` acknowledges `kIOMessageSystemWillSleep` only after it returns, bounded to about 1 s (S7, S9);
- a display change that removes the stream's panel (R73);
- the local pause or the chord;
- adapter failure or restart (R143);
- the orderly musterd exit through `muster_input_destroy` (R144).

Independent layers back this up:
- **Source bookkeeping** (R97).
- **Target engine tracking** per stream (R97).
- **Shim bitmaps and watchdog** (R10 items b and f; R84 restores within 1.1 s of an engine stall).
- **The crash-recovery file** of injected modifiers and buttons, `desk.held` in musterd's state directory. It is rewritten without fsync on change, and repaired with a synthetic key-up on the next adapter start (R144).

### 5.8 Availability and signals

Suspensions form a Rust set in `muster-desk`, fed by `musterd`:

| Suspension | Signal source | Target effect | Source effect |
|---|---|---|---|
| `Locked` | `session_signals`' ~250 ms poll of `lock::session_state()` (`C:muster-platform/src/macos/lock.rs:124`); an optional `com.apple.screenIsLocked` hint (§3) | **pointer-only** when it is the only suspension (R92) | pointer-only source via a listen-only tap (R93) |
| `Asleep`, `ScreensAsleep`, `NotOnConsole`, `NoDisplays` | `session_signals` (IOKit will-sleep and did-wake; `CGDisplayIsAsleep`; the on-console edge of `lock::session_state()` and `kCGNotifyGUIConsoleSessionChanged`) and an empty `muster_input_displays` list | unavailable; not a destination (R91) | Home |
| `Covered` | `Daemon::covered()` (`C:musterd/src/lib.rs:1130-1132`) | **unavailable**, not even placement | Home |
| `LockedUse` | the inhibit fence, acknowledged before any console action (R94; `C:musterd/src/locked_use/mod.rs:134-147`) | unavailable | Home; pointer-only at most |
| `Blackout` | `musterd` blackout active (`lib.rs:271`) | unavailable | Home |
| `RemoteControlled` | `desktop_occupancy` holds a `RemoteHost` occupant | `REMOTE_CONTROLLED` | — |
| `RemoteViewerCapture` | the Remote viewer on this Mac reports capture (R146) through the held `DeskRequest.remote_capture` call: set while the call is open, cleared on `events.cancelled()` (capture end, app quit, crash, force-quit or socket loss), the `DesktopUpdateLease` pattern (`handler.rs:1414-1423`) | — | edges solid |
| `SecureInput` | the shim's `secure_input` poll (R133) | — | edges solid; Home. This reverses Flowbar commit `b6b9af0` ("Stop pausing sharing for macOS Secure Input"), as the owner decided (decision 9) |
| `Preparing` / `AdapterDown` | adapter readiness within 5 s or failure (R143) | unavailable | Home |
| `Paused` / `Stopped` | §5.9 | unavailable; the tile is traversable like an offline one | Home |

- **Re-checks.** Every change re-checks the occupant at once and publishes `Status` on every link.
- **Display changes.** A change in usable displays pauses while preserving intent (R73) and republishes `Inventory`.
- **Activity on the target.** Injected input keeps the target awake and counts as user activity (R95, R147).

### 5.9 Run state: enabled, run, pause, interrupt, resume

- **`DeskPolicy.enabled`.** "Share keyboard and mouse on this Mac". It is local and persisted, and only this Mac's owner changes it (ADR 0450):
  - **On by default.** The stored choice is `sharing`, absent until the owner chooses, and an absent choice reads on. Sharing on admits nobody: a Mac still has to be added here, with its own rights (§4.1). `DeskPolicy.enabled_by_default` (wire field 7) says the owner never chose.
  - **An explicit off** is stored as `"sharing": false` and survives restarts, upgrades and reinstalls of the build. Either choice clears a stop that came by itself.
  - **The old key.** Builds before ADR 0450 wrote `"enabled"` on every save. It is read once: an off with at least one entry stays the owner's off; an off with no entry, an on, and no desk key at all (v1.6.0, v1.6.1) read as never chosen; a stored stop stays sticky. At start musterd logs what it read and stores the policy in the new form.
  - **Flowbar's hold.** While the owner never chose, Flowbar's Universal Control holds sharing off for as long as it is connected (ADR 0429, ADR 0450): nothing is written, `enabled` reads false with `stopped_reason` "flowbar", and sharing is on again by itself once it is disconnected. After the owner chose on, the Flowbar stop is sticky.
- **The run register.** `DeskDoc.run{stamp, active, epoch, reason}` is a replicated LWW register with no authority. In v1 it has two writers: the release chord (`active = false, reason = CHORD`, R90) and Resume after such a stop (`active = true`, new epoch, `DeskRequest.resume`). Resume is offered on every member whose `enabled` is on.
  - It is accepted only in a `DeskDoc` from a connection peer that is a candidate with an entry here (§4.1). Stamps are bounded (§5.10).
  - It cannot widen anything: a Mac takes part only while `enabled && run.active`.
  - **Attribution.** `RunStamp.author` is an unauthenticated tie-break (§4.8). The "stopped by" Mac that every member shows (`DeskStatus.doc`, menu-bar-ui §4.2) is the connection peer that delivered the stop to this Mac, labelled "via <Mac>" when that peer is not the stamp's author.
  - **Owner recovery.** Resume on any Mac whose switch is on writes `active = true` with a stamp above the highest lamport it has seen, so no stale or hostile stamp can wedge the register below the ceiling (§5.10).
  - Setting `active = true` mints a new `epoch`. This is the R14 activation, and every older stream dies with `STALE_EPOCH`.
- **Pause.** The panel's switch is this Mac's `enabled` (menu-bar-ui §4.2). Turning it off revokes this Mac's visitors with `PAUSED`, returns this Mac's own pointer home, makes its tiles traversable for others, **and stops clipboard sharing in both directions**: the pasteboard helper stops, transfers in flight are aborted and partial assemblies are dropped (§6.3). It writes nothing to the run register. v1 has no desk-wide Pause or Start control (owner decision 12, §14 item 8). Links stay open.
- **The chord.** It writes `active = false, reason = CHORD`. There is no automatic resume (R90). Like Pause, `run.active = false` (from the chord or a received `DeskDoc`) and the sticky interruption stop also stop the clipboard on every member (§6.3). Every other member shows which Mac stopped the desk, and offers Resume (menu-bar-ui §3.6 `DESK_ENDED`).
- **Interruption.** This covers a tap disabled by macOS (R86), a watchdog expiry, the overflow escape, and adapter readiness lost then regained. Each is a **local** suspension that preserves intent and resumes automatically when the adapter is ready again (R87).
- **Interruption limit.** Three interruptions in 60 s set `stopped_reason = "interrupted"`, so `enabled` reads false. That is a sticky local stop that the owner clears (R87), whether the owner chose on or sharing was on by default.
- **Unrecoverable adapter failure** (permission revoked). `enabled` stays on, availability becomes `ADAPTER_DOWN`, and the panel shows the permission row.
- **Restart and wake.** musterd restores `enabled` and the last `DeskDoc` from the store. Flowbar's relaunch retry loop is not needed, because musterd starts at login (ADR 0227). Wake follows the signals, and links reopen.
- **Resume after a drop.** A source returns to a target after reconnect only if it was on that target before the drop (§4.6 step 5; a Muster rule, tested by `desk_service::resume_only_previous_target_after_reconnect`).
- **Suspension and recovery (Flowbar test 18).** A lock or sleep suspends the desk and the unlock or wake resumes it with the same layout and a new admission, duplicate suspension signals keep the intent, a Pause during a suspension stays off after recovery, and a display loss and return resumes without a reconnect (§11 UC 18). Two locked Macs have no destination for each other: a locked source is pointer-only and a locked target only accepts placement, so neither can drive the other (accepted by the owner, decision 12).

### 5.10 Shared layout without an arbiter

**Inventory authority.**
- Each Mac publishes `Inventory{rev, panels}` for its own displays only.
- A `DeskDoc` from connection peer P is accepted only if all of these hold:
  - P is a candidate with an entry here (§4.1);
  - both stamps have `lamport < 2^62` and an `author` of exactly DeviceId length; otherwise the frame is a protocol error and is dropped. Local stamps are computed with `checked_add`, and a Mac never writes at the ceiling;
  - it validates (`geometry::validate`: finite values, no overlap, sizes in range);
  - every tile of a **connected** device matches the `Inventory` that device itself sent on the current link (§4.6). Until that arrives, the device counts as not yet synced, and the persisted `desk.inventory.<device>` cache is used only for disconnected members' tiles.
- Tiles of non-members are dropped from the effective topology.
- **The applied layer.** `DeskDoc.applied` remembers every tile at the moment of an Apply, with its native `local` frame, including displays that later go away. Only `apply_layout` replaces it, and only for the devices in the applied layout (as `F:Universal/UniversalController.swift:587-594` does). Automatic re-arranges copy it unchanged. It is exempt from the inventory and overlap checks, but keeps the bounds, the ≤ 64 cap and the member filter, so it cannot change another Mac's live tiles or any right.

**Convergence.**
- A Mac whose live inventory is misrepresented in the winning doc re-runs `arrange(peers, remembered: [doc.applied, doc.tiles])`, with `applied` first as in Flowbar, then publishes `lamport + 1`. A display unplugged and plugged back in therefore returns to where the person put it.
- When that doc is a newer layout this Mac refused (decision 9 of ADR 0425), the layout it holds follows as a source: `[doc.applied, doc.tiles, held.applied, held.tiles]`, so an arrangement of Macs that a newer layout of one Mac alone left out is kept (ADR 0451).
- A source that places fewer than two Macs is left out: a layout one Mac wrote alone says nothing about where the others go. Two Macs that meet with layouts of their own are therefore both new to the arranger: the lower `DeviceId` keeps its native coordinates and the other joins it with Flowbar's join, the same on both Macs whichever solo layout was newer. This automatic placement is only a starting point; nothing in it is preferred, and `place` (below) changes it (ADR 0451).
- The arranger is deterministic and idempotent (arranger test 8), so concurrent rewrites converge.
- An arrangement edit is a new revision by the editing Mac. A conflict refreshes the editor's draft.

**Placement (ADR 0451).**
- `muster desk place <mac> --right-of|--left-of|--above|--below <mac>` (`DeskRequest.place`) puts one Mac beside another in one step, run on any member. Either Mac can go on any side; it is the one arrangement action, and `muster desk layout --apply FILE [--force]` stays for any other layout.
- Each Mac's anchor is its only built-in display (`Inventory` `built_in`), else its display at native (0,0) (its main display), else its first display by (y, x). A peer that does not report `built_in` falls back to its main display.
- The moved Mac keeps its own arrangement and is translated so that its anchor touches the other Mac's anchor on that side: right and left align the tops, above and below align the left edges. Every other Mac keeps its frame. If a moved display would overlap a fixed one, the moved Mac slides away from the other along that axis by the smallest distance that clears it, and the slide is logged.
- The result is an Apply (`Replica::apply_layout`): it is validated, must leave every display reachable, records the applied layer for every Mac in it, and is written one lamport above everything seen. Later hotplugs, scale and arrangement changes keep it through the applied layer, as for any Apply.
- A Mac that had not yet seen the placement may re-arrange the layout before it at the same moment; that layout has the placement's lamport and wins on the author alone. For 2 s after a placement the Mac that wrote it checks every layout it adopts. One that undoes the placement is placed over again, once, and logged, only if it is such a re-arrange: no newer than the placement, with the applied layer held before it (a re-arrange copies its base's applied layer; an Apply or a placement writes its own). A layout written above the placement, or another Mac's Apply or placement at the same time, stands by last-writer-wins, so the guard never undoes the owner's command on another Mac. A local Apply ends the watch.
- Known limit: a member removed and added again is arranged from scratch (its pair layout no longer places it), so the automatic placement comes back. Run `place` again.

**Status after a new revision (ADR 0451).** When this Mac's layout revision changes (adopted, re-arranged, applied or placed), the next tick sends `Status` again on every inbound link, even unchanged. That `Status` may leave before an `Enter` under the older revision arrives, so a `Refuse{STALE_GEOMETRY}` for an older revision also makes the next tick send `Status` again on that link, after the `Refuse`. A source refused with `STALE_GEOMETRY` holds that Mac off for 2 s unless a `Status` from it arrives first, so a crossing right after an Apply or a placement waits about one tick and one round trip instead of the whole hold. (The source's own new revision also lifts the hold, when it adopts the layout first.)

**Edits during a stream.** An admitted stream keeps the layout revision it was admitted under. The target converts that stream's points with the tiles pinned at `Enter`, and the source computes exits from T with the same revision. A newer revision applies from the next `Enter`, so the pointer never jumps when someone applies an arrangement (menu-bar-ui §4.6). The pinned copy is bounded by the `DeskDoc` limits (≤ 64 tiles) and dropped when the admission ends.

**Trust.** A member can publish a misleading arrangement. It cannot add or resize another Mac's panels, and the layout never authorizes anything.

### 5.11 Lock together

- **Source selection (ADR 0498).** Each Mac chooses Off, This Mac as the source, or one shared Mac to follow. The selection stores the device ID in local policy. Pick This Mac on the source and its name on each follower. The legacy enable bit alone grants no authority. Removing a peer or withdrawing its share clears the selection.
- **Sending.** A follower offers a random single-use token only on the selected source's authenticated control link with LOCK support, a direct path and current input authorization. A publishing Mac echoes that token as the lock request ID after a manual lock, subject to these checks:
  - `min(HID idle, time since last injected event) < 30 s` (R147);
  - X is not sleeping;
  - it is not within ±5 s of a power change;
  - the lock is **not Muster-issued**.

  **Deferred evaluation (`LOCK_SHARE_DELAY = 1 s`, as Flowbar).** On the lock signal X records the lock time and the idle value at that instant, then waits 1 s before it evaluates the conditions above, using the sleeping state and the latest power change as they stand then. A will-sleep within the delay therefore counts against the lock, so closing a lid never locks the other Macs. A will-sleep seen during the wait cancels the share early, and a newer lock replaces a pending wait.
- **Receiving.** Y locks only if all of these hold:
  - Y follows X and the request consumes the current nonzero token for this inbound direct link;
  - the console is available and no lock was accepted in the last five seconds;
  - `authorize(X, Desk(Input))` holds on Y;
  - Y is not already locked;
  - Y is not under a cover or Locked Use.

  Y records a `SelfLock{cause: Desk}` and then calls `muster_console_lock`.
- **Self-lock ledger.** musterd records `SelfLock{cause, at}` immediately before every lock it issues. The hook sits in musterd, because `muster-platform` cannot reach the ledger: the Locked Use relock call sites in `C:musterd/src/locked_use/actor.rs:113, 582, 627` (`os.lock()`, i.e. `LockedUseOs::lock`, `C:muster-platform/src/macos/locked_use.rs:56`), the `g.lock()` calls beside them (`ConsoleGuard::lock`, which tells the watchdog to relock), the desk-requested lock, and any future cause. `lock_now()` (`:386-388`) stays the debug and desk-lock primitive. The watchdog's own relocks in `muster-panel` (every 200 ms while stopping) cannot be preceded by a record; the second and third rules below cover them. A lock observed in any of these cases is never shared:
  - within 10 s of a `SelfLock`;
  - while `LockedUse` holds the console;
  - within 5 s after a lease ends.

  This stops a Locked Use relock from locking the whole desk (test 30).

---

## 6. Authorization

> **ADR 0455 (2026-12-11).** One switch per Mac and one right per added Mac:
> "Share with other Macs" governs keyboard and mouse, the clipboard and
> displays, and each entry has one `share` right, on when the Mac is added
> or allowed. `send_clipboard` is gone. A Mac whose entry does not share is
> refused everything both ways: it cannot come here, this Mac does not move
> onto it, and no clip goes to or from it. The text below is updated to
> match.

### 6.1 Grant shape (`C:muster-core/src/policy.rs`)

```rust
pub enum DeskRight { Input, PointerPlacement, Clipboard, Displays }
pub enum Permission { /* existing variants, :22-53 */ Desk(DeskRight) }

pub struct DeskPolicy {
    pub sharing: Option<bool>,      // "Share with other Macs" (ADR 0450, ADR 0455); None is on
    pub follow_desk_locks: bool,
    pub lock_source: Option<DeviceId>,
    pub allow_relay: bool,          // default false
    pub grants: BTreeMap<DeviceId, DeskGrant>,
    pub stopped_reason: Option<String>,
    pub interface: Option<String>,  // ADR 0452
    pub clipboard_notice: bool,     // ADR 0455: set once when older rights are read
}
pub struct DeskGrant {
    pub share: bool,                // "Share with {mac}": keyboard and mouse (pointer placement while locked), clipboard, displays
    pub pairing: DesktopPairing,    // :390-414, bound by musterd when stored
}
// Stored as {input, clipboard, displays, pairing}, all three equal to `share`,
// so the builds before ADR 0455 still parse it; read, `share` is `input`.
pub struct LocalPolicy { /* existing, :269-300 */ #[serde(default)] pub desk: DeskPolicy }
pub struct TargetState {               // :417-420
    pub locked: bool,
    pub covered: bool,                 // Daemon::covered() ∨ Locked Use active ∨ blackout active, filled at every construction site
    pub host: Option<DeviceId>,        // this Mac; None (the default) denies every Desk right, so authorize_port and muster-net are unchanged
}
```

Defaults when an entry is created:
- `share = true` (ADR 0455; before it, `input` on with `clipboard` and `displays` off);
- `allow_relay = false`;
- `follow_desk_locks = false`.

Displays are no longer a separate right (ADR 0455): from ADR 0433, every Mac this Mac shares with may change and dim this Mac's displays, under the same switch. Until ADR 0433 nothing asks for `Desk(Displays)`, and no text names displays.

### 6.2 Rules in `authorize` (`policy.rs:435-483`)

1. **No scope grants desk.** `Permission::Desk(_).granted(..)` (`:67`) returns `false`. No `Scope` variant is added, so the roster encoding does not change.
2. **A dedicated branch.** `ServiceGrants::for_permission` (`:212-221`) returns `None` for `Desk`. `authorize` handles `Desk(r)` before the generic scope check (`:464`):
   - deny if `target.host` is `None`, if `policy.desk.grants.get(subject)` is absent, or if `Some(grant.pairing) != DesktopPairing::current(state, host, *subject)`. `authorize` has no host id of its own, so it comes in through `TargetState.host`;
   - deny unless the subject is a `Desktop` member that is not controlled-only;
   - then apply the right, passing the looked-up grant into the desk arm (the private `allows` never looks a grant up without a subject).
   - There is no `all_devices` and no blanket rule (D5).
   - **Every musterd caller that can reach `Desk` sets `host: Some(daemon.device_id())`:** `handler.rs` `admit` (`:838`, which serves the monitors `Access::Need` ops), the `DeskLease` resolution at `Enter`, the clipboard receive check and the `LockRequest` receive check. Every other `TargetState` literal (`handler.rs:650, 692, 838-840` and the rest) also fills `covered`, so a desk arm never sees a stale `false`.
3. **`LocalPolicy::allows` gets a desk arm** (`:356-388`). Every arm first needs `grant.share && shares(held) && !covered` (ADR 0455). `run_active` is this Mac's `run.active` (§5.9):
   - `Input` → `run_active && !locked`;
   - `Clipboard` → `run_active && !locked`;
   - `PointerPlacement` → `run_active && locked`;
   - `Displays` → nothing more, for `list`, `watch`, `set_level` and `dim`; display control rides the monitors RPC, not the desk run. Locked handling is per operation (§7.5). **`restore` is exempt**: it has its own access path (§7.7), because a restore must still reach a covered target and must survive sharing turned off, Flowbar's hold or a revoked share.
4. **The `allow_locked_control` tail does not apply to desk.** The tail is `!target.locked || high_risk || Net || allow_locked_control` (`:382-386`). It must return before the tail for `Desk`, because Agent Halo's `allow_locked_control` must never let keys into a locked Mac.
5. **Leases.** musterd resolves a `DeskLease{peer, pairing, roster revision, policy generation, rights}` at `Enter`. It compares the lease per input batch, using the remote desktop pattern (`C:musterd/src/desktop_session/permissions.rs`). A stale lease revokes the visitor.

### 6.3 Rights per feature

| Feature | Right | Checked by | Locked target | Covered target |
|---|---|---|---|---|
| Keyboard and pointer into T | `Desk(Input)` on T for S | T at `Enter`, then per batch | becomes `PointerPlacement` | refused |
| Pointer placement into locked T | `Desk(PointerPlacement)` (from `share`) | T | allowed, warp only (R92) | refused |
| Clipboard X→Y | **both halves**. Sender X exports only while X's `enabled && run.active && !locked && !covered` and no stop reason, X shares with Y (`authorize(Y, Desk(Clipboard))` on X), Y's latest `Status.availability == AVAILABLE` (not PAUSED, STOPPED, LOCKED, COVERED, LOCKED_USE or BLACKOUT) with `rights_for_you.clipboard`, and X's link to Y is on a lane, over a direct PeerLink path, or Y's `rights_for_you.relay` is set (ADR 0455). Receiver Y checks `authorize(X, Desk(Clipboard))`, its own `run.active`, `ClipHeader.epoch == run.epoch` and the path (a lane, a direct PeerLink path, or Y's own `allow_relay`) at `ClipHeader`, before any chunk is buffered, and again at every chunk, and drops clips from a peer whose last `Status` is PAUSED or STOPPED. Pause, the chord, `run.active = false` and the interruption stop end the pasteboard helper, abort transfers in both directions and drop partial assemblies | sender and receiver | neither sends nor applies | neither |
| T's monitors: list, watch, set, dim | `Desk(Displays)` on T for the requester: T shares with it and T's switch is on (ADR 0455) | T's handler, `Access::Need` (§7.7) | remote `set_level` and `dim` refused (`REFUSED_LOCKED`); list and watch allowed | refused |
| T's monitors: restore | an active, non-controlled-only Desktop member whose entry on T shares under the current pairing (T's switch, cover and lock ignored) **or** the requester of the dim being undone | T's monitors dispatcher, `Access::DeskRestore` (§7.7) | DisplayServices and gamma restore at once; DDC deferred to the quiet window | deferred and persisted; completed after the cover drops (§7.4 step 3) |
| Lock together | `Desk(Input)` on the receiver plus its selected source and link token | receiver | — | refused |
| Relay path | T's `allow_relay`, on the PeerLink carrier only; a desk lane is never relayed (ADR 0452). It governs the clipboard as well as keyboard and mouse (ADR 0455) | T at `Enter`, at each clip header and chunk, and on path change; the sender reads T's `rights_for_you.relay` | — | — |
| One Mac not shared (ADR 0455) | T's entry for S has `share` off | T refuses every right to S; a crossing of T's onto S comes home within 250 ms with `GRANT_REVOKED`, and T's capture walls S; no clip either way | — | — |

### 6.4 Locked and covered targets

**A locked target is pointer-only.** This is enforced at four points:
1. The source sends motion only (`Pointing`).
2. The target admits only `PointerPlacement` and warps only (R92). A key, button or scroll on a pointer-only admission is a protocol violation, which revokes the visitor.
3. Before each batch, the target re-checks availability (R28 item 10).
4. The shim's last-moment gate refuses posts while the console is locked (R63, R10 item g).

**A cover makes the Mac unavailable.** `TargetState.covered` covers the privacy cover (ADR 0007), Locked Use (ADR 0223) and the blackout (ADR 0171). Any of them refuses every desk right. A monitor restore does not go through a desk right (§7.7): it is accepted and deferred until the cover drops.

**Locked Use fence.** Locked Use obtains the engine's inhibit acknowledgement within 2 s before any console action, or it fails closed (R94).

### 6.5 Invites never grant

1. On X, "Add Y" stores X's entry for Y and sends `Invite`.
2. Y keeps the invite as **pending** if the sender is a candidate (§4.1); no entry on Y is needed. The peer comes from the connection, it is rate-limited, one invite per peer is kept (a newer one replaces it), and it expires after 24 h.
3. Nothing is granted on Y until Y's owner approves in Y's panel or in Settings › Shared Macs.
4. Approving grants **the inviting Mac only**, shared, with no toggles (ADR 0455; D5: Macs are added one by one). Other Macs of X's component stay walls on Y until Y's owner adds them; Settings › Shared Macs lists them as candidates. There is no "Allow all".
5. Declining deletes the invite. Ignoring it changes nothing.

### 6.6 Writing grants

- **Only `DeskRequest` writes desk grants.** All of its operations are `LocalOnly` (§4.4), and musterd binds the pairing when it stores a grant.
- **`PolicySet` carries desk over.** `Daemon::set_policy` (`C:musterd/src/network.rs:885`) carries the stored `desk` field over unchanged, exactly as it carries over desktop grants (`:888-900`). Swift's whole-`Policy` `PolicySet` (`handler.rs:1903`) can therefore never drop or forge desk grants. The Access page shows desk entries read-only and links to Settings › Shared Macs.
- **Every desk write** persists `LocalPolicy`, bumps the desk lease generation (like `desktop_permissions.changed()`, `network.rs:961`) and fires `daemon.changed`.

### 6.7 Revocation

**Triggers:**
- a desk policy write;
- a roster change or a pairing change;
- a link change;
- a 250 ms guard tick as a backstop (the remote desktop guard ticks every 100 ms).

**Effects:**
- **Loss of `share`** (ADR 0455; before it, `input`): release everything held, send `Revoke{GRANT_REVOKED}` and bump the generation, within 250 ms of the owner's click. In the same tick budget, a crossing of this Mac's onto that Mac comes home (`ReleaseAll` and `Leave` with `GRANT_REVOKED`, the source engine recalled), and this Mac's capture walls that Mac from then on.
- **The same loss, for the clipboard:** abort any transfer in flight, both ways.
- **The same loss, for displays:** refuse further monitor ops and end that requester's remote `MonitorsRequest.watch`. A dim already applied stays. After the revoke, only the original requester's own outstanding dims stay restorable by that requester (§7.7); any other Mac whose entry shares, and the target's own owner, can always restore.
- **Removing an entry:** also closes this Mac's outbound link to that peer.

---

## 7. Displays and brightness

### 7.1 Identity

- **Persistent key.** The persistent key is the display UUID (`CGDisplayCreateUUIDFromDisplayID`). Across Macs the key is `(DeviceId, uuid)`, passed to the UI as an opaque string `key`.
- **Live handle.** `CGDirectDisplayID` is only a live handle, resolved per operation.
- **The disconnected list.** It stores the UUID plus the last ID as a hint, because a disconnected display may not resolve from UUID to ID (device step M6). This fixes Flowbar's ID-keyed list.

### 7.2 Control order and verification (`muster-monitors::control`)

For each display, the first method that works is used:

| Method | Applies to | Verify | Notes |
|---|---|---|---|
| **DisplayServices** | the built-in display, and Apple displays it can drive | up to 3 reads at 150 ms, \|Δ\| < 0.001 | cheap; live preview allowed |
| **DDC/CI VCP 0x10** | external displays on Apple silicon through `IOAVService` I2C, chip 0x37 (0xB7 behind an MCDP29xx bridge) | exact read-back, 2 reads at 250 ms | the reply must echo the requested code with no error and a valid checksum, checked in Rust (`muster-monitors::ddc`) |
| **Gamma scale** | everything else, and the dim fallback | \|peak ratio − level\| < 0.015 | a scale applied on top of the live ColorSync table; no curves are stored |

**DDC rules:**
- Writes are latest-wins per display, with at least 250 ms between writes.
- DDC is written **only on release** (ON_RELEASE), never during a drag.
- It is read at most once per display per 60 s outside a verification.

**DDC circuit breaker** (from the latency-first proposal):
- A failed or unverified DDC operation backs off 30 s. Operations are the controller's writes, reads for a row, and a dim's or restore's DDC steps; musterd brackets the last two with `Controller::ddc_started`/`ddc_finished`, and the 250 ms write spacing covers them too.
- During a backoff no DDC request is sent: a read answers with the cached level marked stale, and a dim or restore sees DDC as unavailable (`Controller::ddc_reach`).
- Three failures in 10 min switch that display to gamma until the next reconnect.
- The breaker's state is shown as `unverified` with the reason.

**Desired versus applied.** Each display holds a **desired** level (the owner's last commit) and an **applied** level (the last verified one). Pending, deferred and unverified rows are what the UI shows.

**Putting levels back.** Once the displays have settled:
- a display plugged in or reconnected while musterd runs gets its desired level, whatever the method;
- at musterd start and after a gamma revert only software (gamma) levels are put back. DisplayServices and DDC levels survive restarts (§7.8) and may have been changed with the brightness keys or the display's buttons since;
- no stored level is put back on a display whose restore entry holds a dim in effect or a pending restore. The record answers for it (§7.8).

**One software scale at a time.** When a display's method leaves gamma ("Use DDC/CI" turned back on, a reconnect after the breaker switched it) or a person takes the slider of a hardware display a dim blackened with gamma, its software scale returns to 1.0 just before the hardware level is written, so a gamma level and a hardware level never multiply.

**The DDC worker and deadlines (S12).** IOAV I2C reads, writes and verifies run on one serial DDC worker thread inside `muster-panel --monitors` (Flowbar also ran DDC off the main thread, on its `DeskBrightness` actor). Enumeration, the reconfiguration callback, DisplayServices, gamma and the display configuration stay on the helper's main thread.
- Each DDC operation has a deadline of about 2 s beyond its own scheduled sleeps. On expiry the operation fails and counts as a breaker failure; the helper is not killed, so gamma dims on other displays survive. A wedged worker marks DDC unavailable for that display until the helper restarts.
- musterd pings the helper's main thread (an echo every 1 s, 2 s deadline; display configuration requests get 10 s). On a miss it SIGKILLs the helper and takes the §10 crash path. Before the restart it marks any DDC operation that was in flight as a breaker failure and drops it from the replay queue, so the restart cannot hang on the same write.
- Expiry outcomes: dim → `UNAVAILABLE` or the gamma fallback (`SOFTWARE_BLACK`); restore → `RESTORE_UNVERIFIED`, keeping the record so it finishes later; `set_level` → `WRITE_FAILED`.
- **Transaction log.** The helper logs every DDC/I2C request with a monotonic and a wall-clock timestamp, the display UUID, read or write, and the result. Device step M2 checks the quiet rules against it.

### 7.3 DDC pause rules (`muster-monitors::quiet`; D6; ADR 0223, whose context records the DDC link resets that superseded ADR 0222)

**No DDC request (read or write) is sent while any of these hold:**
- the console is locking, locked or unlocking;
- less than 3 s have passed since an unlock, a wake or a reconfiguration, until every display has been steady for 3 s (same ID and UUID, awake);
- any display is asleep;
- `Covered`, `LockedUse` or `Blackout`;
- a desk lock-together lock is pending.

`session_signals` sees a lock edge up to about 250 ms late when it comes from the poll alone (§3). The pause therefore starts at the first of: a lock edge from either source, a lock-together request sent or received, or a Muster-issued lock.

**While paused:**
- writes queue latest-wins;
- reads return the cached value with `stale = true`;
- **no timer polls DDC** (D6).

DisplayServices and gamma writes are frozen only under a cover (§7.4). On a target that is locked but not covered, a restore of DisplayServices and gamma entries applies at once; only DDC entries wait for the quiet window (§7.5).

### 7.4 Coexistence with the Locked Use gamma cover

Background:
- The cover writes black tables. At release it calls `CGDisplayRestoreColorSyncSettings` (`C:muster-platform/src/macos/cover.rs:303-313`, `muster_gamma_restore`; ADR 0223 decision 4), which resets **every** table.
- ADR 0223 decision 3 counts a replaced table as a lost cover.

So the cover must be the only gamma writer:

1. **Stop before the cover.**
   - Before musterd starts the Locked Use watchdog, and before it raises the privacy cover or blackout, it does two things:
     - it stops `muster-panel --monitors`: stdin close, then SIGKILL after 300 ms;
     - it marks all gamma levels `applied = false`.
   - The cover starts only after the helper has exited.
   - A dead helper's tables revert to ColorSync, which is what the cover expects.
2. **Freeze.**
   - While `LockedUse`, `Covered` or `Blackout` holds, no monitor write of any kind is issued.
   - Hardware levels (DisplayServices, DDC) persist and need no action.
3. **Reapply.** After release and 3 s of steady displays, musterd restarts the helper. It then reapplies:
   - the desired gamma levels;
   - any queued writes;
   - any deferred restore, which is persisted in the record (§7.8), so it survives a helper or musterd restart.
4. **R94 inhibit.** The input inhibit fence runs on the same transition, so input and display freezes start together.

### 7.5 Desk-wide dim and restore

**Fan-out.**
- The panel's "Dim desk" sends `MonitorsRequest.dim_desk{targets}` to the local musterd, which treats it as `LocalOnly`. app-core computes `targets`: members whose `KnownHost.services` contain `monitors.v1` (§4.1) and whose grant for this Mac includes Displays as far as `DeskStatus` reports it. musterd does not need to know peer services.
- musterd then sends `MonitorsRequest.dim{id}` to itself and to each listed target. `id` is a random correlation tag (§5.3).
- Requests travel over muster-rpc on the QUIC peer pool, with `Envelope.target` (ADR 0146), as `DeviceSetBlackout` does (`handler.rs:108, 591-611`).
- Each target authorizes `Desk(Displays)` for the requester; a target with no grant answers `NOT_GRANTED`, which the strip shows.
- The first desk-wide dim asks for confirmation once.

**Dim, per online display on a target.** The target refuses with `Locked` when locked, and with `Covered` when covered. A remote `set_level` on a locked target is refused the same way (`REFUSED_LOCKED`), never queued, so a value sent while locked cannot land blind after unlock. Local `set_level` is unaffected. Otherwise:
- **if the display's entry holds no outstanding dim**, read the current hardware level and **commit it to the restore record before any change** (and the gamma baseline only when the entry has no `gamma_scale`). A dim is outstanding when the origin is `DeskDim` or a dim-time `hardware` or `gamma_scale` value is still saved. A `Slider` entry is not an outstanding dim, so the first dim on such a display still captures the current level;
- **if a dim is outstanding**, leave the saved values untouched: no hardware re-read, and no gamma read while gamma is at 0. This is Flowbar's guard (`F:Displays/DeskBrightness.swift:287-295`), so a second dim, or a Retry after a partial failure, never saves "black" as the level to restore;
- set `origin = DeskDim{requester, request}` for the newest dim (latest wins; see the chord below);
- set level 0 and verify; if that fails, apply gamma scale 0.

Per-display outcome: `HARDWARE_ZERO`, `SOFTWARE_BLACK`, `SOFTWARE_BLACK_UNVERIFIED`, `UNAVAILABLE`, `DEFERRED` or `REFUSED`.

**Restore, per display.**
- An ordinary Restore (the panel button, `restore_desk`, `muster monitors restore`, a local restore) undoes **every** outstanding entry in the target's record, whoever dimmed it.
- Reapply the saved level. An entry is cleared only when it verifies.
- Outcome: `RESTORED`, `RESTORE_UNVERIFIED`, `UNCHANGED` or `DEFERRED`.
- **Locked, not covered:** DisplayServices and gamma entries restore at once (the person at the lock screen gets the display back); DDC entries wait for the §7.3 quiet window and report `DEFERRED`.
- **Covered:** the whole restore is deferred and persisted in the record, and §7.4 step 3 completes it. It is never refused.

**Concurrency.** The target's monitors actor, the single writer of §7.8, applies dim and restore requests in the order they reach it, one serialized queue per target, latest wins by arrival (as Flowbar's `pendingBrightness`). It never compares request ids, so a Restore is never dropped as stale and nothing can make a local Restore lose to a remote request. Coalescing applies only to queued requests that have not started. The requester shows each Mac's outcome.

**Requester identity.** `origin.requester` is the authenticated `Principal::Remote(peer)`, or this device for local calls. It never comes from the payload.

**The chord** (R90). It restores only an outstanding dim **this Mac requested** that is still in effect, meaning the target's record origin is `DeskDim{requester = self, ..}`. It matches by requester, not by id order, and uses the ordinary restore path. Because `origin` is replaced by the newest dim, Mac-A's chord no longer restores a display after Mac-C dimmed it again; Mac-C's chord, any Restore, or the CLI then does. A fully dimmed desk has no visible way back, which is why the chord restores.

### 7.6 Disconnect and reconnect

- **Local only.** A remote disconnect could leave a Mac headless.
- **The transaction.** The helper runs the display configuration with `.forSession` scope on its main thread, so logout or reboot recovers.
- **The last-display guard.** musterd **re-reads the active list atomically** in the helper, immediately before the call. It refuses if no other display would stay active (DisplayDisconnect tests 2, 3).
- **Bookkeeping.** `muster-monitors::disconnect::reconcile` ports Flowbar's keep / mark gone / forget logic (tests 4–6). The list persists by UUID (test 7).
- **No display left** (ADR 0448). The guard holds at the moment of the call only. When a later list shows no display active, nothing Muster did not disconnect asleep, and the disconnected list not empty, musterd reconnects one display by itself (`muster-monitors::recover`): one the latest list shows first, then the built-in entry, else the newest; one already tried in the episode last. It waits for someone at the Mac (input after the last list change, wake, return to the console or cover release), then 30 s, then a fresh list that still shows no display active. It never runs under a cover, off the console, while logging out or asleep, or while a configuration is queued; a locked screen does not hold it. At most 3 calls per episode and 3 per display, counted in `monitors.disconnected` before each call. The helper reads the active IDs again in the call's turn and refuses if any display is active.
- **The callback.** The reconfiguration callback is registered once and removed at shutdown.

### 7.7 Remote monitors RPC

`MonitorsRequest` ops and access (`handler.rs:56`):

| Op | Access |
|---|---|
| `list`, `watch`, `set_level`, `dim` | `Access::Need(Permission::Desk(DeskRight::Displays))` with `!covered` (§6.2 rule 3). The caller is `Principal::Remote(peer)`, so local requests pass. A remote `set_level` or `dim` on a locked target is refused with `REFUSED_LOCKED` (§7.5). |
| `restore` | `Access::DeskRestore`, a new variant checked in `authorize_request`: the caller must be an active, non-controlled-only `Desktop` member, **and** either (a) the caller's entry on the target shares under the current pairing (`share` on and `pairing == DesktopPairing::current`), with the target's switch, Flowbar's hold, the cover and the lock ignored: this does not go through `authorize(peer, Desk(Displays))`, which since ADR 0455 also needs the switch, or (b) the target's record holds an outstanding entry with `origin = DeskDim{requester == peer}`, in which case only those entries are restored, with no current grant or pairing needed. Dispatch, not `authorize`, returns `DEFERRED` per display while locked (DDC only) or covered, and persists the deferral (§7.8). Local requests pass. |
| `dim_desk`, `restore_desk`, `disconnect`, `connect`, `forget`, `refresh`, `set_ddc`, `set_ask_before_dim` | `LocalOnly` |

**Remote watch (S13).** A remote `watch` streams the target's own `MonitorsStatus` on `Event.ev` 347 (§4.4) and pushes on every record change: its own commits, any requester's `set_level`, dim or restore, the reconfiguration callback or hotplug, and every DisplayServices re-read. The target ends it when the requester loses its share (§6.7) or the link drops. app-core holds one such watch per member that advertises `monitors.v1` and whose entry for this Mac shares, routed by `Envelope.target`, the same way it holds one catalog watch per device (§8.4); musterd does not aggregate remote displays, and the local watch stays local. After each remote `set_level`, `dim` or `restore`, app-core applies the returned state to that Mac's group at once.

**Panel open and Refresh reach peers.** `MenuPanel{open}` and `MonitorsIntent.refresh` send each watched member a `list` that re-reads DisplayServices and never DDC (§7.3). Brightness keys pressed on a peer are otherwise seen only by that peer's own re-read, because D6 rules out timers.

`set_level{commit: false}` is a preview: latest wins, it is neither recorded nor verified, and it is accepted only for this Mac's DisplayServices and gamma displays. DDC rows and remote callers always commit (menu-bar-ui §4.7).

Phones never reach monitors: they are not desk members and hold no `Desk` grant.

### 7.8 The restore record

The record lives in musterd's store, `kv` table (`C:muster-store/src/lib.rs:57`, `kv_set` at `:162`), under the key `monitors.restore`:

```
uuid → { hardware: Option<DisplayServices(f32) | Ddc{raw: u16, max: u16}>,
         gamma_scale: Option<f32>, gamma_applied: bool,
         origin: Slider | DeskDim{requester: DeviceId, request: u64},   // newest dim wins (§7.5)
         pending_restore: Option<{ requester: DeviceId, request: u64, ddc_only: bool, at: unix_ms }>,
         at: unix_ms }
```

- **Guarded capture.** `hardware` and `gamma_scale` are written only when the entry holds no outstanding dim (§7.5).

- **Single writer and ordering.** musterd is the only writer, so no `flock` is needed. It commits before it tells the helper to change anything.
- **Gamma after a revert.** Gamma levels are not durable. After any revert (helper exit, cover release), `gamma_applied = false`, and the level is reapplied when the displays are steady, **except** on a display whose entry has a `pending_restore`: that display is restored instead, so a wake revert is never re-blackened under a lock. A display whose dim is in effect gets the dim back, not the desired level (§7.2).
- **DDC and DisplayServices levels survive restarts.** When musterd starts with a non-empty record, it finishes pending restores once the displays are steady (device step M5).
- **A slider commit supersedes a waiting restore.** Requests apply in arrival order (§7.5), so a person's commit drops the display's `pending_restore`, as a newer dim does. The saved pre-dim level stays, so an ordinary Restore can still return it.
- **Reading it back.** Each entry is decoded on its own: an entry that does not parse (a variant from a newer build, a hand edit) is dropped without losing the others. `monitors.desired` and `monitors.disconnected` are read the same way.

---

## 8. App-core / FFI surface

The C ABI does not change. Everything below is schema plus app-core logic.

### 8.1 `app.proto` additions

`menu-bar-ui.md` §9.3 is the canonical sketch of every app-core message. This section records the allocation and the rules.

Rechecked on 2026-12-09 at `origin/main` `6f4a3db5` and on every local and remote branch: `ViewModel` uses 346 and 417, and `Intent` uses 360 (`set_locale`) and 417 (`AppUpdateAction`, ADR 0417). Both are free from 347 to 416, except `Intent` 360. The `Effect` maximum is 320 and the `Screen` maximum is 16.

| Field | Message |
|---|---|
| `DeskView desk = 370;` | `ViewModel` |
| `MonitorsView monitors = 371;` | `ViewModel` |
| `MenuBarView menu_bar = 372;` | `ViewModel` |
| `SettingsSection settings_section = 373;` | `ViewModel` |
| `DeskIntent desk = 370;` | `Intent` |
| `MonitorsIntent monitors = 371;` | `Intent` |
| `MenuPanel menu_panel = 372;` (`{bool open; bool status_item_shown}`) | `Intent` |
| `MenuAction menu_action = 373;` (`{row_key, action_id, dont_ask}`; `rights` removed and reserved, ADR 0436) | `Intent` |
| `OpenSettings open_settings = 374;` | `Intent` |
| `bool set_open_at_login = 375;` | `Intent` (sent on to `DesktopAppRequest`, §8.5) |

- **No new `Screen`.** Settings › Shared Macs and Settings › Displays are `SettingsSection` values (`SETTINGS_SECTION_SHARED_MACS`, `SETTINGS_SECTION_DISPLAYS`). The arrangement editor is a sheet driven by `DeskView.draft`.
- **One new `Effect`, `CopyText`** (ADR 0436), for a permission row's Copy Path. Swift raises the main window after it sends a navigation intent (menu-bar-ui §4.1). Otherwise Rust uses the existing effects: `OpenUrl` for a System Settings privacy pane (the URL chosen from `PermissionKind`, as `file_guard.rs` `settings_url()` does, so Rust also knows the pane was opened for `RESTART_REQUIRED`), and `RestartDesktop` only through app-core's existing gated restart path (`Action::Restart`, `update/network.rs:685-696`, which keeps `can_restart_desktop()` and the finish-before-restart text).
- **Typed states.** Every state a shell styles or branches on is a proto enum: `Tone`, `MenuBarMode`, `MenuBarBadge`, `DeskMode`, `AccessState`, `PermissionKind`, `OutcomeCode` and the others in menu-bar-ui §9.1. Display text sits next to the enum and is never compared (ADR 0412).
- **Codes, then text.** musterd sends `Reason`, outcome and state codes. app-core renders the text from the `muster-i18n` domains `menu`, `desk` and `monitors`.
- **Actions** are `PanelAction{id, label, role}`, the shape of ADR 0412 slice 3, plus a typed `presentation` (`NONE`, `RAISE_MAIN_WINDOW`; field 7, menu-bar-ui §9.3). `PRESENTATION_EXPAND_FORM` is removed and reserved (ADR 0436 §2.2): Add and Allow have nothing to choose, and ask with a `Confirm`. Swift never branches on `id`: every action is sent by id, and Swift raises the main window afterwards only when `presentation` says so. One id never means two things: `open_settings` is only a System Settings pane, and Muster's own Settings pages use `open_muster_settings`.

### 8.2 The Rust-projected menu bar summary (`update/menu_bar.rs`)

- **Mode** (where this Mac's input goes):
  - `SENDING` while this Mac's source is Sending or Pointing;
  - `RECEIVING` while a visitor holds this Mac (full input, or placement while locked);
  - otherwise `IDLE`.

  RECEIVING wins over SENDING. Both can be true together while this Mac sends during a visit (R145).
- **Badge.** One value with the priority PROBLEM › NEEDS_YOU › WORKING › NONE (menu-bar-ui §2.3):
  - `PROBLEM`: any attention row with tone FAILED. That covers a missing permission for an enabled feature, the interruption stop, a failed or refused Mac in the latest Dim or Restore, an unverified display write, a failed reconnect, and a service that is not ready.
  - `NEEDS_YOU`: a session waiting for approval, a subagent waiting, an unseen failed turn, or a pending desk invite.
  - `WORKING`: a running turn (ADR 0411: waiting is not working).
- **Caps:** attention 3, sessions 4, members 4, devices 6. Each list ends with a Rust "N more" row.
- **Offline hosts:** their sessions are counted in one row per host and never shown as working (ADR 0366).
- **Notices:**
  - the chord hint while sending (R89);
  - "Secure input is on on this Mac" (R133);
  - "peer cannot keep up" (R32);
  - "local control restored" (R143);
  - the interruption stop;
  - a chord stop from another member.
- **Permission rows** come from `DeviceState`: `accessibility = 7`, `input_monitoring = 22` and `post_event = 23`, plus `restart_required` (R104). Each row offers the fixes `request`, `open_settings` and `restart_service` (R105).

### 8.3 What Swift may and may not compute

| Swift may | Swift may not |
|---|---|
| Choose glyphs for `MenuBarMode` × `MenuBarBadge` and `MusterTokens` colours for `Tone` | decide the mode or badge, or order and cap rows |
| Position the `NSPanel` under the status item, resize it to content, and keep its top edge (MenuRender 9–11) | filter sessions, decide "needs you", or compute elapsed text |
| Move a dragged tile visually during a drag, and move a slider thumb during a drag | snap, validate or commit an arrangement; decide whether a level is applied live; choose the method |
| Send `SetLevel{commit: false}` at most every `preview_interval_ms` when `apply = CONTINUOUS`, and `commit: true` on release | write DDC or anything else to a display; read brightness |
| Raise the main window after sending an action whose `presentation` is `RAISE_MAIN_WINDOW`; show an action's `Confirm` inline in the panel, or as a sheet or alert in Settings | interpret action ids or labels; choose a System Settings URL (Rust emits `OpenUrl`) |
| Keep two presentation preferences: `menuBarShown` (`@AppStorage`, reported in `MenuPanel.status_item_shown`) and Keep Awake (ADR 0084) | own any desk, grant, layout, monitor, login or attention state |

### 8.4 Ambient session feed

- **The problem.** `Lifecycle::Background` clears `catalog_watches` (`C:muster-app-core/src/update/shell.rs:225-232`; `origin/main` 226-232). On a desktop the backend's `suspend` is a no-op (`C:muster-app-core/src/backend.rs:273-281`). A panel over a closed window would therefore go stale.
- **The feed.** While `MenuBarView.supported && status_item_shown`, app-core keeps `menu_watches: HashMap<DeviceId, Watch>`:
  - one existing catalog watch per reachable service device, regardless of the main list's device filter (`agents.device_id`, `C:muster-app-core/src/update/agents.rs:197-253`);
  - the same RPC and page bound as `load_catalog`;
  - **not** cleared by `Lifecycle::Background` on a desktop (`!state.embedded`);
  - cleared when the item is hidden, and by `cancel_all` (`C:muster-app-core/src/state.rs:977-981`).

  The feed never skips a device because the main list watches it. The cost is one extra push-only watch per Mac, only while the main list is open; deduplicating would need every arm that clears `catalog_watches` (the Background arm, `load_catalog`) to re-open the feed's watch.
- **Its own message path and store.** The feed's events arrive as `Msg::MenuCatalog{device, menu_epoch, ..}` and land in `state.menu_sessions`, keyed by device and session id. They do not reuse `Msg::Agents`, because `load_catalog` bumps `agents_epoch` on every refresh (`agents.rs:213`) and `msg_agents` drops stale epochs (`agents.rs:1517`), and they do not live in `state.agents.sessions`, which `load_catalog` prunes by the device filter (`agents.rs:206-209, 224-227`). `menu_epoch` changes only when the feed itself reconciles on reachability.
- **Opening a session from the panel.** A session row sends `MenuAction{row_key, action_id: "open"}`. app-core finds the `AgentSession` in `state.menu_sessions`, sets `state.selected` to its device and calls `show_chat(state, ctx, device, session)` with the full session (mode, read-only and so on). It bypasses `intent_open_agent`'s listed-session check and `open_agent`'s second lookup (`agents.rs:407-421`), which search only the main list.
- **No new host RPC.** app-core projects the rows (needs approval, subagent needs you, unseen failure, working) from the catalog's `AgentSession` fields (menu-bar-ui §9.4). Hosts on older Muster versions therefore still feed the panel. A host-side attention-summary RPC stays a later option (menu-bar-ui Q12), and `Request`/`Response` 349 stays free.
- **Desk and monitors.** app-core holds one `DeskRequest.watch` and one `MonitorsRequest.watch` on the local musterd for as long as it runs on a macOS desktop, both streamed on `Event.ev` 346 and 347 (§4.4). The icon therefore follows sharing state while the panel is closed. It also holds one remote `MonitorsRequest.watch` per member that advertises `monitors.v1` and grants this Mac Displays (§7.7).
- **Panel open.** `MenuPanel{open: true}` only triggers a DisplayServices re-read (on this Mac and, through `list`, on each watched member) and a permission re-check. It never reads DDC (§7.3).

### 8.5 Login and the icon setting

- **The setting.** musterd stores `open_at_login` (default on, D4) in its kv as `app.open_at_login`. The app sets it with `DesktopAppRequest{open_at_login}` (`Request.desktop_app = 350`, LocalOnly), and reads it as `DeviceState.open_app_at_login = 24`.
- **When musterd launches the app.** It checks at start, and again when `session_signals` reports that the console login is done (S7). All of these must hold:
  - the flag is on;
  - musterd runs in the Aqua session, and the console login is done;
  - `app.login_launched` differs from the current audit session id;
  - no app process runs (`app_pid`, `C:muster-platform/src/macos/handoff.rs:420`).
- **How.** It runs `/usr/bin/open -n -g -a <this_app()> --args --launched-at-login` through a variant of the existing `launch()` (`handoff.rs:228`, `:393`) that waits for `open` off the main thread and returns its exit status, so the loop retries on a real failure. `open_arguments` gains `-g` and `--args --launched-at-login`, with a unit test.
  - `-n` is required: a plain `open` resolves to musterd's own Launch Services record (`handoff.rs:12-16`, ADR 0185).
  - It retries for up to 60 s while Launch Services refuses. Before every retry it re-checks `app_pid` and the slot below, so a late-starting app or a concurrent Dock launch never gets a second `open -n`.
- **One slot with ADR 0185's hand-off (S19 changes `handoff.rs`).** `STARTING` becomes `{ urls, reopen_pending, windowless }`. The login path checks `app_pid` and takes the slot under the same lock as `hand_off`:
  - if a hand-off launch already holds the slot, the login path does not launch (that launch opens a window) and only records the session id;
  - if the login path takes the slot, it sets `windowless = true`.
  - **Reopens are queued, never dropped.** While a windowless launch is in flight, `hand_off` sets `reopen_pending` instead of dropping the reopen, and the waiter forwards it through `deliver_when_ready`, as it forwards queued URLs. In the `PROCESS_NOT_READY` branch (`handoff.rs:271-276`) the reopen is retried with `follow_up` instead of dropped. Forwarding `rapp` to an app that already shows a window only activates it. The new ADR updates ADR 0185's "the new app opens its window anyway" rule.
- **The once-per-login record.** `app.login_launched = <asid>` is written once the first check after console login done has run, whatever its outcome: launched, the retry window expired, skipped because the flag is off, or skipped because an app runs. It is never written before the console login is done or outside the Aqua session.
- **Effects of the hand-off.** A musterd restart (`kickstart -k`, an update) never relaunches an app the person quit, because the session id is already recorded.
- **No window at login.** On `--launched-at-login` the app opens no window. It shows the status item, or only the Dock icon when the item is off. If the start ends at the setup gate or fails, the status item shows that pre-core state (menu-bar-ui §2.1) and the app opens the main window, because the gate needs the person (device step T4). On macOS 15 and later the `WindowGroup` uses `.defaultLaunchBehavior(.suppressed)`; on macOS 14 the delegate closes the initial window before it is ordered front (menu-bar-ui §5.5, device step T4).
- **ADR record.**
  - The app is still not registered as a login item, so ADR 0405:16 stands. The new ADR records that the app now starts at login through musterd.
  - It extends ADR 0185's hand-off with a third path in the same module.
  - It records that Keep Awake (ADR 0084) stays in the app menu, not in the panel.
- **Fallback.** `SMAppService.mainApp` is the fallback if device step U1 shows that the hand-off is unreliable at login. That would need an ADR superseding ADR 0405:16 in part (menu-bar-ui T3).
- **The icon setting.** "Show Muster in the menu bar" is a Swift presentation preference: `@AppStorage("menuBarShown")`, like Keep Awake (ADR 0084).
  - Swift reports it to app-core in `MenuPanel.status_item_shown`, and app-core keeps the session feed only while the item is shown.
  - The Dock icon and main window always remain (D4).
  - The setting lives in the main window's Settings, so turning the icon off cannot lock the person out.

---

## 9. Persistence

| Data | Where | Writer | Replicates |
|---|---|---|---|
| `DeskPolicy` (enabled, options, grants with pairing, stopped_reason) | `LocalPolicy.desk` in the store's policy (`C:muster-store/src/lib.rs:248-255`) | musterd via `DeskRequest` | **never** |
| `DeskDoc` (layout tiles, applied layer, run register) | kv `desk.doc` | musterd (local edits and accepted peer revisions) | yes, LWW among the component (§5.10) |
| Peer inventories (cache, for disconnected members' tiles only) | kv `desk.inventory.<device>` | musterd | refreshed from each owner on every link (§4.6) |
| This Mac's inventory counter | kv `desk.inventory_rev` | musterd | sent as `Inventory.rev` |
| Pending invites | kv `desk.invites` (24 h expiry) | musterd | no |
| Injected held modifiers and buttons | file `desk.held` in musterd's state directory, no fsync (R144) | engine thread | no |
| Monitor restore record, including pending restores | kv `monitors.restore` (§7.8) | musterd only | no |
| Desired levels, breaker state, per-display "Use DDC/CI" switch | kv `monitors.desired` | musterd | no |
| "Ask before dimming all displays" | kv `monitors.ask_before_dim` | musterd | no |
| Disconnected displays | kv `monitors.disconnected` (UUID plus last ID) | musterd | no |
| Outstanding desk dims requested by this Mac | kv `monitors.desk_dims` | musterd | no |
| Login hand-off | kv `app.open_at_login`, `app.login_launched` | musterd | no |
| Member colour slots | kv `desk.color_slots` (a slot is reused only after its Mac is removed) | musterd | no |
| Seen-failure watermark and dismissed attention rows | app-core's desktop state directory (at most 500 entries) | app-core | no |
| Menu bar icon visibility | Swift `@AppStorage("menuBarShown")`, reported in `MenuPanel.status_item_shown` | Muster.app (a presentation preference; ADR 0084 precedent) | no |

Nothing the panel shows is stored only in Swift. The icon preference is the one Swift-owned value, and it is presentation.

---

## 10. Failure modes

| Failure | Detection | Effect and recovery |
|---|---|---|
| Engine thread stalls | the shim watchdog: no heartbeat for 1 s (R83) | local restore within 1.1 s (R84), latch until acknowledged (R85), counted as an interruption |
| musterd is SIGSTOPped | — | macOS disables the tap by timeout; the mouse may stay dissociated until it continues (R101, accepted) |
| musterd crashes or is SIGKILLed while the target holds Shift | `desk.held` non-empty at start | repair-up for every modifier still down that is not physically pressed (R144); the source's 1 s silence returns it Home |
| Tap disabled by macOS | `TAP_DISABLED_*` (R86) | release, go Home, resume automatically; three in 60 s stop with a persisted reason (R87) |
| Adapter never becomes ready | no readiness in 5 s (R143) | `PREPARING` then `ADAPTER_DOWN`; panel points to the permission panes |
| Permission granted but cached denied | `restart_required` (R104) | panel offers a daemon restart (ADR 0227 full restart) |
| Link silent | 1 s with no heartbeat or input carrying the admitted generation | target releases and revokes whether or not anything is held; source goes Home; 3 s reopens |
| `Admit` arrives after the source gave up (`Enter` timeout) | `Admit.request` ≠ the pending `Enter` | source sends `ReleaseAll` + `Leave` at once; a later `Enter` from the same source replaces its own admission (§5.5 check 6) |
| Heartbeat carries a stale generation | `Heartbeat.generation` ≠ admitted | the admission ends as a `Leave` (§4.6) |
| Non-candidate opens desk.v1 (phone, controlled-only member, unadded Mac's `DeskDoc`) | desk gate at `Hello`; entry check per frame (§4.1) | `Refuse{NOT_MEMBER}` and close; `DeskDoc` and run frames from a peer with no entry here are ignored |
| Peer sends an unknown frame variant or stream role | `muster-desk::wire` | frame ignored and logged once; unknown role reset without counting as a protocol error (§4.2) |
| Connection replaced or transport rebuilt | stream end; new `link_nonce` | no admission survives; re-sync; `Enter` again (§4.6) |
| Peer is an old Muster | no `Hello` in 2 s after `ACK_OK` | `INCOMPATIBLE` for 60 s; panel says to update |
| Path is relay and `allow_relay` is off | `PeerInfo.path` | `Refuse{RELAY_PATH}`; member row offers "Allow over relay" on the target |
| Slow peer | outbound bound reached (R32) | coalesce, then `ReleaseAll`, go Home, "peer cannot keep up" |
| Layout disagreement during a crossing | stamp mismatch | `STALE_GEOMETRY` or `STALE_EPOCH`, exchange `DeskDoc`, retry |
| Malicious member layout | inventory authority check | tiles not matching the owner's inventory are dropped; no right gained |
| Grant revoked during a stream | lease re-check, 250 ms backstop | release and `Revoke{GRANT_REVOKED}` within 250 ms |
| Target locks during typing | signal plus per-batch check | release, `Revoke{LOCKED}`; source may re-enter pointer-only |
| Locked Use starts on a target | inhibit fence (R94) | release, unavailable; Locked Use fails closed without the acknowledgement |
| Locked Use relocks | self-lock ledger | no lock-together spread (test 30) |
| Privacy cover or blackout raised | `covered()` | unavailable; monitors frozen; helper stopped before a gamma cover |
| Remote host session active on the target | `RemoteHost` occupant in `desktop_occupancy` | `REMOTE_CONTROLLED` |
| Remote viewer confirms REPLACE while a desk visitor holds the target | `Desk` occupant kind; Remote's existing `BUSY`/`REPLACE` prompt | the desk revokes first (`release_all`, generation + 1, `Revoke{REMOTE_CONTROLLED}`); the Remote engine binds only after the desk acknowledges; no acknowledgement within 2 s fails closed: the admission ends anyway and Remote does not bind (§5.5) |
| Desk visitor tries to enter while Remote holds the target | `RemoteHost` occupant (from `reserve`, before the engine binds) | `Refuse{REMOTE_CONTROLLED}`; a visitor never replaces Remote |
| Remote viewer capturing on the source | the held `DeskRequest.remote_capture` call (R146) | edges solid; panel explains |
| App crashes, is force-quit or quits while its viewer holds capture | the held call ends (`events.cancelled()`) | `RemoteViewerCapture` cleared; edges reopen (A15) |
| Secure Input on the source | 200 ms poll (R133) | edges solid; Home if sending. Reverses Flowbar `b6b9af0` (owner decision 9) |
| Pause, chord or interruption stop during a clipboard transfer | `enabled`, `run.active`, `stopped_reason` | pasteboard helper stopped; transfers aborted both ways; partial assemblies dropped; no clip applied after it (§6.3) |
| Flowbar's Universal Control is live on this Mac | a running `FlowbarInput` inside a `local.flowbar.Flowbar` bundle, re-checked at every arm and resume | musterd refuses to arm, or stops the desk: "Disconnect Universal Control in Flowbar" (§14 item 16) |
| Flowbar's brightness sync is on | `followBuiltInBrightness` in the `local.flowbar.Flowbar` preferences while Flowbar runs | Displays shows a conflict notice and skips desk-wide and automatic writes (S12) |
| Display hotplug while sending | `DISPLAYS_CHANGED` or the 1 s re-read (R73) | pause preserving intent; release; re-arrange; resume |
| DDC traffic triggers a link reset | quiet rules; breaker | no DDC near lock, unlock or wake; three failures switch to gamma |
| Monitors helper crashes | pipe EOF | gamma reverts (expected); restart with backoff; reapply desired; hardware levels intact; record finishes restores |
| Monitors helper hangs | the main-thread ping deadline (2 s; 10 s for display configuration) or a DDC per-op deadline (§7.2) | a DDC op past its deadline fails and counts in the breaker without killing the helper; a missed ping SIGKILLs it and takes the crash path, the in-flight DDC op counted as a failure and not replayed |
| Helper writes gamma while a cover rises | impossible by order: stop before cover (§7.4) | — |
| Dim to black on all Macs | — | chord restores own dims; "Restore desk" always local; per-Mac outcomes shown |
| Disconnect of the last active display | atomic re-read in the helper | refused |
| No display left active after a disconnect (the displays that stayed went away) | a successful list: no display active, nothing Muster did not disconnect asleep, the disconnected list not empty | 30 s after someone first touches the Mac, musterd reconnects one display (one the list shows, then the built-in entry, else the newest); bounded, and refused by the helper if a display is active (ADR 0448) |
| A disconnected display unresolvable after reboot | UUID key, ID hint | `.forSession` scope restores it; list reconciles |
| Pasteboard owner stalls | helper timeout of 2 s | transfer aborted; input unaffected |
| Concealed or transient clipboard types | value rules | never sent |
| Clipboard echo | remote-write marker | not re-sent |
| App window closed | ambient watch | panel stays live |
| App quits | — | musterd keeps sharing; panel gone. The only desk state tied to the app is the held `remote_capture` call, which ends with it |
| Login hand-off fails | `open` exit status from the waiting launch variant over a 60 s retry | logged; `app.login_launched` still written; app not started; U1 decides whether to use the fallback |
| Dock click during the login launch | the shared `STARTING` slot | the reopen is queued and forwarded when the app is ready; one app, one window (§8.5) |

---

## 11. Flowbar test port map

Abbreviations:
- **D**: `muster-desk`.
- **M**: `muster-monitors`.
- **Dd**: `musterd` integration (two or three in-process nodes over loopback QUIC, fake adapter).
- **PL**: `muster-platform`, macOS only.
- **AC**: `muster-app-core`.
- **SW**: `MusterUI` Swift tests.
- **Dev**: device acceptance (§13).

Ported Rust tests carry the MIT notice (D7).

### UniversalControlTests.swift (30)

| # | Flowbar test | Muster replacement | Crate | Slice |
|---|---|---|---|---|
| 1 | lostCornerDisplayConnectsRemainingArmsWithoutCrossingAnEmptyGap | `geometry::lost_corner_display_connects_remaining_arms` | D | S2 |
| 2 | nativeMotionUsesAcceleratedPositionAndStillFindsRemoteEdges | `source::native_motion_uses_accelerated_position` (R108) | D | S3 |
| 3 | nativeMultiDisplayMotionDoesNotSkipAnInterleavedPeer | `source::native_multi_display_does_not_skip_interleaved_peer` | D | S3 |
| 4 | sameSourceCanLeaveAndReturnAcrossTheActualLaptopSeam | `source::leave_and_return_across_laptop_seam` | D | S3 |
| 5 | interleavedPanelsKeepTheirOwnNativeOrigins | `geometry::interleaved_panels_keep_native_origins` (R12 mapping) | D | S2 |
| 6 | verticalPartialEdgesAndNegativeCoordinates | `geometry::vertical_partial_edges_negative_coordinates` | D | S2 |
| 7 | gapsCornersAndLargeDeltasDoNotTeleport | `geometry::gaps_corners_large_deltas_do_not_teleport` | D | S2 |
| 8 | invalidAndOverlappingGeometryIsRejected | `geometry::invalid_and_overlapping_rejected` + `wire::doc_bounds` (S8) | D | S2, S8 |
| 9 | takeoverReleasesOldTargetAndRejectsQueuedOldOwnerInput | `target::takeover_releases_and_stale_generation_dropped` | D | S3 |
| 10 | cipherAuthenticatesBothDirectionsAndRejectsReplayTamperWrongKey | **Dropped**: Flowbar's own cipher is replaced by PeerLink TLS (D3). The replacement checks that identity comes from the connection and the roster: `desk_service::non_member_stream_refused`, `desk_service::payload_identity_ignored`, `desk_service::phone_hello_refused`, `desk_service::controlled_only_hello_refused` | Dd | S8 |
| 11 | framingHandlesFragmentationCoalescingAndBounds | `wire::framing_fragmentation_coalescing_bounds` | D | S8 |
| 12 | pairingKeyMustHaveFullEntropyLengthAndSettingsArePrivate | **Dropped**: there is no pairing code (D3). Replacement: `policy::desk_not_granted_by_any_scope`, `policy::desk_grant_void_on_pairing_change` | muster-core | S6 |
| 13 | nativeLocalEventsAreNotReinjectedAndRemoteHandoffsStillWork | `source::passed_and_suppressed_dispositions` (R106, R107, R117), plus the input-spec §8.2 origin test | D, shim | S3, S4 |
| 14 | twoMacsUseActualEncryptedTransportForBidirectionalInputAndPause | `desk_service::two_nodes_bidirectional_input_and_pause` | Dd | S8 |
| 15 | threeMacsRouteInterleavedMonitorsAndRearrangeOnHotplug | `sim::three_macs_interleaved_and_hotplug_rearrange` + `desk_service::three_nodes_layout_converges` | D, Dd | S3, S8 |
| 16a | survivingPairUsesOriginalLayoutAcrossLockPeerLossAndPrimaryFailover: layout and peer loss | adapted, since there is no primary: `sim::surviving_pair_keeps_layout_offline_tile_traversable` | D | S3 |
| 16b | … locked target: placement only, no keys, motion passes | `admission::locked_is_pointer_only` | Dd | S8 |
| 16c | … locked pointer source (R93) | `desk_service::locked_source_sends_pointer_motion_only` (open slice, so the clean-room R139 list is untouched) | Dd | S10 |
| 16d | … dim and restore across the surviving Macs (`UniversalControlTests.swift:489-493`) | `dim_desk_reports_each_mac` | Dd | S13 |
| 17 | threePeersShareLargeClipboardWithoutEchoOrInputQueueOverflow | `desk_service::clipboard_three_nodes_8mib_no_echo_input_unaffected` | Dd | S11 |
| 18 | lockWakeReconnectAndDisplayChangesResumeOnlyThePreviouslyActiveDesk | what it tests is suspension and recovery: `policy::lock_suspends_then_unlock_resumes_same_layout_new_epoch`, `policy::duplicate_suspension_signals_keep_intent`, `policy::locked_source_is_pointer_only_and_two_locked_have_no_destination`, `policy::pause_during_suspension_stays_off_after_recovery`, `sim::display_loss_and_return_resumes_without_reconnect`, `sim::geometry_change_rearranges_and_shares_at_once_then_restores_original` (D, S3: suggested names; the CR brief names UC 18 and the author chooses), and `desk_service::sleep_reconnect_resumes_original_layout` (Dd, S8). `admission::locked_is_pointer_only` is co-cited | D, Dd | S3, S8 |
| 19 | captureThatStopsByItselfResumesTheDeskUntilItKeepsHappening | `policy::interruptions_resume_until_three_in_sixty_seconds` (R87; R139.23) | D | S3 |
| 20 | relaunchRestoresSharingButRemembersManualPauseAndDisconnect | `desk_service::restart_restores_enabled_and_sticky_stop` | Dd | S8 |
| 21 | relaunchKeepsTryingWhileTheDisplaysAreAsleep | **Dropped** (musterd starts at login, so there is no relaunch loop). Replacement: `policy::screens_asleep_then_wake_becomes_available` | D | S3 |
| 22 | lockingOneMacLocksTheOthersWithoutEchoOnlyWhenTheCoordinatorSaysSo | adapted: `policy::follow_desk_locks_per_receiver_no_echo` (clean-room) + `desk_service::lock_request_needs_receiver_switch` (Dd) | D, Dd | S3, S10 |
| 23 | wrongPairingCodeNeverRegistersAPeerOrArmsInput | replaced: `desk_service::invite_never_grants`, `policy::desk_without_grant_refused` | Dd, muster-core | S6, S8 |
| 24 | simultaneousSourcesKeepTheirOwnPositionsAndDoNotStealBusyScreens | `target::busy_seat_refuses_second_source`, `sim::simultaneous_sources_keep_positions` | D | S3 |
| 25 | heldKeysPreventIdleTakeoverAndReleaseCannotClaim | `target::held_keys_block_idle_takeover`, `source::claim_rules` (R139.26) | D | S3 |
| 26 | aMacsOwnInputTakesItBackFromTheStreamControllingIt | `target::own_hardware_claim_revokes_visitor_when_home` | D | S3 |
| 27 | sourceCanContinueWhileItsHomeIsUsedByAnotherStream | `source::sending_while_receiving` (R145; R139.29), **behaviour preserved** | D | S3 |
| 28 | copyPreservesRepresentationsAndRemoteWriteDoesNotEcho | `clipboard::representations_kept_remote_write_not_echoed` + `pasteboard::private_board_round_trip` | D, PL | S11 |
| 29 | chunkingRejectsMissingChunksAndUnsupportedTypes | `clipboard::chunking_rejects_missing_and_unsupported` | D | S11 |
| 30 | onlyALockThePersonAskedForLocksTheOtherMacs | `policy::only_person_locks_spread` (clean-room) + `desk_service::self_lock_ledger_blocks_locked_use_relock` (Dd) | D, Dd | S3, S10 |

### DeskArrangerTests.swift (9): one-to-one in `D::arrange`, slice S5

`DeskArrangerTests.swift` is not an R2 source of the input spec, so clean-room authors do not read it. Test 9 is a geometry property; S5 ports it as an `arrange` test that calls the clean-room `geometry` API.

| # | Flowbar test | Muster replacement |
|---|---|---|
| 1 | anExternalDisplayJoinsItsMacWhereMacOSPutsIt | `arrange::external_joins_where_macos_puts_it` |
| 2 | aDisplayMacOSPutsWhereAnotherMacSitsMovesToTheNearestFreeEdge | `arrange::collision_moves_to_nearest_free_edge` |
| 3 | aMacNewToTheDeskJoinsAgainstAnEdge | `arrange::new_mac_joins_against_edge` |
| 4 | aMacWithNothingRememberedIsArrangedFromScratch | `arrange::from_scratch` |
| 5 | losingADisplayClosesTheGapItLeaves | `arrange::lost_display_closes_gap` |
| 6 | aDisplayThatGrewPushesItsNeighbourAlong | `arrange::grown_display_pushes_neighbour` |
| 7 | displaysSplitAcrossTheDeskByHandKeepTheirPlaces | `arrange::hand_split_keeps_places` |
| 8 | anArrangementIsStableOnceMade | `arrange::idempotent` (convergence of §5.10 relies on it) |
| 9 | seamsNeedASharedStretchOfEdge | `arrange::seams_need_shared_stretch` (through `geometry::adjacency`) |

### DisplayControllerTests.swift (7)

| # | Flowbar test | Muster replacement | Crate | Slice |
|---|---|---|---|---|
| 1 | externalBrightnessFollowsChangesAndNewlyAttachedScreens | **Dropped**: Auto-sync polling is removed (D6). The "newly attached" half becomes `control::new_display_gets_desired_level_when_steady` | M | S1 |
| 2 | restoredBrightnessLastsUntilTheSourceChanges | **Dropped** with Auto-sync. Replacement: `restore::entry_cleared_only_on_verify` | M | S1 |
| 3 | aFailedMonitorRetriesAtTheLatestLevelWithoutDelayingOthers | `control::failed_display_retries_latest_independently` + `control::breaker_backoff_and_gamma_fallback` | M | S1 |
| 4 | enumeratesTheLiveDisplays | `monitors_helper::enumerates_live_displays` (macOS host test of the helper) | PL | S12 |
| 5 | registersForHotplug | `monitors_helper::reconfiguration_callback_registered_once_and_removed` | PL | S12 |
| 6 | aScheduledRefreshCoalescesAndReReadsTheDisplayList | `inventory::refresh_coalesces_and_rereads` (simulated clock) | M | S1 |
| 7 | describesBuiltInAndExternalDisplaysAlike | split: `inventory::describes_builtin_and_external_alike` (pure rendering of name and the Settings detail line: kind, size, main, resolution and refresh, for built-in and external records) + `monitors_helper::reports_name_and_point_size_for_every_online_display` (macOS host test of the helper, next to DC 4) | M, PL | S1, S12 |

### DisplayDisconnectTests.swift (8)

| # | Flowbar test | Muster replacement | Crate | Slice |
|---|---|---|---|---|
| 1 | theSymbolIsThere | `monitors_helper::configuration_symbol_resolves` | PL | S14 |
| 2 | theLastActiveDisplayCannotBeDisconnected | `disconnect::last_active_refused` | M | S1 |
| 3 | aLoneDisplayCannotBeDisconnected | `disconnect::lone_display_refused` | M | S1 |
| 4 | aDisplayStillActiveRightAfterTheDisconnectIsKept | `disconnect::reconcile_keeps_still_active` | M | S1 |
| 5 | aDisplaySeenGoneIsMarkedSo | `disconnect::reconcile_marks_gone` | M | S1 |
| 6 | aDisplayThatCameBackIsForgotten | `disconnect::reconcile_forgets_returned` | M | S1 |
| 7 | theDisconnectedListSurvivesARelaunch | `monitors::disconnected_list_persists_by_uuid` | Dd | S14 |
| 8 | aRealDisplayDisconnectsAndComesBack | device step M6 (needs a real display) | Dev | S14 |

### MenuRenderTests.swift (11)

| # | Flowbar test | Muster replacement | Crate | Slice |
|---|---|---|---|---|
| 1 | rendersTheDisplaySectionAgainstTheLiveHardware | `menu::monitors_projection_from_status` (Rust) + `MenuPanelSnapshotTests.rendersMonitorsFixture` | AC, SW | S16, S17 |
| 2 | rendersTheMLLMSection | **Dropped**: Flowbar's MLLM section is not part of D4 | — | — |
| 3 | everyMenuBarSymbolExists | `StatusIconTests.everyModeAndBadgeGlyphExistsAndDiffers` (menu-bar-ui §2.3) | SW | S17 |
| 4 | theWholePanelBuildsWithoutTrapping | `MenuPanelSnapshotTests.buildsEveryFixtureViewModel` | SW | S17 |
| 5 | theWholePanelReservesHeightForItsSections | replaced by Rust caps: `menu_bar::caps_rows_and_counts_more` | AC | S15 |
| 6 | rendersThePermissionsPanel | `menu::permission_rows_projection` + `MenuPanelSnapshotTests.rendersPermissionFixture` | AC, SW | S16, S17 |
| 7 | rendersEveryNoticeTone | Swift only: `MusterTokensTests` (every `Tone` maps to a foreground) + every tone rendered in the `MenuPanelSnapshotTests` fixtures | SW | S17 |
| 8 | theWholePanelDrawsTopToBottom | `MenuPanelSnapshotTests.wholePanelLaysOutTopToBottom`: lays out the whole panel from a fixture in an offscreen `NSHostingView`, asserts a non-trivial height (lower bound) and the §3.1 section order, which stays fixed presentation in Swift (menu-bar-ui §3.1) | SW | S17 |
| 9 | resizingKeepsTheTopEdgeWhereItHangsFromTheMenuBar | `PanelFrameTests.resizeKeepsTopEdge` (pure frame function of the `NSPanel` host) | SW | S17 |
| 10 | subPointDifferencesLeaveTheWindowAlone | `PanelFrameTests.subPointDifferenceDoesNotResize` | SW | S17 |
| 11 | anOversizedPanelShrinksToItsContent | `MenuPanelControllerTests.oversizedPanelShrinksToContentKeepingTopEdge` (integration test on the real `NSPanel` host: opened at an oversized frame, its content height equals the hosted view's fitting height within 1 pt and `frame.maxY` does not move) + `PanelFrameTests.clampsToVisibleFrame` | SW | S17 |

### New tests with no Flowbar counterpart (selection)

- **D, clean-room** (S2): the input-spec R139 items 1–7, 10 and 11.
- **D, clean-room** (S3): R139 items 8, 9, 12–24 and 26–35 (`sim` feature). The UC 18 row names suggested tests; the CR brief names only the Flowbar test, and the CR author chooses the names.
- **PL, clean-room** (S4): R139 item 25 (`ffi_layout`) and the shim tests R140 items 1–16 (`DeskInputTests.m`).
- **M** (S1): `quiet::no_ddc_near_lock_unlock_wake`, `quiet::no_timer_reads`, `restore::commit_before_change`, `outcome::locked_refuses_dim_defers_only_ddc_restore`, `restore::second_dim_keeps_original_level` (hardware and gamma paths), `restore::slider_entry_does_not_block_dim_save`.
- **D, open** (S5): `doc::inventory_authority`, `doc::lww_converges`, `doc::lamport_ceiling_and_author_length_rejected`, `doc::owner_restart_with_lower_rev_replaces_cache`, `doc::auto_rearrange_keeps_applied_layer`, `doc::only_apply_replaces_applied`, `run::epoch_change_kills_old_streams`, `run::chord_writes_inactive`, `run::resume_mints_new_epoch`, `run::resume_writes_above_highest_seen_stamp`.
- **muster-core** (S6): `policy::desk_exempt_from_allow_locked_control`, `policy::desk_rights_independent`, `policy::pointer_placement_only_when_locked_and_input_granted` (allowed locked with `input`; refused unlocked, covered, or without `input`), `policy::desk_denied_without_host`, `policy::desk_arms_need_run_active`.
- **Dd** (S6): `set_policy_preserves_desk`.
- **PL** (S7): `session_signals::maps_every_notification` (with which power messages are acknowledged), `session_signals::registers_once_and_stops`, `session_signals::poll_edges_from_injected_reader`.
- **Dd** (S8): `admission::check_order`, `admission::locked_is_pointer_only`, `admission::covered_is_unavailable`, `admission::remote_controlled_refused`, `old_peer_ack_then_drop_marks_incompatible`, `replaced_connection_releases_and_resyncs`, `relay_path_refused_unless_allowed`, `pinned_layout_until_next_enter`, `take_back_revokes_with_released`, `desk_service::doc_and_run_from_peer_without_entry_ignored`, `desk_service::invite_from_candidate_without_entry_kept_pending`, `desk_service::late_admit_after_enter_timeout_frees_seat` (an `Admit` delayed past the timeout: the seat is free within one RTT, `desktop_occupancy` cleared, the next `Enter` admitted), `desk_service::same_source_enter_replaces_own_admission`, `desk_service::stale_generation_heartbeat_ends_admission`, `desk_service::input_stream_before_hello_reply_parked`, `unknown_frame_variant_ignored`, `unknown_role_stream_reset_without_penalty`, `desk_service::resume_only_previous_target_after_reconnect`, `desk_service::hand_split_display_returns_after_replug`, `desk_service::diagnostics_percentiles_from_sim_schedule`.
- **Dd** (S9): `desk_service::update_deferred_while_sending_or_occupied` (the unattended lease is `BUSY`, the attended lease is granted), `desk_service::parked_visitor_stops_deferring_after_idle`, `desk_service::flowbar_input_helper_blocks_arm`, `desk_service::release_all_before_will_sleep_ack`.
- **Dd** (S10): `desk_service::remote_replace_revokes_visitor_before_bind` (`release_all`, generation + 1 and `Revoke{REMOTE_CONTROLLED}` all precede the engine bind), `desk_service::remote_replace_without_release_ack_fails_closed` (paused clock: no acknowledgement in 2 s, the admission ends and Remote does not bind), `desk_service::remote_replace_after_admission_changed_answers_changed`, `desk_service::visitor_refused_while_remote_holds_seat` (including the wait before the bind), `desk_service::remote_capture_clears_when_request_stream_drops`, `desk_service::lock_then_will_sleep_within_delay_does_not_spread`, `desk_service::lock_without_power_change_spreads_after_one_second`, `desk_service::lock_while_locked_use_stopping_not_shared`, `desk_service::no_lock_request_without_feature_bit`.
- **D, Dd** (S11): `clipboard::header_epoch_and_run_active_fence`, `desk_service::clipboard_stops_on_pause_and_chord` (sender and receiver halves, a transfer in flight, a stale epoch, the helper stopped), `desk_service::no_clip_stream_without_feature_bit`.
- **Dd** (S12): `monitors::helper_stopped_before_cover`, `monitors::helper_hang_killed_and_restore_reported`, `monitors::ddc_transaction_log_records_every_request`, `monitors::flowbar_brightness_sync_shows_conflict`.
- **Dd** (S13): `monitors::chord_restores_only_own_dim`, `monitors::cross_requester_dim_keeps_original_level` (Mac-A's chord no longer restores after Mac-C's dim), `monitors::retry_after_partial_failure_keeps_saved_level`, `monitors::arrival_order_not_id_order` (ids in reverse order, one `u64::MAX`), `monitors::requester_counter_reset_restore_applies`, `monitors::restore_undoes_other_requesters_dim`, `remote_set_level_refused_while_locked`, `restore_deferred_under_cover_then_applied_on_release`, `restore_own_dim_after_displays_revoked`, `restore_of_other_requesters_dim_needs_displays`, `monitors::remote_group_updates_after_peer_change`, `monitors::remote_watch_cancelled_on_displays_revoke`, `monitors::panel_open_rereads_remote_display_services_without_ddc`.
- **AC** (S15): `menu_bar::ambient_watch_survives_background`, `menu_bar::feed_survives_background_while_main_list_watches_all`, `menu_bar::feed_survives_filter_change`, `menu_bar::open_feed_only_session_opens_chat`, `menu_bar::open_after_background_opens_chat`, `menu_bar::open_from_panel_uses_same_draft_key`.
- **Dd, PL** (S19): `login_handoff::guard_matrix` (flag off and app running both write the record; a later check in the same session does not launch; a hand-off launch in flight; an app pid present but not ready), `handoff::open_arguments_login`, `handoff::reopen_queued_during_windowless_launch`.
- **D, Dd** (ADR 0449; one `muster-cli` test): `wire::tests::heartbeat_hold_round_trips`, `engine::tests::rtt_sample_leaves_out_the_peers_hold`, `engine::tests::enter_timeout_is_twice_the_rtt_within_bounds`, `engine::tests::source_exit_entering_waits_for_its_deadline`, `desk_service::heartbeat_rtt_is_the_round_trip`, `desk_service::first_heartbeat_at_link_up`, `desk_service::old_peer_heartbeat_gives_no_rtt`, `desk_service::implausible_hold_is_ignored`, `desk_service::unanswered_enter_times_out_not_link_lost`, `desk_service::slow_path_enter_waits_at_most_a_second`, `desk_service::old_peer_slow_admit_is_admitted`, `desk_service::enter_into_a_silent_mac_is_a_lost_link`, `desk_service::waiting_for_the_peer_to_allow`, `muster-cli` `desk::tests::entry_waits_for_the_peer_to_allow`.
- **D, Dd** (ADR 0451; two `muster-cli` tests): `arrange::place_tests::place_single_displays_on_every_side`, `place_mac_b_on_every_side_of_mac_a`, `place_mac_a_on_every_side_of_mac_b`, `place_follows_the_other_desk_frame`, `place_uses_the_anchor_named`; `doc::tests::solo_layouts_converge_with_the_lower_id_native`, `lone_mac_rearranges_to_native`, `refused_newer_solo_layout_keeps_the_held_pair`, `place_on_every_side_in_both_orders`, `place_falls_back_to_the_main_display`, `place_refusals`, `placement_survives_display_changes`, `placement_holds_until_a_concurrent_rearrange_undoes_it`, `flag_or_name_change_needs_no_rearrange`; `desk::mac::tests::inventory_carries_built_in`, `desk::mac::tests::paused_hotplug_is_reported`; `desk::engine::tests::placement_guard_judges_only_unseen_rearranges`; `desk_service::place_reaches_both_macs_at_once`, `desk_service::new_layout_sends_status_again`, `desk_service::placement_guard_places_again_only_over_an_unseen_rearrange`, `desk_service::status_tiles_carry_native_rectangles_and_built_in`, `desk_service::pair_layout_converges_whatever_lamport`, `desk_service::threaded_paused_hotplug_reaches_peer`; `muster-cli` `desk::tests::desk_place_takes_one_side`, `desk::tests::layout_prints_in_this_macs_coordinates`.

---

## 12. Implementation slices

`desk-plan.md` is canonical: it holds each slice's files, Flowbar tests, narrow and full checks, unverified items and device steps. This section is its summary.

### Numbering

- D8 sets the floor at 0417. The owner reserved **0421–0441** for these slices (S1 = 0421 … S21 = 0441), one ADR per slice; S1's ADR is the umbrella design record.
- In use on 2026-12-09: 0417 merged on `origin/main` (`6f4a3db5`, hourly desktop updates); 0418, 0419 and 0420 on local branches, 0420 by the Android 16 KB page-size ADR. That collision moved the desk block to 0421–0441 (desk-plan §3.1).
- Numbers stay provisional. Before opening and merging each PR the coordinator runs the collision scan in `desk-plan.md` §0.2, which covers `refs/heads` and `refs/remotes/origin` and de-duplicates paths before comparing numbers. `scripts/check-adr.sh origin/main` only checks that the diff adds or changes an ADR record; it is not a numbering check. A merged ADR keeps its number; a branch ADR moves later and says which number it moved from.

### Clean-room partition

Slices S2–S4 are clean-room (input-spec R1, R3, R7). Their authors read only `DESK_INPUT_SPEC.md`, the owner decisions D1–D12 as a plain list, the Flowbar MIT files allowed by R2, Muster's code and ADRs at a pinned pre-S1 snapshot (read with `git show <snapshot>:<path>`) plus the merged CR modules of earlier CR slices, and Apple documentation. They never read this document, `menu-bar-ui.md`, `desk-plan.md`, the umbrella ADR (which also records the decisions), any open slice's ADR or files, or the uncommitted research notes, proposals and quarantined material behind the design. The coordinator briefs them with requirement numbers, file paths, Flowbar test names and commands only, and makes every shared-registry edit itself (`desk-plan.md` §0.3).

### The slices

| Slice | ADR | Author | Scope | Depends on |
|---|---|---|---|---|
| S1 | 0421 | open | Umbrella design ADR; `muster-monitors` pure crate; `docs/third-party/flowbar-MIT.txt`; layer edges | — |
| S2 | 0422 | clean-room | `muster-desk` foundation: geometry, event, keymap, validate, rate | — (merges after S1) |
| S3 | 0423 | clean-room | `muster-desk` engine: modes, crossing, arbitration, held, chord, Secure Input, lock policy, click, scroll, interruptions, readiness, `sim` | S2 |
| S4 | 0424 | clean-room | macOS input adapter: `desk_input.rs`, `DeskInput.{h,m}` | S3 |
| S5 | 0425 | open | `muster-desk` open modules: `arrange`, `doc`, `run` | S2 (merges after S3) |
| S6 | 0426 | open | Receiver-owned grants (`Input`, `PointerPlacement`, `Clipboard`, `Displays`), `TargetState.host`/`.covered`, `Policy.desk = 10`, `DeskRequest` 346 grant and invite ops, `Event` 346 | — |
| S7 | 0427 | open | `session_signals.rs` on its own run-loop thread | — |
| S8 | 0428 | open | `desk.v1` wire and service with a fake adapter (not advertised); desk gate at `Hello`; feature bits; `admission`; diagnostics; cfg gates; `muster desk` CLI | S3, S5, S6 |
| S9 | 0429 | open | macOS desk wiring: real adapter, `desk.v1` advertised, availability, permission rows (`DeviceState` 22, 23; `Request` 348), Flowbar Universal Control guard, update deferral | S4, S7, S8 |
| S10 | 0430 | open | Locked targets, Locked Use fence, lock-together wiring, self-lock ledger, Remote exclusion | S9 |
| S11 | 0431 | open | Clipboard | S8 (S9 for devices) |
| S12 | 0432 | open | Monitors helper with a DDC worker, local brightness, cover coexistence, `MonitorsRequest` 347 local ops, `Event` 347, Flowbar brightness-sync notice | S1, S7 |
| S13 | 0433 | open | Desk-wide dim and restore, remote monitors RPC and watch, `Access::DeskRestore`, `monitors.v1`, chord restore, `muster monitors restore` | S6, S9, S12 |
| S14 | 0434 | open | Display disconnect and reconnect | S12 |
| S15 | 0435 | open | app-core menu bar summary and ambient catalog feed (`ViewModel` 372, `Intent` 372, 373) | — |
| S16 | 0436 | open | app-core desk and monitors projections (`ViewModel` 370, 371, 373; `Intent` 370, 371, 374), i18n | S8–S15 |
| S17 | 0437 | open | Status item, panel, `MusterTokens` | S16 |
| S18 | 0438 | open | Settings pages, arrangement sheet, Access mirror | S17 |
| S19 | 0439 | open | Login launch (`Request` 350, `DeviceState` 24, `Intent` 375); honours 0405, extends 0185 | S7, S17 |
| S20 | 0440 | open | Parity record and Flowbar retirement (docs) | S1–S19 |
| S21 | 0441 | open | **Conditional** motion datagram (tag 0x02) | S9 and a failed A13 threshold |

### Dependency order

```
S1 ─────────────────────────────┬──────────────→ S12 ─→ S13, S14
S2 → S3 → S4 ─────────────┐     │ (S7 also → S12)
S2 → S5 (merges after S3) ┤     │
S6 ───────────────────────┴→ S8 → S9 (with S4, S7) → S10
                              S8 → S11
S6, S9, S12 → S13
S15 ; S8–S15 → S16 → S17 → S18
                       S17, S7 → S19
S1–S19 → S20 ; S21 only after a failed A13 threshold
```

S1, S2, S6, S7 and S15 can start in parallel.

---

## 13. Device acceptance (owner only: at least 2 Macs, A and B; C optional; at least one external display, one with DDC and one without)

Every step runs on the installed, signed build with `musterd` from the system LaunchAgent. The input adapter's own steps are D1–D25 in `DESK_INPUT_SPEC.md` §8.3. They are not repeated here.

**Desk**
- **A1.** Fresh install on A and B. Grant Accessibility to musterd.
  - Record whether a filtering keyboard tap also needs Input Monitoring (OPEN-7), and which identity each privacy pane lists.
  - Readiness must arrive within 5 s (R143).
  - With no command run, `muster desk status` reads `sharing: on (default)` on both Macs, and nothing arms until a Mac is added (ADR 0450).
  - `muster desk sharing off` on B reads `sharing: off` and survives a musterd restart (`launchctl kickstart -k`) and a reinstall of the same build; `muster desk sharing on` turns it back on, now reading `sharing: on`.
  - With Flowbar's Universal Control connected on A and no choice made there, A reads `sharing: off (flowbar connected)` within 2 s. After Disconnect in Flowbar it reads `sharing: on (default)` again, with no command run. After `muster desk sharing on` on A, connecting Universal Control again reads `off (stopped: flowbar)`, and that stays until `sharing on` once it is disconnected.
- **A2.** With sharing on on both Macs, on A, add B.
  - Before B allows A: A's `muster desk status` shows B available and "waiting for Mac-B to allow this Mac" (`rights_for_you.input` false); A's pointer stops at the shared edge; A's diagnostics show no crossing to B, and A's capture is not armed while B is its only peer; B lists A's invite. (With B's sharing off, B shows paused, and the line asks Mac-B to turn sharing on and, if it has not, to allow this Mac.)
  - B's approve sheet grants A only, shared, with no toggles (ADR 0455). With C paired to A, C stays a wall on B and is listed as a candidate.
  - After B allows A, crossing works within 1 s with no command on A.
  - Declining leaves no entry.
  - `NOT_MEMBER` and `NOT_GRANTED` themselves are covered by `desk_service::waiting_for_the_peer_to_allow`, not by this run.
- **A3.** Cross A→B→A 50 times at both edges.
  - No stuck keys and no lost clicks.
  - Record `muster desk status --json` fields `LinkDiagnostics.crossing_ms` and `.enter_admit_ms` (p50/p99/max), `.motion_interarrival_ms` p99, `.rtt_us` and `.path` (§4.4). Since ADR 0449 `rtt_us` is the true round trip (about 0.3–2 ms on a Thunderbolt bridge); before it, readings of 0.3–1 s included the peer's heartbeat interval.
- **A4.** With C: build an interleaved three-Mac arrangement, then hotplug an external display on B. The arrangement re-arranges and the desk resumes. Also with B's sharing off: the hotplug reaches A's and C's layouts within 2 s, with no restart (ADR 0451, A19).
- **A5.** Busy rules:
  - B's own mouse takes B back from A while B is Home; B's Take Back button does the same;
  - A and C pushing into B together: the second is refused;
  - holding Shift on B blocks an idle takeover.
- **A6.** Sending while receiving (R145): A's stream on B while B sends to C; B cannot enter its own screens until A leaves.
- **A7.** Lock B, then move A's pointer onto B.
  - The cursor is placed on B, and typing on A reaches nothing on either Mac.
  - Unlocking B gives full input after `Enter` again.
- **A8.** Start Locked Use on B while A is sending to B.
  - The inhibit is acknowledged within 2 s and A is pushed Home.
  - B is unavailable under the cover.
  - With lock-together on, B's relock does not lock A.
- **A9.** With lock-together on both Macs, lock A by hand: B locks, about 1 s later (`LOCK_SHARE_DELAY`). Then let Locked Use relock A: B does not lock. Close A's lid: A sleeps and B does not lock (§5.11).
- **A10.** Press ⌃⌥⇧X while sending.
  - Control returns home.
  - The desk stops and does not auto-resume. B shows that A stopped the desk, and Resume on B starts it again.
  - A desk-wide dim that A requested is restored.
- **A11.** Run `kill -9` on musterd on B while A holds Command on B. After launchd restarts musterd, no modifier is stuck (R144, D22).
- **A12a.** Thunderbolt (ADR 0452). Join A and B with a Thunderbolt cable, both on Wi-Fi too and both `auto`.
  - `muster desk status` on each shows the lane up on the Thunderbolt Bridge, learned, and each link's carrier is the bridge.
  - Hold a key on B from A and pull the cable: A comes home within about 0.15 s, nothing stays down on B, and both read B or A unavailable with `INTERFACE_DOWN`; input does not continue over Wi-Fi.
  - Plug it back in: the desk is usable within 5 s of the link passing traffic.
  - `muster desk options --interface auto` on A, then pull the cable: the pair uses Wi-Fi.
  - Restart musterd on B with the cable out: the pair uses Wi-Fi until the cable is back.
- **A12b.** Force the relay path (block the LAN) under `muster desk options --interface peerlink` on both Macs.
  - `Enter` is refused with `RELAY_PATH` until B allows relay.
  - Measure the latency over relay.
  - Replace the connection (toggle Wi-Fi) mid-stream: nothing is stuck, and no stale frame acts.
- **A13.** Run `muster desk status --json --reset`, measure a quiet baseline, reset again, then measure while a vnet bulk transfer runs. Compare `motion_interarrival_ms.p99` (125 Hz motion), the one-way estimate (`rtt_us`/2 + `one_way_variation_ms.p99`) and `crossing_ms`. These are the decision input for S21 (§4.5). Both Macs run ADR 0449 or later: an older peer's `rtt_us` reads 0.
- **A14.** Clipboard across three Macs: text, RTF, PNG, and an 8 MiB item.
  - There is no echo.
  - Concealed (password manager) copies are not sent.
  - Record any pasteboard privacy prompt and the identity it names.
- **A15.** Start Remote viewer capture on A. A's edges become solid. Releasing capture restores crossing. Start capture again and force-quit Muster.app (`kill -9`): A's edges reopen.
- **A16.** Updates while sharing (S9): an unattended update is deferred on A while A sends to B, and on B while A is on it; it installs within about a minute after A returns Home. With A's pointer parked on B and no input for 5 min, B's update is no longer deferred.
- **A17.** Remote over a desk visitor (S10): while A is on B, holding Shift, open Muster Remote to B from a phone.
  - The viewer shows Remote's takeover prompt naming A. Declining leaves A on B.
  - Confirming Replace ends A's session first: A goes Home and shows that B is controlled with Muster Remote, no key or button stays down on B, and only then do Remote's picture and input start.
  - While Remote holds B, A's pointer stops at B's edge (`REMOTE_CONTROLLED`). After the viewer disconnects, A can enter B again.
- **A19.** Live displays while paused (ADR 0451). Run it twice: with `muster desk sharing off` on B, and again after a chord stop.
  - One at a time: plug a display into B; change one of B's displays' "Looks like" size; drag B's external display in System Settings › Displays; unplug it.
  - After each change, A's `muster desk status` shows B's new displays in its layout within 2 s, under a new revision, with no restart of either musterd.
  - Turning sharing on (or Resume) afterwards writes no new revision.
- **A20.** Placement (ADR 0451). A and B each have a built-in display and one external display, and neither has been placed before.
  - Add each Mac on the other and record the automatic placement both print (`muster desk status`, layout in that Mac's coordinates). It is a starting point only: either side is acceptable.
  - Adjust it with one `muster desk place` run on either Mac, for example `muster desk place Mac-B --right-of Mac-A`. Both Macs print the new layout within about 150 ms.
  - Cross both shared edges, between the built-in displays and between the external displays, both ways.
  - Re-arrange: `muster desk place Mac-B --left-of Mac-A`, then an above-right arrangement through `muster desk layout --apply FILE`. After each, both Macs print the same layout, and both shared edges cross both ways.
  - Then a hotplug on B, a "Looks like" change on B and a change of B's arrangement in System Settings each keep B where it was placed, on both Macs, within 2 s.

**Monitors**
- **M1.** Use per-display sliders on the built-in display (DisplayServices), an external DDC display and an external non-DDC display (gamma). Each read-back verifies; DDC is written only on release.
- **M2.** Move a DDC slider during lock, unlock and wake. It passes when all of these hold:
  - **Deferral.** The helper's DDC transaction log (§7.2) shows no request while the console is locking, locked or unlocking, and none within the §7.3 settle window after an unlock, a wake or a reconfiguration.
  - **No display change.** Within 5 s after any logged Muster DDC request, the reconfiguration callback sees no display removed and re-added and no ID or UUID change (the event ADR 0222/0223 counted as a lost cover).
  - **Kernel log, as evidence.** Counts of `DCPAVControllerProxy::validateMessage` failures and `handleUnplugEvent` in the 5 s windows after Muster requests are recorded against an equal-length baseline run with "Use DDC/CI" off. The step fails only if `handleUnplugEvent` clearly exceeds the baseline rate.
- **M3.** Gamma-dim a non-DDC display, then start Locked Use.
  - The helper exits before the cover.
  - The cover verifies black.
  - After release and 3 s steady, the dim is reapplied.
- **M4.** Run Dim desk from A with B and C granting displays.
  - Per-Mac outcomes are shown.
  - A locked C refuses the dim.
  - Restore desk restores B, and restores C after it unlocks.
  - Dim desk from A while B is unlocked, lock B, then Restore desk on A: B's gamma display shows the lock screen at once, and its DDC display restores 3 s after unlock.
  - Start Locked Use on C during a desk dim, then Restore desk from A: C's restore completes after the cover is released.
  - Dim from A, then from C, then Restore from B: every display returns to its level before A's dim.
- **M5.** Run `kill -9` on `muster-panel --monitors` while a DDC display is dimmed. On the helper's restart the record restores the level.
- **M6.** Disconnect and reconnect an external display.
  - The last active display is refused.
  - The list survives a musterd restart.
  - A logout brings the display back (`.forSession` scope); its entry is gone after the first list (ADR 0434).
  - A reboot brings the display back.
  - With the built-in display disconnected, unplug the external one. Record whether the built-in display comes back by itself; if it does not, press a key now and then: it comes back about 30 to 40 s after the first press (ADR 0448, device steps there).
- **M7.** Chord after a desk-wide dim restores only A's own dim. A dim requested by B stays.

**UI**
- **U1.** Log out and in.
  - musterd opens the app with `--launched-at-login`, and no window appears (macOS 14 and 15 or later, device step T4).
  - `kickstart -k` of musterd does not relaunch a quit app, and does not start a second instance of a running app.
  - Turn "Open at login" off and log out and in: nothing launches, and `app.login_launched` is written. Turn it on, quit the app and `kickstart -k` musterd: no launch.
  - Click the Dock icon while the login `open` runs, and again just after the app process appears: exactly one Muster.app process, one window, one status item, and musterd's record is BackgroundOnly afterwards.
  - If the gate shows at login (service needs setup), the status item shows the needs-setup state and opens the window (menu-bar-ui §2.1).
- **U2.** Close the main window.
  - The panel's attention and working rows keep updating for 10 min.
  - An offline host shows as unconfirmed.
- **U3.** Check every icon base × badge state and the panel's resize behaviour under the menu bar, in English and Simplified Chinese.
- **U4.** Turn the status item off in Settings: the Dock icon and window remain, and turning it back on restores the item.

---

## 14. Risks and open questions

1. **Pointer feel over reliable streams.**
   - Risk: head-of-line blocking under loss could make motion stutter.
   - Mitigations: coalescing, priority and a separate input stream.
   - Fallback: S21, decided by A13.
2. **Input Monitoring attribution (OPEN-7).**
   - If a filtering tap needs Input Monitoring and the pane lists musterd separately, onboarding gains one more row.
   - `restart_required` covers the per-process cache (R104).
3. **Injection source state (OPEN-2).**
   - It decides whether injected input resets idle and the ADR 0115 counters (R95, R147).
   - Fallback: `IOPMAssertionDeclareUserActivity`.
4. **The release chord (OPEN-6, resolved by owner decision 11).** ⌃⌥⇧X is the only release chord; ⌃⌥⌘Esc is not one. ⌃⌥⇧X is shared with Remote (ADR 0349), which is safe only because the chord matches only while suppressing (R88).
5. **Pasteboard privacy on macOS 26 and later.**
   - `muster-panel --desk-pasteboard` is spawned by musterd with ordinary responsibility, like the other panel modes, so any prompt or grant is expected to go to musterd's responsible identity (the Muster bundle per ADR 0125/0128, or musterd's own entry if A1 shows that), not to `muster.panel`. Background reads may still prompt or be blocked (A14 records the identity shown).
   - The fallback is reads in the app process. It likely shares the same Muster-bundle grant, so its value is that the app is in the foreground, not a different privacy entry; clipboard sharing would then follow the app's lifetime.
   - `responsibility_spawnattrs_setdisclaim` is a measured alternative only if A14 shows the ordinary spawn is blocked.
6. **Private frameworks.**
   - DisplayServices and the display configuration call are private. `IOAVService` I2C is undocumented.
   - Each is resolved with `dlsym` and degrades to the next method (`DD 1` checks the symbol).
   - A macOS update can remove one at any time.
7. **Gamma interaction with ColorSync, Night Shift and True Tone.** A scale on the live table can be undone by ColorSync. The verification and `gamma_applied = false` path covers this, but frequent reapplication may flicker (M3).
8. **The desk-wide run register.**
   - In v1 only the chord stops the desk, and Resume restarts it (§5.9). Resume widens nothing, because `enabled` is local.
   - The panel's switch is per Mac. There is no desk-wide Pause or Start (menu-bar-ui Q3).
   - Decided (owner decision 12): no desk-wide Pause in v1; the chord stops the desk and Resume restarts it.
9. **Membership as a pair component.** A Mac reachable only through another Mac appears in the layout as a wall until its own owner grants input. The editor must explain this. An alternative is to show only directly paired Macs.
10. **Login hand-off timing.** `open` from a LaunchAgent early in login can fail until Launch Services is ready. The 60 s retry covers it. If U1 fails, use the `SMAppService.mainApp` fallback, which supersedes ADR 0405:16 in part.
11. **Stale frames after a replacement.** The slot design avoids `Node::is_current`. If A12 shows a stale frame acting, making `is_current` public is a one-line muster-net change with its own ADR.
12. **ADR numbering.** 0418–0420 are held by other branches (0420: the Android 16 KB ADR), so the desk block is 0421–0441. Re-run the `desk-plan.md` §0.2 scan before each merge.
13. **Field number races.** `Request` 346–348 and 350, `Event` 346–347, `DeviceState` 22–24, `Policy` 10, `ViewModel` 370–373 and `Intent` 370–375 can be taken by sibling branches. Recheck `origin/main` and open branches before each schema slice merges.
14. **Remote and desk visitors (owner decision 10).** Remote may replace a desk visitor; a desk visitor never replaces Remote. A Remote viewer that meets a visitor gets Remote's existing takeover prompt; on REPLACE musterd revokes the visitor first (`release_all`, generation + 1, `Revoke{REMOTE_CONTROLLED}`) and binds the Remote engine only after the desk acknowledges the release, failing closed after 2 s (§5.5, S10). While Remote holds a Mac, a desk `Enter` gets `REMOTE_CONTROLLED`. Risk: a desk actor that cannot acknowledge makes Remote's takeover fail until it recovers; the visitor is still revoked, and the person at the target can always take the Mac back (own mouse, Take Back, chord). A desk occupant defers unattended updates only while its input is recent or held (§5.5), which extends ADR 0417's deferral set.
15. **Relay default.** `allow_relay = false` makes a desk across sites unusable until each target allows it. This is intended for latency and privacy; the owner accepted the default (decision 12).
16. **Old Flowbar installs** (D2). There is no interop, and Flowbar stays installed where it hosts the MLLM gateway. Running Flowbar's Universal Control and Muster's desk on one Mac would mean two taps. S9 makes musterd refuse to arm, and stop the desk, while Flowbar's input helper runs: a `FlowbarInput` process inside a bundle whose identifier is `local.flowbar.Flowbar` (Flowbar's only tap and injector; it runs only while Flowbar's desk session is connected). It re-checks at every arm and resume, and the refusal says "Disconnect Universal Control in Flowbar", not "quit Flowbar". S12 shows a Displays conflict notice and skips desk-wide and automatic writes while Flowbar runs with `followBuiltInBrightness` on. S20 retires Flowbar's Universal Control and Displays roles: Disconnect in Flowbar (which persists `reconnectOnLaunch = false`), turn off brightness sync, and keep the app and its login item on Macs that serve MLLM.
17. **Clean-room partition.** This document, `menu-bar-ui.md` and `desk-plan.md` derive from material that R3 forbids clean-room authors to read. A brief that quotes them taints the slice. The coordinator writes S2–S4 briefs from `DESK_INPUT_SPEC.md` requirement numbers only, and S2–S4 PR reviews by open authors may not feed text back into those branches.
18. **Privacy-pane attribution.** `DESK_INPUT_SPEC.md` R102 says the input grants are attributed to the Muster bundle. Today Accessibility is granted to musterd (`DesktopSetupView.swift:59-67`, signed `dev.linsheng.musterd` at `project.yml:105`), while Screen Recording belongs to the bundle (ADR 0125). A1 and D1 record which identity each pane lists. The permission rows and the Settings copy follow that measurement, and the owner decides whether R102 is amended.
19. **Session signals are new.** musterd has no sleep, wake or screens-asleep observer today. `session_signals.rs` runs its own thread with a `CFRunLoop`: the IOKit power port, a ~250 ms poll of `lock::session_state()` and `CGDisplayIsAsleep`, and `notify_register_dispatch` for login and console changes (§3). Distributed and `NSWorkspace` notifications are not used as the source of truth, because they arrive only on a main run loop and not at all in unbundled runs. The poll makes lock edges up to ~250 ms late, which §7.3 accounts for. A missed wake leaves the desk unavailable until the next poll or the one-second inventory re-read (R73).
20. **Secure Input reverses a Flowbar choice.** Flowbar commit `b6b9af0` ("Stop pausing sharing for macOS Secure Input") deliberately kept sharing while Secure Input was on, reporting it only in diagnostics. R133 makes the source's edges solid instead. The owner kept R133 (decision 9), so the reversal is deliberate and is recorded in the S20 parity record.
21. **Stamp authenticity.** `LayoutStamp`/`RunStamp` authors are not authenticated (§4.8). Within the gate (a candidate with an entry here) a member can still write a high lamport or stop the desk, and the stop is shown as delivered by that peer. Signing stamps with the author's roster device key would make attribution end-to-end; it is a later hardening.
22. **Two locked Macs.** A locked source is pointer-only and a locked target accepts only placement, so two locked Macs have no destination for each other (Flowbar test 18 shared the same limit). Accepted by the owner (decision 12).
