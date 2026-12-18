# ADR 0359: Derive desktop release numbers from the integration history

- Date: 2026-12-01
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Accepted)
- Domain: updates-distribution
- Related: [0344](0344-version-1-2-0.md)

## Context

Concurrent packaging sessions can allocate the same release number for different source commits. The first-parent merge that brought release 1.2.0 into feature/refactor recorded Apple build 139.

## Decision

Count first-parent commits after that integration commit. Add the count to 120 for the three-part version with decimal carry and to 139 for the Apple build number. Before committing a release snapshot, rebase, stamp the next commit in the Windows project, XcodeGen source and generated Xcode project, and push normally. Recalculate after a rebase.

## Alternatives

Counting every merged side-branch commit would make a merge allocate numbers for versions never built on the integration line. Per-machine counters can collide.

## Consequences

The same integration commit yields the same numbers on all build machines with its first-parent history. The portable builder can derive its version directly. Existing explicitly versioned packaging calls remain available.

## Verification

Compare the computed stamp to the committed project files and the packaged binaries. Check decimal carry and the release anchor. Apple builds and signing require their own verification.

Use `python scripts/desktop-version.py --stamp-next` before committing, then `python scripts/desktop-version.py --check` at the release commit. The first-parent anchor is the merge of the 1.2.0 release snapshot. The sequence advances from 1.2.9 to 1.3.0 and from 1.9.9 to 2.0.0.
