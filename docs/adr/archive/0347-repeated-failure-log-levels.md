# ADR 0347: Report a repeated failure once, not on every retry

- Date: 2026-11-30
- Status: Superseded by [ADR 0022](../0022-diagnostics.md) on 2026-12-18 (was: Accepted)
- Domain: diagnostics
- Related: ADR 0228 (hourly redacted log upload), `muster-logs` upload loop,
  `muster-rpc` proxy, `muster-app-core` session watch

## Context

Two days of the installed daemon and app logs (2026-11-28 to 2026-11-30) held
517 warnings. Most of them repeated one condition:

- the RPC proxy warned about every forwarded call to one offline peer (about
  260 lines), and also warned 73 times that a connection became *ready* after
  more than a second, which is not a failure;
- the log uploader warned every retry that the collector answered 404 (55
  lines);
- the app warned on every session-watch retry: 244 lines of "session watch
  ended" and 26 of "refused by local policy", up to one every second.

The repeats hid the warnings that needed attention (sidebar misses, question
panel timeouts) and are themselves uploaded as log volume.

## Decision

A retry loop reports a failure at `warn` when it is new, and at `debug` while
it repeats. Retry timing, returned errors, and trace events do not change.

- `muster-rpc`: a proxy connection failure is warned once per target per 60
  seconds; the next warning carries the number of failures skipped. The
  per-target table is bounded to 256 entries. "connection ready after N ms"
  is `info`.
- `muster-logs`: an upload failure is warned when its text differs from the
  last reported one; the first success afterwards logs "log upload recovered"
  at `info`.
- `muster-app-core`: a session-watch interruption is warned when its text
  differs from the last reported one or that report is 60 seconds old.

Every caller still receives its own error; only the log level of a repeat
changes.

## Alternatives

- A shared rate-limit helper crate: three call sites with different keys
  (target, error text, error text plus age) do not justify a new dependency
  edge between `muster-rpc`, `muster-logs` and `muster-app-core`.
- Dropping repeats entirely: `debug` keeps them available when a developer
  raises the level.
- Changing retry cadence (longer back-off): that changes recovery time and is
  a separate decision.

## Consequences

A persistent outage leaves one warning per minute per target (RPC, session
watch) or one per distinct answer (upload) instead of one per attempt. The
skipped count on the RPC warning is the only place the volume is visible at
`warn`. The causes themselves (offline peer, collector URL answering 404,
policy refusal) are not addressed here.

## Verification

- Unit tests: `proxy_failures_report_once_per_target_and_interval`,
  `proxy_failures_stay_bounded` (`muster-rpc`),
  `only_a_new_failure_is_a_warning` (`muster-logs`),
  `an_unchanged_interruption_warns_once_per_report_interval`
  (`muster-app-core`).
- Not verified: the installed daemon and app were not rebuilt or reinstalled,
  so the effect on live log volume is unmeasured.
