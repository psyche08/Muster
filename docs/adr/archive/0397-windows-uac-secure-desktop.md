# ADR 0397: Show the Windows UAC secure desktop through a SYSTEM surface helper

- Date: 2026-12-04
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted; phase 1 (view only) implemented, device acceptance pending; phase 2 not implemented)
- Domain: remote-desktop
- Related: Revises the UAC exclusion of [ADR 0324](0324-resident-windows-stream-host.md) and the secure-desktop rule of [ADR 0325](0325-ordinary-console-stream-worker.md) for one identified surface. [ADR 0306](0306-physical-lock-screen-remote.md) and [ADR 0331](0331-windows-lockapp-window.md) keep governing the locked console. [ADR 0332](0332-windows-requester-locked-use-auth.md) Locked Use.

## Context

A Remote viewer of a Windows host cannot see or answer a UAC prompt. With
the default "switch to the secure desktop when prompting for elevation"
policy (`PromptOnSecureDesktop=1`), `consent.exe` runs as LocalSystem in the
console session and switches the input desktop of `WinSta0` from `Default`
to `Winlogon`. The admin consent prompt and the credential prompt shown to
standard users and over-the-shoulder elevation both appear there. The
Windows test PC uses these defaults.

Muster deliberately stops at that switch:

- The stream worker runs with the enrolled account's limited interactive
  token (ADR 0325). Every 50 ms it opens the input desktop for
  `DESKTOP_READOBJECTS` and requires the name `Default`. The `Winlogon`
  desktop admits only SYSTEM, so the call fails. The worker ends the lease
  as `surface_changed`, and musterd ends the viewer session.
- Independently, the Sunshine engine checks `muster_console::ordinary()`
  before and after each frame and returns a capture error. Muster replaced
  `syncThreadDesktop()` so it never calls `SetThreadDesktop`. The pinned
  libvirtualhid patch refuses `SendInput` off the ordinary desktop and
  removes its desktop resynchronization.
- Without those checks, a medium-integrity process still cannot attach to
  `Winlogon`. Desktop Duplication reports `DXGI_ERROR_ACCESS_LOST` at the
  switch, and `DuplicateOutput` returns `E_ACCESSDENIED`, because only
  LocalSystem can duplicate the secure desktop. Windows Graphics Capture
  cannot capture it. `SendInput` fails unless the calling thread is attached
  to the input desktop, and it is subject to UIPI. So it cannot drive the
  System-integrity consent UI even when that UI is shown on `Default`.

Upstream Sunshine handles this case by process identity, not with a separate
code path. `SunshineService` runs as LocalSystem. It duplicates its own
token, sets `TokenSessionId` to the active console session, and starts
`sunshine.exe` in that session. When duplication reports access lost, the
engine reinitializes. `syncThreadDesktop()` calls
`OpenInputDesktop(GENERIC_ALL)` and `SetThreadDesktop`, and duplication then
succeeds on `Winlogon`. The input backend resynchronizes the thread desktop
after a failed `SendInput` and retries. A SYSTEM token is not subject to
UIPI. Sunshine documents Windows Graphics Capture as incompatible with its
service, so only Desktop Duplication follows the secure desktop. The whole
network-facing engine runs as SYSTEM.

## Decision

The owner accepted this proposal on 2026-12-04, including the risk under
Consequences. This change implements phase 1. Phase 2 is not implemented;
it ships only in a later change with its opt-in and its own device
evidence.

Keep the engine, worker and musterd at their current privileges. Add a
small SYSTEM surface helper, `muster-secure-surface.exe`, in Muster's own
Rust code. It has no network endpoint and does not parse the GameStream
protocol. It exists only during an authorized lease while the gate below
holds.

