# ADR 0447: Remove CatDesk support

- Date: 2026-12-10
- Status: Superseded by [ADR 0013](../0013-agent-providers.md) on 2026-12-18 (was: Accepted; source tests verified on macOS, other platforms and
  installed-device acceptance pending)
- Domain: providers
- Related: [ADR 0341](0341-provider-registry-and-session-routes.md) (provider
  registry), [ADR 0343](0343-snapshot-first-accessibility-engine.md) (session
  list on captures), [ADR 0445](0445-refuse-with-the-cause-when-a-sessions-app-is-not-running.md)
  (cause of a refusal), [APP_PROFILES.md](../../APP_PROFILES.md),
  [CatDesk adaptation record](../../history/2026-10-02-catdesk-adaptation.md)
- Supersedes: the CatDesk entries of ADR 0341's registry and driver table;
  ADR 0343's page rows of a page without a landmark (`sidebar::page_rows`);
  ADR 0445's "the command socket does not answer" case of "no process".

> The bundle identifier in this archived record is a placeholder.

## Context

The owner decided to drop CatDesk (bundle `com.example.cowork`). Its support
landed on 2026-10-02 (see the adaptation record) and never passed device
acceptance: its window is not exposed to Accessibility while the Mac is
locked, and the target allowlist never included it by default.

It carried code nothing else uses:

- in `muster-agent`: the store reader for `example-memory.db` (`catdesk.rs`),
  the client of the app's owner-only command socket for its GUI process,
  live status, project paths and current session (`catdesk_app.rs`), its
  routes and row matching (`catdesk_ui.rs`), its profile
  (`profiles/catdesk.toml`), a `Catdesk` receipt kind, a `projects` map in
  the agent service fed only by that socket, and `AgentConfig::catdesk_home`;
- in `muster-platform`: selection-replacement drafting, the GUI process the
  socket names, the runtime and resolver over the socket, and the row search
  of a page without a landmark;
- five profile strategies only its profile used: `gui = "command-socket"`,
  `session_key = "runtime"`, `draft = "selection"`,
  `[controls.sessions] kind = "page-rows"` and `[controls.pages] code = "route"`;
- the `muster_core::apps::CATDESK` registry entry and the `agents:catdesk`
  join default.

Devices that ran it may still hold data naming it: the local policy's
`ax_allowlist` entry `com.example.cowork`, receiver-owned grants and signed
roster scopes `agents:catdesk`, and catalog rows that hosts on older versions
send to peers.

## Decision

1. Delete the CatDesk provider: the modules and profile above, its AX
   fixture `tests/fixtures/ax/catdesk.dump` and its tests, its registry entry
   and its join default. `muster_core::apps::APPS` is Codex, Claude,
   DeepSeek Harness and Orca.
2. Remove the five strategies from the profile schema. `build.rs` refuses
   them with the file and table named, as for any unknown value. `Draft`,
   `Gui` and `SessionList` keep their one remaining variant, so the schema
   still names the strategy; every pattern over them is irrefutable and no
   branch is left that only CatDesk reached. `Controls::UNRECORDED`, the
   controls of an app that is not driven, holds an inert sidebar list; such
   an app is never scanned.
3. Simplify the shared code that branched on it, with no change for any
   other provider:
   - `AgentService::observe_runtime` takes the open transcripts and Claude
     Code's runtime registrations only;
   - the SQLite write stamp (main file plus WAL) that Codex history and Orca
     share moves to `discovery::sqlite_stamp`;
   - `native_app::app_pids` returns the processes running the app's
     executable, or none for an app that is not driven;
   - the sidebar look reads landmark lists only, and the web-area trace no
     longer classifies CatDesk routes;
   - the diagnostic label allowlist keeps the generic Send and Stop words
     and drops CatDesk's composer and hint labels, which are redacted like
     any other unknown label.
