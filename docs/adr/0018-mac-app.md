# ADR 0018: The Mac app and daemon

- Date: 2026-12-18
- Status: Accepted
- Domain: apple-app
- Fact document: [MAC_APP.md](../MAC_APP.md)
- Related: [ADR 0004](0004-locked-use.md), [ADR 0006](0006-accessibility-control.md),
  [ADR 0015](0015-terminals.md), [ADR 0017](0017-desk-and-displays.md),
  [ADR 0019](0019-windows-app.md), [ADR 0020](0020-mobile-apps.md),
  [ADR 0021](0021-updates-and-distribution.md), [ADR 0022](0022-diagnostics.md)

## Context

On a Mac, Muster is one signed bundle, `/Applications/Muster.app`. It holds
the SwiftUI app, the daemon `musterd`, the command line, an AppKit panel
helper and a root helper. The app is a thin shell over the Shared Rust core
(AGENTS.md, "Cross-platform architecture"). The daemon owns the device's
state and does the work that needs macOS permissions: Accessibility, Screen
Recording and Apple Events.

Three forces shaped this domain. macOS files privacy grants (TCC) under the
bundle and the executable's path, so the daemon must stay where it is.
launchd must keep one daemon running per signed-in user, and the app must
start it without a manual step. An AppKit process inside the bundle
registers with Launch Services under the app's identity, which can hide the
app's windows from the Accessibility API.

The domain also covers the app's settings, its Keep Awake menu, and the
display strings in English and Simplified Chinese, which every shell shares.

This record consolidates the archived records listed under "Records it
replaces".

## Decision

Mac owners enable CLI consumers per group and select an approved version for Multica tasks.
The shared Rust core validates host choices and rejects stale handles.
Personal CLI models and managed selections are mutually exclusive.

### 1. One bundle, one identity per process

- `musterd` stays at `Muster.app/Contents/MacOS/musterd`, so the
  Accessibility and Screen Recording grants filed for it stay valid across
  updates. The command line is `Contents/Helpers/muster`, not next to the
  app executable, because `muster` and `Muster` collide on a
  case-insensitive volume. (was 0123, 0127, 0132)
- The AppKit panel helper is `Contents/Helpers/muster-panel`, signed with
  its own identifier `dev.linsheng.muster.panel`. It draws the borderless
  panels the daemon cannot draw: the Locked Use cover and watchdog, the
  display blackout, the monitors helper, notices and pasteboard work. It
  never falls back to `Contents/MacOS`. Invariant: nothing registers with
  Launch Services under `dev.linsheng.muster` except the app itself and the
  daemon's background-only record (§3). (was 0128, 0132)
- A Release bundle ships its executables without local symbols. Xcode
  strips the app executable (`STRIP_STYLE = non-global`) after writing
  `Muster.app.dSYM`; the bundling phase runs `dsymutil` on each Rust
  executable from cargo's objects, then `strip -x`, before signing. The
  release Cargo profiles (`src/muster`, `addons/l4forwarder`) keep `debug = 1`
  and add `lto = "thin"` and `codegen-units = 1`; they do not set `strip`,
  which would drop the Windows PDBs. `package-macos.sh` refuses a bundle
  whose stripped executables have no dSYM with the same UUID and keeps the
  dSYMs in `symbols/`, unpublished. (amended 2026-12-21)
- The root helper `dev.linsheng.muster.helper` is registered on its own with
  `SMAppService.daemon`. It installs the Locked Use plugin and serves the
  network routes ([ADR 0004](0004-locked-use.md),
  [ADR 0002](0002-network.md)). It never writes the LaunchAgent. (was 0227,
  0405)

### 2. The daemon starts from a system LaunchAgent before the main page

- Shared Rust owns the startup decision in
  `muster-app-core/src/desktop_startup.rs`, through the C ABI
  `muster_desktop_check` and `muster_desktop_prepare`. The shell only
  performs the service actions Rust asks for (`Register`, `RecoverStopped`,
  `Install`, `Inspect`, `Reload`) and reports facts: whether the installed
  agent definition is missing, current or outdated; whether the job is
  absent, stopped or running; and whether it came from this system agent or
  another origin. Rust answers `Ready`, `Start` or `Migrate`. (was 0021,
  0227, 0405)
- Preparation is single-flight and bounded. Rust probes the socket first; a
  healthy daemon needs no action. Otherwise it requests the action, waits up
  to 5 seconds, requests one stopped-job recovery, then waits up to
  10 seconds. Cancelling releases the admission. A running job is never
  stopped: a stopped job is kickstarted without `-k`. Required approval is
  reported, never bypassed. (was 0021, 0227)
