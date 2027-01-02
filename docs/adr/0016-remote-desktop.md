# ADR 0016: Remote Desktop

- Date: 2026-12-18
- Status: Accepted
- Domain: remote-desktop
- Fact document: [REMOTE_DESKTOP.md](../REMOTE_DESKTOP.md)
- Related: [ADR 0002](0002-network.md), [ADR 0003](0003-identity-and-access.md),
  [ADR 0004](0004-locked-use.md), [ADR 0018](0018-mac-app.md),
  [ADR 0019](0019-windows-app.md), [ADR 0020](0020-mobile-apps.md),
  [ADR 0021](0021-updates-and-distribution.md), [ADR 0024](0024-add-ons.md)

## Context

Remote lets a paired member view or control another member's desktop. A Mac
or a Windows PC can host. A Mac, a Windows PC, an iPhone, a HarmonyOS
device or the experimental Linux GPUI viewer can view. The media engines are downstream Sunshine (host) and
Moonlight (viewer), kept as source in `addons/remote-desktop`. Muster keeps
everything about trust: who may connect, what they may do, the transport
and when a session ends.

Several forces shaped the design. The engines are GPL code and must stay in
their own processes. Their ports and web interfaces must never be reachable
from the network. Capture needs the operating system's screen and input
permissions, which belong to the Muster app on macOS and to the signed-in
console user on Windows. Viewers want to reach locked machines, and the
Locked Use cover ([ADR 0004](0004-locked-use.md)) must never show a desktop
it exists to hide.

This record consolidates the archived records listed under "Records it
replaces". Building the engines is described in
[addons/remote-desktop/README.md](../../addons/remote-desktop/README.md).

## Decision

### 1. Engines

- Downstream Sunshine and Moonlight source lives in `addons/remote-desktop`
  with upstream licenses and attribution intact. They are media engines,
  not a trust stack. GPL code stays out of the Apache-licensed Rust and UI
  targets. The host engine and the macOS, Linux and Windows viewers are
  separate executables. The combined binary and source distribution is
  reviewed before an app that embeds an engine is released. (was 0242, 0280,
  0301)
- The engines' corresponding source is published beside the packages that
  carry them, never inside an installed app. On macOS `build-host.py`
  writes `Muster-Host-Sources-macos-<arch>-<sha256 prefix>.tar.gz` outside
  the bundle, and the app carries `Resources/ThirdParty/Host-Sources.txt`
  naming that file, its SHA-256 and size, the GitHub releases and the
  site's `desktop/` URL (GPLv3 §6(d)). Windows already ships its
  `-sources.zip` beside the MSI. A source archive leaves out the AMD AMF
  SDK's `Thirdparty/` tree: prebuilt Windows FFmpeg DLLs, import libraries
  and PDBs that are not source and that no Muster build uses. (amended
  2026-12-21)
- The Sunshine build binds only IPv4 loopback and starts no web UI, UPnP,
  mDNS or tray. It removes PIN pairing and configured application launches
  and captures only the desktop. It reads one session certificate and the
  negotiated input grant from an inherited pipe, keeps them in memory, and
  exits when that pipe closes. (was 0242, 0278)
- The Moonlight C core accepts only the literal `127.0.0.1` as its host.
  (was 0242)
- Both engines are built from the checked-in source with pinned
  dependencies outside the vendored tree. Runtime library references are
  checked before an engine is embedded. (was 0282)
- The engines' loopback ports are never published through port forwarding
  or l4forwarder ([ADR 0024](0024-add-ons.md)). (was 0242)

### 2. Transport

- Remote is a dedicated PeerLink service, `remote-desktop` version 1
  (`muster-net/src/remote_desktop.rs`). Control messages of at most 16 KiB
  travel on one stream; media travels as session-bound datagrams tagged
  `0x01` with a 64-bit stream id, at most 1,141 bytes each. The session's
  authorization guard is polled every 100 ms and ends the session when it
  fails. There is no VPN, LAN or WAN path outside it. (was 0242, 0279)
