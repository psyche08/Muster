# ADR 0505: Answers to a Claude question are typed, not relayed

- Date: 2026-12-15
- Status: Superseded by [ADR 0006](../0006-accessibility-control.md) on 2026-12-18 (was: Accepted)
- Domain: ax-control
- Related: [0477](0477-claude-desktop-peer.md), [0496](0496-desktop-ipc-health.md)

## Context

ADR 0477 gave Muster a non-Accessibility route into a live Claude Desktop
Code conversation: Claude's local peer messaging. Claude shows such a
message as "Received message from Muster". It treats the message as
another program's request, not as the person's own input.

On one desk, an agent finished a turn by asking the person to confirm a
firmware upgrade. The person answered "可以" ("OK") in Muster. The answer
arrived through the peer, so the agent declined, correctly: a consent
relayed by another session is not the person's approval. The person's own
words had lost their authority on the way. The owner asked that
Accessibility be used whenever it is needed.

## Decision

- **When the peer is skipped.** Shared Rust skips the peer for a Claude
  Desktop send while the conversation waits for the person. That is read
  from the same cards Muster shows for the conversation, with
  `claude_cards::awaits_person`:
  - an open `AskUserQuestion`;
  - a session offer: `start_session` with initiation `offer`, which waits
    for the person to choose where the task runs;
  - a closing question: a `wrap_up` card with its question and buttons.

  A task proposal (`own_initiative`) only offers work and stays open for a
  week, so it does not count, and neither does Muster's own queued message.
  A peer message does not answer a closing-question card either: the card
  tracker already ignores peer input as the person's.
- **The plain-text closing question.** Claude Desktop also draws buttons
  for a turn that ends in a question without a card. So the peer is also
  skipped while the last turn's final assistant text ends in a question
  mark and nothing follows it except sidechain records.
  `claude_peer::awaits_person` checks this on the transcript's last
  256 KiB.
- **What happens instead.** `peer_target` returns no peer, so the send takes
  the existing Accessibility route through the same queue, desktop lock,
  Locked Use, guard and ledger. The answer is typed into the conversation
  as the person's.
  - The check runs before the worker registry is read. A conversation
    waiting on a card is not idle, and that state used to fail the send
    outright, because the peer is idle-only.
- **Everything else is unchanged.**
  - Other sends keep using the peer first, with Accessibility as the
    fallback before submission (ADR 0477).
  - Answering a card through its own options keeps its existing route.
  - A message that may already have reached the worker is still never
    replayed.

## Alternatives

- **Using Accessibility for every Claude Desktop send.** That gives up what
  ADR 0477 bought: reaching the conversation without navigating while
  another one is on screen.
- **Recognizing consent words in the person's message.** A free-form answer
  cannot be classified reliably, and a missed case loses the person's
  authority again.
- **Resending through Accessibility after the agent declines.** The first
  message has already arrived, and a replay would duplicate it.

## Consequences

- An answer to a closing question brings the Claude window forward and
  needs Accessibility, like a send without the peer.
- A plain-text question that does not end in a question mark still goes
  through the peer. The agent may then ask the person to confirm in the
  conversation.

## Verification

- `cargo test -p muster-agent claude_cards claude_peer`:
  - an open question, an offer and a closing-question card await the
    person, and stop awaiting once answered;
  - a proposal and a queued message do not;
  - a turn ending with a plain-text question awaits the person, in English
    and Chinese, and behind trailing emphasis, quotes or brackets;
  - a tool call, a prompt or a peer record after the question ends the
    wait;
  - a turn without a question does not wait, and neither does an
    unreadable transcript.
- Not yet verified: answering a waiting card on a live Claude Desktop
  conversation from Muster and seeing the answer arrive as the person's
  own input.
