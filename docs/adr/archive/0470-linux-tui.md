# ADR 0470: Linux server terminal dashboard

- Date: 2026-12-12
- Status: Superseded by [ADR 0015](../0015-terminals.md) on 2026-12-18 (was: Accepted)
- Domain: terminals
- Related: [ADR 0404](0404-linux-controlled-only-with-tpm.md), [runtime](../../architecture/runtime.md)

## Context

Headless Linux hosts need an interactive local view over SSH. Repeated
command line snapshots obscure link changes and make a long roster hard
to read. A privileged system daemon owns its private socket.

## Decision

Add a read-only terminal UI to the Rust CLI on Linux. With a terminal on
both input and output, a bare invocation opens the dashboard. Keep an
explicit tui command and preserve scripted commands. Use the local system
socket for the dashboard unless the operator selects a socket or state
directory. Keep the socket private. Never elevate from within the CLI.

Read typed device and network responses over the local RPC connection.
Provide a scrollable member list and a device view. Redraw on resize and
clear stale data on disconnect. Bound and sanitize all rendered data.
Report the Linux TPM label in the daemon's device response so all clients
display the correct backend. Leave pairing, policy and signing in the
existing daemon. A server has
no admin actions or remote targets here. The dashboard works independently
of whether the daemon offers shells to peers.

## Alternatives

A polling shell script would parse human-readable output. A web UI would
require another listener and an independent access boundary.

## Consequences

The dashboard requires an interactive terminal and access to the socket.
For a root-owned install, use sudo muster tui. Headless automation retains
the explicit CLI commands. A TPM and administrator approval are still
required for enrollment.

## Verification

Check argument handling, control character filtering, column widths,
selection and empty states. Exercise startup and exit in a Linux PTY,
including resize and restoration. Check hardware key, server role, daemon
restart, network reachability and live roster separately from builds.
