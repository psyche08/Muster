# ADR 0005: Desktop Writers and Send Delivery

- Date: 2026-12-18
- Status: Accepted
- Domain: desktop-send
- Fact document: [DESKTOP_WRITERS.md](../DESKTOP_WRITERS.md)
- Related: [ADR 0004](0004-locked-use.md),
  [ADR 0006](0006-accessibility-control.md),
  [ADR 0007](0007-native-desktop-sessions.md),
  [ADR 0008](0008-native-cli-sessions.md),
  [ADR 0010](0010-conversation-view.md),
  [ADR 0011](0011-orca.md),
  [ADR 0012](0012-deepseek-harness.md),
  [ADR 0013](0013-agent-providers.md),
  [ADR 0019](0019-windows-app.md)

## Context

A prompt from a paired viewer to a Codex (ChatGPT app) or Claude desktop
session must reach the original conversation once, and the sender must
learn whether it arrived. Muster has several ways in: Accessibility (AX) on
macOS, UI Automation on Windows, the Codex app-server that the desktop app
already runs, Muster's own app-server child for a closed Codex app, and an app's own plugin. Each can fail
before or after it typed anything, and a second route after a possible
write could deliver the prompt twice.

The owner asked that prompts to a running desktop app go through AX by
default, that the app's own channels serve only as fallbacks, and that
Muster never start the Codex app.

This record consolidates the archived records listed under "Records it
replaces". The route decisions live in Shared Rust
(`muster_agent::route`); `native_operation` in
`musterd/src/handler.rs` applies them inside the provider queue and the
operation ledger.

## Decision

### 1. Route order

- **Plugin sessions.** A session driven through its app's plugin (DeepSeek
  Harness) takes the plugin only. No AX, input quiet or navigation (was
  0094; see [ADR 0012](0012-deepseek-harness.md)).
- **Orca terminal sessions** go to Orca's runtime, with one AX fallback
  when the runtime did not answer before anything was dispatched (see
  [ADR 0011](0011-orca.md)).
- **macOS, app running, Accessibility granted.** AX first
  (`route::send_takes_accessibility_first`, `agent_bridge::session_app_running`,
  read only). No IPC writer is resolved up front (was 0543).
- **macOS, Claude.** Direct AX with scoped AX Agent recovery only (§5).
- **macOS, Codex closed or no Accessibility.** The Codex app-server IPC
  writer, then Muster's own app-server child for a
  closed Codex app's thread, then AX. The IPC writer is looked up only
  while the platform reports the Accessibility permission granted (was
  0543, 0476, 0477, 0515).
- **Windows Codex.** The IPC writer, then UI Automation. Windows has no
  app-server child (was 0476, 0491, 0281).
- **Windows, Claude.** UI Automation on the app's own composer only (§8).
- **Muster never opens the Codex app.** No send route starts it, and
  native creation refuses a Codex session when no Codex app process runs
  (`route::creation_needs_running_app`). Claude.app may still be opened to
  create a Claude Code session (was 0543; see
  [ADR 0007](0007-native-desktop-sessions.md)).

### 2. Codex fallback after Accessibility

- AX falls back only when it could not reach the conversation and typed
  nothing: the error is Unavailable, NotFound, Busy, Timeout or Conflict
  during preparation, `control_guard` reports the delivery not started, and
  the console authorization still holds
  (`route::accessibility_send_falls_back`) (was 0543).
- The fallback stays in the same provider FIFO and ledger entry and tries
  the IPC writer. Without it, the AX error stands
  (was 0543).
- A failed AX submission, an unconfirmed earlier write, an unknown outcome,
  and an invalid or unauthorized request never fall back (was 0543, 0046).
- A prompt that fell back says so: "Accessibility could not reach the
  conversation. Muster used IPC." (`agents.ax_unreachable`) (was 0543).
- A route that is not AX carries an explanation when AX was used because the
  IPC writer was missing, with the discovery reason (was 0496).

### 3. Codex app-server IPC writer

- The writer joins an already loaded desktop thread over a private,
  same-user socket (AF_UNIX on both macOS and Windows, never TCP). It
  verifies the peer process as the signed Codex app before the handshake,
  then checks the exact thread id, desktop origin, loaded status and the
  direct-input flag (was 0476, 0491).
