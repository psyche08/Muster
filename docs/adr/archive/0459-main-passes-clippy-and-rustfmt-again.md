# ADR 0459: Main passes clippy and rustfmt again

- Date: 2026-12-11
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted; macOS lint and source tests verified, Linux and Windows lint pending)
- Domain: repo-process
- Related: [ADR 0013](0013-ci-must-be-askable.md), [ADR 0458](0458-desktop-update-errors-in-app-log.md)

## Context

GitHub Actions is disabled for this repository, so a pull request reports no
checks and nothing stops a lint failure from reaching main. While ADR 0458 was
being verified, main at 76efcdc5 failed both
`cargo fmt --all -- --check` and
`cargo clippy --workspace --all-targets -- -D warnings` with Rust 1.98.0.
Clippy stops at the first crate that fails, so the full list only appeared
after each layer was fixed. Most findings were in code merged since late
November; `cloned_ref_to_slice_refs` and the stricter `incompatible_msrv`
check come from recent clippy releases.

| Place | Finding | Change |
|---|---|---|
| `musterd/examples/local-dev.rs` | rustfmt | Formatted |
| `muster-agent/src/service/projection.rs` | `clone_on_copy` on `Option<TurnProgress>` | Copy it |
| `muster-net/tests/remote_desktop_transport.rs` | `incompatible_msrv`: `is_multiple_of` needs Rust 1.87, the workspace supports 1.85 | `% 2 == 0` |
| `muster-app-core/src/desktop_startup.rs` (test) | `async_yields_async`: the task returned the listener's `JoinHandle` | Drop the handle inside the task; the accept loop keeps running |
| `musterd/src/build_info.rs` | `needless_borrows_for_generic_args` | Pass the key by value |
| `musterd/src/desktop_session/host.rs` | `too_many_arguments` (8/7) on `start` | `#[allow]`, as on the crate's other platform entry points |
| `musterd/src/service_access.rs` (test) | `field_reassign_with_default` | Struct literal |
| `musterd/src/desktop_tasks.rs` (test) | `async_yields_async`: the scope returns a blocking task's handle | `#[allow]` on that statement; yielding the handle is the test's point |
| `musterd/tests/access.rs` | `cloned_ref_to_slice_refs` | `std::slice::from_ref` |

## Decision

- Fix each finding in code where that keeps the meaning. Use a local
  `#[allow]` with a comment only where the lint's premise does not hold:
  - a test that yields a task handle on purpose;
  - a function whose platform-dependent parameter would only move into
    `cfg` fields of an options struct.
- Behaviour does not change. Two of the edits are outside tests: the borrow in
  `build_info.rs` and the copy in `projection.rs`. Both produce the same
  values.
- The workspace MSRV stays 1.85.

## Alternatives

Raising `rust-version` to 1.87 would have allowed `is_multiple_of`. That
choice belongs with a deliberate toolchain change, not with a lint fix.
Turning `too_many_arguments` into an options struct for `host::start` would
touch both console worker call sites and add a struct with `cfg` fields,
which brings no benefit here.

## Consequences

Clippy with warnings denied and rustfmt are a usable gate on macOS again. The
cause stays in place: without Actions, only a local run catches the next
regression, and "no checks reported" on a pull request is not a pass
(ADR 0013).

## Verification

- `cargo fmt --all -- --check`: clean.
- `cargo clippy --workspace --all-targets -- -D warnings` on macOS with Rust
  1.98.0: clean.
- Tests, all on macOS, all passing:
  - `cargo test -p muster-agent --lib`: 880 passed, 4 ignored.
  - `cargo test -p muster-app-core --lib`: 326 passed, 1 ignored.
  - `cargo test -p musterd --lib`: 336 passed, 7 ignored.
  - `cargo test -p musterd --test access`: 6 passed, 1 ignored.
  - `cargo test -p muster-net --test remote_desktop_transport`: 4 passed, 1 ignored.
- Not run: clippy for Linux and Windows. Code under `cfg(target_os = "linux")`
  or `cfg(windows)` was not linted here.
