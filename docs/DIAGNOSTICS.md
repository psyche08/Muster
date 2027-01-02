# Diagnostics

Decisions: [ADR 0022](adr/0022-diagnostics.md).

This document describes what Muster records to diagnose problems, where each
record lives, what leaves a device and how to test it. Four documents cover
narrower topics and are not repeated here:

| Document | Covers |
|---|---|
| [NETWORK_DIAGNOSTICS.md](NETWORK_DIAGNOSTICS.md) | Relay access probes and dual-transport acceptance (a dated record) |
| [PERFORMANCE_DIAGNOSTICS.md](PERFORMANCE_DIAGNOSTICS.md) | iOS high-CPU stack capture |
| [IOS_PERFORMANCE_DIAGNOSTICS.md](IOS_PERFORMANCE_DIAGNOSTICS.md) | The built-in iOS performance monitor and sending its log to a Mac |
| [deploy/logs/README.md](../src/muster/deploy/logs/README.md) | Deploying and operating the log collector and problem reports |

## Rules

Every diagnostic follows these rules:

- **Content-free.** No message text, prompts, answers, attachments, request
  or response bodies, raw provider errors, challenges, signatures, tokens,
  arbitrary URLs, addresses, or device and session names. Targets appear as
  one-way digest prefixes.
- **Never a decision.** A diagnostic does not gate a send, cause a retry,
  change an outcome or count as a business event. Losing one is harmless.
- **Bounded.** Diagnostic rows and every log file have a size limit and a
  fixed rotation: past its limit a log becomes `<name>.1`, replacing the one
  before.
- **A repeat is not news.** A retry loop warns when a failure is new and
  logs repeats at `debug`.

## Where diagnostics live

| Record | Written by | Location | Bound |
|---|---|---|---|
| `musterd.log`, `musterd.log.1` | musterd (`--log`) | `muster_paths::log_dir()` | 16 MiB each |
| `app.log`, `app.log.1` | macOS app, through `muster_log_init_file` | same directory | 8 MiB each |
| `l4forwarder.log`, `l4forwarder.log.1` | the l4forwarder add-on's standard error, copied by musterd | same directory | 8 MiB each |
| `performance.jsonl`, `performance.previous.jsonl` | Apple and Windows shells, rows from Shared Rust | the app's diagnostics directory (mode 0700); `Diagnostics` in the state directory on Windows | 2 MiB each |
| `log-upload.json` | musterd's uploader | beside the store, mode 0600 | cursors and salt only |

`muster_paths::log_dir()` is `~/Library/Logs/Muster` on macOS and the
platform state directory elsewhere. `$MUSTER_DIR` overrides both, so a
development app logs beside its development daemon. iOS, Android and
HarmonyOS apps log to stderr.

## Local logs

### macOS transcript layout

In Console, filter the Muster process by category `TranscriptLayout`.
To inspect recent events in Terminal, run

```sh
log show --last 15m --style compact --predicate 'subsystem == "dev.linsheng.muster" AND category == "TranscriptLayout"'
```

The check runs after scrolling and layout settle. `empty` means there
are messages but no layout items in the viewport. `unmounted` means a
placed item or host is missing or hidden. `displaced` means the item's
frame disagrees with the layout. `overlapping` means neighboring frames
intersect. The app logs counts and geometry at most once every ten seconds
per conversation controller. It never samples pixels or logs message text.
These checks cannot detect incorrect colors or unreadable glyphs.

For an authorized local replay, put one window of up to 1,000 original
`AgentMessage` records as a JSON array in `messages.json` in a private
directory (mode 0700) outside the checkout. Set `MUSTER_TRANSCRIPT_REPLAY`
to its absolute path and `MUSTER_REPLAY_PROVIDER` to the original provider.
Run the ignored Rust test `project_local_transcript_for_layout_replay` in
`muster-app-core`, then the Apple package test
`MacConversationTests.testLocalTranscriptDisclosureReplay` with the same
directory. The tests exercise the Rust projection and AppKit disclosure
bindings without invoking providers. Both the input and the generated
`timeline.pb` contain private session content. Remove them after testing.

### File rotation

All three file logs are written through `muster_paths::RotatingFile`
(`crates/muster-paths/src/log_file.rs`). Each `write` is one record, so a
record never spans two files. When a record would take the file past its
limit, the file is renamed to `<name>.1`, replacing the previous one, and a
new file starts; a file already past the limit when it is opened rotates
before its next record. If the rename fails (another process holds the
file on Windows), records keep going to the current file and the rename is
tried again after another sixteenth of the limit. On Windows the new file's
creation time is set to now, because NTFS would otherwise give it the old
file's, and the uploader tells files apart by it.

