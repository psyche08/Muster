# ADR 0437: Draw the menu bar status item and panel in Swift

- Date: 2026-12-11
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; S17-0 to S17-6 built (start-up, windows, tokens,
  glyphs, the status item, the panel shell with Pause Sharing and Quit,
  Shared Macs and Displays) and joined with ADR 0438's Settings pages;
  §11 item 8 (the token lint, the Settings › General rows and the
  right-click menu's ⌥ item) open; coordinator checks and device
  acceptance pending)
- Domain: desk
- Related:
  - [ADR 0421](0421-desk-displays-and-menu-bar-design.md) (desk and
    displays design, slice S17 of its plan);
    [desk-plan](../../architecture/desk-plan.md) S17;
    [menu-bar-ui](../../architecture/menu-bar-ui.md) §2-§4, §7, §8 and §11.
  - [ADR 0435](0435-menu-bar-summary-and-ambient-session-feed.md):
    `MenuBarView`, `MenuPanel` and `MenuAction`, which this ADR draws.
  - [ADR 0436](0436-sharing-and-display-projections.md): the frozen
    contract (`DeskView`, `MonitorsView`, `SettingsTarget`, `DeskIntent`,
    `MonitorsIntent`, `OpenSettings`, `CopyText`). Every name below is its
    generated name.
  - [ADR 0455](0455-one-sharing-switch.md): one switch on this Mac and one
    share right per added Mac.
  - [ADR 0450](0450-share-keyboard-and-mouse-by-default.md),
    [ADR 0084](0084-keep-awake-menu.md),
    [ADR 0185](0185-the-daemon-hands-launch-requests-to-the-app.md),
    [ADR 0227](0227-system-launchagent-startup-gate-and-full-restart.md),
    [ADR 0411](0411-working-turn-elapsed-time-and-tokens.md),
    [ADR 0412](0412-display-strings-in-english-and-chinese.md).
  - ADR 0438 (S18, the Settings pages) and ADR 0439 (S19, open at login)
    build on this one.

## Context

- app-core projects `ViewModel.menu_bar` (S15, ADR 0435) and, since
  ADR 0436, `ViewModel.desk`, `monitors` and `settings_section`. The
  generated Swift carries them, but no Swift outside `Generated/` reads
  them, so nothing draws a status item.
- The core starts inside the main window's `.task`
  (`Apps/macOS/MusterMacApp.swift`). With no window open there is no core
  and nothing to draw an item from.
- `MusterModel.start(config:desktop:)` guards only `core == nil,
  startupTask == nil`, then clears `gate` and `startError`. After a check
  ends at a gate, a second call (for example from a new window's `.task`)
  clears the gate and runs the check again. The window's `.task` also
  registers the helper and opens file logging, which must not run twice.
- The app has no delegate, its `WindowGroup` has no id, and File › New
  Window exists. Settings… with every window closed changes Rust's screen
  and shows nothing.
- `Apps/macOS` belongs only to the Xcode `MusterMac` target, which has no
  test target; code there sees only `public` MusterUI API.
- `MusterModel.vm` is replaced on every push, chat streaming included.
- The owner's decisions of 2026-12-11 (ADR 0455): one "Share with other
  Macs" switch on this Mac; one "Share with {mac}" right per added Mac,
  which stops both directions when off; Add and Allow have no
  checkboxes. The section and Settings page are "Shared Macs" /
  "共享的 Mac" (`SETTINGS_SECTION_SHARED_MACS`). S10 (Remote capture,
  lock together) and S13 (remote displays, Dim all) are out of this round.
- The first S17 design was written against an older sketch of the
  contract. ADR 0436 froze the contract since; this ADR is rewritten
  against it.

## Decision

### 1. Start-up: the delegate starts the core once

- `MusterAppDelegate` (`Apps/macOS`, through `@NSApplicationDelegateAdaptor`)
  holds `let model = MusterModel()`, the `WindowPresenter` and the
  `StatusItemController`. `applicationDidFinishLaunching` calls
  `model.startOnce()` and then creates the status item.
  `applicationShouldTerminateAfterLastWindowClosed` returns false: the
  item outlives the window.
- `MusterModel.startOnce()` (MusterUI, macOS) holds the whole former
  window `.task` body: file logging, `DesktopHelper.registerIfInstalled()`,
  the installed desktop configuration and its `DesktopLaunch` closures, and
  `start(config:desktop:)`. One `startRequested` flag guards it. The
  window's `.task` calls only `startOnce()`, which then does nothing. Only
  the person's own `retry()`, `startService()` and
  `continueWithoutMigration()` run the check again. The flag sits in
  `startOnce(_:)`, which takes the start as a closure, so tests drive it
  with fixture launches.
- `WindowGroup("Muster", id: "main")`. File › New Window is removed
  (`CommandGroup(replacing: .newItem)`, as MusterDev does), so one main
  window reports the scene phase to the core.

### 2. Windows: `WindowPresenter`

- `showMain()` raises the existing main window: the window whose
  identifier starts with `main`, visible or minimized, and not a panel or a
  sheet. A minimized one is deminiaturized, then made key and ordered
  front. Only when none exists does it call `openWindow(id: "main")`,
  captured by `WindowOpenerBridge` (the `Commands` value that also removes
  New Window). Then it activates the app.
- `showSettings(_ section:)` with a section sends
  `Intent.open_settings{section}` (ADR 0436 §9), the deep link. Without one
  it keeps today's `navigate(to: .settings)`, so Settings… reopens the
  last page. Either way it then calls `showMain()`.
- `MusterSettingsCommands` (Settings… ⌘,) and every `PanelAction` whose
  `presentation` is `RAISE_MAIN_WINDOW` use it: `perform(_:rowKey:)` sends
  the action first, as `Intent.menu_action`, and `present(_:)` raises the
  window after. Swift never reads the action's id.
- The Settings pages (ADR 0438) follow the same rule: Muster.app hands
  `present(_:)` to the main window's views (`View.windowPresenter(_:)`,
  read as `EnvironmentValues.presentAction`), and a Settings button
  presents after it is sent. Rust's `settings_section` then picks the
  page.

