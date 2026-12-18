# ADR 0351: A covered Locked Use lease skips foreground window admission

- Date: 2026-11-30
- Status: Superseded by [ADR 0004](../0004-locked-use.md) on 2026-12-18 (was: Proposed)
- Domain: locked-use
- Related: Narrows the foreground admission rule of [0298](0298-desktop-task-execution.md) for work under a Locked Use lease.

## Context

ADR 0298 admits work at a foreground window only after the focused window belongs to the provider and has been free of physical input. The provider queue and session selection both ask the system for the focused window and refuse with `The foreground window is unavailable` when it is not the provider's.

Under a Locked Use lease the Mac was locked a moment earlier and the display cover is in front. When the provider was the frontmost application before the lock, the workspace still reports it as frontmost, but the focused window is not its window. Every send from a phone to such a Mac was refused in the provider queue about 280 ms after the unlock, before anything was written. On one host this refused ten sends over two days, while a send to the same session succeeded when another application had been frontmost.

## Decision

Do not apply foreground window admission to an operation that runs inside the admitted, covered worker of a Locked Use lease. The provider queue and session selection read the covered binding and skip the quiet foreground window in that case. The lease keeps its own protection: the global input watchdog, revocation, the display cover and the relock.

Work outside a lease is unchanged.

## Alternatives

Waiting and retrying for the provider's window to take focus keeps the rule but depends on the focus returning to the provider while the cover is up, which was not observed. Releasing the cover first would expose the unlocked desktop.

## Consequences

Under a lease, protection against physical input rests on the lease guards alone. A covered operation no longer fails because of which application was frontmost before the lock.

## Verification

The daemon and platform library suites pass.

On 2026-12-01 the operator reported completing the phone-to-Mac scenario with ChatGPT frontmost immediately before locking and Codex as the destination. At 14:43:46 UTC the target daemon verified the operation signature. It admitted the operation under the covered lease and logged `native preparation ready` at 14:43:48 UTC (947 ms). The Codex provider receipt and the applied send were recorded at 14:43:49 UTC, followed by relocking under cover. The operation produced no `The foreground window is unavailable` refusal. The phone display and pre-lock foreground app were outside the daemon trace.
