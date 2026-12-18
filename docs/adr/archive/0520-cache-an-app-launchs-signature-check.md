# ADR 0520: Reuse a desktop app launch's passed signature check for a minute

- Date: 2026-12-16
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted; measured on a paired Mac)
- Domain: desktop-send
- Related: [ADR 0468](0468-app-rpc.md) (the app links), ADR 0502

## Context

The daemon reads Orca every two seconds and DeepSeek Harness every second
over their local interfaces. Every exchange checks the peer process's code
signature against the app's requirement before trusting it. On an idle Mac
these checks were about 5% of the daemon's busy samples.

## Decision

- `SignedApp` remembers the last process that passed: its pid, its launch
  time and when it passed.
- A later check for the same pid with the same launch time, within 60
  seconds, is trusted without a new signature check.
- The launch time is still read on every call. A reused pid has a different
  launch time and is checked again.
- A failed check clears the memory.

## Alternatives

- Checking the signature only at connection would need the links to keep
  their sockets open. They reconnect for each exchange.
- Never rechecking a launch would miss an app replaced on disk while it runs.
  A minute bounds that.

## Consequences

- An app keeps the trust of its launch for at most a minute after its code
  changes on disk.
- The idle daemon checks each app's signature about once a minute.

## Verification

- `musterd`: a passed check stands only for that pid, that launch time and
  less than a minute
  (`a_passed_signature_check_stands_only_for_that_launch_and_a_minute`).
- Measured on a paired Mac together with ADR 0519 in one build: the
  daemon's CPU fell from about 18% to about 9%. The two changes were not
  measured apart.
