---
paths: *.go
---
- Errors ignored, overwritten or turned into a success or default value;
  `%v` where callers need `errors.Is` or `errors.As`; a `Close`, `Commit` or
  `Rollback` error that matters and is dropped.
- A typed nil stored in an interface and later compared with nil; writes to a
  nil map; a lock, `sync.Once` or atomic copied after first use; `sync.Once`
  around work that must be retried after a failure.
- Request work on `context.Background()`, a cancel function never called, or
  blocking I/O, waits and retries without cancellation or a deadline.
- Goroutines that can outlive their owner: waiting forever on a channel, no
  shutdown path, a write to a response after the handler returned.
- Unsynchronized shared maps, slices and counters; a mutex held across I/O,
  a channel operation or a callback; atomic and plain access to one field;
  two possible closers of a channel; `WaitGroup.Add` racing with `Wait`.
- Bodies, rows, files, timers and connections not closed on every path;
  `defer` in a long loop; `rows.Err()` not checked.
- A slice or buffer reused after another owner was given it; integer
  conversions that truncate or turn negative input into a huge size.
- Before reporting loop-variable capture or timer leaks, read the `go`
  directive: 1.22 and 1.23 changed both.
- Not a finding: what gofmt, go vet or Staticcheck reports for certain.