- One connection carries one ledgered send: one `turn/start`, or one
  `turn/steer` with the observed turn id, confirmed on the same connection.
  It never resumes, subscribes, changes the model or retries. A changed
  target or successor turn stops the send (was 0476).
- The opt-in relay `muster-codex-desktop --muster-ipc enable|status|disable`
  sets `CODEX_CLI_PATH` so the desktop's app-server listens on the private
  socket; macOS keeps it with a user LaunchAgent, Windows with a user
  environment variable. It recognizes only the observed Code runtime
  commands and passes the rest through (was 0491, 0495). When the private
  listener does not open, it runs the CLI with native stdio instead; once
  it has read the app's input it never does.
- A Mac launch requesting the bundled app tools or explicit Remote control
  always keeps native stdio, including the compact command. The helper execs
  the bundled CLI in place. No private listener, Remote setting changes or
  alternate identity checks. Existing verified managed IPC remains eligible
  for its loaded threads. A stdio-only app uses AX for prompts and approvals.
- The installed default Mac daemon retires the byte-exact legacy per-user
  login job and its matching override. A new helper requires explicit opt-in.
  Refuse symlinks and unknown jobs, preserve foreign environment values, and
  change only the graphical login domain. A background shell can see a
  different value from the desktop.
- Each eligible relay launch checks the bundled CLI first (handshake and a
  loaded-thread list); a failed check restores the ordinary stdio launch
  before any desktop input is read (was 0496).
- Discovery reasons are `NoSocket`, `Connection`, `Identity`, `Handshake`,
  `Initialize`, `Timeout`, `Thread` and `NotLoaded`. The launcher records
  `NativeDesktop` separately for intentional native startup. The ledger row opens
  before preparation, so a preparation failure is a durable rejection, not
  an unknown (was 0496, 0494).

### 4. Muster's own app-server child for a closed Codex app

- When no Codex app process runs and no other process holds the thread's
  writer lock, `.jsonl` or `.jsonl.zst`, Muster continues the thread in its
  own `codex app-server --listen stdio://` child: `thread/resume`
  (`threadId`, `excludeTurns`), then `turn/start`. It declines every
  approval and stops after `turn/completed` (was 0515).
- `route::closed_app_route` decides Unchanged, Resume, Busy or Held from
  `ClosedApp { provider, app_running, orca, resumed_turn, holders }`.
  Holders come from `lsof` with a 3 s limit. Holders that cannot be read,
  and an Orca thread, leave the route unchanged. A held thread or a resumed
  turn still running refuses the prompt before anything is sent, with words
  that say why (was 0515).
- macOS only. A lost or refused turn is unknown and never resent (was
  0515).

### 5. Claude Desktop composer

- A Claude Desktop Code prompt must arrive as input in the selected conversation.
  A peer envelope identifies another program as the speaker and cannot convey
  the user's decision. Disable that writer on every path, including idle workers,
  missing permission, unavailable windows and navigation failures.
- Use direct AX. Within that operation the AX Agent can help resolve a failed
  navigation, composer or button lookup once under the same identity and
  console checks. Once a press may have happened, only verify the original
  receipt. No automatic replay, session substitution, hooks or configuration edits.
- Legacy peer envelopes remain readable in their original session. They
  cannot confirm a new typed prompt. A worker registry read for End Process
  grants no message delivery capability.

### 6. Approvals

- On macOS, Codex command and file-change approvals are answered over the
  desktop's own app-server. One watcher connection subscribes to no thread; on
  `waitingOnApproval` it joins with `thread/resume` (`threadId`,
  `excludeTurns: true`), shows the card, and leaves with
  `thread/unsubscribe` once nothing is pending (was 0517). A Windows host
  runs no watcher and answers no approval: it takes prompts and answers to
  question cards only (§8), so it never shows an approval card nobody can
  answer.
- It answers accept, decline or cancel, once, and reports the answer only
  after `serverRequest/resolved` (or the thread leaving
  `waitingOnApproval`). The first answer wins, from the desktop or Muster
  (was 0517).
