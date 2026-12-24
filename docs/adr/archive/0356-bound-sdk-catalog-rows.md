# ADR 0356: Present one actionable row for a bound Claude SDK transcript

- Date: 2026-12-02
- Status: Superseded by [ADR 0009](../0009-session-catalog.md) on 2026-12-18 (was: Accepted)
- Domain: session-catalog
- Related: [ADR 0354](0354-bound-claude-cli-titles.md)

## Context

Claude can record a transcript with an SDK launch marker for a session owned by the native CLI runtime. Discovery exposes two addresses for the same review.

## Decision

After filtering for visibility, group the host's SDK transcript with its visible, explicitly bound Claude CLI entry before calculating catalog counts and pages. Use the CLI entry for the row and its actions. Search can use the visible SDK transcript as a document for the CLI result. Preserve the original addresses for direct reads, delivery and resume.

## Alternatives

Title, directory and timestamps are shared by independent sessions. Removing a source record would break existing references and history access.

## Consequences

Independent transcripts and entries without a visible counterpart remain available. Explicit provider queries retain their own scope.

## Verification

Catalog, search and all ten native CLI integration tests passed. One separate polling regression timed out in the broad catalog run and passed when repeated individually.

For two production reviews, the journal supplied two distinct provider transcript IDs. Before installation each review had a visible SDK row and a CLI row. After installation the macOS app on the host and the macOS app on a paired viewer each displayed one correctly titled Muster CLI row per review. The CLI IDs and directories matched the baseline. All four original addresses returned history. An independent SDK session remained visible in both apps. Two further SDK transcripts with the same title and directory and no CLI binding retained their distinct catalog IDs. The acceptance check read the existing sessions without sending messages or resuming a live task.
