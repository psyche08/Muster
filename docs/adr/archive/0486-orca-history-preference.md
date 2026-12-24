# ADR 0486: Offer separate Orca histories as an opt-in Mac setting

- Date: 2026-12-13
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted)
- Domain: orca
- Related: [ADR 0485](0485-orca-cli-homes.md), [ADR 0340](0340-orca-app-provider.md), [ADR 0200](0200-optional-requester-locked-use-auth.md)

## Context

Discovery alone leaves terminal launch configuration to the owner. A Mac
owner wants to select separate Codex and Claude Code histories from Settings
without changing the global environment or granting remote control. A home
supplied before Orca launches the shell can trigger shared Codex storage.

## Decision

Extend ADR 0485 with a Mac-local Settings intent. Shared Rust reads the
preference at startup, publishes it through the app view and handles explicit
changes on this Mac only. The default is off. Saving the application control
list is independent. The desktop app has no remote API to change this setting.

On first enable, prepare private CLI directories and append a fixed, guarded
fragment to the user's zsh startup file. Activate it with a private directory
marker. Validate ownership and paths, refuse ambiguous fragments, and never
replace unrelated shell content. The fragment applies only to new interactive
Orca panes. Turning it off removes the empty marker. Existing terminals,
history, credentials and unrelated shell variables are left alone. Continue to
discover prior conversations even after the owner turns off isolation. Allow
a home created after daemon startup to appear during a later scan.

## Alternatives

Putting paths into Orca's profile database couples the switch to internal
profile versions and managed Codex home mirroring. A filter in Muster cannot
stop another desktop app indexing CLI conversations.

## Consequences

The integration requires zsh reading the standard startup file. Directory
links and unsupported shell configurations may need explicit owner setup.
A new CLI home may require sign-in or agent status integration. Muster does
not grant hook trust, copy login files, or change the owner’s application
control policy. Changing the preference never migrates old sessions.

## Verification

Test opt-in, persistence, repeated enable, disable, safe failure and unchanged
unrelated shell content with synthetic homes. Verify shell behavior with and
without Orca variables. Regenerate the Apple bridge, test the reducer, check
both languages and verify installed builds and paired receipts separately.