- It never answers permission requests, terminal input, managed human
  approvals, questions, elicitations, tool calls, sign-in or attestation.
  While one is pending, that thread's approvals stay with the desktop
  window. The AX card steps aside while IPC answers (was 0517).
- Claude Desktop Code approvals and question cards use AX on the original
  desktop card (was 0477, 0479; see
  [ADR 0006](0006-accessibility-control.md)).

### 7. Preconditions shared by every route

- The macOS Code and desktop Chat composers check the original 64 KiB
  byte limit before folding CRLF to LF for ordinary prompts. Draft checks
  and receipt matching use the same text. Structured replies stay exact.
  Other controls except tabs and line feeds still stop before any input.
- The foreground-window check runs only once the send is known to drive the
  app through AX. A Codex IPC or app-server child delivery needs none (was
  0509).
- A passed code-signature check of a desktop app launch is reused for 60 s,
  keyed by pid and launch time (was 0520).
- Every route keeps the provider FIFO, the desktop write guard and the
  ledger. A send to another host's session continues on the host that owns
  it; viewers hand off only the selected draft and reading position (was
  0475; see [ADR 0010](0010-conversation-view.md)).
- A renderer that is not ready, or a composer holding a different draft,
  refuses the send and says how to recover. A different existing draft is
  never overwritten, and such a refusal never leads to an automatic press,
  a send retry or a longer deadline. A missing Claude login needs the user
  to sign in. (was 0002)

### 8. Windows desktop apps through UI Automation

- The Codex adapter needs a fresh, exact thread identity before it types.
  It reads the conversation's Copy deeplink result from the verified Codex
  process, keeping and restoring the clipboard (`restorable_clipboard`, up
  to 128 MiB) and declining before the action when it cannot restore it. It
  waits up to 4 s for the selected thread to open, never overwrites an
  existing draft (it needs a blank composer), and stops on a changed target
  or on input in Codex. Only ordinary text in a Code session takes this path
  (was 0281, 0398).
- In the chat toolbar a marked conversation title identifies the menu
  even if another action expands. Multiple marked titles are ambiguous.
  Only a missing or collapsed menu before Copy can restart this lookup
  within the existing settling window. A title never proves thread identity.
- Windows offers a prompt for desktop app sessions, and for a Codex thread
  also the answers to its question cards (`request_user_input`). It does not
  advertise `agent.app.control.v1`; it advertises `agent.app.questions.v1`,
  which gives Codex threads `SEND_AND_QUESTIONS` and every other desktop app
  session `SEND_ONLY`. The daemon refuses other operations
  (`require_host_adapter`), so approvals, stop and the queue stay in the
  app; in Claude so do the answers to its question cards. Native thread creation on Windows is unsupported (was 0384).
- A question card is answered in the thread's own window, as the user would
  answer it: the window is the verified Codex process's, it shows the
  question's thread (the same identity check as a send), and every press
  needs the same window and process, no input in Codex since that check, and
  the same pending question as when the answer started. Muster waits for a
  pause before it looks at the question for the last time, so nothing waits
  between that look and the press. The question engine that answers
  cards on a Mac decides which controls answer which question; the composer
  bounds every card, and a window where no composer is found answers
  nothing. An answer field that holds other text is left as it is. Only
  Codex's own rollout record reports the question answered; when it does
  not show within the receipt budget the outcome is unknown and nothing is
  pressed again.
- A Claude Code session is proven by the page's address,
  `https://claude.ai/epitaxy/<id>`: the app's own list of conversations
  must name that id for this session, once, and is read again for every
  proof. A title is never evidence, and a session the list does not hold is
  refused before the window is touched. The proof is repeated in every look
  at the window: before the prompt is written, while the composer reads it
  back, and before Send is pressed.
- Which text box is Claude's composer and which button submits it is decided
  by the rules a Mac uses, in Shared Rust (`shown_controls`). UI Automation
  gives a control's name where a Mac gives its description, so the profile
  accepts both. A side chat's composer is not the session's, and a button
  inside a message is never its Send.
- The prompt must read back exactly before Send is pressed. Chromium leaves
  empty paragraphs out of the value it reports, so Claude's composer is
  compared paragraph by paragraph (`composer_lines`).
