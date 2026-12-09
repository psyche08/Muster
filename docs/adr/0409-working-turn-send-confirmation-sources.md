# ADR 0409: Confirm working-turn sends from Codex's composer encoding and live queue store

- Date: 2026-12-09
- Status: Accepted; source tests verified, live desktop acceptance pending
- Renumbered from 0396 (taken on main before this change landed)
- Related: [0061](0061-send-receipt-format-and-manual-resolution.md), [0063](0063-queue-receipts-use-provider-text-matching.md), [0068](0068-send-retry-and-ignore.md), [0094](0094-local-plugin-contract-and-receipt-recovery.md), [0158](0158-queued-message-actions-and-codex-paginated-runtime.md), [0191](0191-native-multica-receipts.md), [0292](0292-working-composer-queue-receipt.md), [0293](0293-multiline-prompt-display-and-paginated-receipts.md)

## Context

A prompt sent to a native desktop session while its turn runs often stays
unconfirmed. Muster then refuses later sends until evidence arrives or the
person releases the write.

The daemon log on the development Mac covers November and December 2026. Every
send that stayed pending past the receipt budget was a Codex send; Claude sends
confirmed from their records. The provider files were examined by record type,
timestamp and escape shape only; no prompt text was copied.

- **Steer without a usable composer observation.** Codex offers Steer as the
  submit of a working composer. In five logged sends Steer was the only submit,
  and the ADR 0292 return to Stop confirmed each one. In two sends the composer
  also kept a disabled Send beside the enabled Steer. The pre-press control then
  classified as ambiguous, so the composer observation never started. One of
  these confirmed from its record; the other stayed pending.
