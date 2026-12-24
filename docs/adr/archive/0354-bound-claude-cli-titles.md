# ADR 0354: Show the bound Claude session's custom title in the CLI catalog

- Date: 2026-12-02
- Status: Superseded by [ADR 0009](../0009-session-catalog.md) on 2026-12-18 (was: Accepted)
- Domain: session-catalog
- Related: [ADR 0322](0322-native-cli-provider-identities.md) and [ADR 0341](0341-provider-registry-and-session-routes.md)

## Context

A Claude session can have an SDK transcript row and a Muster CLI row. The CLI journal records the provider session ID used for resume, but its catalog displays the CLI label and directory basename even after the provider session is renamed.

## Decision

Use the existing Claude discovery catalog as the source of custom titles. Resolve each Claude CLI row by its journaled provider session ID. Refresh the display title on existing entries as well as newly discovered ones. When that session has no custom title, use the existing CLI label and directory basename.

## Alternatives

Matching by directory or recency can assign another session's name. Reading transcripts a second time in the CLI runtime would duplicate provider discovery and rename handling.

## Consequences

Titles can follow renames without migrating the journal. The CLI ID, child resume binding, provider, and access rules keep their existing meaning. Newly created sessions can acquire a title once the provider handshake and catalog discovery have supplied it.

## Verification

The Rust regression passed with two bound sessions in one directory, an unbound row, a legacy key, a rename, removal of a custom title, and journal reload. All ten native CLI integration tests passed. Before installation, the macOS list RPC returned the fallback labels for both named fixtures and the unrenamed row. On the same Mac, an isolated daemon built from the fix served the macOS agent-list RPC from a consistent snapshot of the three existing CLI journal entries and their actual provider transcripts. It returned both expected custom titles and the original fallback. All three CLI IDs, providers and directories matched the installed baseline. A second instance of the installed macOS app connected to this isolated daemon. Its accessibility tree showed the two custom titles on rows labeled "Started from Muster CLI" and the unchanged label on an untitled legacy row. The legacy row also served history by its original ID. Appending a rename only to the transcript copy updated the existing graphical CLI row on refresh; the full CLI ID stayed the same and both control rows retained their titles.

The signed production daemon was built at `3838a693` with Secure Enclave support. The app and daemon passed signature verification, and the installed LaunchAgent matched the bundled plist. Two pre-install checks twenty seconds apart found all 21 resident Claude children associated with completed tasks. The installer initially mistook the outgoing job for the new daemon. Loading the existing LaunchAgent after the old job exited and reopening the app restored service.

On a paired Mac, the installed macOS app's Agents list showed both expected titles when filtered to the updated device and paged with Load more. Each had distinct SDK and Muster CLI rows. The installed catalog retained the full CLI IDs, providers and directories for all three checked entries. The paired Mac also retrieved history using the untitled entry's original ID. Rename verification used the isolated transcript copy.
