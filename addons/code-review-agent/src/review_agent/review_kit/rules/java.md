---
paths: *.java
---
- Null: a value from a map, a remote call, a database row or an unboxed
  wrapper used without a check, when the source can really return null.
- Check-then-act on shared state, compound updates that are not atomic,
  broken double-checked locking, and HashMap, ArrayList or SimpleDateFormat
  shared by threads. A singleton bean's fields are shared by all requests.
- Queries or remote calls inside a loop (N+1), and reads of large tables
  without paging.
- `@Transactional` that does nothing: called from the same class, on a
  non-public method, with a checked exception that does not roll back, or
  around a remote call that keeps the connection for long.
- Caught exceptions that are swallowed or returned as success, and causes
  lost when wrapping.
- Streams, connections and locks not released on every path; thread pools and
  queues without a bound; thread-locals (user, trace) lost or leaking in a
  pool.
- `equals` without `hashCode`, `==` on boxed numbers or strings, and
  `BigDecimal` compared with `equals`.
- Not a finding: thread safety of local variables, of immutable objects or
  where no concurrent caller exists.