- `remote_desktop/gamestream.rs` is a fixed-channel broker. The wire names
  engine channels, never addresses or ports; each side chooses its port base
  locally. Only the viewer opens TCP channels (at most 8), and only RTSP is
  bridged over TCP. UDP channels carry video, ENet control and audio.
  Sockets bind IPv4 loopback and TCP half-closes are preserved. (was 0279,
  0301)
- The host daemon creates a session-only TLS identity, pins the child's
  certificate, and makes the GameStream HTTPS requests itself: the
  application list and the launch, each on a fresh mutually authenticated
  loopback connection (no pooling). The peer has no HTTP or HTTPS route to
  the child. (was 0279, 0362)
- Media queues absorb engine bursts: 256 video packets per session and 512
  per route, with small separate control and audio queues. Delivery never
  blocks, so a full video queue cannot stop control or vnet dispatch.
  Saturation is logged as counts only. (was 0290)
- Each delivery checks that the local socket belongs to the pinned engine
  process (`muster-platform/src/engine_socket.rs`). On Windows, TCP
  TIME_WAIT rows are ignored, and a conflicting live owner is refused.
  (was 0279, 0325, 0333)
- On Linux the unprivileged viewer daemon checks its retained child's
  sockets through a process descriptor. A cached descriptor number is
  only a search hint. Recheck the type and local address on each delivery
  so descriptor reuse cannot transfer ownership. Missing kernel support,
  insufficient permission or an absent private engine disables viewing.

### 3. Authorization

- Signed roster scopes decide: `desktop.view` is view only;
  `desktop.mouse` means control, pointer and keyboard together, and
  includes viewing. The scope name stays `desktop.mouse` on the wire and in
  storage. `DeviceGrant.keyboard` still parses but is ignored and written
  false. (was 0287, 0346)
- A receiver's explicit desktop rule set (`policy.service_grants.desktop`)
  replaces the member grants on that host. An empty set denies everyone.
  A blanket grant for all paired desktops does not extend to phones; a
  phone needs an explicit grant and is only ever a viewer. (was 0287, 0299)
- Every connection needs current paired membership and a grant. The lease
  records peer, pairing, roster revision, mode and generation, and is
  rechecked on each connection and while streaming. Losing any of them ends
  the session. (was 0287, 0289)
- Older per-device access records (`desktop-access/<peer>`) are migrated
  once into the rule set. The per-device sharing actions are retired; they
  answer that incoming access is managed in Settings. (was 0286, 0287)
- All of this is decided in Shared Rust,
  `musterd/src/desktop_session/permissions.rs`, with grants as in
  [ADR 0003](0003-identity-and-access.md). (was 0242, 0287)

### 4. Host sessions

- An admitted request starts the host. A host has one viewer at a time. A
  second viewer is admitted under its own grant first, then told who holds
  the host and may cancel or ask to replace within 90 seconds. The host
  compares the occupant's generation under its lock, revokes the old stream
  before granting the new one, and applies the new viewer's own level.
  (was 0295)
- The daemon owns the engine's lifetime through the session and shutdown
  signals. Disconnect, revocation, host disablement, ping timeout and the
  console rules below stop capture and input. (was 0242, 0289)
- On macOS the engine uses fixed ports, so the desktop slot is held until
  the previous engine is parked or reaped (bounded at 3 seconds after the
  kill). An unlocked engine may stay dormant for 30 seconds after a
  disconnect; a returning viewer passes normal admission and gets fresh
  credentials. A locked start never reuses it. (was 0294, 0533)
- The viewer's Moonlight adapter reports the failed startup stage or the
  termination code over its private status pipe. The first-paint event
  follows a decoded frame drawn in the viewer. Records carry no media,
  addresses, credentials or engine logs. (was 0288)
- The host logs one line per session start with the granted mouse and
  keyboard modes and what decided them, never key content. The app core
  shows a distinct status when a visible session has the mouse but not the
  keyboard, as with an older peer. (was 0345, 0346)
- `muster debug desktop-display-sample` samples the physical display
  through the host's capture path under its ordinary permissions, takes the
  desktop slot and reports state and size only, never pixels. (was 0309,
  0312)

### 5. macOS host

