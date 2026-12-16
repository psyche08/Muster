# ADR 0514: Descendant activity reads each child's state, not its summary

- Date: 2026-12-16
- Status: Accepted; source verified, device measurement pending
- Related: [0383](0383-only-side-chats-end.md), [0343](0343-snapshot-first-accessibility-engine.md), [0512](0512-release-1-9-0.md)

## Context

On 2026-12-16, musterd 1.9.0 (264) used 15–19% of one core on m4pro and about
12% on m4mini while nobody was using either Mac. The Muster app used 1–3%.

A 20-second `sample` of musterd on m4pro was attributed by function. Leaf
frames that block (condition waits, Mach message waits, `poll`, `kevent`) were
left out, so the shares below are of the time musterd spent on the CPU:

| Where | Share |
| --- | --- |
| Remote client RPC over QUIC | about 38% |
| — of which `descendant_activity` | 24% |
| — of which per-session visibility checks (`multica::ownership::ordinary`) | about 9% |
| Session rescans (Claude sections, identity lookups) | about 15% |
| Accessibility polling of desktop chat apps | about 15% |
| — of which the conversation snapshot (`observe_at`) | 7.5% |
| — of which the 3-second window scan (`native_apps`) | 5.3% |
| vnet packets (`magicsock`) | about 10% |

The Accessibility snapshot was first suspected because a worker thread sits in
it for 83% of the sample. That thread is mostly waiting for the chat app to
answer, so it costs the chat app more than musterd.

`descendant_activity` decides whether any subagent or sub-session under a
session is working. For that it built a full client summary of every nested
child in the catalog, which meant:
- the title lookup;
- the path conversion;
- the metadata clone;
- the section lookups, which allocate two strings each.

Only the summary's `state` was read.

m4pro holds 2,008 Claude subagents and 521 sessions. The pass runs for every
catalog page built for a watching client, which is every 5 seconds while
sessions change. It also runs twice for every single-session projection.

## Decision

- `AgentService::summary_state(inner, id)` gives the state that
  `project_summary` would report for `id`, without building the summary.
  - For a catalog session (CLI or app id), the state comes from
    `AgentService::turn`. `project_summary` now uses the same helper for its
    state, process state, controller and last-turn outcome, so the two cannot
    drift apart.
  - For a side chat, chat or cloud id, it still builds the summary and reads
    its state, as before.
- `descendant_activity` reads each nested child through `summary_state`. Which
  parents show "running" or "waiting_approval" is unchanged.
- `SessionRef::parse` matches a chat id's `<provider>-chat-` prefix without
  formatting the prefix into a new string. Every catalog lookup parses its id.

Invariant: for every id, `summary_state(id)` equals
`project_summary(id).state`.

## Alternatives

- **Narrow or back off the Accessibility snapshot.** It is a smaller share of
  musterd's CPU than the projection.
  - Reading less of the conversation risks missing an approval card.
  - Observing an idle session less often delays noticing an approval in a
    turn started outside Muster.
  - Either change needs acceptance on a device with the apps open.
- **Cache descendant activity between catalog changes.** The result also
  depends on runtime observations, controller state and Accessibility state.
  Keeping a cache correct across all of them adds state for a pass that is
  now cheap.
- **Cache the per-session visibility check.** It is authorization: it hides
  sessions owned by Multica tasks. An invalidation mistake would show a
  session that must stay hidden, so it is left for a change of its own.
- **Share one catalog page between watching clients.** Pages depend on each
  client's principal and grants. That is a larger change than this one.

## Consequences

- With 2,000 subagents, a state-only pass took 0.089 ms against 1.62 ms for
  a pass that builds every summary (release build, 18 times faster). The
  catalog lock is also held for less time on each pass.
- Removing most of `descendant_activity`'s share should take musterd on m4pro
  from about 19% to about 14–15% of a core. The device measurement is still
  to be done.
- What remains is listed in the Context table: per-watcher catalog rebuilds
  and their visibility checks, rescans, Accessibility polling and vnet.

## Verification

- **Source and tests.** A new unit test checks that `summary_state` equals the
  summary's state for:
  - a top-level session;
  - subagents in each state;
  - an open sub-session;
  - an unknown id;
  - a chat id.

  The existing descendant-activity tests (`tests/subagents.rs`, and the app
  subagent test in `service/projection.rs`) pass unchanged. `cargo test -p
  muster-agent`, `cargo clippy -p muster-agent --all-targets -D warnings`
  and `cargo fmt --check` pass.
- **Timing.** The release-mode figure above came from a temporary test that
  was not committed: 500 sessions with four subagents each, 50 passes each
  way.
- **Device.** Not done here. Install a build with this change on m4pro with
  the same apps open, then compare against the 1.9.0 baseline of 15–19%
  of a core:
  - musterd's 30-second CPU average;
  - the share of `descendant_activity` in a `sample musterd 20`.
