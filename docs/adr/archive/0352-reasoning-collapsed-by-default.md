# ADR 0352: Reasoning starts collapsed in a session

- Date: 2026-11-30
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted)
- Domain: conversation-ui
- Related: Changes the default disclosure of reasoning blocks produced by the shared timeline.

## Context

The shared timeline marked every reasoning block as expanded by default, at the top level of a session and inside a Working group. A long session opened with all recorded reasoning unfolded, which pushes the answers apart.

## Decision

A reasoning block is collapsed by default. The shared core sets `default_expanded` to false for it in both places; every shell already takes its initial disclosure from that field. A reader's own choice to expand a block is kept as before. Tool activity and Working groups keep their defaults.

## Alternatives

A per-shell override would let the platforms drift. A user setting adds a control nobody asked for.

## Consequences

Reasoning is one click away rather than visible while it streams.

## Verification

The shared timeline tests assert the collapsed default at the top level and inside a Working group.
