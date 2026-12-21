# Muster for Windows x64

## Install or update

Download the matching x64 MSI and `Install-MsiChannel-<version>.ps1`.
Verify both Authenticode signatures and published SHA-256 values. Close
Muster on the target machine. In elevated x64 PowerShell, run the script
with the Windows account that will use Muster. For example, when elevating
the enrolled account itself, run

    .\Install-MsiChannel-1.9.4.ps1 -Msi .\Muster-1.9.4-x64.msi -Account (whoami)

Use the enrolled user name or SID explicitly when elevating as another
administrator. The script can reuse the existing account on migration from
ZIP. It registers the interactive console task. Start the managed desktop
as the enrolled user from the Start menu. It retires the old versioned
shortcut and Chrome registration for that user.

WiX installs to `%ProgramFiles%\Muster\versions\managed`. The
`MusterUpdate` LocalSystem service starts on demand. Signed, newer release
updates use the service without per-update elevation. The service fetches
its own verified MSI and never installs a user-supplied path. Automatic
checks run hourly. Use Settings to check manually. See
[Desktop updates](../../../docs/DESKTOP_UPDATES.md) for packaging and logs.

The **Power** menu controls idle sleep while the desktop runs. **Keep Awake**
is on by default. Enable **Keep Screen On** to keep the display awake as well.
The desktop remembers both choices for the current Windows user.

Choose **Tools → Language** to show Muster in English or Simplified Chinese,
or to follow the Windows display language (**System**, the default). Text that
comes from the Muster core switches at once; the window's own labels switch
after Muster reopens. The choice is kept for the current Windows user.

The desktop opens maximized with its normal title bar. Reopening the shortcut
activates the current window. Close the GUI and reopen the shortcut to pick
up new UI code. The updater stops its own daemon before installation.
Updates leave the user identity, roster, SSH settings
and application data in place.

The desktop uses the signed-in user's TPM identity. On a computer already
running the standalone node, close that node before launching the full desktop
for the same account. An exclusive owner lock protects the identity and roster
against concurrent use. To keep running only the network node, leave the
desktop closed and keep the existing node running.

The MSI registers the protected release's Wintun helper as the
demand-start MusterNetwork service. The updating account can start the service
and query its status. The service accepts an adapter plan from the installed
sibling daemon over a local pipe owned by the configured account.
Closing the packet stream releases the adapter. Installations without the
service retain the interactive UAC helper under Program Files.

The automatic MusterStream service runs as LocalSystem and tracks the physical
console. Task Scheduler starts the enrolled account's ordinary stream worker.
The worker starts the private media engine only for an authorized viewer.
While a UAC prompt holds the secure desktop, the service starts
`muster-secure-surface.exe` for the worker so the viewer can see, but not
answer, the prompt (ADR 0016). The physical console must
provide a supported display surface. A disconnected RDP session can continue
hosting the device daemon and its desktop application integrations.

For background activation of an already enrolled full node, use
`musterd.exe --resume-existing-device <64-hex-device-id>` under the enrolled
user with an ordinary token. It shares the exclusive identity lock with
ordinary startup and requires the service for Wintun. The
`Muster.exe --connect-installed` entry attaches to that user's running node.
The installer currently retains interactive daemon startup. Start the desktop
from the Start menu. Agent and terminal sharing are off for a new
Windows policy. An administrator on the Muster network can review a joining
device's fingerprint and choose its scopes before accepting it.

The Chats page can control a local Claude or ChatGPT desktop app in an
unlocked interactive session. Keep the provider signed in. ChatGPT reads the
same typed local catalog used by the Mac client. The adapter checks the
provider identity and acts on individual UI Automation controls.

Choose **Tools → Presence key** to inspect candidate registration and network enrollment.
To register the local TPM-backed P-256 candidate, open **Settings** and choose
**Register presence candidate**. Complete the native Windows key-protection prompt. An existing network
administrator can then enroll the public candidate as described in
[Presence enrollment](../../../docs/PRESENCE_ENROLLMENT.md). Every protected
signature requires the key provider's interactive authorization. Windows Hello
local confirmation is independent of this key.

To use the Chrome integration, load the
active release's AgentHaloBrowser folder as an unpacked extension in Chrome.
After an extension update, load the folder shown in the browser setup screen.

## Develop as a standard user

For repeatable GUI input, screenshots and high-DPI checks, see the
[Windows agent development and debugging guide](../../../docs/WINDOWS_AGENT_DEVELOPMENT.md).

From a PowerShell 7.4 or later shell with Cargo, the MSVC tools, protoc and the
.NET 10 SDK, use the following from the repository root:

    ./src/native/windows/dev.ps1

This builds a desktop client and the Rust FFI into a user-writable Cargo
target directory and opens **Muster (development)**. Start the installed
Muster node once before using this mode. Close the current GUI before launching a different client build. Installed
and development clients share a single main window. Client restarts reuse
its owner-checked pipe and existing vnet. The development client keeps its
own logs and view cache. Actions in this window operate on the live node.

