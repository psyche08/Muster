# ADR 0438: The Shared Macs and Displays Settings pages in Swift

- Date: 2026-12-11
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; Settings navigation, the Shared Macs page with its
  mini map and Arrange…, the Displays page, the Access and Members pieces
  and the arrangement sheet built, joined with ADR 0437's panel and
  tested with `swift test` and an unsigned Xcode build on macOS; device
  acceptance pending; macOS only)
- Domain: desk
- Related:
  - [ADR 0436](0436-sharing-and-display-projections.md): the frozen
    contract this ADR draws (`DeskView`, `MonitorsView`, `DeskIntent`,
    `MonitorsIntent`, `SettingsSection`, `SettingsTarget`,
    `OpenSettings`). Every name below is its generated name.
  - ADR 0437 (S17): the menu bar status item and panel, built at the same
    time; it owns the window presenter, the status glyphs and the design
    tokens.
  - [ADR 0455](0455-one-sharing-switch.md): one switch for this Mac and
    one share right per added Mac.
  - [ADR 0426](0426-receiver-owned-desk-grants.md): receiver-owned
    grants; [ADR 0451](0451-live-display-inventory-and-adjustable-mac-placement.md):
    placement; [ADR 0452](0452-desk-lanes-bound-to-an-interface.md): the
    interface a desk binds; [ADR 0432](0432-display-brightness-monitors-helper.md)
    and [ADR 0434](0434-display-disconnect-and-reconnect.md): this Mac's
    displays; [ADR 0412](0412-display-strings-in-english-and-chinese.md):
    text.
  - [desk-plan](../../architecture/desk-plan.md) S18;
    [menu-bar-ui](../../architecture/menu-bar-ui.md) §4.3-§4.6, §4.10, §5.1
    and §6.5-§6.7.

## Context

ADR 0436 projects sharing and this Mac's displays in app-core and freezes
the fields Swift reads. Settings still knows nothing of them:

- The Settings page is Swift state. `SettingsView` keeps a private
  `Category` enum and `@State var category`, so nothing outside Settings
  can open a page. The panel's "Manage…", "Fix…", "Allow Over Relay…" and
  "Arrange…" need to land on a page, and ADR 0436 §9 made the page Rust
  state: `ViewModel.settings_section` is a one-shot `SettingsTarget{section,
  id}`, and `Intent.open_settings` asks for a page.
- There is no page for sharing or for displays. Their only controls are
  `muster desk` and `muster monitors`.
- An earlier sketch of this slice (menu-bar-ui §9.3, and a design written
  before ADR 0436 froze) named the page "Keyboard and mouse"
  (`KEYBOARD_MOUSE`), sent `DeskIntent.act`, three rights per Mac, a
  "Send this Mac's clipboard" option and a "Lock this Mac when a shared
  Mac locks" option. ADR 0455 and ADR 0436 replaced all of these; this ADR
  is written against the generated names only.
- The owner asked for an interface picker in Settings (ADR 0436 §5,
  "The interface picker"): Automatic, which prefers Thunderbolt,
  Thunderbolt, Wi-Fi, Ethernet and PeerLink.

## Decision

### 1. Navigation

- The sidebar's categories move out of `SettingsView` into an internal
  `SettingsCategory`, in this order: General, Member permissions, Access
  to this device, Network, This device, **Shared Macs**, **Displays**,
  Integrations, File protection (ADR 0436 §9). Each case maps one to one
  onto a `SettingsSection` (`sharing` is `ACCESS`, `device` is
  `THIS_DEVICE`, `sharedMacs` is `SHARED_MACS`). The existing visibility
  rules stay; Shared Macs shows while `vm.desk.supported` and Displays
  while `vm.monitors.supported`, never by platform or text.
- Rust is the source of the page. A pure `SettingsNavigation` holds the
  page Swift shows and the last `SettingsTarget.id` it applied:
  - each new `settings_section.id` selects its section once;
  - a sidebar choice selects at once and sends `OpenSettings{section}`,
    whose echo selects the same page again;
  - on iOS, Back sends `OpenSettings{UNSPECIFIED}`.
- `UNSPECIFIED`, or a section whose category is hidden, shows General on
  macOS and the category list on iOS.
- A Settings view that appears applies the current target, so Settings
  reopens on the page last shown. Every choice went through Rust, so this
  is the page Rust holds; no reset is needed when the screen leaves
  Settings (ADR 0436 §9).