- The engine is `muster-stream-host`, a Mach-O tool beside musterd in
  `Contents/MacOS` with no bundle of its own, so it uses the app's TCC
  identity. The app asks for Screen Recording when sharing and
  Accessibility for control; the tool only preflights them. (was 0283)
- Capture uses ScreenCaptureKit on the selected display. The host reads the
  console as `Covered` (privacy cover, any Locked Use lease other than the
  standing unlock, or a session not on the console), `Standing`, or
  `Session { locked }`. A viewer never sees a desktop unlocked under any
  cover. (was 0309, 0533)
- A viewer may connect while the Mac is locked and sees the live login
  surface. A control grant may move the pointer, click and type there; keys
  follow the locked session's own keyboard focus. macOS alone authenticates
  what is typed; Muster never reads, fills, logs or stores it. (was 0306,
  0309, 0533)
- When the console unlocks during a session, the host rechecks the grant,
  signals the engine once over its owner pipe and follows to the desktop.
  Held keys and buttons are released and repeat stops first. Relock, loss of
  the console, revocation or replacement end the session. (was 0311, 0533)
- A viewer admitted onto this Mac's standing unlock ends it
  (`Owner::end_standing`). Media starts only once the relocked console is
  seen, within 40 seconds; otherwise the session ends. No standing unlock
  starts while a viewer is engaged. (was 0533)
- Before starting the engine, the host wakes a sleeping display by
  declaring remote user activity and waits up to 5 seconds. No display, or
  none waking, fails with that reason. Nothing keeps the Mac awake after
  the session. (was 0533)
- The older JPEG frame profile (hello `MDJ1`/`MDJ2`) is kept for older Apple
  viewers on the unlocked desktop only: ScreenCaptureKit and ImageIO,
  aspect-preserving frames, a latest-frame slot at each end. (was 0299,
  0300, 0301, 0309)

### 6. Windows host

- `MusterStream` is an automatic SCM service (`muster-stream-host.exe`,
  LocalSystem) with no network listener. It tracks the attached, nonzero
  physical console session and asks Task Scheduler to start the worker for
  the installer-configured SID in that session. It rechecks the session
  before dispatch. (was 0324, 0326, 0397)
- `muster-stream-worker.exe` runs unelevated in the physical session as
  the enrolled user. It serves an account- and session-specific pipe, and
  each end verifies the other's installed image. For an authorized lease it
  checks the ordinary desktop and starts `Sunshine/muster-stream-host.exe`
  in a kill-on-close job; the broker pins that process. Pipe closure,
  process exit, revocation and loss of the ordinary desktop end the lease.
  (was 0324, 0325)
- A console with no signed-in user is unavailable. Only a paired and
  authorized viewer learns why. (was 0324, 0325)
- While the console is locked, the worker captures the foreground LockApp
  window as its own target, pins its process and window, and ends the lease
  when the surface changes. Such a session is view only. (was 0306, 0331)
- During a UAC prompt, `muster-secure-surface.exe` (a SYSTEM helper with a
  restricted token, started by the service for the verified worker) copies
  the primary output into a read-only shared section while its gate holds:
  one active, unlocked console session, the `Winlogon` input desktop, a
  foreground `consent.exe` and no visible `LogonUI`. The engine switches to
  that source and back, and shows a "withheld" frame while the gate fails.
  It is view only; input on the secure desktop is not implemented. (was 0397)
- The keyboard is negotiated only for a session opened on the unlocked
  console and stops on a lock. (was 0314, 0346, 0533)
- The host picks its HTTP, HTTPS and RTSP listeners together from free
  loopback ports, checks and holds them until launch, and keeps a separate
  UDP base for older viewers. (was 0320)
- A capture startup failure replaces `capture-startup-failure.log` in the
  user's Muster log directory with the stage, outcome and status. It is
  best effort. (was 0361)

### 7. Input

- The daemon accepts pointer input only with a control grant, and keys only
  with the session's keyboard grant. View-only sessions inject nothing.
  (was 0278, 0346)
- Keys travel as `Stroke { code, down, modifiers }` (a Windows virtual-key
  code 1..=0xFE, a modifier mask up to 0x0F), as `Text` from the iOS
  editor, or as the fixed keys Backspace, Return and Escape. Each is bound
  to the current session and grant. (was 0314, 0330, 0349)
