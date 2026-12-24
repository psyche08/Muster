# ADR 0456: Supervise the Multica container through one guest shell

- Date: 2026-12-11
- Status: Superseded by [ADR 0014](../0014-multica.md) on 2026-12-18 (was: Accepted; source tests and the guest shell against a disposable
  container verified on macOS; patched runtime installed and measured on the
  operator's Mac; daemon installation and runtime acceptance pending)
- Domain: multica
- Related: [ADR 0156](0156-container-process-resource-lifecycle.md) (exec
  resources; this ADR moves its 15-second daemon probe into a guest shell),
  [ADR 0126](0126-multica-bridge-follows-the-container-gateway.md),
  [ADR 0078](0078-multica-daemon-detection-without-pid-file.md),
  [Multica architecture](../../architecture/multica.md); upstream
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
2. Supervision talks to the guest through one long-lived shell per container
   start (`multica::guest_shell`, held in `Manager.guest_shell`): one
   `container exec -i … sh -c` whose loop reads a one-line script, an argument
   count and one argument per line, runs the script with `sh -c` inside the
   guest, discards its output and answers `done <status>`. Each request is a
   process in the guest, not an exec, so it costs the host helper nothing. The
   shell is keyed by the container's name and its `startedDate` (its
   incarnation); a new start gets a new shell and the old exec is killed.
   Closing its input ends the shell.
3. Through the shell, keep-alive probes the daemon on every pass, as before
   ADR 0456 reduced it, so a daemon that exits is started again within one pass.
   Wrapper reconciliation (still rechecked at most every five minutes, ADR 0156)
   and the status read's `installed` and daemon checks use it too.
4. A request the shell cannot serve falls back to a one-shot exec: an unknown
   start (the pass that started the container), a value that spans lines, an
   exec that ended, a malformed answer, or no answer within the request's
   timeout. A failed shell is dropped and not reopened for that start for five
   minutes (`DAEMON_RECHECK`). Without a shell, a probe that finds the daemon
   running is remembered for that start for the same five minutes
   (`Manager.daemon_seen`); a failed probe, a daemon this pass started, a
   Settings action or installation, and a status read probe again.
5. Both providers' wrapper steps go to the guest in one request or one exec
   (`RECONCILE_WRAPPERS`). The script stops at the first failed step, so a
   failure is not cached, as before.

Starting the daemon, the guest version in a status read, browsing, task
sessions and Settings actions keep their one-shot execs: they happen when
something changes or someone acts, not on a timer.

Muster does not change Apple's runtime. The patch that fixes the cause stays
an operator step under ADR 0156; it still applies to 1.7.1 (below).

## Alternatives

- **Probe the daemon without an exec.** The daemon listens only on the guest's
  loopback, its pid and log files are inside the guest for an adopted
  container, and `container stats` reports only a process count. None says
  whether the Multica daemon is alive.
