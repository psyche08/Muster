# ADR 0369: Resolve native CLI workspace reads through the owning session

- Date: 2026-12-03
- Status: Superseded by [ADR 0008](../0008-native-cli-sessions.md) on 2026-12-18 (was: Accepted)
- Domain: cli-sessions
- Related: [Native CLI identities](0322-native-cli-provider-identities.md), [CLI worktrees](0323-cli-session-worktree-trust-and-auto-mode.md), [AX acceptance](0343-snapshot-first-accessibility-engine.md)

## Context

A newly created native Codex session accepted a remote turn and returned history. File listing and Git history returned NotFound for that same ID because workspace lookup searched only the desktop transcript and open-session maps.

## Decision

Resolve a CLI-domain ID through its owning Rust session source and use the effective working directory recorded at creation. File listing, preview and Git share this lookup. Keep the existing provider authorization, path confinement, operation identifiers and desktop transcript lookup.

## Alternatives

Joining on a provider transcript, display name or directory would introduce an ambiguous second identity. Sending a directory with a viewer request would make the viewer select the root.

## Consequences

Workspace reads work before the first provider turn and after journal discovery. A requested Git worktree uses its effective checkout. An unknown CLI ID still fails lookup.

## Verification

Exercise the same file listing, bounded preview, Git log and commit diff over RPC for a transcript and an independently created native session. On installed peers, use one new CLI session ID for the provider response, history and all workspace checks. Verify AX operations separately through native desktop sessions.

The RPC regression passed on macOS. Before installation, a fresh native Codex session returned its exact assistant reply, but listing, file preview and Git all returned NotFound under its original ID. After installation of signed commit `327c3c11`, the same paired viewer read that same reply, the original file bytes, the expected commit and its diff through the unchanged ID. A second session created after the update passed creation, exact-once user history, assistant reply, delivery status, file listing, exact file bytes, Git history and diff using only its new ID. The target started the replacement daemon and GUI, and a paired viewer confirmed its commit over Muster.
