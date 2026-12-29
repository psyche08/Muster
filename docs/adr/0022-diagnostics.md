# ADR 0022: Diagnostics

- Date: 2026-12-18
- Status: Accepted
- Domain: diagnostics
- Fact document: [DIAGNOSTICS.md](../DIAGNOSTICS.md)
- Related: [ADR 0002](0002-network.md), [ADR 0004](0004-locked-use.md), [ADR 0005](0005-desktop-writers.md), [ADR 0021](0021-updates-and-distribution.md)

## Context

Muster runs on several devices that its developer cannot watch: a daemon and a
desktop app on each computer, an app on each phone, and links between them.
When something fails, the evidence has to come from what the software itself
records. That evidence must not carry what Muster exists to protect: messages,
prompts, answers, credentials and the names of people and devices.

This record covers what Muster records for diagnosis, where it keeps it, what
leaves the device, and the rules every diagnostic follows. Network probing and
performance sampling have their own documents, linked from the fact document.

This record consolidates the archived records listed under "Records it
replaces".

## Decision

### 1. Rules every diagnostic follows

- Diagnostics are content-free. No record holds message text, prompts,
  answers, attachments, request or response bodies, raw error messages from
  a provider, authentication challenges, signatures, tokens, credentials,
  arbitrary URLs, network addresses, or device and session names. Targets
  are one-way digest prefixes; operation IDs are bounded ASCII. (was 0026,
  0038, 0147)
- Diagnostics never decide anything. They do not gate a send, cause a retry,
  change an outcome, or count as a business event. A storage failure is
  dropped, not retried. (was 0038, 0147)
- Diagnostic files are bounded: the client rows and `app.log` have a size
  limit and a fixed number of rotations. (was 0038, 0137)
- A retry loop logs a failure at `warn` when it is new, and at `debug` while
  it repeats. Retry timing and returned errors do not change. (was 0347)

### 2. Local logs

- macOS reports settled transcript layout faults through unified logging.
  Rate-limit the category to one warning per controller per ten seconds.
  Record only the fault category, counts and viewport height. Layout
  reconciliation works independently of logging. A private test replay
  requires an explicitly supplied local fixture. No transcript or screen
  capture goes into the diagnostic log or uploader.

- musterd writes `musterd.log` and the macOS app writes `app.log`, both in
  `muster_paths::log_dir()`: `~/Library/Logs/Muster` on macOS, or
  `$MUSTER_DIR` when set, so a development app logs beside its development
  daemon. (was 0137)
- Every log is kept to two files by `muster_paths::RotatingFile`: past its
  limit `<name>` becomes `<name>.1`, replacing the old one, and a record
  never spans the two. The limits are 16 MiB for `musterd.log` and 8 MiB
  for `app.log` and `l4forwarder.log`. A failed rename keeps appending to
  the current file and tries again later; losing records would be worse
  than a long file. (was 0137; amended 2026-12-18)
- musterd pipes the l4forwarder add-on's standard error and copies each
  line into `l4forwarder.log` on a thread of its own, so a busy executor
  never blocks the forwarder. (amended 2026-12-18)
- The app opens the file through `muster_log_init_file(level)` in
  `muster-ffi`, at 8 MiB per file. Each launch starts with
  `app log opened, pid N`. If the file cannot be opened, logging stays on
  stderr with one warning. The format matches `musterd.log`. (was 0137)
- iOS, Android and HarmonyOS log to stderr, where their tools collect it.
  (was 0137)
- Repeated failures: the RPC proxy warns once per target per 60 seconds,
  with the number of failures skipped, from a table of at most 256 targets,
  and "connection ready after N ms" is `info`. The log uploader warns when
  the failure text changes and logs `log upload recovered` at `info`. The
  app's session watch warns when the text changes or the last warning is 60
  seconds old. (was 0347)

### 3. Client diagnostic records

