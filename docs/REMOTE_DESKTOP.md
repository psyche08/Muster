# Remote Desktop

Decisions: [ADR 0016](adr/0016-remote-desktop.md).

Remote lets a paired member view or control another member's desktop. Muster
decides who may connect and carries the media over PeerLink. Downstream
Sunshine (host) and Moonlight (viewer) encode, decode and inject input on
loopback only. How the engines are built and packaged is in
[addons/remote-desktop/README.md](../addons/remote-desktop/README.md).

## Platforms

| Platform | Hosts | Views | Viewer engine |
|---|---|---|---|
| macOS | Yes | Yes | `muster-moonlight`, a separate executable |
| Windows | Yes | Yes | `muster-moonlight.exe`, a child window in the Remote tab |
| iOS | No | Yes | Moonlight C core embedded in the app |
| HarmonyOS | No | Yes | Moonlight C core embedded in the app ([ADR 0020](adr/0020-mobile-apps.md)) |
| Linux (experimental GPUI) | No | Yes | Separate `muster-moonlight` child, OpenH264 in the viewer |
| Android | No | No | None |

`available()` in `musterd/src/desktop_session.rs` reports whether the host
and viewer engines are installed on this device.

## Components

| Component | Where | Role |
|---|---|---|
| Desktop service | `musterd/src/desktop_session.rs`, `desktop_session/` | Admission, leases, host and viewer sessions |
| Permissions | `desktop_session/permissions.rs` | Grants, rule sets, phones, migration |
| Host | `desktop_session/host.rs`, `engine.rs`, `idle.rs`, `occupancy.rs`, `confirmation.rs` | Starts and stops the engine, console rules, takeover |
| Viewer | `desktop_session/viewer.rs`, `handshake.rs`, `apple_viewer.rs`, `native.rs` | Connects, starts the local viewer engine |
| Windows console worker | `desktop_session/console_worker.rs`, `console_worker/diagnostic.rs` | Talks to `muster-stream-worker.exe` on the console |
| Transport | `muster-net/src/remote_desktop.rs`, `remote_desktop/gamestream.rs` | PeerLink service and fixed-channel broker |
| Socket ownership | `muster-platform/src/engine_socket.rs` | Checks that loopback sockets belong to the pinned engine |
| Stream settings | `muster-proto/src/desktop_settings.rs`, `muster-app-core/src/desktop_preferences.rs` | Profile bounds, hellos, saved preference |
| Workspace projection | `muster-app-core/src/update/desktop_session.rs`, `render.rs` | Remote workspace state for every shell |
| macOS host engine | `muster-stream-host` in `Contents/MacOS` | Sunshine, ScreenCaptureKit capture |
| Windows service | `addons/remote-desktop/windows/stream-host.cpp` (`muster-stream-host.exe`) | `MusterStream` SCM service |
| Windows engine | `Sunshine/muster-stream-host.exe` | Sunshine, started by the worker |
| Windows secure surface | `muster-secure-surface` crate (`muster-secure-surface.exe`) | View-only UAC prompt frames |
| Viewer adapters | `addons/remote-desktop/viewer/` (`apple.c`, `windows.cpp`, `video.cpp`, `keyboard.h`) | Moonlight glue for each shell |
| Apple UI | `MusterUI/RemoteWorkspaceView.swift`, `MusterCore/RemoteVideo.swift`, `MusterCore/Input/RemoteKeys.swift`, `MusterMacShim/Sources/Display/Remote.m` | Workspace, video surface, keys |
| Windows UI | `src/native/windows/RemoteWorkspace.cs`, `RemoteStreamSettingsDialog.cs` | Remote tab and settings |
| Experimental GPUI | `src/native/gpui/src/live/remote.rs`, `remote/`, `src/bridge/video.rs`, `src/bridge/linux_video.rs` | Device list, profile editor, takeover, macOS display layer, Linux video canvas and Windows child window |
| HarmonyOS UI | `entry/src/main/ets/view/RemoteView.ets`, `RemoteSurface.ets`, `entry/src/main/cpp/remote_video.cpp` | Workspace and video surface |
| Strings | `muster-i18n/catalog/desktop_session.toml` | User-facing messages |

Crate paths are under `src/muster/crates/`; Apple paths are under
`src/native/apple/`; HarmonyOS paths are under
`src/native/harmonyos/muster/`.

## State

- Grants come from the signed roster: `desktop.view` (view only) and
  `desktop.mouse` (control: pointer and keyboard, with viewing).
- A host's own rule set is `policy.service_grants.desktop` in its local
  policy. When present it replaces member grants; an empty set denies all.
