# ADR 0476: Send through the existing desktop thread owner

- Date: 2026-12-12
- Status: Accepted, installed acceptance pending
- Related: [0475](0475-session-continuity.md), 0409, 0469, 0061, 0468

## Context

The same person alternates between desktop and mobile. A session created in
ChatGPT Code can already have a writer. Starting a second runtime can fail,
fork work or strand the client that started the conversation.

## Decision

For an authorized macOS Codex desktop send, try the already running local
app-server. Restrict the route to a private same-user Unix socket and a
verified Codex process. On one connection read the requested thread, require
the exact desktop origin, loaded status and direct input capability. Start an
idle turn or steer only the identified running turn. Do not send answers or
approvals as text. Never start, resume, unsubscribe, change model or assign a
writer. Preserve the host access checks, Locked Use, provider queue, operation
ledger, live cancellation and one unconfirmed-write guard across routes.
A failed discovery can use existing native preparation. Once selected, a
failed submission cannot fall through to a second route.

Some desktop configurations require per-launch overrides and keep a private
stdio child despite selecting the managed daemon. Offer a separate opt-in
macOS launcher. Preserve the desktop arguments, forward its line-oriented
messages to the exact child over its private Unix WebSocket and shut down
only that child at EOF. Give this socket priority over the managed daemon.
Do not introduce a TCP listener or change other launches.

The desktop must itself use that shared service. Do not restart a desktop or
change its launch configuration implicitly. Chat and Dots are separate.
For Claude, distinguish live discovery from authority to send. Document
the supported alternatives before changing the adapter.

## Alternatives

A separate CLI with the same history directory cannot enter the existing
writer. A local transcript, a process name and an open port do not establish
a live destination. Forwarding desktop credentials or taking control of a
private connection would cross the provider's trust boundary.

## Consequences

No additional device grants, network listener, credential storage or iOS protocol
changes. Clients with a private stdio server keep the existing native adapter.
A disconnected submitter may need to reconcile a receipt. The desktop
remains responsible for its own prompts and pending approvals.

## Verification

Test two clients on a local fixture with a synthetic model, owner retention,
wrong identity, active flags, stale turns, cancellation and lost receipts.
Check installed peers and phone separately. Record Claude discovery and
remaining desktop prerequisites in [the integration notes](../DESKTOP_WRITERS.md).
