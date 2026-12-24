# ADR 0341: One provider registry, typed session routes, and a provider-neutral agent service

- Date: 2026-11-27
- Status: Superseded by [ADR 0013](../0013-agent-providers.md) on 2026-12-18 (was: Accepted; implemented in steps 1–8 on `feature/refactor` (results at the end).
  The CatDesk entries of the registry and driver table are superseded by
  [ADR 0447](0447-remove-catdesk-support.md))
- Domain: providers
- Related: [MODULES](../../MODULES.md) §3–5, [Agent Halo](../../architecture/agent-halo.md) §3.6.4,
  [Agent control design](../../AGENT_CONTROL_DESIGN.md),
  [ADR 0093](0093-app-and-cli-capability-control-design.md),
  [ADR 0094](0094-local-plugin-contract-and-receipt-recovery.md),
  [ADR 0170](0170-session-provider-lookup.md),
  [ADR 0322](0322-native-cli-provider-identities.md)

## Context

Agent Halo §3.6.4 moved identity into `muster_core::apps` and controls,
record grammars and capabilities into profiles. It counted about 190
provider branches in 21 files on 2026-10-02 and expected the next app to be
"a profile only". Since then the service gained DeepSeek Harness (a plugin
controller), cloud sessions, Muster-owned CLI sessions with their own
provider identities (ADR 0322), side chats and Chat-mode catalogs. Each
arrived as new branches rather than new data.

### Census on 2026-11-27 (base `249d00d4`)

`src/muster/scripts/provider-census.py` counts non-test Rust lines that hold
a provider or domain literal, a `Provider::` / `ChatApp::` variant, a
per-app profile static or a session-id predicate. Its rule is wider than
the October count (which did not include session-id predicates or mode
strings), so the two totals are not comparable; the script exists so later
counts are.

| | Files | Lines |
|---|---|---|
| Whole workspace | 93 | 524 |
| `muster-agent` | 40 | 268 |
| `muster-app-core` | 19 | 92 |
| `musterd` | 16 | 75 |
| `muster-platform` | 8 | 54 |
| `muster-core` | 4 | 26 |
| `muster-acp`, `muster-cli`, `muster-logs`, `muster-terminal` | 6 | 9 |

By category: provider literal 183, `Provider::` / `ChatApp::` / profile
static 156, mode or controller-kind literal 90, CLI-domain literal 49,
session-id predicate 47, cloud literal 13, bundle id 4. Test code holds
another 932 lines in 102 files.

The largest files: `muster-agent/src/lib.rs` 67, `muster-app-core/src/render.rs`
31, `muster-agent/src/sections.rs` 27, `muster-platform/src/macos/native_create.rs`
24, `musterd/src/handler.rs` 24, `muster-agent/src/model.rs` 23.

What the lines are, by kind of knowledge:

1. **Which domain a session id belongs to.** Four predicates
   (`cli::is_cli`, `cloud::is_cloud`, `desktop_chat::app_of`,
   `side_chat::is_child`) are chained in the same order in about ten
   `AgentService` methods (34 sites in `lib.rs`), again in `musterd::handler`
   (`cli_session`, `cloud_session`, `plugin_session`, `native_provider`,
   `independent_session`) and again in `muster-app-core`
   (`update/operations.rs`, mode strings in `render.rs`).
2. **A closed `Provider` enum beside two registries.** `model::Provider`
   has four variants and hand-written maps to `profile::*_APP` and to the
   JSONL hooks. `muster_core::apps::APPS` and `profile::APPS` list the same
   apps in different orders, joined by constant name in `build.rs`. CLI
   providers are in neither list and not in the enum.
3. **Per-app behavior inlined in the service.** `scan_all`,
   `observe_runtime`, the queue and question readers, the viewer factory,
   `watch_homes`, `cloud_sources`, `discovery::Sources`, `sections` and
   `organization` each match on the provider. `AgentService` has one field
   per provider (`heads: (codex::Heads, claude::Heads)`, `deepseek`,
   `chatgpt_catalog`) and `AgentConfig` one home per provider.