- The host engine delivers real key-down and key-up events with its own
  held-key tracking and repeat (500 ms delay, about 25 per second). Every key
  passes the negotiated mode, surface and console checks; a refusal releases
  every held key and stops repeat. The engine has no shortcuts of its own.
  (was 0350)
- Input methods compose on the host. The macOS and Windows viewers send
  physical keys, keep their local input method off the surface, and release
  what they hold on focus loss and teardown. (was 0349, 0387)
- On the macOS viewer a controlling session starts captured: every key is
  forwarded (with Accessibility, through an event tap), the pointer stays on
  the surface, and Control+Option+Shift+X alone releases. Command+Option+Escape
  is never captured. The activation click reaches the host. The adapter
  applies each left-button transition once. (was 0349, 0363, 0367)
- The Windows viewer forwards key transitions only while its painted,
  connected, keyboard-authorized surface has focus, following the vendored
  Moonlight Qt keyboard handler. Windows-reserved shortcuts stay local.
  (was 0387)

### 8. Viewers

- Remote is one workspace in every shell. Shared Rust projects the eligible
  devices, selection, availability and any pending takeover. Selecting a
  device never connects. Switching tabs keeps the stream; disconnect and app
  shutdown end it. On iOS, backgrounding ends it. (was 0296, 0299)
- Windows: the Remote tab follows Terminals and mounts the viewer child in a
  stable panel; the device details shortcut opens it. The viewer gets a
  dynamic loopback RTSP port and three OS-assigned UDP ports per session in
  its MVW4 pipe record. It paints into an aspect-fitted viewport and reports
  the first frame after it is drawn. (was 0296, 0320, 0386, 0529)
- Stream settings (longest edge, frame rate, bitrate ceiling, quality, host
  cursor) are one local preference, validated by Shared Rust before saving,
  before connecting and at admission. A session keeps the profile it opened
  with. The host's reply sets the input grant. (was 0300, 0408)
- Linux GPUI uses the desktop Moonlight child and the same ordered H.264
  access units as the Apple viewer. Software decoding runs off the UI and
  runtime threads. Only completed images can be replaced by newer ones.
  Decode failure ends the lease. The local adapter maps the fitted image
  and focused keys to the session's existing input sink. Loss of focus or
  capture releases outstanding input. Linux has no host path.
- Apple: the macOS viewer runs the separate executable `muster-moonlight`;
  iOS embeds the Moonlight core. The display adapter decodes ordered H.264
  access units. HarmonyOS embeds the same core
  ([ADR 0020](0020-mobile-apps.md)). (was 0301)
- The experimental GPUI shell uses the same Remote projection and viewer
  engines. On Windows the parent HWND survives tab changes. On macOS a
  connection owns one ordered decoder and the visible tab mounts its
  session's display layer and the shared AppKit input view. Unmounting
  releases input and detaches callbacks. Each callback is bound to the
  selected device and session. AppCore checks the current grant and releases
  held physical keys through the same queue when leaving Remote, even if a
  later UI callback would arrive after the tab change. A full queue ends
  the session so a release cannot be silently lost.
- Mobile viewers draw one decoded pixel per layout point, clip and center,
  and pan with three fingers under either grant; input maps through the
  video canvas, so a pan never changes what a tap targets. iOS types through
  the system text editor. (was 0313, 0314)

## Alternatives

- Stock Sunshine on the vnet address, a TCP tunnel, or a VPN or LAN path:
  each keeps the web UI or adds a route outside Muster's authorization, and
  a TCP tunnel cannot carry GameStream's UDP. (was 0242)
- A generic TCP or UDP tunnel inside the session: the viewer could pick
  other destinations. (was 0279)
- A prompt per session, or a second access list in Devices: the first
  interrupts reconnects, the second gives conflicting controls. (was 0287)
- Faster JPEG frames instead of H.264: still independent frames. (was 0301)
- Moving the whole daemon onto the Windows console, or starting the engine
  at boot: unrelated work would stop, or media would start before anyone is
  authorized. (was 0324)
