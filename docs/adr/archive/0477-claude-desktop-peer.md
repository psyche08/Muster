# ADR 0477: Continue a live Claude Desktop Code session from a paired viewer

- Date: 2026-12-13
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted)
- Domain: desktop-send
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

## Evidence on 2026-12-13

- The agent library suite passed 912 tests with four ignored. Six new
  cases cover peer origin and framing, wrong and stale processes, idle
  admission, private file handling, viewer projection and late receipts.
  The daemon worktree preview RPC test and repository checks passed.
- A signed macOS host from `9eb8a23c` was installed and verified over
  a paired connection. Desktop 19.9903.1 ran a 2.1.345 Code worker.
  Two new local Code conversations were created in a registered project.
  The target worker's PID, launch time and session ID stayed the same
  across the host update and the subsequent handoffs.
- A paired Mac sent to A after B had been created. The paired idle-send
  harness saw the original operation receipt, one prompt and one exact
  reply. Submitting that same applied request with its original operation
  ID returned the existing result. Conversation B received no marker.
- A physical iPhone running the existing 1.7.2 (218) viewer opened A by
  ID, saw the Mac turn, sent once and displayed the expected reply.
  Both turns remained after leaving and reopening A. A follow-up from
  the Mac asked for the previous synthetic token without supplying its
  value. The response matched and also appeared on the phone.
- For all three installed sends, A's original local transcript recorded
  one verified Muster peer input from the host daemon and one exact
  assistant reply per request. No marker appeared in B. No desktop
  restart, second CLI or permission change was needed for the handoff.

The native creation path still uses Accessibility. This exercise did
not revoke Accessibility globally, measure foreground selection, or
exercise locked use, approvals, active turns or other Claude editions.
The tested build was an installed pilot. No release was published.
Repository Actions were disabled and no CI result was returned.
