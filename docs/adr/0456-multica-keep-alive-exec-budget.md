# ADR 0456: Spend few container execs on Multica keep-alive

- Date: 2026-12-11
- Status: Accepted; source tests verified on macOS, installation and runtime
  acceptance pending
- Related: [ADR 0156](0156-container-process-resource-lifecycle.md) (exec
  resources; this ADR supersedes its 15-second daemon probe),
  [ADR 0126](0126-multica-bridge-follows-the-container-gateway.md),
  [ADR 0078](0078-multica-daemon-detection-without-pid-file.md),
  [Multica architecture](../architecture/multica.md); upstream
  apple/container#2057 and the open fix apple/container#2060

## Context

The owner reported a Multica container on the operator's 16 GiB Mac as
leaking memory, from Activity Monitor. Measured there on 2026-12-11, two days
after the container last started:

- The container's virtual machine process had a 799 MB footprint, and its
  peak over the two days was the same. The guest held 2.1 GB, of which
  1.5 GB was free; buffers, page cache and slab made up most of the rest, and
  user processes had 14 MB. The guest has no balloon device, so pages it
  touched once stay with the host. That is bounded by the 2 GiB the container
  was given, and is not a leak.
- The container's host runtime helper (`container-runtime-linux`) had a
  950 MB footprint with 14 MB resident: 952 MB of small malloc regions, of
  which 934 MB had been compressed or swapped out. Memory allocated once and
  never touched again is what a leak looks like.
- In that helper, 100 `container exec … true` added 7.5 MB; 50 execs that
  printed 1 MB each added 3.9 MB and 50 more no-op execs 3.7 MB, so about
  75 KB per exec whatever its output. 100 `container inspect` and 100
  `container list` added nothing. Descriptor counts did not change.
- On another Mac with the same Apple container 1.7.1, a disposable 256 MiB
  container's helper grew from 21.9 MB to 42.1 MB over 300 execs. Its heap
  gained, per exec, one `LinuxProcess`, one HTTP/2 client connection with its
  handler, socket channel, stream tables and HPACK tables, and one entry in
  `RuntimeService`'s process map. Apple's source keeps `processes[id]` and
  `waiters[id]` after the process exits; nothing removes them until the
  container stops and the helper exits. Upstream knows this as
  apple/container#2057; the fix in apple/container#2060 is unmerged.
- ADR 0156 carried a patch for exactly this, and a runtime rebuilt with it
  was installed on 2026-11-10, measured at about 1.1 KB per exec. On
  2026-11-28 the operator's Homebrew formula moved to Apple container 1.7.1
  from the unpatched upstream bottle and replaced it, so the leak returned.
- Nearly every exec is Muster's. Keep-alive runs every 15 seconds and probes
  the guest daemon with an exec each time: 5,760 a day. Wrapper
  reconciliation (ADR 0156) adds two every five minutes, 576 a day. Each
  status read adds three. A configuration without the Multica server and app
  URLs adds one or two more on every pass, to read them from the guest; the
  operator's configuration has them. About 6,300 execs a day at about 75 KB
  is about 470 MB a day, which matches 950 MB after two days. Sampled from the
  host every minute for six minutes, with no exec but Muster's, the helper grew
  from 975.8 MB to 977.9 MB, 0.33 MB a minute or about 4.4 execs, while the
  virtual machine stayed at 799.2 to 799.3 MB and musterd at 78 to 85 MB.

A second virtual machine on the same Mac, a 4 GiB Linux CI container, showed
4.27 GB. Its guest had 2.9 GB free: pages touched by test runs and freed again,
held for the same lack of a balloon. Only stopping a container returns them.

## Decision

1. Keep-alive still reads the container's state every 15 seconds with
   `container list`, which costs the helper nothing, and still starts a
   stopped container at once. Supervision reads only that inventory
   (`Manager::listed`); reading missing URLs from the guest stays with status
   and Settings (`Manager::observed`), which use them.
2. The guest daemon is probed by exec only when the evidence is stale. A probe
   that finds the daemon running is remembered with the container's name and
   its `startedDate` (its incarnation) for five minutes
   (`DAEMON_RECHECK`, held in `Manager.daemon_seen`). Within that time, passes
   in the same incarnation skip the probe. A changed or unknown incarnation, a
   container this pass started, a failed probe, a daemon this pass started and
   any Settings action or installation all probe again on that pass or the
   next. A status read always probes and refreshes or forgets the evidence.
