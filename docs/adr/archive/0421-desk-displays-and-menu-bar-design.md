# ADR 0421: Keyboard-and-mouse sharing, display brightness and a menu bar panel move from Flowbar into Muster

> **Clean-room slices S2–S4: do not read on.** Their authors and reviewers work only from their brief and the sources input-spec R3 allows; this record derives from material R3 forbids them.

- Date: 2026-12-09
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; design recorded and the pure `muster-monitors` crate added,
  source and narrow checks only; the coordinator's full checks and all device
  acceptance pending)
- Domain: desk
- Related: [desk-and-displays.md](../../architecture/desk-and-displays.md) (§3.6.6),
  [menu-bar-ui.md](../../architecture/menu-bar-ui.md) (§3.6.7),
  [desk-plan.md](../../architecture/desk-plan.md) (§3.6.8),
  [DESK_INPUT_SPEC.md](../../DESK_INPUT_SPEC.md) (added by slice S2),
  [flowbar-MIT.txt](../../third-party/flowbar-MIT.txt);
  honours [0405](0405-macos-launchagent-local-install-and-autostart.md);
  extended by later slices: [0084](0084-keep-awake-menu.md),
  [0185](0185-the-daemon-hands-launch-requests-to-the-app.md),
  [0411](0411-working-turn-elapsed-time-and-tokens.md),
  [0417](0417-hourly-desktop-updates-and-phone-update-reminder.md);
  cites [0103](0103-visible-tabs-and-provider-aggregation.md),
  [0104](0104-three-category-session-catalog.md),
  [0106](0106-deepseek-harness-session-adaptation.md),
  [0115](0115-target-scoped-local-input.md),
  [0125](0125-screen-recording-is-the-bundles-and-only-a-restart-takes-it.md),
  [0128](0128-the-panel-helper-keeps-its-own-identity.md),
  [0164](0164-the-daemons-main-thread-serves-the-window-server.md),
  [0222](0222-locked-use-dims-displays.md),
  [0223](0223-locked-use-blackens-displays-with-a-gamma-table.md),
  [0227](0227-system-launchagent-startup-gate-and-full-restart.md),
  [0346](0346-desktop-control-includes-the-keyboard.md),
  [0349](0349-remote-key-forwarding-and-input-capture.md),
  [0366](0366-session-list-activity-and-client.md),
  [0404](0404-linux-controlled-only-with-tpm.md),
  [0412](0412-display-strings-in-english-and-chinese.md)

This is the umbrella record for slices S1–S21 (ADR 0421–0441). It records the
design in ADR form; the three architecture parts above hold the detail, and
each later slice's ADR records what that slice builds and accepts. S1 itself
adds this record, the design documents, the MIT notice and the pure
`muster-monitors` crate (commit `27a1909f`, revised after review).

Numbering used here: **D1–D12** are the owner's decisions of 2026-12-09 for
this work (below). They are unrelated to the architecture's decisions D1–D14
in [§7](../../architecture/decisions.md) and to the input specification's device
steps, which are cited as "input-spec D*n*".

## Context

**Flowbar** is the owner's separate macOS menu bar app. Three of its features
are in scope:

- **Universal Control.** Several Macs act as one desk: the pointer crosses
  display edges from one Mac to the next, the keyboard follows it, the
  clipboard can follow, and locking one Mac can lock the others. An
  arrangement editor places every Mac's displays on one canvas.
- **Displays.** Per-display brightness through DisplayServices (built-in and
  Apple displays), DDC/CI (external displays) and a gamma fallback; Dim all and
  Restore across the desk; disconnecting and reconnecting a display.
- **The menu bar panel** that hosts both, next to Flowbar's MLLM gateway.

**Why they move.** Flowbar runs a second trust and transport stack beside
Muster's: its own TCP protocol on port 24804, a pairing code and shared
secret, host and port typed by hand, and a coordinator that both fresh Macs
must agree on. Muster already has device keys, the signed roster, PeerLink
QUIC with relay fallback, a daemon that holds Accessibility and posts input
for Remote, an AppKit helper with its own identity, the Locked Use gamma
cover, and Remote's takeover rules. The architecture's principles of one trust
model and one link per device pair (ARCHITECTURE.md §3.1, items 3 and 4) put
these features in Muster. Flowbar also split its control surface between the
panel and a fixed 860 × 740 window, computed per-Mac dim results without
showing them, and polled brightness every second.

