# ADR 0009: Session catalog

- Date: 2026-12-18
- Status: Accepted
- Domain: session-catalog
- Fact document: [CHAT_CATALOG.md](../CHAT_CATALOG.md)
- Related: [ADR 0002](0002-network.md), [ADR 0006](0006-accessibility-control.md),
  [ADR 0007](0007-native-desktop-sessions.md), [ADR 0008](0008-native-cli-sessions.md),
  [ADR 0010](0010-conversation-view.md), [ADR 0012](0012-deepseek-harness.md),
  [ADR 0013](0013-agent-providers.md), [ADR 0014](0014-multica.md)

## Context

Every desktop or server daemon lists the agent sessions it can see: desktop
app sessions read from the providers' own stores, Muster's CLI sessions, and
the desktop apps' ordinary chats. Clients show these lists for one device or
for all devices, page through them, search them and watch them live. Some
sessions have thousands of records and some Macs have thousands of
sessions, so discovery, projection and history reads must stay bounded.

This record consolidates the archived records listed under "Records it
replaces". It owns the catalog: discovery, row identity, sections, pages,
live updates, transcript reading and history caches. The conversation view
that renders history is [ADR 0010](0010-conversation-view.md). Provider
identity and routes are [ADR 0013](0013-agent-providers.md).

## Decision

### 1. Rows and identity

- **Identity.** A row is identified by its device, provider and native
  session id. Rows with the same title or id on different devices are never
  merged. Actions route to that exact device. (was 0103, 0109)
- **Recency** comes from conversation message times, not file modification
  times. Children are ordered by conversation time, then file stamp, then
  id. (was 0109)
- **Titles.** A Codex title prefers the latest `session_index.jsonl` record.
  A Claude CLI row takes the custom title of the Claude session its journal
  names. Titles never classify rows. (was 0109, 0354)
- **One row per conversation.** A bound Claude SDK transcript and its CLI
  entry form one row, the CLI entry. Search can still match the SDK
  transcript, and both original addresses are kept. (was 0356)
- **A Claude registry entry without `cliSessionId`** is a separate
  conversation. `desktop_navigation_id` skips it, but its title still counts
  when a title must be unique. (was 0075)
- **Row layout.** Every provider uses one row: title, state, source and the
  last message time, working directory, and an excerpt. (was 0178)
- **One activity.** Shared Rust projects one activity per row: a pending
  request first, then working or a live process as active, then the CLI's
  persisted last-turn outcome. The client badge shows once, with the device.
  (was 0366)
- **Client label.** `client_label` names the ChatGPT desktop app "ChatGPT
  Desktop" for its Codex threads, its Chat mode and the `chatgpt` provider.
  Paths and diagnostics that name the bundle keep `ChatGPT.app`. (was 0382)

### 2. Sections and search

- **Pin and Recent.** Shared Rust projects two sections: Pin and Recent.
  Pin comes from the provider's own pinned flag (Codex's pinned flag,
  Claude's pinned membership), never from a title. Older peers without pin
  metadata are not given an invented pin. (was 0104, 0113)
- **No groups.** The group, section and project views are removed. Stale
  Section or Project intents are refused. Native section data is still read
  and kept as row metadata. (was 0110, 0113)
- **Empty Pin.** An empty Pin is dropped unless it has a count, a
  continuation or a pending page. (was 0117)
- **All devices.** The aggregate view orders rows by recency across devices.
  Each row carries a Rust-projected origin label with its device. (was 0103)
- **Hierarchy.** Claude children travel with their root. A child in the
  other section stays visible there instead of vanishing under its parent.
  (was 0102, 0104, 0110)
- **Search** runs in Shared Rust on the host. It matches titles and user and
  assistant text, returns bounded snippets, and says when coverage is
  partial. It uses the same sections. (was 0102, 0104)
- **Read only.** The catalog never writes a provider's store. Organizing a
  session in the app is [ADR 0007](0007-native-desktop-sessions.md); its
  result reaches the catalog through the same native metadata. (was 0102,
  0104)

### 3. Pages and failures

- **Pages of ten roots.** Each page holds up to ten root sessions per device
  and provider (`catalog::PAGE_SIZE`). Pin and Recent share that budget.
  Load more advances every cursor. (was 0110, 0148)
