# ADR 0495: Recognize the compact macOS desktop Code launch

- Date: 2026-12-14
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted)
- Domain: desktop-send
- Related: [0476](0476-desktop-writer.md), [0491](0491-persistent-desktop-ipc.md), [0494](0494-desktop-send-preparation.md)

## Context

After an ordinary relaunch, a desktop inherited the persisted launcher
but its long-lived Code app-server omitted both MCP roots and the storage
setting. It specified the bundled Codex app tools server instead. The
launcher passed that command through and no shared socket appeared.

## Decision

Also accept the exact observed compact macOS command with the Code host,
analytics, Statsig and bundled app tools enabled. Retain the prior forms,
probe exclusions, provider checks and Windows selection. Resolve the
bundled CLI at launch. Keep the helper outside the provider app.

## Alternatives

Matching every analytics-enabled app-server could capture probes. Pinning
a CLI copy would separate desktop updates from the runtime they ship.

## Consequences

A compatible in-place update uses the new bundled CLI. Unknown command
forms pass through. A changed bundle layout or incompatible listener
requires revalidation and may require disabling or updating the helper.

## Verification

Test the compact form, near misses, probes and existing variants. Check
a signed build with an isolated provider home, then verify the installed
login job, desktop process tree, private socket and read-only handshake.
Track paired sends and actual OS login separately.
