# ADR 0017: Desk and Displays

- Date: 2026-12-18
- Status: Accepted
- Domain: desk
- Fact document: [desk-and-displays.md](../architecture/desk-and-displays.md)
- Related: [ADR 0002](0002-network.md), [ADR 0003](0003-identity-and-access.md),
  [ADR 0004](0004-locked-use.md), [ADR 0006](0006-accessibility-control.md),
  [ADR 0016](0016-remote-desktop.md), [ADR 0018](0018-mac-app.md),
  [ADR 0021](0021-updates-and-distribution.md)

## Context

The desk lets one person use several Macs as one: the keyboard and mouse
cross from one Mac's screen edge to the next, the clipboard follows, and
each Mac's displays can be dimmed or disconnected from the menu bar. These
roles used to belong to Flowbar, the owner's own MIT-licensed Swift app.
Flowbar's input helper, FlowbarInput, derives from GPL-2.0 code, so Muster
rewrote the input layer from a clean-room specification instead of porting
it.

The forces that shaped the domain:

- Input must never stick. A key or button held when a link drops, a Mac
  sleeps or musterd crashes must be released.
- Every Mac decides who may use it. A peer, a roster scope or an invite
  cannot widen that.
- macOS ties Accessibility, Input Monitoring and event posting to the
  process that holds them, and gamma tables to the process that set them.
- DDC/CI links reset when they are written near a lock, unlock or wake.
- The menu bar must stay live with no main window open, and Swift must not
  decide anything (ADR 0018).

This record consolidates the archived records listed under "Records it
replaces". The design, the plan and the clean-room input specification
stay in [desk-and-displays.md](../architecture/desk-and-displays.md),
[desk-plan.md](../architecture/desk-plan.md),
[menu-bar-ui.md](../architecture/menu-bar-ui.md) and
[DESK_INPUT_SPEC.md](../DESK_INPUT_SPEC.md). The plan's slices S10, S13,
S19, S20 and S21 were never built; this record names what of them is not
in force.

## Decision

### 1. Scope and placement

- Universal Control (keyboard and mouse, the clipboard, displays, and the
  menu bar panel's sharing and display sections) is macOS only. Windows and
  Linux desk support is future work: musterd compiles the desk and monitors
  services there but never registers them. iOS, Android and HarmonyOS get
  no desk or displays UI; their views are absent (`supported` false) and
  their builds only have to keep compiling the shared protos.
  (was 0421, 0436, 0437, 0438, 0455)
- Two pure crates own the logic. `muster-desk` holds the clean-room input
  modules (`geometry`, `event`, `keymap`, `validate`, `rate`, `source`,
  `target`, `held`, `policy`, `click`, `scroll`, `shim`, and the `sim`
  harness behind its feature) and the open modules (`arrange`, `doc`, `run`,
  `admission`, `clipboard`, `wire`). `muster-monitors` holds `control`,
  `ddc`, `quiet`, `restore`, `disconnect`, `inventory`, `recover` and
  `outcome`. musterd composes them in `musterd::desk` and
  `musterd::monitors`. (was 0421, 0422, 0423, 0425, 0448)
- Process placement:
  - the desk engine and the input shim's threads run inside musterd, never
    on its main thread, so they keep musterd's own Accessibility grant;
  - display I/O runs on the main thread of a long-lived
    `muster-panel --monitors` helper;
  - pasteboard I/O runs in `muster-panel --desk-pasteboard`;
  - Muster.app draws Rust's views and decides nothing.
  (was 0421, 0424, 0431, 0432)
- Clean-room boundary. The input modules and the shim were written only
  from [DESK_INPUT_SPEC.md](../DESK_INPUT_SPEC.md) and the Flowbar MIT
  files it allows. FlowbarInput was never opened. A later change to a
  clean-room module cites the input-spec requirement it keeps. Ported
  Flowbar files carry a header citing
  [flowbar-MIT.txt](../third-party/flowbar-MIT.txt). (was 0421, 0422, 0423,
  0424)

### 2. Input sharing

- No coordinator. Each Mac admits visitors to its own seat (`Enter`, then
  `Admit` or `Refuse`). The source engine in `muster-desk::source` routes
  every event of this Mac's hardware; the target engine in
  `muster-desk::target` owns the seat (free, local activity, or one
  remote source). Positions on the wire are desk coordinates.
  (was 0421, 0422, 0423)
- The macOS adapter is `MusterMacShim/Sources/Input/DeskInput.{h,m}`, a C
  ABI (`muster_input_*`) with a tap thread and a watchdog thread, bound by
  `muster-platform::macos::desk_input`. Its engine thread
  (`muster-desk-input`) drains a 256-job queue and heartbeats every 200 ms.
  The engine thread polls displays every second and Secure Input every
  200 ms for its whole run, sharing on or off, so a paused Mac's display
  changes still reach its peers. (was 0424, 0451)
- This Mac's capture (`desk::capture`) routes over a view of the layout and
  its walls: a Mac with no entry here, an incompatible or not yet reported
  Mac, a busy seat, a Mac that does not grant this Mac input, a Remote host,
  a relayed path that is not allowed, a 2 s refusal hold and a 10 s resume
  wall after a lost link. An unavailable Mac is skipped like an offline
  one. A crossing waits at the edge for `Admit`, then flushes its queued
  events restamped for the admission. (was 0429, 0449)
- The only release chord is ⌃⌥⇧X, Muster Remote's chord. It is always
  local and always wins: it ends this Mac's outgoing stream, revokes any
  visitor with `CHORD`, returns the pointer home and writes the run
  register inactive (§5). Nothing resumes by itself. (was 0421, 0423)
- Takeover rules:
  - this Mac's own hardware takes the seat back while this Mac is Home;
  - while this Mac sends elsewhere, its hardware drives its own stream and
    does not revoke a visitor (Flowbar test 27 kept);
  - a local occupant yields after 1.5 s idle with nothing held;
  - held keys block a takeover, and held state never moves between
    occupants;
  - Take Back (`DeskRequest.release`) revokes the visitor with `RELEASED`
    and leaves sharing on.
  (was 0423, 0428)
- Held input is released on every path: `Leave`, `ReleaseAll` or `Revoke`,
  a lost link, 1 s of silence, a grant change, a lock, cover, sleep or
  display change, a pause, the chord, an adapter failure and an orderly
  exit. Independent layers back this: source bookkeeping, per-stream target
  tracking, the shim's watchdog (restores within about 1.1 s of an engine
  stall), and the crash file `desk.held` in musterd's state directory,
  repaired on the next adapter start. (was 0423, 0424, 0429)
