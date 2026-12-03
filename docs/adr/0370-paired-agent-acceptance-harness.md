# ADR 0370: Keep paired Agent acceptance cases with the test harness

- Date: 2026-12-03
- Status: Accepted
- Related: [AX acceptance](0343-snapshot-first-accessibility-engine.md), [CLI workspace reads](0369-native-cli-session-workspace-reads.md)

## Context

A successful delivery receipt and a working CLI fixture did not detect a broken workspace lookup in a newly created session. A CLI process also cannot establish that a desktop application accepted an Accessibility action.

## Decision

Maintain an agent-executable [paired acceptance harness](../../tests/harness/README.md). Run the focused Rust regression during development, the CLI case across installed peers, and the separate AX cases against dedicated native conversations. Record viewer action, host identity and provider-side effect for each case. Use fresh markers and stable session IDs.

## Alternatives

A list of RPCs without expected effects misses misrouted writes. Running every physical case in CI would require paired hardware, provider accounts and a present operator.

## Consequences

The harness is usable with installed clients and disposable test data. Hardware-dependent cases have explicit prerequisites and can remain blocked. Evidence stays outside the repository.

## Verification

Run the CLI workflow on a new session and record physical and AX outcomes separately. Check harness syntax, documentation links and public content.