- A Claude session that is on screen already is not opened again.
  Otherwise the app's own link opens it. The link goes only to the package
  of the verified running app; Muster does not start the app.
- Both adapters read and write a page only while Chromium draws it, by the
  same steps (`windows/work.rs`, `windows/visit.rs`). When other windows
  cover the app completely, or the display is off, Chromium stops drawing:
  UI Automation keeps reporting the old page, and a prompt written then
  arrives unseen, so that it can be neither proven nor taken back. A
  composer that still reads empty even looks as if the prompt had been taken
  back. Chromium keeps the child window `Chrome_RenderWidgetHostHWND` over
  every page it draws. It normally takes it away from a covered page, but
  Claude's covered page may keep it and is not brought up to date all the
  same. So a page counts as drawn when that child window is shown and the
  windows above leave some part of the app's window free, by the frame that
  Windows draws (`DWMWA_EXTENDED_FRAME_BOUNDS`). Muster keeps an undrawn
  window on top of the others, without activating it, until the app took the
  prompt or the card its last press, and asks Windows for the display. A new
  order of windows is no event for Chromium, so Muster announces a change of
  the window. The window comes down again while Muster waits for a person to
  pause. A page that is undrawn before the write refuses the send with
  nothing written. A look during which the page stopped being drawn is
  repeated.
- A link and every action on a control activate the app's window. A link, a
  write, a menu and a press on a question card each wait, for up to 10 s,
  until nobody has typed or pointed on the PC for 250 ms, in any app; else
  nothing is written. Taking a prompt back waits for 2 s at most and then
  goes ahead. Right after each step the keyboard goes back to the window that
  a person used last, and in the end the app's window goes back below all
  that covered it. A person who gives the app the keyboard keeps it there,
  except within 1 s of a step: the app may only then be carrying that out.
  Windows may refuse to hand the keyboard back to a program in the background
  within its foreground lock timeout (200 s by default) of the last input;
  the app then stays in front and the log says so.
- Codex's title menu closes when another window gets the keyboard. The
  keyboard therefore stays with Codex from opening that menu until its link
  is copied, about 1 s, and input during that time stops the operation.
- Where a program in the background may not activate a window, UI Automation
  presses a key without a meaning first (`0xB9`). Windows counts it as input.
  Muster takes the last input on the PC for its own when one of its actions
  activated the window and that input came during the action.
- A prompt that was written, not sent and could not be taken back is told as
  such, because it stops the next send as a draft. So is one that typed text
  has joined: Muster leaves that composer as it is.
- A running Claude turn does not refuse a prompt: the app queues it and
  records that at once. A draft in the composer does, on Windows also for
  Claude: it is preserved and nothing is sent. So does a question card that
  waits for an answer.
- Local input stops an operation only while the app is in front: in Claude
  from the moment the composer is read, in Codex from the first proof of the
  thread. While another app has the keyboard, typing
  there cannot reach the composer, and UI Automation acts on the controls
  wherever the keyboard is.
- The button is checked again right before the press: still Send, still
  enabled, no input. A refusal there is a definite one. A prompt that was
  written and not sent is taken back, unless the composer holds anything else
  by then or shows another conversation.
- A file that a person attached in the composer without typing anything is
  not seen, on Windows as on a Mac: a prompt is then sent together with it.
- Each stage of a send is named in the log, and `muster debug ax-code`
  reports the adapter's view, `muster debug ax-code Claude` that of the
  Claude window (was 0384, 0398).

### 9. Ledger, receipts and duplicate suppression

- A send is recorded as pending before dispatch. An unknown outcome is
  never replayed, on the same route or another. `AgentSendStatus` reads the
  outcome without a console, a controller or a replay, also after a daemon
  restart (was 0046, 0094).
- Receipts come only from newly appended provider records of matching
  text in the registered session: a user record, a Claude prompt-queue
  acceptance or delivery, or a queued-item identity not in the baseline.
  Codex equal-label URL wrappers and hard breaks count as formatting;
  other edits do not. Turn-end records never prove loss (was 0061, 0063,
  0293).
- A working composer returning to Stop accepts a queued send; a disabled
  submit control is ignored; Codex Markdown escapes are decoded before
  matching (was 0292, 0409).
