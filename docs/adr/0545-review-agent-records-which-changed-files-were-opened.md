# ADR 0545: Review agent records which changed files were opened

- Date: 2026-12-23
- Status: Accepted; source and tests verified, and the parsing checked against the activity logs of 24 earlier reviews; a live round with a catch-up turn pending
- Related: [0537](0537-review-agent-two-reviewers-sessions-knowledge-and-app.md) (the review panel), [0538](0538-review-agent-finding-checks-integration-environment-and-knowledge-repo.md) (checking findings), [0544](0544-review-agent-falls-back-to-claude-desktop-sessions.md) (desktop sessions)

## Context

A comparison with Alibaba's open-code-review (Apache-2.0), which fixes the
set of files before it dispatches reviewers and gives each one an end state,
showed three weaknesses here. They were measured on 57 completed rounds and
88 findings:

- Reviewers choose what they read, and nothing said what they skipped. Most
  PRs were read in full, but in the largest one most of 117 changed files
  were never named by a tool call, and in one of 56 files about a dozen.
- The finding fingerprint kept only `[a-z0-9]` words of the title. The
  findings are written in Chinese, so the identity of a finding rested on
  the few identifiers in its title.
- The challenge and verification answers put the verdict before the
  evidence. Fields are generated in order, so the verdict was written first
  and the evidence then argued for it.

## Decision

- `coverage.py` fixes the round's files before the panel starts: all changed
  files, or those changed since the last round plus those still unopened
  then. Deleted files, lock files, images and binaries are left out. It
  records what is opened from tool calls: Claude's `Read` and `get_diff`,
  and the paths and printed diffs of Codex's commands. Naming or searching a
  file does not count.
- After the parallel reviews, files nobody opened go to Claude for one more
  turn in its session (`catch_up`), paid from what its review share has
  left. Its findings go through the challenge and the checks like the
  others. If the turn fails, the round continues and the files stay
  unopened. Recording ends there: a file opened later, to check a finding,
  was not reviewed.
- The report states how many files were opened and lists the rest.
- A Claude desktop session's tool calls are read from its own record (ADR
  0544, last amendment). Without that record the coverage is reported as
  unknown and no turn is added.
- The fingerprint keeps the words of every language (Unicode letters and
  digits, NFKC, case folded). ASCII titles keep their value. Stored findings
  are recomputed once, when the database is opened (`fingerprint_version`).
- `evidence` comes before `verdict` in the challenge and verification
  schemas.

## Alternatives

- Asking the reviewers to list what they read: a claim by the model that may
  be wrong, where the tool calls are a fact.
- One agent per file or per group of files, as open-code-review does: loses
  the view across files, which most serious findings here needed, and costs
  more for the common small PR. Grouping stays an option for very large PRs.
- Failing a round with unopened files: a list in the report is enough for a
  person to decide.

## Consequences

- "Opened" is a lower bound on care, not proof of it. A shell command the
  parser does not understand, such as a script that reads files, leaves a
  file listed as unopened and may cost a needless turn.
- Large PRs cost more: one more Claude turn. `review.catch_up = false` turns
  it off.
- An older build opened on the migrated database would not match stored
  findings by fingerprint, only by id.

## Verification

- Tests: what commands and diffs count (quoted names, empty files), the
  catch-up turn, its budget and failure, unknown coverage, carrying a file
  to the next round, the report, the migration and the schema order.
- On a copy of the live database, all 88 findings were recomputed and stayed
  distinct.
- Pending: a live round that takes the catch-up turn.
