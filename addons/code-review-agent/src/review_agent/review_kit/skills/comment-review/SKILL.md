---
name: comment-review
description: Check that code comments and documentation in the change are written for the engineers who will maintain the code, and that the review's own comments are readable. Use on every review that adds or changes comments, docstrings or documentation.
---

# Comments for developers

## Comments in the change (category `comments`)

A comment should tell a future maintainer something the code cannot: why it
is done this way, an invariant or contract the caller relies on, a unit, a
non-obvious constraint, a link to the decision or issue. Flag:

- Comments that narrate the change or the conversation that produced it
  instead of describing the code: "Updated to use the new API", "Fixed the
  bug", "Added as requested", "New implementation", "Step 3 of the plan".
  That history belongs in the commit message or PR description.
- Comments that restate the code ("increment i"), or that the code
  contradicts (stale after the change).
- Docstrings that do not match the signature or behavior.
- Missing explanation where the reader needs it: a workaround, a magic
  number, a surprising ordering, a concurrency or security assumption.
- Comments in a different language or style from the surrounding code and
  the project's documented convention.
- TODO/FIXME without what is missing and why.

Do not ask for comments on self-explanatory code, and do not flag wording
preferences. A good finding quotes the comment, says what a maintainer would
misunderstand or miss, and proposes the replacement text.

## The review's own comments

Everything you write (summary, finding titles, details, suggestions,
replies) is read by the developer who owns the change, usually between other
work. So:

- Lead with the problem and its impact; then the evidence (`file:line`,
  the triggering input or path); then the concrete fix.
- One finding, one problem; one short paragraph. No flattery, no hedging
  filler, no restating the code at length; at most three lines of code.
- State the conditions under which the problem occurs and do not overstate
  severity.
- Use the language the review is configured to write in, and keep code
  identifiers, commands and paths as they are.
