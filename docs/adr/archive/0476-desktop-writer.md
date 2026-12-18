# ADR 0476: Send through the existing desktop thread owner

- Date: 2026-12-12
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted, paired idle-send acceptance verified; "never resume or
  unsubscribe" and desktop-owned approvals are amended by
  [ADR 0517](0517-answer-codex-desktop-approvals-over-ipc.md) for approvals)
- Domain: desktop-send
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
remaining desktop prerequisites in [the integration notes](../../DESKTOP_WRITERS.md).

### Evidence from the pilot

The agent library reported 906 passes and four ignored cases. The launcher
regression, paired workspace preview, layer, public content and localization
checks passed. A synthetic model with two clients on the bundled app-server
verified that the original client observes completion after sender disconnect.
The isolated running-turn experiment returned the expected steer ID.

A signed macOS pilot at source revision 4106d31f was installed and confirmed
from a paired viewer. ChatGPT 26.1209.22210 created two dedicated Code
threads. Its project picker initially rejected navigation before dispatch.
Opening the registered project's new-chat link separately for each thread
allowed both creations. With the second thread selected, a paired Mac sent
to the first. An installed iPhone 1.7.1 (215) then opened that exact first
ID, showed the paired reply, sent one different marker and displayed the
exact model reply. Both operations received app-server turn/start and
ledger confirmations. Each marker appeared once as input and once as an
assistant response, with no match on the second thread. Both original
threads remained loaded and writable.

This covers two idle writes on an unlocked host. Running-turn steering,
locked-host operations and approval handoff were not tested on hardware.
The launcher is opt-in for a single launch. No public release or phone
application replacement was performed. Claude findings remain read-only.
