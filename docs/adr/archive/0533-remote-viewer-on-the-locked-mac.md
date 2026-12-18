# ADR 0533: A Remote viewer types on the Mac lock screen and reconnects after the standing unlock

- Date: 2026-12-18
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted; source and tests verified, physical Remote acceptance pending)
- Domain: remote-desktop
- Related: [0287](0287-desktop-service-authorization.md),
  [0294](0294-desktop-host-idle-and-viewer-window.md),
  [0346](0346-desktop-control-includes-the-keyboard.md) (keyboard on a locked
  start superseded here), [0511](0511-standing-unlock-under-the-locked-use-cover.md),
  [0524](0524-locked-control-and-standing-unlock-start-on.md),
  [0529](0529-windows-viewer-udp-ports.md)

## Context

A Windows viewer controlling a Mac host reported two faults:

1. The viewer showed the Mac lock screen but could not type on it.
2. After the session ended, every reconnect failed with "host could not
   start capture" until the Mac woke up again by itself.

The host log of the failing day shows one chain of events:

- A session was admitted with `opened locked=false` while the console was
  unlocked under the Locked Use cover of the standing unlock (ADR 0511).
  Admission checked only the privacy cover, not Locked Use, so the viewer
  was offered the desktop the cover hides. Its input tripped the Locked Use
  watchdog ("local input changed"), which relocked and ended the session.
- The next session opened locked and was negotiated mouse only: the host
  withheld the keyboard for any session opened on the lock screen (ADR 0346),
  and the capture engine dropped keys on the login surface.
- The standing unlock then started while the viewer was still connected: its
  delay counted only lock state and local HID idle time. The surface treated
  that unlock as the viewer's own, the cover hid the screen, and the watchdog
  relocked and ended the session.
- Seconds later every display slept. Eight reconnects reached the daemon and
  each spawned a fresh capture engine, but none reached ScreenCaptureKit: the
  engine probes its encoders only when at least one display is active, and
  `CGGetActiveDisplayList` lists no sleeping display. Its launch request
  answered 503, the viewer read "capture unavailable", and the daemon logged
  no reason: the engine's stderr was discarded, the reply was sent before
  any log, and the viewer stopped the stream as soon as it read the reply.
- When the standing unlock woke the displays, it unlocked the console under
  the cover again, and the cycle repeated.

## Decision

All decisions live in Shared Rust (`musterd::desktop_session::host`,
`locked_use`, `standing_unlock`); the capture engine only enforces the
negotiated grant per surface.

**The Locked Use cover is a cover for Remote.** The host reads the console as
one of `Covered` (privacy cover, any Locked Use lease other than the standing
unlock, or a session not on the console), `Standing` (this Mac's own standing
unlock holds the console unlocked under the cover) or `Session { locked }`.
A viewer never sees a desktop unlocked under any cover.

