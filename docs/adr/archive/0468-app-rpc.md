# ADR 0468: Application RPC for Orca and DeepSeek Harness

- Date: 2026-12-12
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted, device acceptance pending)
- Domain: orca
- Related: ADR 0340, 0382, 0462. Supersedes the file-based catalog, history
  and live-state choices for these desktop sessions.

## Context

Directly following the applications' private stores can yield a different
session or revision from the one accepting a command. Desktop sessions in
1.8.0 need one owner for reads and actions.

## Decision

Use the existing verified process links. Publish the application's RPC list
into Shared Rust, bind history pages to the serving launch and session,
and invalidate removed sessions. Never fall back to local logs on failure.
Keep native Codex and Claude Code terminal providers separate. Their existing
cross-reference from provider identity to terminal pane (ADR 0446) is
outside the chat catalog. The live list, pane validation and prompts use
Orca RPC. Keep the owner's Orca switch, peer
verification, request guards, queue revision checks and unknown outcomes.
Use the DSH plugin's sessionQuery in the existing desktop runtime, with
versioned, epoch-bound capabilities. Reading must never prompt or resume.

## Alternatives

A second stdio runtime owns different sessions. Reading the databases when
a link is absent would give stale authority and make compatibility depend
on the provider's private schema.

## Consequences

Muster retains only a content-free reservation per Orca send in its own
state directory. A reservation prevents another write. Confirmation still
requires a response from Orca. A previous build's unconfirmed operation
without a matching reservation remains unknown.

The app must be running. DSH needs the updated plugin. Orca exposes the
sessions offered by its runtime. The old file readers support isolated
compatibility fixtures only. Unavailable evidence cannot confirm delivery.

## Verification

Test catalog replacement, session isolation, paging, revisions, offline
behavior and operation bindings with synthetic hosts. Run the Rust service
tests and the plugin tests. Check installed versions separately. Live sends,
approvals and interruption require dedicated QA sessions.
