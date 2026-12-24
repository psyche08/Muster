# ADR 0370: Keep paired Agent acceptance cases with the test harness

- Date: 2026-12-03
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted)
- Domain: repo-process
- Related: [AX acceptance](0343-snapshot-first-accessibility-engine.md), [CLI workspace reads](0369-native-cli-session-workspace-reads.md)

## Context

A successful delivery receipt and a working CLI fixture did not detect a broken workspace lookup in a newly created session. A CLI process also cannot establish that a desktop application accepted an Accessibility action.

## Decision

Maintain an agent-executable [paired acceptance harness](../../../tests/harness/README.md). Run the focused Rust regression during development, the CLI case across installed peers, and the separate AX cases against dedicated native conversations. Record viewer action, host identity and provider-side effect for each case. Use fresh markers and stable session IDs.

## Alternatives

A list of RPCs without expected effects misses misrouted writes. Running every physical case in CI would require paired hardware, provider accounts and a present operator.

## Consequences

The harness is usable with installed clients and disposable test data. Hardware-dependent cases have explicit prerequisites and can remain blocked. Evidence stays outside the repository.

## Verification

Run the CLI workflow on a new session and record physical and AX outcomes separately. Check harness syntax, documentation links and public content.

On installed macOS peers, native Codex and Claude conversations each received one unique idle send and returned the exact assistant reply. The other conversation contained no copy. Two new Claude Desktop conversations on a second target passed independent creation and a return send to the first. On a physical iPhone the operator answered both pages of a Claude question. The provider recorded both distinct answers and replied with the selected values.

A native Codex running send received a ComposerQueue confirmation for its exact operation UUID and produced the expected reply. The provider recorded a subsequent test turn as interrupted under its own turn ID. A follow-up send was refused when local input changed and its draft was preserved. The viewer did not expose the short-lived queue card or the interrupted outcome in these runs. Background Codex creation in an already registered project on two hosts reached the new page but failed before submission. CLI and native AX results are tracked separately.

On a wired physical iPhone running 1.3.5 (140), an agent used Xcode Device Hub to operate the installed app. A second search page returned the managed Codex CLI fixture. The phone displayed the first assistant marker, sent one continuation and reopened the same conversation from Recent. Both completed replies remained visible. A separate paired Mac read the original session ID and confirmed one user request and one exact assistant reply for each turn.

The phone also controlled two macOS targets and one Windows target. Each target independently recorded the assigned text and exactly one Verify action. The decoded phone video showed the field and feedback changing on all three. The Windows feedback label was clipped at the right edge in portrait; its host receipt contained the complete value. An earlier physical run covered a third macOS target. These checks cover pointer taps, text delivery and video feedback. Physical keyboard capture and release require separate cases.
