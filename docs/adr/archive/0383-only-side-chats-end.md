# ADR 0383: Only side chats end; side chats live under their parent

- Date: 2026-12-04
- Status: Superseded by [ADR 0007](../0007-native-desktop-sessions.md) on 2026-12-18 (was: Accepted; device acceptance pending)
- Domain: native-sessions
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

- `composer_disabled_reason` is "Side chat ended · Read only" for an ended
  side chat, "Archived · Read only" for an archive, "Read only" for other
  read-only sessions (subagents), and empty otherwise, except on an older
  host (below). Voice input is offered only when it is empty.
  `can_create_side_chat` follows `available` and also needs it empty.
- Ordinary sessions never display "ended". The list activity maps an exited
  ordinary session to the existing `idle` token with the hint "The session is
  not running; sending a message tries to resume it." The view model's chat
  session, its sub-sessions and subagents, and the flat list show `idle`
  instead of `ended` for any session that is not a side chat. Only these
  display projections change. Rust's own decisions (interrupt, approvals,
  completion, trace) keep reading the stored state, and `process_state`
  keeps the evidence.

Hosts say whether they resume an exited session. Hosts before this change
(1.3.0, 1.4.6) refuse a send to a session whose `state` or `process_state`
is `ended`, and refuse a side chat on such a parent. A client cannot tell
them apart by the session alone, so:

- musterd advertises `agent.send.exited.v1` (`muster_proto::AGENT_SEND_EXITED`)
  in `DeviceInfo.services` whenever it runs an agent service, on every
  platform.
- `render::host_resumes_exited` reads the host's last-known report
  (`render::host_services`, which keeps it through failed polls and
  reconnects, ADR 0384). A host whose report lacks the marker keeps the old
  gate for an ordinary session whose `state` or `process_state` is `ended`:
  the composer reason is "Not running · Update Muster on <device> to resume
  it" (the device name, or "the host" when it is unknown), with no voice
  input and no Side chat. `intent_agent_send` and creating a side chat refuse
  locally with that text. The row stays `idle`, but its hint is "Update
  Muster on the host to resume this session." rather than a promise to
  resume.
- A host this client has not heard from yet is taken to resume, and so are
  sessions on this device's own daemon, which is the same build. The host
  still decides every send; an older host's refusal then arrives as the
  send's error.
- The catalog row cache keys on the hosts' reports, so a report that arrives
  after the sessions updates their hints.

Side chats live under their parent:

- `catalog::listed` excludes journal children and provider threads with
  `relationship = "sidechat"`, as well as archived sessions. Only the paths
  that build a list a person sees filter by it: `catalog::page` and
  `provider_page`, `AgentService::catalog_snapshot` (the grouped AgentList and
  the catalog watch with its continuation pages), and musterd's
  `AgentVisibility::list` (the ungrouped AgentList and search).
- `AgentService::list` stays complete, journal rows and attached threads
  included, because lookups need them: musterd's `native_session` finds the
  session that owns an interaction when `AgentRespond` names none (`muster
  respond` sends none), `AgentChats.agent_working` counts a running attached
  thread, the AX selection resolves a session prefix, and native creation
  and the scheduler look sessions up as before.
- A side chat's activity shows on its parent's row. `descendant_activity`
  follows `sidechat` relations as well as `subagent` and `subsession`, so a
  Codex attached thread that is running or waiting for an approval raises its
  parent's `descendant_activity`, and a Muster journal side chat that is
  answering (`running`) raises its parent's. The client already folds
  `descendant_activity` into the row state.
- The client applies `listed` as well (`visible_agents`, continuation pages,
  search results), so an older host's side chats stay out of the list. The
  open chat and its sub-sessions are reconciled with the page before that
  filter.
- `project_locked` still lists both kinds in the parent's `subsessions`. The
  side chat's own watch, `related_agent` navigation and the side chat reply
  (which opens the child directly) are unchanged. `family_link` no longer
  links `sidechat` rows; only Claude sub-sessions and forks nest in the list.

Cloud sessions use `ended` for a turn's outcome, not for an exited process:
a Claude Cloud worker that failed or stopped, or a Codex Cloud task whose
latest turn failed or was cancelled. Their `process_state` stays `running`.
With the `ended` to `idle` display mapping alone they would look like a
healthy idle session. `cloud::RemoteSession` therefore carries the outcome
(`failed`, or `interrupted` for a stopped worker or a cancelled task) from
the listing and from Codex reads, and `project_cloud` sets
`last_turn_outcome` from it while the state is `ended`. The list shows "The
last turn failed." or "The last turn was interrupted." as it does for a
local session. The chat header keeps the `idle` mapping.