**Licensing.** Muster is Apache-2.0. Flowbar's Swift app (`Sources/Flowbar`)
and its tests (`Tests/FlowbarTests`) are MIT, "Copyright (c) 2026 Sheng".
Flowbar's input helper, `Sources/FlowbarInput`, is **GPL-2.0-only and derived
from Deskflow**. Porting or translating it would make Muster's input code a
derivative of GPL code, and shipping its notices would import Deskflow's
licence obligations. The input path is therefore rewritten clean-room, and
FlowbarInput is not used at all.

## Decision

### Owner decisions (D1–D12, 2026-12-09)

1. **Clean-room input under Apache-2.0.** FlowbarInput is rewritten inside
   Muster. Nobody who writes the input specification or the input adapter
   opens `Sources/FlowbarInput/` or any Deskflow source, or reads reports
   derived from them. The specification comes from Flowbar's MIT Swift side
   and Apple's public documentation. Edge crossing, arbitration and the key
   and modifier tables live in shared Rust; the macOS shim only captures and
   injects. No Deskflow NOTICE or LICENSES text ships.
2. **Flowbar is retired** for Universal Control and Displays once Muster covers
   them. Its MLLM gateway stays in Flowbar, out of scope. There is no wire
   interoperability with Flowbar's TCP protocol.
3. **Transport is PeerLink plus the roster.** No TCP port 24804, no pairing
   code, no coordinator setting typed by the user.
4. **One menu bar panel** for sessions that need the person or are working,
   device presence, keyboard-and-mouse sharing and display brightness. The
   main window and Dock icon stay; the menu bar icon can be turned off in
   Settings; Muster.app launches at login.
5. **Macs are added one by one** from the paired roster. Each target holds a
   receiver-owned desk grant, with keyboard and mouse and clipboard as
   separate rights, revocable at any time. A locked Mac accepts only pointer
   placement, never typing. (Owner decision of 2026-12-11, [ADR 0455](0455-one-sharing-switch.md): the
   separate rights are merged into one "share" right per Mac, and the
   clipboard follows this Mac's one switch.)
6. **Brightness** moves with DisplayServices, DDC and the gamma fallback:
   per-display sliders, desk-wide dim and restore, display disconnect and
   reconnect. DDC pauses around lock, unlock and wake and while a Locked Use
   privacy cover is up. There is no 1 s Auto-sync polling.
7. **Flowbar's Swift is MIT.** Ported logic carries the notice in
   `docs/third-party/flowbar-MIT.txt`, as `orca-MIT.txt` did before, unless
   the owner relicenses.
8. **ADR numbers start at 0417.** The owner later reserved 0421–0441 after
   0418–0420 were taken by other branches.
9. **Secure Input keeps edges solid.** While Secure Event Input is on at the
   source, its edges are solid and the pointer stays home (input-spec R133).
   This deliberately reverses Flowbar commit `b6b9af0`.
10. **Remote may replace a desk visitor; a visitor never replaces Remote.**
    Remote's existing REPLACE path revokes the visitor first (all held input
    released, `Revoke{REMOTE_CONTROLLED}`) and only then binds its engine.
11. **⌃⌥⇧X is the only release chord**, the same chord as Muster Remote.
    ⌃⌥⌘Esc is not a release chord.
12. **Design approved with its defaults:** new member rights on, off, off
    (input, clipboard, displays); relay sharing off; no desk-wide Pause (the
    chord stops the desk and Resume restarts it); Dim All includes this Mac;
    Quit leaves sharing and software dims running (⌥ offers Pause Sharing and
    Quit); failed turns count as "needs you" until dismissed; Keep Awake on at
    login; no brightness Auto-sync; File › New Window removed; update deferral
    bound 5 min; two locked Macs have no destination for each other; the set
    of Macs is called "Shared Macs" (共享的 Mac).
    (Superseded for rights by [ADR 0455](0455-one-sharing-switch.md): a new member shares, which
    covers keyboard and mouse, the clipboard and displays; Add and Allow
    have no checkboxes.)

### Crates and layering (desk-and-displays §2)