- Raising the window is not Settings' job. The panel's actions that open
  a page carry `RAISE_MAIN_WINDOW`, and S17's window presenter raises the
  main window after sending them (ADR 0437 §2); Settings… (⌘,, the panel
  footer and the status item's menu) goes through
  `WindowPresenter.showSettings`, which keeps the page last shown. This
  view only applies the target. A Settings button follows the same rule
  as the panel's: after it is sent, its `presentation` goes to the
  presenter, which Muster.app hands to the main window's views
  (`View.windowPresenter(_:)`, `EnvironmentValues.presentAction`). Inside
  Settings that window is already in front, so it changes nothing there;
  MusterDev and the phone hand in nothing.

### 2. Settings › Shared Macs

The page title, the sidebar category and the member list's header are
"Shared Macs" / "共享的 Mac" (ADR 0455 U-d), a static Swift literal in the
String Catalog. The page draws `DeskView` and nothing else, in this
order:

1. **This Mac** (no header):
   - the switch, labelled `switch_label`, bound to `enabled`, sending
     `DeskIntent.set_enabled`; disabled while `!switch_editable` or
     `loading`, with `switch_disabled_reason` under it;
   - `switch_caption` and `concealed_note`;
   - `status` in its tone's colour, `detail`, and `status_fix`;
   - `release_hint`, then `take_back` and `resume` while present;
   - `notice` in `notice_tone`;
   - `empty_text` with `empty_action`;
   - a progress indicator with Rust's `loading_text` ("Checking sharing…")
     while `loading`; the Members and Access tile (§6) gives its
     indicator the same text as its tooltip and spoken label.
2. **The mini map and Arrange…** (no header), while `layout` carries
   `arrange`: ADR 0437's mini map view (`SharedMacsMiniMap`) 160 pt tall
   while `layout` has a tile (§5), then the button, trailing, sent as
   `menu_action` on `layout.key` (§3), disabled with its reason ("Add a
   Mac first") while no Mac is shared. Rust answers with the draft and
   Shared Macs, and the sheet shows (§5).
3. **Shared Macs**, every `members` row (not only `panel_members`): the
   presence dot (spoken and on hover as `presence_text`), `name`,
   `path_label`, the `inbound` and `outbound` lines in their tones, one
   switch labelled `share_label` bound to `share`, and the row's
   `actions` ("Remove from Shared Macs…"). Flipping the switch either way
   presses Rust's `share_action` (§3): turning a share on shows Rust's
   Share Confirm as an alert and sends only on Share; turning it off is
   sent at once (ADR 0436 §5). The switch is disabled while Rust sends no
   enabled action, and the page never sends `set_share`, so Settings has
   no one-click grant. It used to send `set_share` both ways with no
   Confirm; the panel's member rows gained the same switch, and a share
   turned on in one click from either place was the gap. Both lines are
   drawn as Rust sends them, so a Mac that is not shared reads "Not
   shared with {mac}" twice.
4. **Add a Mac**, every `candidates` row: `name`, `detail` and its `add`
   action ("Add…", with its Confirm, disabled with its reason without
   `desk.v1`).
5. **Options**, once `loading` is false:
   - "Allow sharing over relay connections", bound to `allow_relay`,
     sending `DeskIntent.set_allow_relay`, with the static footer
     "Slower, and the relay can see keystroke timing.";
   - "Connect over" (U-f), a picker over `interface_options` (each
     `DeskChoice.label`), selecting `interface`, with the selected
     choice's `detail` ("Prefers Thunderbolt") under it. It sends
     `DeskIntent.set_interface(value)` for every selection, as chosen.
     app-core alone drops a choice that changes nothing, since every
     write forgets what a pair learned (ADR 0452, ADR 0436 §5); the page
     used to drop it too, against a projected value that can lag behind
     the status app-core checks.
6. **Release**, while `release_line` is set (musterd has answered):
   `release_line`, Rust's sentence ("⌃⌥⇧X returns your keyboard and mouse
   to this Mac", ADR 0436 §2.7); Swift composes no sentence around
   `release_chord`.
7. **Permissions**, every `permissions` row: `title`, `state_text`, an
   SF Symbol for `state`, `needed_for`; while the state is not GRANTED,
   `holder_name`, `holder_path` (selectable) and `instruction`; then the
   row's `fixes` (Request Access, Open System Settings, Restart, Copy
   Path). The colour is Rust's `tone`, the same as the panel's: a missing
   required row is FAILED, a required one waiting for a restart
   ATTENTION, and a row no enabled feature needs stays plain
   (menu-bar-ui §4.10). Swift no longer derives it. There is no Screen Recording row: Settings › This
   device keeps its own.

Not drawn: a clipboard switch, per-right switches, one-way access, and
"Lock this Mac when a shared Mac locks". `follow_desk_locks` is S10's
and ADR 0436 projects no field for it.

### 3. Buttons and confirmations

- Every `PanelAction` is a button labelled `label`, styled by `role`
  (PRIMARY prominent, DESTRUCTIVE with the destructive role, SECONDARY
  plain), enabled by `enabled`, with `disabled_reason` as its tooltip and
  accessibility hint. Pressing it sends `Intent.menu_action{row_key, id}`
  with the `key` of the message that carries it (`DeskView.key` for the
  view's own buttons). Swift never reads the id.
- A `PanelAction` with a `confirm` shows an **alert**, never inline:
  `title`, `message`, a cancel button labelled `cancel_label` and a
  confirm button labelled `confirm_label`, with the destructive role for
  DESTRUCTIVE actions. Only the confirm button sends. One alert serves
  every page, held by `SettingsView`.
- Settings never offers "don't ask again". `offer_dont_ask` is never set
  for Add, Allow or a share (ADR 0436 R12), and Settings sends
  `dont_ask = false` for every action.
- `presentation` is ignored in Settings (see §1).

### 4. Settings › Displays

This Mac's displays only (`MonitorsView`), until ADR 0433:

- a progress indicator with Rust's `loading_text` ("Reading displays…")
  while `loading`; `empty_text` once listed;
- one section per `MonitorGroup`, headed by `title` and `summary`;
- each `MonitorRow`: `title`, `detail`; a "Brightness" slider labelled
  `a11y_label` while `has_level`, showing `target_percent` while
  `has_target`, else `applied_percent`. A CONTINUOUS row sends
  `MonitorsIntent.set_level{key, percent, commit: false}` no faster than
  `preview_interval_ms` while dragging; every row sends `commit: true` on
  release, a change without a drag (a key press) is a commit at once, and
  each accessibility step of 5 % is a commit. The thumb keeps the value
  the person chose until Rust's row shows it (`target_percent` while
  `has_target`, else `applied_percent`), so it does not jump back before
  the target echoes; a late answer to a preview or a stale reading's age
  changes the row without ending the hold. The hold also ends when the
  row's `write` turns FAILED or DEFERRED, when the row stops taking input,
  when Rust refuses a request (app-core then leaves the row as it was and
  sets a FAILED `notice`), and at the latest 2 s after the choice, so a
  refused or unanswered level never stays on the thumb. A row with a
  `block` shows `state_text` in place of the percent and its slider is
  disabled.
  "Control" shows `method_text` and `state_text` in `tone`. "Use DDC/CI
  for this display" shows while `ddc_available`, bound to `ddc_enabled`,
  and sends `MonitorsIntent.set_ddc`. The row's `actions` (Disconnect…,
  Refresh, Try Again) are buttons as in §3. Each row is one accessibility
  container named by `title`, so VoiceOver says which display a switch or
  button belongs to;
