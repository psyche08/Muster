# ADR 0384: Make the Windows Codex desktop adapter diagnosable and offer only what it supports

- Date: 2026-12-04
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted; send verified on a device with the CLI in [ADR 0398](0398-windows-codex-desktop-send-calibration.md); AX-02 and other device steps pending)
- Domain: desktop-send
- Related: continues [ADR 0281](0281-windows-codex-desktop-send.md); [ADR 0093](0093-app-and-cli-capability-control-design.md), [ADR 0150](0150-remote-desktop-session-creation.md), [ADR 0173](0173-direct-native-cli-protocols.md), [ADR 0234](0234-windows-desktop-control.md), [ADR 0343](0343-snapshot-first-accessibility-engine.md), [ADR 0370](0370-paired-agent-acceptance-harness.md)

## Context

A paired Mac could list a Windows host's Codex desktop threads but could not
send to them. The evidence below was read on the owner's Windows PC and on a
Mac. It was read only: nothing on the Windows PC was edited, restarted,
installed or launched apart from `codex.exe --version`. No credentials file
and no conversation content were read.

- The Windows daemon's log recorded the send as
  `rejected: unavailable: Codex desktop does not expose the required thread controls`.
  The request had passed pairing, authorization and native preparation. It
  stopped inside the Windows Codex adapter of ADR 0281. No Codex thread send
  had ever succeeded on that PC. ADR 0281 is still Proposed, and its live
  deeplink, idle send and receipt were never accepted on a device.
- Every failing stage of that adapter returned the same message. These
  stages include the `codex://` launch, an incomplete UI Automation snapshot
  (capped at 12000 nodes or 4 s), an open dialog, the page address, the
  Chat actions toolbar fallback, the ProseMirror composer, its thread layout
  and footer, and the Send button. Nothing told the owner or a developer
  which stage failed. The Codex app had updated about ten minutes before the
  failing send (package 26.1123, CLI 0.173.0-alpha.4.1).
- The Windows host ran 1.3.0 and the Mac ran 1.4.6. Between those versions
  the protocol only adds fields. Listing worked, and no Windows build newer
  than 1.3.0 exists, so the version gap is not the cause.
- The Windows adapter implements send only. On Windows, `respond` and
  `interrupt` return the same generic error. Inspect, organize and complete
  reach `ensure_native` and fail with "this session is not visible in its
  native app". The Mac still showed Stop, approval and question cards, model
  choices, organization and the completion button for those threads.
- A Windows host does not advertise `agent.native_create.v1`. The Mac then
  told the owner to "Update Muster on this Mac to create desktop sessions
  from here", which is wrong for a Windows target.
- Muster-run Codex CLI sessions on Windows looked for `codex.exe` only on
  PATH and in `~/.local/bin`. The owner's Windows PC has no such copy and
  no `codex` app execution alias. The only `codex.exe` there is
  `app\resources\codex.exe` inside the installed `OpenAI.Codex_2p2nqsd0c76g0`
  package. Run from an ordinary process, `--version` printed
  `0.173.0-alpha.4.1` and exited 0. The CLI create was therefore refused
  with "Install the native Codex or Claude CLI".
- Since the Windows daemon restarted on 2026-12-02, its `musterd.log` holds
  only WARN and higher. The same was true from 2026-11-21 to 2026-11-25.
  - The code defaults to `info`. `env_logger` takes `RUST_LOG` over that
    default, and no crate lowers the maximum level.
  - The Windows GUI starts `musterd.exe --log` without setting `RUST_LOG`.
    Daemons it started wrote INFO lines.
  - Both quiet periods match daemons started outside the GUI. The current
    daemon was started by hand with `--resume-existing-device ... --log`,
    and its parent has exited.
  - `RUST_LOG` is not set at user or machine scope. The likely cause is
    `RUST_LOG` in the launching shell's environment, but that environment
    can no longer be read.
  - This is not a code bug. The daemon did not say why the INFO lines were
    missing, though.

## Decision

### Name the failing stage

- `muster-agent::native_code_send` gains the shared vocabulary for why the
  Windows adapter stops:
  - `Stage`: Codex window, open thread, window snapshot, dialog, page,
    thread link, composer, thread layout, composer footer, Send button,
    UI Automation.
  - `Stop`.
  - `EditorFacts` and `choose_composer`: the composer is the one on-screen,
    editable editor that sits outside any message or dialog, inside the
    thread layout, under a composer footer.
  - `url_kind`: a page address reported only as none, thread, app page,
    web, file, browser page or other.