Shells stay thin. HarmonyOS showed a hard-coded "Subagent · Read only" from
`readOnly`; it now shows only `composerDisabledReason`, as Apple and Windows
do. Android showed the composer regardless; it now shows the reason in place
of the composer.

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
- Tell older hosts by `DeviceInfo.version`. Version strings differ between
  release channels and name no capability; clients already gate host
  features on `services` (ADR 0384's `agent.app.control.v1`).
- Filter side chats inside `AgentService::list`. Its internal callers then
  missed attached threads: `muster respond` could not find the session that
  owns an interaction, and `agent_working` ignored a running thread.
- Show cloud sessions' `ended` as it was. That reads as a finished
  conversation, the confusion this record removes; the turn's outcome is
  what the provider reported.

## Consequences

- Sending to an ordinary session whose app or worker exited works again where
  the provider allows. When the app is not running or Accessibility is not
  granted, the delivery path's existing errors apply. A DeepSeek session whose
  app quit now fails in its dead link instead of the old "ended" message.
- A side chat is reached only from its parent's sub-sessions or its reply. A
  Codex attached thread whose parent is archived or not listed is no longer
  reachable from the list or search. That is an exception to "orphans remain
  visible" (ADR 0102) for side chats only. While a side chat works or waits
  for an approval, its parent's row shows it, on a host with this change.
  The parent's own conversation does not: its indicator says "Subagents
  working", and a side chat is not a subagent, so the host leaves side chats
  out of the activity it sends with the conversation and keeps them in the
  activity of its list and sub-session rows.
- Lookups that are not lists are unaffected: the session that owns a pending
  interaction, `agent_working`, the AX selection prefix, native creation and
  the scheduler still see journal side chats and attached threads.
- A failed or stopped cloud turn shows as the last turn's outcome in the list
  ("failed" or "interrupted"); the chat header shows `idle`. A Codex Cloud
  task still takes no prompt, as before.
- Client and host versions:

  | Client | Host | Result |
  | --- | --- | --- |
  | This change | This change | An exited ordinary session is shown idle and resumes on send; Side chat is offered on it. Side chats are absent from the list, search and pages. |
  | This change | Older (1.3.0, 1.4.6) | The host lacks `agent.send.exited.v1`, so an exited ordinary session keeps the old gate: "Not running · Update Muster on <device> to resume it", no voice input or Side chat, and the list hint asks to update the host. The client filters the side chats that host still lists, but that host's group counts can still include them, and their activity is not shown on the parent row until the host is updated. |
  | This change | Not heard from yet | Taken to resume until its first DeviceInfo arrives. An older host refuses the send with its own "This session has ended" error. The client polls DeviceInfo only for desktop members, so an older server-kind host (`musterd --kind server`) is never heard from and stays in this row. |
  | Older | This change | The older client gates exited sessions itself and shows "ended", so it never sends to them. It receives no side chat rows; it reaches side chats through the parent's sub-sessions. It ignores the new service. |

- ADR 0215's "confirmed ended sessions cannot receive new messages" now applies
  only to side chats, and its catalog projection is replaced by the parent's
  sub-sessions.

## Verification

- `cargo test -p muster-agent`: `side_chat` unit tests (only `btw:` children
  end, an exited parent still forks, both refusal reasons). The journal admits
  a parent with `process_state = ended` and refuses an archived one. Catalog
  pages and counts exclude journal children, orphans and attached Codex
  threads. `side_chat::tests::an_answering_side_chat_shows_on_its_parents_row`:
  a running journal child raises its parent's `descendant_activity` while
  `list` still holds it. `cloud::tests::ended_cloud_turns_carry_their_outcome`
  maps failed, stopped and cancelled turns. `service.rs`: the catalog
  snapshot excludes both kinds, which remain the parent's sub-sessions, while
  `list` holds the parent, the attached thread and the journal child; an
  attached thread waiting for an approval raises the parent's
  `descendant_activity`, and scanning `list` for its interaction finds it as
  musterd's `native_session` does. An archived Claude session's send is
  refused with the archive reason; a Claude Cloud session with a stopped
  worker (`ended`) reports `last_turn_outcome = interrupted` and still posts
  a prompt. `process_state.rs`: an exited native session passes
  `check_send_target` before reattachment.
- `cargo test -p muster-app-core`: ordinary sessions with exited processes
  keep the composer, side chat and voice, and admit both kinds of send. An
  ended side chat ("Side chat ended · Read only") and an archive refuse both,
  with their own text. List, sections, flat list, continuation pages and
  search exclude side chats while the open chat's side chat is reconciled.
  Ordinary rows show `idle`, not `ended`.
  `an_exited_session_is_resumed_only_where_its_host_says_so`: on a host whose
  report lacks `agent.send.exited.v1` an exited session shows the update
  reason, offers no voice or Side chat, refuses both sends and side chat
  creation locally, and its row hint asks to update the host; a host not
  heard from, an updated host and this device's own daemon resume it. The
  list activity test covers both hints and a failed cloud turn; the catalog
  cache test refreshes rows when a host's report arrives.
- `cargo test -p musterd`: the side chat RPC test asserts the host advertises
  `agent.send.exited.v1`, the child is absent from AgentList but present in
  the parent's sub-sessions, and an ended child still refuses every send.
- Android `./gradlew :app:testDebugUnitTest` compiles the shell change.
  HarmonyOS host tests run under Node; ArkTS compilation needs DevEco tooling.
- Not verified: a new client against an installed 1.3.0 or 1.4.6 host.
- Not verified on an installed device: resuming an exited Claude Code session
  that was started from a terminal through Claude.app, and each shell's
  composer and list rendering.

### Paired desktop verification, 2026-12-04

In a paired Windows session the side question received a provider reply. Ending the child left the parent in the main catalog. The child was absent from the catalog and appeared as ended and read-only under its parent's detail watch.