- Running the Windows engine as SYSTEM, or turning off
  `PromptOnSecureDesktop`: the first puts protocol parsing within reach of
  every viewer at SYSTEM; the second weakens every elevation prompt.
  (was 0397)
- A separate keyboard switch, or renaming the scope to `desktop.control`:
  a switch to miss, or a roster change for a label. (was 0346)
- Composing text on the viewer: it cannot express shortcuts and shows
  candidates in the wrong place. (was 0349, 0387)
- Refusing Remote under any Locked Use lease, or streaming the desktop under
  the standing cover: the first locks out an idle Mac, the second exposes
  what the cover hides. (was 0533)

## Consequences

- What a key types follows the host's layout and input source. A viewer
  and host must both carry real key transitions; a newer macOS viewer
  types only Backspace, Return and Escape into an older host. (was 0349,
  0350)
- A held modifier alone has no repeat timer; if the console locks at that
  moment it is released by the next key or by session end. (was 0350)
- Windows: the sign-in screen (no LockApp window) is not shared, the lock
  screen and UAC prompts are view only, and a UAC prompt can be answered
  only at the machine. (was 0306, 0331, 0397)
- Android has no Remote viewer and Linux shares no desktop (`available()`
  in `musterd/src/desktop_session.rs`).
- A viewer that connects to a sleeping Mac wakes its display for the
  session only. (was 0533)
- Releases that embed Moonlight in iOS or HarmonyOS need the combined
  license review before publication. (was 0301)
- Manual prerequisites: on macOS, Screen Recording and Accessibility for
  Muster; on Windows, the installed `MusterStream` service and an enrolled,
  signed-in console user. (was 0283, 0324)

## Verification

- Shared Rust: `musterd/src/desktop_session/permissions.rs` tests (grants,
  rule sets, phones, blanket grants, the legacy keyboard flag);
  `host.rs` tests such as
  `remote_surface_allows_one_unlock_of_the_admitted_console`,
  `a_viewer_admitted_onto_the_standing_unlock_starts_on_the_relocked_console`,
  `a_desktop_session_never_follows_the_console_under_a_cover` and
  `private_host_launch`; `engine.rs` tests for launch encoding and
  `locked_window_only_narrows_the_negotiated_input_grant`;
  `muster-net` `remote_desktop` and `gamestream` tests;
  `muster-platform/src/engine_socket.rs` tests; `musterd/tests/access.rs`.
- App core: `muster-app-core/tests/remote_workspace.rs`.
- Windows: `muster-secure-surface` tests,
  `src/native/tests/windows-agent-catalog/DesktopViewerTests.cs`, and
  `addons/remote-desktop/tests/windows_viewer.cpp` and
  `windows_viewer_exit.py`.
- Apple: `MacRemoteKeyboardTests.swift`, `RemoteHardwareKeysTests.swift`,
  `MusterRemoteDebug/RemoteDebugTests.swift`, and
  `src/native/apple/MusterApp/scripts/ios-remote-debug.py` against a
  simulator.
- Engines: the CMake check in `addons/remote-desktop` (Moonlight C core),
  `tests/sunshine_bootstrap.cpp`, `tests/moonlight_loopback.c` and
  `tests/mac_host.py`.