### 3. Where the code lives

- `Sources/MusterUI/MenuBar/`, under `#if os(macOS)`, so Linux and iOS
  builds stay clean and `swift test` covers it:
  - `StatusGlyphs`, `StatusItemState` and `StatusMenu` (pure), and
    `StatusItemController`;
  - `WindowPresenter` (which also sends an action, then presents it) and
    `WindowOpenerBridge`;
  - `PanelFrame`, `MenuPanelWindow`, `MenuPanelController`,
    `MenuPanelModel`, the panel views, `PreviewThrottle` and
    `PauseAndQuit`.
- `Apps/macOS` keeps only `@main` and `MusterAppDelegate`.
- MusterDev does not host the status item. It stays a development window
  over an isolated musterd, and a Mac running both would otherwise show two
  items.

### 4. Tokens

- `DesignSystem/MusterTokens.swift` holds the colour roles of
  menu-bar-ui §7.1 as literal sRGB values in code, in light, dark, light
  with Increase Contrast and dark with Increase Contrast; `tone(_:)`
  (`Tone` → foreground and wash), `identity(_:)` (colour slot → identity
  role), `textPairs` (4.5:1) and `nonTextPairs` (3:1); and `MusterSpace`,
  `MusterRadius` and `MusterIcon`.
- A role's colour is dynamic: `NSAppearance.bestMatch` over the four
  appearances on macOS, `UITraitCollection` on iOS.
- No asset-catalog colour: `swift test` has no catalog, so tests and the
  app read the same values. The app's `AccentColor` stays the tint of
  system controls.
- `MusterPrimaryButtonStyle` came with the panel (S17-4), the first code
  that draws with tokens. The directory-scoped token lint (menu-bar-ui
  §7.6, `scripts/check-design-tokens.py`) is not built: it is open
  (§11, item 8).

### 5. Status glyphs

- Template PDFs are package resources,
  `.process("Resources/StatusGlyphs")` in `Package.swift`, loaded through
  `Bundle.module`. Not an asset catalog, because command-line SwiftPM does
  not compile `.xcassets`:
  - the mark: `MusterMark`'s three arms and core, 14 pt tall, centred on
    the 18 pt canvas, no tile and no colour;
  - the mode markers, top right: a 5 pt chevron for SENDING and a 6 pt
    pointer for RECEIVING;
  - the badges, 6 pt, bottom right: a hollow ring (1.5 pt) for WORKING, a
    dot for NEEDS_YOU and a triangle for PROBLEM;
  - one knock-out per marker and badge: its shape grown by 1 pt.
- `src/native/apple/MusterApp/scripts/generate-status-glyphs.py` writes
  them from `MusterMark`'s geometry as small uncompressed PDFs, so a rerun
  gives the same bytes and a change reads as a diff. A hand-hinted file
  can replace any of them later (device test T8) without touching code.
- `StatusGlyphs.image(mode:badge:)` composites the mark, then for the
  marker and the badge its knock-out (`.destinationOut`) and its shape. It
  caches the 12 images, each `isTemplate`, so the menu bar tints them.
- No animation: WORKING is a static ring (ADR 0411).

### 6. The status item

- `StatusItemState.resolve(started:gate:startError:menuBar:)` is pure. In
  the order `MusterRootView` uses:

  | State | Glyph | Dimmed | Tooltip and accessibility label | Left click |
  |---|---|---|---|---|
  | Needs setup (`gate`) | IDLE + PROBLEM | yes | "Muster's service needs setup" | raises the main window (it hosts the gate) |
  | Could not start (`startError`) | IDLE + PROBLEM | yes | "Muster could not start" | raises the main window (it hosts Try again) |
  | Starting (no core, or no `MenuBarView` yet) | IDLE | yes | "Muster is starting" | the minimal panel (S17-4); until then, raises the main window |
  | `MenuBarView` | `mode` × `badge` | while `service` is not READY | `icon_label` | the panel (S17-4); until then, raises the main window |

- `StatusItemController` owns the `NSStatusItem` (with an autosave name)
  and installs the glyph, `toolTip`, accessibility label and
  `appearsDisabled`. It follows `started`, `gate`, `startError` and
  `menu_bar` with duplicates removed, so a chat push does not touch the
  item.
- **Reporting.** Once the core exists it sends `MenuPanel{open: false,
  status_item_shown: true}`: app-core keeps its ambient session feed only
  while the item is shown (ADR 0435), and stores both fields from every
  `MenuPanel`, so `reportPanel(open:)` always carries the shown flag.
- **Right-click menu** (`StatusMenu.items`, pure; ⌃-click too):
  - Open Muster;
  - Settings… (enabled once the core started);
  - Rust's `DeskView.switch_action` label (Pause Sharing or Resume
    Sharing), only while `desk.supported` and the action is present
    without a `confirm` (an action that asks first stays in the panel,
    which confirms inline), enabled as Rust says, with `disabled_reason`
    as its tooltip; it sends
    `MenuAction{row_key: desk.key, action_id: id}`, and its presentation
    applies;
  - Quit Muster (`NSApp.terminate`), which always leaves musterd and
    sharing running. The menu has no ⌥ "Pause Sharing and Quit" item yet:
    it is open (§11, item 8). Until it lands, only the panel footer's
    Quit, and ⌥⌘Q while the panel is open, pause sharing first (§8).
- AppKit text uses `String(localized:)`, so the String Catalog and
  check-i18n see it (§9).

### 7. The panel (S17-4 to S17-6)

