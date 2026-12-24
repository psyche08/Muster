# ADR 0475: Continue a session on its owning host

- Date: 2026-12-12
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted, installed acceptance pending)
- Domain: desktop-send
- Related: ADR 0410 (narrows automatic replacement), 0415, 0467, 0469, 0347

## Context

A viewer can disconnect while a turn runs or a question awaits an answer.
Each native CLI session already has one daemon-owned child. A second server
can read a saved thread yet fail to resume it because the first server still
owns it. A generic conflict used to look like missing history. Pagination can
also hide a waiting conversation from a newly connected viewer.

## Decision

Shared Rust routes viewers through the original host, provider and session.
Use its existing authorized journal, live updates and operation ledger.
Never start another child on view, move credentials, infer that a thread is
free from a local loaded list, or commandeer a desktop application. Keep
desktop, Dots and independent CLI identities separate. Permit a replacement
thread only for a provider-confirmed missing rollout of this exact ID with no
conversation evidence. Retain IDs on all other errors. Bind each reply to a
live generation, request and revision. A terminal request cannot be reopened
by delayed delivery. A read or reconnect must never replay a write.

Expose pending and running work across reachable hosts in the Rust catalog
before ordinary groups. Keep Dots, search, family and paging semantics.
Use the authenticated target for navigation and recheck access at operation
time. Resolve uncertain delivery by querying the original operation. Retain
local drafts on failure. Back off redundant retries without disabling
discovery, catch-up or foreground and presence wakeups.

### Explicit text and reading handoff

Offer a deliberate pair of save and receive actions for native CLI chats
on equipped hosts. Transfer only the editor text and the last record of
the current reading page over the authenticated agent service. The execution
host keeps one volatile, short-lived item per session, bound to the network,
the identities and signed membership revisions of both administrators.
Only the addressed other administrator can take it, with current agent
control access. Reject a third party, mismatched provider, side chat, changed
membership, or ambiguous administrator pair. Never persist remote drafts on
the server, replace a nonempty destination editor or submit imported text.
The sender retains the original. Restore the matching record, fetching up
to eight earlier pages on demand.
Tell the reader if its page is missing. Screen pixel offsets,
attachments and credentials are outside this transfer.

Query Dots only where the host advertises that catalog. Identify the
provider through the existing ChatGPT profile. An unsupported host should
receive no background Dots list requests.

## Alternatives

Taking over on every switch can interrupt a live writer. A second server
with access to the same files cannot subscribe to that writer. A title or a
cached listing is insufficient proof of routing or access. Silent sharing of
unsent text with every session reader would disclose drafts to other users.

## Consequences

New viewers depend on the execution host staying available. Existing desktop
conversations continue through their desktop adapter. Installing a new
viewer alone cannot upgrade an older host's handling of resume conflicts.
No new device grants or automatic host migration are introduced.

## Verification

Exercise competing viewers, repeated request IDs, races and stale answers,
known and unknown resume failures, catalog pages, offline recovery, and
receipt reconciliation. Run the paired Agent harness for the installed
baseline separately. Require a dedicated Mac to phone to Mac exercise with
30 handoffs, a single turn and reply per request, including disconnects and
simultaneous replies, before claiming installed acceptance. Track builds,
signing, installation, provider evidence and physical acceptance separately.

### Local evidence

- The native protocol fixture exercised 30 viewer changes during one
  question and two competing replies. It counted one thread start, one
  turn start and one answer. Separate daemon RPC connections exercised
  30 watch changes, restoration of the pending question, a late reply,
  one-use draft pickup and denial to an ordinary member.
- The agent, application core, protocol and daemon suites ran locally.
  One paired roster convergence check timed out under load. It passed
  three isolated reruns and the full serial pairing target. Root cause of
  the initial timeout is unconfirmed. The focused follow-up suites passed.
- Workspace type checking, host Rust FFI, macOS and iOS simulator UI
  compilation and the three Apple composer tests passed.
- The installed 1.7.2 baseline used a dedicated CLI fixture. The second
  viewer verified the same host, workspace and provider reply. Thirty
  alternating reads from two desktop viewers saw one user marker and one
  matching answer each. Those were reads of a completed turn.
- A signed installation of this revision, physical phone switching,
  desktop-writer integration and distribution remain unverified.
