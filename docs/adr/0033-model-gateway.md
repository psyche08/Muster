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

Keep conversion in the Shared Rust service layer. Each attempt owns its
response adapter and the tool mapping of the original request. Prefer native
wire shapes, with explicit client-to-upstream adapters for different protocols.
Reject unrepresentable provider tools and opaque continuation state before
conversion. The host owns authorization, network I/O and credentials.
Only the original client can execute a tool.

Port the selected MIT-licensed CC Switch conversion code and tests with
provenance and attribution. Do not depend on an installed manager or import
its application state. Preserve existing personal and CatBoss bindings.
Future managed CLI creation requires its own negotiated operation. An older
daemon could ignore a new option in the personal creation operation.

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

None yet.
