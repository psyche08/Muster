# ADR 0413. Show the predicted next prompt for every agent source

- Date: 2026-12-09
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted; the Claude fork amended by [ADR 0536](0536-codex-desktop-workers-and-side-chats-that-say-why.md): it is not started for a transcript over 32 MiB or a session whose working folder is gone (`unavailable:too-large`, `unavailable:cwd-missing`))
- Domain: conversation-ui
- Renumbered from 0400 (that number was taken on main).
- Superseded in part by [0442](0442-read-claude-desktop-suggestion-before-forking.md)
  (Claude Desktop reads the app's own suggestion before forking).
- Related: [0341](0341-provider-registry-and-session-routes.md),
  [0375](0375-turn-usage-for-new-conversations.md), [APP_PROFILES.md](../../APP_PROFILES.md)
  ("Composer suggestions")

## Context

Codex Desktop and Claude Desktop can show a predicted next user message as gray
text in an empty composer. Muster mirrors it as
`AgentSession.composer_suggestion`, but users saw none:

- For a Codex Desktop thread stored in the paginated history
  (`threads.rollout_path` names `thread_history_1.sqlite`), Muster treated the
  SQLite file as a JSONL rollout. It never found a completed turn and never
  asked for a suggestion. Failures were logged only at debug level, so nothing
  showed why.
- Claude Desktop sessions were never predicted (`predicts` was Codex only).
- CLI sessions that Muster runs itself had no suggestion source, although both
  CLIs now offer one.
- Shells showed the suggestion as a separate line or button under the
  composer, not in the input box.

Neither desktop app keeps its suggestion on disk or in the Accessibility tree.
App-server 0.174 still rejects `thread/prediction/request` as not implemented.

## Decision

Muster gets a suggestion from the cheapest source each session type offers:

| Session | Source | When |
| --- | --- | --- |
| Codex Desktop, JSONL rollout | Ephemeral `thread/fork` with `path` and `lastTurnId`, one low-effort turn | Watched, newest turn completed |
| Codex Desktop, paginated history | Same fork by thread id and `lastTurnId`; the newest turn and its status come from `thread_turns` ordered by `rollout_ordinal` | Same |
| Claude Desktop | `claude --print --safe-mode --no-session-persistence --resume <id> --fork-session --tools ""`, no MCP, no slash commands | Watched, newest non-sidechain record is an assistant message that ended its turn |
| Codex CLI run by Muster | `thread/sample` on the session's own app-server, app-server 0.164.0-alpha.11 or later | Watched, after `turn/completed` with status `completed` |
| Claude CLI run by Muster | The CLI's own `prompt_suggestion` message, started with `--prompt-suggestions` | After each turn; paused with `set_prompt_suggestions_paused` while no client watches |

Invariants:

- A suggestion belongs to one turn. A newer turn, a send, or the process
  exiting drops it. It is hidden while the session runs or waits for approval.
- Forks and samples are never persisted and never write the source session.
  The Claude fork has no tools. The Codex sample's token usage is not added to
  the user's turn (ADR 0375 accounting stays per user turn).
- CatBoss routes get neither the Claude flag nor the Codex sample until a live
  check shows the gateway accepts them.
- `AgentSession.composer_suggestion_state` (field 32) explains an empty
  suggestion: `pending`, `ready`, `empty` or `unavailable:<class>`. The class
  is a fixed word (`fork`, `turn`, `sample`, `timeout`, `cli-missing`,
  `unsupported`, …). `muster agent-watch` prints it. Logs record the class at
  info level, never the suggestion text.
- `ChatView.composer_placeholder` is the suggestion when there is one, so every
  shell shows it as the input's placeholder. Tab in an empty composer, or a
  small **Use** control, copies it into the draft. Apple, Android, HarmonyOS and
  Windows implement both. Otherwise the placeholder is the provider app's own
  text, as before.
- An unknown Claude flag is not fatal: if the CLI fails to start with
  `--prompt-suggestions`, Muster starts it again without the flag and stops
  passing it for that daemon run.

## Alternatives

- **Read the desktop app's own ghost text.** It is drawn by a ProseMirror
  placeholder decoration and is not in the Accessibility tree or on disk. The
  existing Tab-based **Read suggestion** probe for Claude Code desktop stays as
  a manual fallback only; a passive Accessibility read is unproven on current
  app versions.
- **`thread/prediction/request`.** Not implemented by app-server 0.163 through
  0.174. Revisit when it is.
- **`thread/sample` for desktop Codex threads.** It needs the root thread loaded
  in the calling app-server; a second app-server cannot load it while the
  desktop app holds the writer. The ephemeral fork does not need that.
- **Mirror the user's unsent drafts (proposal, not implemented).** Codex keeps
  drafts in `.codex-global-state.sqlite` (`scope='atom'`, key
  `composer-prompt-drafts-v2`, entry `local:<threadId>`; Chat mode uses
  `chatgpt-conversation-prompt-drafts-v1/-v2`). Claude Desktop keeps them in
  its Local Storage leveldb under the `https://claude.ai` origin, key
  `composer-draft:epitaxy-local_<uuid>`. Orca's `terminal.read` returns
  `draft`. All are readable while the Mac is locked. This is unsent user text
  and the Claude side needs a leveldb reader dependency, so it is left for a
  separate decision. If built, it must cover watched sessions only, never be
  logged, and never be written to Muster's own stores.
- **Codex ambient suggestions.** `ambient-suggestions.json` entries matching the
  working directory could be offered as chips on new or empty threads. Not done
  here. The static English placeholder text is left to the localization work.

## Consequences

- Watched Codex Desktop threads in either storage form, and watched Claude
  Desktop sessions, show a suggestion after each completed turn. CLI sessions
  show the CLI's own suggestion without an extra process.
- Each desktop suggestion costs one low-effort model call on the user's
  account; a Claude fork also re-reads the session's context, which costs more
  than a Codex fork on long sessions. Calls run only while a client watches the
  session and at most once per completed turn. The Codex CLI sample costs one
  call per completed turn while watched. Claude CLI suggestions are produced by
  the CLI itself and are paused while unwatched.
- The wording may differ from what the desktop app shows.
- CLI sessions get a suggestion only for turns that end while a client watches
  them. Opening a CLI session that finished its turn while unwatched shows the
  normal placeholder until its next turn ends. Desktop sessions are predicted
  when first watched as well.
- A failure is now visible: the state says which step failed and the log line
  names the session and turn.
- Older Codex app-servers that do not know `lastTurnId` may ignore it; 0.174
  rejects an unknown turn id, which surfaces as `unavailable:fork`.

## Verification

Source and unit tests (m4mini, macOS):

- `muster-agent`: paginated-thread turn lookup from `thread_turns` (completed,
  in progress, interrupted, missing table); fork parameters with and without a
  rollout path; Claude fork via a fixture CLI that asserts no persistence and no
  tools; prediction states `ready`, `empty`, `unavailable:fork`; a watched
  Claude Desktop session gains and loses a suggestion as turns end and start; a
  Codex CLI session's sample is not counted as the user's turn; Claude
  `prompt_suggestion` handling; native CLI integration for both agents through
  the fixture CLI, including the pause request when unwatched; app-server
  version gate.
- `muster-app-core`: the placeholder is the suggestion, restored when running or
  read-only.

Live provider checks (outside the test suite, synthetic prompts only):

- Codex app-server 0.174.0-alpha.17: `thread/fork` by id with `lastTurnId`
  returned a distinct ephemeral fork and a JSON answer; an unknown turn id was
  rejected. `thread/sample` returned text with no extra turns or side
  notifications; `thread/prediction/request` is not implemented.
- Claude Code 2.1.339: `--prompt-suggestions` emitted `prompt_suggestion`
  after a turn, and `set_prompt_suggestions_paused` accepted a boolean.

Not verified: an installed daemon with real Codex Desktop and Claude Desktop
sessions, CatBoss routes, and the shells' Tab handling on devices. Android,
HarmonyOS and Windows shells were not built in this change unless the pull
request says otherwise.