- **`muster-desk`** (pure, layer 3 Services, depends on `muster-core`; later
  `muster-proto` for the wire). Clean-room modules from slices S2–S3:
  `geometry`, `event`, `keymap`, `validate`, `rate`, `source`, `target`,
  `held`, `policy`, `click`, `scroll` and the `sim` N-Mac harness behind a
  feature. Open modules from S5, S8 and S11: `arrange`, `doc`, `run`,
  `admission`, `clipboard`, `wire`.
- **`muster-monitors`** (pure, layer 3 Services, depends on `muster-core`;
  added by this slice): `control`, `ddc`, `quiet`, `restore`, `disconnect`,
  `inventory`, `outcome`. Its comments cite "architecture §*n*"; that means
  the sections of [desk-and-displays.md](../../architecture/desk-and-displays.md).
- Each layer edge lands in the slice that first needs it, in
  `src/muster/scripts/check-layers.py` and [MODULES.md](../../MODULES.md)
  together. `muster-net`, `muster-rpc`, `muster-store` and `muster-ffi` do not
  change. Both crates build and test on Linux; macOS adapters live in
  `muster-platform` and `MusterMacShim`; phones never register the services.

### Process placement (desk-and-displays §3)

- **musterd** owns the desk state machines, admission, policy, links, layout
  and the run register, on its tokio runtime plus one dedicated desk engine
  thread.
- **The input adapter** (clean-room S4) runs on its own shim threads inside
  musterd, so it uses musterd's existing Accessibility entry. Nothing new runs
  on musterd's main thread (ADR 0164).
- **Display I/O** (DisplayServices, DDC/CI, gamma, display configuration) runs
  in a long-lived `muster-panel --monitors` helper on its own main thread,
  with a serial DDC worker thread and per-operation deadlines. A gamma table
  lives only as long as its process (ADR 0223), and musterd never calls these
  APIs itself. musterd pings the helper and kills it on a miss.
- **Pasteboard I/O** runs in `muster-panel --desk-pasteboard`, alive only
  while clipboard sharing can happen.
- **Session signals** (lock, unlock, sleep, wake, screens asleep, login done)
  come from `session_signals.rs` on its own run-loop thread (S7).
- **Muster.app** only presents: an `NSStatusItem`, a non-activating `NSPanel`
  and Settings pages over Rust ViewModels. Quitting the app never leaves a Mac
  half shared.

### `desk.v1` over PeerLink (desk-and-displays §4)

- A new `desk.v1` service runs on the existing PeerLink QUIC connection,
  dispatched in `RemoteService::handle` beside `web`; muster-net's
  `ServiceHandler` is unchanged. Members advertise `desk.v1` (and `monitors.v1`
  for remote display control) in their roster services.
- **Desk gate at `Hello`.** Before any frame, the peer must be a candidate in
  the local signed roster: active, `kind == Desktop`, not controlled-only
  (ADR 0404), not this Mac, advertising `desk.v1`. Otherwise
  `Refuse{NOT_MEMBER}` and close. Phones are never candidates.
- **Streams.** A control stream per link, then input and clip streams opened
  only after the target registered the link. Feature bits in `Hello`:
  `LOCK = 1`, `CLIP = 2`, `MOTION_DATAGRAM = 4`. Heartbeats go every 250 ms
  each way while a stream is admitted or entering on the link, and every 1 s
  otherwise (desk-and-displays §4.6). They carry the admission generation;
  1 s without one carrying the admitted generation, or a stale generation,
  ends an admission and releases everything held.
- **Sender identity** is always the connection's peer, never a payload field.
- The motion datagram (S21, tag 0x02) is built only if device measurements
  miss the latency thresholds.

### Per-target admission, no coordinator (desk-and-displays §5)

Each Mac is the only arbiter of its own seat, keeping Flowbar's invariant that
a destination is exclusive. A source sends `Enter`; the target answers `Admit`
or `Refuse{reason}` after checking, in order: **link** (current, candidate,
with an entry here), **path** (direct, or relay allowed by this Mac),
**stamps** (run epoch and layout revision), **grant**, **availability**,
**occupancy** (a visitor keeps the seat until it leaves; local activity in the
last 1.5 s or anything held is `BUSY`; a Remote host session is
`REMOTE_CONTROLLED`) and **point** (inside a live panel). The layout is a
last-writer-wins register replicated by members, with each Mac authoritative
only about its own displays and an applied layer so replugged displays return.
The run register (active, epoch) is written only by the release chord and by
Resume.

