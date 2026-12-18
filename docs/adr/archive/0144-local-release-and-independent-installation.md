# ADR 0144: Local Apple release and independent installation jobs

- Date: 2026-11-06
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Accepted; three Mac installations verified)
- Domain: updates-distribution
- Related: ADR 0143; DESKTOP_UPDATES.md

## Context

The operator requests local compilation and notarization after the remote signing
key was inaccessible. Existing remote Macs can be reached through Muster, but
probed independent physical routes are unavailable. An SSH-driven installation
would lose its execution channel when the daemon stops.

## Decision

Build both Apple artifacts on the operator workstation from the clean main release
commit recorded in ADR 0143. Sign and notarize macOS using the existing local
Developer ID and Presence profile; sign iOS for registered devices. Keep the desktop feed private key on its current host and send
only the package and feed there for signing.

This supersedes only ADR 0143's physical-path-only installation decision. Prefer
an independent physical route. Otherwise stage and verify all inputs first, then
submit a one-shot job to the target user's launchd domain. The installer runs on
the target independently of SSH and records durable progress and results locally.
Confirm the job was accepted before leaving the connection. Never drive bundle
replacement directly inside a Vnet SSH session or replay a job whose result is
unknown. Reconnect for readback after the daemon returns; an unreachable target
remains unverified and requires independent recovery.

Preserve the Rust update lease, scheduler-idle, signing and identity gates.
Atomically exchange the verified candidate with the installed bundle and remove
the old program immediately; retain no program backup. This does not remove app
data. Normal Launch Services startup and bounded runtime checks remain required.

## Alternatives

Unlocking the remote Keychain automatically is prohibited; the operator selected
local signing. An SSH-bound script can be interrupted at daemon shutdown. Waiting
for a physical route is unnecessary when execution is owned by the target's
launchd, but remains required if job submission or durable logging cannot be
established. Retaining old programs conflicts with the operator's deployment rule.

## Consequences

The job survives loss of its delivery channel. A failed daemon startup can still
require physical recovery, and is not claimed as successful installation. Local
signing and remote feed signing have separate evidence; no private key is copied.

## Verification

Before execution verify exact source, signed artifacts and staged hashes. Record
launchd submission, per-host durable result, unchanged identity, installed version
and daemon health separately. Publication, iPhone installation and real-provider
latency acceptance remain separate. Execution evidence follows below.

### Execution evidence (2026-11-06)

Both remote user GUI launchd domains accepted independent one-shot jobs after
staged-package hash verification. Their durable completion records were read back
following daemon restart. The local Mac completed the same procedure. All three
jobs preserved device identity, verified the expected binary hash and main commit,
and restored relay/Vnet. Atomic replacement staged the candidate on the application
volume, avoiding cross-volume rename failures. The exchanged old program was
removed immediately. No SSH session owned the stop/replace/start sequence.

Local build, notarization, remote feed signature and public download verification
passed as recorded in ADR 0143. Physical iPhone installation and provider latency
acceptance remain pending; these are not established by launchd completion.

### Restoring the system LaunchAgent after an attended update (2026-11-29)

A headless update exchanged the bundle while the previous launchd job was
exiting. Its installer accepted a successful job lookup as recovery, discarded
bootstrap errors, then polled only the RPC socket. The job disappeared and the
socket stayed down until the system plist was bootstrapped separately. The old
logs cannot distinguish a stale successful lookup from exhausted bootstrap
retries. The service was enabled and the unchanged system plist subsequently
worked.

For the system LaunchAgent introduced by ADR 0227, record the daemon PID before
bootout. After exchange, reconcile launchd observations with a bounded deadline.
Wait for a departing PID, bootstrap the installed system plist when absent and
allow a stopped system job to start without killing a running daemon. Verify
the registered plist and a running replacement PID, then verify the expected
commit and device identity through RPC. Preserve background-only operation for
an update started with the UI closed. A fixed delay or opening the GUI cannot
establish these conditions. The update lease and bundle verification still
belong to the installer. Record launchctl failures in its local job log.

Verification covers a stale job, a transient bootstrap failure, a stopped job
and a permanent failure. Device acceptance requires a real bundle exchange,
a different running build and PID, unchanged identity and policy, independent
and overlay readback, and no operator startup command.

A signed and Apple-notarized portable update on a background-only Mac reproduced
the relevant transition. Immediately after the exchange, launchd still printed
the previous PID with state `SIGTERMed`. The independent installer waited for
absence, bootstrapped the system plist once and observed a new running PID.
The GUI stayed closed. Local RPC reported the new source commit and unchanged
identity and policy. The first connectivity check was early; independent LAN
and overlay readbacks subsequently confirmed relay and virtual networking, with
the same PID healthy at a further sixty-second check. No operator start command
was issued. This exercised the target-owned portable job with unchanged product
version and a different daemon build; the in-app feed path was not exercised.
