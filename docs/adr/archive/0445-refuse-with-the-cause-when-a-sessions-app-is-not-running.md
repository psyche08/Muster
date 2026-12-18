# ADR 0445: Refuse with the cause when a session's desktop app is not running

- Date: 2026-12-10
- Status: Superseded by [ADR 0007](../0007-native-desktop-sessions.md) on 2026-12-18 (was: Accepted; source tests verified, installed-device acceptance pending.
  Decision 4 and the command-line words are amended by
  [ADR 0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md); the
  command-socket case of "no process" is superseded by
  [ADR 0447](0447-remove-catdesk-support.md); a Codex thread that no other
  process holds is continued by Muster instead of refused, by
  [ADR 0515](0515-continue-a-codex-thread-while-the-app-is-closed.md))
- Domain: native-sessions
- Related: [ADR 0212](0212-forced-mask-tiles-and-session-launch.md) (launch
  origin), [ADR 0340](0340-orca-app-provider.md) section 15 (Orca terminal
  agents), [ADR 0414](0414-align-accessibility-failures-with-orca-computer-use.md)
  (Accessibility failure wording), [ADR 0341](0341-provider-registry-and-session-routes.md)
  (session routes)

## Context

A problem report from a Mac running Muster 1.6.1 described a prompt sent
from the phone that never reached a Codex session. The session was a Codex
CLI running in a terminal pane of Orca.app. The phone showed only an error.

What happened, in order:

1. Muster lists every Codex thread it reads from the Codex home as a session
   of the Codex desktop app, whichever client started it. ADR 0212 kept
   threads started by the interactive Codex CLI on that route because the
   Codex app lists them. Its launch origin (`cli` here) is display-only.
2. The daemon admitted the send, took the Codex provider queue, and called
   `ensure_native`, which reaches a desktop app's session only through the
   app's window by Accessibility.
3. No Codex app process was running. `ensure_native` found the Codex profile,
   found no process for it, and fell through to the words it uses for any
   session it cannot find: "this session is not visible in its native app".
   Nothing was typed and nothing was recorded in the operation ledger.

The words named neither the missing app nor anything the person could do,
and the person was looking at the session live in a terminal, not in a
desktop app.

Muster has no route into that terminal. ADR 0340 section 15 designs
delivery to an Orca terminal agent through Orca's own `terminal.send`
prompt receipt, but it is not implemented: its decision 1 (whether Muster
may send as Orca's `desktop` client) belongs to the owner and is open, and
Orca is never driven through Accessibility. The Mac in the report kept no
Orca chat store either, so Muster did not read Orca at all.

`ensure_native` on `main` is the code 1.6.1 shipped, so `main` fails the
same way.

## Decision

1. When the session's provider has a driven desktop-app profile and no
   process of that app is running, `ensure_native` refuses with words from
   Shared Rust, `muster_agent::route::app_not_running(provider, launch)`,
   instead of the generic words:
   - any session: the app (by its catalog source name) is not running on
     this Mac, Muster reaches the provider's sessions only through it, open
     the session there and try again;
   - a session whose launch origin is `cli`: it was started from the
     command line, Muster reaches it only through the app, which is not
     running, and Muster cannot type into the provider's CLI running in a
     terminal, such as one in Orca; continue there, or open the session in
     the app and try again. (ADR 0446 changes these words: Muster reaches
     the CLI in an Orca terminal, through Orca, while Orca runs it and the
     owner's switch is on.)

   Both end with "Nothing was changed.", which is true: the refusal comes
   before the operation ledger, the attachments and any keystroke.

   "No process" is what `native_app::app_pids` already answers: no process
   runs the app's executable or, for an app found through its command
   socket (CatDesk), the socket does not answer. Nothing new is probed.
2. Routing does not change. The launch origin only chooses the words; it
   still grants and routes nothing (ADR 0212). A CLI-started Codex thread
   keeps going through the Codex app when the app runs.
3. A session whose provider has no driven profile keeps the generic words.
   That is what ADR 0340 records for an Orca session reaching
   `ax-select-session`.
4. Delivery into an Orca terminal pane is not decided here. It stays with
   ADR 0340 section 15 and its open decision 1. (Decided since by ADR
   0446: the owner said yes, and a session that runs in an Orca terminal
   takes Orca's route.)

## Alternatives

- **Start the Codex app and open the thread.** It changes the person's
  desktop without being asked. The thread would then run in two processes,
  the CLI in the terminal and the app, each appending its own turns to the
  same rollout, and the terminal would never show the prompt.
- **Resume the thread in Muster's own Codex CLI child.** The same two
  writers, and `ensure_native`'s rule is never to create an owned provider
  CLI when the desktop app is unavailable.
- **Refuse CLI-started Codex threads before any desktop lookup**, as
  Claude Code sessions absent from Claude.app's registry are. It would stop
  prompts that a running Codex app delivers today (ADR 0212).
- **Type into Orca's terminal through Accessibility.** ADR 0340 rules out
  driving Orca through Accessibility.
- **Deliver through Orca's `terminal.send` now.** It needs the owner's
  decision 1 of ADR 0340 section 15, and that section's decision 3 puts the
  read side first. It is a feature, not this fix.
- **Withhold Send in the catalog while the app is closed.** The catalog
  would need a live process watch per app, pushed to every client. The
  refusal carries the same information at the moment it matters.

## Consequences

- The person learns which app is missing and, for a terminal session, that
  Muster cannot reach the terminal. A prompt to a Codex CLI in an Orca
  terminal still does not arrive; that waits for ADR 0340 section 15.
- The phone still offers Send for such sessions, and the refusal arrives as
  an operation error, as before.
- Known limit, unchanged: a prompt sent to a CLI-started Codex thread
  while the Codex app runs is taken by the app's process. The CLI in the
  terminal does not show it.
- The words are English, like other daemon refusals. They get no ADR 0414
  recovery key: they are an `Unavailable` error, not an operation result.

## Verification

- Source tests (build Mac, macOS):
  - `muster-agent` unit test
    `route::tests::a_closed_app_is_named_and_a_terminal_session_says_muster_cannot_type_there`
    (renamed by ADR 0446 to
    `a_closed_app_is_named_and_a_terminal_session_is_told_which_terminal_muster_reaches`):
    the words for a `cli` session, for every other launch origin, for
    Claude, and `None` for a provider with no desktop app.
  - `muster-agent` service test
    `a_codex_thread_started_in_a_terminal_names_the_terminal_when_the_app_is_closed`:
    synthetic rollouts from the Codex CLI and the Codex app are listed as
    Codex sessions with launch origins `cli` and `desktop`, the CLI thread is
    not refused before the app lookup, and each gets its words.
  - Results: `muster-agent` `route::` 11 passed; `--test service` 19
    passed, 1 ignored (existing); `musterd` `--test provider_queue` 2
    passed and `--test send_status` 1 passed. `cargo clippy -p muster-agent
    -p musterd --all-targets` reports nothing in the changed files; its
    remaining warnings were already on `main`, and with `-D warnings` the
    existing one in `service/projection.rs` stops the build.
  - `musterd` builds with the change. The new branch of `ensure_native` is
    macOS-only and needs a real Codex app profile with no process; no
    automated test reaches it.
- Not run: Linux, Windows, Android and HarmonyOS checks (no shell or
  binding changes; the coordinator runs them per round).
- Installed-device acceptance, pending: on a Mac with the Codex app quit,
  run `codex` in a terminal (Orca's or another), send to that thread from
  the phone and expect the command-line words; with the Codex app running,
  expect the prompt delivered as before. Paired harness cases not run.
