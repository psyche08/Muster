---
paths: *.rs
---
- `unwrap`, `expect`, `panic!`, indexing and slicing on values a caller, file
  or peer controls, in library or service code.
- `Result` values dropped, errors flattened to strings too early, or mapped to
  a misleading default.
- `unsafe`: blocks wider than needed, no safety comment, or an invariant the
  callers can break (validity, alignment, aliasing, lifetime, `Send` and
  `Sync`).
- FFI: null pointers, lengths, string encoding, who frees what and with which
  allocator, and panics that unwind into C.
- A lock guard held across `.await`; blocking I/O, sleeps or heavy CPU work in
  async code; futures that lose data when cancelled halfway through a write or
  in `select!`.
- Spawned tasks whose failure nobody sees; retries without a bound or backoff.
- Atomics with an ordering too weak for the data they publish; `Arc` and `Rc`
  cycles.
- Integer casts with `as` that truncate or change sign; string slicing off a
  UTF-8 boundary.
- Public API changes that break callers: a new enum variant or field without
  `#[non_exhaustive]`, a removed trait implementation, a feature flag that is
  not additive.
- Not a finding: what rustc or clippy reports for certain.