**A viewer admitted onto the standing unlock ends it.** Admission sends
`Owner::end_standing`. The standing lease refuses new operations, lets the
ones in flight finish, then ends through its ordinary path: confirmed relock,
then cover release. The viewer's handshake proceeds, but media starts only
once the relocked console has been seen, within 40 seconds (inside the
viewer's 50-second wait for the host reply). A console seen unlocked before
that relock, the standing unlock seen again after it, a deadline miss or any
other cover ends the session. The session then shows the real lock screen,
exactly as for a viewer admitted onto a locked Mac.

**No standing unlock while a Remote viewer is engaged.** `Occupancy` counts
admitted viewers from admission until their stream ends, besides the existing
occupant. The standing-unlock loop treats an engaged console as not locked,
so its locked-and-idle delay restarts after the last viewer leaves. The
standing unlock stays on; it simply never starts under a viewer.

**Control includes the keyboard on the lock screen.** A lease with
`desktop.mouse`, whose viewer offers a keyboard, is negotiated keyboard on a
locked start too. This supersedes ADR 0346's "keyboard only for a session
opened on the unlocked console". The engine sends keys only to the presented
surface that may take them: the unlocked desktop while the console stays
unlocked, or the login surface while the console session is still locked.
Pointer events on the login surface still need the lock screen's own windows
under the pointer; keys follow the locked session's own keyboard focus. When
the console unlocks, held keys and buttons are released and key repeat stops
before the surface follows to the desktop. macOS alone authenticates what is
typed; Muster never reads, fills, logs or stores it. View-only leases, lease
revocation, peer identity checks and Secure Input are unchanged; the
Windows host keeps its own keyboard rules.

**Capture starts on an awake display, or names why not.** Before spawning
the engine the host checks `CGGetActiveDisplayList`. If every online display
sleeps it declares remote user activity (`IOPMAssertionDeclareUserActivity`,
`kIOPMUserActiveRemote`, as Locked Use does to show its lock screen) and
waits up to 5 seconds for an active display; the assertion is released at
once. No display connected, or none waking, fails with that reason. The
engine's encoder probe also wakes a display itself before refusing, as a
second line. Nothing keeps the Mac awake after the session; the engine's own
display assertion lasts only while it streams.

**Engines are reaped before the next one binds.** On macOS the engine uses
fixed ports. The desktop slot is now held until the ending session's engine
is parked or has exited (bounded at 3 seconds after the kill), a failed
launch stops and reaps the engine it spawned, and a parked unlocked engine
that a locked start cannot reuse is stopped and reaped before the fresh one
starts. Rapid connect, disconnect and reconnect therefore serialize on one
slot and never race a dying engine for its ports.

**Failures are logged before the reply.** A capture failure logs the error,
the last launch stage reached with its HTTP status, active and online display
counts, and whether the surface was the lock screen, before the
`CAPTURE_UNAVAILABLE` reply is sent.

The wire protocol is unchanged. Input mode comes from the host's reply, so
existing Windows 1.9.6 viewers get lock-screen typing without reinstalling.

## Alternatives

- Refuse Remote while any Locked Use lease is up. Rejected: once the Mac has
  been locked and idle for the standing delay, Remote would be refused
  until someone touched the Mac.
- Stream the desktop unlocked under the standing cover. Rejected: it exposes
  the desktop the cover exists to hide, and the viewer's input trips the
  watchdog anyway.
- Turn the standing unlock off, prevent display or system sleep, or restart
  `musterd` per session. Rejected by the owner, and each removes a
  protection or hides the fault.
- Let the engine alone wake the display. Kept only as a fallback: its own wake
  runs after the probe that needs the display, and the daemon must know the
  reason to report it.

## Consequences

- A paired controller can type on the Mac lock screen; macOS decides whether
  the password is right, as for local typing.
- A viewer that connects while the standing unlock holds the Mac waits a few
  seconds while the Mac relocks, then sees the lock screen. Operations
  queued for the standing lease after that moment are refused until it starts
  again.
- The standing unlock starts later: never during a Remote session, and only
  after the full locked-and-idle delay once the viewer leaves.
- Any other Locked Use lease starting during a Remote session ends that
  session, as the privacy cover always did.
- Reconnects after display sleep wake one display for capture.

## Verification

- Source and tests (this change): `musterd` unit tests cover the console
  surface (locked, unlocked, covered, standing relock, deadline, the cover
  rising after admission), viewer occupancy counting until the stream ends,
  and the standing lease ending with a relock on `end_standing`.
  `sunshine_bootstrap_test` covers which surface takes keys on each platform.
- Build, signing and installation: recorded in the pull request; the host was
  installed on one owner Mac only, with no public release.
- Physical acceptance (owner): lock-screen typing from the Windows viewer,
  reconnect after disconnect and after display sleep, a connect while the
  standing unlock holds the Mac, and the standing unlock resuming after the
  viewer leaves. Pending.
