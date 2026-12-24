# ADR 0517: Answer Codex desktop approvals over the app-server IPC

- Date: 2026-12-16
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted; source and bundled app-server verified, device check pending)
- Domain: desktop-send
- Related: amends [0476](0476-desktop-writer.md) and [0491](0491-persistent-desktop-ipc.md); [0509](0509-peer-sends-need-no-foreground-window.md), [0505](0505-answers-to-claude-go-through-ax.md)

## Context

A Codex desktop send can go through the desktop's own app-server (ADR 0476).
Its approvals cannot. ADR 0476 left "pending approvals" to the desktop and
forbade `thread/resume`. Muster still answers them by finding the approval
card with Accessibility and pressing its button. That needs the conversation
on screen, a quiet foreground window and an unlocked console. A send from the
phone that starts a turn (`turn/start` without resume) leaves its approval
where only the desktop window can see it.

A two-client fixture on the app-server bundled with ChatGPT 26.1212.41730
(codex-cli 0.178.0-alpha.5) showed how the server routes approvals. Both
clients were raw WebSocket clients on `app-server --listen unix://`, with an
isolated `CODEX_HOME` and a synthetic Responses model:

- An approval request goes only to the connections subscribed to its thread.
  A client that only initialized, or that started a turn without resuming,
  receives none. It does receive the global `thread/status/changed`
  notification, including the `waitingOnApproval` flag.
- `thread/resume {threadId, excludeTurns: true}` on a loaded thread adds a
  subscriber. The thread id, the loaded list and the rollout file do not
  change. A goal is not changed: the server only repeats it.
- A request pending when a client resumes is replayed to that client. Every
  subscriber gets the same request id. The first answer wins. The server
  ignores a late answer from the other client and sends
  `serverRequest/resolved` to every subscriber.
- If the desktop disconnects, the request stays pending and the other
  subscriber can still answer it. If that subscriber disconnects, the desktop
  can still answer.
- `thread/unsubscribe` after the answer does not stop the running turn,
  even from the last subscriber. The thread stays loaded.

The server documents `thread/resume` of a running thread as rejoining it.

## Decision

- **Watch, then attach only while approval is needed.** On macOS and Windows,
  a desktop daemon keeps one connection to the same endpoint as the writer:
  the opt-in relay socket first, then the managed daemon. The same peer
  identity check applies. The connection subscribes to no thread. It opts out
  of the high-volume delta notifications and declares no capability that
  routes other requests to it. When a thread that is a writable desktop Codex
  session (the writer's own test) reports `waitingOnApproval`, Muster sends
  `thread/resume` with only `threadId` and `excludeTurns: true`. It sends no
  model, policy, sandbox, path or other override. If the resumed thread is not
  active, or once no request of the thread is pending, Muster sends
  `thread/unsubscribe`.
- **What Muster answers.** Command approvals of kind `command` and file-change
  approvals. Each becomes an approval interaction with the options the CLI
  runtime already offers: Allow once (`accept`), Deny (`decline`) and Cancel
  turn (`cancel`). The prompt keeps every scope-bearing field of the request.
  Muster never offers a session-wide grant here.
- **What Muster never answers.** Permission requests, `writeStdin` and
  `humanCommand` approvals, user-input questions, MCP elicitations, tool
  calls, authentication refreshes, attestation and requests it does not know.
  Muster does not reply to them at all, so the desktop's answer is never
  overtaken. While such a request is pending in a thread, Muster publishes
  none of that thread's IPC approvals, and the existing Accessibility card
  stays in charge.
- **One card per approval.** While a session has IPC approvals, its
  Accessibility approval cards are withdrawn from watchers and left out of
  the session's pending list. They return if the IPC approvals end while the
  card is still there.
- **Answering.** An answer keeps the session's authorization, Locked Use,
  provider queue and operation ledger. It reserves the provider without the
  foreground-window check and does no native preparation, as an IPC send does
  (ADR 0509). Muster writes the decision once, as the JSON-RPC reply to the
  request id. Only `serverRequest/resolved` for that id, or the thread
  leaving `waitingOnApproval`, confirms it. Otherwise the outcome is unknown
  and nothing is retried. When the desktop answers first, the card is
  withdrawn and a later answer is refused as no longer pending.
- **Losing the connection** withdraws every IPC approval. The connection
  retries with a growing delay; the Accessibility route is unchanged meanwhile.

ADR 0476's "never resume or unsubscribe" and ADR 0491's "never resume" no
longer apply to this listener. They still apply to sends: the writer neither
resumes nor subscribes.

## Alternatives

- **Keep answering through Accessibility.** Needs the window, a quiet
  foreground and an unlocked console. It is the fallback, not the route.
- **Resume when the user answers.** The request is replayed on resume, but
  the card would not exist until then, and nothing would show that the
  thread is waiting.
- **Stay subscribed to every open thread.** Streams every delta of every
  turn to Muster for no benefit.
- **Answer every request kind.** Permission grants and elicitations carry
  scope Muster cannot show faithfully yet. A reply to an authentication or
  attestation request could overtake the desktop's own.
- **Launch the worker ourselves or inject into it.** Out of scope: see the
  launch-ownership findings in the integration notes.

## Consequences

- With the relay enabled, a Codex desktop approval can be answered from the
  phone or another Mac without the conversation on screen.
- Locked Use still applies to remote answers on a locked Mac. Making an IPC
  answer independent of the console is a separate decision.
- A file-change approval shows the request's fields, not the patch. The
  patch is in the transcript.
- Without the relay or the managed daemon, nothing changes.
- The desktop sees another subscriber join and leave a thread. It must
  remove its card when `serverRequest/resolved` arrives.

## Verification

- Source, on macOS: five listener tests against a scripted app-server. They
  cover joining a waiting thread with no override, the card's options and
  prompt, an answer confirmed only by `serverRequest/resolved`, a desktop
  answer withdrawing the card and refusing a late one, requests never
  answered and blocking their thread, connection loss leaving an answer
  unknown, and the window's card stepping aside and returning.
  `cargo test -p muster-agent --lib` (969 passed, 6 ignored) and
  `cargo test -p musterd --lib` (360 passed, 9 ignored) pass, and
  `cargo clippy -p muster-agent -p musterd --tests` reports nothing new.
  `cargo check -p muster-agent -p musterd --target x86_64-pc-windows-gnu`
  passes; nothing was built or run on Windows itself.
- Bundled app-server: the ignored test
  `bundled_app_server_routes_a_desktop_approval_to_muster` passes against
  the codex-cli 0.178.0-alpha.5 bundled with ChatGPT 26.1212.41730
  (`MUSTER_CODEX_CLI=<codex>`). A "Codex Desktop" client starts the turns.
  Muster's listener sees the approval, answers it, the desktop client
  receives `serverRequest/resolved` for its request id, the command runs
  once and the thread stays loaded. The opt-out capability is accepted.
- Two more fixture runs on the same build back the unsubscribe step: after
  an answer, `thread/unsubscribe` mid-turn left the turn running to
  completion and the thread loaded, with the desktop attached and as the
  last subscriber.
- Not done: Linux checks, the relay with a real ChatGPT window, and the
  device check: a ChatGPT Code approval answered from a paired iPhone
  while the conversation is not on screen; the desktop card disappears;
  a desktop answer withdraws the phone card.
