# ADR 0003: Confirm terminal commands and return results to their originating conversation

> Privacy note: operational identities in this record are anonymized examples; see [public content policy](../../PUBLIC_CONTENT.md). Technical outcomes and acceptance limits are unchanged.

- Date: 2026-10-20
- Status: Superseded by [ADR 0015](../0015-terminals.md) on 2026-12-18 (was: Accepted, retrospective)
- Domain: terminals
- Related: CONVERSATION_WORKBENCH.md; PR #156; Apple 1.0.72 (63); ADR 0001

## Context

The user requested a clearer mobile conversation layout, a tmux terminal in the
conversation's working directory, and execution of shell code blocks with results
returned to the original conversation. The chosen consent model is confirmation
before execution and automatic return after completion. This ADR records the
already-landed decision; it did not exist during the original implementation.

## Decision

Chat, Activity, and Terminal are the three main destinations. Activity groups
traces, subagents, and related sessions. iOS uses native navigation and sheets.
Shared Rust identifies complete explicit shell fences and supplies an opaque
handle. Confirmation displays the command, device, and directory; both client
and daemon reject stale input. Each execution owns a separate tmux window.

Durable records retain bounded output, exit status, initiating-device consent,
and a stable return operation ID. Delivery waits until the original provider is
idle and cannot follow UI navigation into another conversation. Unknown delivery
is not replayed. Native authorization remains required. Backgrounded clients
resume delivery after foregrounding; another device cannot inherit consent.

## Alternatives

Typing into the existing terminal pane could inject commands into an interactive
program. Automatic execution from streamed text would skip consent. Returning to
the selected chat could target the wrong session. Immediate return when a code
fence closes failed because a final message can precede turn completion.

## Consequences

Commands can outlive the mobile screen. Output is bounded and marked when
truncated. Provider acknowledgement, execution completion, and UI state are
separate. Existing native protections can still require user action.

## Verification

1.0.72 was notarized, installed on Mac-C, and published with iOS build 63.
Dedicated Codex CLI acceptance covered normal and deliberately busy provider
turns; both returned exactly one result and received one acknowledgement. The
busy run observed waiting -> sending -> sent. Nonzero exit, directory binding,
deduplication, and retained results after ending tmux passed. Simulator layouts
were inspected at 320/402 points. Native Claude acceptance was blocked by login;
physical iPhone installation and Android/HarmonyOS device acceptance were not
claimed. See DESKTOP_UPDATES.md for hashes, run IDs, and evidence paths.

## Windows execution history

The Windows conversation screen omitted the run records and errors already
projected by Shared Rust. Present these records in the conversation, with
command text, working directory, output, exit information and result delivery
shown separately. Preserve the selected run by its ID when updates arrive.
Close the detail view when its source device or conversation changes.

Use the existing Rust manual-return intent only on an explicit click for a
record which currently permits return. Reviewing a record emits no intent.
Exercise selection across refresh and removal, truncation and unknown exits,
delivery changes, scoped returns and navigation with synthetic views in real
Windows controls. Host-side command execution and provider receipts require
separate end-to-end evidence.

## Desktop conversation code blocks

The Apple desktop code card displays and copies the full projected source.
Its command launch button is compiled for iOS. Windows should expose the
desktop copy action for all displayed code languages, including blocks that
have no execution handle. Use the shared message parts for display and copy.
Keep the raw message fallback for older views, and keep collapsed work hidden.
A platform Markdown parser could disagree with the shared block boundaries.

Copy one visible block directly or let the user choose among multiple blocks.
Keep the exact source, including indentation and final newlines. An open menu
must not copy a replaced block or a block from another conversation. Exercise
these cases with synthetic messages and a clipboard sink, without executing
code or sending messages to a provider.

## Windows host run-history reads

Opening a workspace conversation sent TerminalRuns to an older Windows host
that only implemented the Unix handler. Share the bounded record reader and
pane reconciliation on Windows. Advertise terminal.runs.v1 for the read RPC.
The daemon retains the existing terminal-read and provider-read authorization,
ledger lookup and provider readiness rules. The feature indicates the ability
to read records independently of the ability to start a new command.

Use DeviceInfo for passive discovery. A Windows host predating the reader
should not receive unsolicited status polls. Older Unix hosts already served
this RPC. Explicit refreshes and runs awaiting reconciliation still query the
host and report failures. Verify mixed-version discovery, an empty store,
persisted and unavailable results, session isolation and daemon restart.
A GUI-only update can continue to use the previous online node.