### Receiver-owned grants (desk-and-displays §6)

- `Permission::Desk(DeskRight::{Input, PointerPlacement, Clipboard, Displays})`
  in `muster-core`'s policy. No roster scope grants desk; only the target's
  own `DeskPolicy` entry for that peer does, bound to the current pairing.
  Defaults for a new member: input on, clipboard off, displays off (D12).
  `PointerPlacement` is derived from `input`. (ADR 0455 replaces the three
  rights with one, `DeskGrant.share`, on for a new member.)
- `TargetState` gains `host` (so `authorize` can check the pairing) and
  `covered`.
- **Desk rights are exempt from `allow_locked_control`.** Agent Halo's locked
  control must never let keys into a locked Mac.
- **A locked target is pointer-only**, enforced at the source, at admission,
  before each batch and in the shim's last-moment gate. **A covered target**
  (privacy cover, Locked Use, blackout) is unavailable to every desk right.
- **Invites never grant.** "Add" stores the adding Mac's own entry and sends an
  `Invite`; nothing is granted on the other Mac until its owner allows the
  inviting Mac specifically. Revocation takes effect within 250 ms.
- Only `DeskRequest` writes desk grants; the Access page's whole-`Policy` save
  carries them over unchanged.

### Displays (desk-and-displays §7)

- **Control order per display:** DisplayServices, then DDC/CI VCP 0x10
  (chip address 0x37, 0xB7 behind an MCDP29xx bridge), then gamma. Every write
  is verified (DisplayServices read-back within 0.001; DDC exact read-back;
  gamma peak ratio within 0.015). Each display keeps a desired and an applied
  level.
- **DDC rules:** written only on slider release, latest wins, at least 250 ms
  apart, read at most once per display per 60 s outside verification. A
  circuit breaker backs off 30 s after a failed operation (a write, a read
  for a row, or a dim's or restore's DDC step) and switches a display to
  gamma after three failures in 10 min. Nothing asks for DDC during a
  backoff.
- **Putting levels back:** a display plugged in while musterd runs gets its
  desired level; at start and after a gamma revert only software levels go
  back, since DisplayServices and DDC levels survive restarts; and no stored
  level is put back on a display whose dim is in effect or whose restore is
  waiting. When a display leaves gamma, its software scale returns to 1.0
  before the hardware level is written.
- **Quiet rules:** no DDC read or write while the console is locking, locked
  or unlocking; until every display has been steady for 3 s after an unlock,
  wake or reconfiguration; while any display sleeps; under a cover; while a
  lock-together lock is pending. Writes queue latest-wins and reads return
  stale cached values. **No timer ever reads DDC** (D6). The DDC link resets
  recorded in ADR 0223's context are the reason.
- **The restore record** is committed before any change, captured only when
  no dim is outstanding (so a second dim never saves black), and cleared only
  by a verified restore. On a locked target, DisplayServices and gamma restore
  at once and DDC waits for the quiet window. A person's slider commit drops
  a restore still waiting (latest wins by arrival). Each persisted entry is
  decoded on its own, so one unreadable entry loses only itself. A restore
  has its own access path (`Access::DeskRestore`) so it reaches a covered
  target and survives a revoked `displays` right.
- Locked Use's gamma cover is the only gamma writer while it is up; the helper
  stops before it and reapplies 3 s after it drops.

### The menu bar (menu-bar-ui)

- An AppKit `NSStatusItem` opens a 360 pt non-activating `NSPanel` hosting
  SwiftUI. Opening it never activates the app or raises the main window.
- Every row, state, order, tone, action and announcement is a typed Rust
  projection: `MenuBarView`, `DeskView`, `MonitorsView`. Swift never branches
  on display text (ADR 0412) and never computes availability, rights, snap or
  status text.
- Sections in fixed order: attention, sessions, keyboard and mouse, displays,
  devices. At most 3 attention rows and 4 session rows. The icon shows 3 modes
  (where input goes) × 4 badges (PROBLEM › NEEDS_YOU › WORKING › none).
- The arrangement editor is a resizable sheet in Settings › Keyboard and
  mouse; Apply never pauses sharing. Grants are switches on the Mac they open.
- **Login launch** goes through musterd: it runs
  `open -n -g -a <app> --args --launched-at-login` once per login session,
  never relaunching an app the person quit, and the app opens no window for
  that flag. The app is still not a login item.