- Secure Input makes this Mac's edges solid and sends its pointer home,
  reversing Flowbar's choice. Interruptions (a tap macOS disabled, a
  watchdog expiry, lost readiness) resume by themselves; three in 60 s set
  the sticky stop `interrupted`. (was 0421, 0423, 0429)
- The Flowbar guard keeps two taps apart. musterd refuses to arm, and stops
  sharing, while Flowbar's input helper runs. It lists processes every 2 s
  only while sharing is on and Flowbar is installed (a Launch Services
  lookup, cached 60 s), and while it watches a hold. After the owner chose
  on, the stop is sticky; while the owner never chose, it is a runtime hold
  (`Desk.held`) that ends when the helper goes. (was 0429, 0450)
- Permissions. musterd holds Accessibility. Input Monitoring and Post Event
  are reported in `DeviceState` (fields 22 and 23).
  `DeskRequest.request_permission` and `device_request_input_monitoring`
  (`Request` 348) ask for one grant on an explicit owner action, never
  automatically. Status names the holder and its path. (was 0429, 0436)
- No notice is shown on the Mac being driven. (was 0429)
- Updates wait while this Mac's input is on another Mac, or while a
  visitor typed here in the last 5 min or holds anything
  ([ADR 0021](0021-updates-and-distribution.md)). (was 0429)
- While a Muster Remote host session holds this Mac, the target reads
  `REMOTE_CONTROLLED`: it admits no `Enter` and its lease recheck revokes a
  visitor. A desk visitor never replaces Remote
  ([ADR 0016](0016-remote-desktop.md)). The designed Remote takeover prompt
  over a desk visitor, with typed occupants in `desktop_occupancy`, is not
  built. (was 0421, 0428)
- Injected input counts as a person at the target Mac, so agent guards
  there defer while a visitor types
  ([ADR 0006](0006-accessibility-control.md)). (was 0421)

### 3. Clipboard

- The clipboard follows sharing; there is no switch of its own. A copy
  crosses to a Mac only when this Mac shares with it, that Mac reports the
  clipboard right for this Mac in its last `Status`, and the run is
  active. On a relayed PeerLink path both ends must allow relay.
  (was 0431, 0455)
- `muster-desk::clipboard` holds the value rules: at most 32 items, the
  types text, RTF, HTML, PNG, TIFF and URL, at most 8 MiB in all. A
  transfer runs on its own clip stream in chunks of at most 1 MiB, fenced
  by the run epoch, and aborts after 10 s idle. Items a password manager
  marks as concealed, and transient, auto-generated or remote-marked
  pasteboards, are never sent. A received write carries Muster's remote
  marker, so it never echoes. (was 0431)
