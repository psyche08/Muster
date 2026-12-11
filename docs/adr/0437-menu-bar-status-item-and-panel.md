# ADR 0437: Draw the menu bar status item and panel in Swift

- Date: 2026-12-11
- Status: Proposed; S17-0 to S17-3 built (start-up, windows, tokens,
  glyphs and the status item), the panel (S17-4 to S17-6), coordinator
  checks and device acceptance pending
- Related:
  - [ADR 0421](0421-desk-displays-and-menu-bar-design.md) (desk and
    displays design, slice S17 of its plan);
    [desk-plan](../architecture/desk-plan.md) S17;
    [menu-bar-ui](../architecture/menu-bar-ui.md) §2-§4, §7, §8 and §11.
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

### 3. Where the code lives

- `Sources/MusterUI/MenuBar/`, under `#if os(macOS)`, so Linux and iOS
  builds stay clean and `swift test` covers it:
  - `StatusGlyphs`, `StatusItemState` and `StatusMenu` (pure), and
    `StatusItemController`;
  - `WindowPresenter` (which also sends an action, then presents it) and
    `WindowOpenerBridge`;
  - later: `PanelFrame`, `MenuPanelWindow`, `MenuPanelController`,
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
- `MusterPrimaryButtonStyle` and the directory-scoped token lint
  (menu-bar-ui §7.6) come with the panel (S17-4), the first code that
  draws with tokens.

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
  - Quit Muster (`NSApp.terminate`), which leaves musterd and sharing
    running; holding ⌥ shows "Pause Sharing and Quit"
    (`pause_and_quit_label`, §8) while that label is not empty. The ⌥
    item comes with §8 in S17-5.
- AppKit text uses `String(localized:)`, so the String Catalog and
  check-i18n see it (§9).

### 7. The panel (S17-4 to S17-6)

- **Window.** `MenuPanelWindow`, an `NSPanel` with
  `[.nonactivatingPanel, .borderless, .fullSizeContentView]`,
  `canBecomeKey`, `level = .statusBar`, `hidesOnDeactivate = false` and
  `[.canJoinAllSpaces, .transient, .ignoresCycle, .fullScreenAuxiliary]`.
  It hosts `MenuPanelView` in an `NSHostingView` with `sizingOptions = []`,
  wrapped in `SessionLanguage`. The content reports its height, and the
  pure `PanelFrame` keeps the top edge 4 pt under the button, centres the
  panel on the button within 8 pt margins, ignores changes under 0.5 pt
  and clamps the height to `min(visible − 96, 720)`.
- **Observation.** The views observe `MenuPanelModel`, which republishes
  `menu_bar`, `desk`, `monitors`, the pre-core state and the ⌥ flag with
  duplicates removed, never `MusterModel` itself.
- **Closing.** A second click on the item, Esc, a click outside (a global
  mouse-down monitor, removed on close), losing key focus to a window that
  is not its own, a Space change, and any `RAISE_MAIN_WINDOW` action. Each
  open and close sends `MenuPanel{open}`.
- **Sections**, in a fixed order: the header (`MusterMark`, "Muster",
  `summary`, Open); Needs attention (`attention`, `attention_more`);
  Sessions (`sessions`, `sessions_more`, `offline_hosts`,
  `sessions_empty`); Shared Macs (while `desk.supported`); Displays (while
  `monitors.supported`); Devices (`devices`, `devices_more`); the footer.
  While `service` is NEEDS_SETUP or UNREACHABLE, the `ATTENTION_SERVICE`
  row replaces the body. Rust orders, caps and counts every list; Swift
  filters nothing.
- **Actions.** `PanelActionButtons` styles a button only by `role`
  (PRIMARY: `MusterPrimaryButtonStyle`; SECONDARY: `.bordered`;
  DESTRUCTIVE: `.bordered` with `danger` text) and sends every
  `PanelAction` as `Intent.menu_action{row_key, action_id}`, with the `key`
  of the message that carries it. Fixed targets: a session row sends
  `MenuAction{key, "open"}` (the literal `app.proto` documents) and raises
  the window; a device row sends `selectDevice` and raises it; the
  header's Open only raises it.