- `Stop::error()` logs one WARN line,
  `codex desktop stopped stage=<Stage> ambiguous=<bool> <detail>`. The
  detail holds counts, flags, elapsed milliseconds and HRESULTs, never UI
  text, titles, addresses or prompts.
- The user sees a short message that names the stage:
  - an ambiguous control: a Conflict;
  - an open dialog: "Close the open Codex dialog and retry";
  - the wrong number of Codex windows: "Open the official Codex desktop app
    in one window";
  - anything else: "Codex desktop does not expose the required thread
    controls" with the stage and counts in parentheses.
- In `muster-platform/src/windows/code.rs` every stage now fails through
  this vocabulary:
  - The launch reports a launch that did not finish within 4 s, or that
    Windows declined.
  - An incomplete snapshot reports its node count, its time, and whether
    the node cap, the time cap or a UI Automation error with its HRESULT
    stopped it. `windows/chat.rs` gains `measured`, and `snapshot` keeps
    its old behavior.
  - A dialog reports how many are open.
  - Page, thread link and toolbar failures report the address kind and how
    many Chat actions buttons there are, in a toolbar and in all.
  - A Send button failure reports how many buttons are in the composer
    footer and how many are enabled in the window.
  - Refused UI Automation calls report their HRESULT.
- The adapter's process lookup (`provider::code_windows`) now returns each
  verified top-level window. "Not exactly one window" therefore reports its
  count.
- `respond` and `interrupt` say what is true: "Muster only sends prompts to
  Codex desktop on Windows; answer and stop turns in the Codex app."

### A read-only diagnostic

- `muster debug ax-code` is new on Windows (`Platform::debug`, next to
  `ax-chat`). It prints counts and flags only:
  - the verified Codex processes and top-level windows;
  - the snapshot's node count, time, stop reason and completeness;
  - open dialogs;
  - the kinds of the top-level pages' addresses;
  - enabled text boxes;
  - the ProseMirror editors: on screen, read-only, inside a message or
    dialog, inside the thread layout, and with a footer;
  - the composer verdict as a `Stage` and counts;
  - the Chat actions buttons, in a toolbar and in all, matched by title as
    the adapter and its WARN line match them, and apart from those the
    buttons that carry the name only as help text, which the adapter does
    not match;
  - the enabled Send and Stop/Steer/Queue buttons.
- It clicks, focuses, launches and copies nothing.
- `DeviceDebug` is `Access::LocalOnly`, so a paired Mac cannot run it:
  `muster --target <device> debug ax-code` is refused with "only the
  device's own user may do this". This ADR keeps that boundary, because
  other diagnostics in the same request type type into or change apps.
- The owner runs the diagnostic on the Windows PC, as the user whose
  console runs Codex, with the screen unlocked:

  ```powershell
  & "C:\Program Files\Muster\versions\<version>\cli\muster.exe" debug ax-code
  ```

  A remote shell the owner already has into that PC, signed in as that same
  user, may be able to run the same command, because the CLI only asks the
  local daemon. This route is unverified: the shell may run in another
  Windows session or with another token, and the diagnostic reads the
  console that `console_ready` sees. It is on the pending acceptance list
  below.

### Offer only what the host implements

- `muster-proto` adds the DeviceInfo service `agent.app.control.v1`
  (`APP_CONTROL`). Every musterd build except a Windows one advertises it.
- `muster-agent::route` adds `app_control(platform, services)`,
  `SEND_ONLY` (send plus what never goes through the app, that is files)
  and `host_limit(provider, domain, platform, services)`.
  - A desktop app's agent session (`Domain::App`) reached through
    Accessibility, on a host whose platform is `windows` and which does not
    advertise the service, is limited to `SEND_ONLY`.
  - Every other host is not limited, advertised or not: an older Mac, a
    Linux host, or a host the client knows nothing about.
  - Chat-mode, side chat, CLI and cloud sessions are not limited, and
    neither are apps that run their own interface.
- `muster-app-core` applies the limit together with the profile and the
  owner switches:
  - `offers()` checks it.
  - Approval, question and queued cards are shown only where the host can
    act on them.
  - The completion button also needs Inspect.
  - `can_organize` checks the limit.
  On a Windows host's Codex thread, the Mac therefore shows a composer and
  files, and no Stop, cards, model choices, organization or completion.
- The client judges a host by what it last reported. `manual_devices`
  drops a member's DeviceInfo when one poll fails (5 s timeout, 3 s
  period) and when the member is not connected, so a limit read from it
  alone would lift on every reconnect. `State::known_hosts` keeps the
  platform and services of each member's last DeviceInfo that succeeded.
  A failed poll, a reconnect or an offline member leaves it, and it goes
  only when the member leaves the network. A late answer for a member that
  has left is not kept. `render::host_services(state, device)` returns this
  device's own report, or a member's live report, or else its last known
  one; `host_limit` reads it. A host this client has never heard from since
  it started is still not limited.