- The sender gate (`SendGate`) and the receiver fence (`Fence`) in
  `desk/clip.rs` both call `authorize(peer, Clipboard)`. The fence also
  refuses a relayed clip while this Mac's `allow_relay` is off
  (`RELAY_PATH`) at the header, every chunk and each tick. (was 0431, 0455)
- The pasteboard helper runs while this Mac shares, runs, has no stop and
  shares with some Mac. It reads the pasteboard only while some route is
  allowed. The client polls its change count every 150 ms with 2 s per
  call and expects it ready within 5 s. (was 0431, 0455)
- Upgrading a stored policy in which the clipboard did not cross sets
  `DeskPolicy.clipboard_notice` once, only where the clipboard now newly
  crosses. `DeskRequest.dismiss_clipboard_notice` clears it. The menu bar
  projection drops this informational row, so it never takes the panel's
  first focus. (was 0455, 0497)

### 4. Displays and the monitors helper

- This Mac's displays only. Control order per display: DisplayServices,
  then DDC/CI (VCP 0x10, chip address 0x37, or 0xB7 for MCDP29xx bridges),
  then a gamma scale. Every write is verified; the latest request per
  display wins. (was 0421, 0432)
- DDC rules: written only on release, never during a slider drag; writes
  at least 250 ms apart; no timer reads; a circuit breaker backs off 30 s
  and falls back to gamma after repeated failures. A DDC worker thread in
  the helper runs each I2C operation under a deadline, so a wedged bus
  stalls neither musterd nor the other displays. (was 0421, 0432)
- Quiet rules (`muster-monitors::quiet`): no DDC traffic near a lock,
  unlock or wake, until the displays have been steady for 3 s, while the
  screens sleep, under a cover or during a display configuration. (was
  0421, 0432)
- The actor `musterd::monitors` is the single writer of the kv records
  `monitors.desired` (level and the per-display "Use DDC/CI" switch),
  `monitors.restore`, `monitors.ask_before_dim` (on by default) and
  `monitors.disconnected`. musterd pings the helper's main thread every
  1 s with a 2 s deadline (10 s while a display configures), kills it on a
  miss and restarts it with backoff. The helper protocol is JSON lines,
  `monitors_wire::PROTOCOL` 3; a mismatched pair refuses to start. (was
  0432, 0434, 0448)
- Covers win. Before Locked Use, a blackout or the privacy cover rises,
  `Monitors::raise` stops the helper and waits for it. Locked Use's gamma
  cover is then the only gamma writer
  ([ADR 0004](0004-locked-use.md)). Levels go back once every cover is gone
  and the displays have been steady for 3 s. (was 0421, 0432)
- While Flowbar's own brightness sync runs (polled every 5 s), Displays
  shows a conflict notice and stored levels are not put back; what a person
  asks for is still written. (was 0432)
- Disconnect. The helper calls `CGSConfigureDisplayEnabled` with
  `kCGConfigureForSession` after its own last-display guard against the
  active list it reads just before the call. musterd records the entry
  before the call, serializes configurations, and lets the next list
  decide. Reconnect falls back to the display's last ID. A logout brings
  every display back and drops the entries. Disconnect and reconnect are
  local only. (was 0434)
- Recovery (`muster-monitors::recover`). When a list shows no active
  display, nothing Muster did not disconnect asleep, and something
  disconnected, musterd reconnects one display about 30 s after someone
  first touches the Mac, once a list confirms it. It holds for any
  configuration in flight, a helper not yet listed, an unknown session,
  off console, logout, sleep or a cover. It tries the built-in display
  first, at most 3 attempts per episode and 3 calls per display; the helper
  refuses a recovery while any display is active (`DisplayActive`).
  `muster debug monitors-recovery` prints the episode. (was 0448)
- Not built: desk-wide Dim all and Restore, remote `MonitorsRequest`
  operations, the `monitors.v1` capability and the chord's restore of a
  desk-wide dim (plan slice S13). `MonitorsRequest` 4–7 and
  `MonitorsStatus` 4 stay free for it, and "Ask before dimming" only
  stores its setting. (was 0421, 0436, 0438, 0455)

### 5. Arrangement and grants

- The layout is a last-writer-wins register, `DeskDoc`, stamped
  (lamport, author) with lamport below 2^62, at most 64 tiles and 16 Macs.
  Each Mac is the authority on its own displays: a tile of a connected Mac
  must match the `Inventory` that Mac sent. musterd keeps `desk.doc`,
  `desk.inventory.<device>`, `desk.invites` and `desk.color_slots` in kv.
  (was 0425)
- The applied layer records every tile at an Apply, displays that later go
  away included. Only an Apply replaces it; automatic re-arranges copy it,
  so a replugged display returns where the person put it. (was 0425)