- Open: the Windows sign-in screen; secure-desktop input (phase 2); a
  HarmonyOS viewer against a live host; a full device matrix for each
  viewer and host pair, as listed in
  [tests/harness/README.md](../../tests/harness/README.md).

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0242](archive/0242-muster-remote-desktop-engines.md) | Bundle remote desktop engines behind Muster authorization | In force: §1, §2, §3 |
| [0277](archive/0277-paired-desktop-host-offer.md) | Bind remote desktop sharing to the selected member and local owner | Superseded by 0286 and 0287 |
| [0278](archive/0278-sunshine-session-input.md) | Start the downstream Sunshine child with one session certificate | In force: §1, §7 |
| [0279](archive/0279-gamestream-session-bridge.md) | Carry fixed GameStream engine channels within an admitted session | In force: §2 |
| [0280](archive/0280-native-paired-desktop.md) | Open a paired desktop from the native device view | In force: §1; first stream profile amended by 0300 and 0408 |
| [0282](archive/0282-source-built-desktop-engines.md) | Build the paired desktop engines from Muster source | In force: §1; macOS bundle layout amended by 0283 |
| [0283](archive/0283-muster-mac-capture-identity.md) | Authorize the enclosing Muster app for paired desktop capture | In force: §5 |
| [0286](archive/0286-remember-paired-desktop-access.md) | Remember incoming desktop access for a paired device | Superseded by 0287; its records are migrated (§3) |
| [0287](archive/0287-desktop-service-authorization.md) | Authorize remote desktop as a persistent service | In force: §3; unlocked-console requirement amended by 0306, 0309 and 0533 |
| [0288](archive/0288-desktop-viewer-media-status.md) | Report native viewer failures to the desktop session | In force: §4 |
| [0289](archive/0289-desktop-host-session-lifetime.md) | Keep the capture engine active for the paired desktop session | In force: §3, §4 |
| [0290](archive/0290-desktop-media-bursts.md) | Buffer video packet bursts in the paired desktop broker | In force: §2 |
| [0294](archive/0294-desktop-host-idle-and-viewer-window.md) | Retire idle desktop hosts and use an independent viewer window | In force: §4 (dormant host); viewer window superseded by 0296 |
| [0295](archive/0295-desktop-takeover-confirmation.md) | Confirm replacement of the current desktop viewer | In force: §4 |
| [0296](archive/0296-embedded-remote-workspace.md) | Embed remote desktop in the Windows Remote workspace | In force: §8 |
| [0299](archive/0299-apple-remote-workspace.md) | View paired desktops in the Apple Remote workspace | In force: §3, §5, §8; JPEG transport for new viewers superseded by 0301 |
| [0300](archive/0300-apple-remote-stream-settings.md) | Configure the Apple Remote stream before connecting | In force: §5, §8 |
| [0301](archive/0301-desktop-gamestream-roles.md) | Use Sunshine hosts and Moonlight controllers for Remote | In force: §1, §2, §8 |
| [0303](archive/0303-apple-udp-receive-route-errors.md) | Retry an isolated Apple UDP receive route error | Refiled: in force under [ADR 0002](0002-network.md) §2 (`muster-net/src/magicsock.rs`) |
| [0304](archive/0304-mobile-remote-native-pixels.md) | Display mobile Remote video at native pixel size | Superseded by 0313 |
| [0306](archive/0306-physical-lock-screen-remote.md) | Control the physical lock screen from Remote | In force: §5, §6; Windows sign-in screen not delivered |
| [0309](archive/0309-macos-remote-screencapturekit.md) | Try ScreenCaptureKit on the signed-in physical console | In force: §5; disconnect on unlock superseded by 0311 |
| [0311](archive/0311-remote-continues-after-mac-unlock.md) | Continue an active Remote connection after macOS unlock | In force: §5 |
| [0312](archive/0312-sunshine-display-sample.md) | Check physical display sampling in the macOS Sunshine host | In force: §4 |
| [0313](archive/0313-mobile-remote-display-points.md) | Display one video pixel per mobile layout point | In force: §8 |
| [0314](archive/0314-mobile-remote-keyboard.md) | Type into an authorized Remote desktop from a mobile keyboard | In force: §7, §8 (iOS editor); keyboard opt-in superseded by 0346 |
| [0319](archive/0319-macos-remote-hardware-keyboard.md) | Type on the focused macOS Remote video surface | Superseded by 0349 |
| [0320](archive/0320-focused-windows-remote-keyboard.md) | Send keyboard input from the focused Windows Remote viewer | In force: §6, §8 (dynamic listeners); local text superseded by 0387; fixed UDP ports superseded by 0529 |
| [0324](archive/0324-resident-windows-stream-host.md) | Keep the Windows stream host running and select the physical console | In force: §6; LocalService account superseded by 0397 |
| [0325](archive/0325-ordinary-console-stream-worker.md) | Lease the signed-in Windows user's physical desktop | In force: §2, §6; secure-desktop handling amended by 0397 |
| [0326](archive/0326-select-console-by-session.md) | Select the physical console independently of its login account | In force: §6 |
| [0330](archive/0330-focused-remote-escape.md) | Forward Escape from the focused Mac Remote viewer | In force: §7 (Escape key); macOS viewer handling superseded by 0349 |
| [0331](archive/0331-windows-lockapp-window.md) | Bind locked Windows capture to the foreground LockApp window | In force: §6 |
| [0333](archive/0333-windows-rtsp-time-wait.md) | Verify Windows media socket ownership against live endpoints | In force: §2 |
| [0345](archive/0345-name-a-mouse-only-remote-session.md) | Name a mouse-only Remote session instead of discarding keys silently | In force: §4; keyboard opt-in removed by 0346 |
| [0346](archive/0346-desktop-control-includes-the-keyboard.md) | Desktop control is one permission covering mouse and keyboard | In force: §3, §7; locked-start rule on macOS superseded by 0533 |
| [0349](archive/0349-remote-key-forwarding-and-input-capture.md) | Forward every key and capture input on the macOS Remote viewer | In force: §7 |
| [0350](archive/0350-host-engine-key-transitions.md) | Deliver real key transitions in the Remote host engine | In force: §7 |
| [0361](archive/0361-windows-capture-startup-diagnostics.md) | Record Windows capture startup failures | In force: §6 |
| [0362](archive/0362-fresh-private-capture-launch-connection.md) | Use a fresh connection for the private capture launch | In force: §2 |
| [0363](archive/0363-mac-remote-activation-click.md) | Deliver the macOS viewer's activation click to the remote surface | In force: §7 |
| [0367](archive/0367-overlapping-remote-pointer-gestures.md) | Keep Apple Remote video running across overlapping pointer gestures | In force: §7 |
| [0386](archive/0386-windows-remote-frame-paint.md) | Preserve the Windows remote picture between frames | In force: §8 |
| [0387](archive/0387-windows-remote-host-input-method.md) | Compose with the remote host's input method from Windows | In force: §7 |
| [0397](archive/0397-windows-uac-secure-desktop.md) | Show the Windows UAC secure desktop through a SYSTEM surface helper | In force: §6 (phase 1); phase 2 not implemented |
| [0408](archive/0408-windows-remote-stream-settings.md) | Configure the embedded Windows Remote viewer | In force: §8 |
| [0529](archive/0529-windows-viewer-udp-ports.md) | Allocate Windows viewer UDP ports per session | In force: §8 |
| [0533](archive/0533-remote-viewer-on-the-locked-mac.md) | A Remote viewer types on the Mac lock screen and reconnects after the standing unlock | In force: §4, §5, §6 |

