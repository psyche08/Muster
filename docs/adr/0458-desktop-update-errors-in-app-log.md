# ADR 0458: Desktop update errors are written to app.log

- Date: 2026-12-11
- Status: Accepted; source tests verified on macOS, Windows and installed-device acceptance pending
- Related: [ADR 0088](0088-unattended-desktop-updates.md), [ADR 0137](0137-keep-the-desktop-apps-log-in-a-file.md), [ADR 0417](0417-hourly-desktop-updates-and-phone-update-reminder.md), [ADR 0457](0457-mac-releases-are-velopack-packages.md), [docs/DESKTOP_UPDATES.md](../DESKTOP_UPDATES.md)

## Context

Desktop apps check for updates every hour without anyone watching (ADR 0417).
When a check, download or install failed, the shared reducer put the error
in the Settings state and nowhere else. The investigation in ADR 0457 found
two Macs on which every hourly check had failed with
`desktop_update.not_updatable`, but `app.log` held no trace of it. The cause
could only be found by reading the installed bundle and reproducing the
check by hand.

## Decision

- The four reducer handlers that store a desktop update error each write one
  `warn` line to the log, which the desktop apps keep in `app.log` at `info`
  and above (ADR 0137):
  - check: `desktop update check failed: <error>`
  - download: `desktop update download of <version> failed: <error>`
  - lease (the install could not start): `desktop update install of <version> could not start: <error>`
  - apply: `desktop update install of <version> failed: <error>`
- The line carries the same error text that Settings shows. Text from the
  updater, Velopack or the network stays as written. Muster's own messages
  are in the UI language, because the error has already been rendered when
  the reducer receives it.
- A busy lease, an unattended install waiting for work to finish, is not an
  error. It keeps its existing `info` line. A check that finds no newer
  release logs nothing.
- Settings, the update state machine and the retry schedule are unchanged.

## Alternatives

Keeping the updater's errors as catalog keys until the UI renders them would
let the log stay in English. That changes the error type of every updater
function and the messages between them, which is too much for a diagnostic
line. Logging inside `desktop_update` instead of the reducer would miss
errors that start in the shell, such as a failed service stop before apply.

## Consequences

A Mac or PC that cannot update leaves one warning per failed attempt in
`app.log`: at most one per hour from the unattended checks, and one per
press of a Settings button. That is enough to diagnose without growing the
log noticeably. A log from a Chinese UI may contain Chinese error text for
Muster's own messages.

## Verification

- Source: `update::tests::desktop_update_errors_are_logged` captures the
  `network` module's warnings for a failed check, download, lease and apply,
  and checks that a check finding nothing new logs nothing. It runs on macOS
  and Windows, where desktop updates exist.
- Ran on macOS: `cargo test -p muster-app-core --lib` (327 passed, 1
  ignored); the ADR, public-content, i18n and layer checks; rustfmt, which
  reports nothing in the changed files.
- Clippy with warnings denied reports nothing in the changed files. It does
  not pass as a whole: main already fails Rust 1.98 lints in
  `muster-app-core/src/desktop_startup.rs` and
  `muster-agent/src/service/projection.rs`, and rustfmt flags
  `musterd/examples/local-dev.rs`. Those are left to a separate change.
- Not run: the Windows build and test, and an installed app writing the line
  to `app.log` on either platform.
