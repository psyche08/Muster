# ADR 0033: Host model gateway and protocol conversion

- Date: 2026-12-29
- Status: Accepted
- Domain: model-gateway
- Fact document: [Model gateway](../MODEL_GATEWAY.md)
- Related: [CLI](0008-native-cli-sessions.md), [translation](0010-conversation-view.md), [AX agent](0024-add-ons.md)

## Context

Desktop agent clients speak Messages and Responses. A host may only have
a Chat Completions model. A bad conversion can lose an approval or deliver
a tool result to a different invocation.

## Decision

Codex, Claude, remote control and Multica each require explicit owner
selection. Bind leases to a version and child lifetime. Preserve narrower
snapshots through additive changes. Record only a last committed member
index for resuming tool history. See the fact document for revocation,
bounded retention and retirement behavior.

Keep conversion in the Shared Rust service layer. Each attempt owns its
response adapter and the tool mapping of the original request. Prefer native
wire shapes, with explicit client-to-upstream adapters for different protocols.
Reject unrepresentable provider tools and opaque continuation state before
conversion. The host owns authorization, network I/O and credentials.
Only the original client can execute a tool.

Port the selected MIT-licensed CC Switch conversion code and tests with
provenance and attribution. Do not depend on an installed manager or import
its application state. Keep personal sessions independent.
Negotiate managed creation with a distinct operation. Reject retired gateway
requests and preserve old journals for reading. Never send a previous
conversation to a replacement account automatically.

The desktop owner saves all members and their credentials atomically.
Use a distinct RPC write action and a versioned record when routed fields
are present. Version checks and revocation occur under the host settings
lock. Older editors cannot silently strip privacy restrictions. New member
selection requires the intersection of protocol, capability and explicit
external access. Bind paired-device requests to the Mac VNet under
[ADR 0002](0002-network.md). No automatic change to a broader route.

Keep new translation and AX bindings independent. Leases are scoped to
one logical model and wire protocol. Never expose a general HTTP forwarder.
Only retry before commitment, with a common deadline and bounded capacity.
Pin tool history and review to the originating member. Treat heartbeat and
role-only stream packets as prelude. Stop on the first refusal, credential
failure, revocation or post-commit interruption. Keep only bounded usage
metadata in memory. The fact document specifies limits and supported paths.

Treat an [owner-run provider bridge](../MODEL_PROVIDER_BRIDGE.md) as
external even though the first hop is loopback. Require an authenticated
group binding with explicit external consent. Reserve the bridge prefix
and do not accept direct service bindings. The owner launches the bridge
separately with a fixed model, protocol and trusted executable. No remote
request or saved setting can specify a command or upstream URL. A credential
helper supplies a short-lived bearer for one fixed HTTPS endpoint. A request
helper may instead own the upstream protocol and login. Browser callbacks,
renewal and application-specific ticket exchange stay outside the daemon.
The local bridge key is independent of upstream credentials.

## Alternatives

A separate routing process would hold account state outside the service
that admits the operation. A generic text adapter loses structured calls.
A direct conversion preserves the client-specific response context.

## Consequences

Updates require review against pinned upstream code. A new protocol pair
needs independent response and streaming tests. The transport remains
responsible for cancellation, stream limits and retry eligibility.

## Verification

Run the model adapter suite and the unknown-operation regression. The
installed-client probe in the fact document is separate from CI, product
installation and live-provider validation.

## Amendments

- 2026-12-29. Added an optional owner-run provider bridge to support
  private login flows without embedding provider credentials or running
  commands from settings. Verify scope refusal, token isolation, helper
  failure and native JSON and SSE paths with synthetic providers.

- 2026-12-29. Enabled managed creation without automatic migration. Verify caller-bound options, replay, revocation and installed-client tool calls.

- 2026-12-29. Added host routing, restricted leases and service integration.
  Verify pre-commit failover, post-commit interruption, key isolation,
  configuration downgrade refusal, review affinity and per-host diagnostics.