4. **Capabilities inferred by each reader.** The daemon sends no
   per-session capability. `musterd` checks the profile's `Capabilities`
   for desktop sessions, `profile::Cloud` for cloud ones and ad-hoc
   refusals for CLI ones. `muster-app-core` recomputes every `can_*` from
   `provider`, `mode` and id prefixes with exclusion sets such as
   `"cloud" | "cli" | "orca" | "sidechat"`; some rules are written twice
   (attachments, completion, organization), and `can_organize` ignores the
   profile's `organization` flag in favor of `"codex" | "claude"`.
5. **Labels and lists outside the registry.** `catalog::provider_title`
   ("Claude", "Catdesk", "DeepSeek") disagrees with the registry's agent
   labels on purpose but is a separate table; composer placeholders and the
   desktop-creation list (`["claude", "codex"]`) are literals.
6. **Legitimate single-provider code.** A provider's own module naming
   itself, the two CLI child protocols (`cli/runtime`), the Multica and ACP
   protocol servers, and the Accessibility strategies in `muster-platform`.

The shells barely branch on the provider: Android and HarmonyOS color the
session chip by `provider == "codex"`, Apple and Windows show raw provider
ids in the desktop-creation picker, and three shells label a relationship
string. They are listed under Consequences for the UI session.

## Decision

Describe every provider once, resolve every session id to a typed route
once, and let the service, the daemon and the client core read that route
instead of matching strings. This is a behavior-preserving refactor: no
wire, storage or authorization value changes (see Invariants).

### 1. Vocabulary

- **Provider**: an identity people grant and see, the suffix of
  `agents:<provider>`. Today: `codex`, `claude`, `catdesk`, `deepseek`
  (desktop apps) and `codex-cli`, `claude-cli` (Muster-owned CLIs).
- **Domain**: who owns a session. A closed set: `App` (a desktop app's
  agent session), `Chat` (the same app's ordinary chats), `Cli` (a child
  process Muster owns), `Cloud` (the provider's cloud), `SideChat` (a
  Muster-journaled side question of an App session).
- **Route**: how an operation on a session executes: `Ax`, `Plugin`,
  `Cloud`, `Cli`, or `None` (read-only).

Domains are closed because each has its own lifecycle, lock and
authorization rules in the daemon; providers are open because adding one
must not touch those rules.

### 2. The registry (`muster_core::apps`)

`apps.rs` stays the single identity table and gains what readers now keep
elsewhere. `DesktopApp` and `NativeCli` keep their fields and functions;
both are reachable through one list:

```rust
pub enum ProviderKind { DesktopApp(&'static DesktopApp), NativeCli(&'static NativeCli) }
pub struct ProviderEntry {
    pub provider: &'static str,      // scope suffix, AgentSession.provider
    pub label: &'static str,         // access settings ("Claude Code")
    pub source_label: &'static str,  // catalog rows ("Claude")
    pub kind: ProviderKind,
}
pub fn providers() -> impl Iterator<Item = ProviderEntry>;  // list order: apps, then CLIs
pub fn provider(id: &str) -> Option<ProviderEntry>;
pub const CLI_GROUP: &str = "orca";
pub fn provider_group(name: &str) -> Option<&'static [NativeCli]>; // "orca" → the native CLIs
pub fn source_label(provider: &str) -> Option<&'static str>;       // a group has one too
```

`provider_group` gives the historical `orca` catalog filter one home; the
grant rules for `agents:orca` stay in `muster_core::policy` untouched.

### 3. The provider handle and the profile join (`muster-agent`)

`model::Provider` stops being a four-variant enum and becomes a copyable
handle to a registry entry that has a profile:

```rust
#[derive(Clone, Copy)]               // equality and hashing are by provider id
pub struct Provider(&'static profile::App);
impl Provider {
    pub const fn of(app: &'static profile::App) -> Provider;
    pub fn all() -> impl Iterator<Item = Provider>;   // the registry's list order
    pub fn parse(s: &str) -> Option<Provider>;
    pub fn as_str(self) -> &'static str;
    pub fn profile(self) -> &'static profile::App;
    pub fn driver(self) -> &'static dyn AppDriver;    // §4
}
```

