# ADR 0424: macOS desk input adapter

- Date: 2026-12-10
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: [DESK_INPUT_SPEC](../../DESK_INPUT_SPEC.md) (the clean-room specification; R.. below
  are its requirement numbers, D.. its device steps, "owner decision N" its Appendix B),
  [ADR 0422](0422-portable-desk-input-model-and-geometry.md) (the model),
  [ADR 0423](0423-desk-input-engine.md) (the engine and its `Shim` trait),
  [ADR 0164](0164-the-daemons-main-thread-serves-the-window-server.md) (the daemon's main
  thread, which the adapter must not use),
  [MODULES](../../MODULES.md)

## Context

ADR 0423 put every input decision of Universal Control in `muster-desk` and
reached the operating system only through the `Shim` trait, tested against a
model. Nothing yet captured or injected a real event: the specification
assigns that to an Objective-C shim with a C ABI (R7, R9, R33) and to one
Rust file, `muster-platform/src/macos/desk_input.rs`, that declares the
shim's functions, wraps them safely, runs the engine thread that drains the
shim's queue and converts records into `muster-desk` types (R7).

The clean-room process (R1–R3): the specification was written by a separate
session from allowed sources only. This slice was written, in two parts,
only from the specification, the owner's decision list, the sources its R2
allows, the Muster code of this worktree (Muster before any open desk slice,
plus `muster-desk` of ADRs 0422 and 0423), Apple's public SDK headers and
documentation, and the USB HID Usage Tables. Part 1 (the shim) records the
same in its commit. Part 2 (the Rust binding) was written from the
specification, part 1's `DeskInput.h` and `DeskInput.m`, `muster-desk` and
this worktree's `muster-platform`; it opened no Flowbar file. Neither part's
authors opened Flowbar's `Sources/FlowbarInput/`, `LICENSES/`,
`DeskArranger.swift` or its tests, or `DisplayController*`; any Deskflow,
Synergy, Barrier or Input Leap source; nor the coordinating session's
analysis notes, quarantined material or architecture drafts. The review
fixes recorded below were written from the same sources under the same
rules.

## Decision

### The shim (part 1)

`src/native/apple/MusterMacShim/Sources/Input/DeskInput.h` and `DeskInput.m`
implement sections 2.3 and 4 of the specification: the C ABI with
`muster_input_` symbols and `mi_status` codes (R33–R35), the handle and its
threads (T1 runs the session tap and its run loop, T2 is the watchdog queue,
R36–R41), the tap and its pass-or-suppress decision table (R42–R49), the
single-producer ring with the motion reserve and sticky notices (R50–R55),
marker-tagged injection with held bookkeeping and `release_all` (R56–R66),
cursor association and visibility (R67–R71), the read-only queries
(R72–R79), and the heartbeat watchdog, restore latch and escape chord
(R80–R90). `Tests/DeskInputTests.m` checks R140 items 1–16 against fake OS
calls behind `MUSTER_INPUT_TEST_SEAM`, which Rust never declares.

Three rules the first version got wrong, fixed after review:

- **Every gap is reconcilable (R49, R143).** An event that passed locally
  but found no slot consumes its sequence number and is counted in
  `dropped_pass`. That now includes the event whose overflow ends
  suppression (R49 F12): it is passed, so it is a Pass-mode drop like any
  other. Notices carry `seq` 0. A ring gap is therefore never larger than
  `dropped_pass`, and the engine's `Liveness` check, which fails the adapter
  only on a larger gap, treats an overflow as the resumable interruption R87
  asks for.
- **No lost wakeup (R51, R55).** T1 decides "empty to non-empty" by the
  tail as it is after publishing the head, with a sequentially consistent
  fence between the two; `muster_input_drain` stores its tail, fences, and
  takes again while the head moved. Either the drain sees the new head or T1
  sees the drain's tail and wakes the engine, so an engine that drained less
  than a batch may sleep on the notify. A stress test of 200,000 records
  between two threads checks that no record waits for the timeout; against
  the first version it fails.
- **One console reading (R74).** `Sources/LockedUse/ConsoleSession.h` is a
  header-only parser of the `CGSessionCopyCurrentDictionary` dictionary
  that both `muster_console_sample` (Locked Use, `Console.m`) and the input
  shim call, so the two never disagree. It fails closed: a NULL dictionary
  or a present key of the wrong type reads as not on console and locked.
  Flags are CFBoolean or CFNumber; the user id falls back to the literal
  key name only when the SDK key is absent, as `Console.m` did; the
  screen-lock key reads unlocked when absent. For `Console.m` this is one
  change in behavior: a flag of another type (a string, say) no longer
  reads through `boolValue` but fails closed.