- Automatic placement is deterministic. A re-arrange uses the base layout
  and, when the base is a newer layout this Mac refused, the layout it
  holds; a source that places fewer than two Macs is left out. The lower
  `DeviceId` keeps its native coordinates and the other Mac joins it with
  Flowbar's join. (was 0425, 0451)
- `muster desk place <mac> --right-of|--left-of|--above|--below <mac>`
  (`DeskRequest.place` 16) moves one Mac as a whole so its anchor (its only
  built-in display, else its main display) touches the other's. It is an
  Apply. For 2 s the placing Mac places again, once, over a concurrent
  automatic re-arrange; any deliberate write by another Mac stands.
  `muster desk layout --apply FILE [--force]` remains for other layouts.
  (was 0451)
- A new layout revision makes the next tick send `Status` again on every
  inbound link, so a source refused with `STALE_GEOMETRY` crosses within a
  round trip, not after the 2 s hold. An admitted stream keeps the layout
  it was admitted under. (was 0425, 0451)
- The run register in `DeskDoc` has two writers: the chord (inactive) and
  Resume (active, a new epoch written above the highest lamport seen). A
  Mac takes part only while its switch is on and the run is active. (was
  0425, 0428)
- Grants are receiver-owned: `Permission::Desk(DeskRight)` with the arms
  `Input`, `PointerPlacement`, `Clipboard` and `Displays`, decided by the
  target's `DeskPolicy` (`Policy.desk`, field 10). No roster scope grants
  any of them, controlled-only subjects never hold them
  ([ADR 0003](0003-identity-and-access.md)), and an entry is void when the
  Mac's pairing changes. `set_policy` carries the desk policy over, so a
  whole-policy save never undoes a share. (was 0426)
- One switch and one right. "Share with other Macs" is
  `DeskPolicy.sharing: Option<bool>`; absent means never chosen and reads
  on. Each added Mac has one right, `DeskGrant { share, pairing }`, on when
  the Mac is added or allowed; it is stored with the old `input`,
  `clipboard` and `displays` keys all equal to it, so older builds still
  read it. Every arm needs the share, this Mac's switch and no cover;
  `Input` and `Clipboard` also need an active run and no lock,
  `PointerPlacement` an active run and a lock. (was 0450, 0455)
- Turning one Mac's share off stops both directions: the lease recheck
  revokes its visit within 250 ms (`GRANT_REVOKED`), this Mac's crossing
  onto it comes home, and no clip goes either way. Its entry, colour,
  placement and lane binding stay. Turning this Mac's switch off revokes
  visitors with `PAUSED`, sends the pointer home and stops the clipboard;
  it writes nothing to the run register. (was 0428, 0455)
- Invites never grant. `add` stores this Mac's entry and sends an `Invite`;
  `accept_invite` grants only the inviting Mac. A locked target admits
  pointer placement only, a covered target admits nothing, and desk access
  is exempt from `allow_locked_control`. Relay is off by default
  (`allow_relay`). (was 0421, 0426)
- The CLI is `muster desk`: `add`, `allow`, `remove`, `sharing on|off
  [--with <mac>]`, `options`, `place`, `layout`, `release`, `resume` and
  `status [--json] [--reset]`. The removed right flags fail with a message
  naming the replacement. (was 0428, 0450, 0451, 0455)

### 6. The desk.v1 service and lanes

- `desk.v1` is a PeerLink service dispatched in `RemoteService::handle`.
  Its gate at `Hello` admits only a candidate: an active Desktop member,
  not this Mac, that lists `desk.v1` in its services. `desk.v1` is
  advertised only by macOS desktops with the real adapter. (was 0428)
- Each direction between two Macs is one link with a control stream
  (frames up to 64 KiB, priority 2), an input stream (batches of at most 64
  events and 32 KiB, each event at most 512 B, priority 1) and one clip
  stream per transfer (priority 0). Input and clip streams bind to the
  control stream with the same `link_nonce`. Frames are a 32-bit
  big-endian length and a protobuf `Frame` (`desk.proto`, package
  `muster.desk.v1`). Eight protocol errors close a link; an unknown frame
  or role is ignored, not an error. (was 0428)
- `Hello` carries feature bits: `LOCK` 1 and `CLIP` 2 are in use;
  `MOTION_DATAGRAM` 4 and datagram tag 0x02 are reserved for a motion
  datagram that is not built (plan slice S21). Motion travels on the input
  stream, coalesced to one event per 4 ms. (was 0421, 0428)
