# ADR 0492: Keep Orca terminal sessions on Orca and match split Codex questions

- Date: 2026-12-14
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted, installed verification pending)
- Domain: orca
- Related: [0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md), [0468](0468-app-rpc.md), [0485](0485-orca-cli-homes.md), [0028](0028-codex-async-card-completion.md), [0463](0463-codex-empty-answer-line.md). Supersedes the first-controller and terminal-close rules in 0446.

## Context

A CLI thread went to desktop preparation with its app closed. Once open,
the app located that thread but exposed no composer. The old log cannot
establish switch state or pane identity. An AX attachment could preempt a
later terminal link. Independently, an optional Codex card timed out with
two fragments, no full prompt and no visible options. Counts alone cannot
establish the exact layout.

## Decision

Shared Rust treats a local Orca provider link or a private Orca home as a
restriction on the conversation, independent of a running pane. Key the
restriction by provider and native id. Identity metadata may deny another
writer even offline. It never authorizes control. Keep the existing owner
switch, signed live runtime, unique link, pane, process, ledger and receipt
checks. Refuse missing or ambiguous destinations. Preserve pending desktop
writes across changes. Do not send again after an uncertain result.

For optional Codex questions accept a complete prompt split over adjacent
static text siblings within one group. Preserve exact matching, unique
controls and the existing guard before any action. Refresh the renderer
on misses within the existing deadline.

## Alternatives

A title, working directory or CLI launch marker cannot identify the host.
Requiring a live pane to remember an owner loses that owner on shutdown.
A partial prompt or an increased timeout cannot prove the right card.

## Consequences

A linked terminal must be available in Orca to send again. Local provider
history remains readable. No application is restarted to acquire a session.

## Verification

Exercise offline and late links, disabled control, detached terminals,
provider separation and receipt guards with synthetic sessions. Test
split prompts, wrong order, ambiguous and unrelated cards. Check paired
host availability separately. Installed sends require dedicated fixtures
and provider receipts. Record signing and physical acceptance independently.

### Local evidence

The agent and daemon library suites passed, as did service integration,
native CLI and desktop writer tests. Formatting, strict Clippy, layering
and translation checks passed. A read-only probe refused a host without
a running Orca and read the catalog and history on a host with a verified
Orca runtime. Paired release hosts answered device queries. The probe did
not exercise terminal input or card submission. Neither a signed release
of these changes nor physical write acceptance has been verified.