- **Confirmations are inline.** A `PanelAction` with `confirm` expands an
  inline confirmation in its row: Rust's `title` and `message`, then
  `cancel_label` and `confirm_label`, with focus on Cancel; Esc cancels the
  confirmation before it closes the panel. The panel opens no sheet, alert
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
  - the slot: the panel draws `SharedMacsSection(view: DeskView, send:
    SharedMacsSend)`. `SharedMacsSend` has three members and no defaults,
    so a host cannot drop a confirmation or a presentation: `press(action,
    rowKey)` is the panel's own press (asks first on a `Confirm`, otherwise
    sends `menu_action` and applies the presentation, closing the panel on
    `RAISE_MAIN_WINDOW`); `desk(op)` sends a typed `DeskIntent`; and
    `confirmation(rowKey, actions)` is the panel's inline confirmation
    slot. `SharedMacsSection.takesFocus` is true: the switch is the panel's
    `sharedMacs` focus target. When the section joins the panel shell, its
    `SharedMacsButton` gives way to `PanelActionButtons`, so the panel has
    one button style;
  - the header row reads "Shared Macs, This Mac" as one heading
    (title and scope, menu-bar-ui §11.1), with this Mac's switch at its
    trailing edge: `DeskView.enabled`, labelled by `switch_label`, sending
    `DeskIntent.set_enabled`, disabled with `switch_disabled_reason` while
    `!switch_editable`. While `loading`, the view makes no claim about
    `enabled` (ADR 0436 §2.4), so the header shows `switch_label` with a
    progress indicator and no switch. `switch_caption` and
    `concealed_note` are below it;
  - the status line (`status` in its `tone`), `detail` and `release_hint`;
    `status_fix`, `take_back`, `resume` and `empty_text` with
    `empty_action` as buttons; `notice` in `notice_tone`;
  - the `permissions` rows: `title`, `state_text`, `needed_for`,
    `holder_name`, `holder_path` with its `copy_path` fix (the
    `CopyText` effect), `instruction` and `fixes`; a GRANTED row keeps
    only its title and state. `PermissionRow` has no tone, so the glyph
    follows `required`: a missing required permission is FAILED, one that
    needs a restart ATTENTION, and one that no enabled feature needs PLAIN,
    never a problem (menu-bar-ui §4.10). No Screen Recording row: Settings ›
    This device keeps it;
  - the 56 pt mini map from `layout`: tiles by `TileState` (ONLINE;
    PAUSED dashed; OFFLINE hatched), filled with `MusterTokens.tileFill`
    of `color_slot` (the fill the contrast tests check) and stroked in its
    identity colour, the pointer glyph on `pointer_here`, the `arrow`,
    inside a container read as "Arrangement of shared Macs". Each tile is
    an accessibility element named by `a11y_position`, with "Pointer is
    here" as its value on `pointer_here`; its context menu is the tile's
    `actions` (Arrange…, Stop Sharing with {mac}…, confirmed inline under
    the map), and the enabled ones are its accessibility actions. A click,
    Return or Space on the focused map (it takes keyboard focus while
    Arrange… is enabled), and the container's default accessibility action
    send `layout.arrange`. A map with no room to scale into draws no tile;
  - `members[..panel_members]`: presence dot, name and `summary` in its
    tone, read as one element, "name, summary, presence" (menu-bar-ui
    §11.1). `DeskMemberRow` carries the presence enum only, so the words
    "Online", "Reconnecting" and "Offline" are catalog literals. Its
    `menu_actions` ("Stop Sharing with {mac}…", confirmed inline) are on
    right-click, and the enabled ones are its accessibility actions. A
    member row has no switch: grants are edited only in Settings › Shared
    Macs (ADR 0436 §2.7, menu-bar-ui §4.4), so the panel has no one-click
    grant and words no confirmation of its own;
  - then `members_more`, which sends `manage` (Settings › Shared Macs);
  - no clipboard control and no per-right line anywhere.
- **Displays** (this Mac only, ADR 0436 §6): the group's rows with
  `title`, `state_text` and a slider that follows `apply` (CONTINUOUS rows
  preview no faster than `preview_interval_ms` through the pure
  `PreviewThrottle` and commit on release; ON_RELEASE rows send only on
  release; arrow keys and accessibility adjustments step 5 % and commit
  each step); the thumb shows `target_percent` while `has_target`,
  otherwise `applied_percent`; a "…" menu with the row's `actions`
  (Disconnect… confirmed inline); then `disconnected`, `notice`,
  `empty_text` and `loading`. The share switch never gates them.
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
- **Accessibility.** A `ChatTurnProgress` overload of `TurnProgress.title`
  gives a WORKING row its spoken phrase, since `TurnProgressLabel` is
  hidden from VoiceOver. `focus` and `announce` apply once per id.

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
- Text from Rust view fields is already localized and is never translated
  again in Swift.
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
   `ChatTurnProgress` overload), `MusterPrimaryButtonStyle`, the token
   lint, and the Settings › General rows: "Show Muster in the menu bar"
   (`menuBarShown`, driving `isVisible` and `status_item_shown`) and the
   Keep Awake mirror (ADR 0084).
6. S17-5: Shared Macs (switch, status, permissions, mini map, members),
   the sharing attention rows, and Pause Sharing and Quit (§8).
7. S17-6: Displays and the display attention rows.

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
- Pending for the coordinator: the Linux Swift job, signed builds, and
  device acceptance U2-U4 and T5-T8 (desk-plan S17), including Allow on
  Mac-B with one confirmation and no checkboxes, and Swift literals in
  zh-Hans.