Code that means one specific app (`codex.rs` stamping its own sessions)
uses the constant its module defines from its profile static
(`codex::PROVIDER`). A constant that refers to a static cannot be a
pattern, so a `match` on the provider cannot be written at all: what used
to be one is a comparison until its code moves into a driver (§4), and a
new app adds no variant.

`build.rs` keeps validating `profiles/<provider>.toml` and generating the
statics. It takes the app list from the directory: every profile file is an
app, and the generated static names its registry entry
(`muster_core::apps::<NAME>`), so a profile without a registry entry does
not compile and `profiles_cover_the_registry` fails for an entry without a
profile. The build script does not link `muster-core`: a build dependency
would compile the crate a second time for the host in every cross build.
`profile::APPS` keeps today's order (claude, codex, catdesk, deepseek)
through an explicit rank until the step that changes it proves no reader
observes the order; `Provider::all()` keeps the order `Provider::ALL` had,
which is the registry's.

### 4. Per-app code behind one trait (`muster-agent::provider`)

Everything in point 3 of the census moves behind `AppDriver`, implemented
once per desktop app by the module that already owns the knowledge
(`codex`, `claude`, `catdesk`, `deepseek`). Every method has a default, so
a profile-only app needs no driver code:

| Methods | Replace |
|---|---|
| `home`, `watch_roots` | the per-app arms of `AgentConfig::home` and `watch_homes` |
| `sessions_changed`, `metadata_changed`, `scan`, `retain`, `listed`, `due` | `discovery::Sources::update`, `Changes::provider_metadata_changed`, the `(codex::Heads, claude::Heads)` tuple (scan state is a `ScanState` the service holds and never looks inside) |
| `after_scan`, `refresh_title`, `index_titles`, `navigates_by_title`, `native_title` | desktop relationships, the archived set, `muster_archivable` and the title refresh in `scan_all`; the Codex arms of `titles.rs`; the string match in `sections::native_title` |
| `queued`, `queue_follows_desktop_input`, `question_reader`, `receipt`, `display_prompt`, `typed_commands` | the Claude and Codex branches of the queue, question, receipt and idle-compact readers |
| `desktop_input`, `controller_knows_process`, `predicts`, `delivered_file`, `side_chat` | the Claude arm of `require_desktop_input` and of the process-state projection, the Codex-only prediction, Claude's delivered files, the two side-chat CLIs |
| `sections`, `organizer` | the string matches in `sections::read_changed` and `organization.rs` |
| `route` | "the profile has `[plugin]`" as the test for plugin-driven sessions |
| `link`, `creation_rank` | the DeepSeek-only loop in the daemon; the literal list of apps a session can be created in |
| `hooks` | the hand-written map from provider to JSONL hooks |

Record-level differences (image blocks, compaction records, typed slash
commands, prompt rewriting, question snapshots) are default methods of
`jsonl::Hooks`, beside the grammar they refine, not of the driver.

The trait is private to `muster-agent`: other crates ask through
`AgentService`, `Provider` and `route`, never a driver. `AgentConfig` keeps
its named home fields (the daemon and the tests set them), and
`AgentConfig::home(provider)` asks the driver which one is the app's.

The registration is one line per driver in `provider/drivers.rs`, keyed by
provider id; an app without a line gets the default driver.

### 5. Typed session references (`muster-agent::session_ref`)

One module knows the id grammar. It parses, never guesses, and is the only
place the prefixes appear:

```rust
pub enum SessionRef<'a> {
    App  { native: &'a str },                            // provider from the catalog
    Chat { app: ChatApp, native: &'a str },              // "<provider>-chat-…"
    Cli  { namespace: CliNamespace, runtime: &'a str, native: &'a str }, // "orca:" | "<cli-provider>:"
    Cloud { provider: Provider, remote: &'a str },       // "cloud:<provider>:<remote>"
    SideChat { parent: &'a str, native: &'a str },       // "btw:<parent>:<hex>"
}
impl SessionRef<'_> { pub fn parse(id: &str) -> SessionRef<'_>; pub fn domain(&self) -> Domain; }
```

This is the `domain + owner_namespace + native_id` part of the design
document's `SessionRef`; `host` is the device the RPC already addresses.
The existing predicates stay as thin wrappers over `parse` so other crates
keep compiling during the migration, then lose their callers.

### 6. Routes and capabilities