### Build

`muster-platform/build.rs` compiles `Input/DeskInput.m` into `desk_input.o`
with the same `clang -mmacosx-version-min=14.0 -fobjc-arc -O2` invocation as
the other shim objects, archives it into `libmuster_console.a`, and links
Carbon in addition to the frameworks already linked (R7). It reruns when
`Input/DeskInput.h` or `LockedUse/ConsoleSession.h` changes as well as the
`.m` files, so a header-only change to the ABI cannot leave a stale object
linked against new Rust mirrors.

### The binding (`muster-platform::macos::desk_input`, part 2)

- **Mirrors and checks.** `MiConfig`, `MiChord`, `MiEvent`, `MiDisplay`,
  `MiConsole`, `MiPermissions` and `MiStatusReport` are `repr(C)` copies of
  the header's structs. Const assertions repeat the header's sizes and
  offsets (R34); the `ffi_layout` test (R139 item 25) has clang compile
  `_Static_assert`s that Rust generates for every struct's size and
  alignment, every field's offset and size, and every constant (statuses,
  record kinds, origins, dispositions, notices, tap, mode, repair, access
  and request values, `MI_ABI_VERSION`, `MI_MAX_DISPLAYS`) against
  `DeskInput.h`. C `bool` fields and `bool *` out parameters are read as
  bytes, so no value from the shim can be an invalid Rust `bool` (R11).
- **ABI version.** `check_abi` reads `muster_input_abi_version` once per
  process and refuses to create a handle unless it equals
  `muster_desk::shim::ABI_VERSION` (R34).
- **Records.** The header numbers record kinds, origins and dispositions
  from 1; `muster-desk` numbers them from 0. `record_from_c` translates, and
  maps any value outside the header's enums to one `RecordValidator`
  refuses, so the source engine counts the record and never uses it (R11).
  A record of unknown kind leaves its sequence number unused and so counts
  as a ring gap, which the liveness check judges (R143). `RESTORED` carries
  the restore id in `mode_gen` and its low 32 bits in `notice_arg`, which the
  engine acknowledges (R85); a notice whose copies differ is refused, so the
  latch stays set and local input keeps passing.
- **The wrapper.** `DeskInput` owns one handle and implements `Shim` with one
  shim call per method. It validates the `ShimConfig` first (section 4.2).
  It is neither `Send` nor `Sync` (R37 asks only `!Sync`), so the engine
  thread creates it and it never leaves that thread. Dropping it calls
  `muster_input_destroy` (R41, R144); if destroy fails with `MI_E_THREAD` the
  tap thread may still call notify, so the notify context is leaked rather
  than freed. Out-of-contract outputs (a drain or display count beyond the
  buffer, an unknown `mi_access`) become `ShimError::Internal`, an adapter
  failure (R143). A double-click interval outside 100–5000 ms becomes 500 ms
  (R77); a non-finite cursor location or idle time becomes `MI_E_CG`; a
  display UUID that is not a terminated printable ASCII string becomes
  empty, so that display never becomes a panel (R72); an absent location is
  passed as NaN (R62, R65).
- **Adapter failures from any call (R143).** Every status the wrapper
  converts, and every out-of-contract answer, passes through `latch_fault`,
  which keeps the first `MI_E_INTERNAL`, `MI_E_THREAD` or unknown status as
  an `AdapterFailure`. `EngineShim::fault` exposes it, and the engine checks
  it after every turn and every job. A failure in a call whose error the
  source or target engine only counts (a post, a mode change, a cursor
  call) therefore still ends the adapter.
- **Notify.** The callback adds to an atomic counter and calls
  `Thread::unpark` on the engine thread: no lock, allocation, panic or shim
  call (R55).