- launchd runs `musterd --log` from
  `/Library/LaunchAgents/dev.linsheng.musterd.plist` with `RunAtLoad`,
  `KeepAlive`, `ProcessType` Interactive, `LimitLoadToSessionType` Aqua and
  `AssociatedBundleIdentifiers` set to the app. Every console user gets a
  daemon at login. The plist is written from the template in
  `Contents/Resources/SystemLaunchAgent`, from its bytes only, so it never
  carries a quarantine attribute; an installed plist with quarantine counts
  as stale. (was 0227, 0405)
- Only the installed copy manages launchd: `/Applications/Muster.app` with
  no `MUSTER_DIR` (`MacInstall.isInstalled`). A development build attaches
  to a daemon started by hand and says so before its main page. (was 0021,
  0405)
- Opening the installed app prepares a missing or unresponsive daemon by
  itself, including the administrator prompt when the plist must be
  written. The password is needed for the first install, for moving an older
  job, and when the template changed; never for a start, a restart, or an
  update with an unchanged template. The root write runs through
  `osascript ... with administrator privileges` with paths passed as
  arguments; a cancelled prompt (`-128`) is reported. (was 0227, 0405)
- Moving a healthy older job (the earlier `SMAppService.agent` registration)
  is an explicit choice. When the job is absent, the app tries the system
  agent first and leaves the older registration alone, since both share the
  label. It removes the older registration only for a verified loaded job
  of another origin. Approval state is read from the daemon's own service
  status. (was 0405)
- The main window opens only once the daemon's socket answers. The app
  starts the core whether or not a window opens. (was 0227)

### 3. The daemon in the window server and Launch Services

- `musterd` takes the window-server connection only on its main thread and
  only when it runs from an `.app`'s `Contents/MacOS`
  (`muster_platform::macos::events::AppEvents::take`). It sets the
  activation policy to prohibited, so it has no Dock tile and no menu bar.
  (was 0123, 0132, 0164)
- The runtime runs on a `musterd-runtime` thread with an 8 MiB stack. The
  main thread serves the window server's event queue in its own loop, so
  the window server (and Activity Monitor) never flags the daemon as not
  responding. It does not use `NSApplication` `run`, whose quit handler
  would skip the daemon's shutdown. Exit codes are 0, 1 and 101. (was 0164)
- macOS sends launch requests to the bundle's identity, which can reach the
  daemon. The daemon hands them to the app
  (`muster_platform::macos::handoff`): "reopen" and "open URL" go to a
  running app process without reply, or start the app with `/usr/bin/open`.
  URLs are validated first, retries are bounded to 10 seconds, one open
  runs at a time, and logs never contain the URL. After a handoff the
  daemon sets its policy back to prohibited and reads it back. "Open
  application" and "quit" are not handled. (was 0185)
- The daemon's Launch Services record under the app's identity exists
  whether or not it sets a policy; it is the price of sharing the bundle for
  TCC. Setting the policy only decides its type, background-only, and so
  removes the Dock tile. (was 0127, 0132)

### 4. Permissions and the setup page

- Rust decides the setup page in `render::desktop_setup`. It lists
  Accessibility, Screen Recording and the Locked Use plugin. The page opens
  by itself only while Accessibility is missing, or once after the grant
  lands in this app run, and stays closed once dismissed. Settings opens the
  same page. Phones and other platforms never show it. (was 0124, 0125,
  0227)
- Accessibility is granted to the `musterd` row. Screen Recording is one
  grant shown as both the Muster and the `musterd` rows. macOS caches the
  daemon's answer for the life of the process, so the app cannot see a new
  grant land; the page offers a restart whenever Screen Recording is
  missing. The request is the local-only RPC `DeviceRequestScreenRecording`.
  An absent permission (an older macOS) is not asked for. (was 0124, 0125)
- Terminal Automation is not on this page. The Terminals page asks for it
  through `render::terminal_authorization`, and only for the one terminal
  app that is the source: iTerm2 needs Automation and its Python API;
  Ghostty needs Automation only ([ADR 0015](0015-terminals.md)). (was 0124)
- Apple Events checks never block the daemon's runtime. One probe thread
  (`muster_platform::probe`) runs one check at a time. Device state reads
  the latest answer up to 2 seconds old and never prompts; an explicit
  request waits up to 60 seconds for a fresh answer. Values are `granted`,
  `missing`, `not_running`, `not_installed` and `unavailable`. (was 0399)
- The page and its fields are observations. Locked Use, Accessibility
  control and terminal checks stay responsible for each operation
  ([ADR 0006](0006-accessibility-control.md)). (was 0124, 0227)

