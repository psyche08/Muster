# ADR 0526: File protection logs off the decision path

- Date: 2026-12-17
- Status: Superseded by [ADR 0023](../0023-file-protection.md) on 2026-12-18 (was: Accepted; source verified, device check pending)
- Domain: file-protection
- Related: [0378](0378-endpoint-security-file-protection.md), [0525](0525-file-access-policies-with-block-and-allow-lists.md)

## Context

The file protection extension answers Endpoint Security AUTH messages on
one serial handler queue. Each answer holds up the process that touched
the file, and every message behind it waits too. A denial or an audit did
three things on that path before the kernel had its answer:

- `Engine::note` copied the event's path, name and process identity into
  strings and appended an `EventRecord` under the `events` mutex. A
  status request that held the mutex while copying the records held up
  the decision.
- `Judge` wrote `os_log_info` before calling `Respond`.
- Other messages (`gConfig` work such as watching paths or clearing the
  cache, and the process tree client) logged inline as well.

The owner asked that all of the extension's logging run asynchronously.

## Decision

1. **Records** (`muster-fileguard-ffi`).
   - The counters (`denied`, `audited`) still count on the decision path:
     they are atomic increments, and the status must never miss one.
   - Everything else about a denial or an audit becomes a `Note`: the
     decision, operation, pid, time, era and the rule's index, with the
     borrowed bytes copied into one buffer. The rule's id is read later
     from an `Arc` of the compiled rules it was decided under.
   - The note goes to a `fileguard-records` thread through a bounded queue
     (1,024 notes) with `try_send`. That thread formats the
     `EventRecord` and keeps it as before: only under the era it was
     decided in, at most `MAX_EVENTS`.
   - When the queue is full, the note is left out of the records; the
     counters still count it. When the thread cannot start, notes are
     recorded where they are decided, as before.
   - `status` waits for the queue (at most half a second) before it reads
     the records, so a status read after a decision includes it.
2. **System log** (`main.m`).
   - `Log(type, format, …)` writes with `os_log_with_type` from a serial
     queue at utility QoS. Its arguments are captured where it is called.
     Every message of the extension uses it.
   - `Judge` answers the kernel first and logs the denial afterwards.
   - The fault written before the extension exits for an unreadable rules
     store waits for the log queue, so it is not lost.

## Alternatives

- **Log after `Respond` but on the handler queue.** The kernel would have
  its answer, but the next message would still wait for the note and the
  mutex. Handing it to another thread keeps the handler free.
- **An unbounded queue.** A flood of denials, such as a process retrying a
  denied write in a loop, could grow it without limit in a root process.
  Dropping records past a bound is cheaper; the counters stay exact.
- **Rely on `os_log` alone.** It is cheap, but it still formats and copies
  its arguments on the caller's thread. A serial queue moves that work off
  every caller at the cost of one block per message.

## Consequences

- A denial on the decision path costs two atomic increments, one buffer
  and a queue send; formatting and the records mutex are elsewhere.
- Under a flood, the records can miss the newest decisions while the
  queue is full. The counters remain exact.
- System log entries may be written a moment after the decision they
  report. They keep their order, since the queue is serial.

## Verification

- Source and tests: `cargo test -p muster-fileguard-ffi` (22 passed), with
  `deciding_never_waits_for_the_records`. It decides a denial while the
  test holds the records mutex, sees the verdict at once, and then finds
  the record in the status. The era test now hands a stale note to the
  records directly.
- Builds: `clang -c -O2 -fobjc-arc -Wall` on `main.m` with no warnings,
  and a link of `main.m` against the release `libmuster_fileguard_ffi.a`.
- Signing, installation and runtime on a Mac: pending.
