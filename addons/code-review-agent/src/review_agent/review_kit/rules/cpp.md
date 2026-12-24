---
paths: *.c, *.cc, *.cpp, *.cxx, *.h, *.hh, *.hpp, *.inl
---
- Lifetime: references, `string_view`, `span`, iterators and `c_str()` that
  outlive their owner; iterators used after the container changed; lambdas
  that capture `this` or locals by reference and run later.
- Ownership: raw `new` and `delete` with an early return or exception between
  them, double release, `shared_ptr` cycles, missing virtual destructors.
- Bounds and integers: lengths from outside used unchecked, signed and
  unsigned mixed in comparisons, size arithmetic that overflows.
- Handles, sockets and locks released by hand where an error path skips it;
  prefer RAII.
- Threads: data races, locks taken in different orders, callbacks run under a
  lock, a condition variable waited on without a predicate, objects destroyed
  while a thread still uses them.
- System calls whose result is ignored or whose error code is overwritten
  before it is read; `catch (...)` that hides a failure.
- On Windows: handle leaks, `INVALID_HANDLE_VALUE` against `NULL`, UTF-8 and
  UTF-16 conversions, and buffer sizes in characters against bytes.
- Not a finding: style such as `auto`, algorithms over loops, or `const`.
