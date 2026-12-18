# ADR 0436: Sharing and display projections in app-core

- Date: 2026-12-11
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; the contract is frozen, and the daemon prerequisites,
  app-core's sharing and displays projections, the mini map, the
  arrangement draft and Settings navigation are built and tested on
  macOS; the shells are drawn by ADR 0437 (the panel) and ADR 0438 (the
  Settings pages), joined and checked with `swift test` and an unsigned
  Xcode build; the compile checks of the other platforms (shared protos),
  signed builds and device acceptance pending)
- Domain: desk
- Related:
  - [ADR 0412](0412-display-strings-in-english-and-chinese.md): text as
    catalog keys rendered in Rust.
  - [ADR 0426](0426-receiver-owned-desk-grants.md): receiver-owned grants.
  - [ADR 0429](0429-macos-keyboard-and-mouse-sharing.md): modes,
    reasons and permissions.
  - [ADR 0432](0432-display-brightness-monitors-helper.md) and
    [ADR 0434](0434-display-disconnect-and-reconnect.md): this Mac's
    displays.
  - [ADR 0435](0435-menu-bar-summary-and-ambient-session-feed.md): the
    menu bar view this ADR extends; its three-rights vocabulary is removed
    here.
  - [ADR 0450](0450-share-keyboard-and-mouse-by-default.md): sharing on by
    default and the Flowbar hold.
  - [ADR 0451](0451-live-display-inventory-and-adjustable-mac-placement.md):
    placing one Mac beside another.
  - [ADR 0452](0452-desk-lanes-bound-to-an-interface.md): the interface a
    desk binds.
  - [ADR 0455](0455-one-sharing-switch.md): one switch and one share right
    per Mac, the clipboard notice flag.
  - ADR 0430 (S10) and ADR 0433 (S13): not built; nothing here allocates
    their fields.
  - [desk-plan](../../architecture/desk-plan.md) S16-S18;
    [menu-bar-ui](../../architecture/menu-bar-ui.md) §3, §4, §5.1, §6 and §9;
    [desk-and-displays](../../architecture/desk-and-displays.md) §4.4 and
    §8.4.

## Context

musterd shares keyboard and mouse and the clipboard between Macs
(ADR 0429, ADR 0431, ADR 0455) and changes this Mac's display brightness
(ADR 0432, ADR 0434). The only way to use either is `muster desk` and
`muster monitors`. The menu bar item (ADR 0435, S15) shows sessions and
devices, and reserved `ViewModel` and `Intent` numbers 370, 371, 373 and
374 for this slice.

The S15 contract carried a three-rights vocabulary (`DeskRightCode`,
`RightOption`, `AllowForm` and `MenuAction.rights`) for an Allow form with
three checkboxes. On 2026-12-11 the owner merged the rights (ADR 0455):
one switch on this Mac, "Share with other Macs", and one right per added
Mac, "Share with {mac}". Turning one Mac's right off stops both
directions. Add and Allow share everything and have no checkboxes. The
owner also asked for the S16-S18 panel and Settings pages, without the
S10 (Remote capture, lock together) and S13 (remote displays, Dim all)
parts, and for an interface picker.

Three sessions build on this slice at once: app-core (S16), the menu bar
panel (S17, ADR 0437) and the Settings pages (S18, ADR 0438). They need
one contract that does not move. This ADR freezes it: every `app.proto`
message, field name and number, which actions are typed intents and which
are `menu_action`, every field Swift reads, and every text key.

Facts that shaped it:

- `DeskStatus` does not say which Mac this Mac's input is on, which Mac
  is using this Mac, or why a crossing last ended; `DeskTile` has no
  display name; `MonitorsStatus` cannot tell "not listed yet" from "no
  display". A status line, the mini map, `DESK_ENDED` and the Displays
  empty state cannot be projected honestly without them.
- musterd answers every desk write with the full `DeskStatus`, including
  diagnostics, and a watch ends when musterd restarts.
- Windows compiles `app.proto` into C# beside `muster.proto`, so an app
  message never reuses a `muster.v1` message name.

## Decision

### 1. Scope

This ADR projects, on a macOS desktop core only:

- this Mac's one share switch, the added Macs (one share right each, both
  directions of access), the candidates and invites;
- the permission rows, the status line and the attention rows of
  sharing, including the one-time clipboard notice (ADR 0455 U-e);
- the mini map and the arrangement draft, with ADR 0451's placement;
- the interface picker (ADR 0452);
- this Mac's displays, with only the operations that exist locally:
  brightness, the DDC/CI switch, Disconnect, Reconnect, Forget, Refresh,
  and musterd's stored "Ask before dimming" (the setting only; nothing
  dims, §6);
- the menu bar mode and Quit fields, and Settings navigation.

Not part of this ADR, and no field or number is allocated for them:

- S10: `remote_capture` and `remote_capture_allowed`, and lock together
  (`follow_desk_locks` is stored but has no effect, so it is not shown);
- S13: remote display groups, Dim all, Restore, the outcome strip, "Who
  can change these displays", `ATTENTION_DIM_RESULT` and the `monitors.v1`
  half of `NEEDS_UPDATE`. "Ask before dimming" moved here from S13 when
  the Settings slice needed it (§6): it writes a setting musterd already
  stores, and S13 makes it ask.

Never part of it: a clipboard switch, a per-right grant, or a one-way
share.

### 2. The contract (`app.proto`)

#### 2.1 Numbers

| Proto | Message | Field | No. | |
|---|---|---|---|---|
| `app.proto` | `ViewModel` | `DeskView desk` | 370 | new |
| `app.proto` | `ViewModel` | `MonitorsView monitors` | 371 | new |
| `app.proto` | `ViewModel` | `MenuBarView menu_bar` | 372 | S15, unchanged |
| `app.proto` | `ViewModel` | `SettingsTarget settings_section` | 373 | new |
| `app.proto` | `Intent` | `DeskIntent desk` | 370 | new |
| `app.proto` | `Intent` | `MonitorsIntent monitors` | 371 | new |
| `app.proto` | `Intent` | `menu_panel` / `menu_action` | 372 / 373 | S15; `menu_action` now carries every `PanelAction` |
| `app.proto` | `Intent` | `OpenSettings open_settings` | 374 | new |
| `app.proto` | `Intent` | 375 | — | free (S19, open at login) |
| `app.proto` | `Effect` | `CopyText copy_text` | 16 | new |
| `app.proto` | `AttentionKind` | `ATTENTION_CLIPBOARD_NOTICE` | 11 | new |
| `app.proto` | `MenuAttentionRow` | `allow` | 8 | reserved by number and name |
| `app.proto` | `MenuAction` | `rights` | 3 | reserved by number and name |
| `app.proto` | `Presentation` | `PRESENTATION_EXPAND_FORM` | 2 | reserved by number and name |
| `app.proto` | `DeskRightCode`, `RightOption`, `AllowForm` | — | — | deleted |
| `app.proto` | `DeskView` | `loading_text` | 41 | new (gaps the Swift slices found) |
| `app.proto` | `DeskMemberRow` | `share_action`, `presence_text` | 14, 15 | new (gaps) |
| `app.proto` | `DeskTileView` | `a11y_value` | 15 | new (gaps) |
| `app.proto` | `DeskDraftView` | `select_hint` | 18 | new (gaps) |
| `app.proto` | `PermissionRow` | `Tone tone` | 12 | new (gaps) |
| `app.proto` | `MonitorsView` | `loading_text`, `ask_before_dim`, `ask_before_dim_label` | 9, 10, 11 | new (gaps) |
| `app.proto` | `MonitorsIntent` | `bool set_ask_before_dim` | 3 | new (gaps); writes the existing `MonitorsRequest.set_ask_before_dim = 13` |
| `muster.proto` | `DeskStatus` | `sending_to`, `visitor`, `end` | 11, 12, 13 | new (§3) |
| `muster.proto` | `DeskTile` | `name` | 6 | new |
| `muster.proto` | `DeskPermissions` | `holder_path` | 6 | new |
| `muster.proto` | `MonitorsStatus` | `listed` | 7 | new |
| `muster.proto` | `MonitorsStatus` / `MonitorsRequest` | 4 / 4-7 | — | stay free (S13) |
| `muster.proto` | `DeskRequest` | 12-13 | — | stay free (S10, `remote_capture`; ADR 0429, `restart_adapter`) |
| `desk.proto` | — | — | — | unchanged |

Every number was checked free on every local and remote branch on
2026-12-11. The rows marked "gaps" were added on 2026-12-12, after the
Swift slices (S17, S18) found text and decisions Rust did not supply; they
were checked free on every local and remote branch that day, and none
takes an S10 or S13 number.

#### 2.2 What changes in the S15 types

- `DeskRightCode`, `RightOption` and `AllowForm` are deleted. Only
  generated bindings and `allow: None` in `menu_bar.rs` used them.
- `MenuAttentionRow`: `reserved 8; reserved "allow";`.
- `MenuAction`: `reserved 3; reserved "rights";`. Its comment now covers
  any `PanelAction` from the panel or Settings. `dont_ask` stays for S13's
  Dim all; app-core ignores it for `allow`, `add` and every grant.
- `Presentation`: `reserved 2; reserved "PRESENTATION_EXPAND_FORM";`.
- `Confirm`: the panel shows it inline (the panel never takes key focus
  for a sheet); Settings shows it as a sheet or an alert.
- `AttentionKind` gains `ATTENTION_CLIPBOARD_NOTICE = 11`.
- `Effect` gains `CopyText copy_text = 16`: the shell puts the text on
  this Mac's clipboard and answers OK. Android, Windows and HarmonyOS
  never receive it.

These types ship only inside one bundle: the Rust core and each shell
build from the same `app.proto`. They still follow the reserved
convention at the top of `app.proto`.

#### 2.3 Messages

New enums prefix their values with the enum's name, so SwiftProtobuf and
C# strip it. `muster.v1` enums and messages are reused only where the view
adds no state: `DeskMode`, `DeskRect`, `DeskSide`, `DeskPlace`,
`MonitorMethod` and `MonitorWrite`.

