# ADR 0546: Review agent adds rules by path and splits large changes into groups

- Date: 2026-12-23
- Status: Accepted; source and tests verified, and rules and groups computed for 24 earlier reviews; a live round of a large PR pending
- Related: [0545](0545-review-agent-records-which-changed-files-were-opened.md) (opened files and the catch-up turn), [0537](0537-review-agent-two-reviewers-sessions-knowledge-and-app.md) (the review panel and kit)

## Context

This is the second part of what the comparison with Alibaba's
open-code-review suggested. The review kit's skills are the same for every
change, whatever its languages. And the files that no reviewer opened were
almost all in the three largest of 24 PRs (51, 56 and 117 files); PRs of up
to 47 files were read nearly in full.

## Decision

- Rules by path: one short Markdown file per file type in
  `review_kit/rules/`, with the paths it applies to. The round's prompt gets
  the text of those that match the files in scope, and nothing else. The
  same text is written to the round's log directory, inside the workspace,
  where subagents can read it.
- The operator's own rules live beside the config file and can be limited to
  projects. One with a built-in name replaces that rule. A broken file is an
  error when the engine starts. Rules in a reviewed repository are never
  read: the author of a PR could use them to steer its review.
- Groups: a round with more than 50 files, or more than 5000 changed lines,
  is split by directory into groups of at most 20 files and 3000 lines.
  Claude starts one subagent per group and reviews what crosses groups. The
  other reviewers each get a share of the groups to read first. The catch-up
  turn keeps the groups.
- The engine only plans the groups. Whether they were read is measured by
  the coverage of ADR 0545, not assumed.

## Alternatives

- One session per group, merged afterwards, as open-code-review does: no
  reviewer would see the whole change, every PR's session would split into
  many, and each group would pay again for the shared context.
- Always grouping: small PRs are already read in full, and the findings that
  mattered there often spanned files.
- Copying the upstream rules unchanged: up to 11 KB per language, with
  checks for spelling and style that the kit covers, and instructions for
  tools that do not exist here.
- Rules as Agent Skills: a reviewer would have to decide to load them.

## Consequences

- A prompt grows by 1 to 6 KB.
- A large PR costs more, because every group is read in full: the largest
  one so far would start ten subagents. The round's cap still holds.
  `group_over_files = 0` turns it off.
- A Claude desktop session gets the same instructions, but its subagents are
  whatever that session offers.

## Verification

- Tests: matching, operator rules and their errors, group limits and
  directories, the split between reviewers, the catch-up turn, and a round
  that carries both and a small follow-up that carries no groups.
- On 24 earlier reviews: rules matched every PR; three PRs were split, into
  4, 5 and 10 groups.
- Pending: a live round of a large PR, and whether findings improve.