### Clean-room process and licence

- The input specification (committed by S2 as `docs/DESK_INPUT_SPEC.md`) was
  written by an agent that never opened `Sources/FlowbarInput/`, Flowbar's
  `LICENSES/` directory or any Deskflow source. It names its allowed sources
  (input-spec R2): Flowbar's MIT Swift and tests, Muster's own code and ADRs,
  Apple SDK headers and public documentation.
- **Slices S2–S4 are clean-room.** Their authors read only the input
  specification, the owner decisions as a plain list, the R2 Flowbar MIT
  files, Muster at a pinned pre-S1 snapshot plus earlier clean-room modules,
  and Apple documentation. They do not read this record, the three design
  documents, any open slice, or the research notes behind the design. The
  coordinator briefs them with requirement numbers, paths, test names and
  commands only, and makes every shared-registry edit itself
  (desk-plan §0.3).
- Because those documents are committed, every way into them is marked: a
  banner under the title of this record and of the three design documents,
  their rows in `docs/ARCHITECTURE.md`, and the pointers in
  `flowbar-MIT.txt` all say they are not for S2–S4. When S2 copies the
  specification, R3's forbidden `design/architecture.md` becomes its
  committed path and the other committed design documents are named beside
  it.
- Ported MIT logic carries a header citing
  [flowbar-MIT.txt](../../third-party/flowbar-MIT.txt), which lists every ported
  file by slice. **No Deskflow NOTICE, LICENSES or GPL text ships**, and
  nothing from FlowbarInput is copied, translated or linked.

### Protocol numbers (reserved by the design, rechecked before each merge)

`Request`/`Response` 346 `desk`, 347 `monitors`, 348
`device_request_input_monitoring`, 350 `desktop_app` (349 stays free);
`Event` 346, 347; `DeviceState` 22, 23, 24; `Policy` 10; `ViewModel` 370–373;
`Intent` 370–375. This slice changes no proto.

### Relations to other ADRs

| ADR | Relation |
|---|---|
| 0084 | Keep Awake stays in the app menu, not the panel. S19 (0439) extends it: a status item now exists, and Keep Awake is on at login. |
| 0103, 0104, 0106 | Panel session rows keep device, provider and UUID identity, never classify by title, leave the three catalog categories untouched, and reuse the row anatomy. |
| 0115 | Injected desk input counts as a person at the target, so agent guards defer while a visitor types. Intended. |
| 0125 | Screen Recording stays the bundle's; permission rows show the restart it needs. |
| 0128 | The monitors and pasteboard helpers are modes of `muster-panel`, which keeps its own identity. |
| 0164 | Nothing new on musterd's main thread; display I/O is in the helper. |
| 0185 | S19 adds a guarded login launch to the same hand-off module and queues reopens instead of dropping them. |
| 0222, 0223 | 0223 supersedes 0222. Its recorded DDC link resets set the quiet rules; its gamma cover always wins; its process-lifetime gamma table requires a long-lived helper. |
| 0227 | musterd runs from the system LaunchAgent; an adapter that needs a restart gets the existing full restart, never a SIGTERM loop. |
| 0346 | Like desktop control, the desk `Input` right covers pointer and keyboard together. It is a separate right: `desktop.mouse` never grants it, and clipboard and displays are further separate rights. (ADR 0455: one share right per Mac now covers keyboard and mouse, the clipboard and displays; `desktop.mouse` still never grants it.) |
| 0349 | ⌃⌥⇧X is shared with Remote; while the Remote viewer captures input, the desk's edges are solid. |
| 0366 | Panel rows show one Rust-projected list activity and the originating client. |
| 0404 | Controlled-only devices are never desk candidates. |
| 0405 | Honoured: the app is not registered as a login item (0405:16); musterd launches it. `SMAppService.mainApp` is only a fallback if device step U1 fails, and would need an ADR superseding 0405:16 in part. |
| 0411 | Waiting is not working: only a running turn shows progress. S15 (0435) extends it: the panel is a summary view that shows the running turn's clock, which the catalog list views still do not. |
| 0412 | All new text comes from `muster-i18n` in English and Simplified Chinese; actions are `{id, label, role}`. |
| 0417 | S9 (0429) extends the update deferral with a desk reason, bounded by input seen in the last 5 min. |

### Slices