- **Stable on failure.** The native catalog projection is built atomically
  and rescans are serialized. A failed read keeps the last complete list.
  (was 0110)
- **Quiet native failures.** A failed native metadata read stays internal
  and is not shown as a catalog error. Each device's first reply and errors
  are tracked inside one refresh. (was 0112)
- **Named failures.** A catalog or search failure the user sees names the
  member and the reason. (was 0267)
- **Codex Cloud pages.** Shared Rust asks Codex Cloud for at most 20 tasks a
  page, follows its encoded cursor for at most five pages, drops repeated
  task IDs and keeps the 50-task listing bound. A repeated cursor fails the
  listing without replacing the last good catalog. Authentication errors
  stay errors; tokens are never logged, refreshed or copied. (was 0002)

### 4. Discovery and its cost

- **Startup list.** A host may reuse a bounded, private SQLite checkpoint
  of recent independent Codex and Claude roots for display. The cache
  belongs to the configured stores and contains labels and source hints.
  Its entries stay outside the live session registry. Catalog-only watches
  filter them through current provider grants and task ownership before
  pagination. Other watches, history, and control require live discovery.
  This lets the viewer see recent work without waiting for every transcript.
- **Incremental discovery.** The daemon reads saved sources first, or
  prioritizes the paginated store and recent files on a cache miss. It
  reconciles the complete inventory in the background to cover changes
  while stopped, then updates from file-watcher paths. Healthy watcher
  coverage removes the need for periodic full scans. One discovery runs at a time while live polling
  continues, and file I/O runs on the blocking pool. (was 0142)
- **Reused reads.**
  - Distinguish catalog and single-session receivers from subscribers
    that consume all messages. Keep unwatched Codex history stamps
    pending after the recent-read grace period. Poll queues for actual
    consumers. Preserve catalog discovery, direct reads and receipts.
  - Transcript heads are cached by modification time and size
    (`viewer::HeadCache`); a finished scan forgets paths it did not see.
    (was 0090)
  - Discovery retains the last message time and child turn state of
    each file segment, including segments hidden by a newer one with the
    same session ID. A changed file or scope requires a fresh read.
  - Runtime observations index the verified open files for one pass.
    Only a reported worker or plugin supplies a launch generation for its
    direct children. An inferred child cannot identify a new worker.
  - Passive process signatures are cached by PID, launch time, code hash
    and requirement. Idle native observation runs less often, and
    unchanged display rows are reused. (was 0172)
  - Codex message times are cached per thread, with a one-minute
    reconciliation. Only touched providers' sections refresh. (was 0175)
  - Claude pending cards are tracked incrementally, and transcript-derived
    activity is reused. A notification is published only when something
    changed. (was 0177)
- **Cheap lookups.** Looking up a session's provider does not project its
  descendants (`session_provider`). (was 0170)
- **Cheap state.** `AgentService::summary_state(id)` always equals
  `project_summary(id).state` and is used for descendant activity.
  (was 0514)
- **Visibility in passes.** The daemon checks visibility once per page,
  list, search recheck or watcher tick (`VisibilityPass`). The pass holds one
  read of the Multica owner set (`Store::multica_owner_set`, read again only
  when the owner count moved) and asks each provider's grant once. If
  ownership cannot be read, the pass shows nothing. (was 0514)
- **Codex global state.** The queue, project sections and places read
  `.codex-global-state.sqlite` when present; it wins over the JSON file for
  each scope. (was 0416)

### 5. Live updates and watches

- **Shared catalog build.** While any client holds a `CatalogWatch`,
  `AgentService::watched_catalog` keeps one shared build and rebuilds it
  only after a list change, a state change or a lag. Each client still
  projects it through its own visibility pass. (was 0514)
- **CLI journal.** Reuse the item summary on one exclusive connection
  until its total change count moves. Still project live session fields
  and bindings. Emit events for changes, including title overrides,
  binding changes and in-place edits, without an idle list heartbeat.
- **Pacing.** After startup a catalog watch sends at most one page every
  five seconds, and only a changed page. The transition to live discovery
  and changes in grants or ownership skip the wait.
  (was 0168, 0514)
- **First page.** A client may present a digest of the saved page on a
  catalog watch. The host first applies current ownership, grants and paging.
  Only equality with that entire projection admits a cache hit. A change
  or an older client or server uses the ordinary full page.
