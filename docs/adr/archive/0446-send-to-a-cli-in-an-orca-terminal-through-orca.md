# ADR 0446: Send to a Codex or Claude Code CLI in an Orca terminal through Orca

- Date: 2026-12-10
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted; source tests verified against a scripted Orca, running-instance and installed-device acceptance pending)
- Domain: orca
- Related: [ADR 0340](0340-orca-app-provider.md) sections 14 (the owner's
  switch) and 15 (terminal agents), [ADR 0445](0445-refuse-with-the-cause-when-a-sessions-app-is-not-running.md)
  (the refusal this follows), [ADR 0212](0212-forced-mask-tiles-and-session-launch.md)
  (launch origin), [ADR 0341](0341-provider-registry-and-session-routes.md)
  (session routes)

## Context

ADR 0445 followed a report of a phone prompt that never reached a Codex
CLI running in an Orca terminal. It made the refusal name the closed
Codex app, and left delivery into the terminal to ADR 0340 section 15,
whose decision 1 was open: whether Muster may send a prompt as Orca's
own `desktop` client.

The owner has answered it: a session that runs in Orca goes through
Orca. So decision 1 is yes, and this record builds the send.

ADR 0340 section 15 was designed from Orca 1.4.278 as new rows of
`orca-ide` sessions. That is not what the report needs. The conversation
in the terminal is already one of Muster's sessions: the Codex thread
(or Claude Code session) that Muster lists from the provider's own
transcripts, with its full history. Listing it a second time would show
the same conversation twice, the second copy with Orca's last 100
entries only. What is missing is the route: a prompt for that session
must go into the terminal that runs it.

What Orca offers for that, read from the installed code of Orca 1.4.297
(Orca updated itself to 1.4.302 during this work; the request schemas
were read again from 1.4.302 and have the same shape). No request was sent to a
running Orca.

- **Which conversation a terminal agent is.** When Orca's hooks first
  report an agent, Orca mints an Orca session id for it and links it, in
  `agent-hooks/agent-identities.db` in its data directory, to the agent's
  own conversation id: the hook's `session_id`, which is the Codex thread
  id or the Claude Code session id. The record is SQLite in WAL mode,
  `user_version` 1. A link names the execution host (`local` for this
  Mac), a WSL distribution (empty), the agent (`codex`, `claude`), the
  conversation id and a locator (empty for these two agents). Links are
  never rewritten. No runtime call returns the conversation id: given
  one, `agent.show` refuses with `agent_provider_id`.
- **Where it runs.** `agent.list` rows of `kind: "terminal"` give the
  Orca session id, the agent, its hook state (`working`, `blocked`,
  `waiting`, `done`), the worktree id and the pane key.
  `terminal.agentId {paneKey, worktreeId}` names the Orca session the
  pane runs now (capability `terminal.agent-id.v1`).
  `terminal.resolvePane {paneKey, worktreeId}` gives the pane's terminal
  handle (`term_…`) and whether it is connected; `terminal.send` takes a
  handle only. `terminal.agentStatus {terminal}` says whether an agent
  runs there and whether it is `working`, at `permission`, or `idle`.
- **The prompt.** As ADR 0340 section 15 found: `terminal.send` with
  `agentPrompt: true`, non-empty `text`, `enter: true`, no `interrupt`
  and `client.type: "desktop"`, keyed by the request line's
  `orchestrationRequestId`, is a durable mutation on a host that offers
  `terminal.prompt-delivery.v1`. Orca keeps a receipt and answers the
  same key with it instead of typing again. `waitSubmitMs` asks Orca to
  watch for the agent to start a turn. In 1.4.297, `input_accepted`
  means the text was pasted: the code may hold the submit back, so it is
  not proof that the agent took the prompt. `turn_started` is. A
  refusal is stored as the receipt too.
- **Lookups.** With `orchestrationContractVersion: 2` the same request is
  admitted only as the replay of a receipt Orca holds; a key it never
  saw is refused (`retry_not_replayable`, reason `receipt_absent`,
  `effectsApplied: false`) and nothing is typed. Hosts that enforce this
  advertise `orchestration.replay-only-retry.v1`.
- **Errors.** A failure before anything was written carries
  `effectsApplied: false` and Orca discards the key. A failure after the
  write hook carries no such flag.
- **Pitfalls.** `requireAgentStatus` cannot be combined with text and
  Enter; `agent.send` is for chats only.

## Decision

