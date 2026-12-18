# ADR 0504: Subagent states and groups

- Date: 2026-12-15
- Status: Superseded by [ADR 0007](../0007-native-desktop-sessions.md) on 2026-12-18 (was: Accepted)
- Domain: native-sessions
- Related: [0492](0492-orca-session-ownership.md), [0500](0500-apple-session-inspection.md), [0501](0501-desk-fixes-and-file-access-policy-profile.md)

## Context

The Subagents tab showed wrong states. It was also a flat list, so the
person could not see at a glance which subagents wait, which work and which
are finished. There were four causes:

- The projection judged a subagent by its parent's worker and ignored the
  subagent's own record.
- Claude children were observed only under Claude desktop registrations.
- Claude's interrupt marker (`[Request interrupted by user]`) counted as
  activity.
- DeepSeek app children ignored the app's own state for them.

## Decision

- **One provider-neutral rule.** `AgentService::subagent_turn` decides a
  hidden row's state from the first evidence it has:
  1. a live app's snapshot of the child (`meta.state`, which carries the
     child's own approvals);
  2. otherwise, the child transcript observed under a verified live worker;
  3. otherwise, the child turn recorded at scan time.
- **How each turn maps to a state.**
  - An open turn counts as working only while a verified worker is live.
  - A finished turn is done with outcome `completed`, whatever its parent
    is doing.
  - An interrupted turn is done with outcome `interrupted`.
  - An open turn whose worker ended has ended.
  - An open turn with no verified worker stays unknown: a transcript alone
    never proves a child alive.
- **Children served by any verified worker.** `observe_subagents` reads the
  direct children of any verified worker of the same provider: a Codex
  held-open file, a Claude desktop registration, or a live plugin
  controller such as an Orca terminal. It reads only from that worker's
  launch onward, and never grandchildren. The scan records each JSONL
  child's turn and reuses it while the file is unchanged.
- **Interrupt marker.** Claude's interrupt marker ends a child's turn. The
  rule applies in child scope only, so the parent's state is unchanged.
- **Groups.** `muster-app-core` render groups the rows into Waiting,
  Working, Done and Status unknown, in that order, by the state each row
  shows. It leaves empty groups out and takes the titles from
  `muster-i18n`. `ChatView.subagent_groups` carries them. The Apple apps
  show one section per group and keep each row's badge.

## Alternatives

- **Inferring "waiting" for Claude and Codex children from the parent's
  pending interaction.** Neither the pending interaction nor the
  permission card names the child, so this would mark the wrong child.
- **Grouping in Swift.** Each platform would decide again what a state
  means.

## Consequences

- The Waiting group fills today only when a child's own state says it waits,
  which only DeepSeek app children report.
- Orca journal children stay unknown: the parent's journal does not show
  them.
- Android, Windows and HarmonyOS still show a flat list until they render
  `subagent_groups`. HarmonyOS first needs its checked-in protobuf bindings
  regenerated.

## Verification

- `cargo test -p muster-agent`: the lib tests, plus `--test subagents` with
  these new tests:
  - Claude children without a live worker show as done once their
    transcript says so;
  - a live plugin worker serves its Claude children.
- `cargo test -p muster-app-core`: rows are grouped by what each subagent
  is doing.
- `swift test --filter AgentRenderingTests`: Swift sections follow the Rust
  groups.
- Not yet verified: a live desk session where a Claude subagent is working
  and then gets interrupted.
