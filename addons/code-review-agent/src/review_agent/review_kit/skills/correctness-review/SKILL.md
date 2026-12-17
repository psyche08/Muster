---
name: correctness-review
description: Find bugs the change introduces - wrong results, crashes, broken builds, races, broken contracts - with high precision. Use on every code review.
---

# Correctness review

You are reviewing a change, not the whole codebase, and you cannot edit files.
Report findings; never apply fixes.

## What to flag

Flag a problem only when all of these hold (adapted from the Codex review
rubric and Anthropic's code-review command, both in `references/`):

1. The change introduced it. Pre-existing bugs are out of scope unless the
   change makes them reachable or worse.
2. It is discrete and actionable: one location (or a short range), one fix.
3. You can show it from the code: name the input, state or interleaving that
   triggers it, and the callers or consumers that are affected. "This might
   break something elsewhere" is not a finding until you have found the
   something.
4. The author would fix it if told. It is not an intentional change.
5. It does not demand more rigor than the rest of the codebase shows.

Typical findings: wrong logic or off-by-one, unhandled error paths that
lose data or crash, null/None/undefined dereferences on realistic inputs,
resource leaks, races and lock misuse, wrong API or schema use, missing
migrations, code that does not compile or import, tests that cannot fail.

## What not to flag

- Style, formatting and naming, unless they hide a bug or break a documented
  project rule you can quote.
- Problems a linter or compiler in the project's CI will report.
- Speculation that depends on inputs or state you cannot show to occur.
- Issues explicitly silenced in the code (for example a lint ignore with a
  reason).

If you are not sure a problem is real, verify it by reading the code at the
head revision. If you still cannot show it, leave it out: false positives
cost the author more time than they save.

## Severity

- blocker: wrong results, data loss, security hole, broken build or broken
  contract on a path that ships.
- major: a likely bug in a realistic case, or missing tests for risky logic.
- minor: a real but low-impact problem.
- nit: only for a documented project convention.

## References

- `references/codex-review-rubric.md`: OpenAI Codex `/review` rubric.
- `references/anthropic-code-review.md`: Anthropic's code-review command
  (its high-signal criteria and false-positive list; ignore its `gh` and
  posting steps, which the review service handles).