- **Records the comparison did not recognize.** That pending steer was recorded
  as a user message in the running turn about one second after the press. The
  composer had stored its backticks escaped (`` \` ``). An idle multi-line send
  on another day was likewise recorded about one second later with a list marker
  escaped (`\-`) after a blank line. Both were delivered; neither matched. The
  existing normalization reverses URL wrapping, hard breaks and, for multi-line
  prompts only, re-encodes a subset of escapes.
- **A queue Muster no longer reads.** Codex now keeps its desktop global state,
  including `queued-follow-ups`, in the `settings` table of
  `.codex-global-state.sqlite`, behind its own state gate. It stops writing
  `.codex-global-state.json`, which it restores only if the gate is turned off.
  On the development Mac the JSON file last changed on 2026-11-25 and the
  app-server `queue_1.sqlite` on 2026-11-26. A prompt queued rather than steered
  during a turn therefore had no readable queue evidence; only the user record
  written after the turn ended could confirm it.

The composer's text is serialized by a Markdown serializer: a line break becomes
a backslash before LF, ASCII punctuation that could start a construct is
backslash-escaped, a literal backslash before punctuation is itself escaped, and
a space or tab Markdown would drop becomes a numeric character reference.

Claude still writes a `queue-operation` `enqueue` record with the full prompt as
soon as it accepts a prompt during a turn. Two weeks of local transcripts hold
2,356 such human enqueue records, and Muster already confirms from them.

## Decision

All rules live in Shared Rust; the macOS adapter only reports the controls and
editor value it reads.

1. **Composer controls.** A submit that reports itself disabled cannot act and
   does not count beside a live control. The composer shows Submit when exactly
   one remaining submit is enabled and there is no Stop. It shows Stop when no
   submit remains and exactly one enabled Stop exists. An unknown enabled state,
   two live submits, or a live submit beside Stop stays ambiguous. ADR 0292's
   chain is otherwise unchanged: Stop before drafting, the exact draft and one
   unique submit before the single press, and a return to Stop with an empty
   editor in the same view, process, input generation and operation.
2. **Codex record text.** In addition to the existing raw, URL-unwrapped and
   hard-break comparisons, compare the submitted prompt with the observed text
   after undoing exactly the composer's encodings in one left-to-right pass:
   backslash before LF or ASCII punctuation, and numeric character references
   of at most six digits for a valid, non-NUL scalar. A backslash before any
   other character, an escaped `\&`, and malformed references stay literal.
   This normalizes the observed side only. It applies wherever Codex text is
   matched: transcript receipts, queue admission and the display-only
   queued-row accounting. Claude and other providers keep exact comparison.
3. **Codex local queue store.** Read `queued-follow-ups` from the global-state
   store that Codex wrote last. Compare the JSON file's modification time with
   the database's, counting its write-ahead log. In the database, read only the
   `global` scope row, read-only and without caching. A live store that cannot
   be read is an error, never an empty queue. ADR 0063's baseline, identity,
   migration and single-new-match rules are unchanged.

### Evidence sources considered

| Source | Bound to this operation? | Outcome |
| --- | --- | --- |
| Codex rollout user record (a steer is recorded in the running turn; a queued prompt after it ends) | Session rollout tail positioned before the press; exact text | Kept; decoding added |
| Claude `queue-operation` enqueue and `queued_command` attachment | Session transcript tail; exact text | Kept unchanged |
| Codex local `queued-follow-ups` | Pre-press identity baseline; one new matching item | Kept; follows the live store |
| Codex app-server `queue_1.sqlite` | Same | Kept unchanged |
| Working composer returning to Stop (ADR 0292) | Same view, process, input generation and operation | Kept; disabled duplicates ignored |
| Queued-message rows in the AX tree | Clipped, rendered previews without durable identity | Rejected (ADR 0063 forbids preview confirmation) |
| Rendered user message in the AX transcript | Lossy Markdown rendering; an earlier identical bubble cannot be excluded | Rejected |
| File-system change notifications on these files | Carry no content | Not evidence; reads already poll every 100 ms |
| Codex app-server JSON-RPC events (`turn/steer`, item events) | Owned by the desktop app's private connection | Not observable without injecting into the app |
| Codex `logs_2.sqlite`, the `prompt-history` setting, `~/.claude/history.jsonl` | Not session-bound, or diagnostic formats that hold prompt text | Rejected |

## Alternatives

Re-encoding the submitted prompt, as the multi-line Multica check does, would
require reproducing the serializer's context rules (line starts, intraword
underscores, references). Decoding is exact because the serializer also escapes
literal backslashes before punctuation. Removing every backslash or comparing
loosely would equate different prompts. Reading both global-state stores and
merging them would let a stale file resurrect phantom queued rows. Pressing
again, or treating any Stop or any new record as acceptance, could double-send
or confirm from stale state.

## Consequences

A Codex prompt steered into a running turn confirms from the composer's return
to Stop or from its same-turn record within the existing receipt budget. A
queued Codex prompt confirms from the live queue store while the turn still
runs. Formatted idle and multi-line Codex prompts no longer stay pending. Evidence
that arrives after the budget still settles the latch, as before.

A record that matches only after decoding is still a new, complete user record
appended to this session's own rollout after the press. The remaining risk is
another writer submitting the same prompt to the same thread with literal
Markdown escapes in the same window: the same boundary ADR 0061 accepted for
URL wrapping.

Other readers of `.codex-global-state.json`, such as local projects, sidebar
sections, pinned threads and native creation, still read the stale file. That
is a separate change. The Windows Codex adapter is unchanged.

## Verification

Source tests cover both providers and the negative cases:

- Composer controls: a disabled Send beside Steer or beside Stop, in both
  orders and on a Codex AX fixture; unknown, two live, missing and conflicting
  controls stay ambiguous. For Codex and Claude, a working press reaches
  acceptance only with Stop and an empty editor, never with a remaining draft
  or a live Steer.
- Record text: steer, list, heading, ordered-list, quote, edge-space, tab,
  escaped-backslash, typed-reference, bracket and escaped-label URL shapes match
  for Codex and not for Claude. Different, clipped, doubly escaped and
  non-punctuation escapes, and malformed, NUL, out-of-range or overlong
  references do not match. A receipt ignores an earlier identical steer and a
  partial prompt and confirms the new complete record.
- Queue store: the stale file is ignored while the database is live; another
  thread, another scope, a different prompt and an already queued item do not
  confirm; a new escaped item confirms once; a restored newer file becomes live;
  an unreadable live store is an error.

Test results from the m4mini build host are recorded with the pull request.
GitHub Actions is disabled for this repository, so no GitHub CI ran. Not done:
signing, installation, and paired harness AX-02 (idle send) and AX-04 (running
send and queue) on installed Codex Desktop and Claude Code. In particular, a
live check is still needed that Codex returns the composer to Stop after a
steer, and that a queued prompt appears in the database store within the
receipt budget.