S1–S21 are ADR 0421–0441. The numbers are provisional until each merge; a
merged ADR keeps its number. CR marks a clean-room slice. desk-plan.md is
canonical for scope, files, tests and checks.

| Slice | ADR | Author | Scope | Depends on |
|---|---|---|---|---|
| S1 | 0421 | open | This record, the design documents, `flowbar-MIT.txt`, the pure `muster-monitors` crate | — |
| S2 | 0422 | **CR** | `muster-desk` foundation: geometry, event, keymap, validate, rate | — (merges after S1) |
| S3 | 0423 | **CR** | `muster-desk` engine: modes, crossing, arbitration, held keys, chord, Secure Input, lock policy, click, scroll, interruptions, readiness, `sim` | S2 |
| S4 | 0424 | **CR** | macOS input adapter: `desk_input.rs`, `DeskInput.{h,m}` | S3 |
| S5 | 0425 | open | `muster-desk` open modules: `arrange`, `doc`, `run` | S2 (merges after S3) |
| S6 | 0426 | open | Receiver-owned grants, `TargetState.host`/`.covered`, `Policy.desk = 10`, `DeskRequest` 346 grant and invite operations | — |
| S7 | 0427 | open | `session_signals.rs` on its own run-loop thread | — |
| S8 | 0428 | open | `desk.v1` wire and service with a fake adapter, desk gate, feature bits, admission, diagnostics, `muster desk` CLI | S3, S5, S6 |
| S9 | 0429 | open | macOS desk wiring: real adapter, `desk.v1` advertised, permission rows, Flowbar guard, update deferral | S4, S7, S8 |
| S10 | 0430 | open | Locked targets, Locked Use fence, lock-together, self-lock ledger, Remote exclusion | S9 |
| S11 | 0431 | open | Clipboard | S8 (S9 for devices) |
| S12 | 0432 | open | Monitors helper with a DDC worker, local brightness, cover coexistence, `MonitorsRequest` 347 | S1, S7 |
| S13 | 0433 | open | Desk-wide dim and restore, remote monitors, `Access::DeskRestore`, `monitors.v1` | S6, S9, S12 |
| S14 | 0434 | open | Display disconnect and reconnect | S12 |
| S15 | 0435 | open | app-core menu bar summary and ambient session feed | — |
| S16 | 0436 | open | app-core desk and monitors projections, i18n | S8–S15 |
| S17 | 0437 | open | Status item, panel, `MusterTokens` | S16 |
| S18 | 0438 | open | Settings pages, arrangement sheet, Access mirror | S17 |
| S19 | 0439 | open | Login launch; honours 0405, extends 0185 and 0084 | S7, S17 |
| S20 | 0440 | open | Parity record and Flowbar retirement | S1–S19 |
| S21 | 0441 | open | Conditional motion datagram | S9 and a missed latency threshold |

## Alternatives

- **Keep Flowbar's TCP transport (port 24804) or interoperate with it.**
  Rejected (D2, D3): a second trust model with pairing codes and shared
  secrets beside the roster, no relay path, and a protocol designed around a
  coordinator. PeerLink already authenticates every peer.
- **Run FlowbarInput as a separate GPL helper binary.** Rejected (D1). Shipping
  it would ship Deskflow-derived GPL code and its notices inside the Muster
  bundle, and its protocol and behaviour would still define Muster's input
  path. It would also add another process that needs its own Accessibility
  and Input Monitoring grants, where the in-daemon adapter reuses musterd's.
- **SwiftUI `MenuBarExtra`.** Rejected (menu-bar-ui §2.1): no open or close
  callback for Rust to refresh on, unreliable height tracking (Flowbar needed
  a workaround), its window activates the app, no programmatic open, no
  right-click menu and no dimmed glyph. The chosen `NSStatusItem` plus
  `NSPanel` costs about 250 lines of AppKit glue.
- **A coordinator, elected or fixed.** Rejected (D3): one Mac's failure or
  partition stops every crossing, an election needs its own protocol, and
  Flowbar needed both fresh Macs to agree first. Per-target admission keeps
  the exclusive-destination invariant with the destination as the only
  arbiter.
- **Also rejected:** the 1 s brightness Auto-sync (D6); DDC writes during a
  slider drag; display control tied to the keyboard grant; a desk-wide Pause
  (D12); a desk-wide list of every stream, which would tell every member who
  is driving which Mac.