- **Entering a session.** A watch opened from a visible saved label can
  wait up to two seconds for the live row before normal authorization.
  The client subscribes first and applies state
  before history. A history snapshot has 15 s. One extra reconciliation on
  the same subscription covers a snapshot race. (was 0110, 0145)
- **State on the right session.** Polling I/O runs outside the catalog lock.
  A live permission card read through Accessibility wins over file hints.
  Entering a verified running Claude worker makes one protected read.
  Interaction handles from an earlier subscription retire on the first state
  of a new one. A saved environment preset does not prove a destination.
  (was 0109)
- **Watch budget.** A session watch waits `WATCH_START`, the connect timeout
  plus 3 s, for its first event, so it covers the daemon's own connection to
  the member. When a watch ends early, the client reads the call's final
  result for up to 1 s and reports that error. (was 0135, 0291)
- **Offline members.** The conversation says "<name> is offline.
  Reconnecting…" and watches again when the member returns. A proxy forgets
  a cached stream that went silent (`Client::same_connection`,
  `Backend::discard`). (was 0135)
- **Retry.** Watch retries back off exponentially to 8 s and reset to 1 s
  after a watch stayed live for 30 s. (was 0291)
- **Slow readers.** The shared RPC reader never waits on a full per-call
  queue. It ends that call as unavailable and cancels it. How streams are
  carried is [ADR 0002](0002-network.md). (was 0145)
- **Retry evidence.** Overlap between pages is checked by content, and each
  retry gets a fresh trace. (was 0151)

### 6. Transcript records

- **Sources.** Claude Code and Codex transcripts are JSONL, read through
  each provider's profile and hooks ([ADR 0013](0013-agent-providers.md)).
  Codex paginated threads are read from `state_5.sqlite` and
  `thread_history_1.sqlite`. `.jsonl.zst` files are read through ruzstd,
  with heads from `state_5.sqlite`. (was 0102, 0393)
- **Claude records.** Queued prompts, `! cmd` lines, notices,
  `tool_reference`, and workflow subagents under
  `subagents/workflows/<run>/agent-*.jsonl` are read. A `refusal` ends a
  turn. `<synthetic>` records become notices; `local_command` and
  `isCompactSummary` are recognized. TaskCreate and TaskUpdate become one
  plan card of at most 100 tasks. A session is `relocated` only when its
  recorded path is absolute and different. (was 0393, 0416)
- **Codex records.** Empty reasoning is skipped. `mcpToolCall`, answer
  blocks, `collabAgentToolCall`, `imageGeneration` (with `$.result`
  stripped), plan, review and web search are read. `fileChange` becomes a
  `diff` tool call capped at 32 KiB. Rollout `item_completed` items are
  read, and tool names keep their `namespace.name`. (was 0393, 0416)
- **Every kind is shown.** Every shell maps every block kind; the contract
  test is `muster-app-core/src/render/block_kinds.rs`. (was 0416)

### 7. History pages and caches

- **Proofs.** A client asks for history with exclusive `before_id` proofs.
  ID indexes and SHA-256 checkpoints are kept per source generation. A
  change across the gap resets the cached range. (was 0153)
- **Daemon index.** The daemon keeps a SQLite projection index for JSONL
  sources, bounded to 128 MiB. It is bound to the source's identity, size,
  modification and change times, the binary and the schema. A Windows host
  takes them from the open file: volume, file index, size, write and change
  time. It also stores each completed turn's work span for turn pages
  ([ADR 0010](0010-conversation-view.md)). (was 0153)
- **Paginated Codex.** An opt-in first history request can receive a
  bounded, display-only preview before the authoritative response. On
  Unix a private SQLite checkpoint stores usage and turn summaries through
  the last complete rollout line. Reuse requires a matching source prefix,
  session, file path, reader binary and pricing revision. It shares the
  projection budget. The original provider store remains authoritative.
  A live viewer can reuse the older messages from a complete snapshot
  when the thread cursor advances. It rereads an overlapping suffix,
  falls back to a full window on ambiguity, and checks the entire window
  within the existing ten-second reconciliation cycle even if writes stop.
  During that check, compare a framed SHA-256 digest of each ordered
  prefix's source fields and fresh file-dependent preview output in the
  same SQLite transaction as the suffix. Reuse only on a complete match.
  This optimization has no role in receipt verification or control.
