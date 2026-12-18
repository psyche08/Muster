# ADR 0381: Box large daemon futures so tests do not overflow the stack

- Date: 2026-12-04
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted)
- Domain: repo-process
- Related: [Task-scoped scheduler grant](0097-task-scoped-scheduler-grant-for-locked-use.md), [Multica DSH task sessions](0163-multica-dsh-task-sessions.md)

## Context

Two `musterd` tests overflowed their 2 MiB test-thread stack on every run in
an unoptimized build and aborted the whole test binary with `SIGABRT`:

- `scheduler::tests::a_recorded_op_id_answers_its_record_and_never_runs_again`
  (and, depending on order, `expiry_revocation_and_quota_stop_new_operations`)
  in the library tests;
- `native_creation_names_the_session_and_creates_it_once` in
  `tests/deepseek.rs`.

The crash reports name `scheduler::call_cancellable` and
`native_create::through_deepseek`. Each `async fn` awaited several large
futures inline (`multica_create::start`, `operate`, `reconcile`, `adopt`; and
`owned` → `through_plugin` → `through_deepseek`/`through_orca`). The outer state
machine is as large as its largest arm, and an unoptimized build copies it
through several stack frames while polling.

Because the abort kills the test binary, every other test in it was reported
as not run, and macOS wrote a crash report for each run. Owners saw a stream of
`musterd-<hash>` and `deepseek-<hash>` crash reports whenever a coding session
ran the tests.

## Decision

Box the large arms where they are awaited, as `handler.rs` already does for its
largest requests:

- `scheduler::call_cancellable` awaits `Box::pin(...)` for the Multica create,
  operate, reconcile and adopt arms;
- `native_create::create` and `scheduled` box `owned`; `owned` boxes
  `through_plugin`; `through_plugin` boxes `through_deepseek` and
  `through_orca`.

Behaviour does not change: the same futures run in the same order. Each costs
one heap allocation per request.

## Alternatives

- Raise `RUST_MIN_STACK` for tests. That hides the problem in tests only; a
  debug daemon runs the same paths on 2 MiB Tokio worker threads.
- Run the tests on a larger runtime thread. Same objection.

## Consequences

- The two tests pass, and the library tests that shared their binary run
  again.
- New large `async fn` arms on these paths should be boxed when added.

## Verification

- `cargo test -p musterd --lib scheduler::` (21 passed) and
  `cargo test -p musterd --test deepseek` (5 passed, 1 ignored) both aborted
  with a stack overflow before the change and pass after it.
- `cargo test -p musterd --no-fail-fast`: every target passes except the
  load-sensitive `tests/pair.rs` case tracked separately.