`AgentService::route(id) -> Option<SessionRoute>` is the one stateful
lookup. It extends `session_provider` (ADR 0170) and stays as cheap: a map
lookup, no detail projection.

```rust
pub struct SessionRoute {
    pub domain: Domain,
    pub provider: &'static ProviderEntry,   // scope: agents:<provider.provider>
    pub app: Option<&'static profile::App>, // queue, lock, bundle id; None for Cli
    pub route: Route,                       // Ax | Plugin | Cloud | Cli | None
    pub capabilities: CapabilitySet,
}
```

`CapabilitySet` answers `availability(Capability) -> Available | Unsupported(Reason)`
for a closed `Capability` list: send, respond, questions, queued-message
actions, interrupt, complete, inspect, organize, model options, files,
attachments, side chat, session terminal, Locked Use. It is computed by
one function, `provider::capabilities(provider, domain, mode)`, from the
profile's `[capabilities]`, `[cloud].capabilities` and a small fixed table
per domain (CLI: text send, structured answers, interrupt; Chat: text
only; SideChat: its own rules). `Route` carries the facts the daemon now
derives from predicates: `independent()` (no desktop turn, console lock or
Locked Use: `Cli`, `Cloud`), `needs_accessibility()` (`Ax`), and whether
Locked Use may admit it.

Both readers call the same function, so the rule is written once:

- `musterd::handler` resolves the route once per request and replaces
  `cli_session`, `cloud_session`, `plugin_session`, `native_provider`,
  `independent_session`, `require_capability`, `cloud_undeclared`, the
  text-only refusals and the six bundle-allowlist lookups. Refusal
  messages stay byte-identical; each `Reason` carries today's text.
- `muster-app-core` projects `can_*`, attachment limits, the provider
  label and the composer placeholder from `provider::capabilities` and the
  registry. It keeps reading `provider`, `mode` and the id from
  `AgentSession`; a provider this build does not know stays visible and
  permitted, as today.

No protobuf field is added. Sending the capability set per session is the
natural next step and is additive, but it changes what an old client and a
new daemon each believe, so it gets its own ADR.

### 7. `AgentService` as a composition; splitting `lib.rs`

`AgentService` keeps its public methods and signatures. Its one `impl`
block becomes one module per concern under `service/`, each an
`impl AgentService` block:

| Module | Holds |
|---|---|
| `service/lifecycle.rs`, `watch.rs` | `start`, subscriptions, the file watcher |
| `service/scan.rs`, `poll.rs`, `titles.rs`, `runtime.rs` | discovery, the poll loop, titles, process observation of App sessions; they call drivers |
| `service/projection.rs`, `history.rs` | the sessions and lists clients see; viewers and history pages |
| `service/chats.rs` | Chat-mode entries and catalogs |
| `service/cloud.rs` | cloud sources, loop, merge, read, projection |
| `service/controllers.rs`, `control.rs` | attached controllers; send, respond, interrupt, organize, compact |
| `service/interactions.rs` | queue, questions, pending, receipts |
| `service/prediction.rs`, `files.rs` | the remaining concerns |
| `config.rs`, `error.rs`, `event.rs` | the public types that were at the top of `lib.rs` |

`lib.rs` keeps the module list, the re-exports and the state types
(`AgentService`, `Inner`, `Open`, the entry structs), so every external
path (`muster_agent::AgentService`, `Error`, `AgentConfig`, `Event`) and
every field's privacy is unchanged; methods that were private become
`pub(crate)` because their callers now sit in sibling modules. From step 2
each public method resolves `SessionRef` once and delegates by domain. The
domains stay concrete modules rather than `dyn` objects: the set is closed,
they share one lock, and a trait object per domain would change lock
scopes, which this refactor must not.

### 8. What lands from `AGENT_CONTROL_DESIGN.md`, and what does not

