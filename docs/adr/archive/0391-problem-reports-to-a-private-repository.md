# ADR 0391: File redacted problem reports as issues in a private repository

- Date: 2026-12-07
- Status: Superseded by [ADR 0022](../0022-diagnostics.md) on 2026-12-18 (was: Accepted; source and tests verified, collector deployment and the private repository pending)
- Domain: diagnostics
- Related: [ADR 0228](0228-hourly-redacted-log-upload.md), [ADR 0229](0229-log-collector-behind-nginx-on-8443.md), [ADR 0038](0038-client-send-diagnostics.md), [ADR 0026](0026-cloud-trust-and-native-diagnostics.md), [deploy/logs](../../../src/muster/deploy/logs/README.md)

## Context

To report a broken session, the owner had to collect a desktop's logs and
copy the conversation by hand. Hourly log uploads (ADR 0228) reach the
collector, but they carry no conversation and no description, and only the
operator can read them. The owner asked for one action: choose the sessions
with the problem, and publish Muster's logs and those sessions, redacted, as
a GitHub issue.

ADR 0038 keeps automatic diagnostics content-free. A problem report is
different: the owner chooses it and reviews it every time.

The owner chose to have:

- the issues filed in a private repository;
- the collector post them, so devices never hold a GitHub token.

## Decision

- **On the desktop (musterd), prepare.** A member who may read some agent
  session sends `ReportPrepareRequest` with up to 8 session ids, a
  description, and whether to include logs. Each session is checked against
  its provider's read permission.
  - **Logs:** the last 1 MiB of each Muster log (`musterd.log`, `app.log`,
    `app.log.1`, `l4forwarder.log`), cut at a whole line.
  - **Sessions:** the last 500 messages of each, rendered as Markdown. Tool
    calls and results are shortened to 2,000 characters.
  - **Redaction:** everything, the description included, goes through the log
    upload's redactor (`muster-logs::redact`) with the same salt, so the
    pseudonyms match the hourly uploads.
  - **Review:** the daemon holds the report for 15 minutes, at most four at a
    time, and returns each file's name, size and first 4,000 characters.
- **On the desktop (musterd), submit.** `ReportSubmitRequest` comes from the
  same caller with a title. The daemon seals the report with the device key
  under its own magic (`MRPT`) and signature domain
  (`MUSTER-LOGS-REPORT-V1`). It sends it to the collector's `/v1/reports`
  and returns the issue URL. A report is filed once.
- **Desktop advertisement.** A desktop with a report URL advertises
  `device.reports.v1`. Release builds use the production collector.
  `MUSTER_REPORT_URL` overrides it, and `off` turns reports off. Debug builds
  and embedded daemons have none.
- **Collector (`muster-logs serve`).** `POST /v1/reports`:
  - **Checking:** verifies the report and its clock, refuses duplicate or
    reserved file names, and rate-limits. Limits: 3 per device an hour,
    20 per device per UTC day (kept across restarts), 30 per address an
    hour, and 20 per hour from all devices together, since any self-made key
    can sign.
  - **Storing:** under `reports/<day>/<id>/` with mode 0600; the existing
    retention removes it.
  - **GitHub:** commits each file to `reports/<day>/<id>/` in the private
    repository named by `MUSTER_LOGS_GITHUB_REPO`, using the token in
    `MUSTER_LOGS_GITHUB_TOKEN` (Contents and Issues on that repository only).
    It then opens an issue labelled `report`. The issue holds the title with
    mentions neutralised, the description in a fence longer than any backtick
    run in it, the device facts, links to the files, and a note that
    redaction is by pattern. File text never goes into the issue body.
  - **Failures:** unconfigured answers 503; a GitHub failure answers 502 and
    the stored copy is kept.
- **Collector service.** The unit no longer restricts IP addresses to
  localhost, because filing reports needs outbound HTTPS to GitHub. The
  listener stays loopback-only behind nginx, and the rest of the hardening
  is unchanged. nginx gains the `/v1/reports` location.
- **App.** `ReportAction` (open, prepare, submit, close) and `ReportView`.
  Shared Rust owns the devices that take reports, that device's known
  sessions (newest first), the steps, and stale-answer handling. The Apple
  shells add "Report a problem…" in Settings and in the iOS conversation
  menu, which preselects that session. A sheet chooses, shows every file for
  review, and publishes.

## Alternatives

- **A token on every device.** Rejected by the owner: one secret per device,
  and every device able to write the repository.
- **The public repository.** Rejected by the owner, because redaction is by
  pattern and free text can still identify people and projects.
- **Opening a prefilled GitHub issue page.** A URL cannot carry logs, and it
  is not one action.
- **Sending reports without review.** ADR 0038 forbids sending conversation
  content automatically. The review step is what makes it the owner's choice.

## Consequences

- One action files a reviewable, redacted report. The collector becomes a
  GitHub client with a token scoped to one repository.
- Files and issues stay in the repository until the owner deletes them.
  Retention covers only the collector's copy.
- If GitHub fails partway, the files already committed stay without an issue.
  GitHub's write limits can also turn a burst into 502s.
- Redaction misses free-text personal data. The sheet says so and shows the
  files first.
- Only desktops prepare reports. A phone's own diagnostics are not included.

## Verification

- **muster-logs:** report sealing and opening, tampering, the upload/report
  separation, names, sizes and log tails. The collector's 15 new tests run
  end to end against a fake GitHub API on loopback, covering:
  - storing, committing and filing;
  - the label retry;
  - 502 with the report kept;
  - 503 when unconfigured;
  - 400 and 403 refusals;
  - per-device, daily, source and overall limits;
  - name checks and retention.
- **musterd:** session rendering. **muster-app-core:** the open, prepare,
  stale-answer, review, submit and close flow, with only devices that take
  reports offered.
- **Builds:** the Swift package builds with the sheet.
- **Pending:** creating the private repository and token, deploying the
  collector, nginx and unit changes, and filing a report from an installed
  phone against a release desktop.

## Device acceptance: iOS (2026-12-07)

A wired iPhone ran a Debug build of `main` at 80f1b6fc against five
desktops on Muster 1.5.0, none of which offers `device.reports.v1`.

- The conversation's "…" menu opens Report a problem. The sheet says no
  device here takes problem reports yet and asks to update Muster on the
  Mac. Prepare stays disabled, and the logs switch and description field
  are shown.
- Preparing, reviewing and publishing a report were not tried. They need a
  desktop on this release and the deployed collector.