- A receipt that arrives after relock still settles the send (was 0045).
- An unconfirmed write blocks every later write to the same session. The
  user may confirm delivery (`AgentConfirmDelivered`, recorded separately
  as `user_confirmed`), retry with a fresh `op_id`, or ignore it with a
  dismissal token kept with the pending send (was 0061, 0068).
- A sent prompt stays as an `admitted_send` block at the conversation's
  tail, at most 8 per conversation. Compare the actual outgoing text,
  including a reviewed English translation, with the provider file.
  Codex also records it as a user_message event. A later user turn hides
  stale unconfirmed presentation even without a matching receipt. Preserve
  the ledger, draft, queue evidence and explicit release requirement (was 0048).
- A plugin operation binds the plugin's epoch, and its receipt is looked up
  read-only by `source.rpcId` (was 0094).

### 10. Accessibility send mechanics

- Native send scans are reused and control metadata is read in batches;
  scans are bounded, with a fast path for a visible controller (was 0027,
  0045).
- Every input is cleared before a submission; a confirmed-empty editor is
  waited for up to `CLEAR_DEADLINE` (2 s). Destroyed submit candidates are
  dropped (was 0055).
- Duplicate composers are scoped to the conversation's layout, and a
  preparation failure is recorded as such (was 0062).
- Input must be quiet before navigation (was 0046).

The detailed AX rules are in [ADR 0006](0006-accessibility-control.md).

## Alternatives

- **IPC or peer first on a running app.** That was the order before. The
  owner wants AX by default because it is what a person sees (was 0476,
  0477, reversed by 0543).
- **Fall back after a failed AX submission.** AX may have left a draft or
  pressed Send; a second route could deliver twice (was 0543).
- **Open the app for a prompt.** Starting ChatGPT.app on someone's Mac is
  not Muster's call (was 0543).
- **Hooks for Claude approvals.** Editing Claude's hook configuration
  changes the user's setup; AX on the card works without it (was 0478,
  replaced by 0479).
- **Resume or subscribe on the desktop's app-server to send.** It would
  change the desktop's view of the thread; joining a loaded thread does not
  (was 0476).
- **A TCP listener for the relay.** A local socket with a peer process check
  exposes nothing to the network (was 0491).

## Consequences

- A prompt to a running app may select the conversation on screen. The
  Codex fallback covers cases where AX could not start.
- The relay is opt-in and sets `CODEX_CLI_PATH` for everything launched in
  the user's environment. After Muster updates, the ChatGPT app must be
  reopened so the host recognizes the new relay (was 0491; see
  [ADR 0007](0007-native-desktop-sessions.md)).
- Claude Desktop sends require an accessible native window.
- Muster's own app-server child declines approvals, so a turn that needs one
  stops there (was 0515).
- Without the Accessibility permission the IPC writer is not consulted;
  the Codex app-server child still is (code reading of
  `native_operation`; unverified on a device).
- Windows Codex sessions offer prompts and answers to question cards, and
  Windows Claude Code sessions offer prompts; other operations stay in the
  app (was 0384).
- A Windows host older than its Claude adapter still offers a prompt for a
  Claude Code session and refuses it. Updating that host ends this.

## Verification

- Routes: `muster-agent/src/route.rs` tests
  (`a_prompt_takes_accessibility_first_and_falls_back_only_unsubmitted`,
  `only_a_running_codex_app_takes_a_new_session`,
  `a_closed_apps_thread_that_nothing_holds_is_continued_by_muster`,
  `a_held_thread_is_refused_with_words_that_say_who_holds_it`,
  `a_windows_host_offers_only_a_prompt_for_desktop_app_sessions`);
  `musterd/src/handler.rs` tests
  (`only_a_windows_build_limits_desktop_sessions_to_prompts`,
  `a_windows_host_refuses_all_but_a_prompt_and_says_what`).
- Windows question cards: `muster-agent/src/native_code_answer.rs` tests
  and `ax_engine/question.rs`
  (`a_window_snapshot_is_a_tree_bounded_by_either_composer`); on a device,
  `muster-platform/src/windows/code.rs`
  (`the_open_thread_reads_as_a_question_tree_bounded_by_its_composer`) and
  the question card counts of `muster debug ax-code`. The pause before a
  press and the end of the work: `native_code_answer.rs`
  (`a_question_answered_while_muster_waits_for_a_pause_gets_no_press`,
  `the_window_is_let_go_of_before_codex_records_the_answer`).