- **Window.** `MenuPanelWindow`, an `NSPanel` with
  `[.nonactivatingPanel, .borderless, .fullSizeContentView]`,
  `canBecomeKey`, `level = .statusBar`, `hidesOnDeactivate = false`,
  `canHide = false` and
  `[.canJoinAllSpaces, .transient, .ignoresCycle, .fullScreenAuxiliary]`.
  It hosts `MenuPanelView` in an `NSHostingView` with `sizingOptions = []`,
  wrapped in `SessionLanguage`. The content reports its height, and the
  pure `PanelFrame` keeps the top edge 4 pt under the button, centres the
  panel on the button within 8 pt margins, ignores changes under 0.5 pt
  and clamps the height to `min(visible − 96, 720)`. An open panel
  follows its content's height the same way, shrinking or growing with
  its top edge kept.
- **Observation.** The views observe `MenuPanelModel`, which republishes
  `menu_bar`, `desk`, `monitors`, the pre-core state and the ⌥ flag with
  duplicates removed, never `MusterModel` itself.
- **Closing.** A second click on the item, Esc, a click outside (a global
  mouse-down monitor, removed on close), losing key focus to a window that
  is not its own, a Space change, hiding the app (⌘H), and any
  `RAISE_MAIN_WINDOW` action. Every route goes through the controller's
  close, so the monitors go and each open and close sends
  `MenuPanel{open}`; the panel cannot be hidden behind its back.
- **Sections**, in a fixed order: the header (`MusterMark`, "Muster",
  `summary`, Open); Needs attention (`attention`, `attention_more`);
  Sessions (`sessions`, `sessions_more`, `offline_hosts`,
  `sessions_empty`); Shared Macs (while `desk.supported`); Displays
  (while `monitors.supported`); Devices (`devices`, `devices_more`); the
  footer.
  While `service` is NEEDS_SETUP or UNREACHABLE, the `ATTENTION_SERVICE`
  row replaces the body. Rust orders, caps and counts every list; Swift
  filters nothing.
- **Actions.** `PanelActionButtons` styles a button only by `role`
  (PRIMARY: `MusterPrimaryButtonStyle`; SECONDARY: `.bordered`;
  DESTRUCTIVE: `.bordered` with `danger` text) and sends every
  `PanelAction` as `Intent.menu_action{row_key, action_id}`, with the `key`
  of the message that carries it. Fixed targets: a session row sends
  `MenuAction{key, "open"}` (the literal `app.proto` documents) and raises
  the window; a device row sends `selectDevice` and raises it; every "N
  more in Muster" row sends `Intent.open_agents{device_id: "*"}` and
  raises it (menu-bar-ui §4.1); the header's Open only raises it. The
  actions behind a row's "…" are an AppKit menu popped up from a
  focusable button, which VoiceOver reads as "More actions" with the
  row's title. Settings… and ⌘, wait for the core, like the right-click
  menu's Settings….
- **Confirmations are inline.** A `PanelAction` with `confirm` expands an
  inline confirmation in its row: Rust's `title` and `message`, then
  `cancel_label` and `confirm_label`. Opening it moves focus to Cancel,
  and closing it (Cancel, the confirm button, Esc) moves focus back to
  the row, or in Shared Macs to the control that opened it (below); Esc
  cancels the confirmation before it closes the panel. It
  draws the action as Rust sends it now, and closes when Rust drops the
  row, the action, its `confirm` or its `enabled`. The panel opens no sheet, alert
  or popover: a second window over a non-activating panel would take key
  focus or fall under the outside-click rule. Settings (ADR 0438) shows the
  same `Confirm` as a dialog.
  - The panel model owns the one open confirmation. Opening or closing the
    panel clears it, so a half-finished grant or Stop Sharing never
    reappears on the next open. Sections keep no confirmation state of
    their own: they draw the panel's confirmation slot under the element
    that offers the action.
  - When a confirmation opens, VoiceOver focus moves to its title
    (`@AccessibilityFocusState`) and the title is announced; keyboard focus
    moves to Cancel after one run-loop turn, since focus set on the first
    frame is often dropped on macOS. A VoiceOver user who presses Stop
    Sharing or Allow… hears that a confirmation opened.
