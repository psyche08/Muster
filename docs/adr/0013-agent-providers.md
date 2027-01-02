# ADR 0013: Agent providers

- Date: 2026-12-18
- Status: Accepted
- Domain: providers
- Fact document: [AGENT_INTERFACE.md](../AGENT_INTERFACE.md)
- Related: [ADR 0005](0005-desktop-writers.md), [ADR 0006](0006-accessibility-control.md),
  [ADR 0007](0007-native-desktop-sessions.md), [ADR 0008](0008-native-cli-sessions.md),
  [ADR 0009](0009-session-catalog.md), [ADR 0010](0010-conversation-view.md),
  [ADR 0011](0011-orca.md), [ADR 0012](0012-deepseek-harness.md)

## Context

Muster works with several agent providers. A provider can be a desktop app
(Codex in the ChatGPT app, Claude Code in the Claude app, DeepSeek Harness,
Orca), a command-line agent that Muster runs itself (Codex CLI, Claude Code
CLI), or a provider's cloud. Each one reaches its sessions in its own way.
Adding a provider used to mean editing provider matches in many crates.
Turn footers need a price for each model, and the menu shows each
provider's subscription quota.

This record consolidates the archived records listed under "Records it
replaces". It owns what a provider is, how a session finds its route, turn
prices and quota. Prompt delivery is [ADR 0005](0005-desktop-writers.md),
Accessibility control [ADR 0006](0006-accessibility-control.md), native
session creation [ADR 0007](0007-native-desktop-sessions.md), CLI sessions
[ADR 0008](0008-native-cli-sessions.md), the catalog
[ADR 0009](0009-session-catalog.md), and the conversation view with its turn
footers [ADR 0010](0010-conversation-view.md).

## Decision

### 1. One provider registry

- **One table.** `muster_core::apps` is the only list of providers. `APPS`
  holds the desktop apps (Codex, Claude, DeepSeek Harness, Orca) with their
  bundle ids, signing requirements and labels. `NATIVE_CLIS` holds the CLIs
  Muster runs (`codex-cli`, `claude-cli`). `providers()`, `provider()`,
  `provider_group()` and `source_label()` answer every lookup. No other
  crate keeps its own list. (was 0341, 0447)
- **Stable wire names.** The CLI group keeps the historical name `orca`
  (`CLI_GROUP`) and the label "CLI". It means Muster's own CLI sessions, not
  the Orca app. The scope `agents:orca` and the mode strings `code`, `chat`,
  `cloud`, `cli`, `sidechat` and `orca` are wire and storage values and do
  not change ([ADR 0008](0008-native-cli-sessions.md)). (was 0341)
- **Profiles as data.** Each desktop app has a profile,
  `muster-agent/profiles/<provider>.toml`. `build.rs` compiles the profiles
  into statics and refuses a profile strategy that no app uses.
  `model::Provider` is a handle to its profile, so code asks the profile
  instead of matching on a provider name. (was 0341, 0447)
- **Code where data is not enough.** Behaviour a profile cannot express
  sits behind `AppDriver`, a trait private to `muster-agent`, registered in
  `provider/drivers.rs`. Differences in transcript records sit in
  `jsonl::Hooks`. (was 0341)
- **Adding a provider** touches only: its `muster_core::apps` entry, its
  profile, an optional driver and its line in `provider/drivers.rs`, an
  optional resolver in `muster-platform`, and fixtures with device
  acceptance per [ADR 0006](0006-accessibility-control.md). It needs no edit
  to `service/*`, `musterd::handler`, `muster-app-core` or a shell.
  (was 0341)

### 2. Session references and routes