- **Client cache.** `view-cache-v1` keeps normalized records, not raw logs,
  scoped by network, source host and session. The recent cache of 200
  records is separate from older pages. Memory and disk are each bounded to
  64 MiB; the oldest entries are pruned at start on a blocking task. The
  daemon keeps no parse cache. Durable drafts use a kept suffix.
  (was 0117, 0153)
- **History never waits for the catalog.** History pages and live pushes do
  not wait on catalog work. A history page projects only the records it
  returns. (was 0142)

### 8. Desktop sidebars

These rules read the desktop apps' sidebars through the Accessibility engine
of [ADR 0006](0006-accessibility-control.md).

- **Exact row names.** A sidebar row matches a session only on one exact
  standalone title, a unique catalog title, a complete bounded label read
  and recognized metadata (pull request badges, running, SSH, offline).
  Composite metadata must rebuild the whole row name in visual order;
  substrings, nested controls and ambiguous rows never match. The exact
  session id is still checked before any draft. (was 0010)
- **Scans skip transcripts.** The session-list scan does not descend into a
  web area that resolves a conversation. It prunes conversation views only
  for an app whose profile sets `separate_conversation_views` (Claude yes,
  Codex no). (was 0056, 0080, 0091)
- **A vanished node retries.** A control scan that stops on a node read
  retries up to three walks (`SCAN_ATTEMPTS`) with short pauses. A refusal
  names the stop. (was 0056)

### 9. Desktop Chats directory

- **ChatGPT.** The ChatGPT app's own directory is read from
  `$CODEX_HOME/sqlite/codex.db` (or `codex-dev.db`), table
  `local_thread_catalog`, rows with `source_kind = 'chatgpt'` for the one
  registered account, excluding `conversation_origin = 'tpp'`. The read is
  read-only and includes WAL state. A revision stamp decides when rows are
  read again. Limits: 100,000 rows, 150 ms busy wait. More than one account
  or database is refused. Clients need `agent.chat.catalog.v1`. (fact
  document; no earlier record)
- **Title-only rows.** When Accessibility shows only a title, it resolves to
  a stable id only if the title is unique across all catalog rows. (fact
  document; no earlier record)
- **Claude.** The Claude app has no complete chat directory on disk. Muster
  keeps a fallback catalog in `musterd.db` metadata as versioned JSON. A
  complete sweep replaces it, deletions included. A partial scan never
  proves a deletion. A full sweep is due after ten minutes; a failed one
  backs off for one minute. (fact document; no earlier record)

## Alternatives

- **Named groups and native sections as views.** They duplicated the
  providers' own organization and confused the list. (was 0104, 0110, 0113)
- **Periodic full scans.** Their cost grows with every session on the Mac.
  Watcher paths give the same freshness. (was 0142)
- **A daemon parse cache.** The client caches normalized records; a second
  cache would double memory for the same data. (was 0117)
- **Raise the watch budget for every call.** Only watches need the
  forwarding budget; ordinary calls keep theirs. (was 0135)
- **Classify chats by title.** Titles are user-editable and repeat. (fact
  document)
- **Read Chromium Local Storage for ChatGPT.** It holds only the pages the
  app last loaded. (fact document)

## Consequences

- Lists stay bounded per device and provider, and a slow or failed member
  does not block the others.
- An idle daemon keeps no shared catalog build. A busy one builds once for
  all watching clients.
- A Claude chat renamed or deleted off screen is reconciled only by a
  complete sweep.
- The ChatGPT directory follows an internal app schema. An incompatible
  upgrade gives an explicit error, not a silent fallback.
- Section 8 belongs with the Accessibility engine. It stays here until
  [ADR 0006](0006-accessibility-control.md) takes it.

## Verification

- Identity and rows: `claude.rs`
  `navigation_identity_tests::a_conversation_without_a_cli_session_hides_no_other`;
  `catalog` and `muster-app-core/src/catalog.rs` tests for Pin, Recent and
  paging.
- Discovery: `viewer::tests::a_head_is_read_again_only_when_its_file_changed`;
  `polling_regressions::slow_poll_releases_catalog_and_cannot_overwrite_replaced_viewer`;
  `summary_state_is_the_state_of_the_summary`.
