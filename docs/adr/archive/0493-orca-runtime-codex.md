# ADR 0493: Discover linked Codex sessions in Orca's runtime home

- Date: 2026-12-14
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted)
- Domain: orca
- Related: [0485](0485-orca-cli-homes.md), [0486](0486-orca-history-preference.md), [0492](0492-orca-session-ownership.md)

## Context

Two installed hosts started new Codex terminal agents in Orca. Each prompt
had a local identity and a provider reply. None of the four IDs was visible
to the released daemon. The managed runtime had used its own home even
with shell isolation enabled.

## Decision

Include the local Orca data directory's codex-runtime-home/home in the Rust
Codex watcher. Require a local Codex identity before publishing a row from
this shared store. Reevaluate on identity WAL changes. Prefer the original
history for duplicate IDs, then the private CLI home, then the runtime.
Apply ADR 0492 to any linked ID regardless of which history won. Use the
corresponding home for targeted title refreshes.

## Alternatives

Changing launch settings cannot recover existing conversations. Treating
every runtime file as owned could expose unrelated mirrored history. A
recursive search across accounts would expand the data boundary.

## Consequences

No settings, profile data or transcripts are moved. Unlinked runtime-only
records stay hidden. Other managed account layouts remain out of scope.

## Verification

Test delayed binding, provider separation, duplicate histories, incremental
discovery and terminal routing. Compare the installed release with a separate
probe against dedicated sessions. Keep release and phone acceptance separate.

On two hosts a standalone build of the agent service found two fresh
Codex terminal histories per host. The probe verified the signed runtime,
checked distinct IDs, directories and first replies, then sent a single
marker through the plugin to the first session. Both histories and terminal
screens confirmed the exact response in the first session only. This tests
the Rust provider path independently of daemon installation and paired
transport. The installed release still missed all four runtime IDs. No
signed build, upgrade or phone acceptance of this change was performed.
