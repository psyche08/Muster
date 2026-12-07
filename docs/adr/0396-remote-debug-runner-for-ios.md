# ADR 0396: Drive the installed iOS app remotely with an XCUITest runner

- Date: 2026-12-07
- Status: Accepted; runner and client verified on the iOS simulator, physical iPhone pending
- Related: [ADR 0370](0370-paired-agent-acceptance-harness.md), [ADR 0392](0392-mermaid-diagrams-and-raw-text.md), [MusterApp README](../../src/native/apple/MusterApp/README.md#remote-screenshots-and-input-ios), [harness](../../tests/harness/README.md)

## Context

Agents test the iOS app on a physical iPhone through Xcode's Device Hub
window. The ADR 0392 device acceptance showed what that costs:

- every tap is a click on a mirrored window, which needs a full-screen
  control grant and a hand-made mapping from window to phone coordinates;
- scrolling has to start at particular margins so it does not scroll an
  inner view or hit the composer;
- `devicectl device capture screenshot` fails while the phone is locked, and
  there is no element tree to say what is on screen.

The request was a remote-debugging target that can take screenshots and
operate the app, and that uses the release app id, so the app under test is
the real one: same keychain, pairing, push environment and data as the
installed build, and no second Muster on the phone.

## Decision

Add `MusterRemoteDebug`, an iOS UI-test bundle with no target application,
and the scheme of the same name. It does not build, link or install the app
and needs no Rust core.

- **The app under test.** The runner drives `XCUIApplication(bundleIdentifier:)`
  for `dev.linsheng.muster`, the release id, so it works with whatever build
  is installed: TestFlight, App Store or a development build.
  `MUSTER_REMOTE_DEBUG_APP` can name another bundle, and requests can address
  `springboard` for system alerts.
- **The runner's own id.** Xcode names it `<bundle id>.xctrunner`, here
  `dev.linsheng.muster.remotedebug.xctrunner`. Automatic signing covers it
  with the team's wildcard development profile, so no App ID is registered
  and the app's profiles are untouched.
- **The server.** Its one test, `testServe`, runs an HTTP/1.1 server on
  `127.0.0.1` until a client posts `/stop`.
  - Each request is answered on the main queue, where XCTest's UI calls
    belong, while the test method keeps the main run loop turning.
  - Requests carry a bearer token, at least 32 characters, from
    `MUSTER_REMOTE_DEBUG_TOKEN`, compared in constant time. Any app on the
    phone can reach the same loopback port, so the token is required there
    too.
  - XCTest failures raised while a request is answered (a missing element, no
    keyboard focus) become that request's error, cut to their first line, and
    do not end the session. Any other failure is recorded as usual.
- **The routes.**
  - `/status`, `/screenshot` (PNG, or JPEG with `?jpeg=quality`) and `/tree`
    (the accessibility snapshot with frames in points).
  - `/tap`: by point, or by label, identifier, label substring, type and
    index, with long press and double tap.
  - `/swipe`, with a hold before the drag and a velocity; `/type`, into the
    focused field or a named element; `/press`: home, plus volume buttons on
    devices.
  - `/app`: activate, launch, terminate or state; `/stop`.
- **The client.** `scripts/ios-remote-debug.py`, Python standard library
  only.
  - `start` runs `xcodebuild test-without-building` on the build-for-testing
    `.xctestrun`, detached, with the token, port and app passed as
    `TEST_RUNNER_` variables. It then waits until `/status` answers.
  - On a phone it reaches the port through usbmuxd's `Connect`, which lands
    on the phone's loopback over the cable or Wi-Fi sync. A simulator's
    runner is on the Mac's own loopback.
  - The token, port, process id and log live in
    `~/Library/Caches/muster-remote-debug/` (directory 0700, state file 0600),
    one session per UDID.
  - `tree` prints one line per element and folds unnamed containers;
    `--json` and `--all` show everything.

## Alternatives

- **An in-app debug server in a variant of the MusteriOS target** with the
  same bundle id. That matches "same app id" literally, but the app can only
  draw its own windows, so the keyboard, system alerts and Metal or camera
  layers (the Remote video, the QR scanner) would be missing or black. Real
  touches from inside the app need private event APIs, and it would mean a
  second full app build, Rust core included, for every check, plus debug
  code in a target that shares the release identity.
- **Keep driving Device Hub.** It needs the Mac's screen, a full-screen grant
  and coordinate mapping, and gives no element tree.
- **WebDriverAgent or Appium.** Third-party code and a WebDriver protocol much
  larger than these few routes, with the same XCUITest base underneath.
- **Listening on all interfaces** so other machines on the LAN reach the phone
  directly. That would send screenshots and a bearer token over plain HTTP on
  Wi-Fi. Loopback with usbmuxd keeps access to Macs paired with the phone;
  other machines run the client on that Mac over SSH.

## Consequences

- Agents get screenshots that include the keyboard and system alerts, an
  element tree, and real touches and typing (Chinese included) from a shell,
  on the build the user actually runs.
- Starting takes about a minute (xcodebuild installs and launches the runner).
  The phone must be connected and unlocked at that moment, Developer Mode
  stays on, and a passcode lock still stops everything. Auto-Lock should be
  Never on a test phone.
- The runner keeps an `xcodebuild` process on the Mac the phone is attached
  to until `stop`.
- Anyone on that Mac who can read the state file can drive the phone while the
  runner is up, as with Device Hub. `stop` ends it and removes the token.
- Coordinates are points in the interface orientation; landscape and iPad
  multitasking are not separately checked.

## Verification

- **Source and tests.** `python3 -m unittest scripts/tests/test_ios_remote_debug.py`
  passes 9 tests. They cover:
  - usbmuxd framing, choosing the device and port byte order, against a fake
    usbmuxd that then acts as the runner;
  - the bearer header and request bodies for every command;
  - runner errors and a closed port;
  - the folded tree outline and the 0600/0700 state files.
- **Builds (m4mini, Xcode 27.2).** `build-for-testing` succeeds for
  `generic/platform=iOS Simulator` and for `generic/platform=iOS`.
  - The device runner is signed "Apple Development" with "iOS Team
    Provisioning Profile: *".
  - Its `.xctestrun` has `UseUITargetAppProvidedByTests` and no target app, so
    nothing else is installed.
- **Simulator runtime (iPhone 18 Pro, iOS 27.0, on m4mini).** Driving
  Settings (`--app com.apple.Preferences`):
  - `start` answered after about 60 s;
  - `status`, PNG and JPEG screenshots and `tree` all worked;
  - tap by label went to General, a tap at a point hit Back, tap by
    identifier and by type found their elements, and a swipe scrolled;
  - typing "remote 调试" into the focused search field showed in the field
    and the screenshot;
  - `press home` and `tree --app springboard` listed home-screen icons;
    `app activate`, `launch` and `terminate` worked;
  - a missing element answered 404;
  - `stop` ended the run with `testServe` passed and no xcodebuild left.
- **Physical iPhone: pending.** The phone was unavailable to usbmuxd and
  devicectl during this work. Still to check on it:
  - usbmuxd reaching the loopback listener;
  - screenshots, taps and typing in the installed Muster build;
  - that the app keeps its pairing and data.
