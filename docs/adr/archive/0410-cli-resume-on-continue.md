# ADR 0410: Resume the provider conversation in every later CLI child

- Date: 2026-12-09
- Status: Superseded by [ADR 0008](../0008-native-cli-sessions.md) on 2026-12-18 (was: Accepted; source tests and live CLI checks recorded, installed-host acceptance pending; amended by [ADR 0540](0540-end-a-sessions-idle-process.md): there is still no idle reaper, and End process stops an idle child only when the person asks)
- Domain: cli-sessions
- Renumbered from 0397: origin/main already had ADRs 0396 to 0408 when this
  work started, so the coordinated sessions moved their numbers up by 13.
- Related: [Native CLI identities](0322-native-cli-provider-identities.md),
  [CatBoss CLI sessions](0336-catboss-cli-sessions.md),
  [Model and effort in the composer](0377-orca-style-composer-model-and-voice.md),
  [Only side chats end](0383-only-side-chats-end.md),
  [NATIVE_CLI.md](../../NATIVE_CLI.md)

## Context

A native CLI session (Claude Code over stream-json, Codex over
`app-server`) outlives its child process. The child exits, crashes, or goes
away with a daemon restart, and the next send starts a new one. That child
must continue the provider's own conversation, or the agent answers without
the context the user sees in Muster. The owner asked that continuing a CLI
session always resume it.

Every path that continues a session was audited. The journal
(`orca/sessions.db`) keeps the provider ID (`provider_id`) across exits,
crashes and restarts. Claude got `--resume <id>` and Codex `thread/resume`
whenever that ID was set. A model or effort change does not respawn either
CLI: Claude takes `set_model` and `apply_flag_settings` on the live child,
and Codex takes the choice with each `turn/start`. Both are journaled and
applied again to a new child. The permission mode is fixed when the session
is created and passed to every child. There is no idle reaper in the CLI
runtime. A CatBoss session's private profile
(`<journal>/catboss/<session>`) is stable, so its transcripts survive too.
Multica tasks resume through `muster-acp`'s own relay and are not part of this
runtime. Sessions found in provider history, or begun in a desktop app,
continue through that app. Transcript discovery never starts a CLI child for
them, so no `--resume` is involved.

The installed CLIs were checked directly (Claude Code 2.1.339, Codex CLI
0.174.0):

- `claude --print … --resume <id>` keeps the same session ID and its
  context. This held even when another process had the same session open, and
  with a different working directory. `--fork-session` gives a new ID.
  `--continue` takes the newest conversation in the directory, which is
  ambiguous when one directory holds several sessions. `--session-id <uuid>`
  starts a conversation under a chosen ID, and refuses an ID the CLI already
  has (`Session ID … is already in use`).
- In stream-json mode, Claude's `system/init` (which carries `session_id`)
  arrives only after the first user message, and again on every turn. The
  transcript is written with the first user message.
- Resuming an ID that has no transcript prints one `result` frame with
  `"subtype":"error_during_execution"`, `"num_turns":0` and
  `"startup_failure_reason":"resume_target_not_found"`, then exits 1 before
  answering `initialize`. Claude Code deletes transcripts after
  `cleanupPeriodDays` (30 by default), and `claude purge` deletes them on
  request. On one development host, a 48-day-old CLI session was in this
  state.
- Codex `thread/resume` keeps the thread ID. Unless asked otherwise, it returns
  every turn of the thread in one reply. `excludeTurns: true` returns the
  thread's metadata only. A thread with no saved rollout is refused with
  `-32600 no rollout found for thread id …`.

The gaps were:

1. Claude's ID was learned only from `system/init`. A child stopped between
   the first user message and that frame left a transcript with no
   journaled ID, so the next child started a new conversation.
2. A Claude conversation that the CLI no longer has could never be continued,
   and the failure was hidden. The startup `result` frame was journaled as a
   failed turn on every attempt, and the send failed as an unknown outcome
   ("do not resend automatically").
3. A Codex resume carried the whole thread in one JSON line. Muster bounds a
   line at 8 MiB and a request at 30 seconds, so a long thread could fail
   every resume once its child had exited.
4. A Codex thread with no saved rollout, in a session that had already
   answered, failed only with "CLI agent refused the request".
5. The child reader chose at random between reading output and noticing
   the child's exit. A frame written just before exiting could be lost.

## Decision

- **Claude conversations are named by Muster.** When a Claude session with
  no provider ID starts its first child, the runtime generates a version 4
  UUID and journals it as `provider_id` before spawning. It starts the child
  with `--session-id <uuid>`. Every later child gets `--resume <uuid>`, and
  the existing check that `system/init` reports the same ID still applies.
  Journals with an ID learned from `system/init` keep it and resume it as
  before.
