# ADR 0113: Show only Pin and the ordinary session list

- Date: 2026-11-03
- Status: Superseded by [ADR 0009](../0009-session-catalog.md) on 2026-12-18 (was: Accepted; verification pending)
- Domain: session-catalog
- Related: [ADR 0110](0110-native-groups-paging-and-session-entry.md), [ADR 0111](0111-native-organization-ax-and-file-confirmation.md), [ADR 0112](0112-silent-native-catalog-read-failures.md)
- Renumbered from 0108 when [ADR 0108](0108-watch-l4forwarder-configuration.md) landed on `main` first;
  the decision and its evidence are unchanged.

## Context

The owner finds Section and Project grouping unclear and requests disabling both,
keeping only Pin. This supersedes ADR 0110's named-group presentation and ADR
0106's Section/Project user controls, without deleting native data.

## Decision

Shared Rust partitions the catalog into Pin and Recent. Every unpinned session,
including members of native sections/projects, appears in Recent. Normalize old
peer group descriptors into the same two display categories while retaining their
original source cursor keys for continuation requests. Keep ten main sessions per
page and include Claude children without consuming slots. Search and UUID identity
remain unchanged. Hidden section renames must not invalidate ordinary pagination.

Remove native group labels, group management menus/dialogs and Section swipe
controls. Shared Rust rejects stale Section/Project UI intents. Pin/unpin and the
existing Archive action remain available. Preserve provider groups and native
metadata internally; this change never deletes or moves native sessions/groups.
Keep read failures silent as specified in ADR 0112. Pause native Section acceptance.

## Alternatives

Hiding only the group header would leave fragmented pages and confusing controls.
Deleting native groups would change the user's original applications. Filtering
out grouped sessions would hide conversations. None matches the request.

## Consequences

Native sections/projects remain in the provider but do not organize Muster's UI.
Old peers may supply several source pages for the single Recent display group.
The existing per-device/provider/UUID mutation guard remains in force.

## Verification

Test mixed native sections/projects, pinned membership, old-peer group cursors,
search, ten-root paging and child inclusion. Verify that no group control targets
are projected and stale group intents cannot dispatch. Run Rust checks and Apple
builds. Report SSH installation, iOS OTA publication and physical acceptance as
separate evidence; no GitHub publication, TestFlight or notarization.

Source checks: 24 catalog/search/paging tests passed (one existing ignore), and
strict Clippy passed. Earlier native-device acceptance confirmed Pin/unpin and
new-section creation. Move did not produce a mutation; Section acceptance is now
paused by the owner. Archive acceptance is still unperformed. Candidate 1.1.17
(107) requires Apple builds, SSH installation and OTA publication below the
source-verification boundary.