| Design item | This ADR |
|---|---|
| §2 domain / provider / mode kept apart; typed `SessionRef` (domain, owner namespace, native id) | Lands (§5), internal to Rust |
| §4 a capability instance list per provider × domain × mode with explicit `Unsupported(reason)` (phase D0) | Lands (§6); the matrix is a table test, so a new app must state every cell |
| §4 `TemporarilyUnavailable`, capability `id/version`, completion-evidence types | Not now: they describe runtime state and negotiation, which need the binding and operation engine |
| §2 `Binding` (process identity, launch generation, adapter epoch) | Not now: owned by the Accessibility engine work |
| §5 route snapshot written to the ledger | Not now: it changes ledger rows, which this refactor may not |
| §6 general plugin protocol, §7 shared operation state machine, §8 admission coordinator | Not now: separate decisions; `Route` gives them one place to attach |
| §9 typed error codes and domain labels on the wire | Not now: needs additive protobuf and client work |

### 9. Invariants

Unchanged, and covered by existing tests that must pass without edited
assertions: protobuf field numbers and meanings; `AgentSession.provider`,
`mode` (`code`, `chat`, `cloud`, `cli`, `sidechat`, legacy `orca`) and
`controller` strings, including the CLI's provider-valued `controller`;
session ids of every domain, including `orca:`, `<cli-provider>:`,
`cloud:<provider>:`, `<provider>-chat-` and `btw:`; scope strings and the
`agents:orca` rules in `muster_core::policy` and `service_access`; desktop
chats authorized as `agents:<app provider>`; ledger kinds, request bodies
and the `OrcaCreate` agent canonicalization; Locked Use `provider_queue`
and the idle-compact digest; desktop lock names; the `orca` journal
directory and its stored `agent` values; `orca-prompt:` interaction ids;
advertised service names; the order of every list a client shows.

`orca` in this repository names the CLI sessions' history. Orca.app gets a
new provider identity (ADR 0322), proposed by the Orca session.

### 10. Adding an app after this change

1. `muster_core::apps`: one `DesktopApp` constant and its `PROVIDERS` /
   `APPS` entry (provider id, labels, bundle id, team).
2. `muster-agent/profiles/<provider>.toml`.
3. Optional: a driver module implementing the `AppDriver` methods the
   profile cannot express, and its line in `provider/drivers.rs`; a
   resolver in `muster-platform` if no `session_key` strategy fits.
4. Fixtures and the capability-matrix row; device acceptance per
   LOCKED_USE.md.

No edit to `service/*`, `musterd::handler`, `agent_bridge`'s queues and
locks, `muster-app-core` or a shell. Orca.app is the acceptance case: its
branch must touch only the files above (plus its ADR and fixtures).

### 11. Migration order

Each step preserves behavior and is verified on its own by the main
session (`cargo test -p <crate>`, then the workspace).

| Step | Change | Verification focus |
|---|---|---|
| 1 | Split `lib.rs` into `service/*`, `config`, `error`, `event`; moves only, private methods widened to `pub(crate)` | `muster-agent` tests, `musterd` tests |
| 2 | `session_ref`; the predicate chains become one `match` per method; predicates become wrappers | same, plus new grammar tests over every id form |
| 3 | Registry additions in `muster_core::apps`; `Provider` becomes a handle; `build.rs` reads the registry | `muster-core`, `muster-agent`, `muster-platform` (mechanical call sites) |
| 4 | `AppDriver`; per-app code moves out of `service/*`, `discovery`, `sections`, `organization` one concern at a time | `muster-agent/tests/*` |
| 5 | `CapabilitySet`, `SessionRoute`, `AgentService::route`; the matrix test pins today's answers before any reader switches | new matrix test |
| 6 | `musterd` reads the route | `musterd/tests/*` |
| 7 | `muster-app-core` reads capabilities and labels | `muster-app-core` tests |
| 8 | `MODULES.md`, `agent-halo.md`, final census in this ADR | documentation checks |

Interfaces shared with the other sessions, and the order asked for:

- **`lib.rs` (step 1)** is a whole-file move. It should merge before the
  Accessibility session edits `lib.rs`; after it, controller attachment
  lives in `service/controllers.rs`.
- **`model::Provider`, `profile.rs`, `build.rs` (step 3).** The handle
  touches `muster-platform` call sites (`Provider::Codex` → the module
  constant) mechanically. The `App` aggregate and `[app]`, `[capabilities]`,
  `[source]`, `[cloud]` belong here; selectors, `[controls]` and `[chat]`
  do not and are not edited. Orca's registry entry and profile are best
  added after step 3; if they land first, step 3 absorbs them.