- Older per-device records `desktop-access/<peer>` are migrated once into the
  rule set. The store marks completion with `desktop-policy-migrated`.
- The viewer's stream profile is `desktop-stream.pb` in the app's data
  directory. Invalid or missing files fall back to the default.
- Nothing about a session is persisted: certificates, keys and the input
  grant live in memory and in inherited pipes.

## Stream settings

| Setting | Values | Default |
|---|---|---|
| Longest edge | 640, 1280, 1920, 2560 pixels | 1280 |
| Frame rate | 5, 10, 15, 30, 60 | 10 (30 on Windows) |
| Bitrate ceiling | Automatic, 1, 3, 5, 10, 20, 50 Mbit/s | Automatic |
| Quality | 45, 65, 85 | 65 |
| Host cursor | On, off | On |

The viewer sends its profile in an `MDV2` hello; a viewer that can type adds
a keyboard field that older hosts ignore. Video size keeps the aspect ratio
with even dimensions. The automatic bitrate scales with pixels, frame rate
and quality, from 0.5 to 50 Mbit/s. The older JPEG profile uses `MDJ1`
(default) or `MDJ2` hellos, at most 30 frames per second.

## Flows

### Connect

1. The user selects a device in the Remote workspace and connects.
   Selecting never connects.
2. The viewer opens the `remote-desktop` PeerLink service and sends its
   hello. It waits up to 25 seconds while the host authorizes, and up to
   50 seconds for the host's reply.
3. The host checks membership, the grant and its rule set, and creates a
   lease. If another viewer holds the host, the new viewer is told who and
   may cancel or ask to replace (90 seconds).
4. The host waits up to 10 seconds for the previous engine to release the
   desktop slot, then starts or reuses the engine (section "Host engine").
5. The host makes the GameStream launch itself over a fresh, pinned TLS
   connection and replies with the input grant: view, or pointer and
   keyboard.
6. The viewer starts its Moonlight engine on loopback. The broker carries
   RTSP over TCP and video, ENet control and audio over UDP datagrams.
7. The viewer reports the first decoded, drawn frame, or the failed stage.

### Host engine on macOS

- The console is `Covered`, `Standing` or `Session { locked }`. Covered
  refuses. A viewer admitted onto the standing unlock ends it; media starts
  once the relocked console is seen, within 40 seconds.
- A sleeping display is woken by declaring remote user activity; the host
  waits up to 5 seconds.
- On a locked console the viewer sees the login surface and, with control,
  can type there. When the console unlocks, the engine follows to the
  desktop once.
- After a disconnect from the unlocked desktop, the engine may stay dormant
  for 30 seconds and be reused by the next admitted viewer. A locked start
  never reuses it.

### Host engine on Windows

- `MusterStream` (LocalSystem) watches the physical console session and asks
  Task Scheduler to start `muster-stream-worker.exe` for the enrolled user
  in that session.
- musterd sends each lease to the worker over its account- and
  session-specific pipe. The worker starts the engine in a kill-on-close job
  and returns ready, ready (view only), no desktop, or start failed.
- On the lock screen the worker captures the LockApp window, view only.
  During a UAC prompt the engine shows frames from `muster-secure-surface.exe`,
  view only. The sign-in screen is not shared.
- A failed start writes `capture-startup-failure.log` in the user's Muster
  log directory: stage, outcome, status and elapsed time.

### Linux viewer