### 5. A full restart restarts every Muster process

- "Restart Muster" and an update's exit take one path, `DesktopRestart`.
  Rust's `can_restart_desktop` refuses it during Locked Use, on a locked
  screen, during a send, or while a terminal is open. (was 0227, 0406)
- The app first dismisses the setup sheet through the core and aborts the
  modal, then terminates, with a forced exit after 2 seconds. A detached
  relauncher waits for the app (10 seconds, then `SIGTERM`, then `SIGKILL`
  after 2 seconds, each time checking the process name). It stops the
  daemon with `launchctl kill SIGTERM`, stops the other processes under
  `Contents/` (not the command line or the root helper), escalates to
  `SIGKILL` after 10 seconds, kickstarts the job without `-k`, and opens
  the app with `--muster-restarted`. An update opens it with
  `--muster-updated` ([ADR 0021](0021-updates-and-distribution.md)). Both
  flags mark an automatic start. The relauncher logs to
  `~/Library/Logs/Muster/relaunch.log`. (was 0227, 0406)

### 6. Keep Awake

- The app menu has Keep Awake and Keep Screen On. The choice lives in the
  app's user defaults (`keepAwake`, default on; `keepAwakeDisplay`). The app
  runs one `caffeinate` child bound to its own process (`-w`), restarts it
  after a second if it exits, and ends it on quit. This is shell-only: no
  ABI and no daemon state. Development builds have no such menu. (was 0084)

### 7. Settings

- Each native settings surface is grouped into categories: General,
  Appearance, Agent on Apple viewers and supported desktops, members, access to this device,
  this device, shared Macs, displays, integrations and file protection. Signed member permissions sit
  under the named device; the receiving policy sits under this device. The
  editors use the existing Shared Rust intents and daemon authorization,
  keep unedited policy fields, and offer explicit removal of retained
  port grants. (was 0315)
- On a local Mac host, Provider & Route follows Appearance. It manages
  endpoints, installed adapters, login and ordered groups. Agent follows it
  and assigns services, models, glossary and voice settings. Both edit the
  same revision through Shared Rust. Keep previous LLM API and AX Agent
  links pointing to Agent. Embedded viewers only see translation preferences
  there. See [ADR 0033](0033-model-gateway.md).
- General holds the relay address. Route old Network links to General.
  Appearance holds conversation styling, message types, merge choices and
  layout. The group editor previews the exact current draft before Save.
  The viewer uses the group membership and headings supplied by Shared Rust
  ([ADR 0010](0010-conversation-view.md)).
  Displays only appears for supported monitors. Agent has a single AX
  connection picker. Show custom endpoint credentials and testing only
  for that choice. App restrictions and optional error images remain
  independent of the selected gateway.
- General starts with the app card: version and short commit from the
  device's own build report, with a copy button. When Rust says updates are
  supported, the update section follows
  ([ADR 0021](0021-updates-and-distribution.md)). General ends with the
  Apache-2.0 line and an open-source acknowledgements page.
  `scripts/generate-acknowledgements.py` writes
  `Acknowledgements.generated.swift` from `cargo metadata --locked` and
  `Package.resolved`. (was 0373)

### 8. Display strings in English and Simplified Chinese

- Every shell shows English (the fallback) or Simplified Chinese. Rust text
  comes from `muster-i18n` (`catalog/<domain>.toml`, checked at build time)
  in the locale the shell passes to `muster_core_new`, `muster_set_locale`
  and the `SetLocale` intent. Daemon text that crosses the wire is keyed
  (`DisplayText`) and rendered in the reader's language. (was 0412)
- Each shell keeps its own strings in its platform catalog: Apple
  `Localizable.xcstrings` and `InfoPlist.xcstrings`; Android `values` and
  `values-zh-rCN`; HarmonyOS `base` and `zh_CN`; Windows `Strings.resx` and
  `Strings.zh-Hans.resx`. The Apple choice lives in `AppleLanguages`; the
  Windows choice in `HKCU\Software\Muster\Desktop\Language`. (was 0412)
- The experimental GPUI viewer stores `system`, `en` or `zh-Hans` in
  `gpui-desktop/display-language`. Shared Rust resolves the choice and
  atomically replaces the file under the viewer lock. Apply the choice to
  GPUI Kit, Rust strings and AppCore (`SetLocale`) only after a successful
  save. Leave translation preferences and other clients unchanged.
  Settings search accepts terms from either language and ranks matching
  page names first. Return opens only a visible result outside IME composition.
