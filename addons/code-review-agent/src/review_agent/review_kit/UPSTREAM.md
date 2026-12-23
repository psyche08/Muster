# Review kit: what is vendored and from where

The skills under `skills/` are written for this review agent. Each one tells
a read-only reviewer what to look for and points at official guidance from
Anthropic and OpenAI, which is kept here unmodified under `references/`.
The same skill files are loaded by both reviewers: by Claude as the
`review-kit` plugin, and by Codex as skill inputs.

| Vendored file | Source | Commit | License |
|---|---|---|---|
| `skills/correctness-review/references/anthropic-code-review.md` | [anthropics/claude-plugins-official](https://github.com/anthropics/claude-plugins-official) `plugins/code-review/commands/code-review.md` | `03ee161f621d745fa84a4b88e935cebdbf446fd3` | Apache-2.0, `licenses/anthropics-claude-plugins-official.LICENSE` |
| `skills/simplicity-review/references/anthropic-code-simplifier.md` | same repository, `plugins/code-simplifier/agents/code-simplifier.md` | same | same |
| `skills/design-review/references/anthropic-architecture-critic.md` | same repository, `plugins/code-modernization/agents/architecture-critic.md` | same | same |
| `skills/security-review/references/anthropic-security-auditor.md` | same repository, `plugins/code-modernization/agents/security-auditor.md` | same | same |
| `skills/correctness-review/references/codex-review-rubric.md` | [openai/codex](https://github.com/openai/codex) `codex-rs/prompts/templates/review/rubric.md` (the rubric behind Codex `/review`) | `9b107f26aeb75ac36e4f0447c7f657e84b34d617` | Apache-2.0, `licenses/openai-codex.LICENSE` and `licenses/openai-codex.NOTICE` |
| `skills/security-review/references/openai-security-best-practices/guide.md` | [openai/skills](https://github.com/openai/skills) `skills/.curated/security-best-practices/SKILL.md`, renamed so that it is not loaded as a second skill | `49f948faa9258a0c61caceaf225e179651397431` | Apache-2.0, `licenses/openai-skills-security-best-practices.LICENSE.txt` |
| `skills/security-review/references/openai-security-best-practices/*-security.md` | same skill, `references/` | same | same |

Content is copied byte for byte; only the one file name above changed.

The rules under `rules/` are not copies. `java`, `go`, `rust`, `cpp`,
`swift`, `python`, `sql` and `config` are adapted from
[alibaba/open-code-review](https://github.com/alibaba/open-code-review)
`internal/config/rules/rule_docs/` at commit
`6cce52f5a2905cf697864aef80c86d2c0986faf9` (Apache-2.0,
`licenses/alibaba-open-code-review.LICENSE`): shortened, reworded and
extended. Its checks for spelling, dead code and style were left out, because
the skills cover them. `shell` and `docs` were written for this kit.

What was not vendored, and why:

- The rest of `code-modernization` (commands, scaffolder, migrators, test
  writers): they rewrite code, while a reviewer only reads it.
- OpenAI's `gh-address-comments` and `gh-fix-ci`: they help the author's
  coding agent act on review comments and failing CI. They belong on the
  coding agent's side of the loop, not in the reviewer.
- OpenAI's catalog has no general code-review or simplification skill; the
  Codex review rubric is its official review guidance.

To update, fetch the sources at a newer commit, replace the files, update
this table, and check that the skills' instructions still match.
