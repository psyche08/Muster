# ADR 0435: Project the menu bar summary and an ambient session feed from app-core

- Date: 2026-12-09
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: ADR 0421 (desk and displays design, slice S15 of its plan);
  ADR 0436 (desk and display projections, which add their rows here);
  ADR 0437 (the Swift status item and panel that draw this view);
  [ADR 0227](0227-system-launchagent-startup-gate-and-full-restart.md),
  [ADR 0366](0366-session-list-activity-and-client.md),
  [ADR 0389](0389-mobile-devices-sessions-voice-and-keyboard.md),
  [ADR 0411](0411-working-turn-elapsed-time-and-tokens.md),
  [ADR 0412](0412-display-strings-in-english-and-chinese.md),
  [ADR 0417](0417-hourly-desktop-updates-and-phone-update-reminder.md)

## Context

Muster on macOS is taking over the menu bar item that Flowbar provided. The
item has to answer "does anything need me?" while every Muster window is
closed: sessions waiting for approval, a subagent waiting, a failed turn not
yet seen, sessions working, and whether Muster's own service is healthy.

Flowbar computed its menu in Swift. Muster's rule is that shared Rust owns
the logic and shells draw typed view models (ADR 0412), so the order, the
caps, the counts and the badge belong in `muster-app-core`.

The panel cannot reuse the main session list's data. That list watches one
device or all of them as its filter says, and its reloads bump
`agents_epoch` and prune `state.agents.sessions` by the filter.
`Lifecycle::Background` clears its catalog watches. A session the person can
see in the panel would then vanish when the window closes or the filter
changes. `Intent.open_agent` also refuses a session the main list does not
show (`SESSION_NOT_LISTED`), so a panel row could not be opened.

## Decision

**Protocol.** `app.proto` gains `ViewModel.menu_bar = 372` (`MenuBarView`),
`Intent.menu_panel = 372` (`MenuPanel{open, status_item_shown}`) and
`Intent.menu_action = 373` (`MenuAction{row_key, action_id, rights,
dont_ask}`). The shared vocabulary is typed: `Tone`, `ActionRole`, `Confirm`,
`PanelAction` (with `presentation`: `NONE`, `RAISE_MAIN_WINDOW`,
`EXPAND_FORM`), `Presence`, `More`, `MenuFocus`, and the menu enums
`MenuBarMode`, `MenuBarBadge`, `ServiceState`, `AttentionKind`,
`DeskRightCode`, `MenuSessionKind` and `DeviceKindCode`. The messages
`MenuAttentionRow`, `RightOption`, `AllowForm`, `MenuSessionRow`,
`MenuHostNotice` and `MenuDeviceRow` carry the typed menu bar projection
that ADR 0421 records. Shells branch on enums and `presentation`, never on
text or action ids. All three field numbers were checked as unused on every
local and `origin` branch.

> **ADR 0436 (2026-12-11).** The three-rights vocabulary is removed:
> `DeskRightCode`, `RightOption` and `AllowForm` are deleted, and
> `MenuAttentionRow.allow = 8`, `MenuAction.rights = 3` and
> `PRESENTATION_EXPAND_FORM = 2` are reserved by number and name. Allow is
> a `Confirm` with no checkboxes (ADR 0455).

**Gating.** `MenuBarView` exists only in a non-embedded core built for macOS
(`Menu::supported`). Elsewhere `ViewModel.menu_bar` is absent and both
intents are ignored.

**The feed.** `update/menu_bar.rs` keeps its own catalog watches in
`State::menu_watches`, one per reachable service device. It reuses the main
list's watch loop (`agents::spawn_catalog_watch`, factored out of
`load_catalog` with the same request, page bound, timeout, backoff and
`AgentList` fallback), at its own pace (below). Its events arrive as
`Msg::MenuCatalog{device, menu_epoch, update}` and land in
`State::menu_sessions`, never in `Msg::Agents`, `agents_epoch` or
`state.agents.sessions`. Each watch gets a new `menu_epoch` value, and a
message from a replaced or dropped watch is ignored. The feed:

- ignores the main list's device filter;
- survives `Lifecycle::Background` on the desktop;
- follows reachability on every network status, ending only the watch of a
  host that went offline;
- reconnects every watch on `Lifecycle::NetworkChanged` and keeps the known
  rows until the hosts answer;
- ends, and forgets its rows, when the shell reports the status item hidden,
  and on `cancel_all`.