- Shells never branch on display text; meaning travels in fields such as
  `ChatBlock.tone`. Not translated: Accessibility labels used for matching,
  protocol literals, logs, errors below `muster-agent`, and glossary terms
  kept in English inside Chinese text. `scripts/check-i18n.py` checks the
  catalogs. (was 0412)

### Model groups in Agent

The local Mac form edits ordered model groups alongside providers. It
offers devices from the host projection, with port and prefix inputs.
Only the daemon probes saved members and selects a model. A discovery
or diagnostics refresh does not send draft keys. See [ADR 0033](0033-model-gateway.md).

## Alternatives

- **Move the daemon out of the bundle** to keep it off the Dock. Rejected:
  the grants filed under its path would be lost. (was 0123)
- **Drop the activation-policy call** in the belief that it created the
  duplicate Launch Services record. Reversed: the record exists either way,
  and without the call the daemon is a foreground process with its own Dock
  tile. (was 0127, 0132)
- **Leave the main thread parked in the async runtime.** Rejected: the
  window server marks a registered process that never reads its event queue
  as not responding. (was 0164)
- **Run `NSApplication` on the daemon's main thread.** Rejected: its quit
  handler ends the process without the daemon's shutdown. (was 0164)
- **Register the daemon with `SMAppService.agent`.** Replaced by the system
  LaunchAgent, which every console user gets and which survives rebuilds.
  The old plist stays in the bundle only so the app can unregister it.
  (was 0227, 0405)
- **Let the root helper write the LaunchAgent.** Rejected: it widens the
  helper's privileges for a one-time install. (was 0405)
- **Wait for the Screen Recording grant to land.** Not possible: the
  daemon's answer is cached for its life. (was 0125)

## Consequences

- A duplicate Launch Services record for the bundle exists (the daemon's,
  background-only). It is accepted. (was 0132, 0185)
- The first install and template changes need an administrator password.
  macOS may still ask the owner to approve background items. (was 0405)
- A missing or new Screen Recording grant always costs a full restart.
  (was 0125)
- Removal is manual: `launchctl bootout`, then removing the plist with
  `sudo`, then the app. (was 0227)
- The acknowledgements list is regenerated by hand after a dependency
  change; no check catches a stale list. (was 0373)
- Accessibility labels used to find controls stay untranslated, so
  matching works in either language. (was 0412)
- Stripped executables symbolicate only with the matching dSYMs, which each
  Mac release must keep. LTO and a single codegen unit make release Rust
  builds slower on every platform. Function names in a raw macOS crash
  report need the dSYM. (amended 2026-12-21)

## Verification

- Rust: `muster-app-core/src/desktop_startup.rs` tests (actions, waits,
  automatic preparation, cancellation); `render.rs` tests for the setup page
  and terminal authorization; `muster-platform/src/macos/events.rs`,
  `macos/handoff.rs` and `probe.rs` unit tests; `muster-i18n` catalog tests.
- Swift: `Tests/MusterCoreTests/DesktopLaunchAgentTests.swift` (relauncher
  script, process selection), `DesktopStartupTests.swift`,
  `KeepAwakePreferenceTests.swift`, `SettingsNavigationTests.swift`,
  `AccessAndMembersSettingsTests.swift`.
- Scripts: `scripts/check-i18n.py`.
- Open acceptance on an installed, signed build: the first-install and
  migration prompts, the Screen Recording restart, launch-request handoff
  (Dock click, URL open) while the app is closed, and a full restart from
  the setup page. These need a real Mac and the owner's approval prompts.
  Whether the handoff triggers an Automation prompt on a signed release is
  unverified.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0021](archive/0021-desktop-startup-retry.md) | Retry the complete desktop startup through Shared Rust | Amended by 0227 and 0405: §2 |
