# ADR 0438: The Shared Macs and Displays Settings pages in Swift

- Date: 2026-12-11
- Status: Proposed; Settings navigation, the Shared Macs page, the
  Displays page and the Access and Members pieces built and tested on
  macOS; the arrangement sheet and device acceptance pending; macOS only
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
  - [desk-plan](../architecture/desk-plan.md) S18;
    [menu-bar-ui](../architecture/menu-bar-ui.md) §4.3-§4.6, §4.10, §5.1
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
  main window after sending them (ADR 0437); this view only applies the
  target. Inside Settings the person already acts in the main window, so
  a page never raises anything.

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
   - a progress indicator while `loading`.
2. **Shared Macs**, every `members` row (not only `panel_members`): the
   presence dot, `name`, `path_label`, the `inbound` and `outbound`
   lines in their tones, one switch labelled `share_label` bound to
   `share` that sends `DeskIntent.set_share{device_id, on}`, and the
   row's `actions` ("Remove from Shared Macs…"). The switch asks nothing:
   turning it off only takes access away, and turning it on is the
   deliberate act ADR 0436 §5 names. Both lines are drawn as Rust sends
   them, so a Mac that is not shared reads "Not shared with {mac}" twice.
3. **Add a Mac**, every `candidates` row: `name`, `detail` and its `add`
   action ("Add…", with its Confirm, disabled with its reason without
   `desk.v1`).
4. **Options**, once `loading` is false:
   - "Allow sharing over relay connections", bound to `allow_relay`,
     sending `DeskIntent.set_allow_relay`, with the static footer
     "Slower, and the relay can see keystroke timing.";
   - "Connect over" (U-f), a picker over `interface_options` (each
     `DeskChoice.label`), selecting `interface`, with the selected
     choice's `detail` ("Prefers Thunderbolt") under it. It sends
     `DeskIntent.set_interface(value)` only when the value changes: every
     write forgets what a pair learned (ADR 0452).
5. **Release**, once `loading` is false: "{release_chord} returns your
   keyboard and mouse to this Mac".
6. **Permissions**, every `permissions` row: `title`, `state_text`, an
   SF Symbol for `state`, `needed_for`; while the state is not GRANTED,
   `holder_name`, `holder_path` (selectable) and `instruction`; then the
   row's `fixes` (Request Access, Open System Settings, Restart, Copy
   Path). A required row that is not granted takes the FAILED colour.
   There is no Screen Recording row: Settings › This device keeps its own.

Not drawn: a clipboard switch, per-right switches, one-way access, and
"Lock this Mac when a shared Mac locks". `follow_desk_locks` is S10's
and ADR 0436 projects no field for it. The mini map and Arrange… join the
page with the arrangement sheet (§5).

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

- a progress indicator while `loading`; `empty_text` once listed;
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
- `notice` in `notice_tone`.

Dim all, Restore, the outcome strip, "Ask before dimming" and "Who can
change these displays" wait for ADR 0433. musterd already stores "Ask
before dimming" (`monitors.ask_before_dim`, ADR 0432), but `MonitorsView`
projects no field for it and `MonitorsIntent` has no op, so the page
draws no control for it until there is a Dim all to ask about.

### 5. The arrangement sheet and the mini map

- Settings › Shared Macs shows `layout` as a 160 pt mini map (S17's
  view), with `layout.arrange` beside it and each tile's `actions` as its
  context menu.
- A sheet over Settings shows `draft` while it is present. Escape, Cancel
  and closing the sheet send `draft.cancel`.
- The canvas fits `draft.extent` with 24 pt of padding. Tiles are drawn
  at their `rect`, the label tile with `mac_label`, `this_mac` and
  `pointer_here` marked, PAUSED dashed and OFFLINE hatched; `guides`
  while a drag snaps; `issues` under the canvas in their tones.
- A click sends `select_tile`. A drag shows the raw position and sends
  `DragTile{key, x, y, end: false, canvas_scale}`, then `end: true` on
  release; the inspector's X and Y fields and the arrow keys (1 point,
  10 with Shift) send `move_tile`. A label tile's context menu offers its
  `places`, each sent as `DeskIntent.place{device_id, side, of}`.
- The toolbar draws `auto_arrange`, `revert`, `cancel` and `apply`, and
  with a `conflict`, its text with `load_theirs` and `apply_mine`, all as
  §3 buttons on `draft.key`. Return presses `apply` while it is enabled.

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
  connections", its footer, "Connect over", "Release" (收回控制), "%@ returns your
  keyboard and mouse to this Mac", "Permissions", and for §4 and §5
  "Brightness", "Control", "Use DDC/CI for this display", "Disconnected"
  and "Arrangement". Everything else is Rust text and is never
  translated in Swift. zh-Hans keeps computer terms in English and uses
  键盘和鼠标, 显示器, 共享的 Mac and 收回控制. A one-line title that
  truncates carries its full text as a tooltip.
- The pages and their pure logic live in `Sources/MusterUI/Settings/`, so
  `swift test` covers them: `SettingsCategory`, `SettingsNavigation`,
  `SettingsActions` (what a control sends, and whether it asks first),
  `SharedMacsSettings.sections(_:)` and `DisplaysSettings.sections(_:)`
  (which sections show, in order), `DisplaysSettingsRow.parts(_:)` (what
  a display row shows), `DisplayLevelSlider` (what a brightness slider
  sends, and when its thumb follows Rust again), `SharedMacsTile` (with
  its `accessLines(_:)`) and `AccessPolicyDraft`.
  The Shared Macs and Displays pages are `#if os(macOS)`; the category
  enum compiles on iOS and never shows them there.
- Tone colours are a small mapping in that folder until ADR 0437's
  `MusterTokens` lands; then the pages take the tokens.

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
- The tone mapping is temporary and moves to ADR 0437's tokens.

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
- Other platforms: iOS, Android and HarmonyOS are compile checks only
  (shared protos and the shared Settings view); Universal Control does
  not apply there. Windows and Linux Settings pages are future work, not
  built yet.
- Pending for the coordinator: signed builds and device acceptance on
  Mac-A and Mac-B: add Mac-B from Settings › Shared Macs and allow it on
  Mac-B; both member rows show both directions; turning Mac-B's switch
  off on Mac-A walls both ways; "Connect over" changes the binding only
  when another choice is picked; every page in English and Simplified
  Chinese.