- Shared Rust emits structured diagnostic rows through a fire-and-forget
  Effect. The Apple shells append them, unread, as JSONL to the bounded
  `performance.jsonl` pair (2 MiB each, directory mode 0700) and export them
  with the OS performance samples. The Windows shell keeps the same pair in
  `Diagnostics` under the state directory, off the window's thread, and has
  no export or OS samples. No platform code infers delivery from them.
  (was 0038, 0147)
- Send and answer operations record the operation ID, phase, monotonic time
  per attempt, wall-clock time, a structured error category and code, and the
  server's operation status when known. One operation ID spans Locked Use
  preparation and execution; each attempt has its own timing origin. An RPC
  acknowledgement is not a model reply, and a timeout stays unknown. Code:
  `muster-app-core/src/send_diagnostics.rs`. (was 0038)
- Loading a session records one trace with an opaque correlation ID: entry
  and retry, service acquisition, the first watch event, each history request
  and response, reconciliation, model publication, failure, cancellation and
  lifecycle. Read-only trace context and bounded timing events travel through
  RPC, so a desktop proxy's timing reaches the same observer. Timing events
  never count as a watch's first business event. Connection closes use fixed
  reason categories. The Apple shells add native decode and main-thread model
  application timing under Rust's trace token; that shows the model was
  applied, not that a frame was drawn. Code:
  `muster-app-core/src/session_diagnostics.rs`. (was 0147)
- Initial catalog and recent history events record elapsed time, opaque
  device references and counts. Slow Codex reads log aggregate query,
  projection and usage costs. No titles, message text or source paths
  enter these measurements.
- Cloud HTTPS failures are reported as bounded, content-free transport
  categories with native phase timing. (was 0026)
- On macOS, provider Cloud HTTPS and the owner's own endpoints use Rustls
  with the operating system's certificate verifier, so a locally trusted
  issuer works. Relay, device identity, DoH and update clients keep their own
  trust. Redirects stay off. Code: `musterd/src/cloud_http.rs`. (was 0026)
- Native AX diagnostics keep a bounded sample of matching composer metadata,
  separate from unrelated toolbar controls, so the sample is not used up
  before the controls that matter. (was 0026)

### 4. Native send failures

- A failed native send reaches the phone as the daemon reported it.
  The diagnostics service never forwards the report to a model.
- The optional single-window input to [native recovery](0030-native-ax-recovery.md)
  stays out of diagnostics, remote replies and log uploads.
- Standalone failure screenshot analysis (was 0116) was removed on 2026-12-21; see
  Amendments. Its fields stay reserved: `Request.vision` and
  `Response.vision` (74) in `muster.proto`, `Intent.vision` (93) and
  `ViewModel.vision` (37) in `app.proto`.
- At each start, musterd deletes what the feature left: the store key
  `vision.config`, and on macOS its login-keychain item (service
  `dev.linsheng.musterd.vision`, account `api-key`). It reads the item's
  attributes first, which never prompts, so a Mac that never saved a key is
  asked nothing. A failure is logged and tried again at the next start.
- Screen Recording stays: musterd still asks for it for the remote display
  ([ADR 0017](0017-desk-and-displays.md)).

### 5. Hourly log upload

- Release desktops upload their logs once an hour to the collector. Phones
  never upload. Debug builds upload only when given a URL. The client half of
  `muster-logs` (`collect`, `redact`, `wire`, `upload`) is linked into
  musterd without the server feature; `musterd::log_upload` supplies the log
  files, the state file and a fresh identity for each upload. (was 0228)
- Release builds with `MUSTER_LOG_HOST` set at build time default to uploads.
  Without it there is no implicit log or report destination. Owner switches still apply. Before a
  release first ships with a collector URL, three things are done by hand:
  the collector is installed, it answers at that URL from the owner's own
  networks, and the published privacy page describes what is uploaded, how
  it is redacted, how long it is kept and how to turn it off. Until the
  collector answers, desktops retry and lose only the backlog beyond the
  per-upload cap. (was 0228, 0231)