- Heartbeats every 250 ms while admitted, every 1 s when idle. The source
  pauses heartbeats on the outgoing link while awaiting an `Enter` reply,
  for at most the entry timeout. A generation-zero heartbeat queued after
  `Enter` could be overtaken by admitted input on the separate input stream,
  ending the new admission. The target's silence and revocation rules stand.
  Each echoes the peer's last `seq` with `echo_held_us`, so the round trip
  is clean; a peer that omits it reads "not measured". An `Enter` times out
  at twice the round trip, between 300 ms and 1 s. While sending, 1 s of
  silence ends the crossing; a link silent for 3 s closes. Links reopen
  with a 1, 2, 4, 8 s backoff, and a source sends at most 20 `Enter`s a
  second. (was 0428, 0449)
- The target admits an `Enter` in this order: link and entry, path (direct
  unless relay is allowed; a lane counts as direct), stamps (epoch and
  layout), grant, availability, occupancy (`BUSY`, `REMOTE_CONTROLLED`),
  entry point. An admission ends on `Leave` or `ReleaseAll`, a heartbeat of
  another generation, 1 s of silence, a lost link, a new `Enter` or Take
  Back. An old peer that answers `ACK_OK` and drops the stream is marked
  incompatible for 60 s. (was 0428, 0452)
- Diagnostics per link and direction: heartbeat round trip, crossing and
  enter-to-admit times, motion inter-arrival, one-way delay variation, the
  last 32 crossings, the last 64 history events and drops, reset with
  `muster desk status --json --reset`. (was 0428, 0449)
- Lanes ([ADR 0002](0002-network.md) owns PeerLink). A lane is a desk-only
  QUIC connection to one member on a UDP socket bound to one local
  interface (`muster_net::lane`, ALPN `muster-lane/1`, members only, no
  relay, no migration). Members exchange lane endpoints over a members-only
  `lane` service on PeerLink. Interfaces are classified by type, never by
  name (`muster_platform::netif`): Thunderbolt, Wi-Fi, Ethernet or other.
  A pair without Thunderbolt and without an explicit binding opens no lane
  socket and sends nothing. (was 0452)
- `DeskPolicy.interface` (`muster desk options --interface`) is `auto`
  (default), `thunderbolt`, `wifi`, `ethernet`, `peerlink` or a BSD name.
  `auto` prefers Thunderbolt: once a desk link completes its `Hello` over a
  Thunderbolt lane, the pair is learned and strict for that musterd run,
  so without the lane the peer is unavailable with `INTERFACE_DOWN` and
  nothing moves to another path. An explicit choice binds only this Mac's
  end and is strict at once. `peerlink` is PeerLink as before. A link's
  input and clip streams must come on its carrier, and a lane that goes
  down sends the crossing home and releases what the target injected.
  (was 0452)

### 7. Menu bar panel and Settings pages

- app-core projects `ViewModel.menu_bar` (`MenuBarView`), `desk`
  (`DeskView`), `monitors` (`MonitorsView`) and `settings_section`; Swift
  branches only on enums, `presentation` and `enabled`. The views are
  projected on a macOS desktop core only. (was 0435, 0436)
- The menu bar summary: a badge of PROBLEM over NEEDS_YOU over WORKING, a
  mode marker while sending or receiving, a service state (unreachable,
  starting, needs setup, ready), and Rust-capped lists (3 attention rows, 4
  sessions). An ambient session feed keeps the panel live while the main
  window is closed and the status item is shown; what was seen and
  dismissed lives in `menu-seen.json` and `menu-dismissed.json`. (was 0435)
- The status item is an `NSStatusItem` created by `MusterAppDelegate`,
  which starts the core once (`MusterModel.startOnce()`), so the item
  outlives every window. Its glyphs are template PDFs generated from
  `MusterMark`. Its right-click menu offers Open Muster, Settings…, Rust's
  Pause or Resume Sharing and Quit Muster. MusterDev does not host it.
  (was 0437)
- The panel is a 360 pt non-activating `NSPanel`: a header, Needs
  attention, Sessions, the sharing switch and Displays, then the footer.
  Confirmations open inline; no sheet or alert opens over the panel. Row
  focus is drawn as the panel's own highlight, only after Tab or an arrow
  key. (was 0437, 0501)