An offline host keeps its last report until it leaves the network. A
transient error keeps a host's rows while its watch reconnects. A refusal
(`Unauthorized`, for example when the host revoked this viewer's access) is
definitive: the host's rows are dropped and count for nothing, and its
watch ends. It is asked again when the panel opens or on
`Lifecycle::NetworkChanged`.

The feed paces itself for a process that runs while every window is
closed (`agents::Pace`). The main list keeps its own pace, unchanged. An
older host that has no catalog streaming answers with an `AgentList`
snapshot and pushes nothing. The main list asks such a host again after
3 s while it is shown; the feed asks once a minute. The feed never asks a
host that refused it again by itself.

**Sessions.** A session shows in the panel as:

- NEEDS_APPROVAL when its state is `waiting_approval`;
- SUBAGENT_NEEDS_YOU when its host reports a waiting descendant and no
  listed descendant waits. A Claude subsession is listed in the catalog,
  and its host also raises its wait on every ancestor's
  `descendant_activity`. App-core walks the same links as the host
  (subagent and subsession, within one provider). One approval is then one
  row, the child's NEEDS_APPROVAL, and counts once; its ancestors show
  only for their own state. The host reports one value per session, so an
  ancestor with both a listed and an unlisted waiting descendant shows
  only the listed one;
- WORKING only when the host reports `running`;
- FAILED_UNSEEN when its last turn failed after the viewer's watermark.

Waiting is never working (ADR 0411). Process liveness alone shows nothing.
Rows sort needs-you kinds first, then working, newest first within a kind,
and are capped at 4 with a "N more in Muster" row. WORKING rows carry the
host's clock and token count when known. An offline host's sessions become
one notice, "Mac-B is offline · 2 sessions unconfirmed" (ADR 0366), and count
toward nothing else.

**Opening a session.** `MenuAction{row_key, "open"}` resolves the session
from `menu_sessions`, sets `state.selected` and calls `show_chat` directly,
so a session only the feed knows opens with no toast. The draft key is the
one the main list uses. Opening any conversation, from either list, marks
its failed turn as seen.

**Seen failures.** The watermark maps a row key to the last failed turn the
viewer dismissed or opened. It is saved as `menu-seen.json` in the app's own
state directory, so it is per viewer and per Mac. It keeps at most 500
entries, dropping the least recently set, and never moves an entry back in
time.

**Service.** The service is:

- UNREACHABLE after a failed DeviceInfo call, or after a feed watch fails
  while this Mac's daemon connection has closed. On a desktop every feed
  watch goes through that one connection, which the core never reopens,
  so the feed notices a stopped daemon while every window is closed and
  no DeviceInfo call runs. It stays UNREACHABLE until the daemon speaks
  again: DeviceInfo, a network status, a device state, or a page from the
  feed's watch on this Mac;
- STARTING before the first DeviceInfo;
- NEEDS_SETUP while the main window's setup page is open for a missing
  Accessibility grant (ADR 0227), by the same rule the main window uses
  (`render::desktop_setup_visible`). Once the owner closes that page, the
  panel is READY and keeps its sessions; showing the page again brings
  the card back. A grant that landed and waits for its restart reopens the
  page but does not hide the panel's body;
- READY otherwise.

A service card (`ATTENTION_SERVICE`, tone FAILED) offers Open Muster
(PRIMARY, `RAISE_MAIN_WINDOW`), which therefore always lands on the open
setup page. Its NEEDS_SETUP detail says what Accessibility enables:
musterd drives this Mac's desktop agent apps with it, and their sessions
are view-only until then. When the service is unreachable the card also
offers Restart Service, which goes through the existing gated desktop
restart (`can_restart_desktop()`, ADR 0417) and shows its disabled reason.

**Header, badge and devices.**

- The badge is the highest of PROBLEM (a FAILED attention row), NEEDS_YOU
  (needs-you rows) and WORKING.
- The summary joins the service state with "N sessions need you" and
  "N sessions working", or reads "Nothing needs you".
- The icon label wraps the summary for VoiceOver.
- Device rows list every network member in ADR 0389's order (this device,
  online, offline, by name), capped at 6 with an "All devices…" row.
- Attention rows are capped at 3.
- `MenuBarMode` stays IDLE. Desk and display rows join with ADR 0436.

**Text.** A new `menu` domain in `muster-i18n` holds every string in English
and Simplified Chinese. Counted phrases are two keys, chosen by the count,
as in `timeline.toml`.

## Alternatives

- **Reuse the main list's sessions.** This is wrong whenever the filter
  names another device or the window is closed, and its reload epoch would
  drop feed events. Rejected.
- **Route panel rows through `Intent.open_agent`.** It looks the session up
  in the main list's rows and toasts `SESSION_NOT_LISTED` for a feed-only
  session. Rejected in favour of a direct `show_chat`.
- **Keep the watermark in the daemon.** The daemon would have to share it
  between viewers, but whether a failure was seen is a per-viewer fact.
  Kept in the app's state directory.
- **Project the section order in Rust.** The section order is fixed
  presentation in the shell (ADR 0421; drawn by ADR 0437). Rust orders and
  caps the rows within each section.
- **Keep Accessibility out of the service state** and show it only as a
  permission row (ADR 0436). The card would then not point at the main
  window's setup page, which the main window opens by itself for that
  grant. Rejected for now; the card follows the page's own rule, so it
  never hides the sessions once the owner closed the page.

## Consequences

- While the status item is shown, a desktop core holds one more catalog
  watch per reachable host, also while every window is closed. Each is
  bounded by the main list's page size. A current host pushes changes
  only. An older host without catalog streaming costs one `AgentList`
  page per minute, so its panel rows can be up to a minute old. A host
  that refused the viewer costs nothing until the panel opens.
