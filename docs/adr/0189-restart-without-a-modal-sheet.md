# ADR 0189 – Restart the Mac app without depending on a modal sheet

- Date: 2026-11-12
- Status: Accepted; debug-build acceptance recorded, signed installed acceptance pending
- Related: [0125](0125-screen-recording-grant-belongs-to-the-app.md), [0164](0164-the-daemons-main-thread-serves-the-window-server.md), [0185](0185-the-daemon-hands-launch-requests-to-the-app.md), [desktop updates](../DESKTOP_UPDATES.md)

## Context

Muster 1.1.37 fixed ordinary macOS quit, but the setup sheet's "重启 Muster"
button still failed. On 2026-11-12 at 10:55 the button produced no new app
process and the current app stayed alive. `musterd.log` recorded no reopen
request, and no `muster-relaunch` process or relauncher shell remained, so the
detached relauncher either never reached `open` or was already gone. The setup
sheet was the focused window at the time.

The restart effect runs while that sheet is presented. `MusterModel` starts
the detached relauncher and then calls `NSApplication.shared.terminate(nil)`
from inside the sheet's action. AppKit's modal session can defer that
termination, leaving the old process alive; the relauncher then waits its
full 60-second timeout and exits without opening a new app. A second click
starts another relauncher because nothing records that a restart is in
flight, and a relauncher that does reach `open -n` can add an instance if the
old process has not actually exited.

## Decision

Keep the button's product contract: it restarts the app and the background
service. Change only the exit path.

- Dismiss the setup sheet and call `NSApplication.shared.abortModal()` before
  `terminate(nil)`, so the request is not made inside a modal session that
  can hold it.
- If AppKit still has not exited two seconds after `terminate`, exit the
  process directly. The relauncher therefore never waits the old 60 seconds.
- The relauncher waits ten seconds for this exact app PID, then sends
  `SIGTERM`, waits two seconds, and sends `SIGKILL` before restarting the
  daemon and opening one app.
- A main-actor `relaunching` flag rejects a second click while the first
  relauncher is starting. A failed `Process.run()` clears the flag.
- The relauncher appends its stages to
  `~/Library/Logs/Muster/relaunch.log`, so a future failure is visible
  without guessing from the absence of a process.

The daemon restart order is unchanged: stop the old daemon, start it again,
then open the app. The app still exits only after Rust's
`can_restart_desktop()` admitted the effect.

## Alternatives

- **Restart only the daemon.** ADR 0125 shows the Screen Recording grant is
  read by new processes, so a daemon restart alone would refresh it and the
  GUI need not exit. Rejected because the button and its copy say the app and
  the service restart, and the user explicitly requires the current GUI to
  exit and exactly one new GUI to appear. It would also leave the app-update
  exit path inconsistent.
- **Keep the 60-second wait and add only a re-entry flag.** This prevents
  duplicate relaunchers but leaves the observed symptom: the old app does not
  exit, so no new app opens.
- **Skip `open -n` and let the daemon hand the launch to an existing app.**
  ADR 0185 can do that, but it depends on the daemon being ready and on the
  old app being gone. The relauncher's force-exit plus `open -n` gives one
  deterministic new process.

## Consequences

- A restart can force-quit an app that ignored `terminate` for ten seconds,
  after the user has already passed the idle check. Unsaved in-memory view
  state can be lost; drafts and persisted data are unaffected.
- Remote connections drop while the daemon restarts, as before, and the
  setup sheet's permission state is re-read after the new app starts.
- `relaunch.log` is a new diagnostic file under the existing Muster log
  directory; it is not uploaded anywhere.
- The single-flight flag is process-local. Two app instances that both offer
  the button can still race; the supported path assumes one foreground app.

## Verification

- A Debug build of `MusterMac` with Xcode 26.5 completed.
- On 2026-11-12, a debug build exercised the real setup sheet. One click on
  "重启 Muster" exited pid 59046 within one second; `relaunch.log` recorded
  `wait app=59046`, `restarting daemon`, and `opening app`; the daemon came
  back `running` with `runs = 2`; and exactly one new app pid 59849 appeared.
- Still pending: the same click on a signed installed build, a rapid second
  click reporting "Muster 正在重启，请稍候。" with a single `relaunch.log`
  run, the dummy-process relauncher cases, and the signed install/update
  path.
