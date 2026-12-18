# ADR 0353: Require peer confirmation for a remote-only macOS replacement

- Date: 2026-12-01
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Accepted for this operator-assisted installation)
- Domain: updates-distribution
- Related: [ADR 0227](0227-system-launchagent-startup-gate-and-full-restart.md)

## Context

Replacing the app stops the daemon that carries the operator's connection.
A bootstrap result cannot tell the operator whether that connection recovered.

## Decision

Before stopping the installed release, verify both bundles and compare the
system LaunchAgent byte for byte with the resource in each bundle. Keep a
verified copy of the installed app on the same volume. Run the installer under
a temporary launchd job on the target so that closing SSH cannot interrupt
supervision. Start a 60-second deadline when the replacement begins.

Require a new daemon PID, the intended executable, a running app, local
virtual networking and a fresh device-info reply to another member. Only
accept a peer acknowledgement for this installation. If the deadline expires
or the installer fails, stop the replacement, restore the previous app at its
original path and restart its services.

## Alternatives

A retry loop handles transient launchd errors but cannot detect a daemon
that starts without restoring connectivity. Rollback over SSH depends on the
same network path the installer is replacing.

## Consequences

The target needs space for both bundles and a logged-in GUI launch domain.
A missing acknowledgement triggers rollback even if the daemon is healthy.
This procedure applies to a supervised installation using an existing signed
artifact. The normal app update path is unchanged.

## Verification

- The supervisor fixture covered a confirmed replacement, an unconfirmed
  deadline and an installer error. A second check covered a transient local
  RPC failure and timeout followed by readiness.
- On the target, both bundle resources matched the system LaunchAgent with
  `cmp`. The signed candidate matched the source bundle's CDHash.
- The first install exposed a startup race. The first local info probe
  returned nonzero while the new daemon was starting. The supervisor
  restored the previous signed bundle (baseline `1bc5fdc9`); its GUI
  and daemon started and a separate member queried it over the virtual
  network. The physical rollback followed the probe failure. The 60-second
  timeout path was exercised in the fixture.
- After making transient local probes retry within the deadline, the
  second install succeeded. The target ran its GUI and new LaunchAgent PID.
  The installed app and daemon passed strict signature verification. The
  daemon carried the same `542d38d8` baseline and dirty marker as another
  installed copy. One member received a fresh reply at two seconds of
  daemon uptime, another at 25 seconds. No new build or notarization was run.
