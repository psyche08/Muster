# Muster for Windows x64

## Install or update

Verify the downloaded x64 ZIP against its published SHA-256. For a trusted downloaded ZIP, use Properties > Unblock if Windows marked it
as downloaded. Extract it to a temporary directory. Open an ordinary shell
there and run:

    .\Apply-Update.cmd

Approve the Windows UAC prompt to install or update the executable files in
the x64 Program Files folder under `Muster\versions\<version>`. Use the
original user's shell even when a different administrator approves elevation.
The launcher uses Windows PowerShell with RemoteSigned for that process.
Organizational group policy still applies. After the machine installation
succeeds, the launcher registers Chrome for the invoking user and prints the fixed shortcut at
`%LOCALAPPDATA%\Programs\Muster\Muster.lnk`. Pin this shortcut or copy a
shortcut to it. If an earlier release used a custom private directory, pass
`-Destination` with that same directory to switch the existing shortcut.
This option controls only the per-user shortcut and update lock. The machine
destination is fixed. Cancelling UAC leaves the previous shortcut active.
Use the same procedure for each new ZIP. A single-file WinForms app, Rust
core, daemon, CLI, Chrome host and extension, network node, Wintun DLL,
packet helper and license notices are included. The managed conversation terminal
uses the bundled MSYS2 shell, tmux and file utilities in `msys64`. Matching MSYS2
source packages with build recipes are in `Terminal-Sources/` in the ZIP.
`Terminal-Runtime.txt` identifies their versions and checksums. PowerShell verifies the file
hashes and switches the shortcut after staging the new release.

The **Power** menu controls idle sleep while the desktop runs. **Keep Awake**
is on by default. Enable **Keep Screen On** to keep the display awake as well.
The desktop remembers both choices for the current Windows user.

Choose **Tools → Language** to show Muster in English or Simplified Chinese,
or to follow the Windows display language (**System**, the default). Text that
comes from the Muster core switches at once; the window's own labels switch
after Muster reopens. The choice is kept for the current Windows user.

The desktop opens maximized with its normal title bar. Reopening the shortcut
activates the current window. Close the GUI and reopen the shortcut to pick
up new UI code. The daemon and tunnel can continue running. A daemon update
takes effect the next time the full node starts. Earlier release directories
can stay in place while processes still use them. For rollback, reapply a
previous verified ZIP. Updates leave the user identity, roster, SSH settings
and application data in place.

The desktop uses the signed-in user's TPM identity. On a computer already
running the standalone node, close that node before launching the full desktop
for the same account. An exclusive owner lock protects the identity and roster
against concurrent use. To keep running only the network node, leave the
desktop closed and keep the existing node running.

The UAC updater registers the protected release's Wintun helper as the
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
answer, the prompt (ADR 0397). The physical console must
provide a supported display surface. A disconnected RDP session can continue
hosting the device daemon and its desktop application integrations.

Administrators upgrading an enrolled machine over SSH can run the trusted,
package-pinned `Apply-Update.ps1 -MachineArchive <release.zip>` under x64
Windows PowerShell. This installs the protected machine release and updates
the two services. Activate the per-user shortcut and GUI in the original
account after verifying the machine release.

For background activation of an already enrolled full node, use
`musterd.exe --resume-existing-device <64-hex-device-id>` under the enrolled
user with an ordinary token. It shares the exclusive identity lock with
ordinary startup and requires the service for Wintun. The
`Muster.exe --connect-installed` entry attaches to that user's running node.
The installer currently retains interactive daemon startup. Start the desktop
from the per-user shortcut. Agent and terminal sharing are off for a new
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
[ADR 0412](../../../docs/adr/0412-display-strings-in-english-and-chinese.md)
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
Build from the repository root:

    ./src/native/windows/installer/build-portable.ps1 -Version 1.1.55 -OutputDirectory .\artifacts

On a Unix cross-build host, use the .NET 10 SDK, protoc, Rust's
x86_64-pc-windows-gnu target, mingw-w64, bash, curl, unzip, shasum and Python
3. Set MUSTER_WINDOWS_VIEWER to the same prepared viewer directory and
CARGO_TARGET_DIR to the Cargo build directory, then run:

    src/native/windows/installer/build-portable.sh 1.1.55 /absolute/output/directory

WINTUN_ARCHIVE can point to a local copy of the pinned Wintun ZIP. Both
builds verify the driver archive, validate all executable images as x64 and
read back the ZIP to compare its payload hashes. A development ZIP is unsigned.

The two portable builders use the same pinned MSYS2 archives. They need a tar
reader with Zstandard support (the Windows system tar on the supported host).
For an offline build set `MUSTER_MSYS2_ARCHIVES` to a directory containing all
binary and source archives named in
[`terminal_runtime.py`](installer/terminal_runtime.py). Without this setting
the packager fetches the same files from the MSYS2 repository. Each input
is verified before extraction.

### Build the MSI channel (ADR 0360, ADR 0418)

Use WiX 3.14, Python 3 and a verified, extracted x64 portable ZIP. Supply the signing certificate as a public DER-encoded .cer. Keep each baseline's extracted payload and its entire build output at their original paths for future patch builds. Use new output directories on the build volume.

    python src/native/windows/installer/build-msi.py --stage D:\build\v1\extracted --certificate D:\release\publisher.cer --wix D:\tools\wix314 --output D:\build\v1\msi
    python src/native/windows/installer/build-msi.py --stage D:\build\v2\extracted --certificate D:\release\publisher.cer --wix D:\tools\wix314 --output D:\build\v2\from-1 --baseline D:\build\v1\msi

The builder produces unsigned candidates: the MSI, and with `--baseline` a cumulative patch named `Muster-<version>-from-<baseline>-x64.msp`. It embeds the public certificate in the MSI and versions the patch family. For a release, `src/muster/deploy/desktop/package-windows-msi.ps1` runs these builds, signs and verifies the outputs with the release signing provider, and writes and signs the `msi.win-x64.json` feed the in-app updater reads (see [DESKTOP_UPDATES](../../../docs/DESKTOP_UPDATES.md)). Supply the corresponding source archives from the portable release alongside the binary distribution.

The MSI installs files under the protected x64 Program Files directory at Muster\versions\managed and owns the MusterNetwork and MusterStream services there. An administrator installs it once per machine from an elevated x64 Windows PowerShell:

    src\native\windows\installer\Install-MsiChannel.ps1 -Msi D:\release\Muster-1.6.5-x64.msi

The script removes service registrations a portable installation made, installs the MSI for the enrolled account (`-Account`, by default the installed MSI's account or the account the portable MusterNetwork service runs for), gives MusterStream its service SID, registers the console worker task and restarts MusterStream. Afterwards Muster checks for signed patches every hour and installs them from the standard account without UAC. When patches cannot reach the installed baseline, run the script again with a newer baseline MSI: it uninstalls the installed one and its patches first, because every baseline has the same product code.
