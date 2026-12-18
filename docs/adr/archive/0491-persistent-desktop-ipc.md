# ADR 0491: Keep desktop Code IPC available across launches on Mac and Windows

- Date: 2026-12-13
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted; "never resume or take ownership" is amended by
  [ADR 0515](0515-continue-a-codex-thread-while-the-app-is-closed.md) for
  a Codex thread whose app is closed and that no other process holds;
  "never resume" is amended by
  [ADR 0517](0517-answer-codex-desktop-approvals-over-ipc.md) for approvals)
- Domain: desktop-send
- Related: supersedes the single-launch restriction of [0476](0476-desktop-writer.md), [0488](0488-windows-codex-title-menu.md)

## Context

A standard desktop restart drops a one-time launcher override. Windows also
prepares a window and clipboard even when the desktop could share its writer.
Both desktop CLIs accept a private local socket for their own app-server.

## Decision

Offer explicit, reversible persistence. Preserve other overrides and running
applications. A per-user launch agent on macOS and a user environment
variable on Windows preserve the launcher choice. The ZIP updater migrates
only the old shortcut target's own relay. Package the relay with Muster. Select only the known desktop
runtime command, pass through probes and unrelated invocations, and forward
desktop traffic to that exact child. On Windows use AF_UNIX with a private
directory and check the connected peer PID and provider identity before RPC.
Keep the shared Rust writer, existing authorization, operation ledger and a
single unconfirmed-write guard across IPC and native controllers on both hosts.
Only discovery may fall back before dispatch. Never resume or take ownership.

## Alternatives

Another daemon with the same history cannot establish a loaded destination.
TCP would add a listener and authentication requirements. Retrying via a
native control after submission could duplicate a turn.

## Consequences

The user opts in and relaunches when idle. Only loaded desktop Code threads
qualify. An incompatible app can still require native controls. The native fallback still matches localized UI labels verbatim (ADR 0412).
Keep Chat, Dots, CLI sessions, approvals and questions on their existing routes.

## Verification

Check the two observed command shapes, pass-through cases, peer validation,
idle and running targets, failure before dispatch and ambiguous receipts.
Build for both OSes. Exercise persistence and rollback separately from paired
A/B sends on approved, idle hosts. Record any outstanding device checks.

### Local evidence

Both hosts compiled. Five writer tests passed on macOS and on Windows
hardware against simulated owners, including private-socket selection,
peer rejection, wrong or changing targets and ambiguous delivery. On both
systems two isolated starts of the real bundled CLI produced an initialized
desktop connection through the relay. The Windows peer PID ioctl returned
a populated DWORD and zero bytes reported. Require a successful call,
nonzero PID and identity checks even in that case.

The Mac launcher suite, paired workspace preview and five Windows path
migration cases passed. The tests exercise login changes in isolation.
They do not establish installed login behavior, paired desktop delivery,
phone acceptance, approval handoff or Locked Use. No release is implied.