- Watches: `muster-app-core/src/update/tests.rs`
  `a_chat_names_its_offline_mac_and_rewatches_when_it_returns` and
  `a_watch_ended_before_state_reports_the_forwarding_error`;
  `muster-rpc` `silent_target_link_is_not_reused_after_a_cancelled_call`.
- Sidebars: `profile.rs` `only_separate_conversation_views_are_pruned`;
  `ax_engine/failure.rs` scan retry tests.
- Chats directory: `chat_catalog` tests over synthetic SQLite and WAL; the
  opt-in `inspect_local_catalog` test reads a real directory when
  `MUSTER_TEST_CATALOG_HOME` is set; `muster-app-core/tests/desktop_chats.rs`.
- Records: `render/block_kinds.rs` and the provider scan tests.
- Open: watch recovery on a physical phone, and sidebar matching on current
  app versions after each app update.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0010](archive/0010-native-sidebar-metadata.md) | Recognize bounded native sidebar metadata | In force: §8. Status words in row names added in [ADR 0006](0006-accessibility-control.md) (was 0224) |
| [0056](archive/0056-bounded-scans-skip-transcripts-and-retry-vanished-nodes.md) | Session scans skip transcripts; control scans retry a vanished node | In force: §8. Scoped composers amended in [ADR 0005](0005-desktop-writers.md) (was 0062) |
| [0075](archive/0075-claude-registry-entries-without-cli-session.md) | A Claude conversation without a CLI session hides no other | In force: §1 |
| [0080](archive/0080-session-list-scan-prunes-conversation-views.md) | The desktop session-list scan prunes conversation views | Amended by 0091: §8 |
| [0090](archive/0090-reuse-transcript-heads-between-rescans.md) | Reuse transcript heads between catalog rescans | In force: §4 |
| [0091](archive/0091-prune-conversation-views-only-where-separate.md) | Prune conversation views only in apps that expose them apart | In force: §8 |
| [0102](archive/0102-session-sections-hierarchy-search.md) | Native session sections, Claude hierarchy and conversation search | In force: §2, §6. Section views reversed by 0113 |
| [0103](archive/0103-visible-tabs-and-provider-aggregation.md) | Visible session tabs and provider aggregation | In force: §1, §2. Tab strip in [ADR 0010](0010-conversation-view.md) §7. Provider grouping reversed by 0104 |
| [0104](archive/0104-three-category-session-catalog.md) | Three-category session catalog | Amended by 0113: §2 (Section category removed) |
| [0109](archive/0109-uuid-session-refresh-and-permission-lifetime.md) | Reconcile session metadata by UUID and preserve permission lifetimes | In force: §1, §5 |
| [0110](archive/0110-native-groups-paging-and-session-entry.md) | Native groups, incremental catalog pages and fresh session entry | In force: §3, §5. Named groups reversed by 0113 |
| [0112](archive/0112-silent-native-catalog-read-failures.md) | Ignore native catalog read failures in the interface | In force: §3 |
| [0113](archive/0113-pin-only-session-catalog.md) | Show only Pin and the ordinary session list | In force: §2 |
| [0117](archive/0117-bounded-view-cache-and-empty-pin.md) | Bound the view cache on disk and drop an empty Pin | In force: §2, §7 |
| [0135](archive/0135-give-session-watches-the-forwarding-budget.md) | Give session watches the forwarding budget and report why they ended | In force: §5 |
| [0142](archive/0142-session-history-and-live-push-latency.md) | Keep session history and live pushes independent of catalog work | In force: §4, §7 |
| [0145](archive/0145-isolate-slow-subscriptions-and-bound-chat-entry.md) | Isolate slow subscriptions and bound chat entry history | In force: §5. Traffic classes replaced in [ADR 0002](0002-network.md) (was 0146); entry size replaced by turn pages in [ADR 0010](0010-conversation-view.md) (was 0160) |
| [0148](archive/0148-per-device-provider-catalog-pages.md) | Ten-session pages per device and provider | In force: §3 |
| [0151](archive/0151-session-reconciliation-and-retry-evidence.md) | Content-aware session reconciliation and retry evidence | In force: §5 |
| [0153](archive/0153-large-session-history-costs.md) | Bound repeated work for large session histories | In force: §7. Display window replaced in [ADR 0010](0010-conversation-view.md) (was 0159, 0160) |
| [0168](archive/0168-coalesce-session-catalog-updates.md) | Coalesce live session list updates | In force: §5 |
| [0170](archive/0170-session-provider-lookup.md) | Read the session provider without projecting its descendants | In force: §4 |
| [0172](archive/0172-passive-discovery-and-catalog-cost.md) | Bound passive discovery and reuse unchanged catalog projections | In force: §4 |
| [0175](archive/0175-codex-catalog-recency-cache.md) | Reuse per-thread message times during shared catalog discovery | In force: §4 |
| [0177](archive/0177-reuse-runtime-transcript-observations.md) | Reuse passive transcript observations and suppress identical runtime notifications | In force: §4 |
| [0178](archive/0178-consistent-session-list-rows.md) | Use one session row across providers | In force: §1 |
| [0267](archive/0267-catalog-failure-notices.md) | Preserve the cause and host of catalog failures | In force: §3. Windows notices: [ADR 0019](0019-windows-app.md) §5 |
| [0291](archive/0291-watch-recovery-and-terminal-setup.md) | Preserve session watch failures and distinguish terminal setup from creation | In force: §5. iTerm2 setup: [ADR 0015](0015-terminals.md) §2 |
| [0354](archive/0354-bound-claude-cli-titles.md) | Show the bound Claude session's custom title in the CLI catalog | In force: §1 |
| [0356](archive/0356-bound-sdk-catalog-rows.md) | Present one actionable row for a bound Claude SDK transcript | In force: §1 |
| [0366](archive/0366-session-list-activity-and-client.md) | Show one session activity and the originating client in the catalog | In force: §1 |
| [0382](archive/0382-chatgpt-desktop-client-label.md) | Name the ChatGPT app "ChatGPT Desktop" in session lists | In force: §1 |
| [0393](archive/0393-transcript-records-from-two-weeks-of-sessions.md) | Read the transcript records found in two weeks of real sessions | In force: §6 |
| [0416](archive/0416-history-and-desktop-format-compatibility.md) | Read every record current Claude Code and Codex stores keep | In force: §4, §6 |
| [0514](archive/0514-cheaper-catalog-projection-and-visibility.md) | Cheaper catalog projection and visibility for watching clients | In force: §4, §5 |