musterd runs the l4forwarder add-on with its standard error on a pipe. A
thread of musterd's own copies each line into `l4forwarder.log`, so a busy
daemon executor never holds up the forwarder, and a line that cannot be
written is dropped rather than leaving the add-on blocked on a full pipe.
Output with no newline is cut every 64 KiB.

`muster_log_init_file(level)` in `crates/muster-ffi/src/log_file.rs` logs as
`muster_log_init` does and also appends to `app.log`. The macOS app calls it
at level 3 (info). When a record would take the file past 8 MiB, the file
becomes `app.log.1` and a new one starts; records are never split. Each
launch begins with `app log opened, pid N`. If the file cannot be opened,
logging stays on stderr with one warning. The line format matches
`musterd.log`, so the two files can be read side by side by timestamp.

At `info`, `app.log` holds status and error lines: startup phases, cache,
updates, Presence, chat-watch failures and the local proxy's connection
results. Desktop update failures appear there as one `warn` line each
([ADR 0021](adr/0021-updates-and-distribution.md)).

Three retry loops report repeats at `debug`:

| Loop | Warns | Code |
|---|---|---|
| RPC proxy connection | once per target per 60 s, with the number skipped; at most 256 targets tracked | `crates/muster-rpc/src/lib.rs` |
| Log upload | when the failure text changes; `log upload recovered` at `info` afterwards | `crates/muster-logs/src/upload.rs` |
| Session watch | when the text changes or the last warning is 60 s old | `crates/muster-app-core/src/update/agents.rs` |

## Client diagnostic rows

Shared Rust builds diagnostic rows and hands them to the shell through a
fire-and-forget Effect. The Apple and Windows shells append each row, unread,
to `performance.jsonl` (`Sources/MusterCore/PerformanceLog.swift`,
`DesktopDiagnostics.cs`); Rust owns the schema and the shell checks only
framing and size. On Apple the rows are exported with
the OS performance samples from Settings, or sent to a Mac as described in
[IOS_PERFORMANCE_DIAGNOSTICS.md](IOS_PERFORMANCE_DIAGNOSTICS.md).

**Send and answer operations** (`crates/muster-app-core/src/send_diagnostics.rs`):
operation ID, client phase, monotonic time per attempt, wall-clock time,
error category and code, and the server's operation status when known. One
operation ID spans Locked Use preparation and execution; each attempt has its
own timing origin. An RPC acknowledgement does not mean the model replied,
and a timeout stays unknown.

**Session loading** (`crates/muster-app-core/src/session_diagnostics.rs`):
one trace per load with an opaque correlation ID. It records entry and retry,
service acquisition, the first watch event, each history request and
response, reconciliation, model publication, failure, cancellation and
lifecycle. Trace context and bounded timing events travel through RPC, so a
desktop proxy's timing reaches the same trace. The Apple shells add native
decode and main-thread model application timing. Model application is not
proof that a frame was drawn. `crates/muster-app-core/examples/session_load_probe.rs`
runs a load and prints its trace. `cache_applied` and `recent_page_applied`
distinguish the first display model from the final history. `catalog_load`
records service readiness, an exact cache confirmation or first-page receipt,
and failures. Times are monotonic microseconds within the attempt. The host
logs slow Codex reads with row counts and separate reading, projection and
usage durations in milliseconds.

**Cloud HTTPS** (`crates/musterd/src/cloud_http.rs`): failures are reported
as content-free transport categories with phase timing. On macOS the client
for provider Cloud sessions and the owner's own endpoints uses the operating
system's certificate verifier (`rustls-platform-verifier`), so an issuer the
Mac trusts locally works. Relay, device identity, DoH and update clients keep
their own trust. Redirects are off.

## Native failure images