- **Only probe less often** (this ADR's first revision): five-minute probes
  and one exec per wrapper recheck still made about 576 execs, roughly 40 MB,
  a day, and delayed restarting a daemon by up to five minutes.
- **Depend on the patched runtime.** It removes the cause on the operator's
  Mac, but an upgrade has already replaced it once, and other Macs running
  Muster use Apple's release.
- **Restart the container on a schedule.** It frees the helper's heap but
  interrupts tasks, and hides the cause (rejected in ADR 0156 too).
- **Lower the container's memory.** The leak is in the host helper, not in the
  guest.

## Consequences

With a healthy shell, steady keep-alive costs one exec per container start
instead of about 6,300 a day, whatever Apple container version is installed.
Apple container 1.7.1 also keeps one pipe descriptor for each `exec -i` it
completes (apple/container#2439); that is one per shell. If the shell keeps
failing, supervision costs at most one exec to reopen it and one probe every
five minutes, plus a wrapper recheck: about 864 execs a day.

A status read costs one exec, for the guest version, instead of three.
Daemon starts, browsing and task sessions still exec, so a busy day still adds
some growth until the patched runtime is installed or the container restarts.

The shell is a child of musterd. When musterd exits, the exec ends and the
guest shell reads end of input and exits; a container stop ends the exec at
once and does not wait for it. The shell runs only scripts musterd writes to
its own pipe, with the same rights as the one-shot execs it replaces; answers
longer than 32 bytes end it.

The memory the helper already holds is returned only when its container
stops. The virtual machines' footprints stay at what their guests have touched.

Outside this repository, the operator's package now publishes an Apple
container release only with a runtime helper that carries the ADR 0156 patch,
or one the operator has recorded as fixed upstream, and builds the patched
helper itself when a release has none. It installed the patched 1.7.1 helper
in its 02:00 maintenance window on 2026-12-12 (Verification). Steady keep-alive
therefore leaks little on that Mac even before this daemon is installed, while
other Macs depend on the guest shell.

## Verification

- Source/tests on macOS: `cargo test --locked -p musterd --lib multica`,
  80 passed and 4 ignored.
  - `one_exec_serves_every_request_of_a_container_start` runs the real shell
    script locally behind a stand-in `container`: 102 requests with passing
    and failing scripts and arguments with spaces and quotes cost one exec, a
    new start opens a second shell, and an unknown start or a multi-line value
    is not sent.
  - `a_broken_shell_is_dropped_and_retried_only_after_the_recheck_time`: a
    killed exec, a script that misses its timeout and a shell that cannot start
    each drop the shell, which is reopened only after five minutes.
  - `supervision_probes_through_one_guest_shell_per_container_start`: 101
    passes make 101 `list` calls, one exec and 101 probes; a daemon that exits
    is started on the next pass; a restart opens a new shell. No pass reads the
    guest's URLs.
  - `without_a_guest_shell_a_seen_daemon_is_probed_at_most_every_five_minutes`
    covers the fallback cadence.
  - `wrappers_are_reconciled_through_the_guest_shell`: three rechecks make one
    exec and three requests carrying both providers' steps.
    `wrapper_reconciliation_is_bounded_and_retries_changes_and_failures` counts
    one fallback exec per reconciliation, and
    `one_guest_process_installs_changed_wrappers_and_removes_only_ours` runs the
    wrapper script with `sh`.
  - The existing supervision test, whose fixture reports no `startedDate`,
    still restarts a missing daemon on the next pass without a shell.
- Real container, on a disposable 256 MiB Apple container 1.7.1 container on
  another Mac, with the shell script copied from the source: 300 requests took
  0.13 s and left the helper at 21.0 MB, where 300 execs had added 20 MB. The
  daemon probe answered 1 without a daemon and 0 with a process named
  `multica`; the wrapper script installed a wrapper with mode 755. Killing the
  host `container exec` ended the guest shell; closing its input ended it with
  status 0; stopping the container ended the exec at once. The container was
  removed.
- Checks: `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py` pass.
  `cargo clippy --locked -p musterd --all-targets -- -D warnings` stops on a
  `clone_on_copy` lint in `muster-agent/src/service/projection.rs`, which this
  change does not touch; without `-D warnings`, none of musterd's warnings
  (all in other files) is under `multica`. rustfmt reports no difference in
  the changed files.
- Diagnosis: the measurements in Context, taken on the operator's Mac with 300
  diagnostic execs and on a disposable container that was removed afterwards.
  Afterwards, with the owner's approval, the Multica container was stopped and
  keep-alive started it again five seconds later: the helper went from
  978.6 MB to 7.5 MB, the virtual machine from 799 MB to 449 MB, and the
  daemon, both mounts and the bridge wrappers came back.
- Runtime patch: the ADR 0156 patch applies to the Apple container 1.7.1
  source archive (`Package.swift` at an offset). With Swift 6.4.2,
  `container-runtime-linux` 1.7.1 builds with it in release on two Macs, and
  its five `ProcessExitRegistryTests` pass on one of them. A first attempt
  inside another git work tree had `git apply` skip every file and still
  succeed, which the build now checks for. In a test of the operator's signer
  with an ad-hoc identity, the build took the bottle helper's place with its
  identifier and entitlements.
- Runtime installation (2026-12-12): the operator's package built the patched
  helper on its own Mac (five tests passed) and staged and signed it with the
  operator's Developer ID the evening before. The nightly maintenance swapped
  it in at 02:36; the Multica container was down for under 15 seconds (the
  formula sync before the cutover finished at 02:36:08, the container started
  again at 02:36:25), and the container, its Multica daemon (0.3.75) and its mounts came back,
  and the running helper carries the Developer ID and the bottle's identifier.
  Ten hours later, under the previous daemon's keep-alive (about 2,500 execs),
  its footprint was 7.4 MB, the same as just after a start. Two runs of 200
  `exec /bin/true` then added 352 KB and 256 KB: about 1.5 KB per exec, where
  the unpatched helper kept about 75 KB, with its open descriptor count
  unchanged at 36.
- Not performed: a build of the Apple app with this daemon, its installation on
  the operator's Mac, and a measurement of the helper there under the new
  daemon.
