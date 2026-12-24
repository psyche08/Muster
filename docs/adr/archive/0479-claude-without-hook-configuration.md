# ADR 0479: Keep Claude desktop continuation independent of hook configuration

- Date: 2026-12-13
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted)
- Domain: desktop-send
- Supersedes: [0478](0478-claude-desktop-callbacks.md)
- Related: [0477](0477-claude-desktop-peer.md), [0099](0099-local-claude-identity-and-permission-cards.md), ADR 0415

## Context

The owner requires cross-device approvals and question cards without
configuring Claude hooks. On Desktop 19.9903.1 three live 2.1.345 Code
workers advertised a peer messaging endpoint. Each was using stream-json
input and output with the stdio permission prompt tool. The desktop host
owns those request and response streams.

## Decision

Remove Muster's hook configuration command, callback helper, listener and
card routing from ADR 0478. Never edit user or project Claude settings as
part of installation, upgrade, launch, or removal. Keep the original
same-session message transport and transcript receipts from ADR 0477.

The [peer protocol](https://github.com/mikekelly/cc-peer/blob/main/docs/PROTOCOL.md)
delivers a message to a conversation. Releasing a held message does not
answer a tool request. Require a specific, live request and its owning
channel for an approval or a structured answer. Keep the existing desktop
card controls for sessions lacking another verified channel. Preserve
Muster-owned CLI control responses on the original stdio connection.

## Alternatives

A global or project hook changes provider settings. Resuming a second
worker loses the original pending request. Text such as a choice label
or an approval phrase cannot prove that Claude accepted the decision.
Changing a signed application or replacing its worker is out of scope.

## Consequences

Installation adds no provider configuration and no local hook endpoint.
Original Desktop Code conversations and independent CLI conversations
continue to have different control surfaces. Operator-installed third
party hooks are outside the lifecycle of Muster.

## Verification

The agent suite passed 912 library tests with four ignored, including
the six peer tests. All 18 native CLI integration tests and the daemon
worktree preview RPC test passed. An added fixture drives a real child
process with synthetic Claude protocol frames. Across a viewer handoff
and two racing responses, it receives exactly one result with the
expected request ID for each case. These cover one-time approval, denial
and a two-page form with a multiple-selection question.

The debug daemon retains the peer confirmation path and contains none
of the former hook switch, callback socket name or interaction prefix.
A paired read of the existing signed pilot host verified the prior
mobile prompt and reply appeared once in the original test conversation
and neither appeared in its sibling. Its Rust runtime sources match this
change. No Claude settings were changed. There was no new installation or
live Desktop approval or question submission in this check.
