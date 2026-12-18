# ADR 0416. Read every record current Claude Code and Codex stores keep

- Date: 2026-12-09
- Status: Superseded by [ADR 0009](../0009-session-catalog.md) on 2026-12-18 (was: Accepted)
- Domain: session-catalog
- Renumbered from 0403 (main had taken 0396–0408 when this landed)
- Related: [0066](0066-native-codex-project-identity.md), [0297](0297-codex-background-project-picker.md), ADR 0415 (CLI stream frames)

## Context

The same audit that produced ADR 0415 compared what Claude Code 2.1.339,
Codex Desktop 26.1201 and Codex CLI 0.174 write to disk with what Muster's
history and desktop readers read, and which timeline block kinds the native
shells draw:

- Codex Desktop 26.1201 keeps its global state in
  `.codex-global-state.sqlite` (table `settings(scope, key, value)`, JSON
  text values) and stops writing `.codex-global-state.json` once migrated.
  The queue, project sections, places and native create still read only the
  JSON, so on a migrated install they saw stale or no projects and queued
  follow-ups.
- Claude Code writes `<synthetic>` assistant records (API errors, "No
  response requested."), `system`/`local_command` records, compact summaries
  whose preamble is not English, `TaskCreate`/`TaskUpdate` calls and
  `relocated` records. The transcript reader showed the first as model
  replies, dropped the command output, misread the summaries, showed each
  task call as a raw tool row, and moved the session on every `relocated`
  record.
- Codex history items `collabAgentToolCall`, `imageGeneration` (whose
  base64 `result` exceeded the 1 MiB row limit), `plan`,
  `enteredReviewMode`/`exitedReviewMode` and some `webSearch` shapes were
  shown as "<tool> null", dropped or unsupported.
- Codex rollouts record `item_completed` events and code-mode `exec`
  custom tool calls; the rollout reader showed the `exec` script and never
  the structured items, and namespaced tool names lost their namespace.
- The core emits ten top-level `ChatBlock` kinds and four kinds inside a
  `working` block. Apple draws all of them; the Android, HarmonyOS and
  Windows shells drew several as plain messages or not at all (reasoning,
  diff, notice, provider card, admitted send, compacted context).

## Decision

- **Codex global state** (`muster-agent/src/codex_global_state.rs`): one
  read-only reader returns `(scope, key) → Value`. The SQLite store wins: it
  is opened read-only with a 250 ms busy wait and read in one transaction.
  The JSON answers a scope only when the store is absent, has no `settings`
  table, or has no row in that scope (not yet migrated). Precedence is per
  scope, so a key the app deleted after migrating never returns from stale
  JSON. A locked, malformed or oversized store is an error, never a silent
  fallback. A stamp of each file's (mtime, length) plus the SQLite change
  counter caches reads; `codex.rs` watches the store, its `-wal` and the
  JSON. `queue.rs`, `sections.rs`, `places.rs` and
  `muster-platform/src/macos/native_create.rs` read through it.
- **Claude transcripts** (`claude.rs`, `jsonl.rs` hooks):
  - A `<synthetic>` API error is a System line `API error: <detail>`
    (prefix removed, whitespace collapsed, clipped to 300 characters);
    "No response requested." is hidden. Either still ends the turn and is
    never the turn's final reply.
  - `system`/`local_command` records become a "Command" tool result with
    ANSI stripped.
  - `isCompactSummary` marks a message phase `summary`, whatever its words.
  - `TaskCreate`/`TaskUpdate` calls fold into one plan card (the same
    `claude_cards::PLAN` card as `update_plan`), keyed by task id, at most
    100 tasks. A failed `TaskUpdate` stays a normal tool row.
  - A `relocated` record moves the session's directory only when its
    `relocatedCwd` is absolute and differs from the current one.
- **Codex history** (`codex_history.rs` `project_all`): `collabAgentToolCall`
  shows its tool, prompt, agent count and each agent's status;
  `imageGeneration` shows its outcome and revised prompt, and a preview only
  from a saved file under `codex::home()/generated_images`; `plan` is
  assistant text in phase `plan`; review-mode items are "Review started" /
  "Review finished"; `webSearch` falls back through query, action query,
  queries, URL and action type. The row reader removes `$.result` from
  `imageGeneration` rows before the size check.
- **Codex rollouts** (`codex.rs` hooks, `jsonl.rs` reader): `item_completed`
  events are converted to the app-server `ThreadItem` shape and shown
  through `project_all`; messages, reasoning and outputs the rollout already
  shows are not repeated. Once a turn has items, code-mode `exec` calls and
  their outputs are hidden (a turn without items keeps them). Tool names
  show as `namespace.name`.
- **Shells** (Android, HarmonyOS, Windows): each shell maps every core block
  kind to a deliberate presentation. Rust still decides kinds, titles and
  defaults.
  - Android and HarmonyOS: reasoning is a folded row; a diff is one card per
    file with counts, opening to Rust's bounded lines; notices, provider
    cards and admitted sends are drawn; an unknown kind falls back to a
    message.
  - Windows: compacted context prints one "Context compacted" line, folded
    behind a steps-menu toggle; a notice prints its title once.
- **Contract test** (`muster-app-core/src/render/block_kinds.rs`): feeds
  synthetic sessions through `render::session_timeline` across record kinds,
  roles, phases, tool names, modes, session states, work stubs and every
  admitted-send state, and asserts the emitted kinds equal the listed
  top-level and working-child kinds exactly. Shell tests copy those lists.

## Alternatives

- Read the SQLite store row by row with JSON fallback per key: rejected,
  because a key the app deleted after migrating would come back from the
  stale JSON.
- Fall back to the JSON when the store is locked: rejected for the same
  staleness reason; a brief wait and an error are safer than wrong projects
  or queues.
- Keep `<synthetic>` records as assistant messages: they are not model
  output and would read as the model's answer.
- Let each shell draw unknown kinds generically without a contract test: a
  new core kind would then reach users unstyled without anyone noticing.

## Consequences

- Migrated Codex Desktop installs show their projects and queued follow-ups
  again; older installs keep working from the JSON.
- `thread-workspace-root-hints` now lives under `electron-owner-value:` keys
  in current stores; those keys are not read yet.
- The `app.proto` comment on `ChatBlock.kind` still lists eight kinds
  (`provider_card` and `admitted_send` are missing); fixing it needs a
  regenerated `app.pb.swift`.
- New English shell strings for localization (ADR 0412): "Preview
  shortened" (Android, HarmonyOS); "Context compacted", "Show compacted
  context", "Hide compacted context" (Windows).
- Android and HarmonyOS show an admitted send's title without Apple's
  failure colouring.

## Verification

- Source tests (`muster-agent`, `muster-platform`, `muster-app-core`):
  - The global-state module with SQLite only, JSON only, both (SQLite wins)
    and an unready store. Queue, sections and places tests run against both
    stores.
  - `synthetic_replies_are_notices_that_still_end_the_turn`,
    `local_command_records_show_their_output`,
    `a_compact_summary_is_compact_context_whatever_its_words`,
    `claude_code_tasks_are_one_plan_card`,
    `a_relocated_session_follows_its_new_directory`.
  - Codex history kinds, including an `imageGeneration` row over 1 MiB, and
    `generated_image_previews_stay_under_their_folder`.
  - `completed_items_replace_code_mode_exec_and_name_namespaced_tools`.
  - The block-kinds contract test, which fails when a listed kind is
    removed.
- Build Mac (m4mini, native macOS), each half on its own branch before
  merging:
  - `cargo clippy -p muster-agent -p muster-platform --tests -D warnings`
    and `cargo test -p muster-agent -p muster-platform -p muster-app-core`
    passed.
  - HarmonyOS `node --test tests/` passed. The ArkTS build passed only with
    Command Line Tools 26 and a local rename in `VoiceSettings.ets` that
    origin/main also needs (not part of this change).
  - Windows `dotnet build WindowsWorktree.csproj`: 0 warnings, 0 errors.
- Windows follow-up: `a_relocated_session_follows_its_new_directory` used a
  Unix directory, which is not absolute on Windows, so the record was
  rightly ignored there. The test now writes an absolute directory for the
  platform and also checks that a relative one is ignored.
- Not run:
  - The merged branch as a whole (the main session builds and tests the
    combined changes).
  - Android build and tests (no Android SDK on the build Mac).
  - Windows tests (need Windows).
  - Linux container checks (the container service was down).
  - Tests against real Codex or Claude stores, and installed-app or
    paired-device acceptance.
- GitHub Actions is disabled for this repository, so no GitHub CI ran.