The old screenshot analysis service was removed on 2026-12-21
([ADR 0022](adr/0022-diagnostics.md) §4). Optional window images now
belong to the [native AX recovery request](AGENT_CONTROL_DESIGN.md#native-ax-agent-recovery).
They are excluded from diagnostic logs and reports to other devices.
At each start
musterd deletes what the feature left: the store key `vision.config` and, on
macOS, the login-keychain item `dev.linsheng.musterd.vision` / `api-key`.
Code: `crates/musterd/src/retired.rs`.

## Hourly log upload

Release desktops send their log increments to the collector once an hour.
Phones never upload. Debug builds upload only with `--log-upload-url <URL>`
or `MUSTER_LOG_UPLOAD=<URL>`. Release builds use the private
`MUSTER_LOG_HOST` build setting for both logs and reports. Without it there
is no default destination. Explicit URLs and owner opt-outs still apply.
Before a release first ships with a
new collector URL, the collector must be installed and answering there, and
the privacy page (`deploy/public/privacy.html`) must describe the upload.

```text
musterd ── log_upload ──▶ muster-logs::collect ─▶ redact ─▶ wire (sign) ─▶ upload
                                                                    │
                                     HTTPS POST /v1/logs ◀──────────┘
```

- **Code.** The `muster-logs` crate has a client half (`collect`, `redact`,
  `wire`, `upload`) that musterd links without the `server` feature, and a
  server half (`server`, the `muster-logs` binary). `crates/musterd/src/log_upload.rs`
  gives the uploader the log files, the state file and, for each upload, the
  device signer, network id, kind, version, commit and the names to
  pseudonymize. The task runs only in a listening, non-phone daemon with a
  log directory.
- **Schedule.** The first upload comes an hour after the last acknowledged
  one, and never sooner than a random 2 to 10 minutes after start. Then
  hourly. A failure retries after 5 minutes, doubling to an hour.
- **Cursors.** `log-upload.json` holds a cursor per stream (`musterd`, `app`,
  `l4forwarder`) and inode. Each stream's `.1` file is read before its
  current one, so a rotation finishes the old file before the new one starts
  at zero. A shorter file than its cursor
  starts over. Only whole lines go. A file seen for the first time sends
  only its last 256 KiB. One upload carries at most 2 MiB of raw text per
  file; an older backlog is skipped and its size reported. Cursors advance
  on 2xx or a permanent refusal (400, 413, 415, 422) only.
- **Redaction**, on the device before compression: credentials, tokens,
  keys, secret-named fields, URL passwords and email addresses are removed;
  the home folder, user names in paths, device, host and account names, MAC
  addresses and public IP addresses become `<class:8 hex>` pseudonyms, an
  HMAC-SHA256 under a salt that exists only in `log-upload.json`. Private,
  loopback, link-local, CGNAT, benchmark and documentation addresses stay.
- **Envelope.** `application/x-muster-logs`: `MLOG`, version 1, a manifest
  (device key, network id, kind, version, commit, OS, time, nonce, chunks,
  payload SHA-256), a DER ECDSA signature under `MUSTER-LOGS-UPLOAD-V1` made
  through `HwSigner`, then the gzip members.
- **Switching it off.** `"enabled": false` in `log-upload.json`,
  `musterd --no-log-upload`, or `MUSTER_LOG_UPLOAD=off` (also `0`, `false`,
  `no`). The state file is read before each upload.

## The collector

`muster-logs serve` checks framing and limits, the signature, the digest,
stream names and chunk lengths before it keeps anything. It drops chunks at
or below its high-water mark per stream, inode and device, and appends the
rest as gzip members under `networks/<network>/<device>/<day>/`. The network
id is what the device claims; the signature proves only the device key.

| Limit | Value |
|---|---|
| Uploads per device | 12 an hour |
| Uploads per client address | 240 an hour |
| Compressed bytes per device | 128 MiB per UTC day |
| Body | 16 MiB (manifest 64 KiB, 16 chunks, 4 MiB raw each) |
| Clock skew | `created_at` within 24 hours |
| Retention | 30 days |

The deployed collector runs on a small VPS. A CDN proxies its public name on
port 443 to the VPS, where nginx terminates TLS and passes `/v1/logs`,
`/v1/reports` and `/healthz` to the collector on `127.0.0.1:9180`. The
collector's plain listener accepts only loopback addresses. It counts
per-address limits by `X-Real-IP`, which nginx sets from the CDN's client
address header; a client that reaches the origin directly could set it, so
those limits are advisory. The device URLs are compiled in as
`muster_logs::wire::DEFAULT_URL` and `muster_logs::report::DEFAULT_URL`.
Building, installing and checking the collector are in the
[deployment README](../src/muster/deploy/logs/README.md).

## Problem reports

A member who may read agent sessions on a desktop can send a problem report
from Settings, or from the iOS conversation menu with that session chosen.

In the experimental GPUI client, open **Settings → General → Report a
problem**. Logs start unchecked. Switching devices clears the form. Choose
sessions or logs, prepare the preview and check every excerpt. The full
redacted files may contain more text than the excerpts. Enter a title and
choose **Publish private issue** to submit. The link can be copied from the
receipt. Closing a preview sends nothing to the collector.

1. **Prepare.** `ReportPrepareRequest` names up to 8 sessions, a
   description, and whether to include logs. musterd checks each session
   against its provider's read permission. It collects the last 1 MiB of
   each Muster log stream, cut at a line: the current file's tail, and the
   end of its `.1` file only for what the current file lacks, and the last 500 messages of each session
   as Markdown, with tool calls cut to 2,000 characters. Everything goes
   through the upload redactor with the same salt, so pseudonyms match the
   hourly uploads. The daemon holds the report for 15 minutes, at most four
   at a time, and returns each file's name, size and first 4,000 characters.
2. **Review.** The app shows every file before anything is sent.
3. **Submit.** `ReportSubmitRequest` adds a title. musterd seals the report
   with the device key (`MRPT`, domain `MUSTER-LOGS-REPORT-V1`), posts it to
   `/v1/reports` and returns the issue URL.

Shared Rust owns the report flow (`ReportAction`, `ReportView`): the devices
that take reports, the chosen device's sessions, the steps and stale answers.
A desktop advertises `device.reports.v1` when it has a report URL. Release
builds use the configured collector when present. `MUSTER_REPORT_URL` overrides it and
`off` turns reports off; debug builds and embedded daemons have none. Code:
`crates/musterd/src/report.rs`.

A failed Agent send also files a report on its own: only a fresh
`agent.send` that the desktop definitely rejected, at most three a day per
install (local calendar day, kept across restarts). Failures over the budget,
or whose upload failed, are counted into the next report that goes out. The
report holds the counts by error kind and the device facts, never message
text, raw errors, session files, labels or logs. Code:
`crates/musterd/src/send_report.rs`.

The collector verifies the report, stores it under `reports/<day>/<id>/`
(mode 0600), commits each file to the private repository named by
`MUSTER_LOGS_GITHUB_REPO`, and opens one issue labelled `report`. The issue
carries the title with mentions neutralised, the fenced description, device
facts and links to the files; file text never goes into the issue. It files
as a GitHub App set up once through loopback-only pages reached over an SSH
tunnel, or with a fine-grained token when no App is saved. Limits: 3 reports
an hour and 20 per UTC day per device, 30 an hour per address, 20 an hour in
all, 16 files of 2 MiB each and a 12 MiB body. The
[deployment README](../src/muster/deploy/logs/README.md#problem-reports)
has setup, answers and the outbound-network trade-off.

## Testing

| What | Command or file |
|---|---|
| Collection, redaction, envelope, uploader | `cargo test -p muster-logs` |
| Upload end to end, including the proxied address limit and TLS | `crates/muster-logs/tests/end_to_end.rs` |
| Reports and GitHub App filing against a fake GitHub | `cargo test -p muster-logs --features server server::` |
| Redaction preview of a real log, sending nothing | `cargo run -p muster-logs --example redact_preview -- <log file>` |
| `app.log` | `crates/muster-ffi/tests/log_file.rs` |
| Send and session-load rows | tests in `send_diagnostics.rs` and `session_diagnostics.rs` (`muster-app-core`) |
| Removed screenshot analysis settings deleted at start | `cargo test -p musterd retired` |
| Repeated-failure levels | `proxy_failures_report_once_per_target_and_interval`, `proxy_failures_stay_bounded`, `only_a_new_failure_is_a_warning`, `an_unchanged_interruption_warns_once_per_report_interval` |
| Report rendering | `sessions_render_as_markdown_with_tools_fenced` (`musterd`) |

Run Rust commands from `src/muster`.

## Limits

- Redaction works by pattern. Free text, such as a report description or a
  session's messages, can still hold personal data. Reports therefore go to
  a private repository after the owner reviews every file.
- Per-address collector limits are advisory; any self-made device key can
  sign, so the global report limit bounds GitHub writes.
- The collector's unit has no outbound address filter, because filing
  reports needs HTTPS to GitHub. A host that never files reports can restore
  the filter (see the deployment README).
- Phones keep their diagnostics local; they reach a developer only when the
  owner exports or sends them.