- The panel's sharing section is only the "Share with other Macs" switch
  (with Rust's loading text until musterd answers). Members, permissions,
  the mini map and arrangement live in Settings. The device roster is not
  in the panel. (was 0497, 0498)
- Quit leaves musterd and sharing running. Pause Sharing and Quit (the
  footer's Quit with ⌥) sends `pause_for_quit` with an id and quits when
  app-core echoes it after musterd answers, or after 2 s. (was 0435, 0437)
- Settings. The categories are General, Member permissions, Access to this
  device, Network, This device, Shared Macs, Displays, Integrations and File
  protection. The page is Rust state: a one-shot `SettingsTarget{section,
  id}`, so panel actions deep-link and Settings reopens on its last page.
  (was 0436, 0438)
- Settings › Shared Macs draws `DeskView`: the switch with its caption and
  the concealed-items note, status, Take Back and Resume, the 160 pt mini
  map with Arrange…, every member with one "Share with {mac}" switch (on
  asks first with Rust's Confirm; off is sent at once), Add a Mac, Options
  (relay, "Connect over", and lock together, §8), the release chord, and
  permissions. Confirmations are alerts. (was 0438, 0455, 0498)
- The arrangement sheet edits `DeskView.draft` over Settings: drag with
  snapping guides, arrow-key moves, X and Y fields, place options, Apply,
  Revert and Cancel, and a conflict banner with Load Theirs and Apply Mine.
  (was 0436, 0438)
- The experimental GPUI client uses the same Shared Macs projection.
  Confirmations are inline and expire when the offer or device changes.
  A drag freezes only the conversion between window and desk points.
  Snapping, admissibility, conflict resolution and writes stay in AppCore.
  Losing focus releases the pointer without applying the draft.
- GPUI opts into its own status item with `--menu-bar`, so running the
  experiment beside the installed client does not normally create two
  items. AppKit hosts the item, its secondary menu and template glyphs.
  A 360 pt GPUI popup observes the same core as the main window. Report
  visibility to AppCore only after creating the native item or panel.
  Closing the main window hides it while the item is installed. Without
  the flag the last window still quits. The installed client is unchanged.
- Settings › Displays draws `MonitorsView`: per display a brightness
  slider (previews throttled, committed on release), control method, the
  "Use DDC/CI" switch, Disconnect…, Refresh and Try Again; disconnected
  displays with Reconnect and Forget; and "Ask before dimming". (was 0438)
- The experimental GPUI desktop exposes Displays when the local core
  supplies this view. A slider takes its apply mode and preview interval
  from the row. Retire the slider and its held preview on removal, blocked
  input or a changed control. Revalidate the offered action and confirmation
  when the panel changes. Give the confirmation keyboard focus, with
  Return and Escape both cancelling. The viewer issues no monitor RPC
  directly and adds no remote display operations.
- Text is Rust's, from the `desk` and `monitors` catalogs in English and
  Simplified Chinese; Swift keeps only static titles in the String Catalog.
  (was 0436, 0437, 0438)
- Not built: opening the app at login from musterd (plan slice S19), the
  token lint, the Settings › General "Show Muster in the menu bar" row and
  Keep Awake mirror, and the right-click menu's ⌥ item. The app is still not a login item
  ([ADR 0018](0018-mac-app.md)). (was 0421, 0437)

### 8. Sleep, lock and session signals

- `muster-platform::macos::session_signals` runs its own thread,
  `muster-session-signals`, with a `CFRunLoop`: IOKit system power
  (will-sleep is acknowledged after the will-sleep hooks, at most 1 s), a
  250 ms poll of the console session (lock, unlock, login done, on console)
  and of screen sleep, and libnotify nudges for login and console changes.
  The OS-free part, `muster-platform::session_signals`, is tested on every
  host. The desk and monitors share it. (was 0427)
- The target's `release_all` is a will-sleep hook. Suspensions feed the
  desk's availability: a lock makes a target pointer-only; sleep, sleeping
  screens, off console, no displays, a cover, Locked Use, a blackout, a
  Remote host, readiness and a pause make it unavailable; Secure Input
  makes the source's edges solid. Every change re-checks the occupant and
  republishes `Status`. (was 0421, 0427, 0429)
- Lock together follows one chosen source. Each Mac picks Off, This Mac as
  the source, or one shared Mac to follow (`DeskPolicy.lock_source`, set
  through `set_options`). A follower offers a single-use token on its
  direct, authorized link to that source; the source echoes it after a
  person's lock, evaluated 1 s later so a lid close never spreads. The
  source shares only while its switch is on and the run is active, and
  not while it is covered, blacked out, held by Remote, under Locked Use,
  or within 10 s of a Locked Use relock. The follower locks only if it is
  not locked, covered or under Locked Use, still grants the source input,
  and accepted no lock in the last 5 s. A follower never publishes, so a
  received lock is never forwarded, and nothing ever unlocks. Removing the
  Mac or turning its share off clears the choice. (was 0421, 0498)
- Not built from the plan's slice S10: the Remote viewer's capture report
  (`remote_capture`) and the typed Remote takeover of a desk visitor.
  `DeskRequest` 12 and 13 stay free. (was 0421, 0436, 0455)

## Alternatives

- **Port FlowbarInput.** Its GPL-derived code would bind Muster's license.
  The input layer was rewritten clean-room instead. (was 0421)
- **A desk coordinator.** One Mac deciding for all is a single point of
  failure and of trust; per-target admission needs no election. (was 0421)
- **Grants from roster scopes, or sent by the peer.** A peer could widen
  access to a Mac it does not own. Grants stay with the receiver. (was
  0426)
- **Display calls in musterd.** Its main thread serves the window server,
  and a gamma table dies with its process. A long-lived helper owns them.
  (was 0421, 0432)
- **Three rights per Mac and a separate clipboard switch.** The owner
  wanted one switch per Mac; a right per feature invited one-way desks
  nobody could read. `share := input` was chosen over `input && clipboard`,
  which would have stopped almost every desk after the upgrade. (was 0455)
- **Sharing off by default.** Every Mac would need a command before the
  first crossing; sharing on admits nobody without entries. (was 0450)
- **A gate on PeerLink instead of lanes.** It rewrites the path every
  service uses and still cannot tell which path an input frame took. (was
  0452)
- **Echo heartbeats at once, or use quinn's RTT.** Echoing doubles frames
  and needs a reply marker; quinn's RTT mixes every service. (was 0449)
- **`MenuBarExtra`, or confirmations as sheets on the panel.** No open or
  close callback, no right-click menu, and a second window over a
  non-activating panel loses focus. (was 0437)
- **Reconnect at the first stranded list, or never.** The first fires
  under a sleeping or retraining display; the second leaves a blind Mac
  only a logout. (was 0448)

## Consequences

- Universal Control works only between Macs. Windows and Linux support is
  future work, and the phones show nothing for it.
- Adding or allowing a Mac shares keyboard and mouse, the clipboard and
  (once built) displays with it. Items a password manager does not mark as
  concealed are shared. (was 0455)
- An older peer that lets this Mac's keyboard and mouse in but not its
  clipboard may run an older Muster; status says so as a possibility.
  (was 0455)
- A pair learned on Thunderbolt stays strict until a musterd restart or an
  `--interface` write on either Mac. A Thunderbolt-only pair with no
  internet cannot exchange offers after a restart. Lane sends need the
  bundle's Local Network grant, or status reads BLOCKED. (was 0452)
- Synthetic input counts as a person, so a visitor at Mac-B driving Mac-A
  counts as someone at Mac-A for display recovery and agent guards. (was
  0448)
- Two placements, or a placement and an Apply, on different Macs at once
  resolve by last-writer-wins; one of them is undone although it reported
  success. A Mac removed and added again is arranged from scratch. (was
  0451)
- Whether macOS shows a pasteboard prompt for the helper, which identity
  Input Monitoring is attributed to, and how a disabled display behaves
  (stays online, keeps its UUID, reads asleep) are not settled on
  hardware. (was 0429, 0431, 0434, 0448)
- Clean-room follow-ups in `desk_input.rs` stay open: `capture_arm` should
  disarm first, and `CaptureAck::Armed` should carry the input
  capabilities. They need a clean-room author. (was 0429)

## Verification

- Pure crates: `cargo test -p muster-desk` (with the `sim` feature for the
  N-Mac harness) and `cargo test -p muster-monitors`, which include the
  ported Flowbar tests mapped in desk-and-displays §11.
- Shim and adapter: `MusterMacShim/Tests/DeskInputTests.m`, the
  `ffi_layout` test of `muster-platform::macos::desk_input`, and the
  `session_signals`, `netif`, `monitors_helper` and `pasteboard` tests of
  `muster-platform`.
- musterd: `src/muster/crates/musterd/tests/desk_service.rs` (two- and
  three-node links, admission, clipboard, lanes, lock together),
  `musterd/src/desk/tests.rs` and `musterd/src/monitors/tests.rs`
  (helper supervision, covers, disconnect, recovery). The desk service
  tests share timing with parallel tests; run them alone when one flakes.
- muster-net lane tests, and `muster-core` policy tests for the grant
  shape, storage and `authorize`.
- app-core: `update/desk`, `update/monitors` and `update/menu_bar` tests,
  with `python3 scripts/check-i18n.py` for the catalogs.
- Swift: `swift test` in `src/native/apple/MusterApp`, notably
  `MenuPanelTests`, `SharedMacsSectionTests`, `MonitorsPanelTests`,
  `StatusItemTests`, `StatusGlyphsTests`, `MusterTokensTests`,
  `SettingsNavigationTests`, `SharedMacsSettingsTests`,
  `DisplaysSettingsTests`, `ArrangementSheetTests`,
  `SharedMacsMiniMapTests` and `AccessAndMembersSettingsTests`.
- Open: device acceptance on signed builds with at least two Macs (steps
  A1–A20 and M1–M7 in desk-and-displays §13), including permissions,
  Thunderbolt lanes, DDC hardware, display recovery and lock together.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0421](archive/0421-desk-displays-and-menu-bar-design.md) | Desk, displays and menu bar design | In force: §1, §2, §4, §5; D5 and D12 amended by 0450 and 0455; slices S10, S13 and S19–S21 not built |
| [0422](archive/0422-portable-desk-input-model-and-geometry.md) | Portable desk input model and geometry | In force: §1, §2 |
| [0423](archive/0423-desk-input-engine.md) | Desk input engine | In force: §2 |
| [0424](archive/0424-macos-desk-input-adapter.md) | macOS desk input adapter | In force: §2; amended by 0451 |
| [0425](archive/0425-desk-arrangement-layout-document-and-run-register.md) | Desk arrangement, layout document and run register | In force: §5; amended by 0451 |
| [0426](archive/0426-receiver-owned-desk-grants.md) | Receiver-owned desk grants | In force: §5; amended by 0450 and 0455 |
| [0427](archive/0427-macos-session-signals.md) | macOS session signals | In force: §8 |
| [0428](archive/0428-desk-v1-service-over-peerlink.md) | `desk.v1` service over PeerLink | In force: §6; amended by 0449, 0451, 0452, 0455 |
| [0429](archive/0429-macos-keyboard-and-mouse-sharing.md) | Keyboard and mouse sharing on macOS | In force: §2; amended by 0450 and 0455 |
| [0431](archive/0431-desk-clipboard-sharing.md) | Desk clipboard sharing | In force: §3; amended by 0455 |
| [0432](archive/0432-display-brightness-monitors-helper.md) | Display brightness: the monitors helper | In force: §4 |
| [0434](archive/0434-display-disconnect-and-reconnect.md) | Display disconnect and reconnect | In force: §4; amended by 0448 |
| [0435](archive/0435-menu-bar-summary-and-ambient-session-feed.md) | Menu bar summary and ambient session feed | In force: §7 |
| [0436](archive/0436-sharing-and-display-projections.md) | Sharing and display projections | In force: §7; amended by 0455 and 0497 |
| [0437](archive/0437-menu-bar-status-item-and-panel.md) | Menu bar status item and panel | In force: §7; panel sharing section narrowed by 0497 |
| [0438](archive/0438-shared-macs-and-displays-settings-pages.md) | Shared Macs and Displays Settings pages | In force: §7 |
| [0448](archive/0448-reconnect-a-display-when-none-is-left-active.md) | Reconnect a display when none is left active | In force: §4 |
| [0449](archive/0449-desk-heartbeat-round-trip-and-first-run-fixes.md) | Desk heartbeat round trip and first-run fixes | In force: §2, §6 |
| [0450](archive/0450-share-keyboard-and-mouse-by-default.md) | Share keyboard and mouse by default | In force: §2, §5; clipboard and displays parts amended by 0455 |
| [0451](archive/0451-live-display-inventory-and-adjustable-mac-placement.md) | Live display inventory and adjustable Mac placement | In force: §2, §5 |
| [0452](archive/0452-desk-lanes-bound-to-an-interface.md) | Desk lanes bound to an interface | In force: §6 |
| [0455](archive/0455-one-sharing-switch.md) | One sharing switch | In force: §3, §5 |
| [0497](archive/0497-sharing-menu-switch.md) | Keep only the sharing switch in the macOS panel | In force: §3, §7 |

Two records filed under other domains also feed this one: the lock-together
source and the panel without a device roster of
[archived 0498](archive/0498-device-controls.md) (§7, §8), and the panel
focus fix of [archived 0501](archive/0501-desk-fixes-and-file-access-policy-profile.md)
(§7).

## Amendments

- 2026-12-30. Reuse the sharing and menu projections in experimental GPUI
  (§7) so a second shell cannot diverge on grants or layout revisions.
  Exercise stale invitations, drag interruption, disabled actions, panel
  navigation and a synthetic Apply over IPC. Verify the installed desk
  watch read-only. Physical switching and display changes remain separate.

- 2026-12-30. Expose the local display controls in experimental GPUI
  settings (§7). The existing projection avoids duplicating hardware policy
  or racing a stale disconnect. Verify the release and preview paths,
  cancellation, hotplug and the targeted IPC round trip with synthetic
  panels. Physical DDC and disconnect checks remain separate.

- 2026-12-24. Bound the source heartbeat pause to the pending entry (§6)
  to keep a pre-admission heartbeat from releasing a newly admitted seat.
  The slow-admit test inspects the first heartbeat after `Enter`. The paired
  fake desktops check that buffered keys arrive in order and subsequent
  input uses the same generation. Physical input was not exercised.