- **`Controller` trait.** Not changed. `Route` is derived from
  `ControllerKind` and the profile.
- **`agent_bridge`, `handler.rs` (step 6).** Only the provider predicates,
  the capability checks, the queue/lock lookups and the DeepSeek plugin
  loop (generalized to "apps whose profile has `[plugin]`") change; the
  Accessibility preparation path is not touched.
- **Left to the Accessibility session**, listed so they are not lost:
  `profile::App::requires_exact_navigation` (`== "claude"`),
  `muster-platform/src/macos/native_create.rs` (24 lines),
  `native_chat.rs`, `navigation_restore.rs`, `windows/provider.rs`.

### 12. Checkpoint decisions (2026-11-27)

The main session accepted the design and the step order, with these
decisions and adjustments:

- Step 1 is committed and verified alone, ahead of other edits to
  `lib.rs`; afterwards controller attachment lives in
  `service/controllers.rs`.
- Step 3 may edit the `Provider::` call sites in `muster-platform`
  mechanically; the main session is told before it starts and the
  verification request lists each touched line. Orca's registry entry and
  profile are added after step 3.
- `profile::APPS` keeps its order through the explicit rank. Unifying it
  with `muster_core::apps::APPS` is a follow-up, not part of this work.
- No protobuf field and no `src/native` change. Chip coloring by provider
  stays; creation-picker labels wait for Orca's capability list.
- **Routes are per capability.** `SessionRoute` exposes
  `route_for(capability) -> Route` (with a default route), because the
  design document's §5 lets one app send through an application interface,
  read history from a file source and set the model through Accessibility.
  Every app answers the same route for every capability today, so behavior
  does not change. `Route` may gain an "application's own interface"
  variant when the Orca decision lands; nothing here closes the set.
- **The plugin loop is entered through the driver.** A driver supplies its
  control link or controller factory; the daemon does not ask whether a
  profile has a `[plugin]` table that speaks the DeepSeek Harness protocol,
  since a later application interface will not.
- Code under `cfg(windows)` or compiled only off macOS cannot be built on
  the verifying Mac. It gets mechanical edits only, and each verification
  request lists the touched locations for CI.
- `questions.rs`, `queue.rs` and `receipt.rs` are shared with the
  Accessibility work: only their provider-branching readers move behind
  the driver. `Provider::` replacements in test code are allowed;
  assertions are not edited.

## Alternatives

- **Keep the enum and add a variant per app.** Exhaustive matches catch
  omissions, but every app then edits `model.rs`, the service and the
  drivers' callers, which is the cost this change removes. The capability
  matrix test gives the same "you forgot a case" signal as data.
- **Domains as `dyn SessionDomain` objects in a list.** Uniform, but the
  domains are a closed set sharing one mutex; splitting the state per
  object changes lock scopes and event ordering in a refactor that
  promises neither changes.
- **Send capabilities in `AgentSession` now.** Removes the client's
  compiled-in table, but an old client would ignore the field and a new
  client would need a fallback for old daemons, so both tables would exist
  anyway. Deferred until the single function exists on both sides.
- **Move the id grammar to `muster-core`.** Chat ids depend on `ChatApp`
  and cloud ids on the profile join, both in `muster-agent`; every reader
  of the grammar already depends on `muster-agent`.
- **Rename `orca` storage and ids to the CLI provider names.** Rejected by
  ADR 0322; unchanged here.

## Consequences

- A session's domain, provider, route and capabilities have one definition
  each; the daemon and the client cannot drift apart on a rule.
- `lib.rs` (3.7K lines) becomes modules of a few hundred lines; per-app
  code is findable by provider module.
- The census does not go to zero. What remains is category 6 in Context
  plus the drivers and the registry naming themselves. Target, measured by
  the same script when step 8 lands: no hit in `service/*`,
  `musterd::handler`, `agent_bridge`, `muster-app-core/src/render.rs` and
  `catalog.rs` except through the registry, `session_ref` or a driver.
- Step 3 touches many call sites at once; it is mechanical and reviewed by
  the compiler, but it must not overlap an unmerged branch that adds a
  `Provider::` match.
