# ADR 0519: Attach the Presence enrollment only to calls with a presence proof

- Date: 2026-12-16
- Status: Superseded by [ADR 0003](../0003-identity-and-access.md) on 2026-12-18 (was: Accepted; measured on a paired Mac)
- Domain: identity-access
- Related: [ADR 0006](0006-desktop-presence-and-console-routing.md) (the
  enrollment this amends), ADR 0514

## Context

A desktop daemon that forwards its app's call to another member attaches its
Presence enrollment: the admin-signed binding plus every accepted roster
entry. It did this for every forwarded call. In a network of about seventy
roster entries that is 27 KB per call. Building it verifies the binding
again, and the target decodes every entry and verifies the binding a second
time before it finds the binding already installed.

An idle Mac sampled after 1.9.1 spent about a third of its daemon's busy
time sending UDP over the link, at about 225 KB/s out and 60 KB/s in. None of
that was user traffic.

The target needs the binding for one thing: to check a presence proof
against the member's Presence key. It stores the binding once installed and
uses it until the epoch changes.

## Decision

- The forwarding daemon attaches the enrollment only to an envelope that
  carries a presence proof. Every other forwarded call carries none.
- The target compares the attached binding with the binding it has installed
  before decoding any roster entry. A match ends the import. Older senders
  still attach the enrollment to every call, so this keeps their cost low on
  updated targets.
- Nothing else changes: the binding, the roster evidence, the checks on an
  unknown binding, and where the proof is verified. A call that needs a
  presence proof still brings the evidence a target without the binding
  needs.

## Alternatives

- Caching the encoded export on the sender would save the encoding but still
  send 27 KB per call.
- Sending the binding alone and pulling the roster on a miss needs a new
  message and a round trip. The existing proof carries what is needed.
- Attaching the enrollment once per link would depend on link lifetime,
  which the sender does not observe reliably across reconnects.

## Consequences

- An idle forwarded call no longer carries the roster.
- A target that has never installed the sender's binding learns it on the
  first call that carries a presence proof, as before.
- A target running an older build gets the enrollment less often. It never
  needed the binding for a call without a proof, so its behavior does not
  change.

## Verification

- `muster-rpc`: a forwarded call without a proof carries no enrollment; a
  presigned call carries it (`only_a_call_with_a_presence_proof_carries_the_enrollment`).
- `musterd` library tests pass.
- On a locked, idle paired Mac, together with ADR 0520 in one build
  (two 20 s and two 30 s samples each side):
  - the daemon's UDP send rate fell from about 200 KB/s to about 34 KB/s;
    receive stayed near 65 KB/s;
  - its CPU fell from about 18% to about 9%. The later sample came from a
    freshly restarted daemon.