1. **Launch.** `MusterStream` changes from LocalService to LocalSystem,
   because setting a token's session ID requires `SeTcbPrivilege`. It
   remains free of network listeners. After its stream worker reports that
   the ordinary desktop has been replaced, the service verifies the worker
   as ADR 0325 verifies musterd: account-local pipe, installed image,
   console session and enrolled SID. The service then starts the helper
   with a copy of its own token retargeted to the console session.
   `CreateRestrictedToken` removes every privilege except
   `SeChangeNotifyPrivilege`. The helper runs in a kill-on-close job tied
   to the worker's pipe. It exits once the gate fails, the worker closes
   the pipe or the lease ends.

   As built, the service owns one fixed pipe,
   `\\.\pipe\MusterSecureSurface-v1`, for its whole lifetime. It creates
   the only instance with `FILE_FLAG_FIRST_PIPE_INSTANCE`, rejects remote
   clients, and grants SYSTEM full access and the enrolled SID read and
   write. The worker connects only if the pipe's owner is LocalSystem.
   The service accepts a client only from the active console session and
   passes the connected pipe to the helper as its single inherited handle
   (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`):
   `muster-secure-surface.exe --serve <handle> <enrolled SID> <session>`.
   The helper refuses to start unless it runs as SYSTEM in that session,
   the session is the console session, and the pipe's client process is
   the installed sibling `muster-stream-worker.exe` running as the enrolled
   SID in the same session. It reports ready only after it has attached a
   thread to `Winlogon`. When the service stops, closing the job ends the
   helper.
2. **Gate.** The helper evaluates the gate at least every 50 ms and before
   each frame and input event. It passes only if:
   - the helper's session, the active console session and the lease's
     session are the same;
   - that session is `WTSActive` and `WTS_SESSIONSTATE_UNLOCK`, so locked
     consoles remain under ADR 0306 and ADR 0331;
   - the input desktop is `WinSta0\Winlogon`;
   - its foreground window belongs to
     `%SystemRoot%\System32\consent.exe`, running as SYSTEM in that session;
   - no visible `LogonUI.exe` window is present.

   The Ctrl+Alt+Del screen, the sign-in UI and any unidentified window on
   `Winlogon` fail the gate. Musterd's Locked Use cover check stays in
   force: a covered daemon admits no session, and raising the cover
   revokes the session's access.
3. **Frames.** On `Winlogon` the helper duplicates only the primary
   output with Desktop Duplication; UAC draws its prompt there. It copies
   each BGRA frame into a bounded shared section that is read-only to the
   enrolled SID. The engine adds a
   `muster_secure` source for this interval. When the ordinary-desktop check
   fails, the engine reinitializes onto that source instead of returning a
   capture error. When `Default` returns, it reinitializes back. While the
   gate fails, the engine sends a generated "secure Windows screen
   withheld" frame. The viewer stays connected. The worker no longer ends a
   lease for a `Default`→`Winlogon` switch in the same unlocked session. A
   lock, a session change, sign-out or revocation still ends it.

   As built, the helper creates `Local\MusterSecureSurface-v1` itself and
   refuses to start if the name already exists. The section is owned by
   LocalSystem, grants the enrolled SID read access only, and is a
   4096-byte header followed by unpadded BGRA rows. The header holds a
   magic value, a version, a sequence counter that is odd while the helper
   writes, the state (withheld or frame), the size, a heartbeat and the
   output's device name. The helper re-evaluates the gate before it
   publishes each frame, writes the withheld state whenever the gate
   fails, and withholds again before it exits. The engine opens the
   section read-only and uses it only if its owner is LocalSystem, its
   heartbeat is under 1.5 s old, and its size and device name match the
   engine's output. Otherwise it sends a plain dark frame and closes the
   section, so that the next helper can create it. The secure source has
   the shape of the Windows Graphics Capture backend and is used only for
   the unrotated primary output. A rotated primary output ends the stream
   at the switch, as before. If the helper cannot start, the worker tries
   again for about two seconds and then ends the lease.
4. **Phase 1: view only.** The helper accepts no input. A viewer can see
   the prompt but cannot answer it. The UAC prompt can then be answered
   only at the physical machine. The engine's existing ordinary-desktop
   check on keyboard and pointer injection keeps refusing input while
   `Default` is not the input desktop.
5. **Phase 2: pointer and keyboard (not implemented).** This phase requires a machine-level
   opt-in. The elevated installer writes it under `HKLM`. Settings shows it,
   and it defaults to off. The engine sends fixed-size records for absolute
   pointer, button, wheel and scan-code events through the worker to the
   helper. It never sends text or a command. The helper replays them with
   `SendInput` on `Winlogon` only while the gate passes. The grants apply
   unchanged: a view grant carries no input. A mouse grant carries the
   pointer. Keyboard requires the existing session keyboard grant, which
   musterd already withholds when the session started locked.

## Alternatives

- **Upstream parity.** Running the engine as SYSTEM is the smallest change.
  It would put RTSP, ENet and input parsing within reach of every paired
  viewer at SYSTEM. It would also break the same-account process pinning
  in musterd. ADR 0325 rejected it for this reason.
- **Turn off `PromptOnSecureDesktop`.** The prompt would then appear on
  `Default`, and the existing capture would probably show it. That needs
  device confirmation. UIPI would still block input from the worker. The
  change would weaken the elevation prompt for every application at all
  times. It is a system security setting outside Muster. The owner may
  make it by hand for viewing only. Muster should not make it.
- **A UIAccess worker with `EnableUIADesktopToggle`.** This is the Remote
  Assistance model. It needs a signed UIAccess binary and a policy change,
  and it removes the secure desktop whenever the worker runs. It has the
  same same-account exposure as phase 2 and still cannot view sign-in.
- **Keep the session through the prompt and show nothing.** This avoids a
  reconnect but does not meet the request. Step 3 includes it as the
  withheld state.

## Consequences

The secure desktop exists to keep same-account code away from the elevation
prompt. Every request to the helper comes from processes of the enrolled
account: musterd, the worker and the engine. Code running in that account
can impersonate them. Phase 1 lets such code read the consent prompt, which
shows the requesting program and, for credentials, the user name and masked
password field. Phase 2 lets such code answer its own elevation prompt
through the helper. For an account in Admin Approval Mode, this bypasses UAC
consent. The gate, the opt-in and the generated withheld frame narrow this
but do not remove it. Microsoft does not treat UAC as a security boundary.
Muster's earlier decisions did rely on it. Accepting phase 2 means
explicitly giving that up on opted-in hosts.

`MusterStream` gains LocalSystem, and the package gains a SYSTEM-launched
binary. `Apply-Update.ps1` now requires `muster-secure-surface.exe`,
registers a new `MusterStream` as LocalSystem, and moves an existing
LocalService registration to LocalSystem. Rollback restores the previous
account and image path. Service repair and the security review must cover
both. The SYSTEM helper's code is small, contains no
parsers and runs only during an authorized lease and a gated interval.
Windows Graphics Capture and the LockApp path are unchanged. Secure-desktop
frames need Desktop Duplication on the lease's monitor. Credential prompts
that Windows draws on `Default`, such as `CredentialUIBroker.exe`, are not
blocked by these checks. If one is missing from a stream, investigate it
separately, for example its display affinity.

## Verification

Done for the proposal:

- Source reading of the vendored Sunshine Windows platform and service
  code. The Muster changes were compared against the imported upstream
  snapshot.
- Source reading of the libvirtualhid patch, the stream worker, the
  `MusterStream` supervisor and musterd's host.
- Read-only inspection of the Windows test PC. It showed
  `PromptOnSecureDesktop=1`, `ConsentPromptBehaviorAdmin=5` and
  `ConsentPromptBehaviorUser=3`. `MusterStream` was running as
  LocalService. The worker task had an interactive, limited principal, and
  the enrolled account used an Admin Approval Mode token.

Done for phase 1, on macOS with cross toolchains:

- `cargo test -p muster-secure-surface`: the gate as a pure function
  (sessions, lock state, desktop name, foreground image and owner,
  LogonUI) and the frame section (round trip, withholding, size mismatch,
  malformed headers, odd sequence). A test checks that the engine header
  declares the same layout constants.
- `cargo build --release --target x86_64-pc-windows-gnu -p
  muster-secure-surface` links the helper.
- `cargo clippy --target x86_64-pc-windows-gnu` for the helper,
  `muster-local` and musterd, including their tests. The only warning in a
  changed file, `items_after_test_module` in `muster-local/src/pipe.rs`, is
  already on `main`.
- `x86_64-w64-mingw32-g++ -Wall -Wextra` builds `stream-host.cpp` without
  warnings, and builds a translation unit that includes
  `muster_secure_surface.h` with `-Wpedantic`.
- GitHub Actions is disabled (ADR 0016), so no hosted CI ran.

Done on the Windows test PC, with MSYS2 UCRT64 (GCC 16.2.0, CMake
4.5.1) and no service touched:

- The engine (`sunshine` target, `MUSTER_ENGINE_ONLY`) and
  `stream-host.cpp` were built from the staged sources with the flags in
  `build-windows-host.py`. Recompiling the four engine files that include
  the changed headers produced no warnings.
- The cross-built test binaries ran: `muster-local` 2 passed, including
  the pipe-owner test, and `muster-secure-surface` 10 passed.
- For that build, the sources and pinned archives were fetched on a Mac,
  and the NVENC header tags were supplied through `CPM_*_SOURCE` because
  the PC could not reach GitHub. Boost's `libs/headers/include` was filled
  from the 1.89.0 library headers, as `b2 headers` would. The per-SDK
  NVENC objects see Boost only there, or through an MSYS2 Boost package
  in the compiler's default path.

Not done:

- `build-windows-host.py` itself was not run end to end, and no package
  was assembled.
- Nothing was installed or run on a device.

Device acceptance, with RDP disconnected:

- Trigger an elevation prompt. Compare the viewer and the physical display.
- Confirm that the viewer cannot click or type into the prompt.
- Confirm that the Ctrl+Alt+Del screen shows the withheld frame.
- Confirm that Win+L, revocation, and raising the cover end the stream.
- Confirm that no helper process exists before or after the prompt.
- Confirm that an update moves `MusterStream` from LocalService to
  LocalSystem, and that a failed update restores LocalService.

The workspace layer check covers the helper dependency on local IPC and the Windows daemon dependency on the helper library.
