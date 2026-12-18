# ADR 0496: Check desktop IPC on launch and explain native fallback

- Date: 2026-12-14
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted)
- Domain: desktop-send
- Related: [0476](0476-desktop-writer.md), [0491](0491-persistent-desktop-ipc.md), [0494](0494-desktop-send-preparation.md), [0495](0495-bundled-app-tools.md), [0412](0412-display-strings-in-english-and-chinese.md)

## Context

A desktop update can change arguments or the listener protocol. Even the
same CLI version can select several launch commands. A configured login
job does not prove that a connection works. An unloaded conversation and
a broken connection used to look the same to the sender.

## Decision

On each recognized macOS launch, before consuming any desktop input,
check the exact private child with a bounded read-only RPC handshake and
loaded-thread query. Using the current bundled executable on every start
covers in-place upgrades. Preserve ordinary stdio startup if this check
fails before handoff. Expose diagnostics in the helper status command.
Pass probes and unfamiliar commands through unchanged.

Keep send-time discovery authoritative. Only a pre-dispatch discovery miss
can select the existing native controls automatically. Report its specific
reason through localized operation text on the fresh send. Keep an AX
failure and recovery hint intact. Do not reuse a new discovery result for
an old ledger receipt. Preserve target conflicts, ownership checks, Locked
Use, signatures and uncertain delivery guards.

## Alternatives

An allowlist of versions misses feature flags. A modal question interrupts
every send. Replaying a write without its receipt can duplicate a turn.

## Consequences

Startup adds a short local probe. A healthy socket does not imply permission
to send. An old viewer may omit informational success text. Startup and
per-send diagnostics require their respective updated components.

## Verification

Exercise healthy and incompatible listeners, unloaded and mismatched
threads, ambiguous sends, pass-through and localized operation results.
Check the installed helper separately from daemon, viewer, paired sends,
actual future upgrades and OS login.
