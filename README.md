# Muster

**English** | [简体中文](README.zh-CN.md)

Muster is a cross-device agent workspace. It joins your Macs, Windows PCs,
Linux servers and phones into one private network whose members are
identified by hardware keys, and lets you watch and drive coding agents,
terminals and desktops on one device from any other.

- [Features & usage](#features--usage): [features](#features),
  [platforms](#platforms), [install](#install),
  [getting started](#getting-started), [using Muster](#using-muster)
- [Development & documentation](#development--documentation)

## Features & usage

### Features

- **A private device network.** Every device has a non-exportable hardware
  key (Secure Enclave, Android Keystore/StrongBox, HUKS or TPM). You pair
  devices with a QR code or a text invite; traffic between them is
  end-to-end encrypted, and the relay that helps them meet is not trusted.
  An administrator decides what each member may do, and a revoked device is
  cut off within seconds.
- **Virtual IPs between desktops.** Each desktop member gets a stable
  virtual IP that ordinary software such as SSH and VNC can use, limited to
  the ports you grant. Phones use a built-in SSH client instead of a VPN.
- **Agent sessions on your other devices.** View and control Codex and
  Claude desktop sessions (and the DeepSeek Harness and Orca apps) from a
  phone or another computer: read the conversation, send prompts, answer
  approvals and interrupt. Muster can also run the Codex and Claude Code
  CLIs itself in a directory you choose, and list the ordinary chats of the
  ChatGPT and Claude desktop apps.
- **Remote terminals.** See and type into iTerm2, Ghostty and tmux
  terminals on a Mac, and shells (including WSL) on Windows and Linux.
- **Locked Use.** Work in a desktop app on a Mac whose screen is locked:
  the Mac unlocks briefly under a black cover, does the work and locks
  again, under a short-lived signed authorization.
- **Remote desktop.** View or control a Mac or Windows desktop from another
  computer, an iPhone or a HarmonyOS phone, with view-only and control
  permissions granted per device.
- **File protection (macOS).** Keep chosen files and folders away from
  chosen programs with an optional Endpoint Security extension.
- **Keyboard, mouse and displays (macOS).** Share one keyboard and mouse
  between Macs and adjust display brightness from the menu bar.
- **Chrome integration.** A browser extension lets agents work with web
  pages through the same authorization.

### Platforms

| Platform | What it does |
|---|---|
| macOS 14 or later, Apple silicon | Full desktop: app, daemon and command line; offers agents, terminals, Locked Use, remote desktop and file protection |
| Windows x64 | Full desktop: app, daemon and command line; offers chats in the Claude and ChatGPT desktop apps, terminals and remote desktop |
| Linux | Headless network node and server, with a terminal dashboard (`muster tui`); needs a TPM 2.0 |
| iPhone and iPad | Client: agents, terminals, remote desktop viewer, SSH |
| Android | Client: agents, terminals, SSH |
| HarmonyOS | Client: agents, terminals, remote desktop viewer, SSH |

Phones are clients only: they connect to desktops and do not offer agent or
terminal services themselves.

### Install

Muster is published in two places. Both serve the same versions; see
[Desktop updates](docs/DESKTOP_UPDATES.md) and
[ADR 0021](docs/adr/0021-updates-and-distribution.md) for the details.

- **[GitHub releases](https://github.com/psyche08/Muster/releases)** carry
  the Mac package (`Muster-<version>-macos-arm64.zip`) and a `SHA256SUMS`
  file, and, when published for that version, the Android APK, the
  HarmonyOS HAP and the Windows MSI. Each release lists what it carries.
- **The download page, <https://linsheng.dev:8443/muster/>**, offers the
  Mac package, the iPhone and iPad installation for registered devices and,
  for coordinated releases, the Windows MSI and Android APK.

**macOS.** Download the Mac package from either place, unzip it and move
`Muster.app` to `/Applications`. Both packages are notarized builds of the
same commit and update themselves from the same signed feed (Settings ›
Muster Updates; **Automatic updates** is on by default). The two differ in
one way: the download site's build fills the
[file protection](docs/FILE_PROTECTION.md) page with the publisher's
policy as an editable draft, while GitHub's starts empty. Nothing is
enforced until you install it, and a Mac installed from GitHub receives the
site's build at its first automatic update. Install the published package,
not a build of your own: only the published package can update itself.

**Windows.** Download the x64 MSI and its `Install-MsiChannel-<version>.ps1`
script, check them against the published SHA-256 values, and run the script
in an elevated PowerShell as described in the
[Windows README](src/native/windows/README.md#install-or-update). Later
updates install through the `MusterUpdate` service without asking for
administrator rights again.

**iPhone and iPad.** Install from the download page on a registered device.
Builds are also distributed separately through TestFlight.

**Android.** Install `Muster-<version>-android.apk` from the GitHub release.

**HarmonyOS.** Installation goes through Huawei's designated-device
release, so only devices listed in its profile, with developer mode on, can
install; see the [HarmonyOS README](src/native/harmonyos/muster/README.md).

Phones do not update themselves. When a newer version is published, the app
reminds you at most once a day and opens the page to install it from.

### Getting started

1. **Install Muster on a desktop and grant its permissions.** On a Mac, the
   first launch shows a setup sheet: allow `musterd` under Privacy &
   Security › Accessibility, approve Muster's background service in Login
   Items (for Locked Use), and, for iTerm2 terminals, turn on iTerm2's Python
   API. See [Mac setup](docs/MAC_SETUP.md).
2. **Pair your other devices.** An administrator device shows a QR code;
   scan it with the new device. Between two desktops, send the invite as
   text instead: **Join with an invite** in the desktop app, or
   `muster invite` and `muster join <invite>` on the command line. The
   administrator reviews the new device and chooses what it may do before
   accepting it. See [Identity and trust](docs/architecture/identity-and-trust.md).
3. **Turn on what each desktop offers.** Agent and terminal sharing are off
   on a new Windows desktop until you enable them, and each desktop decides
   which members may use its services.

### Using Muster

| To | Read |
|---|---|
| Open, follow and reply to agent sessions | [Agent interface](docs/AGENT_INTERFACE.md), [Conversation workbench](docs/CONVERSATION_WORKBENCH.md) |
| Start Codex or Claude Code CLI sessions that Muster runs | [Native CLI sessions](docs/NATIVE_CLI.md) |
| Create, resume and end sessions in the desktop apps | [Native sessions](docs/NATIVE_SESSIONS.md) |
| Browse desktop chats and sessions | [Session catalog](docs/CHAT_CATALOG.md) |
| Use the Orca app or the DeepSeek Harness | [Orca adapter](docs/ORCA_ADAPTER.md), [DeepSeek Harness](docs/DEEPSEEK_HARNESS.md) |
| Use remote terminals | [Terminals](docs/TERMINAL_DEV.md) |
| Work on a locked Mac | [Locked Use](docs/LOCKED_USE.md), [Presence enrollment](docs/PRESENCE_ENROLLMENT.md) |
| View or control another desktop | [Remote desktop](docs/REMOTE_DESKTOP.md) |
| Protect files on a Mac | [File protection](docs/FILE_PROTECTION.md) |
| Log in over SSH with a Muster device key | [OpenSSH](docs/OPENSSH.md) |
| Run the Mac app, daemon and command line | [Mac app](docs/MAC_APP.md) |
| Run the Windows app | [Windows app](docs/WINDOWS_APP.md), [Windows README](src/native/windows/README.md) |
| Use the phone apps | [Mobile apps](docs/MOBILE_APPS.md) |
| Use the Chrome extension | [Browser extension](src/browser/agenthalo-extension/README.md) |
| Run Multica tasks on a Mac | [Multica runbook](src/muster/deploy/multica/README.md) |
| Update Muster | [Desktop updates](docs/DESKTOP_UPDATES.md) |
| Send a problem report or read logs | [Diagnostics](docs/DIAGNOSTICS.md) |
| See what each release shipped | [Releases](docs/RELEASES.md) |

On a Mac, the command line is `Muster.app/Contents/Helpers/muster`; it
talks to the local daemon. `Contents/MacOS/muster` is the app itself.

## Development & documentation

- **Rules for contributors and coding agents:** [AGENTS.md](AGENTS.md).
  Business logic lives in Shared Rust; the platform apps stay thin.
- **Documentation index:** [docs/README.md](docs/README.md).
- **Architecture:** [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), with the
  crate map in [docs/MODULES.md](docs/MODULES.md), wire formats in
  [docs/PROTOCOL.md](docs/PROTOCOL.md) and the threat model in
  [docs/SECURITY.md](docs/SECURITY.md).
- **Decision records:** [docs/adr/](docs/adr/README.md), one per domain.
- **Build and test:**
  - Rust core: [src/muster/README.md](src/muster/README.md)
    (`cargo test --workspace` in `src/muster`).
  - Native apps: [src/native/README.md](src/native/README.md), then the
    [macOS and iOS](src/native/apple/MusterApp/README.md),
    [Windows](src/native/windows/README.md),
    [Android](src/native/android/muster/README.md) and
    [HarmonyOS](src/native/harmonyos/muster/README.md) READMEs.
  - Repository checks: `python3 scripts/check-public-content.py` and
    `scripts/check-adr.sh origin/main`; CI runs
    [`.github/workflows/muster.yml`](.github/workflows/muster.yml).
- **Public content:** [docs/PUBLIC_CONTENT.md](docs/PUBLIC_CONTENT.md).

## License

[Apache License 2.0](LICENSE).