- **One id grammar.** A session id parses once into
  `session_ref::SessionRef`: `App` (the app's own id), `Chat`
  (`<provider>-chat-<key>`), `Cli` (a CLI provider or the legacy `orca:`
  namespace), `Cloud` (`cloud:<provider>:<remote>`) or `SideChat`
  (`btw:<parent>:<child>`). A malformed id is an app session. (was 0341)
- **Typed capabilities.** `muster_agent::route::Capability` names what a
  session can do: send, respond, interrupt, questions, queue, files, model
  options, organize and inspection. A profile declares its capabilities;
  the daemon refuses an undeclared operation before any lock or ledger
  entry. (was 0093, 0341)
- **CLI workspaces.** The registered native CLIs offer `Files` through
  their session route. The daemon resolves the working directory through
  the owning runtime under [ADR 0008](0008-native-cli-sessions.md).
  Generic CLI routes have no such capability. No new grant is created.
- **One route per operation.** `Route` is Accessibility, Plugin (Muster's
  plugin inside the app, or the app's own runtime), Cloud or Cli.
  `SessionRoute::route_for` picks the route for one capability.
  `AgentService::route` resolves a session once, when the operation is
  dispatched. (was 0093, 0341)
- **No silent switch.** A route that is unsure whether an app mutation
  happened never retries it on another route. The fallback rules for a
  prompt are [ADR 0005](0005-desktop-writers.md). (was 0093)
- **Desktop app, CLI and cloud stay distinct.** A desktop session is not
  replaced by a CLI session, and a provider without a host API is not shown
  as if it had one. (was 0093)
- **Creation.** `route::creatable()` lists the providers a client offers
  for a new session, in the order each driver ranks itself: Claude, Codex,
  then Orca. A host also creates a DeepSeek Harness session on a direct
  request and from the Multica workbench, which no client offers in that
  list ([ADR 0012](0012-deepseek-harness.md) §4). How a session is created
  is [ADR 0007](0007-native-desktop-sessions.md) and
  [ADR 0008](0008-native-cli-sessions.md). (was 0341)

### 3. Removed apps stay inert

- CatDesk support is removed, with its profile and its five engine
  strategies. (was 0447)
- A stored policy or roster entry for a removed app stays as it is and does
  nothing. Muster does not rewrite the owner's policy or a signed roster.
  The access editor shows a held scope under its own name, so an admin can
  turn it off; `muster policy --ax-remove` or Settings clears a stale
  allowlist entry. (was 0447)
- A catalog row from a removed or unknown provider shows by name. Every
  operation on it is refused, one request at a time. (was 0447)

### 4. Turn prices

- **Bundled catalog.** Shared Rust bundles `usage-prices.json` and
  `usage-price-tiers.json` in `muster-agent/src`.
  `scripts/refresh-usage-prices.py` regenerates them from one reviewed
  ccusage revision. The bundle keeps the last rates of delisted model ids
  that old transcripts still name. It holds the context tiers and the Fast,
  Flex and Ultrafast speed multipliers. (was 0210)
- **Pricing rules.** A recorded per-request cost wins. Otherwise each
  request is priced at its own context tier and speed. An unknown model or
  tier is "unavailable", never free. Reading a session never fetches prices.
  How a turn's usage is collected and shown is
  [ADR 0010](0010-conversation-view.md). (was 0210)
- **Swappable catalog.** `muster_agent::price_catalog` holds the catalog in
  use. `install` accepts a new one only when every model prices input and
  output, rates are finite, positive and at most 10,000 USD per million
  tokens, tiers have a size, speed multipliers are in (0, 100], the date is
  ISO, a revision is named, the table has at least half as many models as
  the bundle, the date is not older than the bundle's, and the revision
  differs from the one in use. (was 0390)
- **Daily refresh.** Desktop and server daemons refresh the catalog in
  `musterd/src/price_refresh.rs`. Phones price with the bundle. The first
  check waits a random 1 to 10 minutes after start, then runs every
  24 hours. A failed check retries after one hour. Sleeps are at most one
  hour, so a Mac that slept through the due time checks soon after it wakes.
  A response over 4 MiB is refused. TLS uses the platform verifier.
  (was 0390)
- **Source.** The daily source is the public CC Switch model price table.
  Muster downloads it as text and runs none of it. It parses only the seed
  table, six strings per row, and requires both `gpt-` and `claude-`
  models. It keeps Muster's own context tiers and speed multipliers, and
  names the revision by a SHA-256 digest. A malformed table, or a changed
  upstream layout, leaves the previous rates in place. The displayed date is
  the date of the imported snapshot. (was 0500, which replaced the source
  in 0390)
- **Cache.** The last download is kept as `usage-prices.json` beside the
  store. A restart prices with it at once, and offline history never waits
  for the network. Cached projections carry the catalog revision in their
  key. (was 0390)
- **Opt-out.** `musterd --no-price-refresh` or `MUSTER_PRICE_REFRESH=off`
  keeps the bundled catalog. (was 0390)

### 5. Subscription quota

- **What is shown.** The menu shows each provider's subscription windows:
  the share used and the reset time. It never derives them from token cost
  or from a window's position. (was 0500, 0513)
- **Local observations.** The menu reads the latest Codex `token_count`
  event that carries `rate_limits` in this Mac's session files. When the
  owner pipes Claude Code's status line through
  `scripts/claude-statusline.py`, it also reads the two windows that filter
  writes. The filter forwards its input unchanged and stores only the two
  numeric windows in a private file. Expired values are ignored. (was 0500)
- **CLI probes.** `muster-agent::provider_quota` asks each provider's own
  CLI, under the CLI's own sign-in. Muster reads no provider token.
  - Claude: `claude` in print mode with stream JSON,
    `--safe-mode --no-session-persistence`, and the `get_usage` control
    request.
  - Antigravity: `agy usage --output-format json`, only when its help lists
    `usage`.
  - Grok: `grok usage --json`, only when its help lists `usage`.

  A probe sends no prompt and starts no saved conversation. It has 30 s and
  1 MiB of output. (was 0513)
- **Timing.** A probe runs only when the menu panel opens and the last
  answer is due: after 10 minutes for Claude, whose usage endpoint refuses
  frequent reads, and 5 minutes for the others. A missing CLI is asked again
  after one hour, a failed one after 10 minutes, and its earlier answer
  stands meanwhile. The latest observation of a window wins, from any
  source; expired windows are dropped. (was 0513)
- **Local only.** The probes run from the menu reader in `muster-app-core`,
  not in the daemon, so other devices never see the windows. (was 0513)

## Alternatives

- **One enum variant per app.** Exhaustive matches catch omissions, but
  every new app then edits the model, the service and every caller. The
  capability matrix test gives the same signal as data. (was 0341)
- **Send capabilities on the wire now.** An old client would ignore the
  field and a new client would need a fallback for old daemons, so both
  tables would exist anyway. Deferred. (was 0341)
- **Replace desktop operations with the CLI.** It changes the session and
  its owner. (was 0093)
- **Require the same features from every provider.** It cannot create a
  missing host API, and it would show reduced behaviour as parity.
  (was 0093)
- **Keep removed-app code dormant, or rewrite stored data at load.**
  Dormant code goes untested. Rewriting changes the owner's policy without
  their action and cannot change a signed roster. (was 0447)
- **Fetch prices while reading sessions.** History would then depend on the
  network. (was 0210, 0390)
- **Fetch the full models.dev or ccusage catalog daily.** It is large,
  skips the repository's review and supplements, and would need the import
  script reimplemented in Rust. (was 0390)
- **Call provider billing endpoints directly.** Muster would have to read
  another app's OAuth tokens and depend on private endpoints. (was 0513)
- **Run quota probes in the daemon.** Other devices could then read the
  windows. (was 0513)

## Consequences

- A new provider is mostly a profile and a registry entry. The shells and
  the service do not change.
- Some exclusions by session mode still live in `muster-app-core`, and
  clients still learn capabilities from advertised services rather than
  from the session. These were open when the registry landed; they were not
  re-checked for this record.
- New models and changed rates reach installed desktops within a day,
  without a release. A change in the CC Switch layout stops refreshes until
  the parser is updated. The bundle still prices offline and on phones.
- Quota needs a provider CLI or a local observation. A provider with
  neither shows no remaining share.

## Verification

- Registry and routes: `profile::tests::profiles_cover_the_registry`
  (`muster-agent/src/profile.rs`); `session_ref` tests such as
  `every_id_form_has_one_domain` and `malformed_ids_are_app_sessions`;
  `route` tests such as `creation_is_offered_in_claude_codex_then_orca`,
  `an_app_session_offers_what_its_profile_declares`,
  `the_cells_the_daemon_refused_before_are_still_refused` and
  `a_removed_provider_is_unknown_and_refused_per_request`.
- Removed apps: `policy::tests::a_removed_app_left_in_a_stored_policy_and_roster_is_ignored`
  (`muster-core/src/policy.rs`) and
  `access::tests::every_held_scope_appears_once_and_nothing_else_is_on`
  (`muster-app-core/src/access.rs`).
- Prices: `price_catalog` tests
  `a_newer_download_adds_models_and_keeps_bundled_ones`,
  `older_or_implausible_downloads_are_not_installed`,
  `cc_switch_seed_is_strict_and_preserves_other_models` and
  `the_bundled_tables_pass_the_download_checks`; `price_refresh` tests
  `checks_are_a_day_apart` and `a_missing_or_corrupt_cache_checks_at_once`.
  The ignored test `the_published_tables_download_and_validate` fetches the
  live table.
- Quota: `muster-app-core/src/update/menu_bar/subscriptions.rs` tests
  `windows_come_from_the_provider_not_position_or_token_cost`,
  `probes_are_claimed_once_and_answers_stand_until_due` and
  `merged_windows_keep_the_latest_observation_in_provider_order`. The
  ignored `provider_quota` test `installed` runs the CLIs on the machine.
- Open: the menu's quota rows on an installed Mac, and the Claude status
  line filter with a real Claude Code (tested with synthetic input only).

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0093](archive/0093-app-and-cli-capability-control-design.md) | Separate App and CLI sessions in a capability-based control design | In force: §2. The Accessibility state machine it proposed is [ADR 0006](0006-accessibility-control.md) |
| [0210](archive/0210-refresh-turn-pricing.md) | Refresh the offline turn pricing catalog | In force: §4 |
| [0341](archive/0341-provider-registry-and-session-routes.md) | One provider registry, typed session routes, and a provider-neutral agent service | In force: §1, §2. CatDesk parts reversed by 0447 |
| [0390](archive/0390-daily-price-catalog-refresh.md) | Refresh the turn price catalog daily on desktops | In force: §4. Source amended by 0500: CC Switch instead of this repository's tables |
| [0447](archive/0447-remove-catdesk-support.md) | Remove CatDesk support | In force: §1, §3 |
| [0513](archive/0513-provider-quota-through-provider-clis.md) | Provider quota through the provider CLIs | In force: §5 |

## Amendments

- 2026-12-31. Declare the existing workspace reads on the native CLI
  capability set (§2). Verify both registered providers, generic CLI
  exclusion and matching session identities in the AppCore projection.

- 2026-12-21: §2 said `route::creatable()` lists the providers that can
  create a session, which left out DeepSeek Harness: ADR 0012 §4 has a host
  create one on a direct request and from the Multica workbench. §2 now says
  the list is what a client offers for a new session and points to ADR 0012
  for DeepSeek Harness. Verification now names the route test by its
  current name. No behaviour changed; verified against
  `route::creatable`, `musterd/src/native_create.rs` and the
  `creation_is_offered_in_claude_codex_then_orca` route test.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.
