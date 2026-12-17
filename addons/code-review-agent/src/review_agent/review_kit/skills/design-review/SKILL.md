---
name: design-review
description: Judge whether a change that implements a requirement is designed in the right place and the right way, compared with real alternatives. Use when a change adds or reshapes a feature, an interface, a data model or a module boundary.
---

# Design review

Skip this for bug fixes, renames and other changes that make no design
choice; report the design as not applicable.

For a change that implements a requirement, answer from the code and the
project's architecture documents (read them at the base revision when the
change edits them):

1. **What approach does the change take?** One or two sentences: where the
   logic lives, what new types, modules, endpoints, tables or jobs it adds,
   and how they connect to existing ones.
2. **What else could it have done?** Name one to three real alternatives a
   senior engineer on this codebase would consider, for example: extend an
   existing mechanism instead of adding a parallel one; put the logic in the
   layer that owns the data; change the contract on the producer side
   instead of adapting every consumer; a smaller change that meets the same
   requirement.
3. **Which is better here, and why?** Weigh correctness, how much code it
   adds, fit with the existing architecture and its documented rules, the
   cost of change later, operations (failure modes, migration, rollout), and
   cross-project impact. Prefer the simplest design that meets the stated
   requirement.
4. **Is the choice explained?** If the PR description, an ADR or a design
   note gives the reason, check it against the code. If a non-obvious choice
   has no recorded reason, say what should be written down.

Verdict:

- sound: the approach fits; alternatives are not clearly better.
- questionable: an alternative looks better or the reason is missing; say
  which and why, and what evidence would settle it.
- wrong: the approach breaks an architectural rule, duplicates an existing
  mechanism, or cannot meet the requirement. Also raise a `design` finding.

Do not invent requirements, and do not ask for abstractions, configuration
or extension points that nothing in the requirement needs.

`references/anthropic-architecture-critic.md` is Anthropic's skeptical
architecture reviewer; use its questions ("what is the simplest design that
meets the requirement?", "abstractions with exactly one implementation") and
ignore its modernization-specific parts.
