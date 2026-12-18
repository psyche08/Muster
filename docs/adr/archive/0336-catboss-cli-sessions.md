# ADR 0336: Select a local CatBoss model for a native CLI session

- Date: 2026-12-03
- Status: Superseded by [ADR 0008](../0008-native-cli-sessions.md) on 2026-12-18 (was: Accepted for implementation)
- Domain: cli-sessions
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

Live gateway inference, 2026-12-04: `muster-agent/tests/catboss_live.rs`
holds ignored tests that run only with `MUSTER_LIVE_CATBOSS=1`. Each opens
`NativeRuntime` with real program discovery (no injected programs), creates a
CatBoss session in a temporary directory with a temporary journal, sends the
one prompt "Reply with exactly the word OK and nothing else." and waits up to
120 s for the turn. They ran on a Mac with the CatBoss gateway on the default
loopback port 3425, whose `/v1/models` listed both models:

- Claude Code 2.1.335 on `claude/claude-haiku-5-5`: the turn completed with
  the reply `OK`, and the turn usage named `claude/claude-haiku-5-5`.
- The Codex CLI 0.173.0-alpha.4.1 that discovery chose, the copy bundled with
  the ChatGPT desktop app, on `codex/gpt-5.6-luna`: the turn completed with
  the reply `OK`, and the turn usage named `codex/gpt-5.6-luna`.

Neither session raised an approval or question, and each private CLI profile
lay under its temporary journal. No Muster change was needed. Not covered: a
session resumed after a restart against the live gateway, tool calls through
the gateway, the standalone Codex CLI (discovery prefers the desktop app's
bundled copy on this Mac), billing, and installed clients.
