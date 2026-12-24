# ADR 0514: Cheaper catalog projection and visibility for watching clients

- Date: 2026-12-16
- Status: Superseded by [ADR 0009](../0009-session-catalog.md) on 2026-12-18 (was: Accepted; source verified, device measurement pending)
- Domain: session-catalog
- Related: [0168](0168-coalesce-session-catalog-updates.md), [0051](0051-multica-management-and-live-catalog.md), [0383](0383-only-side-chats-end.md), [0343](0343-snapshot-first-accessibility-engine.md), [0512](0512-release-1-9-0.md)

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

Three costs in the RPC share come from how a watching client's page is made.

- **`descendant_activity`** decides whether any subagent or sub-session under
  a session is working. For that it built a full client summary of every
  nested child in the catalog: the title lookup, the path conversion, the
  metadata clone, and section lookups that allocate two strings each. Only
  the summary's `state` was read. m4pro holds 2,008 Claude subagents and 521
  sessions. The pass runs for every catalog page, and twice for every
  single-session projection.
- **Visibility checks.** Every session on a page, and each of its children
  and its parent, is checked against Multica task ownership (ADR 0051). Each
  check canonicalized the provider's home directory and ran one or two
  SQLite queries. A page of 521 sessions and 2,008 subagents made thousands
  of them. Each watcher also counted the owners table every 250 ms.
- **One catalog per client.** Each catalog watch (ADR 0168) built its own
  catalog snapshot when it refreshed, and each session watch built one on
  every list change. With several clients watching, the same catalog was
  built once per client for every change.

## Decision

### Descendant activity reads each child's state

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

### Visibility is checked in passes, against an exact owner set

- Owners are only ever added: the one write is `INSERT OR IGNORE` on the
  table's primary key, and nothing deletes or updates a row. The row count,
  which is already the ownership revision watchers follow, therefore names
  one exact set of owners.
- `Store::multica_owner_set` returns every owned native session at the
  current revision. It counts the rows and reads them again only when the
  count has moved. `OwnerSet::owned` and `OwnerSet::has_session` answer as
  `multica_owner` and `multica_has_session` do.
- `ownership::Ownership` is one read of that set plus each provider's
  canonical store (`NativeRoots`), for one pass over many sessions.
  `ownership::ordinary` is a pass of one, so single checks are unchanged.
- A visibility pass in the daemon (`VisibilityPass`) holds one `Ownership`
  and asks each provider's grant once. A page, a list, a search recheck and
  each watcher tick make a new pass, so a narrowed grant or a new owner is
  seen at the next one, as before. When ownership cannot be read, the pass
  shows nothing, as a failed check did before.
- A watcher tick reads the revision from the pass it already made, so it no
  longer counts the table a second time.

### Watching clients share one catalog build

- `AgentService::watched_catalog` keeps the last catalog snapshot built for
  watching clients and a number that goes up with each build. It builds
  again only when a `ListChanged` or `State` event, or a lag, came since the
  last build: the events a catalog watch rebuilt on before.
- It follows events only while a client holds a `CatalogWatch` from
  `AgentService::watch_catalog`. When the last one closes it drops its
  receiver and its last build, so an idle daemon keeps no extra events or
  snapshot alive.
- A catalog watch still paces itself (ADR 0168): at most once every five
  seconds, and only when the shared catalog's number differs from the one its
  page was built from. It sends a page only if the page changed. A grant or
  ownership change still bypasses the interval.
- A session watch refreshes the sessions it has shown from the shared catalog
  on a list change instead of building its own.
- Each client still projects the shared catalog through its own visibility
  pass, so pages stay per principal. One-off list and paging requests still
  build a fresh catalog.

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
- **Cache each visibility answer by time.** Visibility is authorization: it
  hides sessions owned by Multica tasks. A stale answer could show such a
  session. The owner set is instead tied to the revision, which is exact
  because owners are never removed. If owners could ever be removed, the
  revision would have to become a counter bumped on every write.
- **Share finished pages between clients.** Pages depend on each client's
  principal, grants and paging, so only the catalog under them is shared.
- **Rebuild the shared catalog on a timer.** An event can arrive just before
  the change it reports is visible, so a timer alone could keep a stale build
  until the next tick. Following the events keeps the old rule: a build after
  the event that asked for it.

## Consequences

- With 2,000 subagents, a state-only descendant pass took 0.089 ms against
  1.62 ms for a pass that builds every summary (release build, 18 times
  faster). The catalog lock is also held for less time on each pass.
- A visibility pass reads the owners table once, with a count while nothing
  changed, and resolves each provider's store once. Each session then costs
  two hash lookups instead of a directory canonicalization and one or two
  SQLite queries.
- With N clients watching, a change costs one catalog build instead of N.
  Each client still filters and pages it.
- Together these should remove most of the remote-RPC share in the Context
  table (about 38% of musterd's CPU time on m4pro). The device measurement is
  still to be done.
- The shared catalog follows events as long as a watch is open, and reads
  them only when a watch asks. A catalog watch asks every tick once its
  interval has passed. While only session watches are open, it asks on list
  changes only. In between, up to 1,024 events can stay queued, the bound
  any slow event receiver already has.
- What remains: rescans, Accessibility polling and vnet.

## Verification

- **Source and tests.**
  - A unit test checks that `summary_state` equals the summary's state for a
    top-level session, subagents in each state, an open sub-session, an
    unknown id and a chat id. The existing descendant-activity tests pass
    unchanged.
  - A store test checks that the owner set answers as `multica_owner` and
    `multica_has_session`, is reused while the revision holds, and is read
    again after a reservation adds an owner.
  - A service test checks that two watches share one build, that a catalog
    change is built once and shows the new session, that a burst of events
    builds once, that other events do not rebuild, and that the feed lets go
    of its receiver and build when the last watch closes.
  - The daemon's access, ownership and catalog-watch tests pass unchanged.
  - `cargo test`, `cargo clippy --all-targets -D warnings` and
    `cargo fmt --check` pass for `muster-store`, `muster-agent` and
    `musterd`. In `musterd`, clippy also reports `large_enum_variant` on
    `locked_use/receipt.rs`, which this change does not touch; with that one
    lint allowed it reports nothing.
- **Timing.** The release-mode figure above came from a temporary test that
  was not committed: 500 sessions with four subagents each, 50 passes each
  way.
- **Device.** Not done here. Install a build with this change on m4pro with
  the same apps and clients open, then compare against the 1.9.0 baseline of
  15–19% of a core:
  - musterd's 30-second CPU average;
  - the shares of `descendant_activity`, `multica::ownership` and
    `catalog_snapshot` in a `sample musterd 20`.
