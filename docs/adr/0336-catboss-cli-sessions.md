# ADR 0336: Select a local CatBoss model for a native CLI session

- Date: 2026-12-03
- Status: Accepted for implementation
- Related: [ADR 0173](0173-direct-native-cli-protocols.md), [ADR 0322](0322-native-cli-provider-identities.md), [ADR 0323](0323-cli-session-worktree-trust-and-auto-mode.md)

## Context

A person using a signed-in CLI also wants to code against a model available through the host's CatBoss gateway. Changing the CLI's regular provider or importing a subscription affects other sessions.

## Decision

Allow the creator to specify a CatBoss model ID. Shared Rust requires host support before requesting this option and journals the model with the session. Each selected session has a private CLI state directory under the daemon's journal directory. On each launch and resume, the child receives the local gateway address, the model and a public application identifier. Codex uses a custom Responses provider. Claude uses API-key-only bare mode with its built-in tools. The host selects the loopback port. Existing native provider grants and tool approval checks apply.

## Alternatives

Editing the user's CLI settings would change unrelated sessions. Passing the model through the transient task environment would lose routing on daemon restart. Direct model chat would require implementing the CLI's coding tools separately.

## Consequences

The target host needs a running gateway and a model supporting the CLI's protocol and tool calls. Private CLI profiles do not import personal account state. Claude bare mode limits personal hooks and plugin discovery. The gateway operator controls upstream model routing and accounting.

## Verification

Exercise the native launch configuration, model persistence and replay conflicts for both CLIs. Check generated bindings, the Rust clients and public content. Live gateway inference, installed clients and release acceptance are separate checks.

Both installed CLIs reached a temporary HTTP gateway using isolated profiles.
The gateway observed the requested synthetic model, application identifier
and tool definitions on Responses and Messages. The probe stopped at that
request. It did not call a live model or exercise billing.