An unprivileged musterd locates the [Moonlight executable](../addons/remote-desktop/README.md#linux-viewer)
beside itself. Linux uses the configured video request and the existing
Mac and Windows host handshake. It does not offer capture or legacy JPEG.
The broker checks each local endpoint against the retained child's sockets
using procfs and process descriptors. If the sandbox denies those checks,
the viewer cannot connect. The decoder processes one access unit at a time,
keeps one completed picture for the current session and discards late work
after disconnect. Changing tabs preserves the stream.

### Input

- Pointer input needs a control grant. Keys need the session's keyboard
  grant, which on Windows is given only for a session opened on the
  unlocked console.
- The macOS viewer captures input while controlling: every key goes to the
  host, and Control+Option+Shift+X releases. Command+Option+Escape stays
  local. The event tap needs Accessibility for Muster.
- The Windows viewer forwards keys while its surface has focus; Windows
  reserved shortcuts stay local.
- On Linux, click inside the fitted picture to focus it. A control grant
  enables left drag, right click, scrolling and keys delivered to the
  focused GPUI window. Ctrl+Alt+Shift+X, loss of focus and navigation
  release held keys and any active drag. Click again to resume. Shortcuts
  reserved by the window manager stay local.
- The GPUI macOS viewer shares `MusterUI/MacRemoteSurface.swift` with
  SwiftUI. AppCore binds input to the current session and queues releases
  for held physical keys on navigation away from Remote. The display
  layer keeps consuming ordered video while hidden. Returning to Remote
  mounts only the current session's layer. Closing the stream flushes it.
- iOS types through the system text editor. HarmonyOS sends each typed key
  from an invisible key catcher, and the core turns it into key transitions
  ([ADR 0020](adr/0020-mobile-apps.md)).
- The host engine tracks held keys and repeats them (500 ms, then about
  25 per second). Losing the grant, a lock on Windows, or session end
  releases every held key.

### End

Disconnect, revocation, a changed roster, replacement, app shutdown, a ping
timeout and, on Windows, a lock or loss of the ordinary desktop end the
session. On iOS, moving the app to the background also ends it.

## Limits

| Limit | Value |
|---|---|
| Control message | 16 KiB |
| Media datagram | 1,141 bytes |
| Authorization guard poll | 100 ms |
| Video queue | 256 packets per session, 512 per route |
| Viewer TCP channels | 8 |
| Takeover choice | 90 seconds |
| Previous engine release | 10 seconds (engine reaped within 3 seconds of its kill) |
| Dormant macOS engine | 30 seconds |
| Standing unlock relock wait | 40 seconds |
| Display wake | 5 seconds |
| Engine ready after start | 30 seconds |

## Diagnostics

- The host logs `Desktop session input: mouse=… keyboard=…` with the reason
  for each mode. It never logs key content.
- `muster debug desktop-display-sample` samples the physical display through
  the host's capture path and prints state and size, never pixels.
- Viewer failures arrive on the adapter's status pipe as a stage or a
  termination code and appear in the workspace.
- Diagnostics in general: [ADR 0022](adr/0022-diagnostics.md).

## Permissions to grant by hand

- macOS host: Screen Recording and Accessibility for Muster.
- macOS viewer: Accessibility for Muster, to capture system shortcuts.
- Windows host: the `MusterStream` service installed by the setup, and the
  enrolled user signed in on the console.

## How to test

```sh
cd src/muster
cargo test -p musterd desktop_session
cargo test -p musterd --test access
cargo test -p muster-net remote_desktop
cargo test -p muster-platform engine_socket
cargo test -p muster-proto desktop_settings
cargo test -p muster-app-core --test remote_workspace
cargo test -p muster-secure-surface        # Windows only
```

- Apple: `MacRemoteKeyboardTests`, `RemoteHardwareKeysTests` and the
  `MusterRemoteDebug` scheme; `scripts/ios-remote-debug.py` in
  `src/native/apple/MusterApp` drives a simulator.
- Windows UI: `src/native/tests/windows-agent-catalog/DesktopViewerTests.cs`.
- Linux x64: the GPUI workflow builds the separate child, checks invalid
  bootstrap records and exercises synthetic 720p video, fitted input,
  takeover and disconnect. It also runs a disposable musterd with the
  viewer absent, group-writable and correctly installed. A virtual X11
  window checks the pixels before, during and after a view-only stream.
  The Rust workspace tests check ownership of a real child socket.
  These checks do not demonstrate a paired desktop.
- The [GPUI checks](CONVERSATION_WORKBENCH.md#experimental-gpui-desktop-client)
  cover control actions through a synthetic Unix socket and a separate
  installed-daemon roster read. For the offscreen macOS display test, run
  the following from `src/native/gpui` on macOS 14.4 or later with FFmpeg
  and the Xcode command line tools. The test uses no real desktop or
  system event tap.

  ```sh
  dir=$(mktemp -d)
  ffmpeg -v error -f lavfi -i testsrc2=size=640x360:rate=10 -frames:v 1 \
    -c:v libx264 -tune zerolatency -f h264 "$dir/frame.h264"
  xcrun swiftc -parse-as-library -swift-version 5 -D MUSTER_GPUI \
    -target "$(uname -m)-apple-macosx14.4" \
    ../apple/MusterApp/Sources/MusterCore/RemoteVideo.swift \
    ../apple/MusterApp/Sources/MusterCore/Input/RemoteKeys.swift \
    ../apple/MusterApp/Sources/MusterUI/MacRemoteSurface.swift \
    src/live/remote/apple.swift scripts/RemoteSurfaceTest.swift -o "$dir/viewer"
  "$dir/viewer" "$dir/frame.h264"
  ```
- Engines: the tests under `addons/remote-desktop/tests/` and the CMake
  check described in the add-on README.
- Open acceptance and device runs: [ADR 0016](adr/0016-remote-desktop.md#verification).