- The first upload comes an hour after the last acknowledged one, never
  sooner than a random 2 to 10 minutes after start. A failure retries after 5
  minutes, doubling up to an hour. (was 0228)
- `log-upload.json` (mode 0600) holds one cursor per stream and inode, and
  each stream's `.1` file is read before its current one, so a rotation
  keeps its place. Only whole lines are sent. A file seen for the
  first time sends only its last 256 KiB. One upload carries at most 2 MiB of
  raw text per file; an older backlog is skipped and its size reported.
  Cursors advance only on 2xx or a permanent refusal (400, 413, 415, 422).
  (was 0228)
- Redaction runs on the device before compression and signing. It removes
  PEM blocks, JWTs, API-key shapes, `Bearer` and `Basic` credentials,
  secret-named key-value pairs, URL passwords, email addresses, and Chinese
  resident-ID and mobile numbers. It replaces with a stable pseudonym the
  home folder, user names in paths, device, host and account names, MAC
  addresses, public IPv4 and global IPv6 addresses. Private, loopback,
  link-local, CGNAT, benchmark and documentation addresses stay. A pseudonym
  is an HMAC-SHA256 under a 32-byte salt that exists only in the device's
  state file. (was 0228)
- An upload is one `POST` of `application/x-muster-logs`: `MLOG`, version,
  a manifest, a DER ECDSA signature and the gzip payload. The device key
  signs the manifest under the domain `MUSTER-LOGS-UPLOAD-V1`, through
  `HwSigner`, and the manifest binds the payload by SHA-256. (was 0228)
- The owner turns uploads off with `"enabled": false` in `log-upload.json`,
  `musterd --no-log-upload` or `MUSTER_LOG_UPLOAD=off`.
  `--log-upload-url` or `MUSTER_LOG_UPLOAD=<URL>` names another collector.
  The uploader refuses any URL that is not HTTPS, except HTTP to loopback.
  (was 0228)

### 6. The collector

- `muster-logs serve` verifies framing and limits (64 KiB manifest, 16
  chunks, 4 MiB raw per chunk, 16 MiB body), the signature, the digest,
  stream names and every chunk's length before it keeps anything. It drops
  chunks at or below its high-water mark, so a lost acknowledgement stores
  nothing twice. Logs are kept per network and device as daily gzip files.
  (was 0228)
- Limits: 12 uploads an hour per device, 240 an hour per client address,
  128 MiB compressed per device per UTC day, and `created_at` within 24
  hours. A refusal for rate or quota answers 429. Day directories older than
  30 days are deleted hourly. (was 0228)
- The deployed collector runs on a small VPS. A CDN proxies its public name
  on port 443 to the origin, whose nginx terminates TLS and passes `/v1/logs`,
  `/v1/reports` and `/healthz` to the collector on `127.0.0.1:9180`. The
  collector's plain listener refuses any non-loopback address. The URLs are
  `wire::DEFAULT_URL` and `report::DEFAULT_URL`. (was 0229, 0394)
- The per-address limits count `X-Real-IP`, which nginx sets from the CDN's
  client-address header. A client that reaches the origin directly can set
  that header, so the per-address limits are advisory; the per-device limits
  and the signatures do not depend on it. (was 0229, 0394)
- Timeouts fit the CDN's 100-second origin limit: a report has 90 s, each
  GitHub request 20 s, nginx waits 95 s and the device 120 s. (was 0394)
- The collector is cross-built for `x86_64-unknown-linux-gnu` in a Debian
  bookworm container, because the host cannot build it. (was 0394)

### 7. Problem reports

- A member who may read agent sessions on a desktop can file a problem
  report. `ReportPrepareRequest` names up to 8 sessions, a description, and
  whether to include logs. Each session is checked against its provider's
  read permission. (was 0391)