- Windows sends: `muster-agent/src/native_code_send.rs` tests, run for both
  apps (`a_claude_window_shows_the_conversations_composer_and_send`,
  `only_the_conversations_own_composer_takes_a_prompt`,
  `a_conversation_on_screen_is_not_opened_again_but_still_proven`,
  `a_composer_is_read_line_by_line_where_its_value_drops_blank_lines`,
  `a_send_button_that_changed_is_a_definite_refusal`,
  `an_earlier_prompt_of_the_same_words_confirms_nothing`,
  `a_prompt_that_stays_behind_is_told`);
  `muster-platform/src/windows/visit.rs`
  (`a_page_is_drawn_while_its_child_window_is_shown`,
  `a_covered_page_is_not_drawn_although_its_child_window_is_shown`,
  `a_part_that_no_window_covers_is_in_view`,
  `a_raised_window_goes_back_below_all_that_covered_it`,
  `a_window_left_on_top_by_a_killed_daemon_comes_down`,
  `the_keyboard_is_not_given_back_between_held_actions`,
  `only_input_made_up_for_an_action_is_not_a_persons`);
  `musterd/src/agent_bridge.rs`
  (`a_windows_host_has_an_adapter_for_what_it_offers`); on a device,
  `muster-platform/src/windows/claude_code.rs`
  (`the_open_session_reads_as_one_composer`,
  `a_written_prompt_is_ready_to_send_and_is_taken_back`) and the test of the
  latter name in `muster-platform/src/windows/code.rs`.
- Writers: `codex_writer.rs` (`sends_once_on_original_connection_without_resume`,
  `no_owner_or_unverified_peer_never_gets_a_prompt`), `codex_resume.rs`
  (`a_lost_or_refused_turn_is_unknown_and_never_resent`),
  `codex_approvals.rs`, `claude_peer.rs`.
- Receipts and the unconfirmed latch: `muster-agent/src/receipt.rs`,
  `unconfirmed.rs`, `native_send.rs`, `native_code_send.rs`;
  `musterd/tests/send_status.rs`, `unconfirmed.rs`, `provider_queue.rs`,
  `session_continuity.rs`; `muster-app-core/src/update/send_recovery.rs`
  and `admitted.rs`.
- Open acceptance: an installed, signed build on a paired Mac with Codex and
  Claude Desktop (AX first, the fallback notice, a closed Codex app's
  thread); the relay after a ChatGPT update; Windows Codex sends and
  question card answers after each Codex Store update; Windows Claude sends
  after each Claude update.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0027](archive/0027-native-send-scan-reuse.md) | Reuse native send scans and batch control metadata | In force: §10 |