## Consequences

- One trust model, one link and one daemon per Mac carry sharing, displays
  and Remote. Grants are per Mac and per direction, visible in Settings and
  revocable within 250 ms.
- Recovery is local: the release chord works even if Rust is stuck, Take Back
  is on the driven Mac, and Restore is never disabled locally. Software dims
  and sharing survive quitting the app.
- Brightness changes on a locked or just-woken Mac wait for the quiet window;
  rows show the deferral instead of hiding it.
- Two locked Macs have no destination for each other, and Secure Input makes
  the source's edges solid, unlike Flowbar (D9, D12).
- Phones and Linux or Windows builds compile two small pure crates that no
  code there calls; making them optional is a later choice.
- Which identity the Input Monitoring and Post Event panes list is unknown
  until device step A1; input-spec R102 may need amending.
- Flowbar stays installed where it hosts the MLLM gateway, so musterd refuses
  to arm while Flowbar's Universal Control is live (S9) and shows a notice
  while Flowbar's brightness sync is on (S12).
- The design documents are large and will drift; each slice's ADR records
  what was built, and the docs are corrected in the slice that changes them.
- **Manual prerequisites (owner):** granting Accessibility and any Input
  Monitoring or Post Event entry the device steps show; signed builds and
  installs on Mac-A, Mac-B and Mac-C; at least one DDC display and one display
  without DDC for the display steps.

## Verification

**Run for this slice (2026-12-09, build Mac, session target directory, builds
serialized by the build lock).**

- From `src/muster`: `cargo clean -p muster-monitors && cargo check -p
  muster-monitors --tests && cargo clippy -p muster-monitors --tests -- -D
  warnings && cargo test -p muster-monitors`. Exit 0. Check and clippy are
  clean. After the review fixes, 44 tests passed, 0 failed, 0 ignored:
  `control` 12, `ddc` 5, `disconnect` 6, `inventory` 2, `outcome` 3, `quiet`
  3, `restore` 11, crate root 2. They include the plan's DC 1–3, 6 and DC 7's
  pure half, DD 2–6, the new `quiet::no_ddc_near_lock_unlock_wake`,
  `quiet::no_timer_reads`, `restore::commit_before_change`,
  `restore::second_dim_keeps_original_level`,
  `restore::slider_entry_does_not_block_dim_save` and
  `outcome::locked_refuses_dim_defers_only_ddc_restore`, and the review's
  `control::start_puts_back_only_software_levels`,
  `control::stored_levels_never_undo_a_dim_in_effect`,
  `control::a_revert_gets_one_answer_per_display`,
  `control::reads_and_run_steps_share_the_breaker`,
  `control::leaving_gamma_resets_the_software_scale` and
  `restore::a_slider_commit_supersedes_a_waiting_restore`.
- `cargo fmt -p muster-monitors --check`: clean.
- From the repository root: `scripts/check-adr.sh origin/main` passes;
  `python3 scripts/check-public-content.py`, `python3 scripts/check-i18n.py`
  and `python3 src/muster/scripts/check-layers.py` pass.
- The design documents' relative links resolve, except
  `docs/DESK_INPUT_SPEC.md`, which S2 adds.

**Coordinator's full checks, not yet run** (desk-plan §0.5), after the
recorded baseline on bare `origin/main`:

- **C:** the four scripts above, `cargo fmt --all --check` (three failures on
  `origin/main` predate this slice), `scripts/check-layers.py`, and
  `cargo clippy --workspace --tests` and `cargo clippy -p musterd -p
  muster-platform`, all with `-D warnings`.
- **R:** `cargo test -p muster-monitors`, then `cargo build --workspace &&
  cargo test --workspace --no-fail-fast` on macOS.
- **L:** the Linux container job (`fmt`, layers, i18n, workspace clippy and
  `cargo test --workspace --no-fail-fast`).

**Only devices can show, and none of it is claimed here:**

- DDC framing and checksums against a real monitor, and the quiet windows
  against real lock, unlock and wake signals. These are exercised by device
  steps M1–M7 in S12–S14.
- Everything about input, admission, grants, clipboard, the menu bar and the
  login launch: desk-and-displays §13 (A1–A17, M1–M7, U1–U4), input-spec
  D1–D25 and menu-bar-ui §13 (T3–T8), each run by the slice that builds the
  feature.