- "Disconnected": each `DisconnectedMonitor` with its actions (Reconnect,
  Forget), named by its `title` the same way;
- a switch labelled `ask_before_dim_label` ("Ask before dimming"),
  bound to `ask_before_dim`, in its own section once Rust labels it (once
  the displays are listed). It sends `MonitorsIntent.set_ask_before_dim`,
  which writes musterd's stored `monitors.ask_before_dim` (ADR 0432); a
  refusal shows as the FAILED `notice`;
- `notice` in `notice_tone`.

Dim all, Restore, the outcome strip and "Who can change these displays"
wait for ADR 0433, so nothing on the page dims yet. "Ask before dimming"
was first left for ADR 0433 too, since there is no Dim all to ask about;
it is drawn now because the setting already exists in musterd and the
page is where it is changed (ADR 0436 §6).

### 5. The arrangement sheet and the mini map

- **Opening.** Settings › Shared Macs shows `layout.arrange` (Arrange…)
  in its own section after This Mac (§2), sent as `menu_action` on
  `layout.key`. Rust opens the draft and sets a new `settings_section` on
  Shared Macs, so the page follows the target (§1) and the sheet shows
  over it, whichever page was shown; the panel's Arrange… and a tile's
  context menu reach the same draft the same way. The section draws the
  160 pt mini map of `layout` above Arrange…: the panel's
  `SharedMacsMiniMap` with a `height`, so the tiles, the pointer glyph,
  the arrow and the sentences VoiceOver reads are one view. A click on
  it, or Return or Space while it has focus, sends Arrange…; each tile's
  `actions` (Arrange… and "Stop Sharing with {mac}…") are its context
  menu and accessibility actions, sent through the page's
  `SettingsActions`, so Stop Sharing asks first with Rust's Confirm as
  an alert (§3).
- A sheet shows `draft` while it is present and Settings › Shared Macs is
  the page shown. It is attached to the Settings split view, so it covers
  the whole Settings window.
- **Closing.** Cancel and Escape send `draft.cancel` (Escape in an
  inspector field first ends the edit; see Keyboard); Rust drops the
  draft and the sheet goes. The sheet cannot be dismissed any other way
  (`interactiveDismissDisabled`), and nothing else sends `cancel`. A
  window that closes takes the sheet with it and sends nothing, so the
  draft survives as ADR 0436 §10 says, and the sheet is back when the
  window shows Settings › Shared Macs again. An accepted Apply closes it
  from Rust.
- **Canvas.** It fits `draft.extent` with 24 pt of padding, centred.
  Tiles are drawn at their `rect` in their Mac's identity colour
  (`color_slot`; a 1.5 pt stroke and a 14 % or 16 % fill), the label tile
  with `mac_label` (an accent chip on `this_mac`'s) and a pointer glyph on
  `pointer_here`, PAUSED dashed and OFFLINE hatched. A tile named by a
  FAILED or ATTENTION issue is outlined in that tone; PLAIN issues only
  inform. Rust's `guides` are drawn while a drag snaps, and `issues` are
  listed under the canvas in their tones.
- **Selecting and dragging.** A click on a tile sends `select_tile`, a
  click on the background `select_tile("")`. A drag sends `DragTile{key,
  x, y, end: false, canvas_scale}` as the pointer moves (an unchanged
  position is not sent again), then `end: true` on release; a drag the
  system cancels ends with `end: true` where it was. The drag is measured
  in the canvas's coordinate space, which stays put, not in the tile's,
  which moves with the tile and would halve each translation. The canvas
  is held as it was when the drag began, so the extent Rust recomputes
  under the drag never rescales the canvas beneath the pointer; the
  dragged tile is drawn at the raw position and every other tile, and the
  guides, as Rust sends them.
- **Inspector** (200 pt): `selected_detail`, the X and Y fields
  (`selected_x`, `selected_y`, desk points, sent as `move_tile` when a
  field commits a changed value) and the selected tile's `a11y_position`.
  With nothing selected the fields are empty and disabled, under Rust's
  `select_hint` ("Select a display to change its position").
- **Keyboard.** The canvas is one stop in the window's key view loop;
  the selection is its cursor. Inside it, Tab and Shift-Tab send
  `select_tile` for the next or previous tile in Rust's `tiles` order
  (the first or last with nothing selected) and leave the canvas past
  either end. SwiftUI would order focusable tiles by position, so the
  tiles are not focus stops themselves. Focus alone never selects: the
  first focus a window gives on opening sends nothing. The arrow keys
  send `move_tile` for the selected tile, 1 point or 10 with Shift.
  Return presses `apply` while it is enabled and Escape presses `cancel`,
  except while an inspector field is being edited: there Return commits
  the field and Escape ends the edit, so a second Escape cancels and a
  slip in a field never drops the draft.
- **Placing.** A label tile's context menu offers its `places`, each sent
  as `DeskIntent.place{device_id, side, of}` and enabled as the option
  says; a disabled option's `disabled_reason` heads the menu.
- **Toolbar.** The header draws `auto_arrange` and `revert`, the footer
  `cancel` and `apply`, with `apply.disabled_reason` beside a disabled
  Apply in readable text. With a `conflict`, a banner shows its text with
  `load_theirs` and `apply_mine`. All are §3 buttons on `draft.key`. The
  sheet holds its own confirmation alert, since the Settings window's
  cannot show over a sheet; the draft's buttons carry none today.
- **VoiceOver.** The canvas is a container labelled "Arrangement". Each
  tile is one element labelled with Rust's `a11y_position` sentence (the
  title when it has none), valued with Rust's `a11y_value`, the same as
  the mini map's: its Mac on the label tile, "Offline", "Not shared" or
  "Not sharing" for a hatched or dashed tile, and "Pointer is here",
  joined as each language punctuates a list (ADR 0436 §10; Swift used to
  compose "Mac-B, pointer is here" and left PAUSED and OFFLINE unsaid),
  marked selected, selected by its default action, and offering its
  enabled places as custom actions. Each issue is spoken with its tone
  first, "Error: …" for FAILED and "Warning: …" for ATTENTION, since the
  symbol and colour that show the tone are not spoken.

