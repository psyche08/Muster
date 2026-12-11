# Muster Menu Bar, Keyboard-and-Mouse Sharing and Displays: UI Design

> **Clean-room slices S2–S4: do not read on.** Their authors and reviewers work only from their brief and the sources input-spec R3 allows; this document derives from material R3 forbids them.

Part of the [Muster architecture](../ARCHITECTURE.md), §3.6.7. Section numbers are shared across all parts; this part's own sections (§1–§13) are local to it and are cited from elsewhere as "menu-bar-ui §*n*".

- Status: design approved by the owner on 2026-12-09 and recorded in [ADR 0421](../adr/0421-desk-displays-and-menu-bar-design.md). It is a design, not a record of implementation or device acceptance.
- Companions: [desk-and-displays.md](desk-and-displays.md), cited below as "desk-and-displays §*n*" (it was synthesised from a trust-first architecture proposal with parts of an incremental and a latency-first proposal); [desk-plan.md](desk-plan.md), which schedules every slice and device test; and the clean-room input specification [DESK_INPUT_SPEC.md](../DESK_INPUT_SPEC.md) (added by slice S2), cited as "input-spec". This document was synthesised from three UI proposals: attention-first (the base), native and spatial. None of the proposals is committed. Owner decisions D1–D12 (ADR 0421) are fixed and not reopened.
- History: the design was cross-checked against the architecture, the input spec and the code on 2026-12-09, then revised the same day in a review round and an owner round. Those rounds aligned every citation and field number with desk-and-displays.md; replaced the earlier UI ADR names with slices S15–S19 (ADR 0435–0439); added the Post Event permission row and removed the input-helper fallback; tied invites to `Invite` frames; settled Take Back and own-mouse takeover, the default rights (on, off, off), the chord's restore of this Mac's own dim and the chord-stop state; ported MenuRenderTests 9–11 as `PanelFrame` tests; gave the delegate the model, three pre-core status item states and one meaning per action id with a typed `presentation`; gave the ambient feed its own message path and store; fixed the displays rules for locked targets, repeated dims and arrival order; and applied owner decisions D9–D12 (Secure Input keeps the solid edges, Muster Remote may replace a desk visitor after its takeover prompt, ⌃⌥⇧X is the only release chord, File › New Window is removed, and the remaining defaults as designed). The item-by-item change lists are not kept; this document states the result.

- Path shorthand: `MA:` = `src/native/apple/MusterApp/`, `C:` = `src/muster/crates/`, `F:` = the Flowbar repository's `Sources/Flowbar/`. Line numbers are at HEAD `d415ac43` unless marked `origin/main` (`b9f876c4` when written; `origin/main` is now `6f4a3db5`, so each slice re-anchors its citations).
- Clean room: this document treats input capture and injection as "an OS adapter that captures and injects input" (D1). Its contract is `DESK_INPUT_SPEC.md`, which this document does not describe.
- **ADR numbers.** D8 says new ADRs start at 0417, and the owner reserved **0421–0441** for this work (S1 = 0421 … S21 = 0441, `desk-plan.md` §0.2). 0417 is merged on `origin/main`; 0418–0420 were held by local branches, so the block starts at 0421 (desk-plan §3.1). The UI work is delivered as slices **S15–S19, ADR 0435–0439**: S15 (menu bar summary and ambient feed), S16 (desk and monitors projections), S17 (status item and panel), S18 (Settings pages and the arrangement sheet) and S19 (login launch). A merged ADR keeps its number, and a branch ADR moves to a later one.
- **Naming.** In code the feature areas are `Desk*` and `Monitors*`. `Monitors` replaces the trust-first proposal's earlier `screens` name, which reads as the existing `Screen` navigation enum (`app.proto` `enum Screen`, Swift typealias `MA:Sources/MusterCore/MusterCore.swift:7-11`). In the UI they are **Keyboard and mouse** (键盘和鼠标) and **Displays** (显示器). The UI never says "Universal Control" (Apple's product name) or 桌面 (which means "desktop" in macOS Chinese). The set of Macs is "your Macs" / "shared Macs" (共享的 Mac).

---

## 1. Summary and design principles

### 1.1 Summary

Muster.app gets a menu bar item next to its Dock icon and main window (D4). Clicking the item opens one 360 pt panel that answers three questions at a glance:

1. **Does anything need me?** Sessions that wait for approval or failed, plus system problems: a missing permission, a request from another Mac to share, a failed dim.
2. **Where are my keyboard and mouse?** This Mac's sharing switch, a small map of the shared Macs with the pointer's location, and each Mac's access in one line.
3. **Are my displays as I left them?** Brightness per display, Dim all / Restore across Macs with results per Mac, and reconnect for disconnected displays.

The panel is an AppKit `NSStatusItem` that opens a non-activating `NSPanel` hosting SwiftUI. Every row, state, order, tone, action and announcement is a typed Rust projection (`MenuBarView`, `DeskView`, `MonitorsView`). Swift draws them and adapts OS lifecycle. Sharing and brightness run in musterd and its helpers (desk-and-displays §3). Quitting the app therefore never leaves a Mac half shared, and software dimming survives a quit. Grants are made only on the Mac they open (D5). The arrangement editor is a resizable sheet in Settings › Keyboard and mouse. Applying an arrangement never pauses sharing.

### 1.2 Principles

| # | Principle | Consequence in this design |
|---|---|---|
| P1 | **Rust decides, Swift draws.** | Shells switch only on proto enums. No Swift aggregation of `agents.sections` or `AgentSession.state`. No Swift snap, availability, rights, order, colour assignment or status text (desk-and-displays §8.3). |
| P2 | **Waiting is not working** (ADR 0411). | A session that waits for someone never spins and never shows a clock. Only a running turn shows `TurnProgressLabel`. |
| P3 | **Attention is earned and bounded.** | At most 3 attention rows and 4 session rows, each list followed by a Rust "N more" row. The icon badge has one value with a fixed priority. |
| P4 | **The receiver owns its Mac.** | Each grant is a switch on the Mac it opens. A request from another Mac only asks; it never grants (desk-and-displays §6.5). |
| P5 | **An action reports its result where it started.** | Dim all, Restore, Apply and every grant change show a typed result per Mac in the panel. They are never silent and never shown only as a toast. |
| P6 | **Recovery is local and one step.** | Restore is never disabled locally. The release chord works even if Rust is stuck. "Take back" is on the Mac being driven. |
| P7 | **No surprise windows.** | Opening the panel never activates the app or raises the main window. The main window opens only from an explicit "Open". |
| P8 | **Scope is labelled.** | Each section names its scope: this Mac, the shared Macs, or all devices. |
| P9 | **Calm by default.** | The menu bar glyph never animates. Motion in the panel follows Reduce Motion. |
| P10 | **One token system, tested.** | Every colour comes from `MusterTokens`. Text pairs pass 4.5:1 in light, dark and both Increase Contrast variants, enforced by a unit test. |

### 1.3 Flaws removed from the base proposal

| Flaw in the attention-first proposal | Why it matters | Fix here |
|---|---|---|
| `NSPopover` hosts the panel, and keyboard focus needed app activation (its own device test T5) | Muster is a Dock app with a main window. Activating it to focus the popover raises the main window over the person's current app (P7). | Non-activating `NSPanel` that can become key without activating the app (§2.1). |
| 15 icon glyphs (5 `MenuBarBase` × 3 `MenuBarBadge`). WORKING is a base (a filled disc), and DESK_READY differs from IDLE only by a 7 pt inset of two small rectangles. | The inset is below 1× legibility at 18 pt, and a person does not need "sharing is on" in the menu bar. With WORKING as a base, working and sending cannot show at once. | 3 modes (where input goes) × 4 badges (WORKING is a badge) = 12 glyphs. The badges differ in shape (§2.3). |
| Uncapped "Needs attention" list | Five waiting sessions push Displays off screen. The panel becomes a second session list. | Rust caps attention at 3 and sessions at 4, each with a "more" row (§3). |
| `Effect.present_window = 16` | Bringing a window forward after a click the person made is OS lifecycle, not a Rust decision. An Effect needs an iOS `#else` arm (`MusterModel.swift:316-318` pattern). | No new Effect. Swift's `WindowPresenter` raises the window after sending the Rust navigation intent (§4.1). |
| `onAccent` contrast computed against `#9A5C42`, not the token's `#965840` | The table under-reported the value. | Recomputed: white on `#965840` is 5.58:1 (§7.2). |
| Arrangement tile colours reused the status hues | A blue tile read as "progress", an amber tile as "attention". | A separate six-slot identity palette (§7.1). |
| A test that every row has actions, with `[0]` PRIMARY | Informational rows (a device that is online) have no action. The test would force fake buttons. | The rule applies only to `AttentionKind` rows (§9.7). |
| The ambient session feed was assumed | `Lifecycle.Background` clears `catalog_watches` (`C:muster-app-core/src/update/shell.rs:231`). The watches also follow the main window's device filter (`C:muster-app-core/src/update/agents.rs:197-253`). With the window closed, the panel would go stale. | A required app-core slice: an ambient catalog feed on the desktop (§9.5). |