- **A missing conversation is recognized, not journaled.** The transport
  consumes a Claude `result` frame with
  `startup_failure_reason == "resume_target_not_found"` and marks the
  child. It is not a turn and never reaches the journal. When that child's
  initialization fails, the runtime waits up to three seconds for its output
  to end and then decides:
  - If the session has no conversation journaled (no turn, and no message but
    the user's own), the conversation was named but never written. The
    runtime starts it again with `--session-id` under the same name. Nothing
    the CLI said is lost.
  - Otherwise the CLI's history is gone. The send is refused with
    `Unavailable`: "Claude Code no longer has this conversation's history, so
    it cannot be resumed; start a new session". The runtime never continues
    silently in a new provider conversation.
- **Codex resumes without its turns.** `thread/resume` sends
  `excludeTurns: true`. Muster reads only the thread ID, model, effort and
  service tier from the reply, and keeps its own journal. A refused resume
  in a session that has already answered is reported as `Unavailable`
  ("Codex could not resume this session's thread; its saved history may have
  been removed. Start a new session"). The existing rule stays: a thread
  that never had a turn is replaced.
- **Output is read before an exit.** The child reader's `select!` is
  `biased`, in this order: stop, read, exit. A child cannot exit while its
  output is unread, because it blocks once the pipe buffer is full. So every
  line it wrote is read before its exit ends the loop. A grandchild that
  keeps the pipe open still cannot hold the reader.

## Alternatives

- **Keep learning Claude's ID from `system/init`.** That leaves the window in
  gap 1. Muster's title and SDK-transcript binding would also wait for the
  first answer.
- **Look for Claude's transcript file before spawning.** That would copy
  Claude's storage layout (config directory, project path encoding, CatBoss
  profiles) into Muster. The CLI's own startup report is authoritative.
- **Continue in a new provider conversation when the history is gone.** The
  agent would act on the next message without the context the user sees.
  For a coding agent with write access, that is worse than a clear refusal.
- **`--fork-session` or `--continue`.** A fork changes the ID on every start,
  and `--continue` cannot tell two sessions in one directory apart.
- **Page Codex turns with `thread/turns/list`.** The runtime does not use the
  turns, so leaving them out is simpler.
- **Add a way to continue a provider-history or desktop-app conversation in a
  new CLI session** (a resume ID on create). This is a separate product
  capability. It touches the protocol, app-core and every shell, and it is
  out of scope here.

## Consequences

- Every later Claude or Codex child continues the same provider
  conversation. The Claude ID is journaled before the first message is
  sent.
- A Claude session that got no message before its child ended costs one
  extra short spawn (a refused `--resume`, then `--session-id`) the next time
  it starts.
- A session whose provider history was deleted can still be read in Muster,
  but it refuses sends with a reason instead of failing as an unknown outcome.
  The owner opens a new session to continue.
- Recognizing a lost Claude conversation needs a Claude Code that reports
  `startup_failure_reason`; 2.1.339 does. An older CLI that only writes the
  refusal to stderr behaves as before: the send fails as an unknown outcome.
- Codex resume replies no longer grow with the thread.

## Verification

- **Source tests (fixture).** `muster-agent` tests cover these cases:
  - A Claude session's first child starts with `--session-id <uuid>`, and the
    child after a restart starts with `--resume` and the same UUID
    (`rust_runtime_owns_both_cli_protocols_and_persists_sessions`).
  - A named conversation that never got a message is started again under its
    name, and no failed turn is journaled
    (`a_claude_conversation_that_never_got_a_message_starts_under_its_name`).
  - A conversation with answers whose history is gone is refused with the
    reason, and nothing is journaled
    (`a_claude_conversation_whose_history_is_gone_is_not_replaced`).
  - Codex `thread/resume` carries `excludeTurns: true`, and a refused resume
    after a conversation is reported as `Unavailable`
    (`an_unsaved_codex_thread_is_replaced_only_before_a_conversation`).

  The fixture models the verified CLI behavior: a transcript written with the
  first message, the startup refusal of a missing `--resume`, and the refusal
  of an existing `--session-id`.
- **macOS (m4mini, native).** `cargo test -p muster-agent --no-fail-fast`
  passed: 817 unit tests and every integration test, with 5 ignored.
  `cargo fmt -p muster-agent --check` passed. `cargo fmt --all --check` also
  reports pre-existing differences in `muster-app-core` and `musterd` files
  that this change does not touch.
- **Live CLIs, no inference (m4mini, Claude Code 2.1.339, Codex 0.174.0).**
  The ignored `installed_native_cli_handshakes_without_inference` and
  `installed_claude_resume_refusal_is_recognized_without_inference` tests
  passed. Against the real Claude Code, the runtime recognized the refusal of
  a missing conversation, started it again with `--session-id`, and refused
  the send once the session had an answer.
- **Live CLIs, with inference (development Mac, by hand).** The probes behind
  the Context section were run with the `haiku` model and Codex's default
  model. They covered `--resume` and `--fork-session` IDs and context,
  concurrent resume, resume from another directory, `--session-id` reuse, a
  missing ID, `--bare` with a private `CLAUDE_CONFIG_DIR`, and Codex
  `thread/resume` with and without `excludeTurns`. They ran the CLIs
  directly, not through a Muster build.
- **Linux CI steps (m4mini `muster-linux-build` container).**
  `scripts/check-layers.py`, `cargo clippy --workspace --tests` and
  `cargo clippy -p musterd -p muster-platform` passed. Their warnings are
  pre-existing and in other crates. `cargo test -p muster-agent` did not
  finish: the host's container service stopped during the run. Restarted
  from an ssh session, the service could not share the build volume, which
  the container needs (`Operation not permitted`). It must be restarted from
  a logged-in session on that host before the Linux tests can run again.
- **Not verified.** GitHub Actions is disabled for this repository, so no
  hosted CI ran. A signed installed host, and a phone sending to a resumed
  CLI session end to end, are still pending acceptance.