## Amendments

- 2026-12-29: Suppress identical CLI updates to avoid rebuilding all
  visible pages on every discovery tick. Verify idle rediscovery, title
  overrides, updated item bodies and binding-only changes in the native
  CLI catalog test.

- 2026-12-29: Scope transcript and queue polling to consumers so a catalog
  page cannot keep unrelated histories hot. Verify scoped, unfiltered
  and resumed watches in the idle history regression and paired reads.

- 2026-12-28 — Avoid repeatedly parsing unchanged older items during
  reconciliation. Validate ordered source rows and refresh file-backed
  previews before reuse. Compare with a cold projection after equal-size
  edits, timestamp and order changes, and preview creation or replacement.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-28. §§4 and 7 bound repeated history projection, reuse file
  recency across duplicate session IDs and index verified worker evidence.
  Shared database activity previously caused repeated full reads and
  catalog walks. Checked with synthetic SQLite edits, deletions, usage
  changes, idle wakeups, worker generations and child sessions. No
  installed daemon was changed.

- 2026-12-27. §7 gives Windows hosts the history index. It was limited to
  Unix until another platform offered the same proof of a source's
  identity, and a Windows file handle does. Without it a PC read a whole
  session file for every cold page. The same work fixed three readers there:
  Claude's Local Storage was always refused because a directory entry keeps
  the size of an open file from when it was last closed; a registry entry
  rewritten within one clock tick could stay cached; and an edited file did
  not open when the session folder had a verbatim prefix. Verified with the
  `muster-agent` tests on Windows; the running Claude app was not read.

- 2026-12-26. Prioritized recent roots and added a display-only checkpoint
  so the first list no longer depends on the full inventory. Verified
  restart, new and missing sources, title changes, current grants, task
  ownership, and cold and warm startup against a local session library.

- 2026-12-26. Added an optional catalog confirmation and an early Codex outline to reduce cold mobile waits. A source-checked usage index avoids recounting complete records across opens. Exercised changed catalog rows, a partial final record, same-length rewrites and a long thread replay.