| [0045](archive/0045-native-send-fast-path.md) | Bound native send scans and settle receipts after relocking | In force: §9, §10 |
| [0046](archive/0046-send-recovery-and-quiet-admission.md) | Recover send outcomes without replay and wait for quiet before navigation | In force: §9, §10 |
| [0048](archive/0048-admitted-send-acknowledgement.md) | Acknowledge a send against the conversation, not only its outcome | In force: §9 |
| [0055](archive/0055-clear-every-input-before-a-submission.md) | Clear every input before a submission, and hold a quiet cover | In force: §10; the cover part is in ADR 0004 |
| [0061](archive/0061-send-receipt-format-and-manual-resolution.md) | Provider URL formatting and explicit send resolution | In force: §9 |
| [0062](archive/0062-scoped-composers-and-send-preparation-outcomes.md) | Scope duplicate composers and record preparation failures | In force: §10 |
| [0063](archive/0063-queue-receipts-use-provider-text-matching.md) | Queue receipts use provider text matching | In force: §9 |
| [0068](archive/0068-send-retry-and-ignore.md) | Retry and ignore unconfirmed-send notices | In force: §9 |
| [0094](archive/0094-local-plugin-contract-and-receipt-recovery.md) | Bind local App plugin operations and recover send receipts | In force: §1, §9 |
| [0281](archive/0281-windows-codex-desktop-send.md) | Verify the Windows Codex thread before sending | In force: §8 |
| [0292](archive/0292-working-composer-queue-receipt.md) | Recognize a working composer's return to Stop as queue acceptance | In force: §9 |
| [0293](archive/0293-multiline-prompt-display-and-paginated-receipts.md) | Display Codex hard breaks and follow each thread's rollout for send receipts | In force: §9 |
| [0384](archive/0384-windows-codex-desktop-diagnosable-and-send-only.md) | Make the Windows Codex desktop adapter diagnosable and offer only what it supports | In force: §8 |
| [0398](archive/0398-windows-codex-desktop-send-calibration.md) | Calibrate the Windows Codex desktop send on a device | In force: §8 |
| [0409](archive/0409-working-turn-send-confirmation-sources.md) | Confirm working-turn Codex sends from the composer's controls and encoding | In force: §9 |
| [0475](archive/0475-session-continuity.md) | Continue a session on its owning host | In force: §7; handoff belongs with ADR 0010 |
| [0476](archive/0476-desktop-writer.md) | Send through the existing desktop thread owner | Amended by 0543: §1, §3 |
| [0477](archive/0477-claude-desktop-peer.md) | Continue a live Claude Desktop Code session from a paired viewer | Reversed: §5 |
| [0478](archive/0478-claude-desktop-callbacks.md) | Answer live Claude Desktop permission callbacks from a paired viewer | Reversed by 0479 |
| [0479](archive/0479-claude-without-hook-configuration.md) | Keep Claude desktop continuation independent of hook configuration | In force: §5, §6 |
| [0480](archive/0480-claude-peer-ax-fallback.md) | Fall back to Accessibility before Claude peer submission | Reversed: §5 |
| [0491](archive/0491-persistent-desktop-ipc.md) | Keep desktop Code IPC available across launches on Mac and Windows | In force: §3 |
| [0494](archive/0494-desktop-send-preparation.md) | Return a durable rejection when desktop send preparation fails | In force: §3 |
| [0495](archive/0495-bundled-app-tools.md) | Recognize the compact macOS desktop Code launch | In force: §3 |
| [0496](archive/0496-desktop-ipc-health.md) | Check desktop IPC on launch and explain native fallback | In force: §2, §3 |
| [0509](archive/0509-peer-sends-need-no-foreground-window.md) | A send through the Claude peer or app-server IPC needs no foreground window | Codex only: §7 |
| [0515](archive/0515-continue-a-codex-thread-while-the-app-is-closed.md) | Continue a Codex thread in Muster's own app-server child while the Codex app is closed | In force: §4 |
| [0517](archive/0517-answer-codex-desktop-approvals-over-ipc.md) | Answer Codex desktop approvals over the app-server IPC | In force: §6 |
| [0520](archive/0520-cache-an-app-launchs-signature-check.md) | Reuse a desktop app launch's passed signature check for a minute | In force: §7 |
| [0543](archive/0543-accessibility-first-for-desktop-prompts.md) | Accessibility first for desktop prompts, and never open the Codex app | In force: §1, §2 |

## Amendments

- 2026-12-27. The Codex adapter works in a covered ChatGPT window by the same
  steps as the Claude adapter (§8), which moved to `windows/work.rs`. It
  relied on its link to bring the app to the front. Measured on a PC with
  that adapter, a window over the whole screen and an own test thread:
  - The link does bring the app up, and a window that Windows may not
    activate is at least drawn. Behind an ordinary window and one that always
    stays on top every step of a send but the press worked, but the app kept
    the front afterwards.
  - When the other window came back right after the write, the prompt was
    reported as taken back and stayed in the composer, where it stops the
    next send as a draft.
  - When Windows did not let the app come to the front
    (`LockSetForegroundWindow`), the key that UI Automation presses counted
    as a person's input. The send was refused before the write, and the title
    menu stayed open.

  With the shared steps the prompt was written, proven, ready to send and
  taken back in each of these cases and from a minimized window, with the
  keyboard and the window order as before. One approved prompt was sent from
  behind another window; Codex recorded it within 5 s. An answer to a
  question card is not verified on a device: ChatGPT showed the question of
  `request_user_input_async` as text without options, because its turn had
  ended ([ADR 0006](0006-accessibility-control.md) §6), and the adapter
  refused it with nothing pressed. The press that a card uses did
  reach a button of the covered page. A display that is off, and the real
  foreground lock timeout instead of the call that locks it, are not tested.

  Repeating the Claude test found a covered page that kept its child window,
  in a maximized window of Claude 20.3155.1. The adapter took it for drawn:
  one prompt was reported as not written and appeared in the composer later,
  and another as kept after it had been taken back. A page now also has to be
  in view (§8). After that nine prompts of nine were ready to send within
  0.7 s and taken back, three each behind an ordinary window, behind one that
  always stays on top and with the foreground locked. What makes Claude keep
  the child window is not known; the same version took it away in the tests
  of the entry below.