## Amendments

- 2026-12-31. Add the experimental Linux viewer to use the existing
  paired session without a second transport or an embedded GPL engine.
  Verification covers socket ownership, loss of ownership, ordered
  720p decoding, input release and takeover over isolated IPC. A physical
  Linux connection to a paired host remains a separate acceptance run.

- 2026-12-30. Reuse the native viewers for experimental GPUI and keep
  video off the coalescing view-model channel. Track physical key releases
  in AppCore because a tab switch can precede AppKit teardown. Verified
  selection, takeover, stale input and tab changes with synthetic IPC,
  decoded a generated H.264 frame on macOS and linked the Windows x64
  client. Paired-device video and control remain separate acceptance runs.

- 2026-12-21. The 1.9.4 Mac ZIP was 760 MB, 680 MB of it
  `Resources/ThirdParty/Host-Sources.tar.gz` inside the app; 1.24 GB of that
  archive's 1.65 GB were the AMF SDK's prebuilt Windows FFmpeg binaries. Every
  automatic update downloaded it again, since the feed carries full packages
  only. The owner chose a URL notice over bundled source. Publish the
  archive beside the packages, put a notice with its name, digest and
  download locations in the app, and leave `AMF/Thirdparty` out of both
  platforms' source archives. Excluding that tree alone took the macOS
  archive from 683 MB to 244 MB when 1.9.4's was repacked. Unit tests cover
  the filter and the notice; a signed release build, its packaging and the
  published archive are verified with the next Mac release.