- **Shared Macs** (title "Shared Macs" / "共享的 Mac", a static literal):
  - the slot: the panel draws `SharedMacsSection(view: DeskView, focus:,
    send: SharedMacsSend(panel:focus:))` between Sessions and Displays.
    `SharedMacsSend` has three members and no defaults, so a host cannot
    drop a confirmation or a presentation: `press(action, rowKey)` is the
    panel's own press (asks first on a `Confirm`, otherwise sends
    `menu_action` and applies the presentation, closing the panel on
    `RAISE_MAIN_WINDOW`); `desk(op)` sends a typed `DeskIntent`; and
    `confirmation(rowKey, actions)` is the panel's `InlineConfirmSlot`.
    The section's buttons are the panel's `PanelActionButton`s (laid out
    by `PanelActionRow`), so the panel has one button style.
    `SharedMacsSection.focusIDs` puts the section's controls in the
    panel's focus order: this Mac's switch, the map and each member row as
    `sharedMacs(key)`, Rust's buttons as `action(row_key, id)`, then an
    open confirmation's Cancel and confirm after the element it opened
    under. The switch is the initial focus when no session row takes it.
    A closing confirmation gives focus back to what opened it, chosen
    when it opens (`PanelLayout.returnFocus`, kept in `PanelPending`): a
    member's switch for the action the switch presses, the map for a
    tile's Stop Sharing (a tile is not a focus stop), otherwise the
    switch or member row that carries its key, otherwise the button
    itself (a permission's fix). The choice stands while it is still
    drawn, so the map gets focus back even when Rust drops the tile. A
    member's switch has its own focus id (`PanelFocusID.memberShare`, by
    the member's key), so focus stays on it while Rust swaps the action
    under it;
  - the header row reads "Shared Macs, This Mac" as one heading
    (title and scope, menu-bar-ui §11.1), with this Mac's switch at its
    trailing edge: `DeskView.enabled`, labelled by `switch_label`, sending
    `DeskIntent.set_enabled`, disabled with `switch_disabled_reason` while
    `!switch_editable`. While `loading`, the view makes no claim about
    `enabled` (ADR 0436 §2.4), so the header shows Rust's `loading_text`
    ("Checking sharing…") with a progress indicator and no switch.
    `switch_caption` and `concealed_note` are below it;
  - the status line (`status` in its `tone`), `detail` and `release_hint`;
    `status_fix`, `take_back`, `resume` and `empty_text` with
    `empty_action` as buttons; `notice` in `notice_tone`;
  - the `permissions` rows: `title`, `state_text`, `needed_for`,
    `holder_name`, `holder_path` with its `copy_path` fix (the
    `CopyText` effect), `instruction` and `fixes`; a GRANTED row keeps
    only its title and state. The glyph and the state text are in the
    row's `tone`, which Rust sets by `required`: a missing required
    permission is FAILED, one that needs a restart ATTENTION, and one that
    no enabled feature needs PLAIN, never a problem (menu-bar-ui §4.10;
    Swift derived this before ADR 0436 projected `tone`). No Screen
    Recording row: Settings › This device keeps it;
  - the 56 pt mini map from `layout` (`SharedMacsMiniMap`; Settings ›
    Shared Macs draws the same view 160 pt tall, ADR 0438 §5): tiles by
    `TileState` (ONLINE;
    PAUSED dashed; OFFLINE hatched), filled with `MusterTokens.tileFill`
    of `color_slot` (the fill the contrast tests check) and stroked in its
    identity colour, the pointer glyph on `pointer_here`, the `arrow`,
    inside a container read as "Arrangement of shared Macs". Each tile is
    an accessibility element named by `a11y_position`, valued by Rust's
    `a11y_value` (its Mac on the label tile, "Offline", "Not shared" or
    "Not sharing" for a hatched or dashed tile, and "Pointer is here"), so
    PAUSED and OFFLINE are spoken, not only drawn; its context menu is the tile's
    `actions` (Arrange…, Stop Sharing with {mac}…, confirmed inline under
    the map), and the enabled ones are its accessibility actions. A click,
    Return or Space on the focused map (it takes keyboard focus while
    Arrange… is enabled), and the container's default accessibility action
    send `layout.arrange`. A map with no room to scale into draws no tile;
  - `members[..panel_members]`: presence dot, name and `summary` in its
    tone, read as one element, "name, summary, presence" (menu-bar-ui
    §11.1), the presence in Rust's `presence_text`. Its `menu_actions`
    ("Stop Sharing with {mac}…", confirmed inline) are on right-click,
    and the enabled ones are its accessibility actions. At the row's
    trailing edge, a small switch bound to `share` and labelled
    `share_label`, its own accessibility element: flipping it either way
    (click, Return or Space) presses Rust's `share_action` through the
    panel's press. Turning a share on is Share with Rust's Confirm,
    opened inline under the row with focus on Cancel; turning it off is
    sent at once (ADR 0436 §5). The panel never sends `set_share`, so it
    still has no one-click grant, and it words no confirmation of its
    own. Before the gaps were closed the row had no switch and grants were
    edited only in Settings;
  - then `members_more`, which sends `manage` (Settings › Shared Macs);
  - no clipboard control and no per-right line anywhere.
- **Displays** (this Mac only, ADR 0436 §6): the group's rows with
  `title`, `state_text` and a slider that follows `apply` (CONTINUOUS rows
  preview no faster than `preview_interval_ms` through the pure
  `PreviewThrottle` and commit on release; ON_RELEASE rows send only on
  release; arrow keys and accessibility adjustments step 5 % and commit
  each step, from the last commit until Rust shows it, since app-core
  only forwards a `SetLevel` and musterd reports the target on a later
  push); the thumb stays at the last commit until Rust shows it as its
  target or level (within 1 %), the write fails, a block stops the
  slider or the level settles elsewhere, then shows `target_percent`
  while `has_target`, otherwise `applied_percent`; a small progress view
  while PENDING and a glyph in the row's tone while DEFERRED or FAILED;
  the row's PRIMARY action (Try Again) under its state line, and Return
  on the row presses it; a "…" menu with the row's other `actions`
  (Disconnect… confirmed inline); then `disconnected`, `notice`,
  `empty_text` and, while `loading`, Rust's `loading_text` ("Reading
  displays…") beside a progress view. VoiceOver's adjustable action is offered
  only while the slider moves, and each group's title is a heading. The
  share switch never gates them.
- **Attention rows** are generic: title, detail, scope label and actions.
  "Allow…" on a `DESK_INVITE` row is a Confirm with no checkboxes; the
  `ATTENTION_CLIPBOARD_NOTICE` row's Dismiss is a plain action. The
  sharing rows arrive in `MenuBarView.attention` and show in Needs
  attention only; the Shared Macs section does not repeat them. The
  panel's one attention row draws every kind, with a glyph by
  `AttentionKind`; there is no sharing-specific attention row.
- **Footer.** Settings… (⌘,), Quit Muster (⌘Q) and `quit_caption` while
  `quit_keeps_sharing`. ⌥, tracked by a local `flagsChanged` monitor while
  the panel is open, turns Quit into `pause_and_quit_label`.
- **Keyboard.** Every row, every enabled button drawn in a row, each "…"
  menu and an open confirmation's Cancel and confirm buttons are
  focusable with Full Keyboard Access on or off, in
  `PanelLayout.focusOrder`: top to bottom, each row followed by its
  buttons and its "…" menu, then the confirmation it carries; a collapsed
  group's rows and disabled buttons are left out. Tab and ↑/↓ follow it.
  Return presses a row's enabled PRIMARY action and nothing on a row
  without one (a clipboard notice's lone Dismiss is never pressed by
  accident); Return and Space press a focused button. When Rust sends
  `FIRST_ATTENTION`, focus starts on the first attention row's PRIMARY
  action, or on the row when it has none.
- **Accessibility.** `TurnProgress.parts` gives a WORKING row's spoken
  label its tokens and clock, since `TurnProgressLabel` is hidden from
  VoiceOver. Every label Swift speaks from several of Rust's fields joins
  them with `PanelSpeech.join` (§9). `focus` and `announce` apply once
  per id.

### 8. Pause Sharing and Quit

- `PauseAndQuit` sends `DeskIntent.pause_for_quit(id)` with a fresh id and
  terminates when `DeskView.paused_for_quit` echoes that id, which app-core
  sets only after musterd answers the `set_enabled(false)` it sends. With
  no echo after 2 s it logs a warning and terminates.
- A refused write gives no echo and shows the `notice`; the 2 s bound
  still quits, as the person asked.
- Waiting for any push with `desk.enabled` false could take an unrelated
  push as the answer, or quit before the write lands.

### 9. Text

- Static titles and AppKit strings are Swift literals in
  `Apps/Shared/Localizable.xcstrings`, each with en and zh-Hans in the
  commit that adds it. Chinese keeps computer terms (agent, daemon,
  terminal, token, prompt) in English and uses 键盘和鼠标, 显示器,
  共享的 Mac and 收回控制.
- This ADR's keys include: "Muster is starting" / "Muster 正在启动",
  "Muster's service needs setup" / "Muster 的服务需要设置", "Open Muster" /
  "打开 Muster", "Quit Muster" / "退出 Muster", "Shared Macs" /
  "共享的 Mac" and "Displays" / "显示器". Existing keys are reused:
  "Muster could not start", "Settings…", "Muster" (not translated).
- Spoken labels Swift puts together from several of Rust's fields
  (headings with their scope, rows, a member's name, summary and
  presence, a display's percent and state) join them with
  `PanelSpeech.join`, through the String Catalog's "%@, %@" / "%@，%@",
  the punctuation of Rust's `desk.a11y_join` (ADR 0436 §2.7), never a
  literal ", ".
- Text from Rust view fields is already localized and is never translated
  again in Swift. The words the first panel drew as literals, "Online",
  "Reconnecting", "Offline", "Pointer is here", "%@, pointer is here" and
  "Reading displays…", now come from Rust (`presence_text`, `a11y_value`,
  `loading_text`) and were removed from the String Catalog.
- `scripts/check-i18n.py` also treats `NSMenuItem(title:` and
  `.toolTip =` as localizable calls, so AppKit text cannot slip past it.
  Swift literals in zh-Hans are checked on devices: `swift test` has no
  String Catalog.

### 10. Not part of this ADR

- S10: the Remote viewer's capture report and lock together.
- S13: the outcome strip, Dim all and Restore (panel and right-click),
  `MENU_FOCUS_RESTORE`, remote display groups.
- S18 (ADR 0438): the Settings pages. The panel's
  `RAISE_MAIN_WINDOW` actions (Fix…, Manage…, Arrange…, Allow Over
  Relay…) already land on Settings through Rust's `OpenSettings`.
- S19 (ADR 0439): opening the app at login.

### 11. Slices

1. S17-0: this ADR.
2. S17-1: `MusterTokens`, the glyph PDFs and their generator,
   `StatusGlyphs`, and the check-i18n extension, with tests.
3. S17-2: the delegate, `MusterModel.startOnce()`, `WindowGroup(id:
   "main")`, `WindowPresenter` with `WindowOpenerBridge`, Settings…
   through it, and the regenerated Xcode project, with tests.
4. S17-3: `StatusItemState`, `StatusMenu` and `StatusItemController`,
   and its wiring in the delegate, with tests.
5. S17-4: the panel with S15 data (window, frame, model, header,
   attention, service card, sessions, devices, footer, inline confirm,
   the minimal pre-core panel, focus and announcements, the
   `ChatTurnProgress` overload), `MusterPrimaryButtonStyle`, Pause Sharing
   and Quit (§8) with the footer, and the empty Shared Macs slot.
6. S17-5: Shared Macs (switch, status, permissions, mini map, members)
   and the sharing attention rows, through the slot's hooks.
7. S17-6: Displays and the display attention rows.
8. Open, after S17-6 and not in S18: the token lint; the Settings ›
   General rows "Show Muster in the menu bar" (`menuBarShown`, driving
   `isVisible` and `status_item_shown`) and the Keep Awake mirror (ADR
   0084); and the right-click menu's ⌥ item.

## Alternatives

- **`MenuBarExtra(.window)`.** No open or close callback, unreliable
  resizing, no right-click menu and no programmatic open (menu-bar-ui
  §2.1).
- **The controllers in `Apps/macOS`.** They could not be tested, and each
  new file there needs a project regeneration.
- **Glyphs drawn in code from `MusterMark`'s paths.** One geometry, but
  the art could not be hand-hinted for 1× without code changes; the
  generator keeps the PDFs tied to the mark instead.
- **A sheet or alert on the panel for confirmations.** A second window
  over a non-activating panel; whether it keeps key focus without
  activating the app is unproven (T5), and its clicks meet the
  outside-click rule.
- **Quit after any push with `desk.enabled` false, or after 1 s.** It can
  quit before the write lands or read an unrelated push as the answer.
- **Asset-catalog colours.** `swift test` has no catalog, so contrast
  tests would read defaults.
- **Keep the start in the window's `.task`.** No window, no core; and a
  new window after a gate would clear the gate.
- **MusterDev hosts the item too.** Two items on a Mac that runs both, for
  a development window that never needs one.

## Consequences

- The status item exists whether or not a window is open, and closing the
  main window no longer leaves the app without a core.
- A gate or a failed start is visible in the menu bar and one click away
  from the window that resolves it.
- File › New Window is gone; Settings… with every window closed opens the
  window.
- The panel draws only Rust's fields and branches only on enums,
  `presentation`, `enabled` and presence; a new action or row in Rust
  needs no Swift change.
- The token values are duplicated from menu-bar-ui §7.1 into code; the
  table and the code must change together.
- AppKit menus and tooltips switch language at the next launch, as other
  `String(localized:)` text does.
- Platform scope (owner, 2026-12-11): the status item and the panel's
  Shared Macs and Displays sections are macOS only. iOS, Android and
  HarmonyOS have no Universal Control and get no desk or displays UI;
  `MusterUI` only has to keep compiling for iOS. Windows and Linux desk
  support is future work and is not built yet.

## Verification

Results are recorded here as each slice lands.

- S17-0: `scripts/check-adr.sh origin/main` and `python3
  scripts/check-public-content.py`.
- S17-1: `swift test` (`MusterTokensTests`: every text pair at 4.5:1 and
  every non-text pair at 3:1 in all four appearances, text on every tile
  fill, the AppKit colour following the drawing appearance;
  `StatusGlyphsTests`: every PDF in the bundle at 18 × 18 pt, the 12
  images template at 1× and 2×, every pair at least 6 pixels apart at 1×,
  the knock-outs, the corners, and unknown values drawing the plain mark),
  `python3 scripts/check-i18n.py` with bare `NSMenuItem(title:)` and
  `.toolTip =` literals flagged, and a rerun of the generator giving the
  same bytes.
- S17-2: `swift test` (`DesktopStartupTests`: a second `startOnce` after a
  gate or a failed start checks nothing and keeps the gate or the error,
  and `retry()` still checks again; `WindowPresenterTests`: the main
  window is raised shown or minimized and never a closed window, a panel,
  a sheet or another scene's window, a window is opened only when none
  exists, Settings before the core still shows the window, and only
  `RAISE_MAIN_WINDOW` raises it), the regenerated Xcode project, and the
  unsigned MusterMac build.
- S17-3: `swift test` (`StatusItemTests`: the three pre-core states in
  the main window's order, the gate winning over a failed start, Rust's
  mode, badge and label after, dimming while the service is not ready,
  the glyph, tooltip and accessibility label drawn on a button, the item
  following the model into the gate with no repeated state, and the
  right-click menu before the core and with Rust's switch action, held,
  enabled or asking first), check-i18n with the new String Catalog keys, and the
  unsigned MusterMac build.
- S17-4: `swift test` (`PanelFrameTests`: the top edge 4 pt under the
  button and kept on resize, sub-point changes ignored, 8 pt clamps and
  the `min(visible − 96, 720)` cap; `MenuPanelLayoutTests`: the fixed
  section order, sections by presence and `supported`, the starting body
  before the core and while the service starts, the service card in place
  of the body, the focus order (also VoiceOver's) top to bottom, the
  initial focus, ↑ and ↓ stopping at the ends, ⌘O, ⌘, ⌘Q and ⌥⌘Q;
  `MenuPanelModelTests`: actions sent as `menu_action` with their row key,
  `RAISE_MAIN_WINDOW` closing the panel and raising the window after the
  send, disabled actions sending nothing, the inline confirmation sending
  only on Confirm and cancelled by Esc first, Rust's confirm text with no
  "Don't ask again", a confirmation following Rust's rows, session,
  device, Open and Settings… targets, equal views not republished, focus
  once per `focus_id` and announcements once per `announce_id`;
  `PauseAndQuitTests`: plain Quit pausing nothing, ⌥ showing Rust's label
  only while offered, one nonce per quit, termination on its own echo and
  not on another id or a push with sharing off, and after 2 s with a
  warning, the real bound included; `MenuPanelSpeechTests`: a WORKING
  row's spoken tokens and clock through the `ChatTurnProgress` overload,
  none on a NEEDS_* row, headings and rows, and button styles by role
  only, every pair at 4.5:1; `MenuPanelControllerTests`, in a WindowServer
  session: the non-activating panel's style, level and placement, its
  height from the content, MenuPanel{open} on show and close, Esc and
  `RAISE_MAIN_WINDOW` closing it, and the key equivalents),
  `python3 scripts/check-i18n.py` with the new String Catalog keys and
  `python3 scripts/check-public-content.py`. Pause Sharing and Quit (§8)
  landed here with the footer rather than in S17-5. The Shared Macs
  section is a slot (`SharedMacsSection(view:focus:send:)`, drawing
  nothing and left out of the body) for S17-5. The token lint, the
  Settings › General rows (Show Muster in the menu bar and the Keep Awake
  mirror) and the right-click menu's ⌥ item remain open (§11, item 8).
- S17-5, the Shared Macs section (`SharedMacsSection`,
  `SharedMacsMiniMap`, `SharedMacsSend`), after review: `swift test`
  with the prebuilt FFI library (`SharedMacsSectionTests`: the elements
  and the reading order, the heading with its scope, each member's
  presence and the mini map's sentences included, while loading (the
  switch's label and no Off value) and sharing, `panel_members` then
  More, the switch sending `set_enabled`, every button, the right-click
  Stop Sharing included, going through the panel's press with its
  carrier's key, the confirmation slots under the element that offers
  the action, a member row never sending `set_share`, disabled menu
  actions left out of the accessibility actions, the permission tone
  following `required`; `SharedMacsMiniMapTests`: the desk fitted into
  56 pt with its aspect, no tile and no arrow without room, tiny tiles
  staying finite, tile styles, the fill drawn equal to
  `MusterTokens.tileFill` in light and dark, the arrow both ways and
  absent, the tile sentences and pointer value, activating the map
  sending Arrange… and doing nothing while it is disabled or missing, the
  tile menu sending with the tile key; both suites laying out without
  sending), `python3 scripts/check-i18n.py` with the new String Catalog
  keys, `python3 scripts/check-public-content.py` and
  `scripts/check-adr.sh origin/main`.
- Device checks for S17-5, since SwiftUI builds no accessibility tree
  under `swift test`: with VoiceOver, the heading reads "Shared Macs, This
  Mac", a member row reads its presence, the map's default action opens
  Arrange…, and an inline confirmation moves VoiceOver to its title; with
  Full Keyboard Access, Return on the focused map opens Arrange…, and
  closing the panel with a confirmation open leaves none on the next open.
- S17-6: `swift test` (`PreviewThrottleTests`: the newest value held
  until the interval passes; `BrightnessControlTests`: CONTINUOUS
  previews at least `preview_interval_ms` apart and one commit on
  release, ON_RELEASE sending only the commit, ±5 % steps committed from
  the thumb and stopping at the ends, blocked and level-less rows sending
  nothing, the thumb on the target while pending and on the verified
  level after a failure, and the trailing text, state line, pending glyph
  and spoken value per write state and block; `MonitorsPanelModelTests`:
  Disconnect… confirmed inline and kept across a displays push, dropped
  when the display goes, Reconnect and Forget sent with the disconnected
  key, levels sent as `MonitorsIntent.set_level`, and the last display's
  disabled Disconnect… sending nothing), check-i18n and
  check-public-content. A row's PRIMARY action (Try Again) sits under its
  state line; the others are behind "…". The panel draws no Dim all or
  Restore (S13).
- Review findings on S17-4 and S17-6 (shell): `swift test`, the whole
  package with the prebuilt FFI library (252 tests; in addition to the above,
  `MenuPanelLayoutTests`: buttons, "…" menus and an open confirmation's
  Cancel and confirm in the focus order after their row, disabled
  buttons and collapsed groups left out, the carrier of a confirmation,
  initial focus on the first attention row's PRIMARY action or on a row
  without one, and the empty Shared Macs slot left out;
  `MenuPanelModelTests`: focus to Cancel when a confirmation opens and
  back to its row when it closes, a confirmation following Rust's text
  and closing when Rust disables its action, "N more" rows sending
  `open_agents("*")` before raising the window while Open only raises
  it, and Settings… and ⌘, doing nothing before the core;
  `MenuPanelSpeechTests`: Return pressing only an enabled PRIMARY action,
  and the "…" menu's labels, disabled items with their reason and an
  item pressing its own action; `MenuPanelControllerTests`, in a
  WindowServer session: an open panel shrinking and growing to its
  content within 1 pt with its top edge kept, and hiding the app closing
  the panel with MenuPanel{open: false}; `BrightnessControlTests`: three
  steps without a push climbing from the last commit, the thumb staying
  at a release until Rust shows it and returning on a failure or a level
  settled elsewhere, and the deferred and failed glyphs;
  `MonitorsPanelModelTests`: the Displays section's elements being
  Rust's lists and text with no Dim all or Restore, and its focusable
  controls being rows, "…" menus and Rust's actions only),
  `python3 scripts/check-i18n.py`, `python3
  scripts/check-public-content.py` and `scripts/check-adr.sh
  origin/main`. VoiceOver and Full Keyboard Access on and off stay with
  device test T5.
- The shared work merged into the shell, and the Shared Macs section
  plugged into the panel: `swift test`, the whole package with the
  prebuilt FFI library and no cargo (281 tests, none failing; in addition
  to the above, `MenuPanelLayoutTests`: Shared Macs between Sessions and
  Displays; `SharedMacsSectionTests`: the section's controls in the
  panel's focus order (this Mac's switch, the missing permission's
  fixes, the map, the member rows, then Manage…), what cannot take focus
  left out (disabled buttons, a switch that cannot change, a map whose
  Arrange… is disabled, and everything while loading), an open
  confirmation's Cancel and confirm after the member row or the map it
  opened under, the switch as the initial focus when no session row
  takes it, the section hidden while `supported` is false; through the
  panel model, Stop Sharing asking first, kept across a desk push, sent
  as `menu_action` with the member's key only on Confirm, focus going
  back to the member row, and the confirmation closing when Rust drops
  the action, the switch sending `set_enabled`, and Manage… closing the
  panel and raising the window; and the whole panel laying out with the
  section and an open confirmation, taller than without the section,
  sending nothing), `python3 scripts/check-i18n.py` (the String Catalog
  is the JSON union of both branches' keys, in the file's order),
  `python3 scripts/check-public-content.py` and `scripts/check-adr.sh
  origin/main`.
- Not run for the merge and the wiring: `xcodebuild` and
  `generate-project.sh`. The full Xcode build of MusterMac is still
  pending and runs once at integration; nothing under `Apps/` changed
  apart from the String Catalog.
- Merged into the desk branch with ADR 0436's S16 and ADR 0438's
  Settings pages (each with `git merge --no-ff`; the String Catalog as
  the JSON union of all three, in the file's order and format;
  `gen-protos.sh` rerun with no diff), then joined: `cargo build -p
  muster-ffi` (debug, under the build lock after cleaning the workspace
  crates), `swift build` and the full `swift test` with that library
  (389 tests, 0 failures; new here:
  `WindowPresenterTests.testSettingsPresentActionIsThePresenters` and
  `SharedMacsMiniMapTests.testMapLaysOutAtTheSettingsHeight`), `python3
  scripts/check-i18n.py`, `python3 scripts/check-public-content.py` and
  `scripts/check-adr.sh origin/main`. Under `Apps/`, besides the String
  Catalog, only one line of `MusterMacApp.swift` changed (it hands the
  presenter to the main window's views); no file was added or removed,
  so the project needs no regeneration. `xcodebuild` has not run on the
  joined branch yet.
- The first full Xcode build of the joined desk branch, after `main` at
  `957ea9f6` was merged in:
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
  here: each panel member row has a switch that presses `share_action`
  (Share confirmed inline, focus on Cancel; turning off sent at once; its
  own focus id, `memberShare`); member presence, tile values, permission
  tone and both loading lines are Rust's; the String Catalog lost
  "Online", "Reconnecting", "Offline", "Pointer is here", "%@, pointer is
  here" and "Reading displays…". Checks: `swift build` and the full
  `swift test` with that branch's `libmuster_ffi.a` (389 tests, 0
  failures), covering the member switch's confirmation slot, focus order
  and spoken order, Share asking and sending through the panel model only
  on Confirm, turning off sent at once, the loading header reading
  "Checking sharing…", and tiles valued by `a11y_value`; `python3
  scripts/check-i18n.py`. `xcodebuild` was not run, and nothing under
  `Apps/` changed apart from the String Catalog.
- The Xcode build after the gaps branch (`5512401f`) was merged into
  the joined desk branch: `scripts/generate-project.sh` (XcodeGen
  2.49.0) again left `project.pbxproj` and the MusterMac scheme as
  committed, since the gaps added no file under `Apps/`; it only added
  XcodeGen 2.49's `buildArchitectures` attribute to three other schemes,
  which was left out as before. With the derived data's `Build` folder
  removed first, `xcodebuild -scheme MusterMac -configuration Debug
  CODE_SIGNING_ALLOWED=NO`, under the build lock, linked against the
  merged branch's debug `libmuster_ffi.a` (`OTHER_LDFLAGS`) and with
  `MUSTER_CARGO_TARGET_DIR` set to an empty folder so that no release
  musterd could be bundled: all 402 Swift compile steps (MusterCore,
  MusterUI, the app target and its packages), the String Catalogs and
  the links of `Muster.debug.dylib` and the `Muster` executable
  succeeded, with no Swift warning and no `error:` line. The build then
  stopped, as expected, at "Bundle musterd and muster", so "Embed
  source-built desktop engines" did not run. The iOS compile check,
  `xcodebuild -scheme MusterUI -destination 'generic/platform=iOS
  Simulator' CODE_SIGNING_ALLOWED=NO`, succeeded with no Swift warning
  (MusterCore and MusterUI for arm64 and x86_64). `swift build` and the
  full `swift test` with the same library: 389 tests, 0 failures. The
  member share switch, Rust's presence, value and loading text and the
  String Catalog without the removed literals therefore build in the app
  target too, not only in the package.
- Final review findings on the desk branch (`db2f5074`), 2026-12-12:
  - focus after a confirmation in Shared Macs: `PanelLayout.returnFocus`
    picks, when the confirmation opens, where focus goes back (the
    member's switch for the action it presses, the map for a tile's,
    otherwise the carrier of the key, otherwise the button itself), and
    `PanelPending.returnFocus` keeps it while it is still drawn. A tile's
    Stop Sharing used to give focus to nothing, since tiles are not
    focus stops, and a member's Share gave it to the row instead of the
    switch;
  - spoken labels the panel puts together (`PanelSpeech`, the Shared
    Macs heading, member and permission labels, a display's spoken
    value) join their parts through `PanelSpeech.join` and the String
    Catalog's "%@, %@" / "%@，%@" instead of a literal ", " (§9);
    `TurnProgress.parts` replaces the `separator:` parameter of
    `TurnProgress.title`;
  - §3 no longer calls the built panel files "later"; §4 and §6 say the
    token lint and the right-click menu's ⌥ item are open, as §11 item 8
    does, and the Status line and README row name item 8. Right-clicking
    Quit Muster always leaves sharing running; only the panel footer's
    ⌥ Quit (and ⌥⌘Q in the panel) pauses first.

  Checks: `cargo build -p muster-ffi` under the build lock, then `swift
  build` and the full `swift test` with that library (390 tests, 0
  failures; new:
  `SharedMacsSectionTests.testClosingConfirmationGivesFocusBackToWhatOpenedIt`,
  which covers Cancel, Esc and Confirm on a tile's Stop Sharing going
  back to the map, a member's Share going back to its switch, the row's
  own Stop Sharing going back to the row, and the map still getting
  focus when Rust drops the tile;
  `MenuPanelModelTests.testInlineConfirmSendsOnlyWhenConfirmed` now also
  checks the chosen return target). The String Catalog gained
  "%@, %@", so the Xcode build ran under the build lock: `xcodebuild
  -scheme MusterMac -configuration Debug CODE_SIGNING_ALLOWED=NO`,
  linked against the debug `libmuster_ffi.a` and with
  `MUSTER_CARGO_TARGET_DIR` set to an empty folder, recompiled the 35
  changed Swift steps incrementally (the derived data's `Build` folder
  was kept this time), compiled the String Catalogs and linked
  `Muster.debug.dylib` and the `Muster` executable with no Swift warning
  and no `error:` line, then stopped, as expected, at "Bundle musterd
  and muster" (no release musterd); the iOS compile check of MusterUI
  for 'generic/platform=iOS Simulator' succeeded with no Swift warning.
  No file under `Apps/` was added or removed, so the project needs no
  regeneration. `python3 scripts/check-i18n.py`, `python3
  scripts/check-public-content.py` and `scripts/check-adr.sh
  origin/main` passed. Still unverified: the on-screen focus move back
  to the map or the switch (a device check, T5).
- Platform scope: the status item, the panel, Shared Macs and Displays
  are macOS only. iOS, Android and HarmonyOS get no desk or displays UI,
  and their builds are a compile check only (shared protos), not feature
  acceptance. Windows and Linux desk support is future work and is not
  built yet.
- Pending for the coordinator: the Linux Swift job (a compile check
  only), the Xcode build with the release musterd and its helpers
  bundled (the post-build phases), the MusteriOS app linked against the
  iOS `libmuster_ffi.a` (a compile check only), signed builds, and device
  acceptance
  U2-U4 and T5-T8 (desk-plan S17), including Allow on Mac-B with one
  confirmation and no checkboxes, the S17-5 VoiceOver and Full Keyboard
  Access checks above inside the panel, a member's switch turned on in
  the panel asking once and turned off at once, and Swift literals in
  zh-Hans.