- The Windows daemon refuses the same operations itself before any queue,
  lock or ledger entry. `require_capability` first calls
  `require_host_adapter`: inspect and complete map to Inspect, and model
  options are checked in `session_options`. A client that does not know
  the limit is refused with "Codex desktop sessions on this Windows PC take
  prompts only; Muster does not offer <operation> here". Daemons on other
  platforms do not change behavior.
- The daemon's check takes the host as parameters:
  `require_host_adapter_on` and `host_offers_on` receive a platform and its
  services, and `require_host_adapter` and `host_offers` pass this build's
  `std::env::consts::OS` and `HOST_SERVICES`. The Windows refusal is
  therefore tested on every build platform, not only on Windows.
- When a Windows host lacks desktop session creation, the client now says
  "Desktop sessions can be created only on Mac hosts". An older Mac, with
  platform `macos` or empty, is still told to update.

### Find the packaged Codex CLI on Windows

- `muster-agent/src/cli/runtime/program.rs` now builds its candidates
  through `ordered(app_bundled, dirs, executable, APP_COPY_FIRST)`.
  - On macOS the desktop app's own copy comes first, then PATH, then the
    user directories, as before.
  - On Windows PATH and the user directories (`~/.local/bin` among them)
    come first, and the package's copy comes last. A standalone
    `codex.exe` the user installed is an explicit choice and wins; the
    package's copy is the fallback when there is none. As first
    implemented, the package's copy came first on Windows too. Review
    moved it last before this branch landed, because it would otherwise
    replace a working standalone install, without the user opting in,
    with an alpha build that had only been run with `--version`.
- On Windows the app's copy is `<install dir>\app\resources\codex.exe` for
  each package of the `OpenAI.Codex_2p2nqsd0c76g0` family. The install
  directories come from `GetPackagesByPackageFamily` and
  `GetPackagePathByFullName`. `muster-agent` calls the Windows package API
  directly through `windows-sys` (`Win32_Storage_Packaging_Appx`) and does
  not depend on `muster-platform`.
- A candidate counts only when it is absolute and, after canonicalizing,
  stays inside its package directory. The comparison works on whole path
  components and ignores case. The existing PE header check
  (`native_executable`) still decides whether a candidate runs, so a script
  or Node wrapper is still refused.
- The package family names a package, not a signature. Its publisher id is
  a hash of the manifest's Publisher string, not of OpenAI's certificate. A
  sideloaded or Developer Mode package that a process running as the user
  registers (for example with `Add-AppxPackage -Register`) can carry the
  same family name, and its install directory is writable by that user.
  Nothing here checks the package's signature kind or origin. The
  package's directory is therefore trusted exactly as much as PATH and
  `~/.local/bin`, which the same user can also change, and no more. That
  is no escalation over the PATH lookup, and it is one more reason the
  package's copy comes last. The Unix fallbacks `/opt/homebrew/bin` and
  `/usr/local/bin` are not Windows candidates: there they would name
  folders under the drive root, which any local account may create, so
  PATH, `~/.local/bin` and the package's copy are the only places Windows
  looks, in that order.
- `resolve("codex")` is not only the Muster-run CLI session's lookup. Side
  chat (`side_chat::ask`) and composer predictions
  (`prediction::AppServer::predict`, which musterd wires on every platform)
  call it too. On a Windows host with no other `codex.exe`, all three now
  run the packaged copy. Before this change none of them ran on the
  observed PC: side chat was refused with "Install the native codex CLI on this host to
  use side chat", and no prediction started. A prediction now starts
  `codex.exe app-server` from the package and runs a model turn on the
  owner's Codex account when a watched turn completes.
- App execution aliases are not followed. None exists for `codex` on the
  observed PC. An alias is a reparse point that does not read as a PE
  file, so the native check would refuse it anyway.

### Say why the log is quiet

- After `logger.init()`, musterd checks the effective maximum level. If it
  is below INFO but still writes something, musterd logs at that level:
  `RUST_LOG="<value>" keeps INFO lines out of this log`.
- The next quiet log therefore names its cause. The default and the GUI
  launch are unchanged.

## Alternatives

- **Recalibrate the selectors live now.** That needs a Windows build of this
  branch installed on the PC and an idle thread chosen by the operator, and
  this change does neither. The stage messages and `ax-code` are what
  recalibration needs first.
