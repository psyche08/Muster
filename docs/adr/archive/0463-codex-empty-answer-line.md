# ADR 0463: Recognize a single empty line in a Codex answer field

- Date: 2026-12-12
- Status: Superseded by [ADR 0006](../0006-accessibility-control.md) on 2026-12-18 (was: Accepted, installed acceptance pending)
- Domain: ax-control
- Related: [Question cards](../../AGENT_CONTROL_DESIGN.md#question-cards), [ADR 0098](0098-focused-question-field-deletion.md), [ADR 0101](0101-question-placeholder-projection.md)
- Partially supersedes ADR 0101 for an empty line on a card with suggestions.

## Context

Three attempts to enter a custom reply stopped before writing. The editor
reported one character, selection at the start and disabled Send. Focus or
selection proof failed, so no Backspace went out. The logs record lengths
only. A separate read-only macOS Accessibility check of an empty Codex
answer field with suggestions found a single LF, document length one,
selection (0, 0) and no native placeholder.

## Decision

For one exact Codex question that accepts text and is not multi-select,
Shared Rust treats a lone LF as an empty editor only with count one, a
collapsed selection at the start, no nonempty native placeholder and the
card's own Send explicitly disabled. Suggestions may be present. Require
the original preparation deadline and the normal live binding checks.
Proceed to the existing single write. Keep the reply-hint rule restricted
to questions without choices and keep all deletion and submission checks.

## Alternatives

Ignoring the character count or accepting any one-character value would
mistake a real draft for an empty field. Waiting longer for a selection
cannot make the empty line selectable.

## Consequences

Custom replies can skip a spurious selection and deletion. Unsupported
projections still use guarded preparation. The decision grants no authority
to press Send, retry an uncertain operation or report provider receipt.

## Verification

The regression returned `DeleteSelection` before the fix. The updated
macOS run of `cargo test --locked -p muster-agent` passed 943 tests with
eight ignored. Coverage includes suggestions, one-character drafts,
contradictory field evidence, other providers, shared forms and timeout.
Strict Clippy passed for the crate and its tests.

Installed acceptance needs a paired phone submitting a custom reply to a
dedicated Codex card and exactly one matching provider receipt.