- `agents::spawn_catalog_watch` takes a `Pace`. The main list's
  (`MAIN_LIST`: 3 s after a snapshot, refusals retried with the usual
  backoff) is what it did before.
- `agents::load_catalog` now spawns through `spawn_catalog_watch`. The main
  list's messages, epoch and fallback are unchanged.
- `catalog::client_label` and `catalog::list_activity` are crate-visible so
  the panel names clients and explains rows as the main list does.
- No shell draws the view yet: ADR 0437 adds the status item and panel,
  and ADR 0436 fills the mode, the desk and display attention rows and the
  quit fields.
- Swift protos are regenerated. The HarmonyOS proto module was not
  regenerated in this slice, but ADR 0426 regenerated it for its own
  messages, so the combined desk branch regenerates it once more with
  `scripts/gen-protos.sh` (protobufjs-cli 1.3.3) to carry this slice's
  messages too. The HarmonyOS shell sends neither intent yet. Android
  generates its protos at build time.

## Verification

### Source and narrow checks (this Mac, serial, under the build lock)

Each check ran in one `lockf` invocation after `cargo clean -p` on the
workspace crates `muster-app-core` depends on. They ran again after the
review fixes, with the results below. The shared target directory
had carried other worktrees' builds of `muster-core` and `muster-proto`.

- `cargo check -p muster-proto -p muster-app-core -p muster-i18n --tests`:
  clean.
- `cargo clippy -p muster-proto -p muster-app-core -p muster-i18n --tests`:
  no warnings in the changed code. Earlier warnings remain in `muster-agent`
  (`clone_on_copy`), `musterd` (two) and `muster-app-core`'s
  `desktop_startup.rs` test.
- `cargo test -p muster-app-core --lib menu_bar::`: 26 passed:
  - `caps_rows_and_counts_more`;
  - `session_rows_put_needs_you_first_then_working`;
  - `waiting_subsession_counts_once`;
  - `badge_priority_over_every_combination`: 4 × 4 badge sources, then
    four session mixes against four service states;
  - `waiting_has_no_progress_and_running_does`;
  - `process_alive_without_running_turn_is_not_working`;
  - `offline_host_gives_one_notice_and_no_rows`;
  - `devices_follow_presence_order`;
  - `every_attention_row_has_one_primary_at_most`;
  - `closed_setup_page_keeps_the_sessions`;
  - `restart_service_uses_the_gated_restart`;
  - `service_card_clears_when_the_daemon_answers`;
  - `closed_daemon_connection_shows_unreachable`;
  - `dismissed_failure_stays_hidden_until_a_newer_one`;
  - `watermark_keeps_the_newest_500`;
  - `ambient_watch_survives_background`;
  - `feed_survives_background_while_main_list_watches_all`;
  - `feed_survives_filter_change`;
  - `refusing_host_drops_its_rows_until_asked_again`;
  - `network_change_reconnects_every_watch_and_keeps_rows`;
  - `offline_host_keeps_its_report_until_it_leaves`;
  - `spawned_watch_delivers_its_device_and_epoch`;
  - `open_feed_only_session_opens_chat`;
  - `open_after_background_opens_chat`;
  - `open_from_panel_uses_same_draft_key`;
  - `embedded_core_has_no_menu_bar`.
- `cargo fmt -p muster-app-core -p muster-proto -p muster-i18n`. It also
  reformatted an untouched line in `update/tests.rs`, which was reverted.
- Swift protos regenerated with `protoc-gen-swift` 1.38.1.
  `swift build --target MusterCore` and `swift build --target MusterUI`:
  build complete.
- `python3 scripts/check-i18n.py`, `python3 scripts/check-public-content.py`,
  `src/muster/scripts/check-layers.py` and `scripts/check-adr.sh origin/main`:
  pass.

The tests live in `src/update/menu_bar/tests.rs`, not the planned
`tests/menu_bar.rs`. The projection and the feed are crate-private, and the
feed tests drive the reducer with an embedded test backend and synthetic
devices (Mac-A, Mac-B, Mac-C). The watches they open are never polled,
except in `spawned_watch_delivers_its_device_and_epoch`. That test reads
the loop while the watches run: the backend refuses the synthetic remote
device IDs at once, and each refusal arrives as `Msg::MenuCatalog` with
its watch's device and epoch.

### Coordinator checks still to run

- C;
- R `-p muster-app-core -p muster-i18n -p muster-ffi`, which includes the
  whole `muster-app-core` suite, since this slice ran only its own tests;
- G;
- X+ios;
- L+swift.

### Not verified

- Catalog volume when several hosts each report a full page, and hosts on
  older Muster versions, which take the `AgentList` fallback (now polled
  once a minute by the feed). No test runs a watch against a host that
  answers, refuses, or takes the fallback.
- A real musterd stopping. In `muster-rpc`, end of file on the socket
  closes the client, which is what the feed checks; the test closes the
  client itself.
- Device acceptance: none in this slice, which has no UI. U2 runs with
  ADR 0437.
