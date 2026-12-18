# ADR 0333. Verify Windows media socket ownership against live endpoints

- Date: 2026-11-29
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Proposed)
- Domain: remote-desktop
- Related: [0325](0325-ordinary-console-stream-worker.md), [0331](0331-windows-lockapp-window.md)

## Context

A paired viewer failed before the first frame even though the Windows media host completed its authenticated local launch. The broker reported a socket owner change. A simultaneous TCP table sample showed the pinned process listening on the RTSP port alongside a TIME_WAIT row with PID zero from a previous connection.

## Decision

Exclude TCP TIME_WAIT records from the Windows endpoint ownership check. Require a matching row owned by the pinned process and continue rejecting conflicting process owners. Apply the same rule before and after connecting. Keep the process lifetime, loopback address, port and UDP ownership checks.

## Alternatives

Waiting for the previous connection to expire would delay reconnects. Accepting any row with the expected PID could hide another process with a live endpoint.

## Consequences

Closed connections cannot grant a session access or veto a new listener. A missing listener or a conflicting live owner still ends the connection.

## Verification

Test ownerless and process-owned TIME_WAIT rows, a valid listener, a foreign live owner and a wildcard bind. Recheck the paired viewer against the installed Windows build across successive RTSP connections. Track video and input acceptance separately.

Both Windows endpoint ownership tests passed natively. A local authenticated media launch on the 1.1.130 test build confirmed the expected RTSP owner. The paired Mac viewer still failed at startup. The local check verifies the ownership rule only. The cause of the remaining viewer failure is open.
