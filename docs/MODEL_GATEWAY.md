# Model gateway

[ADR 0033](adr/0033-model-gateway.md) covers the Shared Rust gateway.
[Upstream manifest](../src/muster/crates/muster-llm/UPSTREAM.md).

`muster_llm::wire::prepare` accepts native Chat, Messages and Responses,
plus Messages or Responses over Chat. The returned adapter converts either
one JSON document or an SSE stream. Its tool context belongs to this request.
Unsupported conversions return a fixed error without the input body.
A conversion does not grant model access or change an existing CLI binding.

The unit suite includes upstream examples for fragmented tool arguments,
reasoning, tool history, inline media and UTF-8 chunk boundaries. Run
`cargo test -p muster-llm` from `src/muster`. On an internal test volume,
`cargo test -p muster-llm --test cli -- --ignored` additionally needs
installed Codex and Claude Code. It starts each client with an empty
environment and private home, supplies a temporary loopback credential and
a synthetic Chat fixture, then checks that a real read tool returns a random
file marker to the second request before the final answer. No provider
account or prior gateway installation is needed. These probes cover Codex
app-server over HTTP and Claude bare mode. They do not exercise the app UI,
a live model, signing, or installation.
