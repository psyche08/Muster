# ADR 0465: Match Claude's recommendation badge and wait for the question page

- Date: 2026-12-12
- Status: Superseded by [ADR 0006](../0006-accessibility-control.md) on 2026-12-18 (was: Accepted, installed acceptance pending)
- Domain: ax-control
- Related: [ADR 0461](0461-phone-actions-on-side-chats-question-pagers-and-access-cards.md), [ADR 0134](0134-activate-claude-next-and-back-by-keyboard-focus.md), [ADR 0114](0114-restore-unlanded-1-0-21-field-fixes.md)

## Context

Two attempts on 1.7.1 selected the requested Claude session and finished
composer preparation. Each read one complete Accessibility tree, in 100 ms
and 82 ms respectively, then refused the two-question form before pressing
any option. Navigation verifies the conversation before its card is
necessarily ready. The initial page check skipped the renderer refresh and
bounded observation used for subsequent controls. The log does not reveal
which labels or controls were missing.

Both reported pages have an option ending in ` (Recommended)`. The
installed Claude renderer turns the first such suffix with a nonempty
base on each page into a separate badge. Matching the original label
literally then fails even in a fully populated tree.

## Decision

Declare the exact suffix in Claude's question profile. For the first
eligible option only, accept the full label or the complete base label
as displayed. Require one matching control and distinct controls for all
options. Exclude page commands, including Skip, and the custom-answer
label from the shortened names. Preserve transcript labels, answer IDs
and action names. Other profiles retain literal matching. Do not infer a
choice from its badge.

Shared Rust waits up to three seconds for one matching page. A later page
must also expose its own unique enabled Back command. On a miss, request
the profile's read-only renderer refresh and read a fresh, guarded tree.
After one Back activation, require the exact preceding page before allowing
any further action. A stale page cannot authorize another Back. Keep the
command recheck, session, authorization, local input and focus guards.
Record structural diagnostics on timeout without prompt or answer text.

## Alternatives

A fixed delay penalizes ready cards and misses slower renders. Guessing a
page from its position or a global arrow can target an unrelated control.
Repeating a key after an uncertain transition can skip a page.

## Consequences

Transient empty trees and late controls can recover. Persistent misses
remain explicit failures. A successful navigation does not confirm delivery.

## Verification

The synthetic split-badge case failed before the change and now passes.
Regression tests cover literal labels, collisions with options and footer
commands, delayed rendering, a late Back button, a stale page after Back,
ambiguous forms, cancellation and timeout. The agent and platform library
suites passed on macOS (1,032 passed, 16 ignored). Clippy passed with
warnings denied.

The installed target was locked during the read-only check, so the
original Accessibility tree could not be confirmed. AX-06 still needs an
authorized dedicated Claude test conversation on the updated build, a
phone action and a matching provider receipt.
