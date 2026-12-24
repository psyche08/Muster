# ADR 0494: Return a durable rejection when desktop send preparation fails

- Date: 2026-12-14
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted)
- Domain: desktop-send
- Related: [0046](0046-send-recovery-and-quiet-admission.md), [0062](0062-scoped-composers-and-send-preparation-outcomes.md), [0068](0068-send-retry-and-ignore.md), [0476](0476-desktop-writer.md), [0491](0491-persistent-desktop-ipc.md)

## Context

A desktop thread had no shared app-server endpoint. Native preparation
found no usable window. Its unavailable error escaped before the send
ledger began. The viewer correctly treats a lost RPC result as uncertain,
but had no ledger row to reconcile for this definite refusal.

On the same desktop version, two hosts omitted the secret storage setting
and a third included it. All three launched the Code host with the analytics
flag, Statsig gates and both MCP working-directory switches. The existing
launcher would pass the first two desktop commands through unchanged.

## Decision

Keep ownership checks and provider serialization. Open the existing
body-bound send ledger before quiet-input and native window preparation.
Only a fresh operation can prepare and submit. The host returns a rejected
operation with the original reason on preparation failure. Preserve
uncertainty after a possible submission. Log IPC discovery outcomes without
prompts or paths. Keep the desktop launcher opt-in.
Extend the macOS recognition rule of ADR 0491 to accept the observed
combination without the optional storage argument. Keep explicit listeners,
startup probes and other invocations on the original pass-through path.
Windows command selection and signed peer checks stay unchanged.

## Alternatives

Classifying every unavailable response as a rejection could invite duplicate
writes after a lost response. A later identical prompt could belong to a
different operation. Starting a second runtime cannot identify a loaded owner.

## Consequences

A read-only query can recover the exact rejection. The viewer keeps the
draft and displays the host error. Historical requests with no receipt
remain unknown. Older hosts require an update.

## Verification

Exercise a missing window, duplicated and mismatched requests, ambiguous
submission, viewer draft retention and IPC discovery. Record console, paired
device and release verification separately.

### Local evidence

The daemon suite passed 350 tests with nine ignored, including rejection
recovery by original body and the Locked Use tests before and after a
possible press. The viewer recovery suite passed 13 tests, the desktop
writer suite five and the launcher suite six. Both startup variants
initialized a real signed bundled CLI in disposable homes, observed a
private socket with mode 0600 and returned an empty loaded-thread list.
The existing release on two paired hosts returned unknown for a read-only
query with no ledger entry. No prompts were replayed. Persistent activation,
a signed update, a live desktop write from that update and phone acceptance
remain unverified.