- **The engine thread.** `EngineThread::spawn` starts a thread named
  `muster-desk-input` at the user-interactive QoS class, never the daemon's
  main thread (R6, R40). On that thread it creates the handle with the
  notify callback, reads the displays (reporting the first panels, R72) and
  polls Secure Input before anything can arm the new source engine (R133),
  then reports that it started. Its loop runs a pass over the job queue
  first, so an inhibit is not delayed by a busy ring (R94), then one
  `Engine::turn`, then parks until notify, a job or 100 ms pass. The job
  queue holds at most 256 jobs (`JOB_CAPACITY`, spec section 5.6);
  `EngineThread::run` and `call` never block and answer `CallError::Full`
  when it is full (Locked Use then fails closed, R94). A pass runs at most
  16 jobs (`JOBS_PER_PASS`) and no further job once a heartbeat is due, and
  the loop does not park after a pass that stopped early, so jobs cannot
  hold off the drain and its heartbeat (R83). A stop is a flag and an unpark,
  not a job: it is never refused and never waits behind other jobs.
  1. `muster_desk::policy::pump` drains in batches of 64 and heartbeats after
     every batch (R51, R83); `MI_E_INTERNAL`, `MI_E_THREAD` or an unknown
     status ends the adapter (R143).
  2. The cadence: Secure Input every 200 ms and displays every second while
     the desk is active (R73, R133); status every second, reported for
     diagnostics (R82) and checked by `Liveness` for a stalled `t1_tick`
     while a tap runs (R81) and for ring gaps beyond what the shim counts
     in `dropped_pass` (R49, R143). (Since ADR 0451 musterd keeps the
     engine thread active for its whole run, paused or not, so a display
     change on a Mac whose sharing is off still reaches its peers within
     the 1 s poll. The engine code is unchanged.)
  3. Source keepalives, target timers and reconciliation with arbitration.
  4. Delivery, in order: an escape is forwarded, and `TAP_THREAD_EXITED`
     also ends the adapter (R143); every other output goes to the desk
     layer as `EngineEvent::Output`. A `DISPLAYS_CHANGED` re-reads the
     displays after the rest of that delivery.

  A display read (the notice, or the 1 s poll while active) that finds a
  changed usable set pauses this Mac's part of the desk on the engine
  thread before anything else runs (R73): the source engine is disarmed
  with `ReleaseTrigger::DisplaysChanged`, which releases its stream on the
  target and returns a sending cursor home, and the target engine releases
  every stream that injects here. Those releases are delivered, then
  `EngineEvent::Panels` reports the new set; the desk layer pauses the
  desk preserving intent (`Sharing::displays_changed`) and re-arms with a
  layout for it. The first read finds nothing armed and no stream open.

  On a stop or an adapter failure the thread disarms the source engine with
  `ReleaseTrigger::AdapterStopped` (R96), destroys the handle (R41) and
  reports `EngineEvent::Stopped` with the failure and destroy's answer.
  Dropping `EngineThread` stops and joins it, so an orderly `musterd` exit
  that drops it restores local input first (R144). `EngineThread::call` runs
  a job and waits with a timeout, which the Locked Use handshake needs (R94).
- **Readiness helper.** `Engine::prepare` reads the permissions `musterd`
  holds (R102) and, when the Mac may send, starts the filtering session tap
  with `capture_mask` for the running macOS (R43); the capabilities come
  from the measured mask (R44, R103, R104). A permissions read that answers
  with an adapter failure fails readiness (R143). R42 lets `tap_start`
  block for up to 2 s, longer than the 1 s watchdog of R83, so the engine
  heartbeats right before it; a start that still takes more than 1 s raises
  `WATCHDOG_EXPIRED`, which restores local input and reaches the desk as an
  escape.
- **Clock.** The engine clock is `CLOCK_UPTIME_RAW`, the clock of every
  record's `t_capture_ns` (R13).

### Left to the desk layer

This slice does not start the adapter in `musterd`. The desk layer that does
owns: when to spawn `EngineThread` and where its events go; the 5 s
readiness deadline and its report (R143); the tap retry rule (R87); the
crash journal file (R144); the Locked Use inhibit (R94); arming, sharing,
and re-arming after `Panels`; and the permission panel (R102–R105). It adds
no display text.

Inbound stream events must not travel one job per event: the job queue is
bounded by count and refuses when full, while R32 requires that a release
always fits. The desk layer keeps R32's buffer, one
`muster_desk::rate::InboundQueue` per stream (256 events, motion merged or
dropped first, a release always admitted), and moves a stream's events to
the engine thread with one job when that buffer goes from empty to
non-empty; the job hands them to `TargetEngine::deliver` and `process`.

## Alternatives

- **A pipe instead of `unpark` for notify.** R55 allows both; the engine
  thread is a Rust thread that already parks, so `unpark` needs no file
  descriptors.
- **`wait` without notify.** The engine thread would block inside the shim
  and could not wake for jobs, so a stop or inhibit would wait for input or
  the timeout.
- **A `Send` wrapper created elsewhere and moved.** Creating the handle on
  the thread that uses it is simpler and lets the compiler enforce R37.
- **Renumbering `muster-desk`'s kinds, origins and dispositions to the
  header's.** That would change ADR 0423's crate and tests; the translation
  is local to this file and `ffi_layout` checks both numberings.
