# ADR 0516: Find the Orca terminal of a CLI that Orca's record does not name by the CLI's process

- Date: 2026-12-16
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted; source tests verified against a scripted Orca, running-instance and installed-device acceptance pending)
- Domain: orca
- Related: [ADR 0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md)
  (the terminal route this extends),
  [ADR 0445](0445-refuse-with-the-cause-when-a-sessions-app-is-not-running.md)
  (the refusal a send got instead), [ADR 0502](0502-orca-control-always-on.md)
  (the Accessibility fallback, unchanged)

## Context

A problem report from a Mac running 1.9.0 showed every phone send to a
Codex CLI session refused with the ADR 0445 words: the Codex app is not
running, and Muster reaches a CLI only through Orca's terminals. The CLI
was in fact running in an Orca terminal. Before each refusal the daemon
logged `Terminal route: no local Orca identity for codex CLI`.

ADR 0446 binds a CLI session to an Orca terminal only through Orca's
identity record (`agent-hooks/agent-identities.db`). Orca's agent hooks
write that record when the CLI reports itself. Here the thread had no
`provider_links` row. The likely cause is that the hook never reached
Orca, for example because the CLI used another `CODEX_HOME` or another
`codex` build without Orca's hooks. That cannot be verified from the
report.

Without the record the session is not routed to Orca at all, so the
send fell through to the desktop app and was refused. The conversation
was nonetheless open in a pane Orca had started. Every process Orca
starts in a terminal carries the pane in its environment:

- `ORCA_PANE_KEY` and `ORCA_WORKTREE_ID` name the pane;
- `ORCA_AGENT_HOOK_ENDPOINT` lies in the data directory of the Orca that
  owns it.

A CLI started from that shell inherits all three.

## Decision

When a CLI session that Orca's record does not name is about to be
operated on, and Orca's runtime is live, the daemon looks for the CLI's
own process, and only accepts a single match.

### Finding the process

1. **Codex.** The process must hold the thread open: its rollout, or
   `thread-writer-locks/<thread>.lock` beside the `sessions` directory.
   The thread id must be a UUID before it becomes part of a path.
2. **Claude Code.** The process is the one whose
   `<config>/sessions/<pid>.json` names the session.
3. **The pane.** The process's environment must carry a non-empty
   `ORCA_PANE_KEY` and `ORCA_WORKTREE_ID`. Its `ORCA_AGENT_HOOK_ENDPOINT`
   must lie under the data directory of the Orca Muster is configured
   for.
4. **One match only.** Exactly one process of the current user must
   match. Several matches, such as a wrapper and the CLI it started,
   both holding the thread, bind nothing.

The environment is read through `KERN_PROCARGS2`, open files through
`proc_pidfdinfo(PROC_PIDFDVNODEPATHINFO)`, and the start time, process
group and terminal through `PROC_PIDTBSDINFO`
(`muster-platform/src/macos/terminal_process.rs`). Nothing is opened in
the other process and nothing is injected.

### Binding the session

The Orca bridge records the binding as *adopted*: the pane, the pid and
the pid's start time. It attaches the same `Terminal` controller that a
named session gets, so the route is the plugin route while the
controller is live.

Unlike ADR 0446, the session is not marked as Orca-owned in the
service's owner list. When the CLI goes away, the session returns to its
ordinary route.

### Before every prompt

1. Orca's `terminal.resolvePane` must name a connected terminal for the
   pane.
2. `terminal.agentStatus` must not be at an approval.
3. The process check runs last, so that only the send itself follows
   it. The process must:
   - still run with the same start time;
   - be the foreground process group of its terminal (`pbi_pgid ==
     e_tpgid`), so the text cannot reach the shell or another program;
   - still carry the same pane;
   - still hold the thread;
   - for Claude Code, still be named by the session registry.

   A failed check refuses the send with the reason, types nothing, and
   drops the binding.

Orca's `agentId` and `agent.read` questions are not asked: Orca knows no
agent session for this pane.

### Sending

The prompt goes out as in ADR 0446, as Orca's desktop client with
`agentPrompt`.

- **Orca sees an agent in the terminal.** Orca takes the prompt as an
  agent prompt and its receipt counts as before.
- **Orca does not see one** (`isRunningAgent` is false). Orca types the
  text as it is and then Return. A line break would then submit part of
  the message early, so multi-line text is refused with a reason before
  anything is typed.

### Confirming

A prompt Orca's receipt does not confirm is confirmed from the
conversation's own record: the receipt of the session's transcript
(`receipt::Receipt::for_session`), started before the send, waited on
for the normal submit wait, and read again on every Orca refresh.

Orca keeps no receipt of a prompt it typed as it was, so a replay
lookup is never sent for an adopted session. An unconfirmed prompt
blocks the next one with the existing "previous message unconfirmed"
answer and is never typed again.

### Letting go

The binding is dropped, and its controller detached, on any of these:

- the process exits or its pid is reused;
- another Orca launch serves the runtime;
- Orca's record now names the session, in which case ADR 0446's own
  binding takes over.

## Alternatives

- **Write the missing identity link into Orca's database.** That would
  be Muster writing another app's record. Orca's hooks would also
  disagree with it.
- **Type into the terminal through Accessibility** (ADR 0502). This
  needs Orca's window and its focus. ADR 0502 keeps that only for an
  Orca runtime that stopped answering.
- **Send without the foreground check, trusting the pane.** After the
  CLI exits, its pane is a shell, and a prompt typed there would run as
  a command. The check right before typing is the safety boundary.
- **Start Muster's own `codex app-server` and resume the thread.** That
  is the route for a thread nothing holds open. Here the CLI holds the
  thread's writer lock, and a second writer would race it.

## Consequences

- A CLI in an Orca terminal is reachable from the phone even when
  Orca's hooks did not record it.
- For a session Orca's record does not name, each operation also costs
  a scan of the user's processes' environments, and file listings for
  those carrying an Orca pane. Once the session is bound, it is not
  scanned again.
- Multi-line messages to a CLI that Orca does not recognize must be
  sent from the terminal.
- A prompt the CLI queues behind a running turn is confirmed when the
  turn starts. Until then the send answers that its outcome is unknown.

## Verification

- Source tests:
  - `muster-agent` `orca_ide::live::tests` (scripted Orca) covers:
    - send and rollout confirmation;
    - the foreground refusal typing nothing;
    - multi-line text refused only when Orca sees no agent;
    - an unconfirmed prompt never typed or replayed again;
    - an exited process letting go.
  - `muster-platform` `terminal_process` covers `KERN_PROCARGS2`
    parsing, this process's own environment and open files, and the
    pane accepted only from Orca's own data directory.
  - `musterd` `orca_pane` covers the Codex files held and the Claude
    configuration directory.
- Not yet verified: a signed build and an installed send from the phone
  to a Codex CLI in an Orca terminal whose thread has no identity link.
