# ADR 0364: Bound interactive Windows presence requests

- Date: 2026-12-02
- Status: Superseded by [ADR 0003](../0003-identity-and-access.md) on 2026-12-18 (was: Accepted)
- Domain: identity-access
- Related: Windows TPM presence, shared operation challenges

## Context

The Windows provider's generic key-use prompt can appear without explaining which operation the user is authorizing. An unattended prompt can outlive the operation.

## Decision

Show an owned, top-right prompt with the operation reason before opening the Windows provider. Require an explicit Continue and expire unanswered requests. Bound the provider interaction in a dedicated, time-limited process. Keep key creation and signing in the Microsoft Platform Crypto Provider. Send a public candidate or signature back only for the matching, unexpired request. Shared Rust still verifies operation authorization.

## Alternatives

A timer around a background signing task would leave the native prompt and signing call outstanding. Lowering key protection would defeat the presence requirement.

## Consequences

The native Windows dialog alone handles the key credential. Cancel, expiry and overlapping requests do not grant access. Key registration remains an explicit action.

## Verification

Check the Windows build and cancellation paths separately from physical TPM enrollment and user confirmation.

The Windows application and WindowsAgentCatalog fixture cross-built with .NET 10 without warnings or errors. The fixture covers an unattended dialog, the default cancel action, the operation reason and explicit choices. Windows execution and a physical TPM prompt (including provider cancellation and late approval) remain pending.
