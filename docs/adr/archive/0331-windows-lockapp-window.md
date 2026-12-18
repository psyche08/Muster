# ADR 0331. Bind locked Windows capture to the foreground LockApp window

- Date: 2026-11-27
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Proposed)
- Domain: remote-desktop
- Related: [0306](0306-physical-lock-screen-remote.md), [0325](0325-ordinary-console-stream-worker.md), [0326](0326-select-console-by-session.md)

## Context

The physical console can report a locked session while the account's ordinary input desktop displays the Windows LockApp clock. An ordinary interactive probe received a Windows Graphics Capture frame from that window. Local OCR matched the clock after the monitor woke.

## Decision

Let the account worker select the foreground operating-system LockApp on its ordinary desktop as a distinct capture target. Pin the process and window for the lease. Acquire a window capture item and end the lease on a change of surface. Keep full desktop capture for the unlocked surface. Negotiate view-only access for a LockApp window until input can be delivered to its intended target.

## Alternatives

Removing the workstation lock check from monitor capture could expose a different surface. A session identifier or a running LogonUI process alone cannot identify the visible window.

## Consequences

Select the DXGI adapter attached to the window's monitor. Probing whole-monitor duplication during enumeration or encoder setup would add an unrelated prerequisite to window capture.

The lock window may disappear when Windows presents sign-in. Ending that lease prevents an old viewer from following a window handle into an unrelated application. The sign-in screen, pointer and keyboard require separate device acceptance.

## Verification

Verify worker selection, negotiated grants, capture source, loss of the window and transition out of lock. Verify a current clock at the paired viewer before reporting device acceptance. Check the unlocked desktop separately.

The desktop session unit suite passed on macOS, including the locked-window grant test. A limited-account Windows probe captured the current clock from the foreground LockApp window with the monitor on. The Windows host built and installed the 1.1.130 test package and resumed its enrolled identity. With the console locked and RDP disconnected, the paired Mac viewer reported a startup failure before decoding a frame. The test delivered no pointer or keyboard input. Installed unlocked-desktop regression testing remains pending.