4. Upgrades migrate and rewrite nothing. Provider names and bundle ids are
   strings everywhere they are stored or received, so:
   - a stored local policy that lists `com.example.cowork` or grants
     `agents:catdesk` loads unchanged; the entry names no app, so it allows
     nothing, and the grant matches no session;
   - a signed roster that holds `agents:catdesk` is accepted as before, and
     the access editor shows the held scope under its own name, so an admin
     sees it and can turn it off; saving the editor neither drops it unseen
     nor fails;
   - a catalog row from an older host that names `catdesk` is shown with
     that name, offers no organization, and every operation on it is refused
     on its own (`provider must be one of …`, `Unknown queue provider`, no
     native organization controls, Locked Use's unknown-provider refusal);
     nothing panics and no other row is affected.
   The owner removes a stale allowlist entry with
   `muster policy --ax-remove com.example.cowork` or in Settings.
5. Update the living documents. The adaptation record in `docs/history/`,
   the validation records in `docs/validation/`, accepted ADRs' decision
   text and the recorded AX trees of other apps (whose recent-items menus
   happen to list a folder of that name) stay as they are; the decisions
   table and the status page note the removal.

## Alternatives

- **Keep the code dormant behind the allowlist.** About 1,500 lines and five
  engine strategies would stay untested on any device. Rejected.
- **Rewrite stored data at load** (strip `com.example.cowork` and
  `agents:catdesk`). It would change the owner's policy without their
  action, and roster scopes are signed by an admin and cannot be rewritten
  locally. The entries already do nothing. Rejected.
- **Keep a list of retired providers** to hide `agents:catdesk` in the
  editor. The admin could then neither see nor remove a grant the member
  still holds, and production code would keep the provider's name.
  Rejected.
- **Collapse the single-variant enums into structs and drop their TOML
  keys.** It changes `claude.toml`, `codex.toml` and every pattern for no
  behavior, and leaves no place for a future strategy. Not done now.

## Consequences

- Codex, Claude Code, DeepSeek Harness and Orca keep their profiles, routes,
  capabilities, queues, locks and resolvers.
- A device no longer lists CatDesk sessions and never reads its store or
  socket.
- A stale allowlist entry or grant stays visible until the owner or an admin
  removes it.
- The CLI help names `deepseek` and `orca-ide` as agent providers and
  `com.openai.codex` as the allowlist example.

## Verification

Source and tests, on macOS (Apple silicon), in this branch's Cargo target:

- Regression tests for upgrades:
  - `muster-core` `policy::tests::a_removed_app_left_in_a_stored_policy_and_roster_is_ignored`:
    a stored policy and a roster naming CatDesk load and round-trip, and
    Codex, Claude and the module switch answer as before;
  - `muster-agent` `route::tests::a_removed_provider_is_unknown_and_refused_per_request`:
    no profile, provider, capability or route for `catdesk`, and
    organization and queue admission refuse it with their own errors;
  - `muster-app-core` `access::tests::every_held_scope_appears_once_and_nothing_else_is_on`
    (a held `agents:catdesk` is shown by name) and
    `catalog::tests` client labels (a `catdesk` row shows its own name);
  - `musterd` `tests/access.rs`: a roster update granting `agents:catdesk`
    beside Codex and Claude is accepted and changes nothing else.
- `cargo test -p` passed on 2026-12-10: `muster-core` 131, `muster-agent`
  933 (8 ignored), `muster-app-core` 356 (1 ignored), `muster-platform`
  116 (12 ignored), `muster-cli` 8, `musterd` 353 (9 ignored); no failures.
- `cargo clippy --all-targets` on those six crates reports no warning in
  code this change touched (the warnings it prints predate it), and
  `cargo fmt --check` reports nothing in the lines it changed.
- `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py` pass.

Not verified: Linux, Windows, Android and HarmonyOS builds (the coordinator
runs them), the Swift package (no Swift file changed), and any installed
device.
