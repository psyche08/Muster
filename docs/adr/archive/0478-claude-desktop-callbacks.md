# ADR 0478: Answer live Claude Desktop permission callbacks from a paired viewer

- Date: 2026-12-13
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted)
- Domain: desktop-send
- Related: [0477](0477-claude-desktop-peer.md), [0099](0099-local-claude-identity-and-permission-cards.md), 0165, 0201, 0461

## Context

A peer prompt can continue a conversation. It cannot answer the specific
tool request a Claude Desktop Code worker has paused for. Reading buttons
through Accessibility also depends on a desktop surface being available.

## Decision

Add an opt-in command hook for the documented [Claude Code callbacks](https://code.claude.com/docs/en/hooks).
Route a live PermissionRequest to the existing Agent watch and response
protocol. Support structured AskUserQuestion answers and one-time
permission decisions. Keep the existing owner switch, session grant,
Locked Use, queue, cancellation and operation ledger. Never install a
global hook automatically, grant standing access or modify tool arguments
on ordinary approvals.

Bind each callback to a live, signed Desktop Code worker and the local
user. Verify the signed local endpoints on a private Unix connection,
the unique original session and the transcript identity. PermissionRequest
may omit the tool-use ID. Give each waiting callback a fresh, single-use
identity independent of its labels or arguments. Recheck before returning
the decision on that same connection. Neither a stale UI nor a transcript
can manufacture the callback. On disconnect or timeout return no decision.
Do not retry an uncertain response through Accessibility.

## Alternatives

Another peer message is conversational text. A resumed CLI has a different
request lifecycle. A global auto-approval rule would remove user consent.

## Consequences

The host needs the hook in the selected scope and a worker that loads it.
The bridge can confirm handing off an explicit response to the callback.
Tool execution and provider acceptance need separate evidence. Other
sessions and unsupported prompts retain their existing path.

## Verification

Exercise one-shot decisions, stale and cross-session responses, typed and
multi-page answers, unsupported tools, disconnects and duplicate operations.
Use only isolated test conversations for provider tests. Distinguish the
signed host, actual hook delivery, phone input and provider outcomes.

### Local evidence

The library suite passed 921 tests with four ignored. Nine callback tests
exercise synthetic desktop identities with real Unix socket pairs,
including concurrent submissions, cancellation, changed workers,
incorrect paths, unanswered delivery, timeout and disconnection.
The daemon's worktree preview RPC test passed. Three isolated settings
tests cover opt-in, repeated changes, unrelated rules, malformed files
and rollback. Public content, translation and layer checks passed.

These results do not establish that a particular Claude Desktop release
invokes the hook. Physical acceptance requires selecting a settings scope
on the host, observing a real permission prompt and a structured question,
and confirming the provider outcomes independently of callback delivery.