| [0084](archive/0084-keep-awake-menu.md) | Keep Awake and Keep Screen On in the Mac app menu | In force: §6 |
| [0123](archive/0123-the-daemon-leaves-the-dock.md) | The daemon leaves the Dock instead of moving out of the bundle | Reversed by 0127; its outcome restored by 0132 and replaced by 0164: §1, §3 |
| [0124](archive/0124-prompt-for-screen-recording-and-move-terminal-authorization.md) | Prompt for Screen Recording at startup, and move terminal authorization to the Terminals page | Amended by 0125 and 0227: §4 |
| [0125](archive/0125-screen-recording-is-the-bundles-and-only-a-restart-takes-it.md) | Screen Recording is the bundle's, and only a restart takes it | In force: §4 |
| [0127](archive/0127-the-daemon-stays-out-of-launch-services.md) | The daemon stays out of Launch Services instead of leaving the Dock | Reversed by 0132 |
| [0128](archive/0128-the-panel-helper-keeps-its-own-identity.md) | The AppKit panel helper ships outside `Contents/MacOS` | In force: §1 |
| [0132](archive/0132-restore-the-daemons-background-registration.md) | Restore the daemon's background registration, and the Dock tile goes | Amended by 0164: §3 |
| [0164](archive/0164-the-daemons-main-thread-serves-the-window-server.md) | The daemon's main thread serves the window server's event queue | In force: §3 |
| [0185](archive/0185-the-daemon-hands-launch-requests-to-the-app.md) | The daemon hands launch requests to the app | In force: §3 |
| [0227](archive/0227-system-launchagent-startup-gate-and-full-restart.md) | musterd runs from a system LaunchAgent, the app starts it before its main page, and a restart restarts every Muster process | Amended by 0405 and 0406: §2, §4, §5 |
| [0315](archive/0315-grouped-settings-and-permission-editors.md) | Group settings and expose permission controls | In force: §7 |
| [0373](archive/0373-settings-general-about-and-acknowledgements.md) | Put the build, updates and open-source acknowledgements in General settings | In force: §7 (update state: ADR 0021) |
| [0399](archive/0399-apple-events-permission-checks-off-the-runtime.md) | Ask Apple Events permission off the daemon's runtime | In force: §4 |
| [0405](archive/0405-macos-launchagent-local-install-and-autostart.md) | Create the macOS LaunchAgent locally and start services automatically | In force: §1, §2 |
| [0406](archive/0406-dismiss-the-setup-sheet-before-restarting.md) | Dismiss the setup sheet before restarting the Mac app | In force: §5 |
| [0412](archive/0412-display-strings-in-english-and-chinese.md) | Display strings in English and Simplified Chinese | In force: §8 (applies to every shell) |

## Amendments

- 2026-12-31. Allow a per-viewer language and bilingual search so users
  can find settings even when the system language differs. Verified profile
  isolation and write failures in Rust, filtered navigation in GPUI and
  both overrides across macOS window restarts.

- 2026-12-30. Separated local providers and routing from Agent service
  assignments so owners can manage accounts independently. Verify sidebar
  order, legacy links and embedded visibility with SettingsNavigationTests.

- 2026-12-29. Use shared managed selections to prevent account fallback. Verify form state and platform build checks. Hardware acceptance remains separate.

- 2026-12-29. Keep the route editor with the existing local service
  settings. Verify saved selections and provider removal in the Swift tests.

- 2026-12-27. Group translation controls in Agent so engine, language
  and display choices are available together, including on an embedded
  viewer. Verify navigation with and without host services.

- 2026-12-25. Add editable group headings and per-group initial display
  to Appearance. Verify renamed picker entries and preview round trips.

- 2026-12-25. Merge both Agent settings destinations so an overridden
  endpoint cannot appear as a second active configuration. Verify both
  links, single-service support, embedded exclusion and editor visibility.

- 2026-12-25. Put Merge messages alongside the message display choices.
  Verify localized controls, retained preferences and Mac disclosure layout.

- 2026-12-25. Separate appearance, monitor controls and AX Agent so each
  can be reached independently. Test navigation and keyboard handling in
  the viewer and native Mac tests.

- 2026-12-25. Move relay configuration to General and group conversation
  settings in Displays so monitor availability cannot hide them. Organize
  gateway editing by service. Verify navigation and draft handling in tests.

- 2026-12-25. Limit LLM API settings to the host desktop. The shared
  settings target and navigation tests cover unsupported mobile viewers.

- 2026-12-24. Give LLM API a direct destination on Mac and iPhone so
  gateway and model choices are discoverable without opening General.
  Verify support gating, page identity, sidebar selection and phone
  navigation with Rust and Apple settings tests.

- 2026-12-21. The 1.9.4 app shipped its executables with full symbol
  tables: `__LINKEDIT` was 59 MB of the 128 MB app executable and 19 MB of
  the 59 MB daemon. `strip -x` on 1.9.4's copies cut them to 79 MB and 41 MB
  (36.5 to 29.9 MB and 19.2 to 16.8 MB compressed). Strip Release
  executables after writing their dSYMs, add thin LTO with one codegen unit
  to the release Cargo profiles, and check dSYM UUIDs when packaging. The
  owner dropped merging the executables into one multi-call binary: each
  process keeps its own signing identifier (§1). Thinning Velopack's
  universal `UpdateMac` to arm64 was also left out: vpk copies it from its
  own install with no override. The LTO build and the size of a stripped
  Release bundle are recorded below when measured.
