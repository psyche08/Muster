# The Mac app and daemon

Decisions: [ADR 0018](adr/0018-mac-app.md).

This document describes how Muster runs on a Mac: the processes in the
bundle, how the daemon starts, which permissions it needs, how a restart
works, and where each piece of state lives. For the file layout, building,
installing and running by hand, see the
[MusterApp README](../src/native/apple/MusterApp/README.md). For the
permission page a person sees, see [MAC_SETUP.md](MAC_SETUP.md). Updates
and packaging are in [DESKTOP_UPDATES.md](DESKTOP_UPDATES.md); the menu bar
panel and displays are in [desk and displays](architecture/desk-and-displays.md).

## Processes

| Process | Path in `Muster.app` | Role |
|---|---|---|
| App | `Contents/MacOS/Muster` | SwiftUI shell over the Rust core (`muster_ffi`). Renders view models, sends intents, performs effects. |
| Daemon | `Contents/MacOS/musterd` | The device's state, network, Accessibility and Screen Recording work. Run by launchd. |
| Command line | `Contents/Helpers/muster` | Talks to the daemon's socket. |
| Panel helper | `Contents/Helpers/muster-panel` | Borderless AppKit panels the daemon cannot draw: the Locked Use cover and watchdog, display blackout, monitors, notices, pasteboard. Signed as `dev.linsheng.muster.panel`. |
| Root helper | `Contents/Library/LaunchServices/muster-helper`, registered with `SMAppService.daemon` from `Contents/Library/LaunchDaemons` | `dev.linsheng.muster.helper`: Locked Use plugin installation and network routes. |

The daemon stays in `Contents/MacOS` because macOS files its privacy
grants under that path and the app bundle. Nothing else that uses AppKit
may live there: an AppKit process in `Contents/MacOS` registers with Launch
Services under the app's identity.

## Where state lives

| State | Owner | Where |
|---|---|---|
| Device store, socket, keys' metadata | musterd | `~/Library/Application Support/Muster/` (`musterd.db`, `musterd.sock`) |
| LaunchAgent | launchd, written once by the app | `/Library/LaunchAgents/dev.linsheng.musterd.plist`, from the template in `Contents/Resources/SystemLaunchAgent` |
| Startup decision | Shared Rust | `muster-app-core/src/desktop_startup.rs` |
| Setup page and terminal authorization | Shared Rust | `render::desktop_setup`, `render::terminal_authorization` in `muster-app-core/src/render.rs` |
| Permission observations | musterd | `DeviceState.accessibility`, `screen_recording`, `iterm2_automation`, `ghostty_automation`, `locked_use_setup` |
| Keep Awake choice | App | User defaults `keepAwake` (default on) and `keepAwakeDisplay` |
| Display language | App and system | The app's `AppleLanguages` preference |
| Logs | Each process | `~/Library/Logs/Muster/` (`musterd.log`, `app.log`, `relaunch.log`); see [DIAGNOSTICS.md](DIAGNOSTICS.md) |

## Starting the daemon

The app starts its core once per process (`MusterModel.startOnce`),
whether or not a window opens. The main window waits until the daemon's
socket answers; until then `DesktopGateView` shows what Rust decided.

1. The shell calls `muster_desktop_check(socket, managed, automatic,
   action)`. `managed` is true only for `/Applications/Muster.app` without
   `MUSTER_DIR` (`MacInstall.isInstalled`). A development build is never
   managed: it waits for a daemon started by hand.
2. Rust asks the shell to `Inspect` and gets facts back: whether the
   installed plist is missing, current or outdated; whether the job is
   absent, stopped or running; and whether it came from the system agent
   or another origin.
3. Rust answers `Ready`, `Start` or `Migrate`. A managed Mac prepares
   automatically: `muster_desktop_prepare` asks the shell to `Install`,
   `Register`, `Reload` or `RecoverStopped`, waits up to 5 seconds, tries
   one recovery, then waits up to 10 seconds.
4. The shell's adapter is `DaemonAgent` (`MusterUI/DaemonAgent.swift`). It
   writes the plist through an administrator prompt (`osascript`) only when
   the plist is missing, outdated or carries quarantine, then bootstraps or
   kickstarts the job. It never stops a running job.

Moving an older `SMAppService.agent` job to the system agent is an explicit
choice; the bundle keeps the old plist only to unregister it. The root
helper is registered separately and never writes the LaunchAgent.

## The daemon and the window server

`musterd` takes a window-server connection only on its main thread inside
a bundle (`muster_platform::macos::events::AppEvents::take`). It sets its
activation policy to prohibited, so it has no Dock tile. Its runtime runs
on the `musterd-runtime` thread; the main thread reads the event queue so
the system never reports it as not responding.

macOS may deliver a Dock click or a URL open to the daemon, since it shares
the bundle's identity. `muster_platform::macos::handoff` forwards "reopen"
and "open URL" to the running app, or starts the app with `/usr/bin/open`.
URLs are validated, retries stop after 10 seconds, and URLs never reach
the log.

## Permissions

| Permission | Granted to | Asked from | Takes effect |
|---|---|---|---|
| Accessibility | the `musterd` row | Setup page (local-only RPC) | at once |
| Screen Recording | one grant shown as Muster and `musterd` | Setup page (`DeviceRequestScreenRecording`) | after "Restart Muster" |
| Locked Use plugin | root helper installs it | Setup page | after installation is verified |
| Apple Events for iTerm2 or Ghostty | the daemon | Terminals page ([TERMINAL_DEV.md](TERMINAL_DEV.md)) | at once |