- The report holds the last 1 MiB of each Muster log stream, cut at a line
  (a `.1` file fills only what its current file lacks), and the
  last 500 messages of each session as Markdown, with tool calls cut to
  2,000 characters. Everything, the description included, goes through the
  upload's redactor with the same salt. The daemon holds a prepared report
  for 15 minutes, at most four at a time, and returns each file's name, size
  and first 4,000 characters for review. (was 0391)
- `ReportSubmitRequest` adds a title. The daemon seals the report with the
  device key under the magic `MRPT` and the domain `MUSTER-LOGS-REPORT-V1`,
  posts it to `/v1/reports` and returns the issue URL. A report is filed
  once. (was 0391)
- A desktop with a report URL advertises `device.reports.v1`. Release builds
  use the configured collector when present. `MUSTER_REPORT_URL` overrides it, and `off`
  turns reports off. Debug builds and embedded daemons have none. (was 0391)
- The collector verifies a report like an upload, refuses duplicate or
  reserved file names, and limits reports to 3 an hour and 20 per UTC day per
  device (kept across restarts), 30 an hour per address and 20 an hour in
  all. It stores the report with mode 0600 under the same retention. (was
  0391)
- It commits each file to the private repository named by
  `MUSTER_LOGS_GITHUB_REPO`, then opens one issue labelled `report`. The
  issue has the title with mentions neutralised, the description fenced so
  nothing in it renders, the device facts, links to the files, and a note
  that redaction is by pattern. File text never goes into the issue. An
  unconfigured collector answers 503; a GitHub failure answers 502 and keeps
  the copy. (was 0391)
- The collector files as a GitHub App. The owner creates it once from a
  manifest through the collector's setup pages: private, no webhook,
  Contents and Issues read-write plus Metadata read. The App's id and key go
  in `github-app.json` (mode 0600); the client and webhook secrets are not
  kept. Before filing, the collector signs a nine-minute RS256 JWT with
  `ring` and takes an installation token for the reports repository alone,
  reused for 50 minutes. (was 0395)
- Setup is fenced. nginx does not forward `/setup/`. The collector answers
  setup paths only on its plain loopback listener, only for a loopback
  `Host` with no proxy header, with a one-time `state` valid for an hour, and
  only while no App is saved. The owner reaches the pages through an SSH
  tunnel. (was 0395)
- A saved App takes precedence. Without one, a fine-grained token in
  `MUSTER_LOGS_GITHUB_TOKEN` still works. (was 0391, 0395)
- The collector's unit has no outbound address filter, because filing needs
  HTTPS to GitHub, whose addresses change. Inbound stays loopback-only. A
  host that never files reports can restore the filter with a drop-in. (was
  0391)
- A failed Agent send can file its own report. Only a fresh `agent.send`
  that the desktop definitely rejected counts, classified by error kind
  (unavailable, timeout, busy, access, invalid, missing, conflict, other).
  Each install allows three automatic reports per local calendar day, kept
  across restarts; failures over the budget, and those of an upload that
  failed, are counted and carried into the next report that goes out. A
  duplicate or uncertain outcome never files one. The report goes through the
  same sealed report endpoint and holds the counts, device key, kind, version
  and build commit only: no message text, raw error, session file, device
  label, member name, network ID or log. It follows the report URL and its
  opt-out; manual reports are independent of it. Code:
  `crates/musterd/src/send_report.rs`. (was 0498)

## Alternatives

- Upload raw logs and redact on the collector. Rejected: the collector would
  hold the originals. Redaction runs on the device. (was 0228)
- Run the collector on a public port of its own beside the relay. Replaced:
  every new external port is one more reachability dependency for clients
  behind NAT-only gateways. (was 0228, 0229)
- Put the collector behind the download site's nginx under its own name.
  Replaced before it was deployed: the owner chose a VPS reached through a
  CDN-proxied name. (was 0229, 0394)
- Trust `X-Forwarded-For` for the client address. Rejected: its leftmost
  entry can be supplied by the client. (was 0229)