To exercise daemon changes with a synthetic identity and a fresh temporary
store, run the fixture and use a second shell to call its printed socket:

    ./src/native/windows/dev.ps1 -Mode Daemon
    muster --socket <printed-path> info

Press Enter in the fixture shell to shut it down. It binds to loopback and
starts with agent discovery, cloud access and vnet off. Use the built CLI
from the Cargo target directory or the installed CLI under Muster's cli
folder.

To open the development GUI against its own fresh daemon, close the current
Muster window and run:

    ./src/native/windows/dev.ps1 -Mode Isolated

The launcher builds all components from this checkout and prints the explicit
socket and CLI paths. The maximized **Muster (isolated development)** window
uses a temporary client cache and a software-signed test device. Close the GUI
to shut down its daemon and discard the temporary state. The installed daemon
and vnet can stay online throughout. Reopen the fixed shortcut to return to
the installed GUI. If a GUI is already open, the isolated launcher exits with
a message before displaying a development window.

All development modes accept -Release to reuse a release build.
Starting a real Wintun adapter requires Windows administrator approval.

## Display strings

The desktop's own text lives in [Strings.resx](Strings.resx) (English, also
the fallback for any other language) and
[Strings.zh-Hans.resx](Strings.zh-Hans.resx) (Simplified Chinese), as
[ADR 0018](../../../docs/adr/0018-mac-app.md)
describes. To add a string, add the same snake_case key, prefixed by its area
(`chat_…`, `settings_…`, `common_…` for shared words), to both files with the
same `{0}` placeholders, then show it with `L.T("key")` or
`L.F("key", values…)`. Name the key in the call itself so
`scripts/check-i18n.py` can match it. Text that Rust supplies is already
localized and stays as it is; a literal that must stay, such as a product name
or a protocol value, carries a trailing `// i18n: <why>` comment. `core_locale`
is the language tag passed to the core and is `en` or `zh-Hans`. The Chinese
strings build into `zh-Hans/Muster.resources.dll`, which the published
single-file `Muster.exe` carries inside it.

## Build

On Windows x64, use PowerShell 7.4 or later, x64 MSVC Rust, Visual C++ build
tools, the .NET 10 SDK, protoc and Python 3. Set VCPKG_ROOT to the pinned
checkout in the [viewer build instructions](../../../addons/remote-desktop/README.md). The packager compiles the viewer and includes its notices and corresponding sources.
Use WiX 3.14, with `WIX` pointing to the tool directory, and MSYS2 for
the host. Set `WINTUN_ARCHIVE` to reuse the pinned Wintun archive.
Build from the repository root into a fresh output directory.

    ./src/native/windows/installer/build-msi.ps1 -Configuration Debug -Version 1.9.4 -OutputDirectory .\artifacts
    ./src/native/windows/installer/build-msi.ps1 -Configuration Release -Version 1.9.4 -OutputDirectory .\artifacts

Both configurations build the Rust services, FFI and .NET app and invoke
WiX candle and light. The default version comes from `desktop-version.py`.
The output directories are `<version>-Debug` and `<version>-Release`.
The MSI filename and Installer version use `major.minor.build`. For example,
product 1.9.4 at build 308 has MSI version 1.9.308 and file version 1.9.308.0.
The configurations share a product family. Use a strictly higher version
when switching between them. Each MSI contains its own cabinet.

For a local development install, first build as an ordinary user. Review
the build and its SHA-256. In an elevated x64 shell supply that hash
explicitly to the repository bootstrap.

    ./src/native/windows/installer/Install-MsiChannel.ps1 -Msi .\artifacts\1.9.4-Debug\Muster-1.9.308-Debug-x64.msi -Account (whoami) -LocalBuildSha256 $approvedHash

In a trusted elevated development shell `dev.ps1 -Mode Install -Account
(whoami)` builds and installs Debug. Add `-Release` to install Release.
Both use the MSI bootstrap and the just-built hash. Uninstalled GUI and
daemon fixtures still run as an ordinary user.

For local packaging checks only, `-RuntimeDirectory` may name a trusted
installed version containing the media and MSYS2 runtime. Such builds
carry `local-build.txt` beside the MSI and lack corresponding source
archives. Release packaging builds these dependencies from source and
provides the source archives separately. Use the signed release pipeline
in [Desktop updates](../../../docs/DESKTOP_UPDATES.md) for distribution.

On a cross-build host the historical `build-portable.sh VERSION OUTPUT`
command now prepares `Muster-VERSION-msi-stage` with the GNU Windows
toolchain and `MUSTER_WINDOWS_VIEWER`. Transfer the stage to a Windows
build host and run `python src/native/windows/installer/build-msi.py
--stage STAGE --configuration Release --output OUTPUT --wix WIX_BIN`.
The installer is always linked on Windows. Check a compiled package with
`src/native/tests/windows-installer-command.ps1 -Msi FILE -Configuration
Release` or the corresponding Debug command.