- 2026-12-27. A Windows host sends to Claude Code sessions of the Claude
  desktop app (§1, §8). It offered the prompt before, but only Codex had an
  adapter, so every such send was refused with "this session is not visible
  in its native app" although the session was on screen. The order of steps,
  the write guard and the receipt are the ones Codex already had; they now
  take the app and its conversation instead of assuming Codex. On a PC with
  Claude 20.3155.1 the ignored device test opened a session, wrote prompts
  with blank lines, indentation and Unicode, found Send ready within 0.7 s
  and took every prompt back. The first version did this with Claude in
  view only. Behind another window it wrote a prompt that it could neither
  prove nor take back, so a page is now drawn first and the window order and
  the keyboard are put back (§8). The same test passes there too: nine
  prompts of nine behind an ordinary window and behind one that always stays
  on top, each with the keyboard and the window order as before. A display
  that is off and a foreground lock timeout other than 0 are not tested yet.

- 2026-12-27. Start the Codex CLI directly when the Windows relay cannot
  open its private listener, as the Mac relay already does (§3). The ChatGPT
  app otherwise had no app-server at all. Input that the listener may have
  read is never replayed. A failed listener on an installed PC still needs a
  device check.

- 2026-12-25. Account for the submitted text separately from a bilingual draft.
  Persist the preceding user turn to suppress stale notices across reopen.
  Verify new rollout evidence, turn progression and unknown-send recovery.

- 2026-12-24. Remove both Claude peer delivery paths to preserve the speaker.
  Check routing, legacy transcript reads, receipt rejection and paired native sends.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-23: Preserve native startup for app tools and Remote and retire
  the obsolete Mac login path. A private listener passed its IPC probe while
  the desktop rejected the native tools peer and Remote stayed disabled.
  A normal launch after removing the old override restored the tools and
  access to the same remote thread. Verification covers legacy migration,
  rollback, foreign jobs, launch arguments, socket probes and approvals.
  Repeat the paired thread check after desktop updates.
- 2026-12-20: A Windows host answers a Codex desktop thread's question cards
  (§8). Before, a Windows host offered only a prompt, so a paired client hid
  the card's choices and the user had to answer it at the PC. The host now
  advertises `agent.app.questions.v1` and answers through UI Automation with
  the same question engine as a Mac; approvals, stop and the queue are still
  refused. Verified by the unit tests listed under Verification; device
  acceptance on a Windows PC is listed under Open acceptance.
- 2026-12-21: Codex approvals over IPC are macOS only (§6). A Windows host
  started the approval watcher and compiled the IPC answer path, but
  `require_host_adapter` refuses every approval there before the queue
  (§8), so the path could not be reached and the watcher could publish
  cards no one could answer. The daemon now starts the watcher, and the
  agent routes and withdraws IPC approval cards, on macOS only. Verified
  with the `codex_approvals` and `host_adapter` tests on macOS, and a
  check-only build for Windows and Linux.

- 2026-12-23: A second expandable toolbar action made the Codex thread
  menu ambiguous. Prefer its title marker and preserve input interruptions
  while waiting for Copy (§8). Accept pasted CRLF in plain composer messages
  without relaxing control checks on replies (§7). Verified menu structure
  on Windows and tested synthetic toolbar and message cases. Paired sends
  on the changed build remain open.