```proto
// ------------------------------------------------ sharing and displays
//
// Sharing between Macs and this Mac's displays on a macOS desktop
// (ADR 0436). One switch shares keyboard and mouse and the clipboard with
// every shared Mac, and each added Mac has one share right (ADR 0455).
// Every message that carries PanelActions carries the `key` they are sent
// back with: a button sends Intent.menu_action{row_key: key, action_id:
// id}. Controls that carry a value send DeskIntent or MonitorsIntent.
// Shells never compose a key and never read an id.

// One direction of sharing with one Mac.
enum AccessState {
  ACCESS_STATE_NONE = 0;
  ACCESS_STATE_FULL = 1;           // keyboard, mouse and the clipboard can cross
  ACCESS_STATE_POINTER_ONLY = 2;   // the receiving Mac is locked: the pointer only
  ACCESS_STATE_WAITING = 3;        // the other Mac has not shared with this Mac
  ACCESS_STATE_NOT_SHARING = 4;    // a Mac's switch is off, this one's or the other's
  ACCESS_STATE_UNAVAILABLE = 5;    // the text names the reason
  ACCESS_STATE_NEEDS_UPDATE = 6;   // the other Mac has no desk.v1
  ACCESS_STATE_RELAY_BLOCKED = 7;  // only a relayed path, and relay is not allowed
  ACCESS_STATE_OFFLINE = 8;
  ACCESS_STATE_NOT_SHARED = 9;     // this Mac's share right for it is off: both ways
  ACCESS_STATE_KEYBOARD_ONLY = 10; // no clipboard from it: it may run an older Muster
  ACCESS_STATE_ACTIVE = 11;        // in use now
  ACCESS_STATE_CONNECTING = 12;
}

message AccessLine {
  AccessState state = 1;
  Tone tone = 2;
  string text = 3;
}

// The panel and Settings view of sharing (ViewModel.desk).
message DeskView {
  bool supported = 1;                  // true whenever present
  string key = 2;                      // "desk": the row key of this message's actions
  bool loading = 3;                    // musterd has not answered the watch yet
  muster.v1.DeskMode mode = 4;         // app-core sets NEEDS_PERMISSION itself
  Tone tone = 5;
  string status = 6;
  string detail = 7;                   // Secure Input, the interface that is down
  PanelAction status_fix = 8;          // "Fix…" beside the status line
  bool enabled = 9;                    // "Share with other Macs" (DeskPolicy.enabled)
  string switch_label = 10;
  string switch_caption = 11;          // what the switch shares now
  bool switch_editable = 12;
  string switch_disabled_reason = 13;
  PanelAction switch_action = 14;      // right-click: Pause Sharing or Resume Sharing
  string concealed_note = 15;
  string sending_to = 16;              // the Mac this Mac's input is on; "" at home
  string visitor = 17;                 // the Mac using this Mac; "" for none
  string release_hint = 18;            // SENDING and POINTING only
  string release_chord = 19;           // "⌃⌥⇧X"
  PanelAction take_back = 20;          // RECEIVING and RECEIVING_POINTER only
  PanelAction resume = 21;             // STOPPED with the switch on
  string stopped_by = 22;
  repeated DeskMemberRow members = 23; // every added Mac, in Rust's order
  uint32 panel_members = 24;           // how many of them the panel shows (at most 4)
  More members_more = 25;              // the panel's remainder; its row sends `manage`
  repeated DeskCandidateRow candidates = 26;
  repeated PermissionRow permissions = 27;
  DeskLayoutView layout = 28;          // the mini map; absent with no tile
  DeskDraftView draft = 29;            // present while the arrangement sheet is open
  bool allow_relay = 30;               // "Allow sharing over relay connections"
  string interface = 31;               // the selected DeskChoice.value
  repeated DeskChoice interface_options = 32;  // "Connect over" (ADR 0452)
  string empty_text = 33;
  PanelAction empty_action = 34;
  string notice = 35;                  // the last refused write, until the next success
  Tone notice_tone = 36;
  uint64 paused_for_quit = 37;         // a DeskIntent.pause_for_quit id, once it answered OK
  string members_tile = 38;            // Settings › Members: "Shared Macs: 2"
  PanelAction manage = 39;             // Manage…: Settings › Shared Macs
  string release_line = 40;            // Settings › Release, the chord's sentence; "" while loading
  string loading_text = 41;            // beside this Mac's switch while `loading`; "" otherwise
}

// A value a picker offers.
message DeskChoice {
  string value = 1;                    // sent back unchanged
  string label = 2;
  string detail = 3;                   // "Prefers Thunderbolt"; "" for none
}

// One added Mac.
message DeskMemberRow {
  string key = 1;                      // "desk.member.<device id>"
  string device_id = 2;
  string name = 3;
  Presence presence = 4;
  uint32 color_slot = 5;
  bool share = 6;                      // this Mac's one right for it (DeskGrant.share)
  string share_label = 7;              // "Share with Mac-B"
  AccessLine inbound = 8;              // it, onto this Mac
  AccessLine outbound = 9;             // this Mac, onto it
  AccessLine summary = 10;             // the panel's one line
  string path_label = 11;              // "Direct · 2 ms", "Over a relay"; "" when not linked
  repeated PanelAction actions = 12;   // Settings: Remove… (Confirm, DESTRUCTIVE)
  repeated PanelAction menu_actions = 13;  // right-click: Stop Sharing with Mac-B… (Confirm)
  // What the "Share with {mac}" switch sends when flipped, in the panel and
  // in Settings: while `share` is off, Share with a Confirm (never
  // offer_dont_ask); while on, an action sent at once. Sent as menu_action.
  PanelAction share_action = 14;
  string presence_text = 15;           // "Online", "Reconnecting", "Offline"; "" while unknown
}

// A paired Mac that can be added.
message DeskCandidateRow {
  string key = 1;                      // "desk.candidate.<device id>"
  string device_id = 2;
  string name = 3;
  string detail = 4;                   // "Mac-B added this Mac", "Needs Muster 1.7 or later"
  bool invited_me = 5;
  PanelAction add = 6;                 // Add… with a Confirm; disabled without desk.v1
}

// How a tile is drawn.
enum TileState {
  TILE_STATE_ONLINE = 0;
  TILE_STATE_PAUSED = 1;               // that Mac is not sharing, or not shared: dashed
  TILE_STATE_OFFLINE = 2;              // shown from the cache: hatched
}

// One side of one Mac another Mac can be put on (ADR 0451).
message DeskPlaceOption {
  muster.v1.DeskSide side = 1;
  string of = 2;                       // the other Mac's device id
  string label = 3;                    // "Right of Mac-A"
  bool enabled = 4;
  string disabled_reason = 5;
}

// One display on the mini map or in the arrangement draft.
message DeskTileView {
  string key = 1;                      // "desk.tile.<device id>/<display uuid>"
  string device_id = 2;
  string uuid = 3;
  muster.v1.DeskRect rect = 4;         // desk points
  string title = 5;                    // the display's name
  string mac_label = 6;                // the Mac's name, on its label tile
  uint32 color_slot = 7;
  bool this_mac = 8;
  TileState state = 9;
  bool pointer_here = 10;              // the pointer is on this Mac now (its label tile)
  string a11y_position = 11;           // an adjacency sentence
  bool label_tile = 12;                // the tile that carries its Mac's label
  repeated PanelAction actions = 13;   // context menu: Arrange…, Stop Sharing with Mac-B…
  repeated DeskPlaceOption places = 14;  // label tile only; sent as DeskIntent.place
  string a11y_value = 15;              // spoken: the Mac on its label tile, PAUSED or OFFLINE, the pointer
}

// The pointer's crossing on the mini map, between two label tiles.
message DeskArrow {
  string from_tile = 1;
  string to_tile = 2;
}

message DeskLayoutView {
  string key = 1;                      // "desk.layout"
  repeated DeskTileView tiles = 2;
  muster.v1.DeskRect extent = 3;       // the union of the tiles
  DeskArrow arrow = 4;                 // absent while no input crosses
  PanelAction arrange = 5;             // Arrange… (RAISE_MAIN_WINDOW)
}

// A guide drawn while a dragged tile snaps, in desk points.
message SnapGuide {
  bool vertical = 1;
  double at = 2;
  double from = 3;
  double to = 4;
}

message DraftIssue {
  repeated string tile_keys = 1;
  Tone tone = 2;                       // FAILED blocks Apply; ATTENTION and PLAIN do not
  string text = 3;
}

// The arrangement sheet over Settings › Shared Macs.
message DeskDraftView {
  string key = 1;                      // "desk.draft"
  repeated DeskTileView tiles = 2;
  muster.v1.DeskRect extent = 3;
  repeated SnapGuide guides = 4;       // while a drag snaps
  repeated DraftIssue issues = 5;
  string selected = 6;                 // a tile key; "" for none
  string selected_detail = 7;          // "Studio Display · Mac-B · 2560 × 1440"
  double selected_x = 8;               // the inspector, in desk points
  double selected_y = 9;
  bool modified = 10;
  PanelAction apply = 11;              // disabled, with the reason, while an issue blocks
  PanelAction apply_mine = 12;         // present with a conflict
  PanelAction revert = 13;
  PanelAction auto_arrange = 14;
  PanelAction cancel = 15;             // closes the sheet; Escape sends it too
  string conflict = 16;                // "Mac-C changed the arrangement"; "" for none
  PanelAction load_theirs = 17;        // present with a conflict
  string select_hint = 18;             // the inspector's line while no tile is selected; "" otherwise
}

enum PermissionKind {
  PERMISSION_KIND_UNSPECIFIED = 0;
  PERMISSION_KIND_ACCESSIBILITY = 1;
  PERMISSION_KIND_INPUT_MONITORING = 2;
  PERMISSION_KIND_POST_EVENT = 3;
}

enum PermissionState {
  PERMISSION_STATE_UNKNOWN = 0;
  PERMISSION_STATE_GRANTED = 1;
  PERMISSION_STATE_MISSING = 2;
  PERMISSION_STATE_RESTART_REQUIRED = 3;
}

// One permission musterd needs to share this keyboard and mouse.
message PermissionRow {
  string key = 1;                      // "desk.permission.<kind>"
  PermissionKind kind = 2;
  PermissionState state = 3;
  string title = 4;                    // "Accessibility"
  string state_text = 5;
  string needed_for = 6;
  string holder_name = 7;              // "musterd": the program System Settings lists
  string holder_path = 8;              // its path, for ＋ in System Settings
  string instruction = 9;
  bool required = 10;                  // sharing is on and a Mac is shared
  repeated PanelAction fixes = 11;     // request, open_settings, restart_service, copy_path
  Tone tone = 12;                      // its glyph and state text: FAILED only while required
}

enum ApplyMode {
  APPLY_MODE_ON_RELEASE = 0;           // one COMMIT when the slider is released
  APPLY_MODE_CONTINUOUS = 1;           // previews while dragging, then a COMMIT
}

enum DisplayBlock {
  DISPLAY_BLOCK_NONE = 0;
  DISPLAY_BLOCK_LOCKED = 1;
  DISPLAY_BLOCK_COVERED = 2;
  DISPLAY_BLOCK_ASLEEP = 3;
  DISPLAY_BLOCK_NO_CONTROL = 4;
}

// One display's brightness.
message MonitorRow {
  string key = 1;                      // "monitors.<display uuid>"
  string uuid = 2;
  string title = 3;
  string detail = 4;                   // "External · 27-inch · 2560 × 1440 · 60 Hz"
  bool built_in = 5;
  muster.v1.MonitorMethod method = 6;
  string method_text = 7;              // the Control line
  ApplyMode apply = 8;
  uint32 preview_interval_ms = 9;      // CONTINUOUS: previews no faster than this
  bool has_level = 10;
  uint32 applied_percent = 11;         // the last verified level
  bool has_target = 12;
  uint32 target_percent = 13;          // the level waiting or in flight
  muster.v1.MonitorWrite write = 14;
  DisplayBlock block = 15;
  Tone tone = 16;
  string state_text = 17;
  bool ddc_available = 18;
  bool ddc_enabled = 19;               // "Use DDC/CI for this display"
  repeated PanelAction actions = 20;   // Disconnect… (Confirm), Refresh, Try Again
  string a11y_label = 21;              // "Studio Display brightness"
}

message MonitorGroup {
  string key = 1;                      // "monitors.group.<device id>"
  string device_id = 2;
  string title = 3;                    // "This Mac"
  bool this_mac = 4;
  bool expanded = 5;
  Presence presence = 6;
  string summary = 7;                  // "2 displays"
  repeated MonitorRow rows = 8;
}

message DisconnectedMonitor {
  string key = 1;                      // "monitors.disconnected.<display uuid>"
  string uuid = 2;
  string title = 3;
  repeated PanelAction actions = 4;    // Reconnect, Forget
}

// This Mac's displays (ViewModel.monitors). Remote groups, Dim all and
// Restore are ADR 0433's and take the next free numbers.
message MonitorsView {
  bool supported = 1;                  // true whenever present
  bool loading = 2;                    // the displays are not listed yet
  string scope_label = 3;              // "This Mac"
  repeated MonitorGroup groups = 4;    // this Mac's only, until ADR 0433
  repeated DisconnectedMonitor disconnected = 5;
  string notice = 6;
  Tone notice_tone = 7;
  string empty_text = 8;               // set only once listed
  string loading_text = 9;             // "Reading displays…" while `loading`; "" otherwise
  bool ask_before_dim = 10;            // musterd's monitors.ask_before_dim, once listed
  string ask_before_dim_label = 11;    // its switch in Settings › Displays; "" while loading
}

// A Settings page. UNSPECIFIED is no choice: macOS shows General, iOS the
// list.
enum SettingsSection {
  SETTINGS_SECTION_UNSPECIFIED = 0;
  SETTINGS_SECTION_GENERAL = 1;
  SETTINGS_SECTION_MEMBERS = 2;
  SETTINGS_SECTION_ACCESS = 3;
  SETTINGS_SECTION_NETWORK = 4;
  SETTINGS_SECTION_THIS_DEVICE = 5;
  SETTINGS_SECTION_SHARED_MACS = 6;
  SETTINGS_SECTION_DISPLAYS = 7;
  SETTINGS_SECTION_INTEGRATIONS = 8;
  SETTINGS_SECTION_FILE_PROTECTION = 9;
}

// A one-shot request to show a Settings page (ViewModel.settings_section).
message SettingsTarget {
  SettingsSection section = 1;
  uint64 id = 2;                       // grows with each OpenSettings: apply once per id
}

// Intent.open_settings: the page to show, also sent by a sidebar choice.
message OpenSettings {
  SettingsSection section = 1;
}

// Sharing controls that carry a value (Intent.desk). Buttons are
// PanelActions sent as Intent.menu_action.
message DeskIntent {
  oneof op {
    bool set_enabled = 1;              // "Share with other Macs"
    DeskShare set_share = 2;           // "Share with {mac}" off only; on is share_action
    bool set_allow_relay = 3;
    string set_interface = 4;          // a DeskChoice.value
    DragTile drag_tile = 5;
    string select_tile = 6;            // a tile key; "" clears
    MoveTile move_tile = 7;            // the inspector's X and Y
    muster.v1.DeskPlace place = 8;     // a DeskPlaceOption, applied at once (ADR 0451)
    uint64 pause_for_quit = 9;         // Pause Sharing and Quit; echoed in DeskView.paused_for_quit
  }
}

// A member's share right turned off. app-core drops `on: true`: a share
// is turned on only through DeskMemberRow.share_action and its Confirm,
// so no surface grants in one click (ADR 0436 §5).
message DeskShare {
  string device_id = 1;
  bool on = 2;
}

// A dragged tile's top-left corner in desk points; `end` on release.
message DragTile {
  string key = 1;
  double x = 2;
  double y = 3;
  bool end = 4;
  double canvas_scale = 5;             // canvas points per desk point
}

message MoveTile {
  string key = 1;
  double x = 2;
  double y = 3;
}

// Display controls that carry a value (Intent.monitors).
message MonitorsIntent {
  oneof op {
    SetLevel set_level = 1;
    SetDdc set_ddc = 2;
    bool set_ask_before_dim = 3;       // "Ask before dimming" (MonitorsRequest.set_ask_before_dim)
  }
}

message SetLevel {
  string key = 1;                      // a MonitorRow key
  uint32 percent = 2;
  bool commit = 3;                     // false: a preview, CONTINUOUS rows only
}

message SetDdc {
  string key = 1;
  bool enabled = 2;
}

// Effect.copy_text: put the text on this Mac's clipboard.
message CopyText {
  string text = 1;
}
```

`ViewModel`, `Intent` and `Effect` gain:

```proto
// ViewModel
  DeskView desk = 370;                    // ADR 0436: macOS desktops only
  MonitorsView monitors = 371;            // ADR 0436: macOS desktops only
  SettingsTarget settings_section = 373;  // ADR 0436: one-shot
// Intent (oneof it)
  DeskIntent desk = 370;
  MonitorsIntent monitors = 371;
  OpenSettings open_settings = 374;
// Effect (oneof ef)
  CopyText copy_text = 16;
```

#### 2.4 When the views are present

- `ViewModel.desk` is present on a macOS desktop core (`!embedded`, as
  `MenuBarView.supported`) and absent on phones and embedded cores. Until
  the first `DeskStatus`, and after the watch ends until musterd answers
  again, it carries only `supported`, `key`, `loading = true`,
  `loading_text` ("Checking sharing…"), `switch_label`,
  `switch_editable = false`, `concealed_note` and `manage`
  (navigation, not a claim: the Members tile keeps Manage… while musterd
  restarts, and `members_tile` stays empty); the menu bar mode reads IDLE
  then.
- `ViewModel.monitors` is present on the same cores while musterd has a
  monitors helper. An `Unavailable` answer removes it until a later watch
  succeeds. `loading` holds until `MonitorsStatus.listed`, with
  `loading_text` ("Reading displays…"); `ask_before_dim` and its label are
  set only once listed.
- Swift shows the Shared Macs and Displays pages and panel sections when
  `supported` is true, never by platform or text.
- `settings_section` is absent until the first `OpenSettings`.

#### 2.5 Routing: typed intents and `menu_action`

Controls that carry a value are typed intents:

| Intent | app-core sends |
|---|---|
| `DeskIntent.set_enabled(b)` | `DeskRequest.set_enabled(b)` |
| `DeskIntent.set_share{device_id, on: false}` | `DeskRequest.set_rights(DeskGrant{device_id, share: false})`; `on: true` is dropped and logged, since a share is turned on only through `share_action` (§5) |
| `DeskIntent.set_allow_relay(b)` | `DeskRequest.set_options(DeskOptions{allow_relay: b})` |
| `DeskIntent.set_interface(v)` | `DeskRequest.set_options(DeskOptions{interface: v})`, only when `v` is not the selected value (§5) |
| `DeskIntent.drag_tile`, `select_tile`, `move_tile` | nothing: the app-core draft only |
| `DeskIntent.place(p)` | `DeskRequest.place(p)` |
| `DeskIntent.pause_for_quit(id)` | `DeskRequest.set_enabled(false)`; on OK, `paused_for_quit = id` |
| `MonitorsIntent.set_level{key, percent, commit}` | `MonitorsRequest.set_level(MonitorSetLevel{uuid, level: percent / 100, commit})` |
| `MonitorsIntent.set_ddc{key, enabled}` | `MonitorsRequest.set_ddc(MonitorDdc{uuid, enabled})` |
| `MonitorsIntent.set_ask_before_dim(b)` | `MonitorsRequest.set_ask_before_dim(b)`; a refusal sets the FAILED notice (§6) |
| `OpenSettings{section}` | nothing to musterd; sets `settings_section` and shows Settings |

Every button is a `PanelAction`, sent as
`Intent.menu_action{row_key, action_id}`. `menu_bar::action` hands the
`desk…` and `monitors…` row keys to the desk and monitors modules before
its S15 handling.

#### 2.6 Row keys and action ids

Row keys (`<id>` is a device id, `<uuid>` a display UUID):

| Row key | Carried by |
|---|---|
| `desk` | `DeskView` |
| `desk.member.<id>` | `DeskMemberRow` |
| `desk.candidate.<id>` | `DeskCandidateRow` |
| `desk.permission.<kind>` | `PermissionRow` and its attention row; `<kind>` is `accessibility`, `input_monitoring` or `post_event` |
| `desk.layout` | `DeskLayoutView` |
| `desk.tile.<id>/<uuid>` | `DeskTileView` |
| `desk.draft` | `DeskDraftView` |
| `desk.invite.<id>` | `ATTENTION_DESK_INVITE` |
| `desk.interrupted` | `ATTENTION_DESK_INTERRUPTED` |
| `desk.ended.<at_unix_ms>` | `ATTENTION_DESK_ENDED` from `DeskStatus.end` |
| `desk.ended.chord.<lamport>/<author>/<epoch>` | `ATTENTION_DESK_ENDED` for a peer's chord stop, keyed by the stopped run |
| `desk.relay.<id>` | `ATTENTION_RELAY_BLOCKED` |
| `desk.update.<id>` | `ATTENTION_NEEDS_UPDATE` |
| `desk.clipboard_notice` | `ATTENTION_CLIPBOARD_NOTICE` |
| `monitors.group.<id>` | `MonitorGroup` |
| `monitors.<uuid>` | `MonitorRow` |
| `monitors.disconnected.<uuid>` | `DisconnectedMonitor` |
| `monitors.failed.<uuid>` | `ATTENTION_DISPLAY_FAILED` |
| `monitors.reconnect.<uuid>` | `ATTENTION_RECONNECT_FAILED` |

Action ids, protocol literals that shells never read:

| Id | On | What app-core does | Confirm | Presentation |
|---|---|---|---|---|
| `allow` | invite row | `accept_invite(DeskGrant{device_id, share: true})` | yes, never `offer_dont_ask` | — |
| `decline` | invite row | `decline_invite(id)` | — | — |
| `add` | candidate | `add_member(DeskGrant{device_id, share: true})` | yes, never `offer_dont_ask` | — |
| `remove` | member (Settings) | `remove_member(id)` | yes, DESTRUCTIVE | — |
| `stop_sharing` | member (right-click), tile (context menu) | `set_rights(DeskGrant{device_id, share: false})` | yes | — |
| `share_on` | member (`share_action` while `share` is off) | `set_rights(DeskGrant{device_id, share: true})`, only while the row offers it | yes, never `offer_dont_ask` | — |
| `share_off` | member (`share_action` while `share` is on) | `set_rights(DeskGrant{device_id, share: false})`, only while the row offers it | — | — |
| `pause_sharing`, `resume_sharing` | `desk` (`switch_action`) | `set_enabled(false)`, `set_enabled(true)` | — | — |
| `take_back` | `desk` | `release(true)` | — | — |
| `resume_desk` | `desk`, ended row (chord) | `resume(true)` | — | — |
| `turn_on` | interrupted row | `set_enabled(true)` | — | — |
| `dismiss` | attention rows | records the dismissal (§7); on `desk.clipboard_notice`, `dismiss_clipboard_notice(true)` | — | — |
| `request` | permission | `request_permission(code)` | — | — |
| `open_settings` | permission | `OpenUrl` with the System Settings pane | — | — |
| `restart_service` | permission | the gated restart (`can_restart_desktop`) | — | — |
| `copy_path` | permission | `CopyText{holder_path}` | — | — |
| `fix` | `desk` (`status_fix`) | the first fix of the first missing required permission | — | — |
| `open_muster_settings` | relay, ended, failed rows | `OpenSettings` (Shared Macs or Displays) | — | RAISE_MAIN_WINDOW |
| `manage` | `desk`: Manage… on the Members tile, and the panel's `members_more` row | `OpenSettings{SHARED_MACS}` | — | RAISE_MAIN_WINDOW |
| `add_a_mac` | `desk` (`empty_action`) | `OpenSettings{SHARED_MACS}` | — | RAISE_MAIN_WINDOW |
| `add_device` | `desk` (`empty_action`) | the existing pairing flow (`ShowInvite`) | — | RAISE_MAIN_WINDOW |
| `arrange` | `desk.layout`, tile | opens the draft and `OpenSettings{SHARED_MACS}` | — | RAISE_MAIN_WINDOW |
| `apply`, `apply_mine` | `desk.draft` | `apply_layout{tiles, base, force: false or true}` | — | — |
| `revert`, `load_theirs` | `desk.draft` | rebases the draft | — | — |
| `auto_arrange` | `desk.draft` | the draft from `arrange::arrange` | — | — |
| `cancel` | `desk.draft` | closes the draft | — | — |
| `disconnect` | monitor row | `MonitorsRequest.disconnect(uuid)` | yes, DESTRUCTIVE | — |
| `reconnect` | disconnected row, reconnect row (Try Again) | `connect(uuid)` | — | — |
| `forget` | disconnected row, reconnect row | `forget(uuid)` | — | — |
| `refresh` | DDC monitor row | `refresh(uuid)` | — | — |
| `retry` | monitor row, failed row | resends the last COMMIT app-core sent for that display, or `refresh(uuid)` | — | — |

`drafts::saves_before` gains `OpenSettings` and the ids that raise the
main window: `open_muster_settings`, `manage`, `add_a_mac`, `add_device`
and `arrange`.

#### 2.7 What Swift reads

The panel (S17) and Settings (S18) read only these fields, and branch only
on enums, `presentation`, `enabled` and presence:

- `DeskView`: every field. The panel uses `members[..panel_members]` with
  `summary`, `presence_text`, `menu_actions` and the switch (`share`,
  `share_label`, `share_action`); Settings uses all members with `share`,
  `share_label`, `share_action`, `presence_text`, `inbound`, `outbound`,
  `path_label` and `actions`. Both switches press `share_action` whichever
  way they flip, and neither sends `set_share`.
- The panel's `members_more` row ("{count} more in Muster") sends
  `DeskView.manage`, `menu_action{row_key: "desk", action_id: "manage"}`
  with its RAISE_MAIN_WINDOW, which opens Settings › Shared Macs, where
  every member is listed. It is the one exception to S15's rule that an
  "N more" row sends `Intent.open_agents` (menu-bar-ui §4.1): `More`
  carries no action, so the row borrows `manage`, which is present
  whenever `members_more` is.
- `DeskMemberRow`, `DeskCandidateRow`, `PermissionRow`,
  `DeskLayoutView`, `DeskTileView`, `DeskArrow`, `DeskDraftView`,
  `SnapGuide`, `DraftIssue`, `DeskChoice`, `DeskPlaceOption`: every field.
- `MonitorsView`, `MonitorGroup`, `MonitorRow`, `DisconnectedMonitor`:
  every field.
- `MenuBarView` (S15): `mode`, `badge`, `icon_label`, `attention`,
  `quit_keeps_sharing`, `quit_caption` and `pause_and_quit_label` now
  also follow sharing; no new field.
- `SettingsTarget`: Swift selects `section` once per `id`.
- `Effect.copy_text`.

Static titles are Swift literals in the String Catalog: the section and
page title "Shared Macs" / "共享的 Mac" (U-d), "Displays", "Add a Mac",
"Options", "Connect over", "Allow sharing over relay connections" and its
footer "Slower, and the relay can see keystroke timing.", "Release",
"Permissions", "Brightness", "Control", "Use DDC/CI for this display",
"Disconnected" and "Arrangement", the inspector's "X" and "Y", the
panel section's scope "This Mac" beside its title and the mini map's
container label "Arrangement of shared Macs". None of them carries a
value. Everything else is Rust text: Swift composes no sentence around a
Rust value, so the Release section's line is `release_line`, not a Swift
format string around `release_chord`. The words the Swift slices first
drew as literals are Rust's too: presence ("Online", "Reconnecting",
"Offline") is `presence_text`, a tile's spoken value ("Pointer is here"
and its state) is `a11y_value`, the loading lines are `loading_text`, the
inspector's empty line is `select_hint`, and a permission's colour is
`tone`.

Two catalog formats take Rust values, for VoiceOver only, and make no
sentence of them:

- "%@, %@" / "%@，%@" joins the parts of a label Swift speaks (a heading
  and its scope, a member row's name, summary and presence, a display's
  percent and state) with the punctuation `desk.a11y_join` uses, so each
  language punctuates its own lists. It adds no word.
- "Error: %@" / "错误：%@" and "Warning: %@" / "警告：%@" put an
  arrangement issue's tone before its text. They are the spoken form of
  the symbol Swift draws for the tone (`DraftIssue` shows FAILED and
  ATTENTION by symbol and colour, which VoiceOver does not read), so an
  error that blocks Apply never sounds like a note. They are the one
  exception to the rule that Swift adds no word to Rust text; the
  issue's text on screen has no such prefix (menu-bar-ui §3.4).

### 3. Daemon prerequisites (`muster.proto`, S16-1)

All are answers of the local owner's API. Nothing is persisted: `desk.doc`
stores `desk.proto` types only. No `desk.proto` frame, field or feature
bit changes.

```proto
message DeskStatus {
  // 1-10 unchanged
  string sending_to = 11;  // the Mac this Mac's input is on (SENDING, POINTING); "" otherwise
  string visitor = 12;     // the Mac whose input is here (RECEIVING*); "" otherwise
  DeskEnd end = 13;        // why this Mac's input last came home; absent after a new crossing
}

// Why this Mac's input last came home from another Mac, when it was not
// this Mac's own doing. Memory only.
message DeskEnd {
  string device_id = 1;
  DeskReason reason = 2;
  uint64 at_unix_ms = 3;
}

message DeskTile {
  // 1-5 unchanged
  string name = 6;         // the display's name from the newest inventory; ignored in DeskLayoutApply
}

message DeskPermissions {
  // 1-5 unchanged
  string holder_path = 6;  // the program that needs the grants: musterd's own path
}

message MonitorsStatus {
  // 1-3, 5, 6 unchanged; 4 stays free
  bool listed = 7;         // the helper listed the displays in this run of musterd
}
```

- `sending_to` comes from the engine's `Source::Sending{target}`;
  `visitor` from the seat's visitor.
- `end` is recorded when a `Sending` source comes home for any reason
  but this Mac's own doing: not `NONE` (a Leave or the capture's
  release), `PAUSED`, `STOPPED`, `SECURE_INPUT`, nor this Mac's own share
  turned off (`leave_unshared`, which also leaves an earlier `end` as it
  was). It is cleared when the next crossing is admitted, and only then.
  `at_unix_ms` is wall-clock time (`SystemTime`), never the engine's
  monotonic clock, which stops while the Mac sleeps: app-core judges the
  10-minute expiry against its own wall clock. app-core shows
  `DESK_ENDED` only for `SILENCE`, `GRANT_REVOKED`, `RELEASED`,
  `LOCAL_INPUT`, `REMOTE_CONTROLLED`, `ADAPTER_DOWN`, `INTERRUPTED` and
  `INTERFACE_DOWN`.
- These fields live in the engine's status, which the watch compares, so
  a crossing wakes every watch.
- `muster desk status --json` gains `sending_to`, `visitor`, `end`,
  `tiles[].name` and `permissions.holder_path` (it serializes the proto).
  `listed` is read by the app's monitors watch only: muster-cli has no
  monitors command, so it has no CLI surface until one exists.

### 4. Watches

- app-core holds one `DeskRequest{watch: true}` and one
  `MonitorsRequest{watch: true}` on the local musterd while
  `menu.supported` (a macOS desktop core). They open beside the device
  watch in `network::load_basics`. No remote watch exists until S13.
- `Lifecycle::Background` never clears them, so the icon follows sharing
  with every window closed. `cancel_all` clears them.
- **Liveness.** Each watch task posts `Msg::DeskWatchEnded{epoch}` or
  `Msg::MonitorsWatchEnded{epoch}` on every exit path. update clears the
  slot and the stored status when the epoch matches, and reopens the
  watch with backoff, 2 s, then 4 s, then doubling to at most 30 s, while
  `menu.supported`. A `Msg::Info` success reopens a missing watch at
  once.
- Events: `Ev::Desk` gives `Msg::Desk(DeskStatus)`, `Ev::Monitors`
  `Msg::Monitors(MonitorsStatus)`. Write answers are
  `Msg::DeskAnswer{op, result}` and `Msg::MonitorsAnswer{op, uuid,
  result}`. Diagnostics are dropped from every status and never
  projected.
- **Which desk status wins.** `DeskStatus` has no revision, and musterd
  answers a write from the request's task while the watch sends from its
  own, so a write's answer can reach app-core after a newer watch event.
  While the desk watch is open and has delivered a status, the watch is
  the only source of status: an answer's status is dropped, and the
  change the write made arrives through the watch, which every change
  wakes. The answer still clears or sets `notice`, gives the
  `paused_for_quit` echo and closes or keeps the arrangement draft.
  Without a watch, or before its first status, the answer's status is
  stored, as it is the newest there is. A monitors answer carries
  `MonitorsStatus.rev` and is not applied when it is older than the
  stored status.
- `MenuPanel{open}` also sends `MonitorsRequest{list: true}`
  (DisplayServices only, never DDC).
- `Msg::Policy` compares the policy with `desk` cleared before it drops
  the Access page draft, so a sharing change keeps an open allowlist
  draft.

### 5. The sharing projection

**Sharing is on** when `policy.enabled && any(grant.share)` (ADR 0450,
ADR 0455). That one test drives `quit_keeps_sharing`,
`pause_and_quit_label`, `PermissionRow.required`, the PROBLEM badge and
the empty states, so a Mac with every grant off is as quiet as a fresh
one.

**The switch.**
- `enabled` is `DeskPolicy.enabled`. `switch_label` is "Share with other
  Macs"; `switch_caption` is "Keyboard and mouse, and the clipboard"
  (S13 swaps in a key that names displays, with the Add, Allow and Remove
  text, in one change).