- Let each reporter file with their own GitHub account. Rejected: every
  desktop would hold a GitHub token with write access to the private
  repository. (was 0395)
- A shared rate-limit crate for repeated failures. Rejected: three call sites
  with different keys do not justify a new dependency edge. (was 0347)
- Drop repeated failures entirely. Rejected: `debug` keeps them for a
  developer who raises the level. (was 0347)
- File reports with a personal access token. Kept only as a fallback: the
  owner handles a secret, must renew it before it expires, and gets no
  notification for issues opened under their own account. (was 0395)
- Import an intercepted leaf or a private root, or disable verification, for
  Cloud HTTPS. Rejected: OS trust covers the locally trusted issuer without
  weakening any other client. (was 0026)

## Consequences

- Redaction works by pattern. A description or a session can still contain
  personal data, which is why reports go to a private repository and the
  review step shows every file before submission.
- The per-address collector limits are advisory; the per-device limits are
  not, but any self-made key can sign, so the global report limit is the
  real bound on GitHub writes.
- Without an outbound filter, a compromised collector could open outbound
  connections.
- Desktops installed before the collector's current URL keep the old URL
  until they update. That URL never had a collector, so they upload nothing.
- A persistent outage leaves one warning a minute per target, or one per
  distinct answer, instead of one per attempt.
- Model application timing proves the model was applied, not that a frame
  was drawn.

## Verification

- `cargo test -p muster-logs` covers collection, redaction, the envelope and
  the uploader; `crates/muster-logs/tests/end_to_end.rs` covers redacted,
  once-only storage, refusals, the proxied address limit and TLS.
  `cargo test -p muster-logs --features server server::` covers reports and
  GitHub App filing against a fake GitHub on loopback.
- `cargo run -p muster-logs --example redact_preview -- <log file>` shows
  redaction without sending anything.
- `crates/musterd/src/retired.rs` tests that the removed screenshot
  analysis settings are deleted at start, and that a second start changes
  nothing.
- `crates/muster-app-core/src/send_diagnostics.rs` and
  `session_diagnostics.rs` tests cover privacy, identity and bounds;
  `crates/muster-app-core/examples/session_load_probe.rs` probes a live load.
- `crates/muster-ffi/tests/log_file.rs` covers `app.log`.
- Repeated-failure levels: `proxy_failures_report_once_per_target_and_interval`
  and `proxy_failures_stay_bounded` (`muster-rpc`),
  `only_a_new_failure_is_a_warning` (`muster-logs`),
  `an_unchanged_interruption_warns_once_per_report_interval`
  (`muster-app-core`).
- The privacy page is `deploy/public/privacy.html`; its "Automatic
  diagnostic logs" section covers the hourly upload.
- Open: the effect of the repeated-failure levels on installed log volume is
  unmeasured; the privacy page does not mention problem reports; deleting
  the old keychain item has no recorded run on a Mac that had saved a key.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0026](archive/0026-cloud-trust-and-native-diagnostics.md) | Use platform Cloud trust and expose bounded native diagnostics | In force: §1, §3 |
| [0038](archive/0038-client-send-diagnostics.md) | Export content-free client send diagnostics | In force: §1, §3 |
| [0116](archive/0116-failure-screenshot-analysis.md) | Look at a failed native send with the user's own LLM | Removed on 2026-12-21: §4 records the removal |
| [0137](archive/0137-keep-the-desktop-apps-log-in-a-file.md) | Keep the desktop app's log in a file | In force: §2 |
| [0147](archive/0147-correlated-session-load-diagnostics.md) | Correlated session loading diagnostics | In force: §1, §3 |
| [0228](archive/0228-hourly-redacted-log-upload.md) | Desktops upload redacted log increments hourly, grouped by network | In force: §5, §6; endpoint amended by 0229 and 0394 |
| [0229](archive/0229-log-collector-behind-nginx-on-8443.md) | The log collector behind nginx on port 8443 | Amended by 0394: the endpoint was never deployed; nginx on loopback in force: §6 |
| [0347](archive/0347-repeated-failure-log-levels.md) | Report a repeated failure once, not on every retry | In force: §1, §2 |
| [0391](archive/0391-problem-reports-to-a-private-repository.md) | File redacted problem reports as issues in a private repository | In force: §7; token filing amended by 0395 |
| [0394](archive/0394-log-collector-on-v-behind-cloudflare.md) | Run the log collector on a VPS behind a CDN | In force: §6 |
| [0395](archive/0395-file-reports-as-a-github-app.md) | File problem reports as a GitHub App | In force: §7 |
| [0498](archive/0498-device-controls.md) | Device controls and bounded send failure reporting | Partly: automatic send failure reports, §7. The rest is in [ADR 0003](0003-identity-and-access.md) and [ADR 0017](0017-desk-and-displays.md) |

