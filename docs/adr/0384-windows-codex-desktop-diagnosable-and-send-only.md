# ADR 0384: Make the Windows Codex desktop adapter diagnosable and offer only what it supports

- Date: 2026-12-04
- Status: Accepted for implementation; device acceptance pending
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
  - the Chat actions buttons, in a toolbar and in all;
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
  user, can run the same command, because the CLI only asks the local
  daemon.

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
- The Windows daemon refuses the same operations itself before any queue,
  lock or ledger entry. `require_capability` first calls
  `require_host_adapter`: inspect and complete map to Inspect, and model
  options are checked in `session_options`. A client that does not know
  the limit is refused with "Codex desktop sessions on this Windows PC take
  prompts only; Muster does not offer <operation> here". Daemons on other
  platforms do not change behavior.
- When a Windows host lacks desktop session creation, the client now says
  "Desktop sessions can be created only on Mac hosts". An older Mac, with
  platform `macos` or empty, is still told to update.

### Find the packaged Codex CLI on Windows

- `muster-agent/src/cli/runtime/program.rs` now builds its candidates
  through `ordered(app_bundled, dirs, executable)`. The desktop app's own
  copy comes first, then PATH, then the user directories, as on macOS.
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
  names the signed install directory directly.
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
  thread would refuse. The Windows daemon refuses them early and clearly
  for older clients. The limit lifts only when a Windows build advertises
  `agent.app.control.v1`.
- Muster-run Codex CLI sessions on a Windows host can use the CLI that the
  Codex app installs. No separate install is needed, as long as the
  packaged copy passes the PE check and runs.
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
  - musterd `handler`: `only_a_windows_build_limits_desktop_sessions_to_prompts`.
  - musterd `main`: `a_log_quieter_than_info_says_so_at_a_level_it_keeps`.
  - `program` (platform-neutral): the desktop app's copy comes before PATH
    and the user directories; only a copy inside a registered package
    directory counts; component-wise, case-insensitive containment.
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
   choices, organization or completion.
6. Confirm that a Muster-run Codex CLI session starts with the packaged
   `codex.exe`, beyond `--version`.