- For the UI session (not changed here): Android `AgentScreens.kt:196` and
  HarmonyOS `AgentViews.ets:63` color the chip by `provider == "codex"`
  and ignore the projected `source_label`; Apple `AgentScreens.swift:244`
  and Windows `AgentSessionDialog.cs` show raw ids from
  `native_create_apps`. A projected accent key and creation labels would
  be additive `app.proto` fields; whether to add them is the main
  session's call.

## Verification

- This commit: documentation and the census script only.
  `python3 src/muster/scripts/provider-census.py` reproduces the table
  above; `scripts/check-adr.sh origin/main` and
  `python3 scripts/check-public-content.py` pass. Nothing was compiled.
- Implementation steps: verified by the main session on `feature/refactor`
  against the recorded baseline (`cargo fmt --all --check` red in five
  unrelated files; two failing tests in `musterd --test attachments` and
  `--test pair`): `scripts/check-layers.py`,
  `cargo clippy --workspace --tests`, `cargo test --workspace --no-fail-fast`
  with no new failure and no edited assertion.
- Not covered by source tests: device acceptance. No control path changes,
  so none is planned; any step found to change how a control is located
  stops and is re-planned with the Accessibility session.
- The final census and the per-step results are appended here when step 8
  lands.

## Results (2026-11-27)

### Census after the migration

The same script, on the branch head after step 7:

| | Files | Lines | Before |
|---|---|---|---|
| Whole workspace | 88 | 367 | 93 / 524 |
| `muster-agent` | | 118 | 268 |
| `muster-app-core` | | 84 | 92 |
| `musterd` | | 75 | 75 |
| `muster-platform` | | 54 | 54 |
| `muster-core` | | 27 | 26 |
| `muster-acp`, `muster-cli`, `muster-logs`, `muster-terminal` | | 9 | 9 |

By category: provider literal 149 (was 183), `Provider::` / `ChatApp::` /
profile static 55 (156), mode or controller-kind literal 90 (90),
CLI-domain literal 49 (49), session-id predicate 17 (47), cloud literal 13
(13), bundle id 4 (4).

`muster-agent/src/lib.rs` went from 67 hits to none, and the sixteen
`service/*` modules that replaced it hold nine: mode strings, Chat-mode
entries, and one Codex-named lookup by title in `titles.rs`.
`sections.rs` keeps 17, all keys of the catalog its three readers fill.

### What was built, against the design

- §2, §3, §5 and §7 are as written. `Provider::all()` follows the registry
  order; `profile::APPS` keeps its own through the explicit rank in
  `build.rs`.
- §4 is the table above. Two things differ from the first design: the
  driver is private to the crate, and record-level behavior went to
  `jsonl::Hooks`. `open` (the viewer factory), `lineage_home` and
  `cloud_home` did not need a method: the profile's `[source]` and
  `AgentConfig::home` already answer them.
- §6: `muster_agent::route` has `Capability` (send, respond, interrupt,
  question cards, queued messages, files, model options, organization,
  inspection), `CapabilitySet`, `Route` (`Accessibility`, `Plugin`,
  `Cloud`, `Cli`; not exhaustive), `SessionRoute` with
  `route_for(capability)`, and `AgentService::route`. `SessionRoute.provider`
  is the provider id rather than a registry entry, because a session of a
  provider this build does not know must still resolve. Attachments, side
  chat, the session terminal and Locked Use are not capabilities yet: no
  profile declares them, and their rules stay where they are.

### Outstanding at the 2026-11-27 migration checkpoint

- **The daemon still resolves the session more than once per request.**
  `plugin_session` reads the route, `undeclared` reads the capability set
  and its words, and `native_create` reads `Route::of_app`. `cli_session`,
  `cloud_session`, `independent_session`, `require_capability`,
  `cloud_undeclared` and the text-only refusals are unchanged: the
  handler's tests assert `undeclared` and `cloud_undeclared` by signature,
  and the predicates sit beside the Locked Use admission checks, which a
  refactor verified only by compilation should not reorder.