- **Move the Codex thread selectors into a Shared Rust profile.** This is
  still right, but it belongs with the recalibration. Moving selectors
  nobody has checked against the current app would only move the guesses.
  `choose_composer` and `url_kind` already moved, because they decide
  rather than translate.
- **Let a paired Mac run `debug ax-code` through `--target`.** This would
  open `DeviceDebug`, which includes diagnostics that act on apps, to
  members. A separate member-readable request could carry `ax-code` later
  if remote reading is needed. `DiagnosticsUpload` already gives members
  bounded, content-free logs, and these now include the stage WARN line.
- **Hide controls by `platform == "windows"` in the client alone.** A client
  that does not know about the limit would still send operations that fail
  late. Because of the advertised service, a future Windows build that
  implements more can opt in without a client release. The daemon check
  keeps older clients honest.
- **Treat every host that does not advertise the service as limited.** Every
  Mac before this change and every Linux test host would lose its controls
  until it updated.
- **Follow app execution aliases or `where codex`.** An alias resolves
  outside the package, and the PE check would reject it. The package API
  names the package's install directory directly.
- **Accept only a Store-signed package** (its `PackageOrigin` or
  `SignatureKind`). This would make the package's copy more trusted than
  PATH. How the owner's PC installed Codex, from the Store or from an
  OpenAI-signed download, was not read, so the check could refuse the
  only copy there. With the package's copy last, the stronger check is not
  needed for it to be no worse than PATH.
- **Keep the package's copy first on Windows, as on macOS.** A Mac's
  bundled CLI has run sessions for many releases; the Windows package's
  alpha build has only printed its version. It would also silently replace
  a standalone install the user chose.
- **Change the default log filter or ignore `RUST_LOG`.** An owner's
  `RUST_LOG` is a legitimate choice. The missing piece was that the log did
  not record it.

## Consequences

- A Windows send failure now names its stage, both to the user and in one
  WARN line. That line can be collected with the existing diagnostics
  upload and contains no UI text.
- The owner can run `muster debug ax-code` on the Windows PC to see which
  selector no longer matches the current Codex build, without sending
  anything.
- A Mac or phone no longer offers controls that a Windows host's Codex
  thread would refuse, also while the host reconnects. The Windows daemon
  refuses them early and clearly for older clients. The limit lifts only
  when a Windows build advertises `agent.app.control.v1`. Until a client
  has heard from a Windows host once since it started, it still offers
  the controls, and the daemon refuses them.
- Muster-run Codex CLI sessions, side chat and composer predictions on a
  Windows host can use the CLI that the Codex app installs, when no other
  `codex.exe` is on PATH or in the user directories. No separate install
  is needed, as long as the packaged copy passes the PE check and runs. A
  standalone install still wins.
- The Windows adapter still cannot send to the current Codex build until
  someone recalibrates it on a device. This ADR does not change ADR 0281's
  flow, its clipboard handling or its receipt rules.
- Creating desktop sessions, Locked Use for agent actions, and Stop,
  answers, inspection and organization for Windows Codex threads remain
  unimplemented on Windows.

## Verification

### Source and tests

- New tests:
  - `native_code_send`: the composer choice, a stop that names its stage
    and counts, and address kinds.
  - `route`: `a_windows_host_offers_only_a_prompt_for_desktop_app_sessions`.
  - `render`: `a_windows_hosts_desktop_threads_offer_only_a_prompt`, for a
    Windows host, a Mac with the service, an older Mac, an unknown host, a
    Chat-mode conversation and organization.
  - `operations`: `only_a_mac_is_told_to_update_for_desktop_session_creation`.
  - app-core `update`:
    `a_windows_hosts_limit_outlasts_a_failed_poll_and_leaves_with_the_member`.
    The limit holds through a failed DeviceInfo poll, a reconnecting
    member and an offline member. It goes when the member is removed from
    the network, and a late answer for the removed member is not kept.
  - musterd `handler`: `only_a_windows_build_limits_desktop_sessions_to_prompts`
    checks this build's own constants.
    `a_windows_host_refuses_all_but_a_prompt_and_says_what` runs the
    Windows refusal on every build platform. It checks the exact message
    for Interrupt, Respond, a `queued:` Respond, a question answer, Inspect,
    Complete, both model-option requests and Organize. It also checks that
    a prompt and files pass on Windows, that a Windows host with the
    service, macOS and Linux refuse none of them, and that a Chat-mode
    conversation is not limited.
  - musterd `main`: `a_log_quieter_than_info_says_so_at_a_level_it_keeps`.
  - `program` (platform-neutral):
    `the_desktop_apps_copy_comes_first_on_a_mac_and_last_on_windows`; only
    a copy inside a registered package directory counts; component-wise,
    case-insensitive containment.
  - `program` (Unix): a packaged copy must be native and stay inside its
    package, covering the PE check, a script fallback and a symlink that
    escapes.
