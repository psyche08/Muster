# ADR 0356: Present one actionable row for a bound Claude SDK transcript

- Date: 2026-12-02
- Status: Accepted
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

Test exact bindings, independent rows, filtered counterparts and search. On two real reviews and an independent session, compare the macOS list with the journal bindings and read history through the original addresses.
