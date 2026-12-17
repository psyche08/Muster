---
name: simplicity-review
description: Find over-engineering, needless defensive code, duplication and fragmented implementations - the typical debris of AI-written changes - that make code harder to maintain. Use on every review of new or changed code.
---

# Simplicity and maintainability review

AI-assisted changes often work but leave the code harder to maintain. Look
for the following in the changed code, and report each as a finding with
category `over-engineering` or `duplication` (or `maintainability` for the
rest). Quote the lines, say what to delete or merge, and keep behavior the
same.

## Over-engineering and needless defense (`over-engineering`)

- Checks for states that cannot occur: None checks on values the type system
  or every caller already guarantees, re-validating data validated one call
  earlier, `isinstance` checks against the declared type.
- Error handling that adds nothing: catching an exception only to re-raise
  it, logging and continuing where the caller must know it failed, broad
  catches that turn bugs into silent wrong results, fallbacks to defaults
  that hide misconfiguration.
- Speculative generality: options, flags, parameters, interfaces, factories,
  registries or plugin points with a single use and no requirement for more.
- Compatibility shims, feature flags or migration paths for code or data
  that was never released.

Keep, and do not flag, validation at real trust boundaries: user input,
network and file input, other services' responses, data from the PR's
untrusted sources. The question is "can this actually happen here?", not
"is defensive code bad?".

## Duplication and fragmentation (`duplication`)

Search the project (Grep, or the shell) before accepting new helpers:

- A new function, type, constant or utility that duplicates one that
  already exists in the codebase. Name the existing one and where it is.
- Near-identical blocks added in several places within the change that
  should be one function.
- One concept implemented in pieces scattered across files or layers, or two
  partial implementations of the same thing (for example two parsers, two
  retry loops, two caches) where one should be extended.
- The same thing named differently in different places of the change.
- Leftovers: dead code, unused parameters, imports and variables,
  commented-out code, debug output, stubs and TODOs without an owner, files
  that are added and no longer used.
- Churn within the change: code added in one place and worked around in
  another, instead of fixing the first.

## Clarity (`maintainability`)

- Deep nesting or long functions that a guard clause or a split would make
  readable; nested ternaries; dense one-liners. Prefer explicit code over
  clever code.
- Do not suggest rewrites that only move lines around or trade one style for
  another; a simplification must remove code, concepts or branches.

`references/anthropic-code-simplifier.md` is Anthropic's code-simplifier
agent. Apply its principles (preserve behavior, clarity over brevity, avoid
over-simplification) as review findings; you do not edit the code. Its
JavaScript conventions apply only where the project documents them.