1. **The owner's decision.** Muster sends a prompt to an agent CLI in an
   Orca terminal as Orca's desktop client, `client: {id: "muster", type:
   "desktop"}`. This answers ADR 0340 section 15 decision 1. It holds
   only while the owner's switch of section 14 is on: with it off,
   nothing of Orca's runtime is read and nothing is sent, as before.
2. **Which sessions.** A Codex or Claude Code session of Muster's catalog
   is hosted by Orca when all of these hold:
   - Orca's identity record links its conversation id to an Orca session
     id, through a link of this Mac (host `local`, no WSL distribution,
     no locator) of the same agent, and through that one link only;
   - `agent.list` shows that Orca session as a terminal agent of the same
     agent.

   The bridge reads this on its two-second refresh while Orca's runtime
   answers. It calls `agent.list` only once the identity record exists.
   It reads the record read-only and `query_only`, never `immutable`, and
   refuses a `user_version` other than 1. A read that fails changes
   nothing.
3. **The route follows the controller.** Each hosted session gets an Orca
   terminal controller of kind `Plugin`. While a live plugin controller
   drives a session, `AgentService::route` reports `Route::Plugin` for
   it (`SessionRoute::through_plugin`), so the daemon takes the plugin
   path as for Orca's chats and DeepSeek Harness: no Accessibility, no
   quiet-input wait, no `ensure_native`. For the same reason
   `require_desktop_input` does not ask the provider's desktop app, so
   a Claude Code CLI that Claude.app does not list is reachable too. The
   Accessibility scan leaves such a session alone.
   The controller is attached as every desktop controller is: it never
   replaces a live controller. A thread that a running Codex app already
   drives keeps that controller until it ends.
4. **A send.** Each send runs these steps in order:
   1. **One prompt at a time.** A session holds at most one unconfirmed
      prompt. A new send first asks for the receipt of the held one.
   2. **Checks that type nothing.** Each of these reads must pass:
      exactly one pane shows the session; `terminal.agentId` for that
      pane names the same Orca session; `terminal.resolvePane` gives a
      connected terminal; `terminal.agentStatus` says an agent runs
      there and is not at `permission`. A failed check refuses, and
      nothing is held.
   3. **The prompt.** The send is `terminal.send {terminal, text, enter:
      true, agentPrompt: true, client, waitSubmitMs: 8000}`. The request
      line carries `orchestrationRequestId`: a UUID-shaped digest of the
      session and Muster's operation. The same operation is therefore
      always the same key, also after a daemon restart. It goes only to a
      host that offers `terminal.prompt-delivery.v1`; without it, it is
      not sent.
   4. **The outcome**, by ADR 0340 section 15:
      - **sent**: `accepted`, `turn_started` among the stages, and
        observation `supported`;
      - **not sent**: `accepted: false` with nothing written; a refusal
        Orca marks `effectsApplied: false` or whose code is one of those
        known to come before any work; or a request that never reached
        Orca;
      - **unknown**: anything else. The prompt stays held and is never
        typed again.
   5. **A lookup.** It sends the same request with
      `orchestrationContractVersion: 2`, a request that cannot type. It
      goes only to a host that offers
      `orchestration.replay-only-retry.v1`; otherwise the lookup is not
      made. The terminal and text of a held prompt live in memory only.
      After a daemon restart a lookup answers "not shown", and the send
      stays with the operation ledger until the person releases or
      confirms it, as for every provider.
5. **What is not offered.** Approvals, questions, interrupt, model and
   effort are refused with "answer it there" or "stop it there". The
   state comes from `agent.list`:

   | Orca state | Muster state |
   | --- | --- |
   | `working` | Running |
   | `waiting`, `blocked` | WaitingApproval |
   | `done` | Idle |

   In 1.4.297 Codex's permission requests and questions set `waiting`.
   ADR 0340 section 15's table, read from 1.4.278, had mapped it to Idle.
6. **Detaching.** After a read that succeeded, a session that no terminal
   shows any more loses its controller and goes back to its provider's
   route. An Orca launch that exits or is replaced, and the switch
   turned off, detach it as they detach chats.
7. **Not-started refusals.** `rpc::Refusal::not_started` now also counts
   Orca's own `effectsApplied: false`, for chat changes as well. Orca's
   dispatcher sets it only before any effect.
8. **The ADR 0445 words.** For a session started from the command line,
   the words now name Orca's terminal as the one terminal Muster reaches,
   and the condition: while Orca runs it and Orca's control through
   Muster is turned on.

## Alternatives

- **ADR 0340 section 15's rows** (`orca-terminal:<id>` under `orca-ide`).
  They duplicate a conversation Muster already lists, show only Orca's
  last 100 entries, and leave the person to find which row to send to.
- **`agent.show` for the panes.** `agent.list` already gives the pane key
  of each row; one call fewer on every refresh.
- **Read the conversation id from the `agent_provider_id` refusal.** It is
  one call per session, parses English text, and names only Orca's id.
  The identity record is where Orca keeps the link.
- **`requireAgentStatus: "sendable"`.** Orca refuses it together with text
  and Enter. Sending the text and Enter separately loses the receipt.
- **`orchestration.send`.** It is mail between agents, not the person's
  prompt (ADR 0340 section 15).
- **Count `input_accepted` as sent.** Orca may hold the submit back, and
  the agent may be at a prompt of its own; section 15 already said no.
- **Type into Orca through Accessibility.** Ruled out by ADR 0340.
- **Take a thread away from a running Codex app's controller.** An
  unconfirmed send of that controller would lose its lookup.

## Consequences

- The reported case works with Orca running and the owner's switch on:
  the phone's prompt is typed into the Codex CLI's pane, and Muster calls
  it sent once Orca sees the turn start. With the switch off, or Orca
  not running, the ADR 0445 words remain.
- A prompt to an agent that is busy with a turn is unknown at first: the
  agent queues it, and Orca does not see a new turn start within eight
  seconds. The prompt stays held. The next send, or a lookup, asks Orca
  for the receipt again and finds it sent once the agent starts on it.
  The phone shows the send as unconfirmed until then.
- A short race remains between the checks and the prompt: the pane could
  change what it runs in those milliseconds. Orca's own permission guard
  still applies, and the receipt is bound to the terminal's process.
- A session open in two Orca panes is refused; send from Orca.
- Until Orca's hooks first identify an agent, the identity record does
  not exist and Orca is not asked for its agents.
- While the switch is on and the record exists, each refresh makes one
  `agent.list` call and one read of the record.
- Every Orca shape here comes from installed code. None of it has been
  confirmed against a running Orca.

## Verification

- Source tests (build Mac, macOS):
  - Unit tests in `muster-agent` for the scripted Orca socket and
    synthetic stores (`orca_ide::live::tests`):
    - `a_codex_cli_in_an_orca_terminal_takes_its_prompt_through_orca`: the
      thread moves to `Route::Plugin` after a read, its desktop precheck
      passes, and the send makes the reads and then one keyed prompt with
      the parameters above. An interrupt is refused.
    - `a_prompt_orca_did_not_see_start_is_held_and_its_receipt_asked_for_without_typing`:
      a receipt without `turn_started` is unknown. The same operation
      and another one are held. Once the receipt shows the turn, the
      replay-only lookup confirms it, the next prompt goes out, and each
      prompt is typed once.
    - `nothing_is_typed_into_a_pane_that_runs_another_agent_or_waits_for_an_approval`.
    - `an_orca_without_prompt_receipts_gets_nothing_typed`.
    - `a_closed_terminal_gives_the_thread_back_to_the_codex_app`: the
      controller detaches and the route returns. With the switch off,
      nothing is read.
    - `no_terminal_agent_is_asked_for_before_orca_identifies_one`.
  - Other `muster-agent` unit tests:
    - `orca_ide::identity::tests`: only a local, single, Codex or Claude
      link counts, and a newer record is refused.
    - `orca_ide::rpc::tests::a_terminal_prompt_is_keyed_on_the_request_line`,
      and the method table test, now with the terminal methods.
    - `route::tests::a_closed_app_is_named_and_a_terminal_session_is_told_which_terminal_muster_reaches`,
      and the ADR 0445 service test with the new words.
  - Results: `cargo test -p muster-agent`: library 887 passed, 5 ignored;
    `--test service` 19 passed, 1 ignored; every other test target
    passed. `cargo test -p musterd`: 353 passed, 9 ignored, none failed.
    `cargo clippy -p muster-agent -p musterd --tests` reports nothing in
    the changed files. Its one warning there,
    `service/projection.rs:241`, was already on `main`.
- Not run: Linux, Windows, Android and HarmonyOS checks. No shell or
  binding changed; the coordinator runs them per round.
- Running-instance acceptance, pending. On a Mac with Orca running and
  `com.stablyai.orca` in the owner's list:
  - run `codex` in an Orca terminal, wait for its first hook report, and
    send from the phone: expect the prompt in the pane and the send
    confirmed;
  - send while the agent is working: expect unconfirmed, then confirmed
    once the turn starts;
  - send while it waits for an approval: expect a refusal and nothing
    typed;
  - close the pane: expect the thread back on the Codex app's route;
  - repeat with `claude`;
  - check that `client.type: "desktop"` and the receipt fields behave as
    the installed code says.