3. Wrapper reconciliation sends both providers' install or remove steps to one
   guest shell, so a recheck costs one exec instead of two. The script stops at
   the first failed step and fails the exec, so a failure is not cached, as
   before.

Muster does not change Apple's runtime. The patch that fixes the cause stays
an operator step under ADR 0156; it still applies to 1.7.1 (below).

## Alternatives

- **Probe the daemon without an exec.** The daemon listens only on the guest's
  loopback, its pid and log files are inside the guest for an adopted
  container, and `container stats` reports only a process count. None says
  whether the Multica daemon is alive.
- **Keep one long-lived exec open and send probes through it.** No per-probe
  cost, but musterd would own a child process, its pipes and its recovery
  after container restarts, for a cost the runtime patch removes anyway.
- **Restart the container on a schedule.** It frees the helper's heap but
  interrupts tasks, and hides the cause (rejected in ADR 0156 too).
- **Probe less often than five minutes.** Each step down saves less: at five
  minutes the probe and the wrappers together make 576 execs a day.
- **Lower the container's memory.** The leak is in the host helper, not in the
  guest.

## Consequences

On an unpatched runtime, steady keep-alive makes about 576 execs a day instead
of about 6,300: roughly 40 MB a day instead of 470 MB. It still grows until
the container stops; only the patched runtime ends that. A status read still
costs three execs.

A Multica daemon that exits while its container keeps running is restarted
within five minutes and 15 seconds, not 15 seconds. A container restart, a
Settings change and a status read still see the daemon at once. A daemon that
someone stopped by hand inside a running container also stays down for up to
five minutes.

The memory the helper already holds is returned only when its container
stops. The virtual machines' footprints stay at what their guests have touched.

Operator follow-ups outside this repository: build `container-runtime-linux`
1.7.1 with the ADR 0156 patch, sign it with the operator's identity and install
it the way the formula publishes the signed runtime, and keep a formula upgrade
from replacing it with an unpatched bottle again. Restart the Multica container
in a quiet moment to release what has accumulated.

## Verification

- Source/tests: `cargo test --locked -p musterd --lib multica`.
  `supervision_probes_a_seen_daemon_again_only_after_a_while_or_a_restart`
  runs 101 passes against a running container and expects 101 `list` calls and
  one exec, a daemon killed inside the same incarnation left alone until the
  recheck time passes, then started and confirmed on the next pass, and a new
  `startedDate` probed at once. Its configuration has no URLs, and no pass
  reads them from the guest. The existing supervision test, whose fixture
  reports no `startedDate`, still restarts a missing daemon on the next pass.
  `wrapper_reconciliation_is_bounded_and_retries_changes_and_failures` now
  counts one exec per reconciliation.
  `one_guest_process_installs_changed_wrappers_and_removes_only_ours` runs the
  guest script with `sh`: it installs a changed wrapper, removes Muster's
  wrapper for an unavailable provider, leaves a program it did not write, and
  fails when an install fails.
  On macOS: 76 passed, 4 ignored.
- Checks: `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py` pass.
  `cargo clippy --locked -p musterd --all-targets -- -D warnings` stops on a
  `clone_on_copy` lint in `muster-agent/src/service/projection.rs`, which this
  change does not touch; without `-D warnings`, none of musterd's warnings
  (all in other files) is in `multica.rs` or `multica/bridge.rs`. rustfmt
  reports no difference in the changed files.
- Diagnosis: the measurements in Context, taken read-only on the operator's
  Mac except for the 250 no-op and 50 output execs, and on a disposable
  container that was removed afterwards. Neither container was stopped,
  restarted or resized, and musterd was not restarted.
- Runtime patch: `git apply --check` of the ADR 0156 patch against the Apple
  container 1.7.1 source archive succeeds; only `Package.swift` applies at an
  offset. It was not built, signed or installed.
- Not performed: a build of the Apple app with this daemon, installation on the
  operator's Mac, and a measurement of the helper's growth under the new
  cadence.
