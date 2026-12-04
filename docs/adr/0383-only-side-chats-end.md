# ADR 0383: Only side chats end; side chats live under their parent

- Date: 2026-12-04
- Status: Accepted; device acceptance pending
- Related: partly supersedes [ADR 0215](0215-side-questions.md); [ADR 0366](0366-session-list-activity-and-client.md), [ADR 0102](0102-session-sections-hierarchy-search.md)

## Context

ADR 0215 made a side chat's End explicit and irreversible: "confirmed ended
sessions cannot receive new messages". Its implementation applied that rule to
every session. `side_chat::ended` was true whenever `state` or
`process_state` was `ended`, or the session was archived. For an ordinary App
session, `ended` is process evidence only. The app or worker process exited,
and the conversation can still be resumed. Such sessions showed "Session
ended · Read only", lost their composer and side chat button, and the host
refused the send before the delivery path could reattach them. Before ADR
0215 that path revived them.

ADR 0215 also projected side chats into the session list. The host appended
every journal child, and every Codex thread its parent attached
(`relationship = "sidechat"`), to the catalog. They nested under their parent
only when the parent was on the same page and no search was active. Otherwise
they became top-level rows, and Android's flat list always showed them as
rows. Users expect side chats only under their parent.

## Decision

Only a side chat ends. In `muster-agent`:

- `side_chat::ended` is true only for a journal child (`btw:` id) whose state
  or process state is `ended`, or that is archived.
- `side_chat::available` no longer refuses a parent whose process ended. A
  side question forks the parent through its native CLI and does not need the
  app process. It still refuses archived, read-only, non-Code, non-UUID and
  other-provider sessions.
- `side_chat::read_only_reason` is the one rule for refusing new messages.
  An ended side chat gives "This side chat has ended; its history is
  read-only". An archived session gives "This session is archived; its history
  is read-only". Anything else gives none.
- The host's `check_send_target` and the client's `intent_agent_send` both use
  it. An ordinary session whose process exited reaches the existing
  `prepare_native_request`/`ensure_native` path again, which reattaches it or
  returns that path's own accurate error.

`muster-app-core` derives the composer and display from the same rule:

- `composer_disabled_reason` is "Session ended · Read only" for an ended side
  chat, "Archived · Read only" for an archive, "Read only" for other read-only
  sessions (subagents), and empty otherwise. Voice input is offered only when
  it is empty. `can_create_side_chat` follows `available`.
- Ordinary sessions never display "ended". The list activity maps an exited
  ordinary session to the existing `idle` token with the hint "The session is
  not running; sending a message tries to resume it." The view model's chat
  session, its sub-sessions and subagents, and the flat list show `idle`
  instead of `ended` for any session that is not a side chat. Only these
  display projections change. Rust's own decisions (interrupt, approvals,
  completion, trace) keep reading the stored state, and `process_state`
  keeps the evidence.

Side chats live under their parent:

- `catalog::listed` excludes journal children and provider threads with
  `relationship = "sidechat"`, as well as archived sessions. `catalog::page`
  and `provider_page` filter by it. `list_locked` no longer appends journal
  rows and drops `sidechat` catalog rows. AgentList, search, the catalog
  watch and its continuation pages lose them together.
- The client applies `listed` as well (`visible_agents`, continuation pages,
  search results), so an older host's side chats stay out of the list. The
  open chat and its sub-sessions are reconciled with the page before that
  filter.
- `project_locked` still lists both kinds in the parent's `subsessions`. The
  side chat's own watch, `related_agent` navigation and the side chat reply
  (which opens the child directly) are unchanged. `family_link` no longer
  links `sidechat` rows; only Claude sub-sessions and forks nest in the list.

Shells stay thin. HarmonyOS showed a hard-coded "Subagent · Read only" from
`readOnly`; it now shows `composerDisabledReason`, with that text kept only as
a fallback. Android showed the composer regardless; it now shows the reason
in place of the composer, as Apple and Windows already do.

## Alternatives

- Keep `ended` for every session and only reword it. An exited process is not
  a finished conversation, and the host would still refuse the send that
  revives it.
- Drop the archived gate too, restoring the behavior before ADR 0215 exactly.
  Archived sessions are hidden from the list and frozen in the cloud; saying so
  is more accurate than a provider error after the attempt.
- Change the host's projected `state` to `idle`. Interrupt, approval, trace and
  process-state tests read that state, and older clients would lose evidence.
  Only display projections change.
- Hide side chats only on Android. The list, search and orphaned rows showed
  them on every platform.

## Consequences

- Sending to an ordinary session whose app or worker exited works again where
  the provider allows. When the app is not running or Accessibility is not
  granted, the delivery path's existing errors apply. A DeepSeek session whose
  app quit now fails in its dead link instead of the old "ended" message.
- A side chat is reached only from its parent's sub-sessions or its reply. A
  Codex attached thread whose parent is archived or not listed is no longer
  reachable from the list or search. That is an exception to "orphans remain
  visible" (ADR 0102) for side chats only.
- Older clients still show "ended" for ordinary sessions and keep side chats
  their older host lists. A new client hides side chats from any host, but an
  older host's group counts can still include them.
- ADR 0215's "confirmed ended sessions cannot receive new messages" now applies
  only to side chats, and its catalog projection is replaced by the parent's
  sub-sessions.

## Verification

- `cargo test -p muster-agent`: `side_chat` unit tests (only `btw:` children
  end, an exited parent still forks, both refusal reasons). The journal admits
  a parent with `process_state = ended` and refuses an archived one. Catalog
  pages and counts exclude journal children, orphans and attached Codex
  threads. `service.rs`: `list` and the catalog snapshot exclude both kinds,
  which remain the parent's sub-sessions; an archived Claude session's send
  is refused with the archive reason; a Claude Cloud session with a stopped
  worker (`ended`) still posts a prompt. `process_state.rs`: an exited
  native session passes `check_send_target` before reattachment.
- `cargo test -p muster-app-core`: ordinary sessions with exited processes
  keep the composer, side chat and voice, and admit both kinds of send. An
  ended side chat and an archive refuse both, with their own text. List,
  sections, flat list, continuation pages and search exclude side chats while
  the open chat's side chat is reconciled. Ordinary rows show `idle`, not
  `ended`.
- `cargo test -p musterd`: the side chat RPC test asserts the child is absent
  from AgentList but present in the parent's sub-sessions, and an ended child
  still refuses every send.
- Android `./gradlew :app:testDebugUnitTest` compiles the shell change.
  HarmonyOS host tests run under Node; ArkTS compilation needs DevEco tooling.
- Not verified on an installed device: resuming an exited Claude Code session
  that was started from a terminal through Claude.app, and each shell's
  composer and list rendering.
