# Model gateway

The local desktop owner can choose a route for translation or for AX on a Mac.
The daemon owns model selection, credentials and transport. See [ADR 0033](adr/0033-model-gateway.md)
and the [CC Switch source manifest](../src/muster/crates/muster-llm/UPSTREAM.md).

## Configure and roll back

1. On Mac open Settings → Agent. On Windows open LLM API. Add a named
   provider and save. A direct provider keeps the existing service behavior.
   For group members, use a numeric loopback URL, an HTTPS root or an active
   Muster peer on Mac. A trailing /v1 is optional for group members. For a
   peer choose the device, enter its model TCP port and an optional API prefix.
   The model server must already listen on its VNet address and accept the
   source under its inbound policy. This creates no forward or firewall rule.
2. Bearer is the default. Select x-api-key for a provider that requires it.
   Only numeric loopback providers can omit credentials. Credentials are
   write-only. Enter a new key after changing identity, transport or auth.
   Fetch saved models requests GET /v1/models. A manually entered ID also works.
3. Under Model routes add a group. Add members in priority order with
   provider, upstream model ID, wire protocol and supported input features.
   Use Up and Down to reorder. Leave external HTTPS disabled to restrict
   every candidate to loopback or the paired network. A local program may
   itself forward data. Review its configuration before sending private data.
4. Save and inspect the ordered preview or refresh diagnostics without sending
   an inference. Test saved route sends a fixed prompt using the first
   member's protocol and checks the reply against MUSTER_OK. This may incur
   charges. A passing prompt does not establish tool or image support.
5. Choose the group in Translation or AX and optionally enter its logical
   model name. The host fills an empty alias from the group ID. Save again.
   To revert choose the previous direct provider and model or the service
   default. Remove unused groups before deleting providers. Never downgrade
   with a group or a group-only provider still stored.

## Host contract

- The local configuration record lives in the existing Keychain item or
  Windows DPAPI file. A routed record uses an explicit gateway_v2 envelope.
  A legacy decoder requires top-level config and keys. Saving a routed
  record or replacing one requires SAVE_ROUTES. An older host rejects the
  action and the new host refuses legacy SAVE on routed records. An ordinary
  profile omits all new fields. A successful save changes the revision and
  revokes pending revision-bound work. AX leases end on changes to their
  own route, alias, provider or credentials. Failed writes keep them valid.
- Remote service callers see availability and a revision. Admission still
  requires Agent control for the named provider. Discovery, probes, history
  and editing are local only. The host never takes an upstream URL from a
  translation, probe or loopback request. A probe uses a saved ID and revision.
- One active generation per lease protects the previous successful member.
  There are 16 active slots per host, 4 per provider and 32 waiters. The
  default first-content limit is 120 seconds per attempt, connect 10 seconds,
  read idle 300 seconds and total request time 600 seconds. Loopback request
  bodies have a 32 MiB limit and a shared 64 MiB reservation budget. An attempt buffers at most 256 KiB before
  commitment. The SSE decoder limits events to 2 MiB. The relay uses a
  bounded channel and stops when its consumer closes.
- Temporary failures including 408, 429, 5xx and malformed preludes can try
  the next eligible member once. A 429 uses numeric Retry-After seconds
  (default 30). Three transient failures open a 60-second circuit with one
  half-open probe. Health is scoped to provider, model, wire and revision.
  An authorization failure, explicit refusal, server tool or committed stream
  prevents a second generation. Heartbeats and initial roles do not commit.
  Content, reasoning or a tool start does. A broken stream stays interrupted.
- Translation uses Chat with the existing segmentation, glossary and fidelity
  checks. The review stays on the generating member. Group translations bypass
  persistent caching to avoid mixing members behind an alias. Voice and
  on-device services keep their existing behavior and do not use groups.
- Managed leases accept only their alias, purpose and loopback Host.
  GET /v1/models returns one alias. Messages and Responses use their own POST
  paths. Messages count_tokens requires a native member. No WebSocket,
  opaque previous_response_id or compact operation is offered. Tool history
  and opaque state require the original live lease and member. The engine
  has no persistent CLI session store. Personal accounts, CatBoss sessions,
  new CLI creation and Multica bindings are unchanged.
- Last 500 attempts and seven UTC days of totals are in process memory.
  Request numbers correlate attempts. Times show first content and elapsed
  milliseconds. Unknown token counts are marked separately. Clearing
  diagnostics or restarting discards both tables. No prompt, response, key,
  full endpoint or raw upstream error is recorded.

## Verification

From src/muster run the muster-llm unit suite, the musterd library filters
llm::, ax_gateway::, ax_agent:: and llm_use_needs, and the muster-app-core
translation:: tests. Use isolated synthetic profiles. The installed-client
tests are opt-in with the musterd library filter llm::gateway::cli:: and
--ignored. Run the test binaries on internal storage. Codex app-server
and Claude bare use empty environments, private homes and real managed
leases against a synthetic Chat provider. Each reads a random file via a
tool and returns the matching tool result before the final answer.

For hardware acceptance, verify the local interface and signed peer, reject
a missing interface and test a synthetic completion with a dead environment
proxy. Repeat with the peer removed, VNet stopped and the receiving port
closed. A standalone network probe does not verify a newly installed daemon.
Use the [paired harness](../tests/harness/README.md) for installed native
Agent actions. Keep app installation, hardware results and CI separate.
