# ADR 0027 — New session targets for Orca and DSH

- Date: 2026-12-22
- Status: Accepted
- Domain: orca, deepseek-harness, mobile-apps
- Fact documents: [Orca](../ORCA_ADAPTER.md), [DSH](../DEEPSEEK_HARNESS.md)
- Related: supersedes the creation menus in [0011](0011-orca.md), [0012](0012-deepseek-harness.md) and [0020](0020-mobile-apps.md)

## Context

A host can already start an Orca chat under a named agent and a standalone
DeepSeek Harness session. Only generic Orca appeared in the form. Entering
a catalog label such as `orca-codex` passed the prefix to Orca verbatim.

## Decision

Shared Rust offers named Orca choices on hosts with Orca and agent
selection. Keep generic Orca for the default and custom IDs. Preserve the
literal Orca ID `orca-agent`. Resolve the selected target to `orca-ide`
and an agent before authorization. Advertise standalone DSH separately
when the host has its configured data directory. Route it to `deepseek`
with no model or Orca agent. Neither path changes grants, Locked Use,
workspace checks, provider confirmation or replay rules.

## Alternatives and consequences

Synthetic providers on the wire would need new grants. Treating standalone
DSH as Orca DSH would put the chat in the wrong application. Device data
indicates setup only. Creation still needs an unlocked Mac, a usable Orca
workspace and installed agent or a live verified DSH plugin, respectively.

## Verification

Test provider lists across hosts, exact target mapping, draft recovery and
provider refusal. Verify plugin receipts and agent selection on synthetic
fixtures separately from availability and live sessions on the installed Mac.
