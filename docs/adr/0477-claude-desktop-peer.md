# ADR 0477: Continue a live Claude Desktop Code session from a paired viewer

- Date: 2026-12-13
- Status: Accepted
- Related: [0476](0476-desktop-writer.md), [0099](0099-local-claude-identity-and-permission-cards.md), 0061, 0150

## Context

The owner needs a non-AX route into the same local Claude Desktop Code
conversation, including when another conversation is visible. The live
worker advertises a per-process messaging endpoint. Registration alone
is insufficient authority to write.

## Decision

Use a narrowly scoped, explicitly identified Muster peer on the owning Mac.
The [community protocol description](https://github.com/mikekelly/cc-peer/blob/main/docs/PROTOCOL.md)
is an interoperability reference. Verify the installed version with a
dedicated conversation. Keep the existing desktop grant, live operation
guard, per-provider queue and idempotency ledger. In Shared Rust bind the
exact local session, unique desktop mapping, private local endpoint,
process launch and verified Claude signer. Use only the local peer role.
Honor provider review and refusal. Never claim a child or privileged
identity, export local capabilities to viewers, or change Claude settings.

One submission requires evidence tied to the original operation. Treat
socket writes and acceptance into a queue separately from delivery. Once
a message may have reached the worker, never replay it via AX or a new
process. Leave desktop approvals and questions on their existing route.

## Alternatives

Remote Control requires a different client. Resuming a transcript with
another CLI creates competing ownership. Driving the visible composer
requires navigation and cannot provide this independent transport.

## Consequences

The protocol is unofficial and may change. Support depends on an active
local Code worker and the provider's inbound policy. Closed conversations,
ordinary Chat, Cowork, cloud and SSH sessions have no new writer.

## Verification

Test exact identity, stale launches and receipts, cancellation, refusal,
duplicate operations, and mismatched conversations. Confirm a real reply
on the original desktop conversation with a separate paired viewer and
verify no delivery to another dedicated session. Report build, signing,
installation, CI and phone verification separately.