- **Generated bindings.** A generator would add a build dependency;
  `ffi_layout` gives the same guarantee for hand-written mirrors.
- **Reconciling gaps against `dropped_pass + overflow_escapes`.** That
  would change `Liveness` in ADR 0423's crate and make the overflow escape
  counter carry a second meaning. The overflow event is a Pass-mode drop by
  definition, so the shim counts it where every other one is counted.
- **Not consuming a sequence number on overflow.** The event was decided and
  passed; leaving no gap would hide that it never reached the engine, which
  the gap and `dropped_pass` together make visible (R82).
- **A separate control channel.** Two queues would need their own ordering
  rule; one bounded queue plus a stop flag keeps job order and still lets
  a stop through when the queue is full.

## Consequences

- The engine of ADR 0423 can run against the real shim, and all unsafe
  input FFI lives in one file.
- The event sink runs on the engine thread. A slow sink delays the
  heartbeat; past 1 s the shim's watchdog restores local input, which is
  safe but interrupts the desk.
- A restore id above 2^32 is never acknowledged, so the latch stays set and
  the Mac stays in Pass until the adapter restarts. That needs more than
  four billion restores in one handle's life.
- A shim record of unknown kind is treated as a lost record and can end the
  adapter (R143); it cannot reach the engine as input.
- A display change pauses this Mac's part of the desk on the engine thread.
  Two windows remain: records later in the same drained batch than a
  `DISPLAYS_CHANGED` notice (at most 63) are still routed with the old
  geometry, because `muster_desk::policy::pump` handles a whole batch before
  the binding sees the notice's output; and a change the notice misses is
  found by the 1 s poll (R73).
- A job queue that stays full refuses further jobs; a Locked Use inhibit
  then fails closed (R94), and the desk layer keeps inbound events in its
  own bounded buffer.
- `tap_start` that takes longer than 1 s trips the watchdog (above).
- Manual prerequisites for device acceptance: the Accessibility, Input
  Monitoring and Post Event grants on the Muster bundle (R102).

## Verification

### Source and narrow checks — 2026-12-10 (build Mac, serial under the build lock)

These are the results after the review fixes; they replace the first
round's.

- `cargo clean -p` for `muster-platform` and the workspace crates it
  depends on (`muster-agent`, `muster-core`, `muster-desk`, `muster-paths`,
  `muster-proto`, `muster-store`), then `cargo check -p muster-platform
  --tests`: clean. Cleaning only `muster-platform` was not enough: the
  shared target directory held another worktree's `muster-proto` build
  script, which failed on a `proto/desk.proto` this worktree does not have.
- `cargo clippy -p muster-platform --tests -- -D warnings` still stops in
  `muster-agent` before reaching `muster-platform`: `clone_on_copy` at
  `crates/muster-agent/src/service/projection.rs:240`, a file this slice
  does not touch. `cargo clippy -p muster-platform --no-deps --tests -- -D
  warnings`: clean.
- `rustfmt --edition 2024 --check` on `desk_input.rs` and `build.rs`: clean.
- `cargo test -p muster-platform --lib desk_input`: 21 passed, 65 filtered
  out, in nine runs in a row after the test fix below; the two real-shim
  tests ran rather than skipped. Besides the 16 tests
  of the first round:
  `a_display_change_pauses_before_the_panels_are_reported` (R73, R96: with
  Mac-A sending to Mac-B and Mac-B's stream open on Mac-A, a changed panel
  set yields Mac-B's `ReleaseAll` before `Panels`, a disarmed source, the
  tap back in Pass, one `DisplaysChanged` release on the target, and no
  routed input afterwards); `faults_in_calls_the_engines_only_count_stop_the_adapter`
  (R143: `MI_E_INTERNAL`, `MI_E_THREAD` and an unknown status from
  `set_mode`, in a job and in a turn, stop the adapter; `MI_E_LOCKED` does
  not); `prepare_fails_on_an_adapter_failure`;
  `prepare_heartbeats_before_starting_the_tap` (R42, R83);
  `job_passes_are_bounded` (R83). Changed:
  `record_gaps_the_shim_cannot_explain_stop_the_adapter` now uses the
  shim's numbering, converted with `record_from_c`: event records 1 and 3
  around an `OVERFLOW` notice with `seq` 0, idle with `dropped_pass` 1 and
  `RecordGap` with 0; `engine_thread_runs_jobs_and_destroys_the_handle`
  samples the real shim's status every 100 ms for 1.3 s, longer than its
  1 s watchdog, and requires no watchdog trip and every heartbeat younger
  than 500 ms, then fills the job queue behind a held job and requires
  exactly 256 accepted jobs and `CallError::Full` for the next;
  `real_shim_delivers_a_watchdog_notice` waits for the notify count, which
  the watchdog thread raises just after the notice becomes visible (it
  failed once in three runs before; this race was in the test, not the
  shim).
