# ADR 0497: Keep only the sharing switch in the macOS panel

- Date: 2026-12-14
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Accepted)
- Domain: desk
- Related: supersedes the panel details and clipboard notice of [0436](0436-sharing-and-display-projections.md), [0437](0437-menu-bar-status-item-and-panel.md) and [0455](0455-one-sharing-switch.md)

## Context

A routine clipboard migration notice took first focus and the panel repeated
the complete sharing setup. The owner asked to keep just the global switch
and leave details in Settings.

## Decision

Filter the informational clipboard row in the Rust menu projection before
ranking, counts, focus and capping. Keep actionable errors and invitations.
Use the existing labeled switch, loading placeholder, enabled state, disabled
reason and typed intent. Remove the panel's extra sharing controls and their
focus stops. Keep per-device settings, privacy explanations, permissions
and arrangement in Settings. Leave sharing policy and concealed item handling
unchanged.

## Alternatives

Truncating the notice still interrupts navigation. Hiding all attention
rows would also hide errors. Automatically acknowledging a policy change
on every device would mutate state merely by opening the panel.

## Consequences

Older clients can still display a pending legacy notice. Device-specific
changes require Settings. The panel continues to show active sessions and
unrelated sections.

## Verification

Check projection, overflow, badge and initial focus with the migration flag
set. Exercise the switch, loading, disabled state, keyboard focus, compact
layout and Settings in the macOS package. Keep installed release and source
verification separate.