The setup page opens by itself only while Accessibility is missing, or
once after the grant lands in this run. Settings opens the same page.
Apple Events checks run on the `muster-probe` thread
(`muster_platform::probe`): reading state uses the last answer up to
2 seconds old and never prompts; an explicit request waits up to
60 seconds.

The page shows observations only. Each operation still checks its own
permission ([AGENT_CONTROL_DESIGN.md](AGENT_CONTROL_DESIGN.md),
[LOCKED_USE.md](LOCKED_USE.md)).

## Restarting

"Restart Muster" and an update's exit both use `DesktopRestart`
(`MusterUI/DesktopRestart.swift`). Rust's `can_restart_desktop` refuses
during Locked Use, on a locked screen, during a send, or while a terminal
is open.

The app dismisses the setup sheet, terminates, and leaves a detached shell
script that waits for the app, stops `musterd` and every other process
under `Contents/` (except the command line and the root helper), kickstarts
the job and reopens the app with `--muster-restarted`. Test overrides:
`MUSTER_RELAUNCH_LOG`, `MUSTER_APP_TICKS`, `MUSTER_STOP_TICKS` and
`MUSTER_OPEN`.

## Keep Awake

`KeepAwakeCommands` (`MusterUI/KeepAwake.swift`) adds Keep Awake and Keep
Screen On to the app menu. `Caffeinate`
(`MusterCore/Display/Caffeinate.swift`) runs one `caffeinate -imsu` (or
`-dimsu`) bound to the app with `-w`, restarts it after a second, and ends
it on quit. The daemon knows nothing about it.

## Settings

In the [experimental GPUI viewer](CONVERSATION_WORKBENCH.md#experimental-gpui-desktop-client),
choose System, English or 简体中文 in Settings → Overview. This takes
effect immediately. System uses the Mac language at launch. The choice
is stored in `gpui-desktop/display-language` under the viewer's data
directory. It leaves the native Mac client and message translation alone.
Search accepts English and Chinese together and can open the first
available page with Return.

`MusterUI/Settings/SettingsCategory.swift` lists the categories. They include General, Appearance, Provider & Route, Agent,
members, access to this device, this device, shared Macs,
displays, integrations and file protection. Each maps to a Rust settings
section. On Mac and iOS, [Agent](CONVERSATION_WORKBENCH.md#llm-api-gateways)
contains translation engine, language and display preferences. On Mac it
also groups independent service selections, voice input
(ASR) and the translation glossary on one page. General contains the relay address.
Appearance holds conversation preferences, including the
[Merge messages](CONVERSATION_WORKBENCH.md#which-steps-appear) choices
for six types of work steps. In [Group headings](CONVERSATION_WORKBENCH.md#editing-group-headings),
edit a group's name, heading format and initial display. Preview and validation
use the transcript formatter in Shared Rust. Displays contains only monitor controls.
In Agent, select a named gateway, a [model route](MODEL_GATEWAY.md) or
Custom endpoint for AX. Provider & Route is separate on a local Mac host. Its Providers tab
lets the owner search, enable or disable entries, edit API access, select
VNet targets and sign in to installed extensions. Routing shows ordered
members and recent attempts. Drag a member or use the arrows to reprioritize.
Save changes before leaving either page.
Only Custom endpoint shows the standalone credentials and connection test.
Optional recovery images and app restrictions apply to all choices. Integrations holds Multica.
This configures sessions hosted by this Mac. A controller uses the session
host's services. The phone has no gateway settings page.
General (`SettingsGeneral.swift`) shows the build from
`DeviceInfo`, the update section when `DesktopUpdateView` is supported, and
the acknowledgements. Regenerate them after a dependency change:

```sh
cd src/native/apple/MusterApp
python3 scripts/generate-acknowledgements.py
```

## Display strings

Every shell shows English or Simplified Chinese. Rust text comes from
`src/muster/crates/muster-i18n/catalog/*.toml` in the locale the shell
passes at startup and with `SetLocale`. Daemon text that crosses the wire
is keyed (`DisplayText`) and rendered in the reader's language. The Apple
shell's own strings are in `Apps/Shared/Localizable.xcstrings` and
`Apps/macOS/InfoPlist.xcstrings`. Accessibility labels used for matching,
protocol literals and logs are not translated. Run
`python3 scripts/check-i18n.py` after changing a catalog.

## How to test

- Rust: `cargo test -p muster-app-core desktop_startup`, the `render.rs`
  setup tests, and `cargo test -p muster-platform` (events, handoff,
  probe) on a Mac.
- Swift: `Tests/MusterCoreTests/DesktopLaunchAgentTests.swift`,
  `DesktopStartupTests.swift`, `KeepAwakePreferenceTests.swift`,
  `SettingsNavigationTests.swift`.
- On an installed, signed build: first install and migration prompts, the
  Screen Recording restart, a Dock click and a URL open while the app is
  closed, and a full restart. These need a real Mac and the owner's
  approval.

## Limits

- The daemon has a background-only Launch Services record under the app's
  identity. It is expected.
- A new Screen Recording grant needs a full restart.
- The first install and template changes need an administrator password.
- Removal is manual; see the
  [MusterApp README](../src/native/apple/MusterApp/README.md).

### Managed CLI selection

Mac owners enable CLI consumers per group and select an approved version for Multica tasks.
The shared Rust core validates host choices and rejects stale handles.
Personal CLI models and managed selections are mutually exclusive.
See [model gateway](MODEL_GATEWAY.md).
