# ADR 0543: Accessibility first for desktop prompts, and never open the Codex app

- Date: 2026-12-18
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted; source and tests verified on macOS, Windows and Linux checked with `cargo check` only; signing, installation and paired-device acceptance pending)
- Domain: desktop-send
- Related: amends [ADR 0476](0476-desktop-writer.md) (Codex app-server
  IPC was the first writer), [ADR 0477](0477-claude-desktop-peer.md) and
  [ADR 0480](0480-claude-peer-ax-fallback.md) (the Claude peer was the first
  writer, with Accessibility as its fallback), and
  [ADR 0509](0509-peer-sends-need-no-foreground-window.md); keeps
  [ADR 0515](0515-continue-a-codex-thread-while-the-app-is-closed.md)
  (Muster's own `codex app-server` child for a closed app's thread),
  [ADR 0517](0517-answer-codex-desktop-approvals-over-ipc.md) (approvals)
  and [ADR 0445](0445-refuse-with-the-cause-when-a-sessions-app-is-not-running.md);
  [DESKTOP_WRITERS.md](../../DESKTOP_WRITERS.md)

## Context

For Muster 1.9.4 the owner asked that prompts to Codex and Claude desktop
sessions use Accessibility (AX) by default, that the other routes serve
only as fallbacks, and that Muster never start ChatGPT.app (the Codex app,
bundle `com.openai.codex`).

Until now `native_operation` in musterd picked the first available writer
for a macOS prompt, in this order: the app's plugin, Codex app-server IPC
(ADR 0476), the Claude peer (ADR 0477), Muster's own app-server child for a
closed app's thread (ADR 0515), and only then AX. AX was the fallback for
the IPC routes, the reverse of what the owner wants.

New desktop sessions were created through AX (`native_create.rs`). When
the app had no process, that code ran `/usr/bin/open -a <bundle>`, which
started ChatGPT.app or Claude.app on the Mac. The other `open` calls
(bringing a running app forward, a `codex://` or `claude://` route, a
navigation restore) address a running, verified process.

## Decision

1. **AX first while the app runs.** Shared Rust decides the order
   (`muster_agent::route::send_takes_accessibility_first`): a prompt to a
   desktop session that is not driven through a plugin takes AX first when
   Muster holds the Accessibility permission and a process of the
   session's app runs (`agent_bridge::session_app_running`, read only).
   musterd then resolves no IPC writer and no Claude peer up front. The
   foreground-window check (ADR 0509), the input quiet wait, navigation and
   submission run as for any AX send.
2. **Fallback only before anything was typed.** When AX preparation fails
   because it could not reach the conversation (the foreground window was
   busy, local input did not go quiet, the conversation could not be
   found or selected: `Unavailable`, `NotFound`, `Busy`, `Timeout` or
   `Conflict`), musterd keeps that error and, inside the same provider
   FIFO and ledger entry, tries the app's own channel: Codex app-server IPC,
   then the Claude peer. It does so only when the delivery provably
   submitted nothing (`control_guard` reports not started) and the console
   authorization still holds
   (`muster_agent::route::accessibility_send_falls_back`). A failure of
   the AX submission itself never falls back: AX may have left a draft in
   the composer, and a second route could deliver the prompt twice. An
   unconfirmed earlier write, an unknown outcome, an invalid or
   unauthorized request never fall back. With no channel, the AX error
   stands. A peer lost before submission (`PeerSend::UseAccessibility`)
   also returns the AX error.
3. **The sender sees the route.** A prompt that took the fallback says
   so: "Accessibility could not reach the conversation. Muster used IPC."
   (catalog key `agents.ax_unreachable`, through the existing `ipc_ax`
   templates in English and Chinese).
4. **A closed app keeps the previous order.** Without a running process
   of the app, or without the Accessibility permission, the order stays
   IPC writer, Claude peer, Muster's own app-server child (ADR 0515). The
   closed-app check still runs first, so a thread another process holds
   or a resumed turn that is still running refuses the prompt as before.
   Nothing on this route starts the app; AX still refuses with the
   ADR 0445 words.
5. **Never open the Codex app.** Native creation refuses a Codex session
   when no Codex app process runs
   (`muster_agent::route::creation_needs_running_app`): "The Codex app is
   not running on this Mac, and Muster does not open it. Open the app, then
   try again. Nothing was created." Claude.app may still be opened to
   create a Claude Code session; the owner named only ChatGPT.app.

Windows is unchanged: its Codex sessions keep IPC first, then UI
Automation. Approvals keep ADR 0517: an approval the Codex app-server also
sent Muster is answered over IPC, and its window card stays withdrawn.
Interrupts and question answers already use AX.

## Alternatives

- **AX first on every route, including a closed app.** AX cannot reach a
  closed app without starting it, which the owner ruled out.
- **Fall back after any AX failure that reports "not started".** The AX
  controller reports a pre-press failure as not started while the composer
  may hold the typed draft. Falling back then could leave that draft to be
  sent again by a person.
- **AX first for approvals too.** The window shows an approval only for
  the conversation on screen, and its card and the IPC request have
  different identities, so an AX answer that fails could not fall back to
  IPC for the same request. Left for a later decision.
- **Refuse to open Claude.app as well.** Not asked for; creating a Claude
  Code session on a Mac without the app running keeps working.

## Consequences

- Prompts to a running ChatGPT or Claude app are typed into the window, as
  a person would, and show in the app the same way. They wait for quiet
  input (up to the existing 3 s) and for a quiet foreground window; when a
  person keeps using the app, the prompt goes over IPC instead.
- A running app's prompt now navigates its window. The navigation is
  restored afterwards, as for any AX send.
- A Codex session cannot be created on a Mac where the Codex app is not
  running.

## Verification

- Source and tests (macOS): `cargo test -p muster-agent --lib route::`
  (18 passed, including
  `a_prompt_takes_accessibility_first_and_falls_back_only_unsubmitted` and
  `only_a_running_codex_app_takes_a_new_session`); `cargo test -p musterd
  --lib` (all passed); `cargo clippy` on the changed crates with
  `--all-targets` (no new warning).
- Windows (`x86_64-pc-windows-gnu`) and Linux (`x86_64-unknown-linux-gnu`):
  `cargo check --lib` of musterd, muster-platform, muster-agent and
  muster-core with a stub C compiler. A check only, not a build or a test
  run.
- Pending: signing, installation and paired-device acceptance with the
  Agent harness: a prompt to a running ChatGPT and a running Claude app
  goes through AX; the same prompt while a person types in the app goes
  over IPC with the notice; no prompt starts a closed app; creating a
  Codex session with the app closed is refused.