- **A link's protocol stays with its app.** The daemon's loop is generic
  (`agent_bridge::app_links` reads every link a driver supplies, on the
  link's period, with a host that checks the registry's signing
  requirement), and `app_link::Host` is the one host interface, with two
  answers a socket-served app needs (a file private to the user, the peer
  of a Unix socket) that no host gives yet. `deepseek_app` keeps its
  `Link`, its controller and its task contract, and `deepseek_desktop`
  and plugin-side creation still name DeepSeek.
- **`muster-app-core` keeps its mode exclusions.** `offers` and
  `can_organize` read the shared capability set and `provider_title` the
  registry, but `can_*` still excludes `cloud`, `cli`, `orca`, `sidechat`
  and `chat` by mode string, the composer placeholders are literals, and
  the family rule names its providers. (The desktop-creation list is
  `route::creatable()`, the drivers' answer.) The
  capability set for Chat and SideChat sessions is the app profile's, as
  the daemon applies it today; narrowing it would change what the daemon
  refuses.
- **Remaining single-app code in `muster-agent`**: `observe_runtime` takes
  Claude registrations and a CatDesk runtime as typed arguments (the
  daemon's process scan produces them), `queue::display_matches` knows
  Codex's preview rewriting, `side_chat` and `native_identity` name the two
  CLIs, and `codex_history` is Codex's own store.
- Left to the Accessibility work, as listed in §11:
  `profile::App::requires_exact_navigation`, `native_create.rs`,
  `native_chat.rs`, `navigation_restore.rs`, `windows/provider.rs`.

### Adding an app, as it stands

The checklist in §10 holds for an app read from a JSONL or SQLite source
and driven through Accessibility or its own plugin: a registry entry, a
profile, optionally a driver and its line in `provider/drivers.rs`, and
fixtures. An app with a sidebar adds its reader to `sections.rs` and an
`Organizer`; an app driven through an interface of its own returns its
`AppLink` from the driver.

### Verification

No step was compiled on the authoring worktree. The main session merged
each into `feature/refactor` and verified it there against the baseline
above (106 test targets, two failures that predate this work).

- Step 1: merge `b19e4084`. `cargo fmt --all --check` (no file beyond the
  baseline's), `scripts/check-layers.py`, `cargo clippy --workspace --tests`
  and `cargo test -p muster-agent` pass.
- Steps 2–7 (`af615a4d`): merge `8eff850d`. `cargo test --workspace
  --no-fail-fast`: 106 targets, 1465 tests pass; the one failure is the
  baseline's `musterd` `pair` case. Formatting, layers and clippy add
  nothing; the one import left unused was dropped in `c3c01df2`.
  `cargo check --workspace --tests` for `x86_64-unknown-linux-gnu` and
  `x86_64-pc-windows-gnu` adds nothing.
- Steps 6, 6b, the creation list and step 8 (`601ee15f`): merge `8c075281`.
  Clippy adds no warning; `cargo test -p muster-agent -p musterd
  -p muster-app-core -p muster-core`: 45 targets, 1114 tests pass, again
  with only `pair` failing, and the three tests that fix the earlier
  answers (`undeclared_answers_what_the_profile_match_answered`,
  `the_plugin_route_is_the_profile_with_a_plugin`,
  `creation_is_offered_in_claude_then_codex`) among them. The two cross
  checks add nothing.

No device acceptance is planned: no control is located differently.

### Follow-up decision (2026-11-28): daemon operation routing

At dispatch, resolve an agent operation's session once and pass its id to
the cloud or desktop handler. The cloud handler looks up only the provider.
The shared service uses the same parsed id for its domain and provider
lookup when constructing a route. The desktop handler reuses that route for plugin selection and the desktop profile capability
check. Keep the result of a failed lookup until the existing error boundary:
an unavailable Accessibility permission takes precedence over an unknown
interaction. Keep the live owner-switch check and the separate Locked Use
admission, authorization and publication checks at their existing points.
Caching across a queue or unlock could retain a stale interaction or policy.

Independent-session checks classify the resolved id by domain even when the
catalog has no row. Requiring a catalog route for this decision would send
unknown CLI/cloud sessions through desktop admission and change their refusal.
Verify the daemon handler regressions, including legacy CLI, uncataloged cloud,
invalid ids, and plugin/capability refusals, on the integration checkout.