- The new engine tests fail without their fixes: with the local pause in
  `read_displays` and the fault collection disabled,
  `a_display_change_pauses_before_the_panels_are_reported` and
  `faults_in_calls_the_engines_only_count_stop_the_adapter` fail.
- `xcrun clang -fsyntax-only -mmacosx-version-min=14.0 -fobjc-arc` on
  `DeskInput.m` (with and without `-DMUSTER_INPUT_TEST_SEAM`),
  `DeskInputTests.m` (with it) and `LockedUse/Console.m`: clean. The
  `cargo check` above also compiled every shim object through build.rs.
- The standalone shim test: the command without `-DMUSTER_INPUT_TEST_SEAM`
  does not compile, by design (`DeskInputTests.m` stops with its `#error`).
  The command in the test file's header, which passes the flag for both
  files:

  ```sh
  mkdir -p "$CARGO_TARGET_DIR/shim-tests" && xcrun clang -mmacosx-version-min=14.0 -fobjc-arc \
    -DMUSTER_INPUT_TEST_SEAM \
    src/native/apple/MusterMacShim/Tests/DeskInputTests.m \
    src/native/apple/MusterMacShim/Sources/Input/DeskInput.m \
    -framework AppKit -framework ApplicationServices -framework IOKit -framework Carbon \
    -framework CoreGraphics -o "$CARGO_TARGET_DIR/shim-tests/desk-input" \
    && "$CARGO_TARGET_DIR/shim-tests/desk-input"
  ```

  "desk input shim: all tests passed", exit 0 (about 500,000 checks; the
  count varies with the stress tests). New or changed: the overflow test
  requires `dropped_pass` 1 after the overflow that ends suppression and a
  later record's gap equal to `dropped_pass`; "no lost wakeup" runs 200,000
  records between a producer and a consumer that sleeps on the notify
  whenever a drain returns less than a batch (40,000 to 67,000 sleeps per
  run, none missed); the console test covers the shared parser's
  fallback key. Built against the first version's `DeskInput.m`, the
  wakeup test fails in three runs out of three.
- With the files staged: `scripts/check-adr.sh origin/main` (decision
  records present), `python3 scripts/check-public-content.py` (0 findings),
  `python3 scripts/check-i18n.py` (entries follow ADR 0412; this slice adds
  no display text) and `(cd src/muster && python3 scripts/check-layers.py)`
  (28 crates follow the layer map).

Builds, signing and installation: none in this slice.

### Coordinator checks still to run

- `cargo check --workspace --tests`, `cargo clippy --workspace --tests` and
  `cargo test --workspace` on macOS and in the Linux container, where
  `desk_input` is not compiled; the `muster-agent` clippy finding above.
- `cargo fmt --all --check`.
- An app build that links `libmuster_console.a` with Carbon
  (`scripts/build-ffi.sh`, `xcodebuild`), which also compiles `Console.m`
  with the shared `ConsoleSession.h`.
- The combined branch: the ADR index row and the `MODULES.md` lines for
  `muster-platform::macos::desk_input` (the layer-4 row of
  `muster-platform` lists its macOS adapters; desk input is not among
  them yet).
- `muster_desk::policy::pump` could end a batch at a `DISPLAYS_CHANGED`
  notice, which would close the in-batch window under Consequences; that
  is a change to ADR 0423's crate, outside this slice.

### Device acceptance

Nothing here ran on a device with a tap, injection or grants. D1–D25 run in
later slices on Mac-A, Mac-B and Mac-C with an installed signed build; those
that exercise this binding directly are D1 (typed permissions, measured
`effective_mask`, `restart_required`), D5 (the watchdog restores within
1.1 s when the engine stalls), D6 (a tap start or a disabled tap and the
watchdog), D7 (Locked Use reads the session through the shared parser),
D14 (`DISPLAYS_CHANGED` and the 1 s poll, now with the local pause before
the new panels are reported), D16 (a frozen daemon), D18 (callback latency,
end-to-end latency without wakeup stalls, and `CLOCK_UPTIME_RAW`
timestamps) and D22 (the orderly destroy path after `launchctl kickstart
-k`).