The release record [0231](archive/0231-release-apple-1-1-47.md), superseded
by [docs/RELEASES.md](../RELEASES.md), is the source of the release
prerequisites in §5.

## Amendments

### 2026-12-29 — Private service hosts

Supply one private collector host at build time for logs and reports.
Unconfigured builds have no implicit destination. Preserve explicit
runtime URLs, upload opt-outs and the existing wire paths. Check both
configured and missing-host routing in unit tests.

- 2026-12-26. Separated catalog, provisional page and Codex reader timings so that device reconnection, database work and accounting delays can be distinguished in the logs. Verified with the shared loading tests and local replay.

- 2026-12-25. Distinguish native recovery images from the retired service.
  Check the AX request envelope and retain startup cleanup of old settings.

- 2026-12-25. Diagnose empty, detached, overlapping and displaced
  conversation rows locally. Verify with a hidden-host regression test
  and a private offline transcript replay.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-27: §3 keeps the client rows on Windows, which answered the
  effect as unavailable and lost them. Verified with
  `DesktopDiagnosticsTests` (bounds, order, a torn line, an unusable
  folder) and by a run against the isolated development daemon. §7: a
  client numbers its report requests across reports, so a late answer to a
  cancelled one no longer replaces the files under review.
- 2026-12-18: `musterd.log` and `l4forwarder.log` are rotated like
  `app.log`. They had been appended without a bound; one desktop's
  `musterd.log` had reached 70 MB in three weeks. The rotation moved from
  `muster-ffi` into `muster_paths::RotatingFile` so all three logs share it.
  musterd now pipes the add-on's output instead of handing it the file,
  since the add-on cannot rename a file it only inherited. The uploader and
  problem reports read each stream's `.1` file first, and a report still
  takes at most 1 MiB per stream. Alternatives: a copy-and-truncate by
  musterd would lose lines written during the copy; rotation inside the
  add-on would tie its release to musterd's flag. Verified by unit tests in
  `muster-paths`, `muster-ffi`, `muster-logs` and `musterd` (`l4forwarder`,
  including a real child process on Unix), and by `cargo check` for Windows
  and Linux targets.
- 2026-12-21: Failure screenshot analysis is removed (§4). The owner asked
  for it to go. It had no recorded acceptance on an installed Mac, it sent
  a picture of the app window, conversation included, to an outside
  service, and its settings page sat beside the AX agent's, which asks for
  the same kind of endpoint. The request, the view-model field, the
  settings page, the ScreenCaptureKit window capture and the after-send
  hook are gone; the field numbers are reserved. The endpoint rules it
  shared with voice input and the AX agent moved to
  `muster_agent::owner_endpoint`, and the keychain helper to
  `muster_platform::macos::keychain`. musterd deletes the stored settings
  and the keychain item at start, since a key should not outlive the
  feature it was given to. Alternatives: keep the feature off by default,
  rejected because an unused path that captures windows is still code that
  can capture windows; leave the stored key, rejected for the same reason
  the key was write-only. Verified by `cargo test -p musterd retired` and
  the workspace tests.
