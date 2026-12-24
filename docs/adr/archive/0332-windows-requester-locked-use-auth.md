# ADR 0332. Make local confirmation optional for Windows Locked Use requests

- Date: 2026-11-28
- Status: Superseded by [ADR 0004](../0004-locked-use.md) on 2026-12-18 (was: Accepted for implementation)
- Domain: locked-use
- Related: [ADR 0200](0200-optional-requester-locked-use-auth.md), [ADR 0120](0120-locked-control-without-a-per-operation-signature.md), [architecture §3.4](../../architecture/identity-and-trust.md)

## Context

Windows asks for permission to use its TPM Presence key on each new Locked
Use challenge. A requesting Mac already lets its user choose this behavior.

## Decision

Extend ADR 0200 to the socket-backed Windows desktop. Shared Rust loads the
same requester-local preference at startup and requires confirmation if it
cannot inspect the preference. A missing marker defaults to off, including
on upgrade. Settings → This device displays the projected value and sends
the existing intent when the user toggles it.

## Alternatives

Suppressing the Windows signing dialog in the platform adapter would also
affect operations that require a Presence signature.

## Consequences

Someone using an unlocked, authorized Windows client can request a new
Locked Use lease within the grants enforced by the target. Enabling the
setting requires local confirmation for subsequent leases and persists
across restarts. Older targets that require a signature may need opt-in.
Administrative requests continue to use their own Presence flow.

## Verification

Run the shared reducer and preference tests for default dispatch, opt-in,
persistence, cancellation, storage failure and administrative Presence.
The Windows reducer and preference tests passed with a synthetic device
identity. The Windows Release build and WinForms suite passed, including the
default and enabled checkbox projections. The full local Rust run encountered
device identity lock conflicts in embedded-daemon fixtures. Signing, release,
installation and a real TPM exchange with a locked Mac remain unverified.
