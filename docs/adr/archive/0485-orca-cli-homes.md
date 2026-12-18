# ADR 0485: Keep Orca terminal histories separate from desktop histories

- Date: 2026-12-13
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted)
- Domain: orca
- Related: [ADR 0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md), [ADR 0462](0462-list-claude-conversations-in-orcas-own-config-folder.md), [ADR 0483](0483-orca-codex-receipt-latency.md)

## Context

Codex CLI normally writes to the same history the desktop lists. Orca's
managed Codex home can also link rollouts back into that history. An owner
can select separate directories at terminal startup, after Orca has chosen
the environment for its pane. Muster previously read only one Codex home.
A Claude directory selected by the shell may be absent from Orca's profile.

## Decision

When Orca is present, recognize existing private directories at
`~/.orca/codex` and `~/.orca/claude` on startup. Preserve an explicit Claude
profile directory. Keep the primary homes separate. The Rust driver watches
both Codex stores, scopes incremental changes, titles, queues and history to
the owning directory, and keeps terminal control on the existing verified
Orca route. Do not fork isolated conversations through the desktop login.
Muster does not install shell settings, mutate provider data or copy credentials.

## Alternatives

Filtering the Muster sidebar cannot affect the desktop's own Recents.
Sharing either the session tree or the thread database preserves the leak.
Moving open transcripts can break a running writer and its resume path.

## Consequences

Owners configure the launch environment separately. A new terminal uses
the new home. Existing panes keep their original environment. A newly
created directory needs a daemon restart for discovery. Separate CLI homes
can require provider onboarding. Existing history stays where it was written.

## Verification

Check full and incremental discovery, independent stores and route restrictions
in Rust. On installed hosts check actual new files, absence from the default
index, live Orca identity, paired delivery and provider receipt separately.
Signing, installation, device results and any gaps are reported independently
of source tests.

### Terminal state during installed verification

A paired Mac received both isolated providers' exact replies once, but
Claude Code showed unknown activity while Orca reported a live, idle pane.
Claude Desktop intentionally relies on its registered workers. A verified
Orca controller already reports its terminal process and activity (ADR 0446).
Use that signal in the absence of a fresh worker observation. Never infer
liveness from a private transcript or directory. Check idle, active and
detached states on a synthetic Orca connection and verify the paired result
again on the updated build.
