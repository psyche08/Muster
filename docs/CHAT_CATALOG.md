# Session catalog

Decisions: [ADR 0009](adr/0009-session-catalog.md).

> Privacy note: operational identities in this record are anonymized examples; see [public content policy](PUBLIC_CONTENT.md). Technical outcomes and acceptance limits are unchanged.

This document describes how a daemon lists the sessions it can see and how
clients page, search and watch those lists. It has two parts: the agent
session catalog (desktop app sessions and Muster's CLI sessions) and the
desktop Chats directory (the ordinary chats of the ChatGPT and Claude apps).
How an opened session is rendered is in
[CONVERSATION_WORKBENCH.md](CONVERSATION_WORKBENCH.md). The provider
registry and session routes are in [AGENT_INTERFACE.md](AGENT_INTERFACE.md).

## Agent session catalog

### Sources

- Claude Code sessions are JSONL transcripts in the provider's project
  directories. Claude CLI sessions run by Muster have a journal that names
  the bound Claude session, so the row takes that session's custom title. A
  bound Claude SDK transcript and its CLI entry form one row.
- Codex sessions are JSONL rollouts, `.jsonl.zst` rollouts read through
  ruzstd, or paginated threads in `state_5.sqlite` and
  `thread_history_1.sqlite`. Titles prefer the latest
  `session_index.jsonl` record. The queue, project sections and places read
  Codex Desktop's global state from `.codex-global-state.sqlite` when
  present (it wins per scope), else from the JSON file.
- DeepSeek Harness and Orca sessions are read through their own adapters
  ([ADR 0012](adr/0012-deepseek-harness.md), [ADR 0011](adr/0011-orca.md)).
- Muster's CLI sessions come from their journals
  ([ADR 0008](adr/0008-native-cli-sessions.md)).

Each provider's transcript format is read through its profile and hooks in
`muster-agent`. The records Muster understands are listed in
[ADR 0009](adr/0009-session-catalog.md) §6;
every shell maps every block kind, which
`muster-app-core/src/render/block_kinds.rs` tests.

### Discovery

The host keeps up to 20 recent independent roots each for Codex and Claude
in the private SQLite file `history-index/catalog/first-page.sqlite`. The
256 KiB checkpoint contains provider roots, relative source paths, IDs,
titles, message times and pin flags. Cached labels have unknown activity
and no controller, working directory, messages or children. The host drops
missing sources and rejects a malformed checkpoint or changed provider
roots. Other providers continue to supply their own live rows.

A catalog-only watch can display these read-only labels before discovery
finishes. The host checks current grants and task ownership before counting
or sending any rows. Remote viewers still need a connection. Opening a saved
row waits up to two seconds for discovery and then goes through ordinary
live session authorization. No action or history request uses the checkpoint
as evidence of access.

The first pass reads the saved sources and Codex's paginated store. Where
there is no cache or store, file modification times prioritize a small batch
of active rollouts and top-level Claude project files. Provider readers still
decide membership and order. A complete background inventory catches additions,
renames and deletions from the time the daemon was stopped. File notifications
then refresh affected paths. Only one discovery runs at a time. File I/O runs
on the blocking pool while live polling of watched sessions continues.

The daemon reuses work for unchanged inputs.

- transcript heads are cached by modification time and size
  (`viewer::HeadCache`);
- discovery keeps per-path message time and child state for competing
  segments until their files change or disappear. A verified runtime
  observation matches file paths and Codex rollout IDs in one catalog pass,
  then finds direct children without projecting the whole session list.
- process signatures are cached by PID, launch time and code identity;
- Codex message times are cached per thread and reconciled once a minute;
- unchanged display rows and transcript-derived activity are reused, and a
  notification is published only when something changed.

Looking up a session's provider (`session_provider`) or a child's state
(`summary_state`) does not project the session's descendants.

### Rows

A row is identified by device, provider and native session id. It shows
the title, one activity, the source and its device, the last message time,
the working directory and an excerpt. Recency comes from message times. The
activity is, in order: a pending request, working or a live process
(active), then the CLI's persisted last-turn outcome. Rows from the ChatGPT
app's Codex mode carry the client label "ChatGPT Desktop".

### Sections, pages and search

Shared Rust projects two sections: Pin, from the provider's own pinned
state, and Recent. An empty Pin is dropped unless it has a count, a
continuation or a pending page. Claude child sessions travel with their
root.

Each page holds up to ten root sessions per device and provider
(`catalog::PAGE_SIZE`), shared by Pin and Recent. Load more advances every
cursor. The all-devices view orders rows by recency and labels each with
its origin.

Codex Cloud is read 20 tasks a page, following its cursor for at most five
pages, without repeated task IDs and within the 50-task listing bound. A
repeated cursor fails that listing and keeps the last good catalog.

Search runs on the host in Shared Rust. It matches titles and message text,
returns bounded snippets, uses the same sections, and says when coverage is
partial.

### Live updates

A client that shows a catalog holds a catalog watch. While any watch is
open, the daemon keeps one shared build (`AgentService::watched_catalog`)
and rebuilds it only after a list change, a state change or a lag. Each
client projects it through its own visibility pass, which reads the
Multica owner set once and asks each provider's grant once. A watch sends
at most one changed page every five seconds after startup. The first live
page and grant or ownership changes bypass that delay.

A session watch waits the connect timeout plus 3 s (`WATCH_START`) for its
first event. When it ends early, the client reports the call's own error.
Retries back off to 8 s and reset to 1 s after a watch stayed live for
30 s. An offline member is named in the conversation, which watches again
when the member returns.

### History pages and caches

History pages are requested with exclusive `before_id` proofs. Each cached
range is checked against ID indexes and SHA-256 checkpoints for its source
generation and reset when the source changed across the gap. On Unix the
daemon keeps a SQLite projection index for JSONL sources, bounded to
128 MiB and bound to the source's identity, size and times, the binary and
the schema. It also stores each completed turn's work span, which the
conversation view's turn pages use.

A catalog-only watch can send `catalog_digest` for its cached first page.
The host applies all visibility rules before returning `catalog_confirmed`
for an exact SHA-256 match of the serialized page. Only client-stamped
top-level host names and IDs are excluded. A miss returns the live snapshot.
The viewer waits at most 3 ms for the concurrent disk read once connected.

For paginated Codex threads, a cold initial outline request may opt into
`agent_history_preview`. Its bounded read considers up to 256 recent items
and 2 MiB of item text. Full history and token accounting follow on the same
call. The private usage index under `history-index/codex` checkpoints each
MiB of complete rollout lines, including progress on an unfinished turn.
It verifies the SHA-256 digest of the consumed prefix on reopening, resumes
at the saved byte offset after an append and rejects a changed prefix.
Compressed rollouts use their existing reader.

An open Codex SQLite viewer reuses the older part of a complete projection
when its cursor advances. It rereads the last 64 rows of the snapshot
plus new rows, with a limit of 256 rows and 8 MiB of measured item text.
A cursor rollback, changed prefix row count, ambiguous split, duplicate
message identity across the split or exceeded budget triggers the normal
10,000-row, 64 MiB window. The ten-second reconciliation includes the
last write even when the store goes quiet. It reads every older row in
order in the same transaction as the suffix. A memory-only SHA-256 digest
covers the turn, item identity, projected JSON, item type, timestamp,
ordinal and independently refreshed preview output. A missing or changed
digest requires a full projection. A verified window tracks its UTF-8
byte count separately from the character limit applied on projection.
Usage is placed by turn across the split. The old messages stay in place
only if the recomputed summaries match their previous positions and
contents. After three seconds without a read, a Codex history viewer
needs a watch on that session or an unfiltered message subscriber to
continue polling. A catalog watch, an unrelated watch and an attached
controller alone leave its stamp unconsumed until the next request or
subscription. Discovery and provider receipts continue independently.
The owned CLI runtime reuses the item summary only on its own exclusive
SQLite connection while the total change counter is unchanged. Session
fields, title overrides and Claude bindings are projected again. An
unchanged CLI discovery or identical watched snapshot sends no redundant
catalog event. Queue events likewise follow the receiving sessions. Explicit queue
reads continue to query the source on demand.

The client keeps `view-cache-v1`: normalized records scoped by network,
source host and session, with a recent cache of 200 records apart from
older pages. Memory and disk are each bounded to 64 MiB. History pages and
live pushes never wait for catalog work.

### Failures

A failed native metadata read keeps the last complete list and is not shown
as an error. A catalog or search failure the user sees names the member and
the reason.

## Desktop Chats directory

The desktop apps' ordinary chats are listed separately from their coding
sessions, in the Chat tab ([CONVERSATION_WORKBENCH.md](CONVERSATION_WORKBENCH.md#desktop-chat-mode)).
`muster-agent::chat_catalog` owns source validation, filtering, identity
resolution and cache merge rules; `musterd` orchestrates reads and
persistence. `muster-app-core` supplies the provider order (`codex`,
displayed as ChatGPT, then `claude`) and the initial selection. The SwiftUI
picker renders that ordered field.

### ChatGPT source

- `$CODEX_HOME/sqlite/codex.db` (production) or `codex-dev.db` (other build
  flavors). The app's bootstrap chooses these file names.
- `local_thread_catalog` holds `host_id`, `thread_id`, `display_title`,
  `source_kind`, `conversation_origin`, `source_recency_at`,
  `source_created_at`, `observation_sequence`, `missing_candidate` and other
  metadata. It is the app's persisted directory of local Codex threads,
  ChatGPT chats and cloud Work sessions.
- The app registers account-specific `chatgpt` hosts in
  `local_thread_catalog_hosts`. `local_thread_catalog_sync_state` records
  `initial_build_complete`, the update watermark and the full
  reconciliation time. `local_thread_catalog_metadata.catalog_revision`
  changes in the same transaction as visible catalog changes. The app's own
  synchronization supplies freshness; reading the file does not request a
  cloud synchronization.
- The app treats `conversation_origin = 'tpp'` as a task. Muster requires
  `source_kind = 'chatgpt'` for the registered account and excludes `tpp`.
  `cli` and `vscode` rows are not chats. Titles never classify rows.
- Chromium Local Storage also holds `codex.chatgpt-conversations`, but only
  the pages the app last loaded. Neither it, IndexedDB nor HTTP cache blobs
  serve as a complete directory.
- `state_5.sqlite` and `session_index.jsonl` index Codex sessions, not
  ordinary chats. Claude's local `claude-code-sessions` files concern Code
  sessions too. No complete on-disk directory of ordinary Claude chats is
  known, so Claude keeps its Accessibility history adapter.

### ChatGPT reads

ChatGPT's database is opened with `SQLITE_OPEN_READ_ONLY` in a transaction,
including WAL state: never `immutable`, and no migrations, writes or
checkpoints. Each request checks account registration, completeness and
the revision, and reads rows again only when that stamp changes. The stamp
also includes the path and modification time, so a replaced file is read
again. A changed snapshot replaces the projection, which covers additions,
title and order changes, explicit deletion and `missing_candidate` changes
without watermark gaps. There is no row-level tombstone feed, so a changed
revision causes a bounded snapshot read.

The database is already the durable full directory: a Muster restart reads
it again without paging history through Accessibility. An incomplete
initial build is reported as a subset. The reader refuses a missing or
unsupported schema, more than one database candidate, or more than one
registered ChatGPT account; it never picks an account by title or merges
accounts. A source error clears identity aliases. Limits: 100,000 rows and
150 ms of SQLite busy wait. This is an internal app schema, so an
incompatible upgrade gives an explicit error rather than an untyped
Accessibility fallback.

A client probe already returns this directory, so ChatGPT needs no second
`full_history` call. Clients require `agent.chat.catalog.v1` from the daemon
before accepting ChatGPT rows, and client cache keys are versioned. Opening
a listed ChatGPT id that the running daemon has not bound refreshes the
source and rejects removed or non-chat ids before navigation. Active chats
keep their Rust-owned identity, including a new chat not yet synchronized
to SQLite, and their Accessibility guards still apply.

When Accessibility shows only a title, it resolves to a stable id only if
that title is unique across all catalog rows, Codex and Work included.
Duplicate titles cannot be opened through that title-only surface; full
Accessibility navigation may still be needed for an off-screen
conversation.

### Claude fallback catalog

Claude's full chat list is kept in `musterd.db` metadata as versioned JSON.
The first load scans history; later refreshes merge visible rows by id,
update titles and current flags, and keep unseen older rows. A complete
successful sweep replaces the list, deleting absent entries and allowing an
empty result. A partial or failed scan never proves a deletion. A full
sweep is due after ten minutes and runs on the next requested refresh; a
failed or incomplete one backs off for one minute. A corrupt or
version-mismatched cache is rebuilt, and a clock rollback cannot postpone
the rebuild forever. Incomplete scans and cached incremental views show
their limitation. Renames and deletions off screen, and title-only
identities, are reconciled only by a complete sweep. Muster makes no claim
of real-time cloud updates or immediate account-switch detection for this
provider.

## Verification

- Synthetic SQLite and WAL tests in `chat_catalog` cover source
  discrimination, misleading titles, duplicate-title navigation, revision
  reuse, additions, renames, deletion, missing candidates, partial builds,
  account ambiguity, schema loss and restart.
- Cache tests cover incremental upserts, complete-snapshot deletion,
  persistence, corrupt recovery and retry timing.
- `muster-app-core/tests/desktop_chats.rs` covers ChatGPT ordering and
  default, provider retention, no second history call and refusal of older
  untyped servers.
- The opt-in read-only test `inspect_local_catalog` reads a real ChatGPT
  directory when `MUSTER_TEST_CATALOG_HOME` names it. It sends no prompt.
- Catalog, watch and history tests are listed in
  [ADR 0009](adr/0009-session-catalog.md#verification).