### 6. Access to this device and Member permissions

- **Member permissions** shows one "Shared Macs" tile while
  `vm.desk.supported`, after the member list: `members_tile` ("Shared
  Macs: 2"), which names the tile, or the bare "Shared Macs" while it is
  empty during loading, and `manage` ("Manage…"), which sends
  `menu_action` and opens Settings › Shared Macs through Rust. The tile is
  `SharedMacsTile`, drawn like ADR 0212's `DeviceControlTile` but with a
  button instead of a switch, so `DeviceControlTile` stays private.
- **Access to this device** shows the same tile after what this device
  offers its members, with a read-only mirror inside it: one line per
  added Mac, in Rust's order, with its `name` and its `inbound` line
  ("Mac-B can use this Mac", "Not shared with Mac-B") in that line's tone.
  `DeskMemberRow.inbound` is ADR 0436's line for that Mac using this Mac,
  which is what this page is about; the outbound and summary lines are
  not drawn here, and Swift composes no access text. Sharing is still
  edited only on Settings › Shared Macs, through Manage….
- The Access page's `Policy` draft (`AccessPolicyDraft`) ignores `desk`
  when it decides whether Save is enabled; a new policy that differs only
  in `desk` keeps every edit and takes the new `desk`, and any other
  change resets the draft as before, matching app-core's `Msg::Policy`
  rule (ADR 0436 §4). musterd carries `Policy.desk` over from its own
  state, so a Save never undoes a share change.
- The Accessibility row on Settings › This device reads "Enable musterd":
  musterd holds that grant. The Screen Recording row keeps "Enable Muster",
  since the bundle holds it
  ([ADR 0125](0125-screen-recording-is-the-bundles-and-only-a-restart-takes-it.md)).

### 7. Text and code layout

- Static Swift literals, each in `Apps/Shared/Localizable.xcstrings` with
  en and zh-Hans in the commit that adds it: "Shared Macs" (共享的 Mac),
  "Displays" (显示器), "Add a Mac", "Options", "Allow sharing over relay
  connections", its footer, "Connect over", "Release" (收回控制),
  "Permissions", and for §4 and §5
  "Brightness", "Control", "Use DDC/CI for this display", "Disconnected"
  and "Arrangement", with the inspector's "X" and "Y" (排列, X, Y).
  "Pointer is here" and "%@, pointer is here" were literals here and are
  now Rust's `a11y_value`; they were removed from the String Catalog.
  Everything else is Rust text and is never translated in Swift, apart
  from the two kinds of catalog format ADR 0436 §2.7 allows around Rust
  values: the spoken list join "%@, %@" ("%@，%@"), and the spoken tone
  of an arrangement issue, "Error: %@" and "Warning: %@" (§5), which
  VoiceOver reads in place of the symbol. zh-Hans keeps computer terms
  in English and uses 键盘和鼠标, 显示器, 共享的 Mac and 收回控制. A
  one-line title that truncates carries its full text as a tooltip.
- The pages and their pure logic live in `Sources/MusterUI/Settings/`, so
  `swift test` covers them: `SettingsCategory`, `SettingsNavigation`,
  `SettingsActions` (what a control sends, and whether it asks first),
  `SharedMacsSettings.sections(_:)` and `DisplaysSettings.sections(_:)`
  (which sections show, in order), `SharedMacsSettings.arrange(_:)`
  (whether Arrange… shows), `DisplaysSettingsRow.parts(_:)` (what
  a display row shows), `DisplayLevelSlider` (what a brightness slider
  sends, and when its thumb follows Rust again), `SharedMacsTile` (with
  its `accessLines(_:)`) and `AccessPolicyDraft`, and for the sheet
  `ArrangementCanvas` and `ArrangementDrag` (the fit and the drag in desk
  points), `ArrangementActions` (what each edit, key and button sends,
  and what closing does) and `ArrangementPresentation` (when the sheet
  shows, its parts and buttons, and what VoiceOver says).
  The Shared Macs and Displays pages are `#if os(macOS)`; the category
  enum compiles on iOS and never shows them there.
- Colours are ADR 0437's `MusterTokens`: a Rust tone's text colour is
  `MusterTokens.foreground(_:)`, the same helper the panel uses, and the
  arrangement tiles take the identity roles and tile opacities
  (menu-bar-ui §7.1). The sheet keeps its tiles translucent, so a tile
  dragged over another shows both. The offline hatch is the panel's
  `SharedMacsHatch`, a tile's spoken label is the mini map's
  `SharedMacsMiniMap.tileLabel(_:)`, and the slider's preview interval is
  the panel's `PreviewThrottle`, whose held value the page drops instead
  of flushing. The slider takes the panel's `BrightnessControl` rule for
  whether a row takes input, its 5 % step and the `SetLevel` it builds;
  only the thumb's hold after a release stays the page's own.

### 8. Slices

1. S18-0: this ADR.
2. S18-1: navigation (§1), with the Displays category drawing its rows
   read-only.
3. S18-2: the Shared Macs page (§2, §3).
4. S18-3: the Displays page (§4).
5. S18-4: the mini map on the page and the arrangement sheet (§5).
6. S18-5: the Access page, the Members tile, the Access draft and the
   copy fix (§6).

## Alternatives

- **Keep the selection in Swift and add a deep-link call.** Two sources
  for one page; the id-based target already tells a new request from an
  old value.
- **Reset the target when the screen leaves Settings.** ADR 0436 chose a
  one-shot id instead; reopening on the page last shown is what a person
  expects from a settings window.
- **Confirmations as a sheet or `confirmationDialog`.** An alert carries
  Rust's title, message and two labels with nothing to lay out, and it is
  modal to the window as a sheet would be.
- **One line per Mac when both access lines read the same.** That is
  Swift deciding which access text matters; ADR 0436 decides it.
- **Only the tile on the Access page, with no per-Mac lines.** The page
  is about access to this device, and ADR 0436 already projects each
  Mac's inbound line; leaving it out hides who can use this Mac from the
  page that names it.
- **Mirror the summary or both lines on the Access page.** The summary is
  the panel's one line and may speak of this Mac using the other; the
  outbound line is not access to this device. Both are on Settings ›
  Shared Macs.
- **End the slider's hold on any new row.** A late answer to a preview or
  a stale reading's age changes the row before the echo, and the thumb
  jumped back; a refused request changes no row, and the thumb kept the
  refused level.
- **Name the page "Keyboard and mouse".** The owner chose "Shared Macs"
  (ADR 0455 U-d); the page also governs the clipboard, and displays once
  ADR 0433 lands.

## Consequences

- The panel's buttons and attention rows open the right Settings page,
  and Settings remembers its page across visits.
- Every sharing control the person needs is on one page, with one switch
  for this Mac and one per Mac, and nothing on it can widen a grant
  without a deliberate act.
- The pages are macOS only. iOS, Android and HarmonyOS have no sharing or
  displays page (Universal Control does not apply there); the iOS Settings
  list compiles the new categories but never shows them. Windows and Linux
  pages are future work, not built yet.
- The pages and the panel share one set of tokens, one permission tone
  and one mini map, so a change to one changes both.

## Verification

See §8. Results are recorded here as each slice lands.

- S18-0: `scripts/check-adr.sh origin/main` and
  `python3 scripts/check-public-content.py`.
- S18-1, navigation: `swift test` with the debug `libmuster_ffi.a` (169
  tests, among them the 8 of `SettingsNavigationTests`:
  `testSharedMacsAndDisplaysSitAfterThisDeviceAndBeforeIntegrations`,
  `testNewPagesShowOnlyWhileTheirViewsAreSupported`,
  `testTargetAppliesOncePerID`,
  `testSidebarChoiceIsSentAndItsEchoKeepsThePage`,
  `testUnspecifiedOrHiddenShowsGeneralOnAMacAndTheListOnAPhone` and
  `testAViewThatAppearsReopensOnThePageRustHolds`), and `python3
  scripts/check-i18n.py`. The Shared Macs category shows only the status
  line until S18-2.
- S18-2, the Shared Macs page: `swift test` with the debug
  `libmuster_ffi.a` (184 tests, among them the 15 of
  `SharedMacsSettingsTests`: `testSectionsInOrder`,
  `testLoadingShowsOnlyThisMac`,
  `testShareSwitchSendsSetShareWithoutAsking`,
  `testInterfaceIsSentOnlyOnARealChange`,
  `testInterfacePickerOffersEveryChoiceAndShowsTheChosenDetail`,
  `testButtonWithoutConfirmSendsMenuActionWithItsRowKey`,
  `testConfirmedButtonAsksFirstAndSendsOnlyOnConfirm`,
  `testAddNeverSendsDontAsk`, `testDisabledButtonSendsNothing`,
  `testPermissionTone` and `testPageLaysOut`, which hosts the page at
  560 pt in an `NSHostingView`), `python3 scripts/check-i18n.py` and
  `python3 scripts/check-public-content.py`.
- S18-3, the Displays page: `swift test` with the debug
  `libmuster_ffi.a` (the 19 of `DisplaysSettingsTests`, among them
  `testSectionsInOrder`,
  `testContinuousRowPreviewsNoFasterThanItsIntervalThenCommitsOnRelease`,
  `testOnReleaseRowSendsNothingWhileDraggedAndOneCommit`,
  `testChangeWithoutADragCommitsAtOnce`,
  `testAccessibilityStepsFivePercentAndCommitsEachStep`,
  `testThumbHoldsTheReleasedValueUntilRustsNextRow`,
  `testBlockedRowSendsNothing`, `testDdcSwitchSendsSetDdc`,
  `testDisconnectAsksFirstAndSendsOnlyOnConfirm`,
  `testReconnectAndForgetSendTheDisconnectedRowsKey` and
  `testPageLaysOut`), `python3 scripts/check-i18n.py` and `python3
  scripts/check-public-content.py`.
- S18-5, Access and Members: `swift test` with the debug
  `libmuster_ffi.a` (the 8 of `AccessAndMembersSettingsTests`:
  `testSharingChangeLeavesSaveDisabled`,
  `testSharingChangeKeepsTheDraftsEditsAndTakesTheNewDesk`,
  `testChangeOutsideSharingResetsTheDraft`,
  `testSharingClearedClearsTheDraftsDesk`,
  `testTileShowsOnlyWhileSharingIsProjected`,
  `testTileTitleIsRustsCountOrTheBareTitleWhileLoading`,
  `testManageSendsMenuActionOnTheDeskKey` and `testTileLaysOut`), and
  the full `swift test`; `python3 scripts/check-i18n.py` and `python3
  scripts/check-public-content.py`. The app-core half of the draft rule
  is ADR 0436's (S16). The copy pass over the new pages set the zh-Hans
  of "Release" to 收回控制 (the product term for taking control back),
  of the DDC/CI switch to 为此显示器使用 DDC/CI and of the relay footer to
  …按键的时序, and gave every one-line title that truncates (a display, a
  disconnected display, a member, a candidate, the tile) its full text as
  a tooltip.
- Review findings on the pages (S18-3 and S18-5): the slider's hold now
  ends when Rust's row shows the level, when its write turns FAILED or
  DEFERRED, when the row stops taking input, on a refusal (a FAILED
  `notice`), and at the latest 2 s after the choice, not on any new row;
  `DisplaysSettingsRow.parts(_:)` holds what a display row shows; each
  display row and disconnected display is an accessibility container
  named by its title; the Access page mirrors each Mac's inbound line
  read-only.
  Checks: the full `swift test` with the prebuilt `libmuster_ffi.a` (222
  tests, 0 failures; among them the 28 of `DisplaysSettingsTests`, new:
  `testRowPartsFollowRustsFields`,
  `testDdcSwitchShowsOnlyWhileDdcIsAvailable`,
  `testSliderShowsOnlyWithALevel`,
  `testBlockedRowShowsItsStateInPlaceOfThePercent`,
  `testThumbHoldsTheReleasedValueUntilRustEchoesIt`,
  `testFailedWriteBringsTheThumbBackToTheVerifiedLevel`,
  `testRefusedCommitBringsTheThumbBack`,
  `testOtherRowChangesKeepTheChosenLevel`,
  `testRowThatStopsTakingInputEndsTheHold` and
  `testHoldEndsAtTheLatestAfterItsLimit`; and the 10 of
  `AccessAndMembersSettingsTests`, new:
  `testAccessMirrorIsEachMacsInboundLineInRustsOrder` and
  `testAccessMirrorLeavesOutAMacWithoutAnInboundLine`, with
  `testTileLaysOut` now also laying out the mirror), `python3
  scripts/check-i18n.py`, `python3 scripts/check-public-content.py` and
  `scripts/check-adr.sh origin/main`. No new Swift literal. The
  accessibility containers are not covered by a test; VoiceOver is part
  of device acceptance. The Xcode build runs at integration.
- S18-4, the arrangement sheet: `swift test` with the debug
  `libmuster_ffi.a` (216 tests, among them the 32 of
  `ArrangementSheetTests`: `testCanvasFitsTheExtentWithPadding`,
  `testCanvasRoundTripsDeskPoints`,
  `testDragSendsCanvasScaleAndEndsOnRelease`,
  `testADragKeepsItsCanvasAndDrawsTheRawPosition`,
  `testArrowKeysNudgeTheSelectedTileByOneOrTenWithShift`,
  `testReturnPressesApplyOnlyWhileRustEnablesIt`,
  `testInspectorSendsMoveTileOnlyOnAChange`,
  `testToolbarButtonsSendMenuActionOnTheDraftKey`,
  `testApplyFollowsTheViewsEnabledState`,
  `testPlacePutsTheLabelTilesMacBesideAnother`,
  `testPlacesAreEnabledAsTheViewSays`,
  `testCancelAndEscapeCloseTheDraft`, `testClosingTheWindowKeepsTheDraft`,
  `testTilesSpeakRustsAdjacencySentence`,
  `testSpokenValueNamesTheMacAndThePointer`,
  `testConflictBannerOffersLoadTheirsAndApplyMine`,
  `testApplyIsDrawnAsRustEnablesIt` and
  `testSheetLaysOutAndSendsNothing`, which hosts the sheet in an
  `NSHostingView` at 640 × 440 and 960 × 640), `python3
  scripts/check-i18n.py`, `python3 scripts/check-public-content.py` and
  `scripts/check-adr.sh origin/main`. SwiftUI builds its accessibility
  tree only for an assistive client, so the tests check what VoiceOver is
  given (labels, values, places) and the parts and buttons the sheet
  draws from, not the tree itself. The mini map on the page waits for
  S17's mini map view.
- S18-4 review fixes: `swift test` with the prebuilt `libmuster_ffi.a`
  (221 tests, 37 in `ArrangementSheetTests`). Four tests
  host views in a window and feed them AppKit events:
  `testDraggingATileFollowsThePointer` drags Mac-B's display 80 pt in
  10 pt steps and checks that every `DragTile` x grows by translation /
  `canvas_scale` and the last has `end: true` (measured in the tile's own
  space, the old gesture sent half the distance);
  `testTabOnTheCanvasSelectsInRustsOrder` checks that the window's first
  focus sends nothing and that Tab and Shift-Tab select in Rust's order;
  `testEscapeInAFieldKeepsTheDraft` checks that Escape in the X field
  ends the edit without `cancel` and a second Escape cancels (the old
  sheet sent `cancel`); and `testSheetLaysOutAndSendsNothing` now makes
  its window key, also with nothing selected, and checks that no text
  field takes the first focus. `testTabWalksTheTilesInRustsOrder`,
  `testIssuesSpeakTheirToneFirst`,
  `testReturnAndEscapeLeaveTheButtonsWhileAFieldIsEdited` and the
  updated `testSpokenValueNamesTheMacAndThePointer` cover the rest; the
  Return and Escape tests press the buttons that carry those keys, as
  the sheet does. Also `python3 scripts/check-i18n.py`, `python3
  scripts/check-public-content.py` and `scripts/check-adr.sh
  origin/main`.
- The pages and the sheet together (the arrange branch merged, then
  Arrange… wired to the sheet): the full `swift test` with the prebuilt
  `libmuster_ffi.a` (263 tests, 0 failures; among them the 37 of
  `ArrangementSheetTests`, the 28 of `DisplaysSettingsTests`, the 10 of
  `AccessAndMembersSettingsTests`, the 8 of `SettingsNavigationTests`
  and the 19 of `SharedMacsSettingsTests`, new:
  `testArrangeShowsOnlyWhileRustProjectsItsLayout`,
  `testArrangeSendsMenuActionOnTheLayoutKey`,
  `testRustsAnswerToArrangeShowsTheSheetOverSharedMacs` and
  `testArrangeBringsTheSheetOverThePageAndRustClosesIt`, which hosts the
  page with the sheet attached in a window: the sheet attaches when
  Rust's answer (the draft and Shared Macs) arrives and leaves when the
  draft drops, and showing or closing it sends nothing),
  `python3 scripts/check-i18n.py`, `python3
  scripts/check-public-content.py` and `scripts/check-adr.sh
  origin/main`. The String Catalog merged as the union of both branches'
  entries, each with en and zh-Hans; the wiring adds no Swift literal.
  These checks ran with SwiftPM only. The full Xcode build of the app
  (`xcodebuild`, after `generate-project.sh`) has not run on this branch
  and is pending at integration.
- Merged into the desk branch after ADR 0437's panel, then joined with
  it (§1 presenting through the window presenter, the mini map on
  Settings › Shared Macs, `release_line` under Release, and one copy of
  each helper both slices had): `cargo build -p muster-ffi` (debug,
  under the build lock after cleaning the workspace crates), `swift
  build` and the full `swift test` with that library (389 tests, 0
  failures; among them the 37 of `ArrangementSheetTests`, the 28 of
  `DisplaysSettingsTests` and the 23 of `SharedMacsSettingsTests`, new:
  `testReleaseShowsRustsLine`,
  `testMiniMapDrawsWhileRustProjectsATile`,
  `testMiniMapSendsThroughThePage`, `testSentButtonPresentsAfterSending`
  and `testPermissionToneIsThePanels`), `gen-protos.sh` rerun with no
  diff, `python3 scripts/check-i18n.py` (the "%@ returns your keyboard
  and mouse to this Mac" entry left the String Catalog with the Swift
  sentence), `python3 scripts/check-public-content.py` and
  `scripts/check-adr.sh origin/main`. `xcodebuild` has not run on the
  joined branch yet.
- The first full Xcode build of the joined desk branch (the same run as
  ADR 0437's), after `main` at `957ea9f6` was merged in:
  `scripts/generate-project.sh` (XcodeGen 2.49.0) left `project.pbxproj`
  and the MusterMac scheme as committed, so every file under `Apps/` was
  already in the project; it only added XcodeGen 2.49's
  `buildArchitectures` attribute to three other schemes, which was left
  out as in S17-2. `xcodebuild -scheme MusterMac -configuration Debug
  CODE_SIGNING_ALLOWED=NO`, under the build lock and linked against the
  debug `libmuster_ffi.a` (`OTHER_LDFLAGS`): every Swift compile step
  (MusterCore, MusterUI and the app target), the String Catalogs and the
  links of `Muster.debug.dylib` and the `Muster` executable succeeded,
  with no Swift warning and no `error:` line. The build then stopped, as
  expected, at the "Bundle musterd and muster" phase, because no release
  musterd was built, so "Embed source-built desktop engines" did not
  run. The iOS compile check, `xcodebuild -scheme MusterUI -destination
  'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO`, succeeded
  with no Swift warning (MusterCore and MusterUI for arm64 and x86_64).
  `swift build` and the full `swift test` with the same library: 389
  tests, 0 failures. A first `swift test`, run while cargo was busy,
  failed two timing-sensitive `MacConversationTests` scroll tests
  (`testEarlierResponseDuringLiveScrollKeepsOriginalRowInPlace` and
  `testTrackpadHistoryResponsesPreserveAnchorAcrossPages`), which this
  work does not touch; they passed alone and in the full rerun on an
  idle machine.
- The gaps closed in Rust (ADR 0436 Verification, 2026-12-12), drawn
  here: the member switch presses `share_action` (Share as an alert that
  sends only on Share, turning off sent at once, `SettingsActions
  .setShare` replaced by `flipShare`); permission colour from `tone`;
  `loading_text` beside the progress indicators of Shared Macs, its tile
  and Displays; `select_hint` in the inspector; tiles valued by
  `a11y_value`; and Settings › Displays gains "Ask before dimming"
  (`SettingsActions.setAskBeforeDim`). Checks: the full `swift test`
  (389 tests, 0 failures), with
  `SharedMacsSettingsTests.testShareSwitchAsksBeforeSharingAndStopsAtOnce`,
  `DisplaysSettingsTests.testAskBeforeDimSendsItsIntent`,
  `ArrangementSheetTests.testSpokenValueIsRusts` and the sheet laid out
  with the hint; `python3 scripts/check-i18n.py`. `xcodebuild` was not
  run. Three tests named above were dropped here, not kept:
  `testShareSwitchSendsSetShareWithoutAsking` (S18-2) asserted the
  one-click grant the gaps removed and is replaced by
  `testShareSwitchAsksBeforeSharingAndStopsAtOnce`; `testPermissionTone`
  (S18-2) and its joined successor `testPermissionToneIsThePanels`
  checked a tone Swift derived, which is now Rust's `PermissionRow.tone`,
  asserted in app-core
  (`update::desk::tests::needs_permission_mode_from_adapter_down_and_missing_grant`
  and `fresh_mac_has_no_permission_row_or_problem_badge`), while
  `SharedMacsSectionTests.testPermissionExpansion` keeps the panel's
  expansion rule.
- The Xcode build after the gaps branch (`5512401f`) was merged into
  the joined desk branch, the same run as ADR 0437's: the regenerated
  project matched the committed one apart from XcodeGen 2.49's
  `buildArchitectures` attribute, which was left out; from an emptied
  `Build` folder, `xcodebuild -scheme MusterMac -configuration Debug
  CODE_SIGNING_ALLOWED=NO`, under the build lock and linked against the
  merged branch's debug `libmuster_ffi.a`, compiled all 402 Swift steps
  and linked `Muster.debug.dylib` and the `Muster` executable with no
  Swift warning and no `error:` line, then stopped, as expected, at
  "Bundle musterd and muster" (no release musterd; "Embed source-built
  desktop engines" did not run); the iOS compile check of MusterUI for
  'generic/platform=iOS Simulator' succeeded with no Swift warning; and
  the full `swift test` passed (389 tests, 0 failures). The share
  switch's alert, "Ask before dimming", the loading text, the
  inspector's hint and Rust's tile values thus build in the app target.
- Final review findings on the desk branch (`db2f5074`), 2026-12-12:
  "Connect over" sends every selection (`SettingsActions.setInterface`
  lost its `from:` check), leaving the same-value and empty-value rule to
  app-core's `changes_interface` (§2 item 5);
  `testInterfaceIsSentOnlyOnARealChange` (S18-2) is replaced by
  `SharedMacsSettingsTests.testInterfacePickerSendsEverySelection`. §7
  records the two catalog formats Swift puts around Rust values (the
  spoken join and an issue's spoken tone, ADR 0436 §2.7), and the gaps
  entry above names the three tests it dropped and their successors.
  Checks: the full `swift test` (390 tests, 0 failures), the Xcode builds
  recorded in ADR 0437 (MusterMac through the link of the `Muster`
  executable, and the iOS compile check of MusterUI), `python3
  scripts/check-i18n.py`, `python3 scripts/check-public-content.py` and
  `scripts/check-adr.sh origin/main`.
- Other platforms: iOS, Android and HarmonyOS are compile checks only
  (shared protos and the shared Settings view); Universal Control does
  not apply there, and no acceptance is planned for them. Windows and
  Linux Settings pages are future work, not built yet.
- Pending for the coordinator: the Xcode build with the release musterd
  and its helpers bundled (the post-build phases), the compile checks of
  the other platforms (the MusteriOS app link included), signed builds
  and device
  acceptance on Mac-A and Mac-B: add Mac-B from Settings › Shared Macs
  and allow it on Mac-B; both member rows show both directions; turning
  Mac-B's switch off on Mac-A walls both ways; "Connect over" changes the
  binding only when another choice is picked; Arrange… opens the sheet,
  a drag snaps with guides, Apply is blocked while a Mac touches no
  other, Return applies and Escape cancels, the inspector reads its hint
  with nothing selected, closing the window and
  reopening Settings shows the same draft, and VoiceOver reads each
  tile's position; the page's mini map opens Arrange… on a click and its
  tile menu's Stop Sharing asks first; a member's switch asks once
  before sharing and turns off at once; "Ask before dimming" keeps its
  value across a musterd restart; the panel's Manage…, Add a Mac…
  and Arrange… open Settings on Shared Macs, also with the main window
  closed or minimized; every page in English and Simplified Chinese.