- `cargo test -p muster-agent -p muster-app-core -p musterd --no-fail-fast`
  on macOS passed, except for
  `muster-agent/tests/provider_names.rs`. That failure exposed a
  provider-named URL scheme in `url_kind`. `url_kind` now classifies any
  custom scheme as the app's own page, and the test passes.
  `cargo test -p muster-platform -p muster-proto -p muster-cli` passed.

### Builds

- `cargo check -p muster-platform -p muster-agent -p musterd -p muster-app-core -p muster-cli --target x86_64-pc-windows-gnu`
  passed.
- `cargo check --tests -p muster-platform -p muster-agent -p musterd -p muster-app-core --target x86_64-pc-windows-gnu`
  passed. Its only warnings come from files this change does not touch.
- No Windows binary was linked, signed, packaged or installed. `dotnet` is
  not installed on the build Mac, so the C# fixtures were not built.

### Review follow-up

A review of the first implementation found that the client limit lifted
on every failed poll, that no test ran the daemon's Windows refusal, that
the package's copy outranked PATH and drove side chat and predictions
unrecorded, that the package trust claim was overstated, that `ax-code`
counted "in all" differently from the adapter, and that the remote-shell
route was presented as working. The decision text above now records the
fixes. Their evidence:

- `cargo test -p muster-agent -p muster-app-core -p musterd --no-fail-fast`
  on macOS passed with no failures, including the new app-core `update`
  test, the new musterd `handler` test and the renamed `program` test.
- `cargo check --tests -p muster-platform -p muster-agent -p musterd -p muster-app-core --target x86_64-pc-windows-gnu`
  passed. `cargo clippy --tests` on the same crates, for macOS and for
  `x86_64-pc-windows-gnu`, reports no warning in the lines this follow-up
  changes. Its remaining warnings are in files and lines it does not
  touch.
- `rustfmt --edition 2024 --check` is clean for the changed lines.
  `scripts/check-adr.sh origin/main` and
  `python3 scripts/check-public-content.py` (0 findings) passed.
- `docs/WINDOWS_AGENT_DEVELOPMENT.md` (the Codex send acceptance section)
  and `docs/DESKTOP_CHAT_MODE.md` (Diagnostics) now describe `ax-code`
  and the send-only limit.
- The `ax-code` count change, the package ordering on Windows and the
  persistence of the limit across a real reconnect were not run on a
  Windows device. They are in the list below.

### Runtime and device acceptance (pending)

1. Build the Windows desktop from this branch and install it on the
   Windows host.
2. With the screen unlocked and Codex open in one window, run
   `muster debug ax-code` there and record the counts.
3. Recalibrate the selectors that the stage names (page address, thread
   link, composer scoping, Send button) against the installed Codex build.
   Move the recalibrated selectors into a Shared Rust profile.
4. From a paired Mac, run the harness case AX-02 (idle send) against an
   operator-chosen idle thread. Record the receipt here or in ADR 0281.
5. Confirm on the Mac that the Windows thread shows no Stop, cards, model
   choices, organization or completion. Confirm that this stays so while
   the Windows host shows Reconnecting.
6. With no other `codex.exe` on PATH or in `~/.local/bin`, confirm that a
   Muster-run Codex CLI session starts with the packaged `codex.exe`,
   beyond `--version`. With a standalone `codex.exe` on PATH, confirm that
   the session uses that one instead.
7. With no other `codex.exe`, ask a side question on a local Codex thread
   of the Windows host and confirm that it runs the packaged copy and
   answers.
8. With no other `codex.exe`, let a watched Codex turn on the Windows host
   complete while a paired client shows composer predictions. Confirm that
   `codex.exe app-server` starts from the package, that a prediction
   arrives or the daemon log names why not, and that the child exits.
9. From a remote shell the owner already has into the Windows PC, signed
   in as the console user, run `muster debug ax-code`. Record whether it
   reads the same counts as step 2, or what it reports instead (another
   session, another token, or a console it sees as locked).

ADR 0398 records steps 2 and 9 on a device, and the calibration that
step 3 asked for. No selector had changed. The send failed on timing, on the
empty composer's value and on the clipboard instead.

For step 4, ADR 0398 records idle sends from a paired Mac made with the
CLI: each returned `ok` and its receipt was recorded as `applied`. The
harness case AX-02 itself has not been run.

These remain pending:
- step 1 (a packaged release);
- step 4 (AX-02);
- steps 5, 6, 7 and 8;
- moving the selectors into a Shared Rust profile.