Also dropped from the native proposal: text over translucent glass, which failed contrast on bright wallpapers (the panel background is the opaque `panel` token on every macOS version), and the Clipboard and Keep Awake tiles (outside D4's panel scope).

---

## 2. Menu bar item

### 2.1 Host: `NSStatusItem` + non-activating `NSPanel`

| Need | `MenuBarExtra(.window)` | `NSStatusItem` + `NSPanel` (chosen) |
|---|---|---|
| Report open and close to Rust (`MenuPanel{open}` refreshes display levels and permission state, §9.4) | No open or close callback. Flowbar had to infer visibility (`PanelHeightFollower`, Flowbar commit `7937187`). | `show()` and `close()` are ours. |
| Follow content height | The window resizes unreliably as content changes, which is why Flowbar added `PanelHeightFollower`. | The panel's `NSHostingView` has `sizingOptions = []`, so AppKit never resizes the window itself. `MenuPanelController` reads the content's fitting height after layout and applies it through the pure `PanelFrame` function (`MA:Sources/MusterUI/MenuBar/PanelFrame.swift`): the top edge stays fixed, differences under 0.5 pt are ignored, and the height is clamped to the maximum (§3.5). |
| Keyboard focus without raising the main window | The extra's window activates the app. | `NSPanel` with `.nonactivatingPanel` and `canBecomeKey = true` takes key focus while another app stays frontmost. |
| Open programmatically (keep Restore reachable after Dim, open from a notification) | No public API. | `show()`. |
| Right-click menu | Not supported. | `button.sendAction(on: [.leftMouseUp, .rightMouseUp])`, then branch on the event type. |
| Hide the icon (D4) | `isInserted:` binding. | `statusItem.isVisible`. |
| Dimmed glyph while the service is unavailable | Not available. | `button.appearsDisabled`. |
| Cost | Fewer lines. | About 250 lines of AppKit glue in `MA:Apps/macOS/StatusItemController.swift` and `MenuPanelController.swift`. The testable parts (`StatusGlyphs`, `PanelFrame`) live in MusterUI (§8). Budgeted in slice S17. |

**Panel window.**
- Style mask `[.nonactivatingPanel, .borderless, .fullSizeContentView]`.
- `level = .statusBar`, `hidesOnDeactivate = false`.
- `collectionBehavior = [.canJoinAllSpaces, .transient, .ignoresCycle, .fullScreenAuxiliary]`.
- Opaque `panel` background with a 1 pt `separator` border, a 12 pt corner radius and the system window shadow.
- Width 360 pt. The top edge sits 4 pt below the status button. The panel is centred on the button and clamped to the screen's `visibleFrame` with 8 pt margins.
- It opens on the screen that holds the status button that was clicked. On a Mac with several displays, every display's menu bar shows the item, and the item reports which button was clicked.

**Closing.** The panel closes on any of these:
- a second click on the status button;
- Esc;
- a click outside it (`NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown])`, removed on close);
- `NSWorkspace.activeSpaceDidChangeNotification`;
- opening the main window or Settings from the panel.

A confirmation the panel shows is a sheet on the panel, not a separate alert window. Clicking inside that sheet does not close the panel. No popover is ever opened inside the panel (Flowbar opened them).

**Right-click menu** (a standard `NSMenu`, built from the same ViewModel):
- Open Muster
- Settings…
- Pause Sharing / Resume Sharing: shown only when `DeskView.supported`. The label comes from Rust (`DeskView.switch_action`).
- Quit Muster

**Ownership and start-up.**
- **The delegate owns the model.** A new `@NSApplicationDelegateAdaptor(MusterAppDelegate.self)` in `MA:Apps/macOS/MusterMacApp.swift`. `MusterAppDelegate` is a `@MainActor` `NSObject`, `NSApplicationDelegate` and `ObservableObject` with `let model = MusterModel()`. `MusterMacApp` drops its `@StateObject` (`MusterMacApp.swift:19`) and passes `appDelegate.model` to `MusterRootView(model:)` and `MusterSettingsCommands(model:)`, which already take `@ObservedObject var model`. Today the app has no delegate (`MusterMacApp.swift:12-19`).
- **Core start.** It moves out of the window's `.task` (`MusterMacApp.swift:26-45`) into a `CoreStarter.start(model:)` that `applicationDidFinishLaunching` calls before it creates the status item. The window's `.task` may keep calling it, which is safe because `MusterModel.start` is idempotent (`MA:Sources/MusterUI/MusterModel.swift:109-110` guards `core == nil, startupTask == nil`).
- **Pre-core states.** While `core == nil` no ViewModel exists, so Swift decides the item's state alone, from `MusterModel`:
  - **Starting** (`gate == nil`, `startError == nil`): the IDLE glyph with `appearsDisabled = true` and the tooltip "Muster is starting". A click shows a minimal panel: the header, "Starting Muster…", "Open Muster" and "Quit Muster".
  - **Needs setup** (`gate != nil`): the dimmed glyph with the PROBLEM badge and the tooltip "Muster's service needs setup".
  - **Could not start** (`startError != nil`): the dimmed glyph with the PROBLEM badge and the tooltip "Muster could not start".

  In the last two, a left click and the right-click menu's "Open Muster" open the main window through `WindowPresenter` (§4.1). That window already hosts `DesktopGateView` and the retry view. These strings are String Catalog literals (§11.4). If a `--launched-at-login` start ends at a gate, the app opens the main window, because the gate needs the person (§5.5, T4).
- The `WindowGroup` gets `id: "main"`. It has none today (`MusterMacApp.swift:22`).

### 2.2 Visibility preference

- **Setting.** Settings › General has "Show Muster in the menu bar", default on. It is a Swift `@AppStorage("menuBarShown")` value. Like Keep Awake (ADR 0084: "a local OS preference with no session, authorization or send state", `docs/adr/0084-keep-awake-menu.md:43-47`), it is a presentation preference.
- **Reporting.** Swift reports the value to Rust in `MenuPanel{status_item_shown}`, because Rust keeps the ambient session feed only while the item is shown (§9.5).
- **With the icon hidden:**
  - sharing and displays keep working, because they run in musterd;
  - the release chord keeps working;
  - every control is still in the main window (Settings pages, Sessions).
- **Restoring the icon.** The app menu gets no extra item. The setting is the single place to turn it back on.

### 2.3 Status icon

**States (Rust, typed).** `MenuBarView.mode` × `MenuBarView.badge`:

```proto
enum MenuBarMode  { MENU_BAR_MODE_IDLE = 0; MENU_BAR_MODE_SENDING = 1; MENU_BAR_MODE_RECEIVING = 2; }
enum MenuBarBadge { MENU_BAR_BADGE_NONE = 0; MENU_BAR_BADGE_WORKING = 1; MENU_BAR_BADGE_NEEDS_YOU = 2; MENU_BAR_BADGE_PROBLEM = 3; }
enum ServiceState { SERVICE_READY = 0; SERVICE_STARTING = 1; SERVICE_NEEDS_SETUP = 2; SERVICE_UNREACHABLE = 3; }
```

**Mode** shows where this Mac's input is going. Rust derives it from the desk engine's focus (§9.3 `DeskFocus`):

| Desk engine on this Mac | Mode |
|---|---|
| Home, Off, Paused, Interrupted, any Unavailable | IDLE |
| Sending (this Mac's keyboard and mouse drive another Mac) or Pointing (pointer only, into a locked Mac) | SENDING |
| Admitted a visitor with full input, or with placement only while this Mac is locked | RECEIVING |

RECEIVING has priority over SENDING. Both are true at once while this Mac sends to another Mac during a visit (input-spec R145; desk-and-displays §5.6 rule 2, §8.2). RECEIVING is the state a person at this Mac must notice.

**Badge priority:** **PROBLEM › NEEDS_YOU › WORKING › NONE**. Rust computes it as the maximum over these sources:

| Badge | Sources (all Rust-computed) |
|---|---|
| PROBLEM | Any attention row whose tone is `TONE_FAILED`: a missing permission for an enabled feature (keyboard and mouse counts as enabled only while sharing is on and at least one Mac is shared, §4.10); sharing interrupted three times and turned off; a Dim or Restore with a failed or refused Mac; a display write that failed verification; a failed reconnect; `ServiceState` NEEDS_SETUP or UNREACHABLE. |
| NEEDS_YOU | A session row of kind NEEDS_APPROVAL, SUBAGENT_NEEDS_YOU or FAILED_UNSEEN. A pending request from another Mac to share keyboard and mouse. |
| WORKING | A session row of kind WORKING (a running turn, never a waiting one). |
| NONE | Otherwise. |

PROBLEM outranks NEEDS_YOU because a problem can mean that input sharing or the displays are in a state the person did not choose. The accessible label still names both ("1 problem, 2 sessions need you").

**Template image.**
- **Canvas.** 18 × 18 pt, drawn as vector PDFs. They are plain package resources in `MA:Sources/MusterUI/Resources/MenuBar/`, declared in `Package.swift` and loaded through `Bundle.module` with `isTemplate = true`; not an asset catalog, because command-line SwiftPM (`swift build`, `swift test`) does not compile `.xcassets`. The menu bar tints them, so no colour is ever used.
- **Base glyph.** A template version of `MusterMark`, 14 pt tall, centred. `MusterMark` keeps its private brand colours elsewhere (`MusterMark.swift:28-30`), and the template drops them.
- **Mode marker** (top-right quadrant): none for IDLE; a 5 pt right chevron for SENDING; a 6 pt pointer arrow for RECEIVING.
- **Badge** (bottom-right, 6 pt, with a 1 pt transparent knock-out ring so it separates from the mark): WORKING is a hollow ring (1.5 pt stroke); NEEDS_YOU is a filled dot; PROBLEM is a filled triangle.
- **Composition.** `StatusGlyphs` (`MA:Sources/MusterUI/MenuBar/StatusGlyphs.swift`, `#if os(macOS)`) holds the mode × badge table and composites the 3 base PDFs and 3 badge PDFs into 12 cached `NSImage`s with `isTemplate = true`. `StatusItemController` only installs them, so `StatusIconTests` runs under `swift test`.
- **Service state.** `appearsDisabled` is set while `service != SERVICE_READY`. In NEEDS_SETUP and UNREACHABLE the badge is still PROBLEM, so a person sees a dimmed mark with a triangle. Before the core exists, the pre-core states of §2.1 apply.

| | NONE | WORKING | NEEDS_YOU | PROBLEM |
|---|---|---|---|---|
| IDLE | mark | mark + ring | mark + dot | mark + triangle |
| SENDING | mark + chevron | mark + chevron + ring | mark + chevron + dot | mark + chevron + triangle |
| RECEIVING | mark + pointer | mark + pointer + ring | mark + pointer + dot | mark + pointer + triangle |

- **Label and tooltip.** `MenuBarView.icon_label` is a Rust sentence, for example "Muster: Mac-B is using this Mac's keyboard and mouse. 2 sessions need you." It is both `button.setAccessibilityLabel` and `button.toolTip`.
- **Tests.**
  - `StatusIconTests` renders all 12 at 1× and 2× and asserts that every pair differs in at least 6 pixels at 1×.
  - A 1× legibility review on a non-Retina display is device test T8.
- **No animation.** WORKING is a static ring, never a spinner (P9; ADR 0411: waiting markers do not spin, and a menu bar spinner would draw the eye all day).

---

## 3. Panel information architecture

### 3.1 Sections, in order

The section order is fixed presentation in Swift. The rows inside each section, and whether a section has any rows, come from Rust.

| # | Section | Scope label | Shown when | Row anatomy |
|---|---|---|---|---|
| 0 | **Header** (fixed, not scrolled) | — | always | 16 pt `MusterMark` (full colour) · "Muster" (`sessionTitle`) · Rust `summary` line (`secondary`, `textSecondary`) · trailing "Open" button (⌘O). |
| 1 | **Needs attention** | per row (`scope_label`, e.g. "This Mac", "Mac-B") | `attention` non-empty | 16 pt glyph box (by `AttentionKind`) · title (`control`, `textPrimary`) · detail (`caption`, tone colour for FAILED and ATTENTION, else `textSecondary`) · up to 2 inline buttons from `actions` (role-styled) · optional inline Allow form (§4.3). Rust caps it at 3 rows, then an `attention_more` row ("2 more in Muster", which opens the main window). |
| 2 | **Sessions** | "All devices" | always (empty state below) | glyph by `MenuSessionKind` · title, one line, truncated at the tail · trailing `TurnProgressLabel` for WORKING only · second line `origin_label` (client once, then device: ADR 0366) and `hint`. NEEDS_* rows come first, then WORKING. At most 4, then `sessions_more`. Then one `offline_hosts` row per offline host that had such sessions ("Mac-A is offline · 2 sessions unconfirmed", ADR 0366 Consequences). |
| 3 | **Keyboard and mouse** | "This Mac" on the switch; "Shared Macs" on the map and rows | `desk.supported` | header with a trailing switch (`desk.enabled`) · status line (glyph + `status` in tone colour) · optional `detail` line · optional `release_hint` line · 56 pt mini map (tiles, the pointer's location, a source → target arrow while input streams) · up to 4 member rows (presence dot · name · `summary` line in tone colour) · "N more" row. |
| 4 | **Displays** | "This Mac" or "This Mac and N Macs" (Rust `scope_label`) | `monitors.supported` | one group per Mac: this Mac expanded, others collapsed ("Mac-B · 2 displays"). A row is: 16 pt glyph (built-in or external) · name · slider or blocked text · percent (`caption`, monospaced digits) · state glyph (pending, deferred, failed) · "…" menu. Then a "Disconnected" sub-list with Reconnect. Then the Dim all / Restore row and the outcome strip. |
| 5 | **Devices** | "All devices" | always | 16 pt kind glyph · name ("(this Mac)" from Rust) · presence text. Rust order (ADR 0389). At most 6, then "All devices…". |
| 6 | **Footer** (fixed, not scrolled) | — | always | "Settings…" (⌘,) · "Quit Muster" (⌘Q), with Rust caption `quit_caption` when sharing will continue · ⌥ changes Quit to "Pause Sharing and Quit" (§4.12). |

**Why this order.**
- Attention comes first because it is the reason to open the panel.
- Sessions come next (D4 lists them first).
- Keyboard and mouse comes before Displays. Displays depends on the shared Macs (desk-wide dim), which fixes Flowbar's order.
- Devices comes last as reference.

**Row spacing.** Rows sit 6 pt apart with a 16 pt glyph box (ADR 0106 §"Conversation content", `docs/adr/0106-deepseek-harness-session-adaptation.md:52-55`). Sections are 12 pt apart, with a hairline `separator` between them. A row's minimum height is 28 pt with one line and 40 pt with two. A whole row is a button only when it has exactly one obvious target (a session row or a device row). Otherwise only its buttons are interactive.

### 3.2 This Mac versus all devices

| Data | Scope | Why |
|---|---|---|
| Sessions | all devices (the ambient feed, §9.5) | D4 asks for sessions that need you anywhere. |
| Devices | all roster devices | presence |
| Keyboard and mouse switch, Take back, the release chord, permission rows | **this Mac** | Each Mac shares only by its owner's choice. There is no desk-wide Start (desk-and-displays §5.9). |
| Member rows, mini map | the shared Macs, seen from this Mac | Each line states both directions, worded from this Mac. |
| Brightness rows | this Mac, plus each Mac whose grant for this Mac includes Displays | Rust lists only Macs that allow it. |
| Dim all / Restore | the same set as the brightness rows | The confirmation names the Macs. |
| Disconnect / Reconnect | **this Mac only** | A remote disconnect could leave a Mac without a display (desk-and-displays §7.6). |

### 3.3 States

**Service not ready** (`MenuBarView.service`):
- STARTING: the body is a single row, "Starting Muster…", with an indeterminate `ProgressView`. This is not a turn, so P2 does not apply.
- NEEDS_SETUP: the body is replaced by a setup card: "Muster's service needs setup" plus Rust detail, and a primary "Open Muster" button (`open_muster`, `presentation = RAISE_MAIN_WINDOW`). The main window hosts the existing `DesktopGateView` and setup sheet (`MA:Sources/MusterUI/MusterRootView.swift:23-41`). The panel never duplicates setup.
- UNREACHABLE: the card reads "Can't reach Muster's service" plus Rust detail, with "Open Muster" and "Restart Service". `restart_service` goes through app-core's existing gated restart path (`Action::Restart`, `C:muster-app-core/src/update/network.rs:685-696`): `can_restart_desktop()` and the "finish before restart" text apply, then the existing `RestartDesktop` effect runs (`MA:Sources/MusterUI/DesktopRestart.swift`). The effect is never emitted unconditionally.
- Header and footer stay, so Quit and Settings are always reachable.

**Empty states** (all Rust text):

| Section | When | Text |
|---|---|---|
| Sessions | none need you and none are working | One `textTertiary` line: "No sessions need you". No illustration. |
| Keyboard and mouse | off: only after this Mac's owner turned it off, since sharing is on by default (ADR 0450) | Switch off, plus "Turn on to move your pointer to your other Macs". |
| Keyboard and mouse | on, but no Mac shared (a fresh Mac, or every added Mac's share off, ADR 0455) | "Add a Mac to share this keyboard and mouse" with "Add a Mac…", which opens Settings › Keyboard and mouse at the candidate list. No permission row and no problem badge yet (§4.10). |
| Keyboard and mouse | no candidates | "Your other Macs need Muster 1.7 or later" (Rust, from `services ∌ desk.v1`), or "No other Macs are paired" with "Add a Device…" (existing pairing flow). |
| Displays | no controllable display | "Brightness can't be changed on these displays". Dim all is still offered while some Mac in the group has a display. |

**Permission missing.** A missing permission appears in two places, with the same `PermissionRow` (§4.10):
- in Needs attention, when an *enabled* feature needs it. Keyboard and mouse counts as enabled while sharing is on **and** at least one Mac is shared (`enabled && any(grant.share)`, ADR 0455): sharing is on by default (ADR 0450), and a fresh Mac must not show a problem;
- in the affected section's status line, with the action "Fix…".

The row names the process that holds the grant (musterd, not "Muster", `DesktopSetupView.swift:59-67`).

**Error.**
- **Section-level.** The section's status line shows the error in `TONE_FAILED`, with an inline action.
- **Row-level.** The glyph changes, the detail line is in tone colour, and the row has an action.
- **Result of an action.** The outcome strip, and an attention row while the error lasts.
- Errors never appear only in a toast. Muster's `ToastStack` (`MusterRootView.swift:281-303`) is not used in the panel.

**Loading.** Sections keep their last rows while Rust refreshes. A refresh is never shown as an empty list. app-core already avoids this flip (`C:muster-app-core/src/update/agents.rs:231-233`).

### 3.4 Copy rules

- Sentence case. Name the Mac and the outcome. No "Error:" prefix.
- Text says what happened and what to do, in that order. For example: "Mac-C is locked. Its displays will be restored when it unlocks."

### 3.5 Height and scrolling

- **Maximum height** `min(screen.visibleFrame.height − 96, 720)` pt. The header (52 pt) and footer (44 pt, 56 pt with a caption) are fixed. Sections 1–5 share **one** vertical `ScrollView`. There are no nested scroll views (Flowbar had an inner 182 pt list).
- **Minimum height** is the content's own height. The panel shrinks to fit.
- **Bounds.** Attention (3), sessions (4), members (4) and devices (6) are bounded. Displays is bounded by expanding only this Mac. With the defaults, the panel fits 720 pt without scrolling in the common case: 3 attention, 4 sessions, 3 members, 3 displays, 4 devices.
- **Scroll position** resets to the top each time the panel opens.
- **Keyboard focus.** When a row gets focus, the view scrolls it into view (`ScrollViewReader`).


### 3.6 Attention kinds

Rust orders attention rows by tone (FAILED before ATTENTION), then by age, newest first. The table lists every kind, its trigger, its actions, and when it clears.

| `AttentionKind` | Trigger (Rust) | Tone | Actions (`PanelAction.id`) | Clears when |
|---|---|---|---|---|
| DESK_INVITE | Another Mac added this Mac and sent an `Invite` frame (desk-and-displays §6.5) | ATTENTION | `show_allow_form` (`EXPAND_FORM`: expands the form, sends nothing), `decline`; the form's own `allow` | accepted, declined, or 24 h expiry |
| PERMISSION | An enabled feature needs a permission whose state is MISSING or RESTART_REQUIRED | FAILED | `request`, `open_settings`, `restart_service` | Rust reads GRANTED |
| DESK_INTERRUPTED | 3 interruptions in 60 s turned sharing off (input-spec R87; desk-and-displays §5.9) | FAILED | `turn_on` | the switch is turned on, or the row is dismissed |
| DESK_ENDED | A session ended without this person's action: `SILENCE` (link lost), `ADAPTER_DOWN`, `GRANT_REVOKED` by the other Mac, `LOCAL_INPUT` (the driven Mac's own mouse, §4.2), `RELEASED` (Take Back on the driven Mac), `REMOTE_CONTROLLED` (Muster Remote replaced this Mac's session on the driven Mac, §4.2), or `CHORD` from another member, which stopped the desk (desk-and-displays §5.9) | ATTENTION; FAILED for `ADAPTER_DOWN` | `dismiss`; `open_muster_settings` for `GRANT_REVOKED`; `resume` for `CHORD` | the next crossing, Resume, dismissal, or 10 min |
| DIM_RESULT | Any Mac in the latest Dim or Restore result has tone FAILED | FAILED | `retry`, `dismiss` | retry succeeds, the next Dim or Restore, or dismissal |
| DISPLAY_FAILED | A write failed verification while the panel was closed, or DDC fell back to software | FAILED or ATTENTION (fallback) | `retry`, `open_muster_settings` | the next verified write, or dismissal |
| RECONNECT_FAILED | Reconnect did not bring the display back | FAILED | `retry`, `forget` | success, or Forget |
| SERVICE | `ServiceState` NEEDS_SETUP or UNREACHABLE (shown as the setup card, §3.3, not as a row) | FAILED | `open_muster`, `restart_service` | READY |
| RELAY_BLOCKED | A member is refused with `RELAY_PATH` while this person tries to cross | ATTENTION | `open_muster_settings` (relay switch) | a direct path, or `allow_relay` turned on |
| NEEDS_UPDATE | A member lacks `desk.v1` or `monitors.v1` after being added (desk-and-displays §4.1) | ATTENTION | `dismiss` | the member updates |

Dismissal is Rust state (`MenuAction{action_id: "dismiss"}`), so the row stays dismissed across panel openings and app launches.

**One meaning per action id.** `open_settings` always opens a System Settings privacy pane: app-core emits the existing `OpenUrl` effect with the URL it picks from `PermissionKind`, and records that the pane was opened (§4.10). `open_muster_settings` opens a page of Muster's own Settings (`OpenSettings{section}`) and carries `presentation = RAISE_MAIN_WINDOW`. `open_muster` raises the main window. `restart_service` uses the gated restart path (§3.3). Swift never branches on an id; it acts on `PanelAction.presentation` (§8, §9.3).

---

## 4. Interactions

Every interaction below sends a typed intent and renders the next ViewModel. "Rust" means app-core for presentation and draft state, and musterd for desk, grant and display state.

### 4.1 Open the main window to a session

1. A session row's click (or Return on the focused row) sends `MenuAction{row_key, action_id: "open"}`. app-core finds the matching `AgentSession` (device plus session id) in the menu feed's own snapshot (`state.menu_sessions`, §9.5), sets `state.selected` to that device and calls `show_chat` directly. It does not go through `Intent.open_agent`, whose listed-session check and second lookup (`C:muster-app-core/src/update/agents.rs:407-421`) only know the main list's filtered sessions, so a feed-only session would toast and not open. Identity stays device/provider/UUID (ADR 0103/0104), and the chat uses the same draft key as one opened from the main list.
2. Swift's `WindowPresenter.showMain()` then raises the window, in this order:
   - search `NSApp.windows` for a window whose identifier starts with `main`, including a minimized one (no `isVisible` filter, because a minimized window reports false), excluding the `NSPanel` and sheets;
   - if one exists: `deminiaturize(nil)` when it is miniaturized, then `makeKeyAndOrderFront(nil)`;
   - only when none exists: the captured `openWindow(id: "main")`, from a `WindowOpenerBridge` in `Commands` (Commands can read `@Environment(\.openWindow)`);
   - then `NSApp.activate()`.

   `WindowGroup(id: "main")` stays: a single `Window` scene would quit the app when it closes and change ADR 0185's reopen behaviour. Device test T6 covers no window, a minimized window and an open window; each ends with exactly one main window.
3. The panel closes.
4. Rust clears `FAILED_UNSEEN` for that session when the chat opens (§9.4).

Other targets:
- **"N more" rows** send `Intent.open_agents` with `OpenAgents{device_id: "*"}` (`MusterCore.swift:233`), then raise the window.
- **Device rows** send `selectDevice` (`MusterCore.swift:229`), then raise the window.
- **"Open" in the header** only raises the window, keeping its current screen.

### 4.2 Start, pause and resume sharing

- **Switch.** The section's switch is `DeskPolicy.enabled` for **this Mac only** (desk-and-displays §5.9). It starts **On**: sharing is on by default until this Mac's owner turns it off (ADR 0450; `DeskPolicy.enabled_by_default` says no choice was made). It sends `DeskIntent.SetEnabled{enabled}`, which records the owner's choice, and Rust answers with the new mode.
  - **Off → On.** Rust may answer NEEDS_PERMISSION, with a `PermissionRow` in the status line and in Needs attention. The switch stays **On**, so the intent is kept, and sharing starts by itself when the permission arrives. The status line reads "Waiting for Accessibility permission".
  - **On → Off** is Pause. Rust revokes any visitor (reason `PAUSED`) and returns this Mac's input home. Pause also stops sending and receiving the clipboard: transfers in flight are aborted and the pasteboard helper exits (desk-and-displays §6.3). Other Macs see this Mac as paused, and its tiles can be crossed like an offline tile (desk-and-displays §5.9). Nothing else changes: grants and layout stay.
- **Flowbar's Universal Control connected.** While the owner never chose, the switch reads off, with no action, until Universal Control is disconnected in Flowbar; then it is on again by itself (ADR 0450). After the owner chose on, the stop is sticky and the switch can be turned on once Universal Control is disconnected (ADR 0429).
- **Interrupted.** The adapter stopped by itself, so this is a preserving pause that resumes automatically. The status line shows "Interrupted · resuming" in `TONE_PROGRESS`. After 3 interruptions in 60 s Rust sets `enabled = false` with a persisted reason. The switch turns off, an attention row explains why ("Sharing stopped after repeated interruptions"), and its action is "Turn On Again".
- **Remote viewer has the keyboard** (input-spec R146; desk-and-displays §5.8 `RemoteViewerCapture`). Swift's Remote viewer reports capture start and end with `DeskIntent.remote_capture`. app-core opens `DeskRequest.remote_capture` as a held request on capture start and cancels it on capture end; musterd holds `RemoteViewerCapture` only while that request is open, so the flag also clears when the app exits, crashes or is force-quit. Mode is UNAVAILABLE and the detail line reads "Paused while Remote has the keyboard". There is no action, because it clears when the viewer releases.
- **Secure input on this Mac.** This Mac's edges are solid while Secure Input is on (input-spec R133). Detail: "Typing stays on this Mac while a password field is focused". There is no action. Flowbar deliberately stopped pausing for Secure Input (commit `b6b9af0`); the owner kept this design anyway (decision 9, Q13).
- **Take back** (on a Mac being driven). While RECEIVING, the status line reads "Mac-B is using this Mac's keyboard and mouse" with a "Take Back" button (`DeskView.take_back` → `DeskRequest.release`). It revokes the visitor with reason `RELEASED` and keeps sharing on (desk-and-displays §5.6 rule 7).
  - **Own mouse.** Moving this Mac's own mouse has the same effect while this Mac is Home (input-spec R8 item 3 and D17, Flowbar test 26). While this Mac is itself sending to a third Mac, its hardware drives that stream and does not revoke the visitor (R145, Flowbar test 27, behaviour preserved; desk-and-displays §5.6 rules 1–2).
- **Muster Remote takes over** (owner decision 10; desk-and-displays §5.5). Remote may replace a desk visitor; a desk visitor never replaces Remote.
  - **The Remote viewer** (a phone or another Mac) that connects to this Mac, Mac-A, while Mac-B drives it gets Remote's existing takeover prompt, naming Mac-B. Nothing changes until the person confirms Replace.
  - **On Replace**, musterd ends Mac-B's session first and Remote starts only after Mac-B's input on Mac-A is released. If the release does not complete in time, Remote does not start and the viewer shows Remote's existing error.
  - **On Mac-B**, the pointer returns home and a DESK_ENDED row (reason `REMOTE_CONTROLLED`) reads "Mac-A is now controlled with Muster Remote", with `dismiss`.
  - **While Remote controls Mac-A**, other Macs' access lines for it read "Mac-A is controlled with Muster Remote", and their pointers stop at its edges. There is no action; crossing works again when the viewer disconnects.
- **Stopped by a chord.** When another member presses the release chord, the desk stops for everyone (input-spec R90). Mode is `DESK_STOPPED`. The status line names `stopped_by`, the member that delivered the stop, with "via <Mac>" when that is not the stamp's author: the author is an unauthenticated tie-break (desk-and-displays §5.9), so the text never claims more than which Mac delivered it. "Resume Sharing" sends `DeskIntent.resume_desk` → `DeskRequest.resume` (a new run epoch with a stamp above the highest seen, desk-and-displays §5.9). Resume is offered on every Mac whose switch is on.
- **No desk-wide Start or Pause.** A Mac whose owner turned sharing off is paused: other Macs cross its tiles like an offline tile (desk-and-displays §5.8). The member row says so ("Mac-C isn't sharing"). Since sharing is on by default (ADR 0450), this appears only after that owner turned it off, or while it is stopped or held off by Flowbar.

### 4.3 Add or remove a Mac

> **ADR 0455 (2026-12-11).** One right per Mac: Add and Allow have no checkboxes, and the added or allowed Mac is shared (keyboard and mouse plus the clipboard; displays from ADR 0433). The steps below are updated to match; the app's intents and rows are ADR 0436's.

**Add (on X, the Mac that grants: X's grant lets the added Mac's keyboard and mouse come in, and the clipboard go both ways).**
1. Settings › Keyboard and mouse lists **candidates**: Rust's paired macOS desktops that advertise `desk.v1` (desk-and-displays §4.1, §5.1).
2. "Add…" opens a small confirmation, "Add Mac-B?", with no checkboxes (ADR 0455; before it, three checkboxes with defaults on, off, off).
3. A one-line Rust caption says what sharing lets **Mac-B do with this Mac**: use its keyboard and mouse, and share the clipboard with it.
4. The fixed note reads: "While this Mac is locked, Mac-B can only move its pointer, never type." The privacy note reads exactly "Items a password manager marks as concealed are never shared".
5. "Add" ends in `DeskRequest.add_member` with `share` on.

**What Y sees.** X sends Y an `Invite` frame. Y accepts invites only from candidates (paired macOS desktops that advertise `desk.v1`), with no entry needed, and keeps one pending per peer: a newer one replaces it, at most 1 per minute, expiring after 24 h (desk-and-displays §4.1, §4.7, §6.5). While Y shares and until Y's owner allows X, Y is a wall for X: X's pointer stops at Y's edge, and X's row reads "Waiting for Mac-B to allow" (below). X sends Y no `Enter` meanwhile: Y's `Status` to X carries no input right (desk-and-displays §5.1, ADR 0449). While Y's sharing is off, Y is not a wall but paused: X crosses Y's tiles like an offline tile and sends Y no `Enter` (desk-and-displays §5.8), and X's row reads "Mac-B isn't sharing" (§4.2). A paused Y reports no input right whatever it granted, so X cannot tell yet whether Y allows it. On Y the panel shows an attention row of kind `DESK_INVITE`:

```
[⇄] Mac-A wants to share with this Mac                         Mac-A
    Allowing lets Mac-A use this Mac's keyboard and mouse and share the clipboard with it.
    [ Allow… ]  [ Decline ]
```

**Allow on Y.**
- "Allow…" asks once more and sends nothing yet: the locked-Mac note and the privacy note, then "Allow" and "Cancel", with no checkboxes (ADR 0455; before it, the three checkboxes). The same applies to the Settings candidate row's "Add…".
- "Allow" ends in `DeskRequest.accept_invite` with `share` on.
- The grant is for the requesting Mac only (D5: Macs are added one by one). Other Macs paired with X stay walls on Y and appear as candidates in Y's Settings. There is no "allow all".
- "Decline" sends `DeclineInvite`. The invite disappears, and a new one from the same Mac is accepted after the rate limit. Nothing is blocked permanently: removing a device from the roster is the existing path for that.

**Result on X.** Each member row shows both directions, in Rust text:
- **Settings** shows two lines:
  - "Mac-B → this Mac: shared"
  - "This Mac → Mac-B: waiting for Mac-B to allow"
- **The panel** shows one `summary` line, the more important direction: "Waiting for Mac-B to allow".
- **Mutual members** show "Both ways".
- **Incoming request.** If Y added X first, X shows Y's invite. In Settings, X's candidate row for Y reads "Mac-B added this Mac — Add Mac-B?" (from the incremental architecture proposal).

**Remove.** Settings member row › "Remove from Shared Macs…".
- Confirmation (Rust text): "Mac-B will no longer be able to use this Mac's keyboard and mouse or share its clipboard, and this Mac will stop moving onto Mac-B." (ADR 0455: displays are named only from ADR 0433.)
- It sends `RemoveMember`. Rust revokes within 250 ms (desk-and-displays §6.7) and closes both directions. The other Mac's row changes to "Mac-A removed this Mac" (reason `GRANT_REVOKED`).
- The panel has no Remove. A destructive change of membership belongs on the page that lists members.

### 4.4 Grant and revoke

- **Where.** Grants are edited only in Settings › Keyboard and mouse, per member, as one switch, "Share with Mac-B" (ADR 0455; before it, three switches). It ends in `DeskRequest.set_rights` with `share` on or off.
- **Both ways.** Turning one Mac's switch off stops both directions (ADR 0455): that Mac cannot come here, this Mac stops moving onto it (a crossing already on it comes home within the same 250 ms), and no clip goes either way. The entry, its place and its colour stay, so turning it on again needs no new invite. One-way desks are no longer possible.
- **Revoke is immediate.** The Settings switch needs no confirmation, because turning a switch off only takes access away. Rust's ≤ 250 ms revocation applies (desk-and-displays §6.7).
- **Fast revoke** (from the native UI proposal). The mini map's context menu on a tile, and the right-click on a member row, offer "Stop Sharing with Mac-B". Since it stops both directions and the clipboard, it asks first with an inline Confirm in the panel (a sheet in Settings); ADR 0436 owns the wording.
- **Granting needs a deliberate act.** It happens only in the Add or Allow confirmations and in the Settings switch. The panel never has a one-click grant.
- **The clipboard follows sharing** (ADR 0455). There is no clipboard switch, no "Clipboard: waiting" line and no "Send this Mac's clipboard" option. A peer that is available and lets this Mac's keyboard and mouse in but not its clipboard may run an older Muster; its row may say so, never as a promise (ADR 0436).
- **One-time notice.** After an upgrade that started the clipboard going to or from a shared Mac, musterd sets `DeskPolicy.clipboard_notice`. The app shows one dismissible attention row, and dismissing it sends `DeskRequest.dismiss_clipboard_notice` (ADR 0455; the row is ADR 0436's).
- **Access page.** Settings › Access to this device (`MA:Sources/MusterUI/NetworkScreens.swift:986-998`) keeps a whole-`Policy` draft. It shows desk grants **read-only**, one line per member ("Mac-B: shared" or "Mac-B: not shared"), with "Manage…" deep-linking to Settings › Keyboard and mouse. Rust's `set_policy` carries `Policy.desk` over from its current state and ignores the client's copy (desk-and-displays §6.6). A stale Access draft therefore cannot undo a grant change made in between.
- **Relay.** A member refused because the path is relayed (`RELAY_PATH`, with `allow_relay` off by default) shows "Not connected directly — sharing over a relay is off" with "Allow Over Relay…". That action opens Settings at the receiver-owned "Allow sharing over relay connections" switch, which states its cost: latency, and the relay seeing keystroke timing (desk-and-displays §14 item 15).
- **Interface** (ADR 0452). A member unavailable with `INTERFACE_DOWN` shows "Not connected over <interface>", naming `DeskPeerStatus.lane.interface` (or the binding when no interface is known). It offers no fallback of its own: the pair is bound until an owner loosens the binding. When this Mac's binding is explicit or the pair learned, this Mac's owner chooses Automatic again (which forgets what was learned) or PeerLink; when the peer's binding is explicit (`lane.peer_binding`), only the peer's owner can, and the row names the peer and its binding. Until the interface picker in Settings › Keyboard and mouse › Options lands (S18), the choice is `muster desk options --interface`.

### 4.5 Arrangement editor

- **Where.** A resizable **sheet** on the main window, over Settings › Keyboard and mouse.
- **Opening.** From the panel's mini map, "Arrange…" sends `DeskIntent.OpenArrangement{open: true}` and `OpenSettings{section: KEYBOARD_MOUSE}`, then raises the window. Rust creates the draft. Swift presents the sheet while `vm.desk.draft` is present, and dismissing it sends `OpenArrangement{open: false}`.
- **No new `Screen`** (desk-and-displays §8.1). A sheet keeps the Settings context, the member list and the switches one step away.
- **Size.** Minimum 640 × 440 pt, default the window's content size, resizable with the window. This fixes Flowbar's fixed 860 × 740 window with its 300 pt canvas.
- **The draft lives in app-core,** so closing and reopening the window keeps it. Flowbar rebuilt its hosting controller and discarded the draft.

**Canvas.**
- Rust supplies every tile's rect in desk points, the extent, its `color_slot`, `this_mac`, `online` and `pointer_here`.
- Swift scales the extent to fit the canvas with 24 pt padding. Scaling is presentation (desk-and-displays §8.3).
- Each tile shows:
  - the display name, plus a Mac name label on the Mac's largest tile;
  - an identity-coloured 1.5 pt stroke and a 14% (light) or 16% (dark) fill;
  - "This Mac" as a filled `accent` chip.
- Offline tiles are hatched. Paused and not-sharing tiles are dashed.

**Dragging.**
- A drag sends `DeskIntent.DragTile{device_id, panel_uuid, x, y, phase: MOVE|END, canvas_scale}` in desk points.
- During a drag Swift draws the raw drag position (presentation). Rust answers through the normal 16 ms coalesced render (`C:muster-app-core/src/lib.rs:224-277`) with snap guides and the snapped position.
- On END the snapped position becomes the draft.
- **Snap radius** is 8 **screen** points, converted to desk points with `canvas_scale`. Flowbar used a fixed 100 desk points.

**Issues.** Rust validates live, and issues appear under the canvas while dragging, not only after Apply:
- overlap;
- a Mac that touches no other Mac, so the pointer cannot reach it;
- a tile whose size no longer matches its Mac's inventory.

Each issue is `DraftIssue{tile_keys, text, tone}` and highlights its tiles.

**Inspector** (right column, 200 pt):
- the selected tile's Mac and display;
- X and Y fields in desk points, which send `DragTile{phase: END}`;
- the Rust adjacency sentence: "Right of Mac-A · Studio Display, top edges aligned".

Hint text is never greyed by `.disabled`. Flowbar greyed its own hint.

**Toolbar and footer:**
- "Auto Arrange" (Rust arranger)
- "Revert" (back to the applied layout)
- "Cancel" (discard and close)
- "Apply" (primary). It is enabled by `draft.can_apply`; when disabled, Rust's reason is shown beside it.

**Keyboard.**
- Tab moves between tiles in Rust order.
- Arrow keys nudge the selected tile by 1 desk point, ⇧-arrow by 10. Each nudge is `DragTile{END}`.
- Return applies. Esc cancels.

**Conflict.** If another Mac publishes a newer layout while the draft is open, Rust shows a banner: "Mac-B changed the arrangement · Load Theirs · Apply Mine" (`DeskIntent.LoadTheirs` or `ApplyLayout{force: true}`). The layout is last-writer-wins on `(lamport, author)` (desk-and-displays §5.10), so "Apply Mine" just publishes a newer revision.

**Who may edit.** Any member Mac, meaning a Mac this Mac holds an entry for; layout and run frames from other Macs are ignored (desk-and-displays §4.1). The layout is never an authorization input, and `author` in `(lamport, author)` is an unauthenticated tie-break (desk-and-displays §5.10).

**Replugged displays return to where they were applied.** Apply also records an `applied` layer in the replicated layout. Automatic re-arranges keep it, so a display that is unplugged and plugged back in returns to its applied place on every member, as in Flowbar (desk-and-displays §5.10).

### 4.6 Editing while sharing

- **The editor works while input is streaming.** Apply publishes a new revision at once. A stream already admitted keeps the revision it was admitted under until it leaves, so a pointer currently on another Mac stays on that display, at the same display-local position. The new arrangement applies from the next crossing (desk-and-displays §5.10).
- **Apply never pauses sharing.** This fixes Flowbar's "Apply pauses sharing; editing is impossible while sharing".
- **The tile under the pointer** shows the pointer glyph. If the person drags that tile, Rust adds an info issue (`TONE_PLAIN`): "The pointer is on this display now; the new edges apply to your next move."
- **Disconnected members** can still be arranged. Their tiles come from their last cached inventory (a connected member's come only from the inventory sent on the current link, desk-and-displays §4.6), and Apply is allowed, so Flowbar's "dragging works while disconnected but Apply does not" goes away. Arranging one's own Mac's inventory needs nothing remote.
- **Put one Mac beside another** (ADR 0451; not built yet). A Mac tile's menu offers "Put Mac-B on the Right of Mac-A", and the same for left, above and below, for any Mac and any side. It sends `DeskRequest.place`, the same request as `muster desk place`: one step, no drag and no Apply, and every Mac shows the result at once. The automatic placement of two Macs that meet is only a starting point (desk-and-displays §5.10); this action and dragging both change it, and later display changes keep what the person chose.

### 4.7 When a brightness slider applies

Rust sets `MonitorRow.apply` and the preview interval per display. Swift never decides from the method.

| Display | `apply` | While dragging | On release | Verified |
|---|---|---|---|---|
| This Mac, DisplayServices | CONTINUOUS | `SetLevel{key, percent, phase: PREVIEW}` every `preview_interval_ms` (Rust: 50 ms), latest wins. Not recorded and not verified. | `SetLevel{phase: COMMIT}` → record, write, verify | yes |
| This Mac, software (gamma scale) | CONTINUOUS | same | same | yes (peak-ratio check, desk-and-displays §7.2) |
| This Mac, DDC/CI | ON_RELEASE | the thumb moves, nothing is sent | COMMIT. ≥ 250 ms between writes per display (desk-and-displays §7.2–7.3; ADR 0223). | read-back |
| Another Mac (any method) | ON_RELEASE | nothing is sent | one `SetLevel` RPC per release, routed by `Envelope.target` | by the target |

**Write states** (`MonitorRow.write`):
- **PENDING.** The thumb shows `target_percent`, and a 12 pt pending glyph appears.
- **DEFERRED.** DDC is in its quiet window: lock, unlock, wake, a reconfiguration, or a cover (desk-and-displays §7.3). The detail reads "Applies when the displays settle" (`TONE_PROGRESS`), and the newest value wins.
- **FAILED.** The thumb **returns to `applied_percent`** and the row shows "Couldn't change brightness" with "Try Again" (`TONE_FAILED`). An attention row is added if the panel was closed when it failed.
- **STALE** (a DDC value read more than 60 s ago with no Refresh). Settings shows "Last read 3 min ago · Refresh". The panel shows nothing extra.

**Blocked rows** (`MonitorRow.block` ≠ NONE). The slider is disabled, and Rust's `state_text` replaces the percent:

| Block | Text |
|---|---|
| LOCKED | "Mac-C is locked". The requester's block mirrors the target's refusal: a remote `set_level` on a locked target is refused with `REFUSED_LOCKED`, never queued (desk-and-displays §7.7). A release that races the lock shows FAILED with this text. |
| COVERED, LOCKED_USE, BLACKOUT | "Covered by Muster" |
| ASLEEP | "Display is asleep" |
| NO_CONTROL | "Brightness can't be changed" |
| NOT_GRANTED | "Mac-B doesn't allow this" |
| OFFLINE | "Mac-B is offline" |

A raised cover means the Mac is unavailable. The cover always wins, and musterd issues no display writes under it (desk-and-displays §7.4).

**From the latency-first proposal.** After 3 DDC failures in 10 min on one display, Rust switches that display to software dimming. The row's detail reads "Using software dimming — the display stopped answering". Settings › Displays has the per-display switch "Use DDC/CI for this display" (from the spatial UI proposal), which sends `MonitorsIntent.SetDdc{key, enabled}` and turning it back on retries.

**Keyboard.** A focused slider steps ±5% per arrow key press, and each step is a COMMIT. Rust's latest-wins queue and DDC spacing absorb bursts.

**A stuck display never freezes the others.** DDC runs on its own worker thread in the helper with a per-operation deadline; a hung helper is killed and restarted, and its rows report FAILED (desk-and-displays §7.2). Built-in and software rows keep working meanwhile.

### 4.8 Dim all and Restore

**Who is included.** This Mac, plus each member whose grant **for this Mac** includes Displays and that advertises `monitors.v1` (desk-and-displays §4.1). app-core computes the set from `KnownHost.services` and the grants, names it, and sends it as `dim_desk{targets}`. Each target still authorizes the requester, and one with no grant answers `NOT_GRANTED` (desk-and-displays §7.5).

**Dim all** (`monitors.dim_all`):
- **First use** shows a confirmation sheet on the panel (`PanelAction.confirm`), with Rust text: "Dim 5 displays on 3 Macs? Restore Brightness or the release chord on this Mac brings them back." The chord restores the dim this Mac requested (input-spec R90, desk-and-displays §7.5). It has a "Don't ask again" checkbox (`offer_dont_ask`).
- Rust stores "don't ask" in musterd's kv as `monitors.ask_before_dim` (`MonitorsRequest.set_ask_before_dim`), so it is per Mac and survives reinstalling the app (desk-and-displays §9).
- The order is `MonitorsIntent.DimAll{dont_ask}` → `MonitorsRequest.dim_desk{targets}` → fan-out (desk-and-displays §7.5).
- **A second dim keeps the first level.** A Mac captures its pre-dim level only when no dim is outstanding there, so dimming twice, or a dim from another Mac on top of this one, still restores the original level (desk-and-displays §7.8).
- **The newest dim owns the chord.** If another Mac dims a display after this Mac, that Mac becomes the dim's requester, and this Mac's release chord no longer restores it. Restore Brightness still does.

**Restore** (`monitors.restore_all`):
- **Never disabled locally**, never confirmed, never refused locally (desk-and-displays §7.5).
- **It undoes every outstanding dim**, whoever requested it. Only the release chord limits itself to dims this Mac requested.
- **On another Mac** it is allowed when this Mac holds Displays there, or when this Mac requested the outstanding dim it undoes, even after Displays was revoked (desk-and-displays §6.7, §7.7).
- It also appears in the right-click menu while any Mac in the group holds a dim record.
- `muster monitors restore` (the `muster-cli` binary) is the terminal path, added in slice S13 (`desk-plan.md`).

**Results.** An outcome strip appears under the two buttons: one line per Mac, in Rust order, each with a glyph and tone.

```
This Mac   2 displays off                                ✓
Mac-B      Dimmed with software — DDC is busy            ✓
Mac-C      Locked — not dimmed                [Retry]    !
```

- Targets apply dim and restore requests in arrival order. `DeskDimResult.id` only correlates a result with its request; nobody compares ids.
- Rust rolls up the outcomes per display: `HardwareZero | SoftwareBlack | SoftwareBlackUnverified | Unavailable | Deferred | Refused`, and for Restore `Restored | RestoreUnverified | Unchanged | Deferred`. The result is one `MacOutcome{code, tone, text, retry}` per Mac.
- Any Mac with tone FAILED also gets a `DIM_RESULT` attention row, which adds the PROBLEM badge.
- **Retry** re-sends only to the Macs that failed. A Mac that is already dimmed is not re-captured, so its saved level is kept.
- The strip clears on the next Dim or Restore, or after a Restore whose outcomes are all final, once the panel has been seen open. Flowbar computed these results and never showed them (`UniversalController.swift:88`).

**Locked Macs** (desk-and-displays §6.4, §7.5). A locked target refuses a remote Dim with outcome "Locked — not dimmed". On Restore, a locked target restores its built-in (DisplayServices) and software (gamma) displays at once, and only DDC displays wait for unlock: "Locked — DDC displays restore when unlocked" (`TONE_PROGRESS`). Under a Locked Use cover the whole restore is deferred and applied after the release. Restore of this Mac's own displays is never deferred by a lock elsewhere.

**Focus and announcement** (from the spatial UI proposal).
- After Dim all returns, Rust sets `MenuBarView.focus = FOCUS_RESTORE` and `announce` ("Displays dimmed on 2 of 3 Macs. Restore Brightness is selected.").
- The panel stays open, focuses Restore and posts the announcement (§11.1).
- A person who dimmed this Mac's own displays can press Return to restore, without seeing the screen.
- Dim uses hardware zero first, which most Apple panels still show faintly. Software black is the fallback (desk-and-displays §7.5).

### 4.9 Display disconnect and reconnect

**Disconnect** is on this Mac only: the panel row's "…" menu, and Settings › Displays.
- "Disconnect…" asks for confirmation (Rust text): "Disconnect Studio Display? It turns off as if unplugged until you reconnect it here or restart this Mac."
- It sends `MonitorsIntent.Disconnect{key}`.
- **The last display.** If disconnecting would leave no active display, Rust disables the action with the reason "Keep at least one display connected". musterd also re-checks immediately before the call (desk-and-displays §7.6).

**Reconnect.**
- Disconnected displays are listed under "Disconnected" in the panel's This Mac group and in Settings, each with "Reconnect".
- **Failure.** A failed reconnect gives a `RECONNECT_FAILED` attention row: "Couldn't reconnect Studio Display", with "Try Again" and "Forget".
- **Forget** removes it from Muster's list only. It needs no confirmation, because the display reappears if plugged in.
- **Keying.** The list is keyed by display UUID and survives restarts (desk-and-displays §7.1). Flowbar keyed it by display ID.

**Physical reconfiguration** (unplug, wake). Rows appear and disappear without animation when Reduce Motion is on (a 150 ms fade otherwise). A display that holds a dim record and disappears keeps its record. Rust re-applies or restores when it returns and has settled.

### 4.10 Permission repair

Every permission is a typed `PermissionRow{kind, state, holder, holder_path, needed_for, required, fixes}` from Rust. Rust reads and re-checks every state; Swift renders and never infers (desk-and-displays §3, §8.2).

| Permission | Holder (who must be enabled) | Required when | Fixes, in order | After the fix |
|---|---|---|---|---|
| Accessibility | **musterd** (`DesktopSetupView.swift:62-64`; signed `dev.linsheng.musterd`, `MA:project.yml:105`). The adapter runs inside musterd (input-spec R6); there is no input helper. input-spec R102 expects the bundle's identity; device steps A1/D1 record what the pane shows (desk-and-displays §14 item 18). | Keyboard and mouse is on, or the existing Remote and agent control need it | "Request Access" (existing `device_request_accessibility`, `muster.proto:83`); "Open Accessibility Settings"; the holder path with "Copy" and the text "Add musterd with ＋ if it isn't listed" | Rust re-reads on `MenuPanel{open}`, on app foreground, and when musterd's adapter reports a change. Sharing starts by itself if the switch is on. |
| Input Monitoring | **Unknown until device steps A1 and D1** (input-spec OPEN-7; desk-and-displays §3). Rust reports it once measured. | Keyboard and mouse is on **and** Rust reports `MISSING`. The row is hidden while the state is unknown. | "Request Access" (`device_request_input_monitoring = 348`, desk-and-displays §4.4); "Open Input Monitoring Settings" | as above |
| Post Event (injection) | **musterd** (input-spec R102–R103); macOS lists it in the Accessibility pane | Keyboard and mouse is on **and** `DeviceState.post_event = 23` is not granted. Without it this Mac cannot be driven, and its member line says so (R105). | "Request Access" (`DeskRequest.request_permission`); "Open Accessibility Settings" | as above |
| Screen Recording | **Muster.app's bundle** (ADR 0125; `DesktopSetupView.swift:72-81`) | Remote desktop hosting is on. Neither keyboard-and-mouse sharing nor Displays needs it. | "Open Screen Recording Settings", then, once the person returns, "Restart Service" | macOS caches the check inside the process, so only a restart reveals the new state. Rust shows `RESTART_REQUIRED` after the settings pane was opened from this row, until the restart. |

- **Keyboard and mouse is on** in this table means sharing on **and** at least one Mac shared (ADR 0450; ADR 0455: `enabled && any(grant.share)`). Sharing is on by default, so a fresh Mac without Accessibility reads `UNAVAILABLE`/`ADAPTER_DOWN`; it shows no permission row and no PROBLEM badge until a Mac is shared.
- **Settings links.** Rust, not Swift, picks the pane. For the `open_settings` fix, app-core chooses an `x-apple.systempreferences:` URL from `kind` (`Privacy_Accessibility` for Accessibility and Post Event, `Privacy_ListenEvent`, `Privacy_ScreenCapture`), as `file_guard.rs` `settings_url()` does, and emits the existing `OpenUrl` effect. It also records that the pane was opened, which the `RESTART_REQUIRED` rule above needs.
- **Wording.** "Enable musterd", never "Enable Muster". The existing Settings copy "Enable Muster under … Accessibility" (`NetworkScreens.swift:895`) is corrected in the same slice, since the entry is musterd's.
- **Only what is needed.** A permission that no enabled feature needs is never shown as a problem. Flowbar showed "Open Accessibility settings" even when granted.

### 4.11 Emergency release hint

- **The chord** is Rust's `DeskView.release_chord` display text: ⌃⌥⇧X, the same as Remote (`MA:Sources/MusterCore/Input/RemoteKeys.swift:14-19`). It is the only release chord (owner decision 11; input-spec OPEN-6 resolved, Q4); ⌃⌥⌘Esc is not one. The adapter honours it while it suppresses input, even if Rust is stuck (input-spec R88). It returns input home, stops sharing on the desk without automatic resume, and **restores the desk-wide dim this Mac requested**, unless a newer dim from another Mac replaced it (input-spec R90; desk-and-displays §5.6 rule 3, §7.5). The chord acts only while this Mac is sending: on a Mac that is Home or locked it is an ordinary key press (input-spec R88), so recovery there is Restore Brightness or `muster monitors restore`.
- **Where the hint appears:**
  1. **Panel, while SENDING or POINTING:** "Controlling Mac-B · Press ⌃⌥⇧X to return." (`release_hint`). This is on the source Mac, whose menu bar stays visible.
  2. **Settings › Keyboard and mouse,** always, in the "Release" row.

  The Mac being driven shows no banner of its own (owner decision, 2026-12-10; ADR 0429 §3).
- **Other shortcuts.** While this Mac sends, every key except the release chord goes to the Mac being driven (input-spec R88). The design makes no claim that other shortcuts stay local; Settings lists only the active release chord (`DeskView.release_chords`).

### 4.12 What Quit means

- **"Quit Muster"** (panel footer, right-click menu, app menu ⌘Q) quits **the app**: the window, the panel, the status item, and Keep Awake's `caffeinate` child (ADR 0084 ties it to the app's pid).
- **musterd keeps running.** Keyboard-and-mouse sharing, hardware brightness and **software dimming** continue. The display helper is musterd's, so software dimming survives the app (fixes Flowbar's loss of software dims on quit).
- **The footer caption** appears when `quit_keeps_sharing` is true (sharing is enabled and at least one Mac is shared, since sharing is on by default, ADR 0450, ADR 0455): "Keyboard and mouse sharing continues" (Rust `quit_caption`).
- **Holding ⌥** turns the item into **"Pause Sharing and Quit"** (from the spatial UI proposal). It sends `SetEnabled{false}`, waits for Rust's acknowledgement (at most 1 s), then terminates. Like any Pause, it also stops the clipboard in both directions (§4.2).
- **Remote capture.** The one piece of desk state tied to the app is the held Remote capture request (§4.2). It ends with the app, so quitting never leaves this Mac's edges solid.
- **Stopping musterd** is not offered here. The existing Settings › This device restart path remains.
- **After Quit** the status item disappears. Opening Muster from the Dock or Spotlight restores both (ADR 0185 reopen forwarding unchanged).

---

## 5. Main window and Settings integration

### 5.1 New Settings pages

- **Settings › Keyboard and mouse** (`keyboard` SF Symbol) and **Settings › Displays** (`display.2`) are new categories in the Settings list (`NetworkScreens.swift:568-608`). They come after "This device" and before "Integrations".
- **Visibility** is gated by `vm.desk.supported` and `vm.monitors.supported`. Rust sets these with the FileGuard gate `cfg!(target_os = "macos") && !state.embedded` (`C:muster-app-core/src/update/file_guard.rs:1061`). The pattern is the same as `FileProtectionSettings.shows` (`NetworkScreens.swift:602-608`). iOS, Android, HarmonyOS and Windows never show them.
- **The selected category becomes Rust state.**
  - **Today.** The selection is Swift `@State private var category` (`NetworkScreens.swift:566`). Titles are already localized through `Category.title` (`:577-587`).
  - **New.** `Intent.open_settings = 374` (`OpenSettings{section}`) navigates to `Screen.SETTINGS` and sets `ViewModel.settings_section = 373` (enum `SettingsSection`). The Settings list binds its selection to `vm.settings_section` and sends `OpenSettings` on change. `SETTINGS_SECTION_UNSPECIFIED = 0` means "no page chosen": macOS renders it as General, as `category ?? .general` does today (`:633`, `:976`); iOS renders it as the category list, and its Back button sends `OpenSettings{UNSPECIFIED}`.
  - **Why.** The panel, attention rows ("Fix…", "Manage…", "Allow Over Relay…") and the right-click menu must deep-link to a page in the same window. The change is for deep-linking, not localization. The existing visibility rules move unchanged. The slice also builds the iOS app (plan block X+ios), because `NetworkScreens.swift` compiles there.
- **Access to this device** (`NetworkScreens.swift:986-998`) shows desk grants read-only, with "Manage…" (§4.4).
- **Settings › Members.** Under each macOS member, the existing `DeviceControlTiles` row (ADR 0212, `NetworkScreens.swift:1004-1031`) gets a third tile, "Keyboard and mouse". It shows that member's Rust `summary` line and "Manage…". The private `DeviceControlTile` (`:1033`) becomes `internal` and is reused (§8).

### 5.2 Settings › General additions

| Row | Storage | Default | Note |
|---|---|---|---|
| Show Muster in the menu bar | Swift `@AppStorage("menuBarShown")`, reported in `MenuPanel{status_item_shown}` | on | §2.2. A presentation preference (ADR 0084 precedent). |
| Open Muster at login | musterd: `Intent.set_open_at_login = 375` → `Request.desktop_app = 350` `DesktopAppRequest{open_at_login}`, projected as `DeviceState.open_app_at_login = 24`; kv `app.open_at_login` | on (D4) | §5.5. It lives in musterd because musterd launches the app. |
| Keep Awake / Keep Screen On | the existing `@AppStorage` keys (`KeepAwakePreference.enabledKey/displayKey`, `MA:Sources/MusterUI/KeepAwake.swift:61-62`) | unchanged | A mirror of the app menu toggles (§5.4), built in slice S17. The toggles reuse the catalog keys "Keep Awake" and "Keep Screen On", call `Caffeinate.shared.apply()` on change as `KeepAwakeCommands` does (`KeepAwake.swift:68-75`), and are `#if os(macOS)`. The General page body is `generalSettings` (`NetworkScreens.swift:681`). |

### 5.3 The main window itself

- **No new `Screen`**, so the exhaustive switches in `MusterRootView.swift:217-238` and `MusterModel.swift:252-386` gain no arm. Other shells see unknown fields only.
- **Window lifecycle and the panel's feed.** The window's `scenePhase` still reports `Lifecycle` (`MusterRootView.swift:62`). Closing the window can report Background, which clears `catalog_watches` (`shell.rs:231`). The panel therefore relies on the ambient feed (§9.5), not on the window's watches.
- **Setup stays in the window.** The panel's setup card only opens the window (§3.3).
- **One main window.** File › New Window would create more main windows on the same `MusterModel`, and each window's `scenePhase` drives `core.lifecycle`, so one window's Background could clear the watches another still shows. The item is removed (`CommandGroup(replacing: .newItem)`, as `MusterDev/main.swift:77` does; owner decision 12, Q14), in slice S17.

### 5.4 Keep Awake placement against ADR 0084

- **Stays in the app menu.** Keep Awake keeps the place the owner asked for (`KeepAwake.swift:66-77`; ADR 0084 Decision), and is mirrored in Settings › General.
- **Not in the panel.** D4 lists the panel's contents, and Keep Awake is not among them. Keep Awake is also tied to the app's pid, whereas the panel's other switches control musterd state that outlives the app. Putting it next to them would suggest it continues after Quit, which it does not.
- **Slice S19's ADR (0439) extends ADR 0084 on two points:**
  1. ADR 0084 rejected a status item because "The app has none today" (`docs/adr/0084-keep-awake-menu.md:58-59`). This is no longer true. The extension records why Keep Awake still stays out of the status item: the panel's scope (D4) and the pid coupling.
  2. Muster.app now opens at login (§5.5). Keep Awake is on by default (`KeepAwake.swift:61`), so `caffeinate` runs from login whenever the person has not turned it off. The owner accepted this default (decision 12, Q5).

### 5.5 Launch at login

**Mechanism: musterd hands the app a login launch.** This honours ADR 0405, which says "Do not register the GUI app as a login item" (`docs/adr/0405-macos-launchagent-local-install-and-autostart.md:16`).

- **Trigger.** musterd already starts at login from the system LaunchAgent (ADR 0227/0405). After it sees the console session finish logging in (`session_signals`, desk-and-displays §8.5), it runs, once:

  `/usr/bin/open -n -g -a <bundle> --args --launched-at-login`

  It uses the same `this_app()` resolution as ADR 0185's hand-off (`C:muster-platform/src/macos/handoff.rs:228`), through a `launch()` variant (`:393`) that waits for `open` off the main thread and returns its exit status. A plain `open` would resolve to musterd's own Launch Services record (ADR 0185).
- **Guard.** The launch happens at most once per console login session (desk-and-displays §8.5).
  - musterd requires the Aqua session and console login done, and skips the launch if the setting is off or an app process already runs (`app_pid`, `handoff.rs:420`).
  - `app.login_launched = {audit session id}` is written in musterd's kv once the first check after login has run, whatever its outcome: launched, setting off, app already running, or the 60 s retry window expired. A later check in the same session, such as after a `KeepAlive` restart of musterd, therefore never opens an app the person quit or opens one late.
  - It retries for up to 60 s while Launch Services refuses, re-checking `app_pid` before every retry.
- **One launch at a time.** The login path and ADR 0185's hand-off share one `STARTING` slot (`{ urls, reopen_pending, windowless }`). A Dock click during the windowless login launch, or during the `PROCESS_NOT_READY` branch (`handoff.rs:271-276`), is queued and forwarded once the app is ready, never dropped, so the person gets one app with one window.
- **No window at login.** The app sees `--launched-at-login`; the flag parser is `MA:Sources/MusterUI/LaunchOptions.swift`, so it is testable under `swift test`.
  - On macOS 15 and later: the `WindowGroup` uses `.defaultLaunchBehavior(.suppressed)` when the flag is present.
  - On macOS 14 (the deployment target, `MA:project.yml:10`): the delegate closes the initial window before it is ordered front.

  Device test T4 checks both, including that no window flashes. If the start ends at the setup gate or fails, the app opens the main window, because the gate needs the person (§2.1; a T4 sub-case).
- **Effect.** The status item, the ambient feed and Keep Awake start at login. The main window opens only when the person opens Muster.
- **ADR 0185 is extended.** `aevt/oapp` stays unhandled (`docs/adr/0185-the-daemon-hands-launch-requests-to-the-app.md:85-86`) and URLs forward as before. Slice S19 (ADR 0439) adds the login launch as a third path in the same module and changes the reopen rule: a reopen during a windowless launch or before the app is ready is queued, not dropped.

**Rejected unless device test T3 passes: `SMAppService.mainApp`** (desk-and-displays §8.5, fallback).
- **Concerns.**
  - It contradicts ADR 0405:16.
  - Launch Services may resolve the login launch to musterd's record (ADR 0185 Context), which would hand it back through `open -n` and show a window.
  - It shows Muster in System Settings › Login Items as a second, separately switchable entry next to the musterd agent.
- **If T3 shows a clean, windowless launch,** slice S19's ADR may choose it instead, and must then say explicitly that it supersedes ADR 0405:16.

---

## 6. ASCII wireframes

Glyph key: `[M]` Muster mark · `◌` working (static ring; the clock ticks) · `●` presence online · `○` offline · `◐` reconnecting · `!` failed · `?` needs you · `⇄` sharing request · `▭` display · `▸`/`▾` disclosure · `↗` pointer · `( ●)` switch on · `(○ )` switch off · `[ … ]` button. All text is illustrative English; Rust supplies every non-static string.

### 6.1 Panel: default (nothing needs you, sharing ready)

```
+------------------------------------------------------------+
| [M] Muster                                      [Open ⌘O]  |
|     2 working · Keyboard and mouse ready                   |
+------------------------------------------------------------+
| Sessions                                      All devices  |
|  ◌  Refactor shell lifecycle          Working · 4:12 · 3.4k |
|     Claude Code · Mac-B                                    |
|  ◌  Fix DDC quiet window              Working · 0:38       |
|     Codex · This Mac                                       |
|------------------------------------------------------------|
| Keyboard and mouse                         This Mac  ( ●)  |
|  ✓  Ready · Move the pointer past an edge to switch Macs   |
|  +------------------------------------------------------+  |
|  | [ Mac-A ↗ ][  Mac-B  ]                    [mini]    |  |  56 pt mini map
|  +------------------------------------------------------+  |
|  ●  Mac-B                                    Both ways     |
|  ●  Mac-C               Waiting for Mac-C to allow         |
|------------------------------------------------------------|
| Displays                              This Mac and 1 Mac   |
|  ▾ This Mac                                                |
|   ▭ Built-in Retina     ───────────●────────   64%    …   |
|   ▭ Studio Display      ──────●─────────────   40%    …   |
|  ▸ Mac-B · 2 displays                                      |
|  [ Dim All ]  [ Restore Brightness ]                       |
|------------------------------------------------------------|
| Devices                                      All devices   |
|  ▭  Mac-A (this Mac)                             Online    |
|  ▭  Mac-B                                        Online    |
|  ▯  iPhone                                       Offline   |
+------------------------------------------------------------+
| [⚙ Settings…]                         [Quit Muster ⌘Q]      |
|                          Keyboard and mouse sharing continues |
+------------------------------------------------------------+
  360 pt wide · height = content, ≤ min(visibleFrame − 96, 720)
```

### 6.2 Panel: attention items

```
+------------------------------------------------------------+
| [M] Muster                                      [Open ⌘O]  |
|     1 problem · 2 sessions need you · 1 working             |
+------------------------------------------------------------+
| Needs attention                                            |
|  ⇄  Mac-C wants to share keyboard and mouse       Mac-C    |
|     Allowing lets Mac-C move its pointer onto this Mac.    |
|     [ Allow… ]  [ Decline ]                                |
|   ┌ expanded after Allow… ───────────────────────────────┐ |
|   │ [x] Keyboard and mouse   use this Mac from Mac-C     │ |
|   │ [ ] Clipboard            copy here, paste there      │ |
|   │ [ ] Displays             change this Mac's brightness│ |
|   │ While this Mac is locked, Mac-C can only move its    │ |
|   │ pointer, never type.          [ Cancel ]  [ Allow ]  │ |
|   └──────────────────────────────────────────────────────┘ |
|  !  Accessibility is off for musterd             This Mac  |
|     Needed to share this keyboard and mouse.               |
|     [ Request Access ]  [ Open Settings ]                  |
|  2 more in Muster                                       >  |
|------------------------------------------------------------|
| Sessions                                      All devices  |
|  ?  Migrate roster store                     Needs you     |
|     Codex · Mac-B · Waiting for approval                   |
|  ?  Port DeskArranger tests                  Failed        |
|     Claude Code · This Mac · The last turn failed          |
|  ◌  Refactor shell lifecycle          Working · 4:12 · 3.4k |
|     Claude Code · Mac-B                                    |
|  ○  Mac-A is offline · 2 sessions unconfirmed              |
|------------------------------------------------------------|
| Keyboard and mouse                         This Mac  ( ●)  |
|  !  Waiting for Accessibility permission  [ Fix… ]         |
|  …                                                         |
+------------------------------------------------------------+
```

`?` rows never spin and show no clock (ADR 0411). "Failed" rows leave the list when the session is opened or dismissed from its "…" menu.

### 6.3 Panel: while sharing

Source Mac (this Mac drives Mac-B):

```
+------------------------------------------------------------+
| [M] Muster                                      [Open ⌘O]  |
|     Controlling Mac-B                                      |
+------------------------------------------------------------+
| Keyboard and mouse                         This Mac  ( ●)  |
|  →  Controlling Mac-B                                      |
|     Press ⌃⌥⇧X to return to this Mac.                      |
|  +------------------------------------------------------+  |
|  | [ Mac-A ]──▶[  Mac-B ↗ ]                  [mini]    |  |  arrow = active stream;
|  +------------------------------------------------------+  |  updated on stream change only
|  ●  Mac-B                                    Both ways     |
|  ●  Mac-C                                    Both ways     |
```

Target Mac (Mac-B, being driven):

```
+------------------------------------------------------------+
| [M] Muster                                      [Open ⌘O]  |
|     Mac-A is using this Mac                                |
+------------------------------------------------------------+
| Keyboard and mouse                         This Mac  ( ●)  |
|  ↘  Mac-A is using this Mac's keyboard and mouse           |
|     [ Take Back ]                                          |
|  +------------------------------------------------------+  |
|  | [ Mac-A ]──▶[  Mac-B ↗ ]                  [mini]    |  |
|  +------------------------------------------------------+  |
```

Locked target, pointer only: the status line reads "Mac-A can move the pointer here · This Mac is locked", with `TONE_PLAIN` and no Take Back. Lock-together and unlock still belong to the person at the Mac.

### 6.4 Panel: errors

```
+------------------------------------------------------------+
| [M] Muster                                      [Open ⌘O]  |
|     2 problems                                             |
+------------------------------------------------------------+
| Needs attention                                            |
|  !  Sharing stopped after repeated interruptions This Mac  |
|     macOS turned off input sharing 3 times in a minute.    |
|     [ Turn On Again ]                                      |
|  !  Dim All didn't reach Mac-C                    Mac-C    |
|     Mac-C is locked. Its displays weren't dimmed.          |
|     [ Retry ]                                              |
|------------------------------------------------------------|
| Displays                              This Mac and 2 Macs  |
|  ▾ This Mac                                                |
|   ▭ Built-in Retina     ●──────────────────     0%    …   |
|   ▭ Studio Display      ●──────────────────     0%    …   |
|     Dimmed                                                 |
|  ▸ Mac-B · 2 displays · dimmed                             |
|  ▸ Mac-C · locked                                          |
|  [ Dim All ]  [ Restore Brightness ]  ← focused, announced |
|  This Mac   2 displays off                              ✓  |
|  Mac-B      Dimmed with software — DDC is busy          ✓  |
|  Mac-C      Locked — not dimmed            [ Retry ]    !  |
+------------------------------------------------------------+
```

Service unreachable replaces the body:

```
+------------------------------------------------------------+
| [M] Muster                                      [Open ⌘O]  |
|     Service unavailable                                    |
+------------------------------------------------------------+
|  !  Can't reach Muster's service                           |
|     musterd isn't responding on this Mac. Sharing and      |
|     display control are unavailable until it restarts.     |
|     [ Restart Service ]  [ Open Muster ]                   |
+------------------------------------------------------------+
| [⚙ Settings…]                         [Quit Muster ⌘Q]      |
+------------------------------------------------------------+
```

### 6.5 Arrangement editor (sheet over Settings › Keyboard and mouse)

```
+--------------------------------------------------------------------------------------+
| Arrange Shared Macs                                          [Auto Arrange] [Revert] |
| ! Mac-B changed the arrangement 1 min ago.            [Load Theirs] [Apply Mine]     |
+------------------------------------------------------------------+-------------------+
|                                                                  | Studio Display    |
|        +-----------------+ +------------------+                  | Mac-B             |
|        |  Studio Display | |  LG UltraFine    |                  |                   |
|        |  Mac-A  ▣ This  | |  Mac-B           |                  | X  [  3008 ] pt   |
|        |  Mac         ↗  | |                  |                  | Y  [     0 ] pt   |
|        +-----------------+ +------------------+                  |                   |
|        +--------+            +--------------+                    | Right of Mac-A ·  |
|        |Built-in|            | ░ Mac-C ░░░░ |  hatched = offline | Studio Display,   |
|        | Mac-A  |            | ░ (offline) ░ |                   | top edges aligned |
|        +--------+            +--------------+                    |                   |
|            ¦ snap guide (Rust)                                   |                   |
+------------------------------------------------------------------+-------------------+
| ! Mac-C doesn't touch any other display. The pointer can't reach it.                  |
| ℹ The pointer is on Studio Display now; the new edges apply to your next move.        |
|                                                              [Cancel]   [Apply]       |
+--------------------------------------------------------------------------------------+
  min 640 × 440 pt · resizable · tiles: identity stroke + 14%/16% fill · this Mac = accent chip
```

### 6.6 Settings › Keyboard and mouse (the "Desk" page)

ADR 0455: one switch for this Mac ("Share with other Macs") and one per member ("Share with Mac-B"); no clipboard or displays switches, no "Clipboard: waiting" line and no "Send this Mac's clipboard" option. The page's new name is ADR 0436's.

```
+-------------------------------+----------------------------------------------------+
| General                       | Keyboard and mouse                                 |
| Member permissions            |                                                    |
| Access to this device         | Share with other Macs                     ( ●)     |
| Network                       | Ready · 2 Macs                                     |
| This device                   |                                                    |
| ▶ Keyboard and mouse          | +------------------------------------------------+ |
|   Displays                    | |  [ Mac-A ][ Mac-B ]   [Mac-C]     160 pt map   | |
| Integrations                  | +------------------------------------------------+ |
| File protection               |                                   [Arrange…]       |
|                               |                                                    |
|                               | Shared Macs                                        |
|                               | ● Mac-B                                            |
|                               |   Both ways                                        |
|                               |   Share with Mac-B ( ●)    Direct · 2 ms           |
|                               |                         [Remove from Shared Macs…] |
|                               | ● Mac-C                                            |
|                               |   Mac-C → this Mac: shared                         |
|                               |   This Mac → Mac-C: waiting for Mac-C to allow     |
|                               |   Share with Mac-C ( ●)                            |
|                               |                                                    |
|                               | Add a Mac                                          |
|                               |   MacBook Air added this Mac          [Add…]       |
|                               |   Mac Studio                          [Add…]       |
|                               |   Mac mini (Muster 1.6) · Needs Muster 1.7         |
|                               |                                                    |
|                               | Options                                            |
|                               |   Lock this Mac when a shared Mac locks    ( ●)    |
|                               |   Allow sharing over relay connections     (○ )    |
|                               |   Slower, and the relay can see keystroke timing.  |
|                               |                                                    |
|                               | Release                                            |
|                               |   ⌃⌥⇧X returns your keyboard and mouse to this Mac |
|                               |                                                    |
|                               | Permissions                                        |
|                               |   ✓ Accessibility · musterd                        |
|                               |   ✓ Input Monitoring (only when Rust reports it)   |
|                               |   ✓ Post Event · musterd                           |
+-------------------------------+----------------------------------------------------+
```

### 6.7 Settings › Displays

```
+-------------------------------+----------------------------------------------------+
| …                             | Displays                                           |
|   Keyboard and mouse          |                                                    |
| ▶ Displays                    | This Mac                                           |
|                               |  ▭ Built-in Retina Display                         |
|                               |    Built-in · 14-inch · Main · 1512 × 982 · 120 Hz |
|                               |    Brightness  ───────────●────────  64%           |
|                               |    Control     Built-in brightness                 |
|                               |  ▭ Studio Display                                  |
|                               |    External · 27-inch · 2560 × 1440 · 60 Hz        |
|                               |    Brightness  ──────●─────────────  40%           |
|                               |    Control     DDC/CI · Last read 3 min ago        |
|                               |                [Refresh]                           |
|                               |    Use DDC/CI for this display             ( ●)    |
|                               |                         [Disconnect…]              |
|                               |  ▭ Dell U2720Q                                     |
|                               |    External · 27-inch · 1920 × 1080 · 60 Hz        |
|                               |    Brightness  ────●───────────────  30%           |
|                               |    Control     Software dimming — the display      |
|                               |                stopped answering DDC/CI            |
|                               |    Use DDC/CI for this display             (○ )    |
|                               |                                                    |
|                               | Disconnected                                       |
|                               |  ▭ LG UltraFine          [Reconnect]  [Forget]     |
|                               |                                                    |
|                               | Dim All                                            |
|                               |   Dims this Mac and Mac-B. Mac-C doesn't allow it. |
|                               |   Ask before dimming all displays         ( ●)     |
|                               |   [Dim All]  [Restore Brightness]                  |
|                               |                                                    |
|                               | Who can change these displays                      |
|                               |   Mac-B · Manage…                                  |
+-------------------------------+----------------------------------------------------+
```

The line under each display name is `MonitorRow.detail`, Rust text from the helper's kind, physical size, main flag, resolution and refresh rate. It keeps Flowbar's kind and resolution line (`DisplaySectionView.swift:171-177`).

---

## 7. Design tokens

**Status quo.** Muster's colour comes from four unconnected sources: system colours, the `AccentColor` asset, private `MusterMark` colours and ad-hoc literals. Several pairs fail 4.5:1:
- system orange on white, 2.20;
- system green on white, 2.22;
- `#4176e6`, 4.23;
- `#81858c`, 3.71;
- white on `#B5775D`, 3.64.

**New system.** One token system, `MusterTokens`, in `MA:Sources/MusterUI/DesignSystem/MusterTokens.swift`. The folder exists on `origin/main` with `TurnProgressLabel.swift`. Every new surface in this design uses only these tokens. Existing surfaces migrate as they change: ADR 0342's out-of-scope list (`docs/adr/0342-codex-typography-tokens.md:208-209`) stays untouched by this slice.

### 7.1 Colour roles

Values are sRGB hex. "IC" means the Increase Contrast accessibility setting.

| Role | Light | Dark | Light IC | Dark IC | Use |
|---|---|---|---|---|---|
| `panel` | `#F6F5F3` | `#1C1B1A` | same | same | panel and sheet background (opaque) |
| `surface` | `#FFFFFF` | `#2A2928` | same | same | cards, inline Allow form, canvas tiles' base |
| `wash` | `#EFEDEA` | `#33312F` | same | same | hover and selection, mini map and canvas background |
| `separator` | black 10% | white 12% | black 24% | white 28% | hairlines (non-text, exempt) |
| `textPrimary` | `#1C1B1A` | `#F4F2EF` | same | same | titles |
| `textSecondary` | `#57534E` | `#BDB8B1` | `#3F3B37` | `#D6D1CA` | details, section headers |
| `textTertiary` | `#6B6660` | `#A29C94` | `#4A4540` | `#C4BEB6` | empty states, captions |
| `accent` | `#965840` | `#D9967A` | `#7A4430` | `#EBB39B` | links, "This Mac" chip, selection ring |
| `onAccent` | `#FFFFFF` | `#1C1B1A` | same | same | text on `accent` |
| `accentWash` | `#F5EAE4` | `#3A2820` | same | same | selected row |
| `attention` | `#9A4A00` | `#F5A54A` | `#7A3A00` | `#FFC07A` | `TONE_ATTENTION` text and glyphs |
| `danger` | `#B3261E` | `#FF8A80` | `#8F1D17` | `#FFADA6` | `TONE_FAILED` |
| `success` | `#1D6B33` | `#6CCB8A` | `#155226` | `#8FE0A8` | `TONE_SUCCESS` |
| `progress` | `#1F5BB8` | `#8AB6FF` | `#174A96` | `#ADCBFF` | `TONE_PROGRESS` |
| `neutral` | `#5F5A54` | `#AAA49C` | `#45403B` | `#C9C3BB` | `TONE_PLAIN` glyphs |
| `attentionWash` | `#FBEFE3` | `#3A2A1A` | same | same | attention row background |
| `dangerWash` | `#FBE9E7` | `#3D1F1D` | same | same | failed row background |
| `successWash` | `#E6F4EA` | `#1C3324` | same | same | outcome strip, success |
| `progressWash` | `#E8F0FC` | `#1D2A40` | same | same | deferred or pending row |
| `identity0`–`5` | `#3F4BA8` `#0B6B6B` `#7A3B82` `#5A6620` `#5B6573` `#A03A6A` | `#9BA6FF` `#5CCFCF` `#D59BE0` `#B9C76A` `#AEB8C6` `#F28FBF` | same | same | arrangement tiles and member dots; never status |

- **Tone mapping** (`Tone` → foreground, wash):
  - PLAIN → `neutral`, none
  - ATTENTION → `attention`, `attentionWash`
  - FAILED → `danger`, `dangerWash`
  - PROGRESS → `progress`, `progressWash`
  - SUCCESS → `success`, `successWash`
- **Identity colours** are indigo, teal, plum, olive, slate and rose. They avoid the status hues (orange, red, green, blue) and the clay `accent`.
  - A Mac's slot is assigned by Rust when it is added, and persisted in musterd's store (`desk.color_slots`). Slots are reused only after a Mac is removed, so colours never shift when Macs join.
  - Tile fill is the identity colour at 14% over `surface` (light) or 16% (dark).
- **App tint.** `AccentColor` (`#A0644B` / `#B5775D`) remains the system tint for controls (switches, sliders), which need 3:1 as non-text. Text never uses the asset; text uses `accent`.

### 7.2 Computed contrast (WCAG 2.x relative luminance)

The values below were computed with a WCAG 2.x relative-luminance script that is not committed. The test in §7.6 recomputes them.

| Pair | Light | Dark | Light IC | Dark IC |
|---|---|---|---|---|
| `textPrimary` on `panel` / `surface` / `wash` | 15.78 / 17.20 / 14.72 | 15.39 / 12.99 / 11.59 | same | same |
| `textSecondary` on `panel` / `surface` / `wash` | 7.00 / 7.63 / 6.53 | 8.73 / 7.37 / 6.57 | 10.19 / 11.10 / 9.50 | 11.33 / 9.56 / 8.53 |
| `textTertiary` on `panel` / `surface` / `wash` | 5.22 / 5.68 / **4.86** | 6.32 / 5.34 / **4.76** | 8.70 / 9.47 / 8.11 | 9.33 / 7.87 / 7.02 |
| `accent` on `panel` / `surface` / `wash` | 5.12 / 5.58 / 4.77 | 7.04 / 5.94 / 5.30 | 7.15 / 7.79 / 6.66 | 9.38 / 7.92 / 7.07 |
| `onAccent` on `accent` | **5.58** | 7.04 | 7.79 | 9.38 |
| `attention` on `panel` / `wash` / `attentionWash` | 5.75 / 5.36 / 5.53 | 8.49 / 6.39 / 6.79 | 7.92 / 7.39 / — | 10.71 / 8.06 / — |
| `danger` on `panel` / `wash` / `dangerWash` | 6.00 / 5.59 / 5.58 | 7.53 / 5.67 / 6.51 | 8.18 / 7.63 / — | 9.65 / 7.27 / — |
| `success` on `panel` / `wash` / `successWash` | 6.02 / 5.61 / 5.77 | 8.64 / 6.51 / 6.81 | 8.50 / 7.93 / — | 10.97 / 8.26 / — |
| `progress` on `panel` / `wash` / `progressWash` | 5.94 / 5.54 / 5.64 | 8.37 / 6.30 / 7.01 | 7.85 / 7.32 / — | 10.45 / 7.87 / — |
| `neutral` on `panel` / `wash` | 6.26 / 5.84 | 6.96 / 5.24 | 9.40 / 8.77 | 9.83 / 7.41 |
| `textSecondary` on each status wash (min) | 6.51 | 6.88 | — | — |
| `textPrimary` / `textSecondary` on tile fill (min) | 13.84 / 6.14 | 9.16 / 5.19 | — | — |
| identity stroke on `wash`, non-text ≥ 3:1 (min) | 5.06 | 5.73 | — | — |

Every text pair is at least 4.5:1, and every non-text identity stroke is at least 3:1. The tightest are `textTertiary` on `wash` (4.86 light, 4.76 dark) and `accent` on `wash` (4.77 light). `textTertiary` is therefore allowed only on `panel` and `surface` by lint (§7.6). An earlier dark tile fill of 26% gave `textSecondary` only 4.10–4.41, which is why the dark fill is 16%.

### 7.3 Spacing, radius, sizes

| Token | Value (pt) | Use |
|---|---|---|
| `space.xxs` | 2 | glyph-to-badge offset |
| `space.xs` | 4 | label-to-detail gap; panel top offset from the status button |
| `space.s` | 6 | between rows (ADR 0106) |
| `space.m` | 8 | inside rows; screen-edge clamp |
| `space.l` | 12 | panel horizontal padding; between sections |
| `space.xl` | 16 | sheet padding |
| `space.xxl` | 24 | canvas padding |
| `radius.s` | 4 | chips, badges, outcome glyph wells |
| `radius.m` | 8 | rows (hover and selection), buttons, mini map, tiles |
| `radius.l` | 12 | panel window, sheets, cards |
| `icon.glyphBox` | 16 | row glyphs (ADR 0106) |
| `icon.inline` | 12 | state glyphs (pending, failed) |
| `icon.control` | 13 | glyphs inside buttons (matches `ChatFont.control` 13 pt) |
| `icon.menuBar` | 18 | status item canvas (§2.3) |
| `hit.min` | 24 × 24 | minimum target for any control in the panel |
| `panel.width` | 360 | |
| `panel.maxHeight` | `min(visibleFrame.height − 96, 720)` | |
| `miniMap.height` | 56 | panel; 160 in Settings |

### 7.4 Type ramp (reuses `ChatFont`, `MA:Sources/MusterUI/ChatStyle.swift:203-240`)

| Panel role | `ChatFont` | Size / line | Colour |
|---|---|---|---|
| Header title "Muster" | `sessionTitle` | 13 medium / 18.6 | `textPrimary` |
| Header summary, status lines | `secondary` | 13 / 18.6 | tone or `textSecondary` |
| Section header | `caption`, semibold | 12 / 16 | `textSecondary` |
| Scope label | `badge` | 11 / 14 | `textTertiary` |
| Row title | `control` | 13 / 18 | `textPrimary` |
| Row detail, origin, hint | `caption` | 12 / 16 | `textSecondary` or tone |
| Percent, timers, ms | `caption` + `.monospacedDigit()` | 12 / 16 | `textSecondary` |
| Chips ("This Mac", "Both ways") | `badge` | 11 / 14 | role colour |
| Settings page title | `screenTitle` | 18 semibold / 24 | `textPrimary` |
| Turn progress | `TurnProgressLabel` (ADR 0411) | inherits `caption` | `textSecondary` |

`ChatFont.micro` (10 pt, `:211`) is **not** used. Han glyphs at 10 pt are below a comfortable reading size.

### 7.5 Swift shape

```swift
// MA:Sources/MusterUI/DesignSystem/MusterTokens.swift
public enum MusterColorRole: CaseIterable {
    case panel, surface, wash, separator, textPrimary, textSecondary, textTertiary,
         accent, onAccent, accentWash, attention, danger, success, progress, neutral,
         attentionWash, dangerWash, successWash, progressWash,
         identity0, identity1, identity2, identity3, identity4, identity5
}
public struct MusterColorValue { let light, dark, lightIC, darkIC: UInt32; let alpha: Double }
public enum MusterTokens {
    public static func value(_ role: MusterColorRole) -> MusterColorValue   // the table in §7.1
    public static func color(_ role: MusterColorRole) -> Color             // dynamic NSColor/UIColor provider
    public static func tone(_ tone: Muster_App_Tone) -> (fg: MusterColorRole, wash: MusterColorRole?)
    public static func identity(_ slot: UInt32) -> MusterColorRole          // slot % 6
    /// Text pairs that must pass 4.5:1 in all four appearances; non-text pairs 3:1.
    public static let textPairs: [(MusterColorRole, MusterColorRole)]
    public static let nonTextPairs: [(MusterColorRole, MusterColorRole)]
}
public enum MusterSpace { public static let xxs = 2.0, xs = 4.0, s = 6.0, m = 8.0, l = 12.0, xl = 16.0, xxl = 24.0 }
public enum MusterRadius { public static let s = 4.0, m = 8.0, l = 12.0 }
public enum MusterIcon { public static let glyphBox = 16.0, inline = 12.0, control = 13.0, menuBar = 18.0, minHit = 24.0 }
```

- **Appearance.** Under `#if os(macOS)`, the dynamic colour reads `NSAppearance.currentDrawing().bestMatch(from: [.aqua, .darkAqua, .accessibilityHighContrastAqua, .accessibilityHighContrastDarkAqua])`. The `#else` arm reads `UITraitCollection` (`userInterfaceStyle` and `accessibilityContrast`).
- **Gating.** The file compiles on iOS too, so slices that change it run the iOS build (plan block X+ios). Tokens are cross-platform; only the panel is macOS-only.
- **Primary buttons.** `MusterPrimaryButtonStyle` (`DesignSystem/MusterPrimaryButtonStyle.swift`) fills `accent` and draws the label in `onAccent` in all four appearances, with pressed and disabled states from pairs listed in `textPairs`. It does not use `.borderedProminent`, whose system label and inactive-window rendering ignore the tokens. It exposes its (label, fill) pair so tests need no pixels. `AccentColor` stays only for switches and sliders.

### 7.6 Contrast test and lint

- **`MA:Tests/MusterCoreTests/MusterTokensTests.swift`.** The test target already depends on MusterUI (`MA:Package.swift:78`).
  - It computes WCAG relative luminance from the hex table, with no rendering, for every pair in `textPairs` and `nonTextPairs`, in all four appearances. Thresholds are 4.5 and 3.0.
  - It asserts that every `Muster_App_Tone` case maps to a foreground that appears in `textPairs` against `panel`, `surface` and its wash.
  - It asserts that identity slots never equal a status role's value.
  - It asserts that every `ActionRole`'s (label, fill) pair, including PRIMARY's (`onAccent`, `accent`), is in `textPairs`.
- **`scripts/check-design-tokens.py`** runs next to `check-i18n.py` (`scripts/check-i18n.py` on `origin/main`). Its scope is the folders `MA:Sources/MusterUI/MenuBar/`, `Desk/`, `Monitors/` and `DesignSystem/`, plus any new top-level file listed by exact name. It matches by directory, not by filename prefix, so the existing `Desktop*.swift` files, which use `.secondary` and `.red`, stay out of scope. In scope it rejects:
  - `Color(red:`, `Color(hex`, `Color(.sRGB`;
  - `.orange`, `.green`, `.red`, `.blue`, `.yellow`, `.gray`, `.secondary` as foreground styles;
  - `Color("` (asset lookups);
  - `.borderedProminent`;
  - `textTertiary` placed on `wash`.

  The literal hex values are allowed only in `MusterTokens.swift`.

---

## 8. Components to build or reuse

| Component | Build or reuse | Where | Notes |
|---|---|---|---|
| `StatusItemController` | build | `MA:Apps/macOS/StatusItemController.swift` | AppKit glue only: owns the `NSStatusItem`, installs the glyphs from `StatusGlyphs`, the right-click menu, the left-click toggle and the pre-core states (§2.1). It observes `model.vm.menuBar`. |
| `StatusGlyphs` | build | `MA:Sources/MusterUI/MenuBar/StatusGlyphs.swift` (`#if os(macOS)`) | The mode × badge table and the compositor of the 12 template images, from the PDFs in `MA:Sources/MusterUI/Resources/MenuBar/` (`Bundle.module`). Tested by `StatusIconTests`. |
| `MenuPanelController` | build | `MA:Apps/macOS/MenuPanelController.swift` | Owns the non-activating `NSPanel`: placement, close triggers, the global click monitor and `MenuPanel{open}` reporting. Hosts `MenuPanelView` in an `NSHostingView` with `sizingOptions = []` and applies the content's fitting height through `PanelFrame` (§2.1). |
| `PanelFrame` | build | `MA:Sources/MusterUI/MenuBar/PanelFrame.swift` (`#if os(macOS)`) | A pure function from (content size, status-item rect, visible frame, current frame) to the new frame: top edge fixed, sub-0.5 pt changes ignored, clamped (§3.5). Tested by `PanelFrameTests`. |
| `WindowPresenter` + `WindowOpenerBridge` | build | `MA:Apps/macOS/` | Raises the main window: an existing one first, including a minimized one; `openWindow(id: "main")` only when none exists (§4.1). |
| `LaunchOptions` | build | `MA:Sources/MusterUI/LaunchOptions.swift` | Parses `--launched-at-login` (§5.5). `MusterMacApp.swift` only calls it. |
| `MenuPanelView` | build | `MA:Sources/MusterUI/MenuBar/MenuPanelView.swift` (`#if os(macOS)`) | Header, one `ScrollView`, footer. Renders `MenuBarView`, `DeskView` and `MonitorsView`. |
| `PanelSection` | build | `MenuBar/` | Title, scope label, separator. Content comes from rows. |
| `PanelRow` | build | `MenuBar/` | 16 pt glyph box, title, detail, trailing accessory. Rows are 6 pt apart (ADR 0106). Hover uses `wash`. A full-row button only when there is a single target. |
| `PanelActionButtons` | build | `MenuBar/` | Renders `[PanelAction]` with role styles: PRIMARY is `MusterPrimaryButtonStyle` (§7.5), SECONDARY is `.bordered`, DESTRUCTIVE is `.bordered` with `danger` text. Presents `confirm` as a sheet on the panel. An `EXPAND_FORM` action expands its form locally and sends nothing. Every other action is sent by `id` (`MenuAction`, `DeskIntent.Act` or `MonitorsIntent.Act`), and the window is raised afterwards only for `RAISE_MAIN_WINDOW`. Swift never branches on `id`, and styles never depend on the label (ADR 0412). |
| `MusterPrimaryButtonStyle` | build | `MA:Sources/MusterUI/DesignSystem/MusterPrimaryButtonStyle.swift` | `accent` fill, `onAccent` label, token pairs for pressed and disabled (§7.5). |
| `AttentionRow` | build | `MenuBar/` | `PanelRow` + `PanelActionButtons` + the optional inline `AllowForm`. |
| `AllowForm` | build | `MenuBar/` | Right checkboxes from Rust (`RightOption{right, label, explanation, on}`), the fixed note, Cancel and Allow. Shared by the panel and the Settings "Add…" sheet. |
| `MenuSessionRowView` | build | `MenuBar/` | Draws `MenuSessionRow`. The trailing `TurnProgressLabel` appears only when `progress` is set. Its accessibility label adds the progress phrase (§11.1). |
| `TurnProgressLabel` | **reuse** | `MA:Sources/MusterUI/DesignSystem/TurnProgressLabel.swift:14` (`origin/main`) | Draws " · tokens · clock" with no title (the row has the title), with system timer text, so a tick causes no re-render (ADR 0411). It is `accessibilityHidden` (`:27`). Takes the `ChatTurnProgress` that Rust put on the row. A new `ChatTurnProgress` overload of `TurnProgress.title(_:now:)` builds the row's spoken phrase. |
| `DeskMiniMap` | build | `MA:Sources/MusterUI/Desk/DeskMiniMap.swift` | Scales Rust rects into 56 pt (panel) or 160 pt (Settings). Identity stroke and fill, offline hatching, a pointer glyph on `pointer_here`, and a source → target arrow from `DeskFocus`. Each tile is an accessibility element. It is not interactive in the panel except as a whole: click → Arrange…, context menu → fast revoke. |
| `ArrangementCanvas` | build | `MA:Sources/MusterUI/Desk/ArrangementSheet.swift` | Drag (raw position while moving, Rust snap on end), guides, issues, inspector, keyboard nudges. |
| `DeskSettingsView`, `MonitorsSettingsView` | build | `MA:Sources/MusterUI/Desk/DeskSettingsView.swift`, `MA:Sources/MusterUI/Monitors/MonitorsSettingsView.swift` | The new Settings pages (§5.1), inside the token lint. `NetworkScreens.swift` only routes to them. |
| `MemberAccessRow` | build | `Desk/` | Two `AccessLine`s, the right switches, the path label and Remove. |
| `MonitorRowView` | build | `MA:Sources/MusterUI/Monitors/MonitorRowView.swift` | Slider with `apply` semantics (§4.7), blocked text, pending/deferred/failed glyphs, "…" menu, and the Settings detail line. |
| `OutcomeStrip` | build | `MA:Sources/MusterUI/Monitors/OutcomeStrip.swift` | One line per `MacOutcome`, with glyph, tone and optional Retry. Posts the announcement once per result id. |
| `PermissionRowView` | build | `MenuBar/` | Holder line, path with Copy, fixes. Reused in Settings pages. |
| `DeviceControlTile` | **reuse** (make `internal`) | `MA:Sources/MusterUI/NetworkScreens.swift:1033` (private today) | The member tile "Keyboard and mouse" under Settings › Members (§5.1). |
| `MusterMark` | **reuse** + new template PDF | `MusterMark.swift` (colours `:28-30` stay private) | The header uses the full-colour mark. The status item uses a new monochrome `MusterMarkTemplate` PDF (18 pt canvas) in `Resources/MenuBar/`, plus the mode and badge PDFs. |
| `StateBadge` | **do not reuse** | `AgentScreens.swift:435-451` | It maps state strings to system colours that fail contrast. Panel glyphs come from `MenuSessionKind` and `Tone`. |
| `ToastStack` | **do not reuse** | `MusterRootView.swift:281-303` | Panel results are rows and strips (P5). |
| `ProgressView` (indeterminate) | system | — | Only for SERVICE_STARTING and a pending write's 12 pt glyph. Never for a session that waits. |

---

## 9. Rust projections required

### 9.1 Rules

1. **Typed fields only.**
   - Every state a shell styles or branches on is a proto `enum` (`Tone`, `MenuBarMode`, `MenuBarBadge`, `AttentionKind`, `MenuSessionKind`, `DeskMode`, `AccessState`, `Presence`, `ApplyMode`, `WriteState`, `MonitorBlock`, `OutcomeCode`, `PermissionKind`, `PermissionState`, `PermissionHolder`, `ActionRole`, `SettingsSection`, `MenuFocus`).
   - Display text sits next to the enum and is never compared. This is ADR 0412's `ChatBlock.tone` pattern (`app.proto:1146-1149` on `origin/main`). New messages use an enum instead of a string so that Swift's switch is exhaustive. The existing string `ChatBlock.tone` is not changed.
2. **Actions are `{id, label, role}`** (ADR 0412 slice 3). The shell shows `label`, styles by `role` and sends `id` back. Whether an action exists and is enabled is Rust's decision, with `disabled_reason` as text.
3. **No Swift aggregation.**
   - Swift never reads `AgentsView.sections`, `AgentSession.state`, `AgentSession.turn_progress` (whose proto comment says "Shells never read it", `muster.proto:991-992` on `origin/main`) or `descendant_activity` for the panel.
   - Swift never counts, filters, orders, caps or deduplicates rows.
   - The icon's mode and badge, the summary line, the "N more" counts and the offline-host rows all come from Rust.
4. **Waiting is not working** (ADR 0411). `MenuSessionRow.progress` is set only for `MENU_SESSION_WORKING`, which means the host reports `state == running`. Process liveness alone does not count: ADR 0366's shared "active" badge covers liveness, and the panel's WORKING does not. `progress` is never set for NEEDS_* kinds, even though the host sets `turn_progress` during `waiting_approval` (ADR 0411 Decision).
5. **Text comes from `muster-i18n`** in new domains `menu`, `desk` and `monitors`. musterd sends `Reason`, outcome and state **codes** over RPC, never text. app-core renders them in the viewer's locale. musterd text is not localized until ADR 0412 slice 3, so this keeps the panel bilingual without waiting for it.
6. **Phones and other shells.**
   - `MenuBarView.supported`, `DeskView.supported` and `MonitorsView.supported` are false unless `cfg!(target_os = "macos") && !state.embedded` (the `file_guard.rs:1061` gate).
   - Unknown fields are ignored by the Windows, Android and HarmonyOS shells.

### 9.2 Field allocation

Rechecked on 2026-12-09 against `origin/main` `6f4a3db5` and every local and remote branch. ADR 0417 has merged, so `ViewModel` 417 and `Intent` 417 are now on `origin/main`. **Recheck before slices S6, S8–S16 and S19 merge** (each adds fields), including `Event`.

| Proto | Message | Highest on `origin/main` | Highest on any branch | This design |
|---|---|---|---|---|
| `app.proto` | `ViewModel` | 417 (`AppUpdatePrompt`, ADR 0417); 347–416 free | 417 | **370** `desk`, **371** `monitors`, **372** `menu_bar`, **373** `settings_section` |
| `app.proto` | `Intent` | 417 (`AppUpdateAction`, ADR 0417); 360 `set_locale`; 361–416 free | 417 | **370** `desk`, **371** `monitors`, **372** `menu_panel`, **373** `menu_action`, **374** `open_settings`, **375** `set_open_at_login` |
| `app.proto` | `Effect` | 320 | 320 | none |
| `app.proto` | `Screen` | 16 (`REMOTE`) | 16 | none |
| `muster.proto` | `Request` / `Response` | 345 / 344 | 345 / 344 | **346** `desk`, **347** `monitors`, **348** `device_request_input_monitoring`, **350** `desktop_app` (desk-and-displays §4.4); 349 stays free |
| `muster.proto` | `Event` (`ev`) | 155 | 155 | **346** `desk`, **347** `monitors`: the watch streams take their `Request` numbers (desk-and-displays §4.4) |
| `muster.proto` | `DeviceState` | 21 | 21 | **22** `input_monitoring`, **23** `post_event`, **24** `open_app_at_login` (desk-and-displays §4.4) |
| `muster.proto` | `Policy` | 9 | 9 | **10** `desk` (desk-and-displays §4.4, §6.1) |

`desk-and-displays.md` §4.4 and §8.1 carry the same table. muster.proto messages are sketched there; app.proto messages are sketched here.

### 9.3 `app.proto` sketch

```proto
// ---- shared vocabulary ----
enum Tone { TONE_PLAIN = 0; TONE_ATTENTION = 1; TONE_FAILED = 2; TONE_PROGRESS = 3; TONE_SUCCESS = 4; }
enum ActionRole { ACTION_ROLE_SECONDARY = 0; ACTION_ROLE_PRIMARY = 1; ACTION_ROLE_DESTRUCTIVE = 2; }
message Confirm { string title = 1; string message = 2; string confirm_label = 3; string cancel_label = 4; bool offer_dont_ask = 5; }
enum Presentation { PRESENTATION_NONE = 0; PRESENTATION_RAISE_MAIN_WINDOW = 1; PRESENTATION_EXPAND_FORM = 2; }
message PanelAction {
  string id = 1; string label = 2; ActionRole role = 3; Confirm confirm = 4; bool enabled = 5; string disabled_reason = 6;
  Presentation presentation = 7;              // EXPAND_FORM: expand locally, send nothing; RAISE_MAIN_WINDOW: send, then raise (§8)
}
enum Presence { PRESENCE_UNKNOWN = 0; PRESENCE_ONLINE = 1; PRESENCE_RECONNECTING = 2; PRESENCE_OFFLINE = 3; }
message More { uint32 count = 1; string label = 2; }                 // "2 more in Muster"
enum MenuFocus { MENU_FOCUS_NONE = 0; MENU_FOCUS_RESTORE = 1; MENU_FOCUS_FIRST_ATTENTION = 2; }

// ---- menu bar (ViewModel.menu_bar = 372) ----
message MenuBarView {
  bool supported = 1;
  ServiceState service = 2;                   // §2.3
  MenuBarMode mode = 3;
  MenuBarBadge badge = 4;
  string icon_label = 5;                      // VoiceOver label and tooltip
  string summary = 6;                         // header line
  repeated MenuAttentionRow attention = 7;    // Rust order, ≤ 3
  More attention_more = 8;
  repeated MenuSessionRow sessions = 9;       // NEEDS_* first, then WORKING, ≤ 4
  More sessions_more = 10;
  repeated MenuHostNotice offline_hosts = 11; // ADR 0366: offline host → unconfirmed
  string sessions_empty = 12;                 // "No sessions need you"
  repeated MenuDeviceRow devices = 13;        // Rust order (ADR 0389), ≤ 6
  More devices_more = 14;
  bool quit_keeps_sharing = 15;
  string quit_caption = 16;
  string pause_and_quit_label = 17;           // ⌥ variant; empty when sharing is off
  MenuFocus focus = 18; uint64 focus_id = 19;          // one-shot, applied once per id
  string announce = 20; uint64 announce_id = 21;       // one-shot VoiceOver announcement
  bool panel_open = 22;                       // echo of MenuPanel.open
}
enum AttentionKind {
  ATTENTION_UNSPECIFIED = 0; ATTENTION_DESK_INVITE = 1; ATTENTION_PERMISSION = 2; ATTENTION_DESK_INTERRUPTED = 3;
  ATTENTION_DESK_ENDED = 4; ATTENTION_DIM_RESULT = 5; ATTENTION_DISPLAY_FAILED = 6; ATTENTION_RECONNECT_FAILED = 7;
  ATTENTION_SERVICE = 8; ATTENTION_RELAY_BLOCKED = 9; ATTENTION_NEEDS_UPDATE = 10;
}
message MenuAttentionRow {
  string key = 1; AttentionKind kind = 2; Tone tone = 3;
  string title = 4; string detail = 5; string scope_label = 6;
  repeated PanelAction actions = 7;           // ≥ 1 for every kind (§9.7)
  AllowForm allow = 8;                        // DESK_INVITE only
}
message RightOption { DeskRightCode right = 1; string label = 2; string explanation = 3; bool on = 4; }
enum DeskRightCode { DESK_RIGHT_UNSPECIFIED = 0; DESK_RIGHT_INPUT = 1; DESK_RIGHT_CLIPBOARD = 2; DESK_RIGHT_DISPLAYS = 3; }
message AllowForm { repeated RightOption rights = 1; string note = 2; PanelAction allow = 3; PanelAction cancel = 4; }
enum MenuSessionKind { MENU_SESSION_UNSPECIFIED = 0; MENU_SESSION_NEEDS_APPROVAL = 1; MENU_SESSION_SUBAGENT_NEEDS_YOU = 2; MENU_SESSION_FAILED_UNSEEN = 3; MENU_SESSION_WORKING = 4; }
message MenuSessionRow {
  string key = 1;                             // device/provider/UUID (ADR 0103/0104)
  MenuSessionKind kind = 2;
  string title = 3;
  string origin_label = 4;                    // client once, then device (ADR 0366), same builder as AgentCatalogRow
  string hint = 5;                            // catalog::list_activity hint text
  ChatTurnProgress progress = 6;              // WORKING only (ADR 0411)
  repeated PanelAction actions = 7;           // "Dismiss" for FAILED_UNSEEN; the row opens with MenuAction{key, "open"} (§4.1)
}
message MenuHostNotice { string device_id = 1; string text = 2; }
message MenuDeviceRow { string device_id = 1; string name = 2; DeviceKindCode kind = 3; Presence presence = 4; string presence_text = 5; bool this_device = 6; }
enum DeviceKindCode { DEVICE_KIND_OTHER = 0; DEVICE_KIND_MAC = 1; DEVICE_KIND_WINDOWS = 2; DEVICE_KIND_LINUX = 3; DEVICE_KIND_PHONE = 4; DEVICE_KIND_TABLET = 5; }

// ---- keyboard and mouse (ViewModel.desk = 370) ----
enum DeskMode {
  DESK_OFF = 0; DESK_READY = 1; DESK_SENDING = 2; DESK_POINTING = 3; DESK_RECEIVING = 4; DESK_RECEIVING_POINTER = 5;
  DESK_PAUSED = 6; DESK_INTERRUPTED = 7; DESK_NEEDS_PERMISSION = 8; DESK_UNAVAILABLE = 9;
  DESK_STOPPED = 10;                                  // another member's chord stopped the desk (R90); offers Resume
}
message DeskFocus { DeskMode mode = 1; string device_id = 2; string panel_uuid = 3; string source_device_id = 4; }
message DeskView {
  bool supported = 1;
  DeskMode mode = 2; Tone tone = 3;
  string status = 4; string detail = 5; string release_hint = 6;
  bool enabled = 7; PanelAction switch_action = 8;   // "Pause Sharing" / "Resume Sharing" (right-click menu)
  DeskFocus focus = 9;
  string release_chord = 10;
  PanelAction take_back = 11;                         // RECEIVING only
  repeated DeskMemberRow members = 12; More members_more = 13;     // panel shows ≤ 4; Settings shows all
  repeated DeskCandidateRow candidates = 14;
  repeated PermissionRow permissions = 15;
  DeskLayoutView layout = 16;
  DeskDraftView draft = 17;                           // present ⇔ arrangement sheet open
  bool follow_desk_locks = 18; bool allow_relay = 19;
  string empty_text = 20; PanelAction empty_action = 21;
  repeated string release_chords = 22;                // the active release chord: ⌃⌥⇧X only (R89; OPEN-6 resolved)
  bool send_clipboard = 23;                           // sender master switch (desk-and-displays §6.1)
  bool remote_capture_allowed = 24;                   // false while this Mac sends: the Remote viewer must not capture (R146)
  string stopped_by = 25; PanelAction resume = 26;    // DESK_STOPPED only: the delivering peer; "via <Mac>" when not the (unauthenticated) stamp author
}
enum AccessState {
  ACCESS_NONE = 0; ACCESS_FULL = 1; ACCESS_POINTER_ONLY = 2; ACCESS_WAITING = 3; ACCESS_NOT_SHARING = 4;
  ACCESS_UNAVAILABLE = 5; ACCESS_NEEDS_UPDATE = 6; ACCESS_RELAY_BLOCKED = 7; ACCESS_OFFLINE = 8;
}
message AccessLine { AccessState state = 1; Tone tone = 2; string text = 3; }
message DeskMemberRow {
  string device_id = 1; string name = 2; Presence presence = 3; uint32 color_slot = 4;
  bool input = 5; bool clipboard = 6; bool displays = 7;  // this Mac's grant for the member
  AccessLine inbound = 8;     // member → this Mac
  AccessLine outbound = 9;    // this Mac → member
  AccessLine summary = 10;    // panel: the more important of the two
  string clipboard_text = 11; Tone clipboard_tone = 12;  // "Clipboard: waiting for Mac-C"
  string path_label = 13;     // "Direct · 2 ms" / "Relay — sharing off"
  repeated PanelAction actions = 14;   // Remove…, Stop Allowing…, Allow Over Relay…
}
message DeskCandidateRow { string device_id = 1; string name = 2; string detail = 3; bool invited_me = 4; PanelAction add = 5; AllowForm form = 6; }
message Rect { double x = 1; double y = 2; double w = 3; double h = 4; }
message DeskTile {
  string device_id = 1; string panel_uuid = 2; Rect rect = 3;   // desk points
  string title = 4; string mac_label = 5; uint32 color_slot = 6;
  bool this_mac = 7; Presence presence = 8; bool traversable_only = 9;  // paused / not sharing
  bool pointer_here = 10; string a11y_position = 11;
}
message DeskLayoutView { repeated DeskTile tiles = 1; Rect extent = 2; uint64 lamport = 3; string author = 4; }
message DraftIssue { repeated string tile_keys = 1; Tone tone = 2; string text = 3; }
message SnapGuide { bool vertical = 1; double at = 2; double from = 3; double to = 4; }
message DeskDraftView {
  repeated DeskTile tiles = 1; Rect extent = 2; repeated SnapGuide guides = 3;
  repeated DraftIssue issues = 4; string selected = 5;
  bool can_apply = 6; string apply_blocked = 7; bool can_revert = 8;
  string conflict = 9; PanelAction load_theirs = 10; PanelAction apply_mine = 11;
}

// ---- displays (ViewModel.monitors = 371) ----
enum MonitorMethod { MONITOR_METHOD_NONE = 0; MONITOR_METHOD_DISPLAY_SERVICES = 1; MONITOR_METHOD_DDC = 2; MONITOR_METHOD_SOFTWARE = 3; }
enum ApplyMode { APPLY_ON_RELEASE = 0; APPLY_CONTINUOUS = 1; }
enum WriteState { WRITE_IDLE = 0; WRITE_PENDING = 1; WRITE_DEFERRED = 2; WRITE_FAILED = 3; WRITE_STALE = 4; }
enum MonitorBlock {
  MONITOR_BLOCK_NONE = 0; MONITOR_BLOCK_LOCKED = 1; MONITOR_BLOCK_COVERED = 2; MONITOR_BLOCK_ASLEEP = 3;
  MONITOR_BLOCK_NO_CONTROL = 4; MONITOR_BLOCK_NOT_GRANTED = 5; MONITOR_BLOCK_OFFLINE = 6;
}
message MonitorRow {
  string key = 1; string title = 2; bool built_in = 3;
  MonitorMethod method = 4; string method_text = 5;
  ApplyMode apply = 6; uint32 preview_interval_ms = 7;
  bool has_level = 8; uint32 applied_percent = 9;      // last verified
  bool has_target = 10; uint32 target_percent = 11;    // pending
  WriteState write = 12; MonitorBlock block = 13; Tone tone = 14; string state_text = 15;
  bool dimmed = 16;
  bool ddc_available = 17; bool ddc_enabled = 18;      // Settings switch
  repeated PanelAction actions = 19;                   // Disconnect… (this Mac), Refresh, Try Again
  string a11y_label = 20;                              // "Studio Display brightness, Mac-B"
  string detail = 21;                                  // Settings: "External · 27-inch · 2560 × 1440 · 60 Hz" (kind, size, main, resolution, refresh)
}
message MonitorGroup {
  string device_id = 1; string title = 2; bool this_mac = 3; bool expanded = 4; Presence presence = 5;
  string summary = 6; repeated MonitorRow rows = 7;
}
message DisconnectedMonitor { string key = 1; string title = 2; repeated PanelAction actions = 3; } // Reconnect, Forget
enum OutcomeCode {
  OUTCOME_PENDING = 0; OUTCOME_DONE = 1; OUTCOME_DONE_SOFTWARE = 2; OUTCOME_UNVERIFIED = 3; OUTCOME_DEFERRED = 4;
  OUTCOME_REFUSED_LOCKED = 5; OUTCOME_NOT_GRANTED = 6; OUTCOME_OFFLINE = 7; OUTCOME_UNCHANGED = 8; OUTCOME_FAILED = 9;
}
message MacOutcome { string device_id = 1; string name = 2; OutcomeCode code = 3; Tone tone = 4; string text = 5; PanelAction retry = 6; }
message DeskDimResult { uint64 id = 1; bool restore = 2; string title = 3; repeated MacOutcome macs = 4; bool settled = 5; }  // id: correlation only; targets apply in arrival order
message MonitorsView {
  bool supported = 1;
  string scope_label = 2;
  repeated MonitorGroup groups = 3;              // this Mac first, then each Mac whose grant allows it, from app-core's remote watches (§9.4)
  repeated DisconnectedMonitor disconnected = 4;
  PanelAction dim_all = 5;                       // carries Confirm until "don't ask"
  PanelAction restore_all = 6;                   // always enabled locally
  bool ask_before_dim = 7;
  string dim_scope_text = 8;                     // "Dims this Mac and Mac-B. Mac-C doesn't allow it."
  DeskDimResult last_result = 9;
  string notice = 10; Tone notice_tone = 11;
  repeated string granted_by = 12;               // Settings: who can change these displays
}

// ---- permissions ----
enum PermissionKind { PERMISSION_KIND_UNSPECIFIED = 0; PERMISSION_ACCESSIBILITY = 1; PERMISSION_INPUT_MONITORING = 2; PERMISSION_SCREEN_RECORDING = 3; PERMISSION_POST_EVENT = 4; }
enum PermissionState { PERMISSION_UNKNOWN = 0; PERMISSION_GRANTED = 1; PERMISSION_MISSING = 2; PERMISSION_RESTART_REQUIRED = 3; }
enum PermissionHolder { HOLDER_UNKNOWN = 0; HOLDER_DAEMON = 1; HOLDER_APP_BUNDLE = 2; reserved 3; }   // 3 was an input helper; input-spec R6 rules it out
message PermissionRow {
  PermissionKind kind = 1; PermissionState state = 2; PermissionHolder holder = 3;
  string holder_name = 4; string holder_path = 5; string needed_for = 6; bool required = 7;
  repeated PanelAction fixes = 8;   // ids: request | open_settings (System Settings pane, OpenUrl) | restart_service (gated restart path)
}

// ---- settings navigation (ViewModel.settings_section = 373) ----
enum SettingsSection {
  SETTINGS_SECTION_UNSPECIFIED = 0;   // no page chosen: macOS shows General, iOS the category list (§5.1)
  SETTINGS_GENERAL = 1; SETTINGS_MEMBERS = 2; SETTINGS_ACCESS = 3; SETTINGS_NETWORK = 4; SETTINGS_THIS_DEVICE = 5;
  SETTINGS_KEYBOARD_MOUSE = 6; SETTINGS_DISPLAYS = 7; SETTINGS_INTEGRATIONS = 8; SETTINGS_FILE_PROTECTION = 9;
}

// ---- intents ----
message MenuPanel { bool open = 1; bool status_item_shown = 2; }                     // Intent.menu_panel = 372
message MenuAction { string row_key = 1; string action_id = 2; repeated RightOption rights = 3; bool dont_ask = 4; } // 373; "open" opens a session row (§4.1)
message OpenSettings { SettingsSection section = 1; }                                // 374
// Intent.set_open_at_login = 375 is a plain bool, forwarded as DesktopAppRequest{open_at_login} (muster.proto 350)
message DeskIntent {                                                                 // 370
  oneof op {
    bool set_enabled = 1;
    DeskAdd add_member = 2;             // device_id + rights
    DeskRights set_rights = 3;
    string remove_member = 4;
    DeskAdd accept_invite = 5;
    string decline_invite = 6;
    bool release = 7;                    // Take Back
    bool open_arrangement = 8;
    DragTile drag_tile = 9;
    bool auto_arrange = 10; bool revert_layout = 11; bool load_theirs = 12;
    bool apply_layout_force = 13;        // false: normal Apply; true: Apply Mine
    bool set_follow_locks = 14; bool set_allow_relay = 15;
    string select_tile = 16;
    MenuAction act = 17;                 // any DeskView PanelAction by id
    bool resume_desk = 18;               // after a chord stop → DeskRequest.resume
    bool remote_capture = 19;            // true: app-core opens the held DeskRequest.remote_capture; false: cancels it (R146)
    bool set_send_clipboard = 20;        // → DeskRequest.set_options
  }
}
message DragTile { string device_id = 1; string panel_uuid = 2; double x = 3; double y = 4; bool end = 5; double canvas_scale = 6; }
message MonitorsIntent {                                                             // 371
  oneof op {
    SetLevel set_level = 1;              // key, percent, phase PREVIEW | COMMIT
    DimAll dim_all = 2;                  // { bool dont_ask }
    bool restore_all = 3;
    string disconnect = 4; string reconnect = 5; string forget = 6; string refresh = 7;
    SetDdc set_ddc = 8;
    bool set_ask_before_dim = 9;
    MenuAction act = 10;
  }
}
message SetLevel { string key = 1; uint32 percent = 2; bool commit = 3; }   // commit=false: PREVIEW
message DimAll { bool dont_ask = 1; }
message SetDdc { string key = 1; bool enabled = 2; }
```

(`DeskAdd` and `DeskRights` carry `device_id`, `input`, `clipboard` and `displays`. `ChatTurnProgress` is an existing message.)

### 9.4 Where each projection comes from, and what it costs

| Field | Computed in | From | Push or pull |
|---|---|---|---|
| `menu_bar.sessions`, `.offline_hosts`, `.badge` (session part) | app-core `update/menu_bar.rs` (new) | The ambient catalog feed (§9.5). Kind comes from the host's `AgentSession.state` (`running` → WORKING, `waiting_approval` → NEEDS_APPROVAL), `descendant_activity == waiting_approval` → SUBAGENT_NEEDS_YOU, and `last_turn_outcome == failed` with `last_turn_unix` newer than the acknowledgement watermark → FAILED_UNSEEN. `hint` reuses `catalog::list_activity` (`C:muster-app-core/src/catalog.rs:318`, `origin/main`). `origin_label` reuses the `AgentCatalogRow.source_label`/`launch_label` builder. Offline hosts come from presence, as in `list_activity(.., offline=true)`. | push (catalog watch events) |
| `progress` on WORKING rows | app-core | Converts `AgentSession.turn_progress` to `ChatTurnProgress` the way the live Working block does (ADR 0411). `tokens_label` is Rust text. | push |
| Acknowledgement watermark | app-core | `MenuAction{action_id: "dismiss"}` and opening the chat set `seen[device/provider/UUID] = last_turn_unix`. It is stored in app-core's desktop state directory (`MusterConfig.desktop(dir:)`, `MusterMacApp.swift:33`) and bounded to 500 entries, least recently set dropped first. It is per viewer, so another Mac's panel is not affected. | — |
| `menu_bar.devices` | app-core | The roster plus presence, already in state, in ADR 0389 order | push |
| `desk.*` | musterd `desk` service → `DeskStatus` over `DeskRequest.watch`, streamed on `Event.ev` 346 (desk-and-displays §4.4, §8.4); app-core adds text, `summary` choice and draft state. `DeskStatus.diagnostics` is not projected; it is for `muster desk status --json`. | desk-and-displays §5, §6; `Reason` codes → `muster-i18n` text | push |
| `monitors.*` | This Mac's group: the local `MonitorsRequest.watch`. Each other Mac's group: a remote `MonitorsRequest.watch` that app-core holds per member that advertises `monitors.v1` and grants this Mac Displays, routed by `Envelope.target`; the target ends it when the right is lost or the link drops (desk-and-displays §7.7). Both stream `MonitorsStatus` on `Event.ev` 347. app-core adds text and the per-Mac roll-up. | desk-and-displays §7 | push, per Mac. `MenuPanel{open}` and Refresh send each watched Mac a `list` that re-reads DisplayServices (cheap) and **never** DDC (desk-and-displays §7.3, §8.4). No timers. |
| `PermissionRow`s | app-core | `DeviceState.accessibility` (`muster.proto:496`), `.screen_recording` (`:515`), `.input_monitoring = 22`, `.post_event = 23` (desk-and-displays §4.4), plus `restart_required` (input-spec R104) | re-read on `MenuPanel{open}`, on Foreground, and on desk adapter state change |
| `quit_keeps_sharing` | app-core | `DeskPolicy.enabled` and at least one entry in `DeskPolicy.grants` with `share` (ADR 0450, ADR 0455) | push |
| `settings_section` | app-core state | `OpenSettings` | — |
| `color_slot` | musterd | assigned at `AddMember`, persisted as `desk.color_slots` | push |
| `ask_before_dim` | musterd | kv `monitors.ask_before_dim` | push |

**What this UI requires from the architecture.** These were additions to the trust-first architecture proposal; `desk-and-displays.md` now contains each one. Each is listed with its plan slice.

1. **The Watches stay subscribed while app-core runs on a macOS desktop,** not only while the panel is open (desk-and-displays §8.4). The icon's mode and badge must follow sharing state while the panel is closed. Watch is push-only, so an idle subscription costs nothing. `MenuPanel{open}` only triggers the display re-read and permission re-check. Slices S15 and S16.
2. **`SetLevel` has a commit flag.** PREVIEW (`commit = false`) is latest-wins, unrecorded and unverified, and only for this Mac's DisplayServices and software rows. COMMIT is recorded and verified. `MonitorRow` carries `apply` and `preview_interval_ms` (desk-and-displays §7.7). Slices S12 and S16.
3. **DDC circuit breaker and per-display `SetDdc`** (from the latency-first proposal). After 3 failures in 10 min, switch to software with a 30 s back-off (desk-and-displays §7.2). The pure logic is slice S1, the operation slice S12.
4. **`DragTile.canvas_scale`, snap guides and live issues** come from `muster-desk::geometry` and `::arrange`. Slice S16.
5. **`DeskTile.a11y_position`** is an adjacency sentence from geometry. Slice S16.
6. **Rust persists `color_slot`** in kv `desk.color_slots`. Slice S6.
7. **`DesktopAppRequest{open_at_login}` = 350, `DeviceState.open_app_at_login = 24`, `Intent.set_open_at_login = 375`, and the login launch through `handoff.rs`.** Slice S19.
8. **Rendered `MacOutcome` roll-up and `DeskDimResult.settled`.** Codes in slice S13, text in slice S16.
9. **`DeskRequest.resume`, the held `DeskRequest.remote_capture` and `DeskOptions.send_clipboard`** (desk-and-displays §4.4). Slices S8 (resume), S10 (Remote capture) and S11 (clipboard).
10. **Remote `MonitorsRequest.watch` and `dim_desk{targets}`** (desk-and-displays §7.5, §7.7). Slices S13 and S16.
11. **`MonitorRow.detail`** from the helper's display description (desk-and-displays §4.4 `MonitorPanel`). Slices S12 and S16.

### 9.5 Required app-core slice: the ambient session feed on the desktop

**Why the panel needs it.** Today the panel would see sessions only while the main window lists them:

1. `load_catalog` opens one catalog watch per reachable service device, but only for the main list's device filter (`agents.device_id`, `C:muster-app-core/src/update/agents.rs:197-253`).
2. `Lifecycle.Background` clears those watches (`C:muster-app-core/src/update/shell.rs:231`).
3. On the desktop, `Backend::suspend` does nothing (`C:muster-app-core/src/backend.rs:272-281`), so the watches are the only thing lost. Even so, losing them blanks the panel.

**Decision for slice S15 (ADR 0435).** While `MenuBarView.supported && status_item_shown`, app-core keeps `menu_watches: HashMap<DeviceId, Watch>`:

- one per reachable service device, regardless of `agents.device_id`, and never skipped because the main list watches the same device;
- the same catalog watch RPC and page bound as `load_catalog`;
- **not** cleared by `Lifecycle.Background` on the desktop (`!state.embedded`);
- cleared when the item is hidden, and by `cancel_all` (`state.rs:981`).

**Its own message path.** Feed events arrive as `Msg::MenuCatalog{device, menu_epoch, ..}` and land in `state.menu_sessions`. They never pass through `Msg::Agents`, which `load_catalog` re-stamps with a new `agents_epoch` on every refresh and whose stale messages are dropped (`agents.rs:213`, `:1517`), and never land in `state.agents.sessions`, which `load_catalog` prunes by the device filter (`agents.rs:206-209`, `:224-227`). A network or filter change therefore cannot drop the feed's events. A panel row opens from `state.menu_sessions` (§4.1).

**Cost.** One watch per Mac, plus one extra push-only watch per Mac while the main list is open.

**No new host RPC.** The feed reads the existing catalog watch, so hosts on older Muster versions still feed the panel (desk-and-displays §8.4; `Request` 349 stays free).

**Open question.** Whether a host-side "attention summary" RPC is worth adding later to avoid the first catalog page (Q12).

### 9.6 What Swift computes (allowed)

- **Rendering:** codes to SF Symbols and token colours; scaling Rust rects to a canvas; the raw drag position during a drag; the thumb during a drag; throttling PREVIEW sends to Rust's `preview_interval_ms`.
- **Panel window:** placement, close triggers and scroll-to-focus.
- **App lifecycle:** delegate, core start, the three pre-core status item states (§2.1), window presenter, the login-launch flag.
- **Panel frame:** `PanelFrame` from the content's fitting height.
- **The session row's spoken clock:** `TurnProgress.clock(now − start)` at render time (§11.1).
- **Two local preferences:** `menuBarShown` and Keep Awake.

Nothing else.

### 9.7 Tests

**Rust** (`C:muster-app-core/tests/menu_bar.rs`, `desk_view.rs`, `monitors_view.rs`; fakes for the catalog, `DeskStatus` and `MonitorsStatus`):
- **Badge and mode:**
  - badge priority, all 4 × 4 source combinations;
  - mode precedence (RECEIVING over SENDING);
  - `service` maps to PROBLEM for NEEDS_SETUP and UNREACHABLE.
- **Sessions:**
  - `waiting_approval` produces NEEDS_APPROVAL with **no** `progress`, and `running` produces WORKING **with** `progress` (ADR 0411);
  - a process-alive session with no running turn is not WORKING;
  - caps of 3, 4, 4 and 6, with `More.count` equal to the remainder;
  - an offline host gives one notice row and no session rows from that host;
  - the FAILED_UNSEEN watermark: dismissing hides the row, and a newer failure shows again.
- **Feed:**
  - the ambient feed survives `Lifecycle::Background` on the desktop and is dropped when `status_item_shown = false`;
  - with the main list watching `"*"`, Background fires, then a new `waiting_approval` event arrives: the panel shows NEEDS_APPROVAL;
  - the same after the main list's filter changes from `"*"` to one device;
  - opening a session that exists only in the feed opens the chat with no toast, also after Background, and uses the same draft key as the main list.
- **Gating:** embedded mode gives `supported == false` everywhere.
- **Attention rows:** every `AttentionKind` row has at least one action, and at most one action has role PRIMARY. Other rows have no such requirement.
- **Displays:**
  - PREVIEW never writes the restore record;
  - FAILED returns `has_target = false` and keeps `applied_percent`;
  - a remote row is always ON_RELEASE;
  - `restore_all.enabled` is always true locally, including while this Mac is locked;
  - the Dim roll-up maps every per-panel outcome code;
  - remote rows update from a peer's `MonitorsStatus` push;
  - `MonitorRow.detail` is non-empty for built-in and external fixtures.
- **Desk:**
  - `AccessLine` covers every `Reason` code;
  - `summary` picks the more severe direction;
  - `DragTile` snap uses `canvas_scale` (8 screen points);
  - the conflict appears when a newer `(lamport, author)` arrives with a draft open;
  - `stopped_by` names the delivering peer, with "via" when it is not the stamp's author.
- **Actions:**
  - `open_settings` emits `OpenUrl` with the pane for its `PermissionKind`, and Screen Recording then shows `RESTART_REQUIRED`;
  - `restart_service` respects `can_restart_desktop()`;
  - `open_muster_settings` and `open_muster` carry `RAISE_MAIN_WINDOW`, and the row-level Allow carries `EXPAND_FORM`.
- **Text:** every `muster-i18n` key exists in both locales (`check-i18n.py`).

**Daemon tests this UI relies on** (`desk-plan.md` S1, S13): `restore::second_dim_keeps_original_level` (hardware and gamma) and `monitors::cross_requester_dim_keeps_original_level` (§4.8).

**Swift** (`MA:Tests/MusterCoreTests/`, under `swift test`; the macOS-only parts are `#if os(macOS)`):
- `MusterTokensTests` (§7.6).
- `StatusIconTests.everyModeAndBadgeGlyphExistsAndDiffers` (§2.3; ports MenuRenderTests 3), against `StatusGlyphs`.
- `StatusItemPreCoreTests`: the three pre-core states of §2.1.
- `PanelFrameTests` and `MenuPanelControllerTests` (port MenuRenderTests 9–11):
  - `PanelFrameTests.resizeKeepsTopEdge`: a resize keeps the top edge under the menu bar;
  - `PanelFrameTests.subPointDifferenceDoesNotResize`;
  - `MenuPanelControllerTests.oversizedPanelShrinksToContentKeepingTopEdge`: a panel larger than its content shrinks to the content's fitting height within 1 pt, with `frame.maxY` unchanged;
  - `PanelFrameTests.clampsToVisibleFrame`.
- `MenuPanelSnapshotTests` (renames the earlier `MenuPanelTests.*`): the seven states of §6 rendered at 360 pt, in light, dark and Increase Contrast, from fixture ViewModels. It asserts no clipped buttons and that the height is at most 720. `wholePanelLaysOutTopToBottom` ports MenuRenderTests 8: a lower height bound and the §3.1 order. `zh-Hans` covers Rust text only, because `swift test` has no String Catalog; Swift literals in Chinese are checked on devices (T8, U3).
- `MenuPanelAccessibilityTests`: every interactive element has a non-empty label; the focus order matches the visual order; a WORKING session row's label contains the tokens text and the clock text, and a NEEDS_* row's label contains neither.
- `PanelActionButtonsTests`: the style depends only on `role`; PRIMARY's (label, fill) pair is (`onAccent`, `accent`); presentation, never `id`, decides what Swift does.
- `KeepAwakeMirrorTests`: the Settings toggles write the existing keys and call `Caffeinate.shared.apply()`.
- `LaunchOptionsTests`: `--launched-at-login` parsing.

**Ported, not dropped.** Flowbar's MenuRenderTests 9–11 tested `PanelHeightFollower`. The `NSPanel` host still positions and sizes a window under the status item, so the same three properties are tested on `PanelFrame` and its controller: the top edge stays fixed, a sub-point difference does not resize, and a panel larger than its content shrinks to the content with the top edge fixed (desk-and-displays §11).

---

## 10. ADR compliance check

| ADR | Rule (cited) | How this design honours it | New ADR action |
|---|---|---|---|
| **0366** | One list activity per row, projected in Rust (`docs/adr/0366-session-list-activity-and-client.md:13`). Show the client once, then its device (`:15`). A cached row on an offline host shows unconfirmed activity (`:23`). | Each `MenuSessionRow` has one `kind` and a `hint` from the same `catalog::list_activity`. `origin_label` uses the catalog's builder (client, then device). An offline host becomes a `MenuHostNotice` ("unconfirmed"); its rows are never shown as working or waiting. | Slice S15's ADR (0435) records the panel as a **filtered summary** (needs-you and working only), not a catalog view, citing 0366. No supersession. |
| **0103 / 0104** | Identity stays device/provider/UUID; never classify by a user-editable title; exactly three catalog categories (`0104:16-28`). | Row `key` and `open` carry device/provider/UUID. Classification uses `state`, `descendant_activity` and `last_turn_outcome`, never titles. The catalog's categories are untouched, and the panel does not group by category. | Cited in slice S15's ADR (0435). |
| **0106** | Row anatomy: a 16 pt glyph box, rows 6 pt apart, completed rows carry no mark (`0106:52-56`). | `PanelRow` uses `icon.glyphBox = 16` and `space.s = 6`. WORKING rows carry the ring, failed rows stay explicit, and the panel has no "completed" rows. | — |
| **0411** | Rust owns start and tokens. Waiting is not working: waiting markers do not spin (`origin/main` `0411:105-111`). "`turn_progress` also arrives in session list rows; list views do not show it" (`:138-139`). Shells never read `AgentSession.turn_progress` (`muster.proto:991-992` on `origin/main`). | `progress` is a Rust-projected `ChatTurnProgress`, on WORKING rows only. `TurnProgressLabel` is reused, so the system draws the clock. NEEDS_* rows have no clock and no spinner, and the menu bar badge never animates. | **Slice S15's ADR (0435) explicitly extends 0411.** The panel is a new summary view that *does* show the clock on running rows. 0411's Decision anticipates this reuse: the label "is there for a session header or list badge to reuse" (`:93-95`). The catalog list views keep not showing it. |
| **0412** | Shells never branch on display text; language-neutral fields such as `ChatBlock.tone` (`origin/main` `0412:19`). Swift literals go in `Apps/Shared/Localizable.xcstrings`, new literals in English (`:20`). Actions become `{id, label, role}` (`:35`). `check-i18n.py` enforces this (`:23`). | All states are enums (§9.1). Actions are `PanelAction{id, label, role}`. Rust text comes from new `muster-i18n` domains. musterd sends codes, not text. Swift literals (section titles, scope labels, glyph-only accessibility hints) go in `Localizable.xcstrings`. The Settings `Category` raw-value titles move to the catalog (§5.1). | Cited. |
| **0084** | Keep Awake lives in the app menu, tied to the app's pid. A status item was rejected because "The app has none today" (`0084:58-59`). | Keep Awake stays in the app menu and is mirrored in Settings › General. It is not in the panel (§5.4). | **Slice S19's ADR (0439) extends 0084:** a status item now exists (slice S17), and Keep Awake now starts at login (Q5). |
| **0185** | musterd hands reopen and URL requests to the app with `open -n`. `aevt/oapp` stays unhandled. `WindowGroup` opens a window on reopen (`0185:51-86`). | URL forwarding is unchanged. The login launch is a new, guarded path in the same module (`handoff.rs`), using `open -n -g -a … --args --launched-at-login`, and the app suppresses its window for that flag (§5.5). The login launch and the hand-off share one `STARTING` slot, and a reopen during a windowless launch or before the app is ready is queued instead of dropped. | **Slice S19's ADR (0439) extends 0185** with the third path and the changed reopen rule. |
| **0405** | "Do not register the GUI app as a login item" (`0405:16`). | Honoured by the musterd login launch. `SMAppService.mainApp` is used only if T3 passes. | Slice S19's ADR (0439) states compliance, or, on the T3 path only, explicitly supersedes 0405:16 in part. |
| **0125** | Screen Recording belongs to the bundle, and only a restart takes it. | `PermissionRow` holder is APP_BUNDLE with RESTART_REQUIRED, and the fix offers Restart Service (§4.10). | — |
| **0127 / 0128** | The daemon stays out of new Launch Services records. AppKit helpers live in `Contents/Helpers` with their own identity. | No `LSUIElement` and no activation-policy change: the Dock icon stays (D4). Display writes run in `muster-panel --monitors`. | — |
| **0223** (supersedes 0222) | The Locked Use cover is a gamma table that ColorSync restores at release and macOS restores when its process dies (0223 decisions 4 and 6). Its context records that DDC resets the display link during lock, unlock and wake. The cover must win. | DEFERRED and blocked states make the quiet rules visible. Rows are blocked COVERED while a cover is up. Panel open never reads DDC. | — |
| **0389** | Device order is Rust's. | `MenuDeviceRow` order is Rust's. | — |
| **0342** | Codex typography tokens; listed surfaces out of scope (`0342:208-209`). | New surfaces use `ChatFont` roles only (§7.4). Out-of-scope surfaces are untouched. | — |
| **0212** | `DeviceControlTiles` under each Mac in Settings › Members. | Adds a "Keyboard and mouse" tile with the same component (§5.1). | — |
| AGENTS.md | Shared Rust owns business logic; platforms stay thin. | §9.6 lists everything Swift computes. | — |

---

## 11. Accessibility and i18n

### 11.1 VoiceOver

| Element | Label (source) | Value / traits | Notes |
|---|---|---|---|
| Status item | `icon_label` (Rust) | button | Also the tooltip. |
| Panel | "Muster" (catalog) | `.isModal` off; the panel is a dialog-like container | VoiceOver focus moves into the panel on open, to the first attention row if any, otherwise the header. Rust's `MENU_FOCUS_FIRST_ATTENTION` decides. |
| Section header | title + scope ("Sessions, all devices") | `.isHeader` | VoiceOver's rotor navigates by heading. |
| Attention row | title + detail + scope | buttons are separate elements | Kind is spoken through the title. |
| Session row | title + `origin_label` + `hint`, plus a progress phrase on WORKING rows | button | Opens the session. `TurnProgressLabel` is `accessibilityHidden` (`TurnProgressLabel.swift:27`), so `MenuSessionRowView` builds the phrase: Rust's `progress.tokens_label`, then a clock Swift computes at render time with `TurnProgress.clock(now − TurnProgress.start(progress))`, through a new `ChatTurnProgress` overload of `TurnProgress.title(_:now:)`. Example: "Fix the login race, Codex on Mac-B, working, 3.4K tokens, 4:12". Rust never sends an elapsed string, which would go stale between pushes (ADR 0411). NEEDS_* rows have no phrase. |
| Mini map | "Arrangement of shared Macs" | a container; each tile is an element with `a11y_position` (Rust) and "pointer is here" | Activating the container opens Arrange…. |
| Member row | name + `summary.text` + presence | — | — |
| Brightness slider | `a11y_label` (Rust: "Studio Display brightness, Mac-B") | `accessibilityValue` = "64 percent"; adjustable ±5% | Pending, deferred and failed states append `state_text`. |
| Outcome strip | one element per Mac: "Mac-C: locked, not dimmed" | — | — |
| Announcements | `announce` (Rust), posted once per `announce_id` with `NSAccessibility.post(element:, notification: .announcementRequested)` at high priority | — | Used for: Dim and Restore results, sharing interrupted, a visitor arriving ("Mac-A is using this Mac's keyboard and mouse"), and a visitor leaving. |

### 11.2 Keyboard navigation in the panel

- **Opening.** The panel becomes key without activating the app (§2.1). Device test T5 covers this with Full Keyboard Access on and off.
- **Initial focus.** The first attention row's primary action; otherwise the first session row; otherwise the sharing switch. After Dim all, focus goes to Restore.
- **Movement.**
  - Tab and ⇧Tab move between controls.
  - ↑ and ↓ move between rows (`.focusable()` rows with `onMoveCommand`).
  - Return activates the focused row's primary target or action. Space toggles a focused switch.
  - ← and → adjust a focused slider ±5% (one COMMIT each).
- **Shortcuts:**
  - ⌘O: open Muster
  - ⌘,: Settings
  - ⌘Q: Quit Muster; ⌥⌘Q: Pause Sharing and Quit
  - Esc: close the panel, or the confirmation sheet first
- **Focus ring.** The system focus ring, with `accent` as the ring colour. It is never hidden.

### 11.3 Motion, contrast, transparency

- **Reduce Motion:**
  - no fades, so rows appear and disappear instantly;
  - the mini map's arrow is static;
  - section disclosure jumps instead of animating;
  - the canvas snaps without a spring.
- **Without Reduce Motion:** 150 ms ease-out fades only. Nothing bounces, and nothing animates continuously. `TurnProgressLabel`'s clock is text, not motion.
- **Increase Contrast:** the IC token values (§7.1); `separator` at 24% or 28%; wash backgrounds keep a 1 pt `separator` border.
- **Reduce Transparency** has no effect: the panel is already opaque.

### 11.4 Strings and zh-Hans lengths

**Sources.**
- Rust text: `muster-i18n` catalogs `menu.toml`, `desk.toml` and `monitors.toml`, each entry with `en` and `zh-Hans` (ADR 0412 §1). Count plurals follow the existing `timeline.toml` pattern on `origin/main` (for example `turn_token`/`turn_tokens`, `file_read`/`file_reads`): two keys chosen in Rust by the count, a zh-Hans text that may be the same in both, a `note = "{count} is 1."` on the singular key, and no `same` marker. `same = true` stays only for an entry whose zh-Hans is meant to equal its own en (ADR 0412 §1).
- Swift literals: `Apps/Shared/Localizable.xcstrings` (`origin/main`). New literals are English keys (ADR 0412 §3): section titles, scope labels, "Open", "Settings…", "Quit Muster", the pre-core texts ("Muster is starting", "Starting Muster…", "Muster's service needs setup", "Muster could not start", "Open Muster"), "Show Muster in the menu bar", "Open Muster at login" and its footer, and the new Settings category titles. The Keep Awake mirror reuses the existing "Keep Awake" and "Keep Screen On" keys.

**Product terms.** 键盘和鼠标 (keyboard and mouse), 显示器 (displays), 共享的 Mac (shared Macs), 调暗全部 (Dim All), 恢复亮度 (Restore Brightness), 收回控制 (Take Back), 需要你处理 (needs you), 正在工作 (working). Not 桌面. Not 通用控制, which is Apple's name for Universal Control.

**Lengths.** Panel content width is 360 − 2 × 12 = 336 pt. Han glyphs at 13 pt are about 13 pt wide; Latin text at 13 pt averages about 6.5 pt per character.

| String | en (≈ pt) | zh-Hans (≈ pt) | Fits 336? |
|---|---|---|---|
| Share keyboard and mouse on this Mac | 36 ch ≈ 234 | 在这台 Mac 上共享键盘和鼠标 ≈ 13 Han + "Mac" ≈ 195 | yes |
| Waiting for Accessibility permission | 36 ch ≈ 234 | 正在等待辅助功能权限 ≈ 130 | yes |
| Mac-C wants to share keyboard and mouse | 39 ch ≈ 254 + scope label 50 | Mac-C 想与这台 Mac 共享键盘和鼠标 ≈ 230 + 50 | yes |
| Keyboard and mouse sharing continues | 36 ch ≈ 234 | 键盘和鼠标共享会继续 ≈ 130 | yes |
| Dim All · Restore Brightness (two buttons) | ≈ 70 + 130 | 调暗全部 · 恢复亮度 ≈ 72 + 72 | yes |
| Pause Sharing and Quit | ≈ 143 | 暂停共享并退出 ≈ 91 | yes |
| Dimmed with software — DDC is busy | ≈ 221 + name column 70 | 已用软件调暗——DDC 繁忙 ≈ 150 + 70 | yes |

**Rules.**
- Titles are one line, truncated at the tail, with the full text in the tooltip and the accessibility label.
- Details and status lines wrap to at most 2 lines.
- Buttons never truncate: a two-button row uses `ViewThatFits` and stacks vertically when it does not fit.
- The scope label is the first thing dropped when a section header does not fit.
- `MenuPanelSnapshotTests` render `en` and `zh-Hans` for Rust text; Swift literals in Chinese are checked on devices (§9.7, T8, U3).

**Locale changes.** `Intent.set_locale` (360) re-renders, and Rust text changes language with the next render (ADR 0412 §2). The status item's tooltip updates with `icon_label`.

---

## 12. What changes from Flowbar's UI, and why

| Flowbar problem | Change here |
|---|---|
| Split control surface: Connect, Start, Resume, pairing and layout need the 860 × 740 window | Pause, Resume, Take Back, Allow, permissions, brightness, Dim and Restore are all in the panel. Arranging is one click away (Arrange… → sheet). Pairing disappears (roster, D3). |
| Errors only in the desk window; `try? setLocksTogether` swallows errors | Every error is a typed row, line or outcome in the panel, plus the PROBLEM badge. No `try?` in the shell: every intent's failure is Rust state. |
| Coarse and partly wrong status icon; no warning state; status-symbol bug (Flowbar commit `831d34c`) | 3 modes × 4 badges from one Rust projection with a fixed priority, plus a distinctness test. |
| Inconsistent section headers; the Displays dot was always green | One `PanelSection` component, and no decorative status dots. |
| Mixed scopes in Displays without labels; Dim and Restore without per-Mac results | Scope labels (§3.2) and the per-Mac outcome strip (§4.8). |
| Partial refresh; 8 s and 2 s polls | Push-only watches, one per Mac (a remote `MonitorsRequest.watch` for each Mac that allows it). Panel open re-reads DisplayServices on each watched Mac, and permissions. No timers. DDC is read only on first steady, Refresh and verify (D6). |
| Settings unsaved until Connect; both fresh Macs coordinate | Every switch is an intent applied at once. There is no coordinator (D3, per-target admission). |
| Manual networking: host, port and shared secret | Gone. Candidates come from the paired roster (D3, D5). |
| Layout friction: Start disabled by a draft; Apply pauses; no editing while sharing; overlap only after Apply; a fixed 100-point snap; colours shift; no "this Mac" marker; greyed hints | No Start gate. Apply never pauses. Editing works while sharing. Issues are live. Snap is 8 screen points. Colour slots are stable. There is a "This Mac" chip. Hints stay readable (§4.5–4.6). |
| Fixed 860 × 740 window, 300 pt canvas; the draft is discarded on reopen | Resizable sheet, at least 640 × 440. The draft lives in app-core. |
| Duplicated controls; "Open Accessibility settings" shown when granted | Grants live in Settings › Keyboard and mouse only, with a read-only mirror on the Access page. Permission rows appear only when required. |
| Passive permissions; Input Monitoring framed as "if macOS requests it" | Typed `PermissionRow`s naming the holder process, re-checked on open and on change. Input Monitoring is shown only when Rust measures it missing. |
| Stale text and fixtures | Rust text with catalog keys. Snapshot tests come from fixture ViewModels, not from renders of an older build. |
| No About, settings window, launch at login or icon hiding | Muster's About and Settings; Open at login (§5.5); Show in menu bar (§2.2). |
| Section order (MLLM between desk and Displays) | Attention, Sessions, Keyboard and mouse, Displays, Devices. The MLLM section stays in Flowbar, which remains installed where it hosts the MLLM gateway (D2); only its Universal Control and Displays roles are retired (`desk-plan.md` S20). |
| Accessory app with no Dock icon | The Dock icon and main window stay (D4). |
| `MenuBarExtra` height and visibility workarounds (`PanelHeightFollower`, commit `7937187`) | An `NSPanel` with explicit open/close, whose controller sizes it from the content's fitting height through the pure `PanelFrame` (`sizingOptions = []`, §2.1). MenuRenderTests 9–11 are ported as `PanelFrameTests` and `MenuPanelControllerTests` (§9.7). |
| Popovers inside the panel | Inline expansion (Allow form, disclosure) and sheets for confirmations. |
| Sliders commit only on release; an inner 182 pt scroll list | Continuous preview where safe (§4.7) and one scroll view (§3.5). |
| Dim and Restore results computed but not rendered (`UniversalController.swift:88`) | Outcome strip plus attention rows (§4.8). |
| "Auto sync" brightness switch | Not ported in v1. D6 lists sliders, desk dim/restore and disconnect only (Q10). |
| `vnc://` Screen Sharing launcher | Dropped. Muster Remote supersedes it. |
| Emergency hint only in the desk window | In the panel while sending and in Settings (§4.11). The driven Mac shows no banner (owner decision, 2026-12-10). |
| Peers cannot Start | Each Mac has its own switch. Nobody starts anything for others. |
| Tests not hermetic | Rust tests use fake `DeskStatus`, `MonitorsStatus` and catalog feeds. Swift tests use fixture ViewModels. |
| Software dims lost when the app quits | The display helper is musterd's (desk-and-displays §3). Quit keeps them (§4.12). |
| Colours shift when peers join (`UniversalDeskView.swift:242-246`) | Stable `color_slot` persisted by Rust (§7.1). |
| Secure Input ignored, reported only in diagnostics (`F:Universal/UniversalController.swift:174`, `:429-431`; commit `b6b9af0`, "Stop pausing sharing for macOS Secure Input") | The source's edges are solid and its input stays Home while Secure Input is on (input-spec R133); the panel explains it (§4.2). This reverses an owner change; the owner kept it (decision 9, Q13). |
| A desk-wide "source → target" list of every stream (`UniversalDeskView.swift:84-86`) | Dropped. Each Mac shows only the streams it takes part in, through the mini map's arrow and the status line. With per-target admission no Mac learns about streams between two other Macs (desk-and-displays §5.2), and publishing occupants to every member would widen who sees input. |
| The Manage displays kind and resolution line (`DisplaySectionView.swift:171-177`) | Kept as the Settings detail line `MonitorRow.detail` (kind, size, main, resolution, refresh; §6.7). |
| Brightness sync with the built-in display, while Flowbar keeps running for MLLM | Not ported (Q10). While Flowbar's own sync is on, Settings › Displays shows "Flowbar is also changing brightness" and Muster skips automatic writes (desk-and-displays §7). |

---

## 13. Open questions

**For the owner:**
- **Q1.** *Resolved by the cross-check.* Flowbar's behaviour is kept: the driven Mac's own mouse takes it back while that Mac is Home (test 26, input-spec R8 item 3 and D17), and not while it sends to a third Mac (test 27, R145). Take Back exists either way (§4.2).
- **Q2.** *Resolved (owner decision 12).* Default rights when adding or allowing a Mac: Keyboard and mouse **on**, Clipboard **off**, Displays **off** (desk-and-displays §6.1). The UI shows Rust's defaults, so changing them later is a Rust constant.
- **Q3.** *Resolved (owner decision 12).* No desk-wide pause in v1 (desk-and-displays §14 item 8): a Mac pauses only itself; only the release chord stops the whole desk, and Resume restarts it. If added later, it would be an extra right-click item, "Pause on All Macs", written to the run register.
- **Q4.** *Resolved (owner decision 11; input-spec OPEN-6, R89).* The only release chord is ⌃⌥⇧X, shared with Remote. ⌃⌥⌘Esc is not a release chord.
- **Q5.** *Resolved (owner decision 12).* Keep Awake stays on by default and starts at login with the app (ADR 0084).
- **Q6.** *Resolved (owner decision 12).* Quit leaves sharing and software dims running, with ⌥ for Pause Sharing and Quit.
- **Q7.** *Resolved (owner decision 12).* Sharing over a relay is off by default, receiver-owned.
- **Q8.** *Resolved (owner decision 12).* Dim All includes this Mac by default. The release chord on this Mac restores the dim it requested (input-spec R90), but only while this Mac is sending: on a Mac that is Home or locked the chord is not intercepted (R88), and a newer dim from another Mac takes it over (§4.8). Restore is also reachable by Return (focus), from any other Mac's panel, and from `muster monitors restore`, so recovery does not depend on the chord.
- **Q9.** *Resolved (owner decision 12).* Failed turns are "needs you" until dismissed.
- **Q10.** *Resolved (owner decision 12).* Flowbar's brightness "Auto sync" is dropped.
- **Q11.** *Resolved (owner decision 12).* Copy for the shared set: "Shared Macs / 共享的 Mac".
- **Q12.** Later: a host-side attention-summary RPC to replace the ambient catalog watch (§9.5)?
- **Q13.** *Resolved (owner decision 9).* Secure Input (input-spec R133): the source's edges stay solid and its input stays Home while Secure Input is on, deliberately reversing Flowbar commit `b6b9af0` (desk-and-displays §14 item 20).
- **Q14.** *Resolved (owner decision 12).* File › New Window is removed, so the app has one main window (§5.3).

**Device tests** (owner only; extend desk-and-displays §13; scheduled per slice in `desk-plan.md`):

| Test | Checks | Decides |
|---|---|---|
| **T3** | `SMAppService.mainApp` registration with musterd's Launch Services record present (ADR 0185): does login open Muster.app windowless, without the hand-off loop? Run only if U1 fails. | whether slice S19's ADR may use it (and supersede 0405:16 in part) |
| **T4** | `--launched-at-login`: no window flash on macOS 14 (delegate close) and macOS 15 (`.defaultLaunchBehavior(.suppressed)`); status item present; core started. Sub-case: when the start ends at the setup gate, the main window opens with the gate. | the login path |
| **T5** | The non-activating `NSPanel` becomes key without raising the main window. Tab and arrow navigation and VoiceOver focus work, with Full Keyboard Access on and off, while another app is frontmost and in full-screen Spaces. | the host choice |
| **T6** | `WindowPresenter.showMain()` with no window open, with the window minimized, and with the window already open: each case ends with exactly one main window, in front | the window presenter order |
| **T7** | The status item on a notched MacBook with a crowded menu bar (the item may be hidden behind the notch); `isVisible` persistence across relaunch | whether to show "Muster is hidden by the notch" guidance in Settings |
| **T8** | The 12 glyphs at 1× on a non-Retina external display, in light, dark, a tinted menu bar and Increase Contrast | the glyph shapes |
| **A1** (desk-and-displays) and **D1** (input-spec) | Which identity each privacy pane lists for Accessibility, Input Monitoring and Post Event | `PermissionRow.holder`, and whether input-spec R102 needs amending |
| **U1–U4** (desk-and-displays) | Login launch, the panel's feed with the window closed, icon states, a hidden icon | acceptance |
