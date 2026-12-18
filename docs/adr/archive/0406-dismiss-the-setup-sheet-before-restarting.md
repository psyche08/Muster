# ADR 0406: Dismiss the setup sheet before restarting the Mac app

- Date: 2026-12-08
- Status: Superseded by [ADR 0018](../0018-mac-app.md) on 2026-12-18 (was: Accepted; source tests recorded, signed installed acceptance pending)
- Domain: apple-app
- Related: [0227](0227-system-launchagent-startup-gate-and-full-restart.md) (full-restart scope and relauncher, extended), [0405](0405-macos-launchagent-local-install-and-autostart.md) (startup before the main page), [0125](0125-screen-recording-is-the-bundles-and-only-a-restart-takes-it.md)

## Context

The setup sheet's "重启 Muster" runs while the sheet is presented. The
restart effect started the detached relauncher and then called
`NSApplication.shared.terminate(nil)` from inside the sheet's action. AppKit
can defer that termination while its modal session is active, so the old
process stayed alive. The relauncher then waited its full timeout for the old
PID and exited without opening a new app: no new process appeared and no
reopen request reached `musterd`. A second click could start another
relauncher because nothing recorded that a restart was in flight.

The full-restart scope itself is correct (ADR 0227): every Muster process of
the user, then `musterd`, then one new app. Only the exit path and the
relauncher's reaction to an app that does not exit need to change.

## Decision

- Dismiss the setup sheet through `core.desktopSetup(.dismiss)` and call
  `abortModal()` before `terminate(nil)`, so the request is not made inside a
  modal session that can hold it.
- Wait 150 ms for the dismissal, then terminate. If AppKit still has not
  exited two seconds after `terminate`, exit the process directly; the
  relauncher therefore never waits for the old timeout.
- In the relauncher, give this exact app PID ten seconds to exit, then
  `SIGTERM`, wait two seconds, and `SIGKILL` before restarting the daemon.
  The PID is only signalled while it still runs `Muster`, so a reused PID is
  never touched. The existing per-process stop, ten-second `SIGTERM` budget
  and `SIGKILL` remain unchanged.
- An update that ends with the app's exit (`finishDesktopUpdate` with
  `exit`) leaves through the same `quit()`. The updater waits for that exit
  just as the relauncher does, so a presented sheet cannot hold it either.
  PR #403 proposed this path together with the restart; PR #405 carried only
  the restart, and the update exit followed on 2026-12-08.
- A main-actor `relaunching` flag rejects a second restart while the first
  relauncher is starting. A failed `Process.run()` clears the flag.
- The relauncher appends its stages to
  `~/Library/Logs/Muster/relaunch.log`, so a failure is visible without
  guessing from the absence of a process. `MUSTER_RELAUNCH_LOG`,
  `MUSTER_APP_TICKS` and the existing tool overrides make the script
  testable without touching the real log or waiting ten seconds.

## Alternatives

- **Restart only `musterd`.** ADR 0125 shows a new daemon process refreshes
  the Screen Recording grant, so the GUI need not exit. Rejected because the
  button and its copy restart the app and the service, and the app-update
  exit path would remain inconsistent.
- **Keep the 60-second wait and add only a re-entry flag.** This prevents
  duplicate relaunchers but leaves the observed symptom: the old app does
  not exit, so no new app opens.
- **Skip `open -n` and let the daemon hand the launch to an existing app.**
  ADR 0185 can do that, but it depends on the daemon being ready and on the
  old app being gone. Force-exit plus one `open -n` is deterministic.
- **Copy the restart relauncher wholesale from the source branch.** That
  branch predates the current multi-process stop list and would remove the
  name-checked targets and spared command-line process.

## Consequences

- A restart can force-quit an app that ignored `terminate` for two seconds,
  and force-terminate it ten seconds later if it still runs. Unsaved
  in-memory view state can be lost; drafts and persisted data are unaffected.
- Remote connections drop while `musterd` restarts, as before.
- `relaunch.log` is a new diagnostic file under the existing Muster log
  directory; it is not uploaded anywhere.
- The single-flight flag is process-local. Two app instances that both offer
  the button can still race; the supported path assumes one foreground app.

## Verification

- Source: the macOS Swift tests cover the unchanged target selection, the
  relauncher's normal path, and a new case where an app that ignores
  `SIGTERM` is `SIGKILL`ed and the relauncher still opens one new app.
- Pending: the same click on a signed installed build, a rapid second click
  reporting "Muster 正在重启，请稍候。", and the signed install/update path.
