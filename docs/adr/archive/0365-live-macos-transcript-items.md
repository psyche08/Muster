# ADR 0365: Update live macOS transcript items in place

- Date: 2026-12-02
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted)
- Domain: conversation-ui
- Related: ADR 0037, ADR 0041, ADR 0139

## Context

A reader saw the conversation body repeatedly disappear while a CLI turn was producing output. The catalog header and composer stayed visible. After completion the source returned a populated history and the viewer displayed it consistently. The collection currently reloads surviving items on every content change.

## Decision

Keep the hosted view of a visible row attached when its identity survives a content update. Apply a structural snapshot only for changes to row membership or order. New and recycled items use the latest projection. Invalidate the affected row's measurement when its content changes.

## Alternatives

Retaining stale history across an authoritative reset could display removed content. Polling or automatically reopening the conversation would disturb the reader's position.

## Consequences

Shared Rust retains ownership of history and stable row identifiers. AppKit continues to recycle offscreen views and anchor scrolling.

## Verification

Exercise a streaming row through repeated replacements and an append, with a real collection in a window. Distinguish fixture results from observing an actively streaming provider on an installed viewer.

The macOS collection tests passed (17 tests). A window fixture kept the same visible item and hosting view during repeated text growth, append and burst insertions. The live source session had already completed when sampled on the installed viewer; its 45 records remained available. The intermittent live symptom still needs an installed streaming check.