- `concealed_note` is exactly "Items a password manager marks as
  concealed are never shared". Every caption, row detail and Confirm that
  says the clipboard is shared uses it (the switch caption beside it, the
  invite row's detail, Add and Allow), never an unconditional promise.
  Remove and Stop Sharing say the clipboard stops, which needs no
  caveat.
- While `enabled_by_default` holds and `stopped_reason` is `"flowbar"`,
  the switch is not editable, with `desk.disconnect_flowbar` as the
  reason.
- `switch_action` is Pause Sharing while on, Resume Sharing while off.

**Mode, status and tone.** `mode` is `DeskStatus.mode`, except that
app-core reads NEEDS_PERMISSION itself: UNAVAILABLE with `ADAPTER_DOWN`
while a required permission is missing, or OFF with a Mac added and a
required permission missing. This musterd reports `permissions` only from
a running service, and a Mac that misses a permission runs the service
with `ADAPTER_DOWN`, so with it OFF always reads "Not running" (OFF means
the desk service is not configured or not started); the OFF rule (R9)
stays for a musterd that reports its permissions while OFF.

| Mode | Status | Tone | Other fields |
|---|---|---|---|
| OFF | "Not running" | ATTENTION | — |
| READY | "Ready · {count} Macs" (shared Macs) | PLAIN | — |
| SENDING | "Controlling {mac}" (`sending_to`) | PROGRESS | `release_hint` |
| POINTING | "Moving the pointer on {mac}, which is locked" | PROGRESS | `release_hint` |
| RECEIVING | "{mac} is using this Mac's keyboard and mouse" (`visitor`) | PROGRESS | `take_back` |
| RECEIVING_POINTER | "{mac} is moving the pointer on this locked Mac" | PROGRESS | `take_back` |
| PAUSED | "Sharing is off", or the Flowbar hold | PLAIN | — |
| INTERRUPTED | "Sharing stopped after repeated interruptions" | FAILED | the interrupted row |
| NEEDS_PERMISSION | "Waiting for permission: {permission}" | FAILED | `status_fix` |
| UNAVAILABLE with `INTERRUPTED` | "Interrupted · resuming" | PROGRESS | — |
| UNAVAILABLE with `INTERFACE_DOWN` | the reason | ATTENTION | `detail`: "Not connected over {interface}" |
| UNAVAILABLE, other | "Unavailable: {reason}" (the first reason) | ATTENTION once a Mac is shared, else PLAIN | — |
| STOPPED | "Stopped by {mac}", "Stopped by {author}, via {mac}" or "Stopped with {chord}" | ATTENTION | `stopped_by`, `resume` |

`detail` also carries Secure Input ("Typing stays on this Mac while a
password field is focused") whenever `SECURE_INPUT` is a reason.
`release_chord` is "⌃⌥⇧X". `release_line`, the line under Settings ›
Release, reads "{chord} returns your keyboard and mouse to this Mac" in
every mode once musterd has answered; `release_hint` stays the panel's,
for SENDING and POINTING only.

**Members** are every entry in `policy.grants`, ordered online first,
then by name, then by id. The panel shows `panel_members` (at most 4)
and `members_more` counts the rest; its row sends `manage` (§2.7). Each
row's `share` is `DeskGrant.share`, read only through
`desk::shares_with`.

**Access lines.** The inbound line is that Mac using this Mac, from this
Mac's own state; the outbound line is this Mac using that Mac, from its
`DeskPeerStatus`. The first rule that holds wins:

| Direction | Condition | State | Tone | Text |
|---|---|---|---|---|
| both | `share` off (U-c) | NOT_SHARED | PLAIN | "Not shared with {mac}" on both lines |
| both | this Mac's switch off | NOT_SHARING | PLAIN | "This Mac isn't sharing" |
| both | OFF: no desk service runs | UNAVAILABLE | ATTENTION | "This Mac is unavailable: keyboard and mouse sharing isn't running" on both lines (`in_unavailable`) |
| inbound | STOPPED | UNAVAILABLE | ATTENTION | "Sharing is stopped" |
| inbound | its path is RELAY and `allow_relay` is off | RELAY_BLOCKED | ATTENTION | "Not connected directly — sharing over a relay is off" |
| inbound | it is the visitor | ACTIVE | PROGRESS | "{mac} is using this Mac" |
| inbound | this Mac is locked | POINTER_ONLY | PLAIN | "{mac} can only move the pointer while this Mac is locked" |
| inbound | this Mac has reasons | UNAVAILABLE | ATTENTION | "This Mac is unavailable: {reason}" |
| inbound | otherwise | FULL | SUCCESS | "{mac} can use this Mac" |
| outbound | offline | OFFLINE | PLAIN | "{mac} is offline" |
| outbound | `incompatible`, or no `desk.v1` | NEEDS_UPDATE | ATTENTION | "{mac} needs Muster 1.7 or later" |
| outbound | linked neither way yet | CONNECTING | PLAIN | "Connecting to {mac}…" |
| outbound | reason `INTERFACE_DOWN` | UNAVAILABLE | ATTENTION | "Not connected over {interface}" |
| outbound | reason `PAUSED` | NOT_SHARING | PLAIN | "{mac} isn't sharing" |
| outbound | reason `STOPPED` | UNAVAILABLE | ATTENTION | "Sharing is stopped on {mac}" |
| outbound | `NOT_GRANTED`, or available without `rights_for_you.input` | WAITING | ATTENTION | "Waiting for {mac} to allow" |
| outbound | path RELAY without `rights_for_you.relay` | RELAY_BLOCKED | ATTENTION | "{mac} doesn't allow sharing over a relay" |
| outbound | reason `REMOTE_CONTROLLED` | UNAVAILABLE | ATTENTION | "{mac} is controlled with Muster Remote" |
| outbound | it is `sending_to` | ACTIVE | PROGRESS | "Controlling {mac}" |
| outbound | POINTER_ONLY | POINTER_ONLY | PLAIN | "{mac} is locked: the pointer only" |
| outbound | UNAVAILABLE | UNAVAILABLE | ATTENTION | "{mac} is unavailable: {reason}" |
| outbound | linked, availability UNKNOWN (its first `Status` has not arrived) | CONNECTING | PLAIN | "Connecting to {mac}…" |
| outbound | available with input, without clipboard | KEYBOARD_ONLY | ATTENTION | "This Mac can use {mac}; {mac} doesn't share its clipboard and may run an older Muster" |
| outbound | otherwise | FULL | SUCCESS | "This Mac can use {mac}" |

`summary` is the more severe line by tone (FAILED, ATTENTION, PROGRESS,
PLAIN, SUCCESS), outbound on a tie, and "Both ways" when both are FULL.
SUCCESS ranks last because FULL is the only SUCCESS line: a direction
that is limited, even plainly (offline, connecting, the other Mac paused,
a lock), says more than the other direction being open, so a one-way
FULL line is never the summary.
`path_label` is "Direct · {ms} ms", "Over {interface} · {ms} ms" for a
desk lane, or "Over a relay", from the outbound or inbound link.

`presence_text` says the presence dot in the device rows' words
(`render.device_online`, `device_reconnecting`, `device_offline`), and is
empty while the roster has not said.

Member actions: Settings has "Remove from Shared Macs…" (Confirm,
DESTRUCTIVE); the right-click and the tile context menu have "Stop
Sharing with {mac}…" (Confirm, since it stops both directions and the
clipboard).

**The member switch.** "Share with {mac}" is drawn in the panel's member
rows and in Settings › Shared Macs, and both press `share_action`
whichever way the switch flips:
- while `share` is off it is Share (`share_on`, PRIMARY), with a Confirm:
  "Share with {mac}?", whose message says what is shared, that this Mac
  can move onto {mac} again if {mac} allows it, the locked-Mac rule and
  the concealed note, with Share and Cancel. It never offers "don't ask
  again" (R12), and the panel shows it inline under the row, Settings as
  an alert;
- while `share` is on it is `share_off` (SECONDARY), sent at once: it only
  takes access away.

app-core writes `set_rights` for `share_on` or `share_off` only while the
row offers that id now, so a stale press does nothing. `DeskIntent
.set_share` still turns a share off, but app-core drops `on: true` and
logs it: no surface grants in one click. Before the Swift slices, the
panel had no member switch and the Settings switch sent `set_share`
both ways with no Confirm; the switch in two places, one of them a
one-click grant, is why turning a share on now asks everywhere.

**Candidates** are roster members of kind desktop and platform `macos`
with no entry here, in roster order. "Add…" carries a Confirm, "Add
{mac}?", whose message says what is shared, that {mac} is asked to share
too, the locked-Mac rule and the concealed note. Without `desk.v1` the
action is disabled, with "Needs Muster 1.7 or later". `invited_me` reads
"{mac} added this Mac".

**Empty states**, with sharing as defined above:
- switch off: "Turn on to move your pointer to your other Macs";
- on, no Mac shared: "Add a Mac to share this keyboard and mouse" with
  "Add a Mac…";
- no candidate: "Your other Macs need Muster 1.7 or later", or "No other
  Macs are paired" with "Add a Device…".

**Writes.** A refused write sets `notice` (tone FAILED), rendered from
the error, until the next success. Errors are never only a toast. Grants
stay receiver-owned: app-core writes only this Mac's entries, and an
invite only asks.

**The interface picker.** `interface_options` are Automatic ("Prefers
Thunderbolt", value `auto`), Thunderbolt (`thunderbolt`), Wi-Fi (`wifi`),
Ethernet (`ethernet`) and PeerLink (`peerlink`), the values `muster desk
options --interface` accepts, plus the current value when it is a BSD
name set from the CLI. `interface` is `DeskPolicy.interface`, with a
stored "" read as `auto`. musterd treats every interface write, even of
the same value, as a reset: this Mac and every peer forget the lanes they
learned (ADR 0452). So app-core sends `set_interface(v)` only when `v`
differs from the selected value, and sends nothing before musterd has
said what is selected; a shell sends every selection.

**Members tile.** Settings › Members shows `members_tile` ("Shared Macs:
{count}") with `manage`, whenever `supported`. While `loading`, `manage`
is present and `members_tile` is empty: the count is not claimed until
musterd answers.

### 6. The displays projection

- `scope_label` is "This Mac"; one `MonitorGroup` for this Mac, expanded,
  with "{count} displays".
- `title` comes from `muster_monitors::inventory::display_name`, with
  words from the `monitors` catalog; an unnamed display is numbered.
  `detail` comes from `inventory::detail_line`.
- `apply` and `preview_interval_ms` come from
  `muster_monitors::control` (DDC is ON_RELEASE; DisplayServices and
  software are CONTINUOUS, 50 ms). Percent is level × 100, rounded.
- `method_text`: the method's name; for a software fallback (SOFTWARE
  with DDC available and enabled), "Software dimming · the display
  stopped answering DDC/CI"; while STALE, "{method} · Last read {minutes}
  min ago".
- Write states: PENDING shows the target; DEFERRED reads "Applies when
  the displays settle"; FAILED clears the target, keeps
  `applied_percent`, and reads "Couldn't change brightness" with Try
  Again.
- Blocks LOCKED, COVERED, ASLEEP and NO_CONTROL each have a text.
- Disconnect…: a Confirm, "Disconnect {display}?" / "It turns off as if
  unplugged until you reconnect it here or restart this Mac.",
  DESTRUCTIVE. With `LAST_DISPLAY` it is disabled, with "Keep at least
  one display connected"; with `UNAVAILABLE` it is absent.
- Refresh on DDC rows. Disconnected displays offer Reconnect and Forget.
- `loading` is `!listed`, with `loading_text` ("Reading displays…");
  `empty_text` ("Brightness can't be changed on these displays") is set
  only once listed.
- "Ask before dimming": `ask_before_dim` is `MonitorsStatus
  .ask_before_dim`, and `ask_before_dim_label` is set once listed. The
  switch sends `MonitorsIntent.set_ask_before_dim`, which app-core writes
  as `MonitorsRequest.set_ask_before_dim` under its own op name, so a
  refusal sets the FAILED notice like any other write. It stores the
  setting only: there is no Dim control until S13, and no text here
  promises display control of another Mac.
- `notice` is Flowbar's brightness sync (`monitors.flowbar_brightness_sync`)
  or the last refused request. The app-core module `update/monitors.rs`
  owns it; the S15 `crate::monitors::notice` moves there.
- The share switch never gates these local controls.

### 7. Permission rows and attention rows

**Permission rows** come from `DeskStatus.permissions`, three kinds held
by musterd:

- Accessibility;
- Input Monitoring, the worse of `input_monitoring` and `listen_event`,
  hidden while unknown;
- Post Event, "Control by other Macs".

`holder_name` is "musterd" and `holder_path` is
`DeskPermissions.holder_path`. `instruction` reads "In System Settings,
turn on musterd. If it isn't listed, click ＋ and add the program above."
`required` holds only while sharing is on (§5). `restart_required` marks
every GRANTED row RESTART_REQUIRED. `tone` colours the glyph and the
state text: GRANTED is SUCCESS; MISSING is FAILED and RESTART_REQUIRED
ATTENTION only while `required`, otherwise PLAIN; UNKNOWN is PLAIN. A
permission no enabled feature needs is never shown as a problem
(menu-bar-ui §4.10); Swift used to derive this and now draws `tone`. Fixes, the first PRIMARY: `request`
while not determined; `open_settings`; `restart_service` while RESTART
REQUIRED; `copy_path`. No Screen Recording row is produced: nothing in
sharing needs it, and Settings › This device keeps its own row.

**Attention rows** this ADR adds:

| Kind | Key | Tone | Actions |
|---|---|---|---|
| PERMISSION | `desk.permission.<kind>` | FAILED | the row's fixes |
| DESK_INTERRUPTED | `desk.interrupted` | FAILED | Turn On Again, Dismiss |
| RECONNECT_FAILED | `monitors.reconnect.<uuid>` | FAILED | Try Again, Forget |
| DISPLAY_FAILED | `monitors.failed.<uuid>` | FAILED; ATTENTION for a software fallback | Try Again or Open Settings…, Dismiss |
| DESK_ENDED | `desk.ended.<at>`, `desk.ended.chord.<run>` | ATTENTION; FAILED for ADAPTER_DOWN | Resume Sharing (a peer's chord), Open Settings… (GRANT_REVOKED), Dismiss |
| RELAY_BLOCKED | `desk.relay.<id>` | ATTENTION | inbound: Allow Over Relay… (Open Settings), Dismiss; outbound: Dismiss |
| DESK_INVITE | `desk.invite.<id>` | ATTENTION | Allow… (Confirm, PRIMARY), Decline |
| NEEDS_UPDATE | `desk.update.<id>` | ATTENTION | Dismiss |
| CLIPBOARD_NOTICE | `desk.clipboard_notice` | ATTENTION | Dismiss, which sends `dismiss_clipboard_notice` |

- The clipboard notice (ADR 0455 U-e) shows while
  `policy.clipboard_notice`: "The clipboard is now shared along with
  keyboard and mouse", with the concealed note as detail. A fresh install
  never sets the flag.
- DESK_ENDED comes from `DeskStatus.end`, or from a peer's chord stop
  (`run.active` false, reason CHORD, `delivered_by` set). It clears on
  the next crossing, Resume or dismissal, and expires 10 minutes after
  `at_unix_ms`, judged when the view is projected. A chord stop carries
  no time: its row is keyed by the stopped run (`lamport/author/epoch`),
  so its key and its dismissal survive a reopened watch and a relaunch,
  and it expires 10 minutes after this core first saw the stop. A stop
  already there when this core first hears musterd (after a launch) is
  old news: the status line says it, and no row shows.
- RECONNECT_FAILED clears when Try Again succeeds or on Forget;
  RELAY_BLOCKED on a direct path or `allow_relay` on.
- Order: while the service is not READY, only the S15 card. Otherwise
  FAILED rows first, then the kinds in the table's order, then newest
  first, then by key; at most 3 (`ATTENTION_CAP`).
- Dismissals persist in `menu-dismissed.json` beside `menu-seen.json`,
  through the same capped store. A dismissal lasts until its row's
  condition is known to have ended, judged on each status: then the next
  interruption, relay path or update shows again. A row that does not
  show now only because its facts are not known yet, or because sharing
  with that Mac is off for now, keeps its dismissal: `desk.update.<id>`
  until that Mac reports `desk.v1` (its services arrive with its
  DeviceInfo, after the first status of a launch) or leaves the list;
  `desk.relay.<id>` until it is linked over a direct path, or relay is
  allowed both ways, or it leaves the list.
- Allow, Add and Share (`share_on`) never set `offer_dont_ask`, and
  app-core ignores `MenuAction.dont_ask` for them (R12); `set_share`
  never turns a share on.

### 8. Menu bar and Quit

S15's `MenuBarView` gains no field:

- `mode`: RECEIVING and RECEIVING_POINTER give RECEIVING; SENDING and
  POINTING give SENDING; otherwise IDLE.
- `badge`: S15's rule (ADR 0435): PROBLEM for any FAILED attention row
  that shows. From sharing these are a required permission missing,
  DESK_INTERRUPTED and DESK_ENDED for ADAPTER_DOWN (later also the
  displays' FAILED rows). NEEDS_YOU for an invite. A dismissed row no
  longer counts: dismissing the interrupted row clears PROBLEM while the
  status line still reads FAILED, as the person has seen it. Permission
  rows offer no Dismiss.
- `quit_keeps_sharing` and `pause_and_quit_label` ("Pause Sharing and
  Quit") hold while sharing is on; `quit_caption` reads "Sharing with
  your other Macs continues".
- `icon_label` adds the sharing status while not idle
  (`menu.icon_label_sharing`).

**Pause Sharing and Quit** is a handshake. Swift sends
`DeskIntent.pause_for_quit(id)` with a fresh id; app-core sends
`set_enabled(false)` and, when it answers OK, sets
`DeskView.paused_for_quit = id`. Swift terminates on the echo, or after
2 s with a logged warning. A refused write shows the `notice` and gives
no echo.

### 9. Settings navigation

- `OpenSettings{section}` (new `update/settings.rs`) sets
  `settings_section = SettingsTarget{section, id + 1}` and, unless
  Settings is the screen, navigates there through the Settings branch of
  `intent_navigate`. SHARED_MACS and DISPLAYS fall back to UNSPECIFIED on
  a core without those views.
- Swift selects `section` once per `id`. A sidebar choice sends
  `OpenSettings`, so Rust stays the source and nothing needs a reset on
  leaving.
- Category order: General, Members, Access, Network, This device, Shared
  Macs, Displays, Integrations, File protection. Shared Macs and Displays
  show while their view's `supported` holds.

### 10. The mini map and the arrangement draft

**The mini map** (`DeskView.layout`, slice S16-4b):

- **Tiles** come from `DeskStatus.doc.tiles` (the layout, not `applied`),
  in that order, for this Mac and every Mac with an entry here; another
  member's tiles are walls for this Mac and are left out. `layout` is
  absent while no tile is left. `key` is `desk.tile.<id>/<uuid>`;
  `rect` is the tile's `frame`; `extent` is the union of the listed
  frames.
- **Title:** `DeskTile.name`; an unnamed display reads
  `monitors.unnamed_built_in`, or `monitors.unnamed_external` numbered
  among its Mac's external tiles in tile order, as the Displays page
  numbers external displays (§6).
- **Label tile:** each Mac's largest tile by frame area, the first in
  tile order on a tie. Only it has `label_tile` and carries `mac_label`
  (the Mac's name; "This Mac", `menu.scope_this_mac`, on this Mac's),
  `pointer_here`, `places` and the arrow's ends (`DeskArrow` holds tile
  keys). `color_slot` is `DeskStatus.color_slots`, `this_mac` marks
  this Mac's tiles.
- **State:** OFFLINE while the Mac is offline in the roster or
  `doc.offline` lists it (drawn from the cache). Otherwise PAUSED for
  another Mac whose outbound line (§5) is NOT_SHARED (this Mac's share
  for it is off) or NOT_SHARING (its switch, or this Mac's, is off), and
  for this Mac's own tiles while its switch is off. Otherwise ONLINE.
- **`pointer_here`:** on the label tile of `sending_to` while the mode is
  SENDING or POINTING, otherwise on this Mac's label tile.
- **Arrow** (`DeskLayoutView.arrow`), following `mode`: SENDING and
  POINTING, from this Mac's label tile to `sending_to`'s; RECEIVING and
  RECEIVING_POINTER, from the visitor's label tile to this Mac's; absent
  otherwise, or when either Mac has no tile.
- **`a11y_position`:** the adjacency sentence from `arrange::seam`, as in
  the draft.
- **`a11y_value`:** what VoiceOver says as the tile's value, the same in
  the mini map and the sheet. It joins, in order and only those that
  apply: the label tile's `mac_label`; the state in words, "Offline" for
  OFFLINE, "Not shared" for PAUSED by NOT_SHARED or for a Mac with no
  entry here, "Not sharing" for PAUSED by NOT_SHARING or this Mac's
  switch; and "Pointer is here" with `pointer_here`. The parts are joined
  with `desk.a11y_join` ("{list}, {item}", "{list}，{item}"), so each
  language punctuates its list, and an ONLINE tile that is not a label
  tile says nothing. Swift used to compose "{mac}, pointer is here" and
  showed PAUSED and OFFLINE only as dashes and hatching.
- **Actions:** every tile has Arrange… (`arrange`, RAISE_MAIN_WINDOW;
  disabled with "Add a Mac first" while no Mac is shared), and the tiles
  of a Mac whose share is on also have "Stop Sharing with {mac}…"
  (`stop_sharing`, the member's Confirm, §5). `DeskLayoutView.arrange` is
  the same Arrange…. Placement (`places`) follows the draft's rule
  below; outside the draft its options are enabled as `DeskIntent.place`
  allows.

**The arrangement draft** (slice S16-4b):

- The draft lives in app-core (`state.desk.draft`). It survives
  Background and a closed window; `cancel_all` drops it. `arrange` opens
  it (disabled with "Add a Mac first" when no Mac is shared); `cancel`
  closes it.
- Its tiles come from `DeskStatus.doc.tiles` (with `local`, `built_in`
  and `name`); its base is `doc.layout`.
- `drag_tile` snaps to other tiles' edges within 8 / `canvas_scale` desk
  points and reports `guides`; `end` commits the snapped position.
  `move_tile` sets a position without snapping.
- Issues, recomputed live:
  - FAILED, blocking Apply: overlapping displays; `Topology::validate`
    errors; a frame size that differs from `local`; a display no longer
    connected; a Mac whose displays touch no other Mac's ("{mac} doesn't
    touch any other Mac", by `arrange::seam` ≥ `MINIMUM_SEAM`);
  - ATTENTION, not blocking: an offline Mac in the draft ("{mac} is
    offline; its displays may have changed");
  - PLAIN: "The pointer is on {mac} now; the new edges apply to your next
    move." when a dragged tile belongs to `sending_to` or `visitor`.
- Apply sends `apply_layout{tiles, base, force: false}`; a Conflict
  answer, or a newer layout arriving while the draft is modified, sets
  `conflict` naming the author with Load Theirs and Apply Mine
  (`force: true`). An unmodified draft rebases silently. Auto Arrange
  previews `arrange::arrange`.
- Placement (ADR 0451): each Mac's label tile offers every side of every
  other Mac (`places`), sent as `DeskIntent.place`. In the draft they are
  enabled only while it is unmodified. `a11y_position` is an adjacency
  sentence from `arrange::seam`.
- The inspector: while a tile is selected, `selected_detail`,
  `selected_x` and `selected_y`; while none is, `select_hint` ("Select a
  display to change its position") above the empty, disabled fields.

### 11. Layer edges

`muster-app-core` gains `muster-desk` and `muster-monitors`, in
`Cargo.toml`, `src/muster/scripts/check-layers.py` and `docs/MODULES.md`
(which also gains the missing `local`). Both point down a layer and
already compile into app-core through musterd. From `muster-desk`,
app-core calls only public API: `arrange::{arrange, is_connected, seam,
MINIMUM_SEAM, Peer}` and the crate-root `Panel`, `Rect` and `Topology`
through their public methods. Snapping, issues and components are new
code in app-core. No clean-room module changes. From `muster-monitors`:
`inventory::{DisplayRecord, Size, Words, DetailPart, detail_line,
display_name}` and `control::{Method, ApplyMode, PREVIEW_INTERVAL}`, so
app-core never restates the apply-mode rule or the detail line.

### 12. Text

New text goes into the `desk` and `monitors` domains and three `menu`
keys, in en and zh-Hans. Plurals are two keys chosen in Rust. Computer
terms stay English in zh-Hans: musterd, Muster Remote, Universal Control,
DDC/CI, PeerLink, Wi-Fi, Locked Use (`same = true` where identical).
Existing keys reused: `desk.disconnect_flowbar`, `menu.dismiss`,
`menu.restart_service`, `menu.scope_this_mac`, `menu.more_in_muster`,
`common.retry`, `monitors.flowbar_brightness_sync`, and
`render.device_online`, `device_reconnecting` and `device_offline` for a
member's `presence_text`. Until S13 no text promises display control:
"Ask before dimming" names the setting only.

**`desk.toml`:**

| Key | en | zh-Hans |
|---|---|---|
| `switch_label` | Share with other Macs | 与其他 Mac 共享 |
| `switch_caption` | Keyboard and mouse, and the clipboard | 键盘和鼠标，以及剪贴板 |
| `concealed_note` | Items a password manager marks as concealed are never shared | 密码管理器标记为隐藏的内容永远不会共享 |
| `pause_sharing` | Pause Sharing | 暂停共享 |
| `resume_sharing` | Resume Sharing | 恢复共享 |
| `loading` | Checking sharing… | 正在检查共享… |
| `status_not_running` | Not running | 未运行 |
| `status_ready_one` | Ready · {count} Mac | 就绪 · {count} 台 Mac |
| `status_ready_many` | Ready · {count} Macs | 就绪 · {count} 台 Mac |
| `status_sending` | Controlling {mac} | 正在控制 {mac} |
| `status_pointing` | Moving the pointer on {mac}, which is locked | 正在已锁定的 {mac} 上移动指针 |
| `status_receiving` | {mac} is using this Mac's keyboard and mouse | {mac} 正在使用这台 Mac 的键盘和鼠标 |
| `status_receiving_pointer` | {mac} is moving the pointer on this locked Mac | {mac} 正在这台已锁定的 Mac 上移动指针 |
| `status_paused` | Sharing is off | 共享已关闭 |
| `status_held_flowbar` | Off while Universal Control is connected in Flowbar | Flowbar 连接 Universal Control 期间保持关闭 |
| `status_interrupted` | Sharing stopped after repeated interruptions | 多次中断后已停止共享 |
| `status_resuming` | Interrupted · resuming | 已中断 · 正在恢复 |
| `status_waiting_permission` | Waiting for permission: {permission} | 正在等待权限：{permission} |
| `status_unavailable` | Unavailable: {reason} | 不可用：{reason} |
| `status_stopped_by` | Stopped by {mac} | 已被 {mac} 停止 |
| `status_stopped_via` | Stopped by {author}, via {mac} | 已被 {author} 停止（经由 {mac}） |
| `status_stopped_here` | Stopped with {chord} | 已通过 {chord} 停止 |
| `detail_secure_input` | Typing stays on this Mac while a password field is focused | 密码输入框处于焦点时，输入只留在这台 Mac 上 |
| `not_connected_over` | Not connected over {interface} | 未通过 {interface} 连接 |
| `fix` | Fix… | 修复… |
| `release_hint` | Press {chord} to return | 按 {chord} 返回 |
| `release_line` | {chord} returns your keyboard and mouse to this Mac | 按 {chord} 即可让键盘和鼠标回到这台 Mac |
| `take_back` | Take Back | 收回 |
| `empty_off` | Turn on to move your pointer to your other Macs | 开启后即可把指针移到你的其他 Mac 上 |
| `empty_no_macs` | Add a Mac to share this keyboard and mouse | 添加一台 Mac 来共享这套键盘和鼠标 |
| `add_a_mac` | Add a Mac… | 添加 Mac… |
| `empty_needs_update` | Your other Macs need Muster 1.7 or later | 你的其他 Mac 需要 Muster 1.7 或更高版本 |
| `empty_none_paired` | No other Macs are paired | 没有已配对的其他 Mac |
| `add_device` | Add a Device… | 添加设备… |
| `share_with` | Share with {mac} | 与 {mac} 共享 |
| `share_title` | Share with {mac}? | 要与 {mac} 共享吗？ |
| `share_message` | {mac} will be able to use this Mac's keyboard and mouse and share its clipboard, and this Mac can move onto {mac} again if {mac} allows it. While this Mac is locked, {mac} can only move its pointer. {note}. | {mac} 将可以使用这台 Mac 的键盘和鼠标并共享剪贴板；如果 {mac} 允许，这台 Mac 也可以再移到 {mac} 上。这台 Mac 锁定时，{mac} 只能移动指针。{note}。 |
| `share_confirm` | Share | 共享 |
| `members_tile` | Shared Macs: {count} | 共享的 Mac：{count} |
| `manage` | Manage… | 管理… |
| `remove` | Remove from Shared Macs… | 从共享的 Mac 中移除… |
| `remove_title` | Remove {mac}? | 要移除 {mac} 吗？ |
| `remove_message` | {mac} will no longer be able to use this Mac's keyboard and mouse or share its clipboard, and this Mac will stop moving onto {mac}. | {mac} 将不能再使用这台 Mac 的键盘和鼠标，也不再与它共享剪贴板；这台 Mac 也不会再移到 {mac} 上。 |
| `remove_confirm` | Remove | 移除 |
| `stop_sharing` | Stop Sharing with {mac}… | 停止与 {mac} 共享… |
| `stop_sharing_title` | Stop sharing with {mac}? | 要停止与 {mac} 共享吗？ |
| `stop_sharing_message` | {mac} will stop using this Mac's keyboard and mouse, this Mac will stop moving onto {mac}, and the clipboard will stop going either way. {mac} stays in Shared Macs. | {mac} 将停止使用这台 Mac 的键盘和鼠标，这台 Mac 也不再移到 {mac} 上，剪贴板也不再双向共享。{mac} 仍会留在“共享的 Mac”中。 |
| `stop_sharing_confirm` | Stop Sharing | 停止共享 |
| `in_full` | {mac} can use this Mac | {mac} 可以使用这台 Mac |
| `in_active` | {mac} is using this Mac | {mac} 正在使用这台 Mac |
| `in_pointer_only` | {mac} can only move the pointer while this Mac is locked | 这台 Mac 锁定时，{mac} 只能移动指针 |
| `in_stopped` | Sharing is stopped | 共享已停止 |
| `in_unavailable` | This Mac is unavailable: {reason} | 这台 Mac 不可用：{reason} |
| `not_shared` | Not shared with {mac} | 未与 {mac} 共享 |
| `not_sharing` | This Mac isn't sharing | 这台 Mac 未在共享 |
| `relay_off` | Not connected directly — sharing over a relay is off | 未直接连接，经由中继共享已关闭 |
| `out_full` | This Mac can use {mac} | 这台 Mac 可以使用 {mac} |
| `out_offline` | {mac} is offline | {mac} 离线 |
| `out_needs_update` | {mac} needs Muster 1.7 or later | {mac} 需要 Muster 1.7 或更高版本 |
| `out_connecting` | Connecting to {mac}… | 正在连接 {mac}… |
| `out_paused` | {mac} isn't sharing | {mac} 未在共享 |
| `out_stopped` | Sharing is stopped on {mac} | {mac} 上的共享已停止 |
| `out_waiting` | Waiting for {mac} to allow | 正在等待 {mac} 允许 |
| `out_relay` | {mac} doesn't allow sharing over a relay | {mac} 不允许经由中继共享 |
| `out_remote` | {mac} is controlled with Muster Remote | {mac} 正由 Muster Remote 控制 |
| `out_pointer_only` | {mac} is locked: the pointer only | {mac} 已锁定：只能移动指针 |
| `out_unavailable` | {mac} is unavailable: {reason} | {mac} 不可用：{reason} |
| `out_keyboard_only` | This Mac can use {mac}; {mac} doesn't share its clipboard and may run an older Muster | 这台 Mac 可以使用 {mac}；{mac} 未共享剪贴板，可能运行着较旧的 Muster |
| `both_ways` | Both ways | 双向 |
| `path_direct` | Direct · {ms} ms | 直连 · {ms} 毫秒 |
| `path_direct_unmeasured` | Direct | 直连 |
| `path_lane` | Over {interface} · {ms} ms | 经由 {interface} · {ms} 毫秒 |
| `path_relay` | Over a relay | 经由中继 |
| `add` | Add… | 添加… |
| `add_title` | Add {mac}? | 要添加 {mac} 吗？ |
| `add_message` | {mac} will be able to use this Mac's keyboard and mouse and share its clipboard, and {mac} is asked to share too. While this Mac is locked, {mac} can only move its pointer. {note}. | {mac} 将可以使用这台 Mac 的键盘和鼠标并共享剪贴板，同时会请 {mac} 也与这台 Mac 共享。这台 Mac 锁定时，{mac} 只能移动指针。{note}。 |
| `add_confirm` | Add | 添加 |
| `needs_desk` | Needs Muster 1.7 or later | 需要 Muster 1.7 或更高版本 |
| `invited_me` | {mac} added this Mac | {mac} 已添加这台 Mac |
| `invite_title` | {mac} wants to share with this Mac | {mac} 想与这台 Mac 共享 |
| `invite_detail` | Allowing lets {mac} use this Mac's keyboard and mouse and share the clipboard with it. {note}. | 允许后，{mac} 可以使用这台 Mac 的键盘和鼠标，并与它共享剪贴板。{note}。 |
| `allow` | Allow… | 允许… |
| `allow_title` | Allow {mac}? | 要允许 {mac} 吗？ |
| `allow_message` | {mac} will be able to use this Mac's keyboard and mouse and share its clipboard. While this Mac is locked, {mac} can only move its pointer. {note}. | {mac} 将可以使用这台 Mac 的键盘和鼠标并共享剪贴板。这台 Mac 锁定时，{mac} 只能移动指针。{note}。 |
| `allow_confirm` | Allow | 允许 |
| `decline` | Decline | 拒绝 |
| `turn_on_again` | Turn On Again | 重新开启 |
| `ended_silence` | {mac} stopped answering | {mac} 已无响应 |
| `ended_revoked` | {mac} stopped sharing with this Mac | {mac} 已停止与这台 Mac 共享 |
| `ended_released` | {mac} took back its keyboard and mouse | {mac} 已收回它的键盘和鼠标 |
| `ended_local_input` | Someone is using {mac} | 有人正在使用 {mac} |
| `ended_remote` | {mac} is now controlled with Muster Remote | {mac} 现在由 Muster Remote 控制 |
| `ended_adapter_down` | Keyboard and mouse sharing stopped on {mac} | {mac} 上的键盘和鼠标共享已停止 |
| `ended_interrupted` | The connection to {mac} was interrupted | 与 {mac} 的连接已中断 |
| `ended_interface_down` | The connection to {mac} over {interface} went down | 经由 {interface} 与 {mac} 的连接已断开 |
| `relay_in_title` | {mac} can't come here over a relay | {mac} 无法经由中继来到这台 Mac |
| `allow_over_relay` | Allow Over Relay… | 允许经由中继… |
| `update_title` | {mac} needs Muster 1.7 or later to share | {mac} 需要 Muster 1.7 或更高版本才能共享 |
| `clipboard_notice` | The clipboard is now shared along with keyboard and mouse | 剪贴板现在随键盘和鼠标一起共享 |
| `perm_accessibility` | Accessibility | 辅助功能 |
| `perm_input_monitoring` | Input Monitoring | 输入监控 |
| `perm_post_event` | Control by other Macs | 由其他 Mac 控制 |
| `perm_granted` | Allowed | 已允许 |
| `perm_missing` | Not allowed | 未允许 |
| `perm_restart` | Restart Muster's service to apply | 重启 Muster 服务后生效 |
| `perm_unknown` | Not checked yet | 尚未检查 |
| `perm_row_title` | musterd needs permission: {permission} | musterd 需要权限：{permission} |
| `needed_accessibility` | Needed to share this keyboard and mouse | 共享这套键盘和鼠标需要此权限 |
| `needed_input_monitoring` | Needed to move this keyboard and mouse onto other Macs | 把这套键盘和鼠标移到其他 Mac 上需要此权限 |
| `needed_post_event` | Needed for other Macs to use this Mac | 其他 Mac 使用这台 Mac 需要此权限 |
| `perm_instruction` | In System Settings, turn on musterd. If it isn't listed, click ＋ and add the program above. | 在系统设置中打开 musterd。若未列出，点“＋”添加上方的程序。 |
| `perm_request` | Request Access | 请求权限 |
| `perm_open_settings` | Open System Settings | 打开系统设置 |
| `copy_path` | Copy Path | 拷贝路径 |
| `interface_auto` | Automatic | 自动 |
| `interface_auto_detail` | Prefers Thunderbolt | 优先使用雷雳 |
| `interface_thunderbolt` | Thunderbolt | 雷雳 |
| `interface_wifi` | Wi-Fi | Wi-Fi (`same = true`) |
| `interface_ethernet` | Ethernet | 以太网 |
| `interface_peerlink` | PeerLink | PeerLink (`same = true`) |
| `arrange` | Arrange… | 排列… |
| `arrange_needs_mac` | Add a Mac first | 请先添加一台 Mac |
| `apply` | Apply | 应用 |
| `apply_mine` | Apply Mine | 应用我的排列 |
| `revert` | Revert | 还原 |
| `auto_arrange` | Auto Arrange | 自动排列 |
| `load_theirs` | Load Theirs | 载入对方的排列 |
| `conflict` | {mac} changed the arrangement | {mac} 更改了排列 |
| `issue_overlap` | Displays overlap | 显示器重叠 |
| `issue_invalid` | This arrangement can't be used | 无法使用此排列 |
| `issue_size` | {display} is now {width} × {height} | {display} 现在是 {width} × {height} |
| `issue_unknown` | {display} is no longer connected | {display} 已不再连接 |
| `issue_isolated` | {mac} doesn't touch any other Mac | {mac} 未与任何其他 Mac 相邻 |
| `issue_unreachable` | The pointer can't reach {display} from the other displays | 指针无法从其他显示器到达 {display} |
| `issue_offline` | {mac} is offline; its displays may have changed | {mac} 离线；它的显示器可能已变化 |
| `issue_pointer` | The pointer is on {mac} now; the new edges apply to your next move. | 指针现在在 {mac} 上；新的边缘从下一次移动开始生效。 |
| `apply_blocked` | Fix the issues above first | 请先解决上面的问题 |
| `place_right` | Right of {mac} | 在 {mac} 右侧 |
| `place_left` | Left of {mac} | 在 {mac} 左侧 |
| `place_above` | Above {mac} | 在 {mac} 上方 |
| `place_below` | Below {mac} | 在 {mac} 下方 |
| `place_modified` | Apply or revert the arrangement first | 请先应用或还原排列 |
| `selected_detail` | {display} · {mac} · {width} × {height} | same (`same = true`) |
| `a11y_right_of` | {display} is right of {other} | {display} 在 {other} 右侧 |
| `a11y_left_of` | {display} is left of {other} | {display} 在 {other} 左侧 |
| `a11y_above` | {display} is above {other} | {display} 在 {other} 上方 |
| `a11y_below` | {display} is below {other} | {display} 在 {other} 下方 |
| `a11y_alone` | {display} touches no other display | {display} 未与其他显示器相邻 |
| `tile_offline` | Offline | 离线 |
| `tile_not_shared` | Not shared | 未共享 |
| `tile_not_sharing` | Not sharing | 未在共享 |
| `tile_pointer` | Pointer is here | 指针在这里 |
| `a11y_join` | {list}, {item} | {list}，{item} (`same = true`: only the comma differs) |
| `select_hint` | Select a display to change its position | 选择一台显示器来更改它的位置 |
| `quit_caption` | Sharing with your other Macs continues | 与其他 Mac 的共享会继续 |
| `pause_and_quit` | Pause Sharing and Quit | 暂停共享并退出 |
| `write_failed` | Couldn't change sharing: {error} | 无法更改共享：{error} |
| `reason_locked` | locked | 已锁定 |
| `reason_asleep` | asleep | 已睡眠 |
| `reason_screens_asleep` | displays asleep | 显示器已睡眠 |
| `reason_not_on_console` | another user is using it | 另一位用户正在使用 |
| `reason_no_displays` | no displays | 没有显示器 |
| `reason_covered` | the privacy cover is up | 隐私遮罩已开启 |
| `reason_locked_use` | in Locked Use | 处于 Locked Use 中 |
| `reason_blackout` | blackout is on | 强制遮罩已开启 |
| `reason_remote_controlled` | controlled with Muster Remote | 正由 Muster Remote 控制 |
| `reason_adapter_down` | keyboard and mouse sharing isn't running | 键盘和鼠标共享未运行 |
| `reason_preparing` | starting | 正在启动 |
| `reason_paused` | not sharing | 未在共享 |
| `reason_stopped` | stopped | 已停止 |
| `reason_not_granted` | not shared with this Mac | 未与这台 Mac 共享 |
| `reason_relay_path` | reachable only over a relay | 只能经由中继连接 |
| `reason_not_member` | not in this network | 不在这个网络中 |
| `reason_busy` | in use by another Mac | 正被另一台 Mac 使用 |
| `reason_stale_geometry` | its displays changed | 它的显示器已变化 |
| `reason_stale_epoch` | sharing restarted | 共享已重新开始 |
| `reason_rate_limited` | too many attempts; trying again shortly | 尝试次数过多，稍后重试 |
| `reason_local_input` | someone is using it | 有人正在使用 |
| `reason_silence` | stopped answering | 已无响应 |
| `reason_overloaded` | overloaded | 负载过高 |
| `reason_grant_revoked` | sharing was turned off | 共享已关闭 |
| `reason_released` | taken back | 已收回 |
| `reason_display_changed` | displays changed | 显示器已变化 |
| `reason_chord` | stopped with the release keys | 已通过释放快捷键停止 |
| `reason_secure_input` | a password field is focused | 密码输入框处于焦点 |
| `reason_interrupted` | interrupted | 已中断 |
| `reason_incompatible` | runs an older Muster | 运行着较旧的 Muster |
| `reason_interface_down` | its interface is down | 接口已断开 |

**`monitors.toml`:**

| Key | en | zh-Hans |
|---|---|---|
| `loading` | Reading displays… | 正在读取显示器… |
| `ask_before_dim` | Ask before dimming | 调暗前先询问 |
| `group_display` | {count} display | {count} 台显示器 |
| `group_displays` | {count} displays | {count} 台显示器 |
| `method_display_services` | Built-in brightness | 内建亮度 |
| `method_ddc` | DDC/CI | DDC/CI (`same = true`) |
| `method_software` | Software dimming | 软件调光 |
| `method_none` | Can't be changed | 无法更改 |
| `method_software_fallback` | Software dimming · the display stopped answering DDC/CI | 软件调光 · 显示器不再响应 DDC/CI |
| `method_stale` | {method} · Last read {minutes} min ago | {method} · {minutes} 分钟前读取 |
| `write_deferred` | Applies when the displays settle | 显示器稳定后应用 |
| `write_failed` | Couldn't change brightness | 无法更改亮度 |
| `block_locked` | Unlock this Mac to change brightness | 解锁这台 Mac 后才能更改亮度 |
| `block_covered` | Brightness stays as it is while the privacy cover is up | 隐私遮罩开启期间亮度保持不变 |
| `block_asleep` | The display is asleep | 显示器已睡眠 |
| `block_no_control` | Brightness can't be changed on this display | 无法更改这台显示器的亮度 |
| `detail_built_in` | Built-in | 内建 |
| `detail_external` | External | 外接 |
| `detail_diagonal` | {inches}-inch | {inches} 英寸 |
| `detail_main` | Main | 主显示器 |
| `detail_resolution` | {width} × {height} | same (`same = true`) |
| `detail_refresh` | {hz} Hz | same (`same = true`) |
| `unnamed_built_in` | Built-in Display | 内建显示器 |
| `unnamed_external` | Display {number} | 显示器 {number} |
| `a11y_brightness` | {display} brightness | {display} 亮度 |
| `disconnect` | Disconnect… | 断开连接… |
| `disconnect_title` | Disconnect {display}? | 要断开 {display} 吗？ |
| `disconnect_message` | It turns off as if unplugged until you reconnect it here or restart this Mac. | 它会像拔掉一样关闭，直到你在这里重新连接它或重启这台 Mac。 |
| `disconnect_confirm` | Disconnect | 断开连接 |
| `keep_one_display` | Keep at least one display connected | 请至少保持一台显示器连接 |
| `reconnect` | Reconnect | 重新连接 |
| `forget` | Forget | 忘记 |
| `refresh` | Refresh | 刷新 |
| `reconnect_failed` | Couldn't reconnect {display} | 无法重新连接 {display} |
| `display_failed` | Couldn't change the brightness of {display} | 无法更改 {display} 的亮度 |
| `software_fallback` | {display} switched to software dimming | {display} 已改用软件调光 |
| `empty` | Brightness can't be changed on these displays | 无法更改这些显示器的亮度 |
| `request_failed` | Couldn't change the displays: {error} | 无法更改显示器：{error} |

**`menu.toml`:**

| Key | en | zh-Hans |
|---|---|---|
| `icon_label_sharing` | Muster: {summary} · {sharing} | Muster 状态：{summary} · {sharing} |
| `open_settings` | Open Settings… | 打开设置… |
| `cancel` | Cancel | 取消 |

A later slice may add a key with these rules (both locales, used, no
clipboard switch, no single right); renaming or removing one above is a
change to this ADR.

### 13. Slices

1. S16-0: this ADR and the plan and design amendments.
2. S16-1: the daemon prerequisites (§3).
3. S16-2: `app.proto` (§2), the regenerated Swift and HarmonyOS copies,
   and the Swift `copy_text` effect.
4. S16-3: the layer edges (§11).
5. S16-4a: the watches and state (§4); the sharing projection,
   permissions and attention rows (§5, §7); the sharing half of the menu
   bar fields (§8); with its text (§12) and tests.
6. S16-4b: the mini map (`DeskView.layout`) and the arrangement draft
   (`DeskView.draft`, §10).
7. Later commits: the displays projection (§6) and Settings navigation
   (§9); each with its text (§12) and tests.

## Alternatives

- **Keep `AllowForm` with a note, expanded inline.** It duplicates
  `Confirm`, which the panel needs anyway, and adds a second presentation
  mode for S17 to build for a form with nothing to choose.
- **Keep three bools in the view and write all three.** That contradicts
  the owner's decision and invites a per-right UI back.
- **Typed `DeskIntent` arms for add, allow and remove.** Two routes for
  one action, and `Confirm` lives on `PanelAction`.
- **Place actions as `place.<side>.<of>` ids.** An id would carry
  arguments; `DeskIntent.place` with `DeskPlaceOption` keeps ids plain.
- **Guess the target and the visitor from peers' occupancy.** Occupancy
  is a peer's last `Status` and does not say which Mac.
- **Infer "not listed yet" from `rev`.** `rev` grows before the first
  list.
- **A plain `SettingsSection` in the view.** The same section twice in a
  row could not be told from no change; the id makes it one-shot like
  `focus_id`.
- **Leave the views absent while there is no status.** The Shared Macs
  page would vanish while musterd restarts.
- **Show Dim all and Restore on this Mac now.** No local restore op
  exists, so Restore could be refused locally.
- **An app-side holder path.** The app cannot know where a developer's
  musterd runs; musterd reports its own.

## Consequences

- S17 and S18 have every field they draw, and Swift still decides
  nothing: it branches on enums and `presentation`, never on ids or text.
- A Mac with every grant off shows no permission problem and no "Quit
  keeps sharing".
- An older peer reads "doesn't share its clipboard and may run an older
  Muster", never a promise.
- When S13 lands, every shared Mac gains display control. S13 must change
  the switch caption and the Add, Allow and Remove text in the same
  change, and takes the next free numbers in `MonitorsView` (12 on, since
  "Ask before dimming" holds 10 and 11) and `MonitorsStatus` 4. It makes
  the stored `ask_before_dim` ask; the switch and its intent are already
  here (§6).
- S10's Remote capture needs its own field and intent, at the next free
  numbers; nothing here holds one.
- DESK_ENDED expiry and "Last read N min ago" are evaluated whenever the
  view is projected, with no timer.
- Field numbers must be rechecked against every branch before merge.
- Platform scope (owner, 2026-12-11): the desk and monitors views are
  projected on a macOS desktop core only. On iOS, Android and HarmonyOS
  Universal Control does not apply: the views are absent (`supported`
  false) and those apps draw no desk or displays UI; the `app.proto` and
  `muster.proto` changes only have to keep them compiling. Windows and
  Linux desk support is future work and is not built yet.

## Verification

See the slices in §13. Results are recorded here as each lands.

- S16-0: `scripts/check-adr.sh origin/main` and
  `python3 scripts/check-public-content.py`.
- S16-1: `cargo test -p muster-proto -p muster-cli -p musterd`, with
  the new `desk_service` test `watch_names_target_visitor_and_end` and
  the monitors test `listed_after_first_list`. One full `desk_service`
  run failed once in `two_nodes_bidirectional_input_and_pause`
  (`GRANT_REVOKED` where it expects `PAUSED` after sharing is turned
  off); it passed six runs alone. The review found the cause, older than
  this slice (ADR 0426, ADR 0428): the engine's tick read the owner's
  switch for the seat's conditions and again for the visitor's grant, so
  a switch turned off between the two readings passed the conditions,
  failed the grant, and the recheck revoked the visit with
  `GRANT_REVOKED`. With `DeskStatus.end` that became visible: the
  visitor showed "{mac} stopped sharing with this Mac" with Open
  Settings… although the other Mac only paused. The review put a 40 ms
  delay between the two readings in a scratch copy: it failed 4 of 10
  runs, both at S16-4a and before ADR 0455. The fix below takes both
  from one reading, so that window is gone; it was not rerun with the
  delay.
- S16-2: `cargo check --workspace --all-targets`, `cargo test -p
  muster-app-core -p muster-proto`, `swift build --target MusterCore`
  and `--target MusterUI`, and `swift test` (161 tests). Both
  generators leave no diff when rerun. In Rust, `ViewModel.desk` is
  boxed (`muster-proto/build.rs`): inline, the 3 KB `DeskView`
  overflowed the stack of app-core's `flow` test.
- S16-3: `python3 src/muster/scripts/check-layers.py`, `cargo check
  --workspace --all-targets`, clippy (`--no-deps --all-targets`) on
  musterd, muster-cli, muster-proto and muster-app-core with no new
  warning, `python3 scripts/check-i18n.py`, `scripts/check-adr.sh
  origin/main` and `python3 scripts/check-public-content.py`.
- S16-4a, the sharing projection (§4, §5, §7, the sharing half of §8
  and its §12 text): `cargo test -p muster-app-core -p muster-i18n -p
  muster-ffi`, with `update::desk::tests` (among them
  `off_mode_without_service`, `desk_watch_reopens_after_daemon_restart`,
  `grant_actions_never_offer_dont_ask`,
  `share_off_reads_not_shared_both_ways` and
  `quit_fields_need_sharing_on_and_a_member`) and the sharing tests in
  `update::menu_bar::tests`; clippy (`--no-deps --all-targets`) on
  muster-app-core with no new warning, `python3 scripts/check-i18n.py`
  and `python3 src/muster/scripts/check-layers.py`. Settings navigation
  (`OpenSettings`, `settings_section`) is a logging seam until its slice.
- Review fixes (S16-0..4a), with these decisions:
  - musterd: `DeskEnd.at_unix_ms` is wall-clock time (§3); `policy::
    admission` reads the conditions and the grant from one reading of the
    roster, the policy, the hold and the covers, at the tick's recheck,
    the `Enter` admission and the input gates; `leave_unshared` leaves an
    earlier `end` as it was (§3); `desk_service`'s `network()` waits until
    every roster lists every Mac as active, as `AddMember` refused a Mac
    one roster did not hold yet (a second, older flake).
  - The member `summary` ranks SUCCESS last, so a one-way FULL line is
    never the panel's line (§5).
  - Dismissals: kept while a row's facts are not known or sharing with
    that Mac is off for now; the chord row keyed by its run; a chord stop
    already there at launch is old news (§7).
  - OFF reads "Not running" with this musterd; R9's OFF rule stays for a
    musterd that reports permissions while OFF (§5). OFF's access lines
    and availability UNKNOWN are rows of the §5 table.
  - The badge is S15's rule, any FAILED row that shows (§8).
  - The loading view keeps `manage` (§2.4, §5).
  - `status_waiting_permission` and `perm_row_title` take the permission
    after a colon, so "Control by other Macs" reads in both languages;
    `invite_detail` carries the concealed note (§5, §12).
  - The mini map's rules are in §10, built in S16-4b.
  - menu-bar-ui and desk-and-displays use ADR 0436's names: "Shared
    Macs", the `arrange`, `apply`, `load_theirs` and `apply_mine`
    actions, `DragTile`, `MoveTile`, `TileState`, `pause_for_quit` and
    one Members tile; `PRESENTATION_EXPAND_FORM` is marked removed.

  Checks: `cargo test -p muster-app-core -p muster-i18n -p musterd`
  (app-core 381 passed, musterd 342, `desk_service` 102, and every
  other test binary of the three crates passed), with the new app-core
  tests `summary_never_shows_one_way_full_access`,
  `dismissed_update_row_survives_relaunch_before_device_info`,
  `dismissed_relay_row_waits_for_a_known_path` and
  `chord_row_keyed_by_run_across_reopen_and_relaunch`, and
  `desk_watch_reopens_after_daemon_restart` now driving the 2/4/8/16/30 s
  backoff on paused time; `two_nodes_bidirectional_input_and_pause`,
  `watch_names_target_visitor_and_end` and
  `resume_only_previous_target_after_reconnect` five more times each;
  clippy (`--no-deps --all-targets`) on muster-app-core, muster-i18n and
  musterd with no new warning; `rustfmt --check` on the touched Rust
  files; `python3 scripts/check-i18n.py`, `python3
  src/muster/scripts/check-layers.py`, `scripts/check-adr.sh
  origin/main` and `python3 scripts/check-public-content.py`. Not
  covered by a test: the end kept across `leave_unshared` (it needs a
  source entering while an end is held) and the one-reading admission
  (it needs a delay between two readings). No Swift or proto file
  changed.
- The displays projection and Settings navigation (§13 item 7; §4 for
  monitors, §6, the display rows of §7, §9 and the Members tile, with the
  `monitors.toml` text of §12): `cargo test -p muster-app-core -p
  muster-i18n -p muster-ffi`, with `update::monitors::tests` (among them
  `monitors_watch_reopens_after_daemon_restart`,
  `unavailable_daemon_hides_section`,
  `loading_until_listed_never_shows_empty_text`,
  `preview_only_for_continuous_rows`,
  `failed_write_keeps_applied_percent_and_clears_target`,
  `disconnect_reasons_and_confirm`,
  `reconnect_failure_row_with_retry_and_forget`,
  `display_failed_row_only_when_panel_closed`,
  `share_switch_never_gates_display_controls` and
  `no_dim_restore_or_remote_groups_before_s13`) and
  `update::settings::tests` (among them
  `open_settings_navigates_and_sets_one_shot_id`,
  `unsupported_section_falls_back_to_unspecified`,
  `panel_actions_open_their_settings_pages` and
  `members_tile_counts_added_macs_and_manage_opens_shared_macs`); clippy
  (`--no-deps --all-targets`) on muster-app-core with no new warning,
  `rustfmt --check` on the touched files, `python3
  scripts/check-i18n.py`, `python3 src/muster/scripts/check-layers.py`
  and `python3 scripts/check-public-content.py`. Decisions where this ADR
  was silent, taken in its spirit:
  - The module is `update/monitors.rs` and S15's `notice()` moved into it
    (SETTLED 23, m5). `Msg::MonitorsWatchEnded` also carries
    `unavailable`: only musterd's answer that it controls no display
    brightness (Unavailable, named
    `daemon_errors.device_does_not_control_display_brightness`) removes
    the view; any other end shows it loading. Either way the watch
    reopens with the §4 backoff.
  - A request's answer older than the stored status (`rev`) is not
    applied, so out-of-order preview answers never move a slider back.
    A refused preview or the panel's own list read sets no `notice`; a
    refused request outranks Flowbar's notice, whose tone is ATTENTION.
  - `MonitorPanel` carries no display ID, so an unnamed external display
    is numbered by its place among this Mac's external displays, online
    ones first, then disconnected ones.
  - The group is present only with a listed display; its summary counts
    the listed displays. `empty_text` is set once listed when no display
    can be changed (none listed, or every method NONE).
  - A block outranks the write state: it sets `state_text` (tone PLAIN)
    and hides Try Again. PENDING and DEFERRED read tone PROGRESS.
    `preview_interval_ms` is 0 for ON_RELEASE rows. Try Again is labelled
    with `common.retry`, as §12 reuses it.
  - Buttons on `monitors…` rows are sent only while the row offers them
    enabled, so Disconnect on the last display is never asked.
  - DISPLAY_FAILED is one row per display: a write that failed while the
    panel was closed (FAILED; Try Again, Dismiss) outranks a software
    fallback (ATTENTION; Open Settings…, Dismiss). A dismissal hides only
    a row that began before it, so a failure after a dismissed fallback
    still shows; like the desk rows, a `monitors.` dismissal is dropped
    once its row ends. A failure seen on the open panel's row gets no
    row of its own.
  - A dismissal outlives a relaunch (§7) although musterd sends no time
    for a condition: musterd keeps running while Muster.app quits, so a
    condition in the first status a launch hears may be one an earlier
    launch saw. It begins no later than the dismissal stored for its row,
    which keeps that row hidden while the condition lasts. Only the first
    status of a launch does this; a later one, including one after the
    watch reopens, starts a condition when it is first seen, so the rule
    above holds within a launch.
  - RECONNECT_FAILED carries the error as its detail when the request
    failed outright, and ends once the display is no longer listed as
    disconnected (it came back, or was forgotten).
  - `members_tile` follows §2.4: empty while the sharing view is
    loading; `manage` stays (the S16-0..4a review fix). Shared Macs falls
    back to UNSPECIFIED when `DeskView` is absent, Displays when
    `MonitorsView` is.
- Displays review fixes: a dismissed DISPLAY_FAILED row no longer comes
  back after a relaunch (the decision above), with the new test
  `update::monitors::tests::dismissed_display_rows_stay_dismissed_across_relaunch`,
  which fails without the fix; and `OpenSettings` asks the new
  `desk::shown` instead of building the whole `DeskView`. The review
  proposed taking the stored dismissal for every condition first seen;
  that would also hide a failure that follows a dismissed fallback
  within one launch (it fails `software_fallback_text_and_attention_row`),
  so only the first status of a launch does it. Checks: `cargo test -p
  muster-app-core` (408 unit tests and every integration test pass),
  clippy (`--no-deps --all-targets`) on muster-app-core with no new
  warning (the one left, `desktop_startup.rs:511`, is on `main`),
  `rustfmt --check` on the touched files, `python3
  scripts/check-i18n.py`, `python3 src/muster/scripts/check-layers.py`,
  `scripts/check-adr.sh origin/main` and `python3
  scripts/check-public-content.py`.
- S16-4b, the mini map and the arrangement draft (§10 and its §12
  text): `cargo test -p muster-app-core -p muster-i18n -p muster-ffi`,
  with the 25 tests of `update::desk::arrangement::tests` (among them
  `drag_snap_uses_canvas_scale`, `snap_guides_for_aligned_edges`,
  `display_gone_blocks_apply_where_the_inventory_is_known`,
  `a_mac_touching_no_other_blocks_apply`,
  `conflict_offers_load_theirs_and_apply_mine`,
  `newer_layout_conflicts_with_a_modified_draft_only`,
  `auto_arrange_matches_the_arranger` and
  `place_options_cover_every_side_and_mac`); clippy (`--no-deps
  --all-targets`) on muster-app-core with no new warning, `rustfmt
  --check` on the touched files, `python3 scripts/check-i18n.py`,
  `python3 src/muster/scripts/check-layers.py` and `python3
  scripts/check-public-content.py`. Where §10 is silent, this slice
  decided:
  - The mini map's `pointer_here` marks where this Mac's own input is:
    the Mac in `sending_to`, else this Mac. Its arrow goes from this Mac
    to `sending_to`, else from `visitor` to this Mac. Every mini-map tile
    offers Arrange…; another shared Mac's tiles also offer Stop Sharing,
    with the confirmation the member row uses. Draft tiles carry no
    actions. A display the inventory does not name reads "Built-in
    Display" or "Display {number}", from `desk.display_built_in` and
    `desk.display_numbered`. These deliberately repeat the text of §12's
    `monitors.unnamed_built_in` and `monitors.unnamed_external`: those
    keys arrive with the displays slice on a parallel branch, and adding
    them here as well would collide in `monitors.toml`. Whichever of the
    two branches lands second points the mini map at the monitors keys
    and drops the desk copies. The mini map numbers a display among its
    Mac's tiles, since a tile carries no display id.
  - `a11y_position` names the neighbour with the longest seam, another
    Mac's display before one of the same Mac: `{other}` is that Mac's
    name, or the display's title for the same Mac.
  - A tile with no `local` is "no longer connected" only when this Mac
    holds an inventory of its Mac: this Mac itself, or a Mac another of
    whose tiles has `local`. A Mac this Mac has no inventory of says
    nothing, and Auto Arrange keeps its tiles at their size, as
    musterd's re-arrange does.
  - Besides a Mac touching no other Mac, a display the pointer cannot
    reach (`arrange::is_connected` false) is FAILED, with the new key
    `issue_unreachable`. That check runs only once every Mac touches
    another; until then the Macs touching none are the reason. It judges
    each display against the group of displays joined by seams
    (`arrange::seam` ≥ `MINIMUM_SEAM`) with the most displays; among
    equals, the one holding a display of this Mac, then the one first in
    the layout. Every display outside that group is named, whichever Mac
    it belongs to and wherever it is in the layout. Neither check runs
    while displays overlap; the overlap is named instead.
  - The PLAIN pointer line names `sending_to` for this Mac's input on
    that Mac, and this Mac for a visitor's.
  - Auto Arrange remembers the draft itself (local sizes, draft
    positions), so it tidies what the person arranged rather than
    returning to the layout; a display that is gone is dropped.
  - Apply carries only `device_id`, `uuid` and `frame` per tile. While
    an Apply is out, a newer layout neither rebases nor conflicts (its
    own layout arrives before the answer); app-core's `Error` does not
    keep the RPC code, so the answer comes back as `Msg::DeskApplied`
    with a `conflict` flag. An accepted Apply closes the sheet; any
    other refusal keeps the draft and shows the write notice.
  - A draft that stays open over a newer layout (modified, so in
    conflict, or with an Apply out) keeps its displays true to that
    layout, since musterd refuses an Apply that misrepresents a Mac's
    displays. A display the layout no longer has, of a Mac whose
    inventory this Mac holds, loses `local`, so "no longer connected"
    blocks Apply and Apply Mine and Auto Arrange drops it. A display the
    layout has and the draft lacks joins the draft where the layout put
    it, unless it is itself a display that is gone.
  - Apply is disabled with the conflict text during a conflict, and
    without a reason while an Apply is out or while the draft is
    unmodified. Applying an unchanged draft would write a new revision,
    replace the applied layer of every Mac on it and put other Macs'
    open drafts in conflict, all for no change. Apply Mine stays enabled
    in a conflict even when the draft matches its base again, since it
    then restores that layout. Revert is enabled only when modified.
    Revert and Load Theirs both start again from the current layout,
    keeping the selection. A rebase that finds no tiles closes the
    draft: the silent one, Revert and Load Theirs alike. Without a
    layout (no status while musterd restarts, or no document while it
    runs no sharing service) the draft waits as it is, and Revert and
    Load Theirs do nothing.
  - While an Apply is out, the draft is what was sent. Drags, moves,
    Auto Arrange, Revert, Load Theirs and placement are ignored, and the
    sheet shows Revert, Auto Arrange and Load Theirs disabled. So an
    accepted Apply never closes the sheet over an edit it did not carry.
    Selecting a tile still works.
  - A drag whose `canvas_scale` is not a positive finite number reads it
    as 1.0, one desk point per screen point; a shell always sends its
    canvas's. On an axis where a drag snaps to nothing it lands on whole
    desk points. `move_tile` keeps the value as given.
  - `DeskIntent.place` is not sent while the draft is modified or its
    Apply is out, and the mini map's places are disabled then too
    ("Apply or revert the arrangement first").
  - Arrange… opens the draft and raises Settings › Shared Macs through
    the same Settings seam as S16-4a.
- S16-4b review fixes (the reachability issue, a display that goes or
  arrives under a modified draft, edits while an Apply is out, Apply on
  an unchanged draft, the empty layout, and the decisions above):
  `cargo test -p muster-app-core` (411 unit tests; 34 in
  `update::desk::arrangement::tests`, among them the new
  `an_isolated_mac_is_the_only_reachability_issue`,
  `unreachable_names_what_is_cut_off_from_the_largest_group`,
  `newer_layout_without_a_display_marks_it_gone_in_a_modified_draft`,
  `newer_layout_with_a_new_display_adds_it_to_a_modified_draft`,
  `single_mac_draft`, `a_layout_with_no_tiles_has_nothing_to_arrange`,
  `edits_wait_for_the_apply_answer`,
  `apply_answer_arrives_as_desk_applied` and
  `only_the_conflict_code_is_a_conflict`). The in-process musterd runs
  no sharing service and cannot answer Conflict. So
  `apply_answer_arrives_as_desk_applied` takes its real refusal through
  the reducer's loop and sends a conflict and an acceptance as
  `Msg::DeskApplied` through `update::msg`, and the Conflict
  classification (`refused_as_stale`) is unit-tested on
  `muster_rpc::Error`. Also clippy (`--no-deps --all-targets`) on
  muster-app-core with no new warning (the one it reports,
  `desktop_startup.rs:511`, predates this slice), `rustfmt --check` on
  the touched files, `python3 scripts/check-i18n.py`, `python3
  src/muster/scripts/check-layers.py`, `scripts/check-adr.sh
  origin/main` and `python3 scripts/check-public-content.py`.
- Integration of S16: the displays projection and Settings navigation,
  then S16-4b, merged onto S16-0..4a and its review fixes. Both slices
  branched before that review rewrote §10, so the integration brings the
  mini map to §10 as written and joins the parts:
  - Settings navigation: the desk's test-only record of asked-for pages
    is gone. Manage…, Add a Mac…, Open Settings… on the ended rows,
    Allow Over Relay… and Arrange… on the mini map and on a tile all go
    through `settings::open`: the one-shot `settings_section` and the
    Settings screen. A tile click opens the draft over Settings › Shared
    Macs.
  - Titles: the mini map and the draft read `monitors.unnamed_built_in`
    and `monitors.unnamed_external`, and number an unnamed external
    display among its Mac's external tiles, as the Displays page numbers
    external displays (§6, §10); S16-4b's `desk.display_built_in` and
    `desk.display_numbered` copies are dropped, as S16-4b planned.
  - Tiles: the mini map leaves out the displays of a Mac with no entry
    here; the draft keeps them, since Apply sends the whole layout, and
    draws them PAUSED. OFFLINE also follows the roster, and PAUSED follows
    the outbound line (§5): this Mac's switch off dashes every tile, which
    S16-4b drew ONLINE for another Mac. This Mac's label tile reads "This
    Mac" (`menu.scope_this_mac`).
  - §12 lists S16-4b's `issue_unreachable`.

  Checks: `cargo test -p muster-app-core -p muster-i18n -p muster-ffi`
  (app-core 447 unit tests), with the new
  `update::desk::arrangement::tests::mini_map_leaves_out_macs_without_an_entry`
  and, changed, `mini_map_tiles_state_pointer_and_arrow`,
  `tile_context_menu_offers_arrange_and_stop_sharing` and
  `update::desk::tests::settings_actions_raise_the_main_window_and_save_the_draft`;
  `rustfmt --check` on the touched files. Each merge compiled and passed
  `cargo test -p muster-app-core -p muster-i18n -p muster-ffi` on its
  own.
- S16 end checks, on the integrated branch: `cargo check --workspace
  --all-targets`; clippy (`--no-deps --all-targets`) on muster-app-core,
  muster-ffi, muster-i18n, musterd, muster-proto and muster-cli with
  only the known warnings (musterd `build_info.rs:37`,
  `desktop_session/host.rs:420`, `service_access.rs:152`,
  `desktop_tasks.rs:149` and `tests/access.rs:718/722/723`; app-core
  `desktop_startup.rs:511`, which is on `main`); `rustfmt --check` on the
  29 Rust files changed since ADR 0455's review (`cf750031`); `cargo test
  -p muster-app-core -p muster-i18n -p muster-ffi -p muster-desk -p
  muster-core -p muster-proto -p muster-cli` (app-core 447 unit tests,
  muster-desk 202, muster-core 42, muster-proto 29, muster-cli 18, and
  every other test binary of these crates passed); `cargo test -p musterd
  --lib` (342) and `cargo test -p musterd --test desk_service` twice (102
  each); both `gen-protos.sh` scripts leave no diff; `cargo build -p
  muster-ffi`, then `swift build` and `swift test` in
  `src/native/apple/MusterApp` linked against that library (161 tests);
  `python3 scripts/check-i18n.py`, `python3
  src/muster/scripts/check-layers.py`, `scripts/check-adr.sh
  origin/main` and `python3 scripts/check-public-content.py`. Nothing
  failed, so the end checks changed no code.
- S16 final review fixes (`cf750031..074fc704`), with these decisions
  where the contract was silent or its rule had a hazard:
  - The panel's `members_more` row sends `DeskView.manage` (§2.6, §2.7,
    §5): Settings › Shared Macs lists the Macs it counts, so it is the
    one exception to S15's rule that an "N more" row opens the Agents
    screen. `More` carries no action and gains none; `manage` is present
    whenever the view is, so whenever `members_more` is. menu-bar-ui §3.1
    and §4.1 say so.
  - "Connect over" writes only a change (§2.5, §5). musterd treats every
    interface write, even of the same value, as a reset of what this Mac
    and its peers learned (ADR 0452), so `set_interface(v)` is dropped
    when `v` is the selected value (a stored "" reads `auto`) and while
    no status is known (the picker has no options then). A shell sends
    every selection. A choice made while an earlier interface write is
    still unanswered is compared with the stored value too: local writes
    answer in milliseconds, and the view shows what musterd stored, so a
    dropped re-choice is visible and can be made again.
  - Settings › Release reads the new `DeskView.release_line = 40`
    (`desk.release_line`, "{chord} returns your keyboard and mouse to
    this Mac"), set in every mode once musterd has answered, so Swift
    composes no sentence around `release_chord`; `release_hint` stays
    the panel's, for SENDING and POINTING. "Add a Mac", "Permissions" and
    the relay switch's footer "Slower, and the relay can see keystroke
    timing." join §2.7's static literals: none carries a value. The field
    is additive: both generators were rerun (`app.pb.swift`, HarmonyOS
    `muster.js` and `muster.d.ts`), and a second run leaves no diff.
  - While the desk watch is open and has delivered a status, it is the
    only source of status (§4). `DeskStatus` has no revision and musterd
    answers a write from the request's task while the watch sends from
    its own, so an answer could arrive after a newer watch event: Pause
    Sharing during a visit, an answer still RECEIVING, and the watch
    already PAUSED left the icon on RECEIVING and Take Back in the
    panel. `msg_answer` and an accepted Apply (`arrangement::applied`)
    still clear or set `notice`, give the `paused_for_quit` echo and close
    the draft, and store the answer's status only without a watch or
    before its first status. Every change a write makes wakes the watch
    (musterd's policy writes and the engine's published status both
    notify it). A revision in `DeskStatus`, as monitors has, was not
    added: it would be a `muster.proto` change for one reader.
  - menu-bar-ui uses the frozen routes: Resume Sharing is
    `menu_action{…, resume_desk}`, Disconnect is
    `menu_action{monitors.<uuid>, disconnect}` after its Confirm, "Use
    DDC/CI" is `MonitorsIntent.set_ddc`, Remote capture and Dim all are
    marked as S10's and S13's (no intent here). Allow… is an inline
    Confirm with no checkboxes in §3.1 and the §6.2 wireframe, the
    section, empty-state rows and Settings page read "Shared Macs", and
    §6.6 drops S10's lock-together switch and names its static literals
    and `release_line`.

  Checks: `cargo test -p muster-app-core -p muster-i18n -p muster-proto
  -p muster-ffi` (app-core 450 unit tests, 1 ignored as before, and every
  other test binary of the four crates passed), with the new
  `update::desk::tests::members_more_row_sends_manage_to_shared_macs`,
  `reselecting_the_interface_writes_nothing` and
  `answers_never_overwrite_a_newer_watch_status`, and `release_line`
  asserted in `status_lines_name_target_and_visitor`; clippy
  (`--no-deps --all-targets`) on muster-app-core, muster-i18n,
  muster-proto and muster-ffi with only the known
  `desktop_startup.rs:511`; `rustfmt --check` on the touched Rust files;
  both `gen-protos.sh` scripts, rerun with no diff; `cargo build -p
  muster-ffi`, then `swift build` and `swift test` in
  `src/native/apple/MusterApp` linked against it (161 tests); `python3
  scripts/check-i18n.py`, `python3 src/muster/scripts/check-layers.py`,
  `scripts/check-adr.sh origin/main` and `python3
  scripts/check-public-content.py`. No Swift source changed.
- Integration checks on the joined desk branch, after `main` at
  `957ea9f6` was merged in (it brought ADR 0459's clippy and rustfmt
  fixes), each cargo run under the build lock after cleaning the
  workspace crates this branch changes: `cargo check --workspace
  --all-targets` with no warning; clippy (`--no-deps --all-targets`) on
  muster-app-core, muster-ffi, muster-i18n, musterd, muster-proto,
  muster-cli and muster-core with no warning (the known warnings listed
  above are gone with ADR 0459); `rustfmt --edition 2024 --check` on the
  46 Rust files changed since `3bd135c3`, with no diff; `cargo test` for
  muster-app-core (450 unit tests, 1 ignored as before), muster-i18n,
  muster-ffi, muster-desk (202), muster-monitors (67), muster-core (42),
  muster-proto (29) and muster-cli (18), every test binary of these
  crates passing; `cargo test -p musterd --lib` (342, 7 ignored) and
  `cargo test -p musterd --test desk_service` twice (102 each); both
  `gen-protos.sh` scripts rerun with no diff; `python3
  scripts/check-i18n.py`, `python3 src/muster/scripts/check-layers.py`,
  `scripts/check-adr.sh origin/main` and `python3
  scripts/check-public-content.py`. Nothing failed, so these checks
  changed no code. The one message cargo printed is the linker's note on
  the size of the debug `muster-ffi` library's `__eh_frame` section
  (`linker_messages`), not a code warning. The Xcode builds of the same
  branch are recorded in ADR 0437 and ADR 0438.
- The gaps the Swift slices found (2026-12-12, `bfde817b..`), each closed
  in Rust with its text and then drawn by Swift (ADR 0437, ADR 0438):
  - the member switch's `share_action` (§5), in the panel and in
    Settings: Share asks with a Confirm that never offers "don't ask
    again", turning a share off is sent at once, app-core writes either
    only while the row offers it, and `set_share` with `on: true` is
    dropped, so no surface grants in one click;
  - `DeskMemberRow.presence_text`, `DeskTileView.a11y_value` (PAUSED and
    OFFLINE in words, and the pointer, joined per language),
    `PermissionRow.tone`, `DeskView.loading_text`,
    `MonitorsView.loading_text` and `DeskDraftView.select_hint`;
  - "Ask before dimming" (§1, §6): `MonitorsView.ask_before_dim` and its
    label, and `MonitorsIntent.set_ask_before_dim`, writing musterd's
    existing setting; still no Dim control.

  Checks: `cargo test -p muster-app-core -p muster-i18n -p muster-ffi`
  under the build lock after cleaning the workspace crates (app-core 452
  unit tests, 1 ignored as before, and every other test binary of the
  three crates passed), with the new
  `update::desk::tests::member_share_switch_asks_before_sharing` and
  `update::monitors::tests::ask_before_dim_reads_and_writes_the_stored_setting`,
  `member_share_switch_writes_one_bit` and
  `grant_actions_never_offer_dont_ask` now asserting that `set_share` never
  grants, and `presence_text`, `tone`, `a11y_value`, `select_hint` and
  both `loading_text` fields asserted in the existing projection tests;
  clippy (`--no-deps --all-targets`) on muster-app-core with only the
  known `desktop_startup.rs:511`; `rustfmt --check` on the touched Rust
  files; both `gen-protos.sh` scripts, rerun with no diff; `cargo build
  -p muster-ffi`, then `swift build` and the full `swift test` in
  `src/native/apple/MusterApp` linked against it (389 tests, 0
  failures); `python3 scripts/check-i18n.py`, `python3
  src/muster/scripts/check-layers.py`, `scripts/check-adr.sh
  origin/main` and `python3 scripts/check-public-content.py`.
  `xcodebuild` was not run.
- The gaps branch (`5512401f`) merged into the joined desk branch
  (`0973e54b`), which already had `main` at `957ea9f6`; only the three
  ADRs' Verification lists conflicted, and both sides were kept. On the
  merge, each cargo run under the build lock after cleaning the
  workspace crates this branch changes: both `gen-protos.sh` scripts
  with no diff; `cargo check --workspace --all-targets` with no warning;
  `cargo test -p muster-app-core -p muster-i18n -p muster-ffi`
  (app-core 452 unit tests, 1 ignored as before, and every other test
  binary of the three crates passed); `cargo test -p musterd --test
  desk_service` (102); clippy (`--no-deps --all-targets`) on
  muster-app-core with no warning (the `desktop_startup.rs:511` warning
  the gaps branch saw is gone with ADR 0459); `rustfmt --edition 2024
  --check` on the seven Rust files the merge brought in; `cargo build -p
  muster-ffi`, then `swift build` and the full `swift test` linked
  against it (389 tests, 0 failures); the Xcode builds recorded in ADR
  0437 and ADR 0438; `python3 scripts/check-i18n.py`, `python3
  src/muster/scripts/check-layers.py`, `scripts/check-adr.sh
  origin/main` and `python3 scripts/check-public-content.py`. Nothing
  failed, so the merge changed no code. Cargo's only message is again
  the linker's note on the size of the `__eh_frame` section
  (`linker_messages`), here for the debug `muster-ffi` library and the
  app-core and `muster-ffi` test binaries, not a code warning.
- Final review findings on the desk branch (`db2f5074`), 2026-12-12:
  - a map tile's Stop Sharing is written only while the projection still
    offers it, enabled, on that tile (`tile_offers`, the pattern of
    `addable` and `switch_offers`). A confirmation that outlives its tile
    (the Mac was removed or is no longer shared) or one sent for this
    Mac's own tile writes nothing, so the shell shows no FAILED notice
    for something the person could no longer see. It only ever removed
    access, so no grant was at risk. New:
    `update::desk::arrangement::tests::stale_tile_stop_sharing_writes_nothing`;
    `update::desk::tests::remove_and_stop_sharing_confirm_and_write` no
    longer expects a write for a tile key the map does not draw;
  - "Connect over": Settings now sends every selection and app-core's
    `changes_interface` is the rule's one home (ADR 0438 §2); the Swift
    copy compared against the projected `interface`, which can lag
    behind the status app-core checks;
  - §2.7 lists the remaining static literals ("X", "Y", "This Mac",
    "Arrangement of shared Macs") and the two catalog formats Swift puts
    around Rust values: the spoken list join "%@, %@" / "%@，%@" (the
    punctuation of `desk.a11y_join`, replacing literal ", " joins in the
    panel's spoken labels) and the spoken tone of an arrangement issue,
    "Error: %@" / "Warning: %@", recorded as an exception for VoiceOver
    in menu-bar-ui §3.4;
  - the Status line and the README row say the shells are drawn (ADR
    0437, ADR 0438); desk-plan S16 to S18 now match ADRs 0436 to 0438
    ("Ask before dimming" allocated and drawn, `SharedMacsTile` with
    `DeviceControlTile` kept private, the `Settings/` files, the real
    test classes, the token lint and the Settings › General rows open,
    and the lint's scope naming `Settings/`, where the pages live);
    menu-bar-ui quotes the lock rule as the catalog words it, draws the
    Shared Macs page's access lines and "Connect over" as built, and says
    the right-click menu's ⌥ item is open.

  Checks, each cargo run under the build lock after cleaning the
  workspace crates: `cargo test -p muster-app-core` (453 unit tests, 1
  ignored as before, and every integration test binary passed), clippy
  (`--no-deps --all-targets`) on muster-app-core with no warning,
  `rustfmt --edition 2024 --check` on the three touched Rust files,
  `cargo build -p muster-ffi`, then `swift build` and the full `swift
  test` linked against it (390 tests, 0 failures), the Xcode builds
  recorded in ADR 0437, `python3 scripts/check-i18n.py`, `python3
  src/muster/scripts/check-layers.py`, `scripts/check-adr.sh
  origin/main` and `python3 scripts/check-public-content.py`. No proto
  changed, so `gen-protos.sh` was not rerun.
- Pending for the coordinator: the Android, Windows (the C# build of
  `app.proto` beside `muster.proto`), HarmonyOS (its regenerated
  `muster.js` and `muster.d.ts` are not built here), Linux and iOS
  builds, each a compile check only (shared protos), not feature
  acceptance; signed builds; and device acceptance on macOS (through S17
  and S18).
- Future work, not built yet: Windows and Linux desk support. No
  acceptance is planned on iOS, Android or HarmonyOS, where Universal
  Control does not apply.
