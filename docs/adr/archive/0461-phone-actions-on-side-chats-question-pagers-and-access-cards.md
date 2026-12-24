# ADR 0461: Phone actions on side chats, question pagers and access cards

- Date: 2026-12-12
- Status: Superseded by [ADR 0020](../0020-mobile-apps.md) on 2026-12-18 (was: Accepted; source tests verified on macOS, device acceptance pending)
- Domain: mobile-apps
- Related: [ADR 0017](0017-claude-question-submit-activation.md),
  [ADR 0134](0134-activate-claude-next-and-back-by-keyboard-focus.md),
  [ADR 0383](0383-only-side-chats-end.md)

## Context

Three actions taken from the phone failed against desktop agent sessions.

1. **Codex: loading models and reading suggestions.** Both failed with
   "The desktop app's list cannot tell this session's row from the other".
   Codex Desktop starts a side conversation by forking the thread. The fork
   is marked `attached_thread` in its rollout's `session_meta` and
   `attached_thread_parent_id` in the `state_5.sqlite` registry, and it
   inherits the parent's thread name. The registry scan already catalogued
   it as relation `sidechat`, and ADR 0383 lists side chats only under their
   parent. Title uniqueness (`native_session_by_title`) still counted it as
   a second row with the same name. So the parent's title was not unique,
   no sidebar row could be named, and navigation refused. A rollout-only
   attached fork was not even marked `sidechat`.
2. **Claude: submitting a two-question card from page 2.** Submitting failed
   with "The first question page is not visible; no answer option was
   pressed". Before filling answers, Muster steps back to page 1 with the
   profile's `back` command. Claude's current card has no "Back" button.
   It steps back with a header pager: "Previous question", "N of M",
   "Next question". Its footer has "Skip" and a confirm button labelled
   "Next", or "Submit" on the last page. No back control matched, so the
   walk stopped. On page 1 the footer "Next" and the pager "Next question"
   both matched `next`, so that command was ambiguous too.
3. **Claude: the computer-use access request.** The phone showed "claude
   asks for permission" with only Deny. Claude's access card is a group
   named "Claude wants to use … on your computer" (or "… N apps …", or
   "… your computer"), not "Permission request:". With no named card,
   Muster fell back to the generic prompt. The card's allow buttons ("Allow
   for this session", short "Allow session", "Always allow"; a generic
   Claude card can also say "Allow for all tasks") were not approval
   labels, so only Deny was offered.

## Decision

- **A side chat never makes its parent's title ambiguous.** Title
  uniqueness counts only sessions with a row of their own: not hidden, and
  not relation `sidechat`. A rollout whose `session_meta` has
  `attached_thread: true` and a UUID `forked_from_id` gets that parent and
  relation `sidechat`. A compressed rollout read through the registry gets
  them from `attached_thread_parent_id` when that column exists. A
  subagent stays a subagent. A plain fork (no `attached_thread`) still has
  its own row and still counts. The side chat itself keeps its title but
  is never title-unique, so it is not navigated by title.
- **Question command labels are an ordered preference.** For `submit`,
  `next` and `back`, the first label that names any control inside the
  card decides: exactly one match is the command, more than one is
  ambiguous, and later labels are not tried. `back` gains "Previous
  question" and "上一题" after "Back". `next` keeps "Next" before "Next
  question", so the footer's confirm button wins over the pager arrow. A
  disabled match is still that command, reported as unavailable.
- **The permission card name is a prefix list.** The profile key
  `permission_card_prefix` becomes `permission_card_prefixes`, a list of
  nonempty strings. Claude lists "Permission request:" and "Claude wants
  to use ". A named group inside another named group belongs to the outer
  card. Two separate cards still withhold every decision.
- **The approval vocabulary names the access card's buttons.** Claude's
  `approve` set gains "Always allow", "Allow for this session", "Allow
  session", "Allow for all tasks", "Allow all tasks" and "Stay in
  background". Each still has to be enabled, inside the named card and
  inside the profile's approval scope. Codex uses its own vocabulary and is
  unchanged.

## Alternatives

- **Hide side chats from the catalog.** The phone can open a side chat by
  id and read its transcript, so it must stay listed. Only its title is
  excluded from uniqueness.
- **Name a row by title plus project or time.** The sidebar has no such
  column for a side chat, and the parent's title is already unique once
  the side chat is left out.
- **Navigate questions with the pager.** The footer confirm button is what
  records an answer, and ADR 0134 already presses it by focused Space. The
  pager is used only to step back.
- **Make every allow label a fixed button position.** Positions change with
  the card's options; names from the profile keep the check exact.

## Consequences

- Codex sessions with a side chat can be opened, load models and read
  suggestions from the phone again.
- Two-question Claude cards answer from any page.
- The phone shows the access card's heading and reason, with Deny and the
  card's allow buttons. Muster still never presses one without the user's
  choice on the phone.
- `docs/APP_PROFILES.md` documents `permission_card_prefixes` and the label
  order.
- Not verified: the label Claude uses on the last page when the host sets
  its own send-all label. If it is neither "Submit" nor a `submit` label,
  answering a final page reports the Submit button as unavailable.

## Verification

- Source tests (macOS, `cargo test -p muster-agent`):
  - `a_codex_side_chat_sharing_its_parents_name_leaves_the_parent_nameable`
    (registry side chat) and
    `only_an_attached_codex_fork_leaves_its_parents_title_unique` (rollout
    side chat versus plain fork) in `tests/service.rs`.
  - `claude_pager_steps_back_and_the_footer_next_is_the_command` in
    `ax_engine/question.rs`.
  - `computer_use_access_card_is_named_and_offers_its_allow_buttons` and
    `two_sibling_cards_stay_ambiguous_even_with_nested_names` in
    `native_approval.rs`.
- Lint: clippy with `-D warnings` and rustfmt for the changed crates.
- Device acceptance, left to the user because each step presses a button
  in a live session:
  1. On the phone, open a Codex session that has a side chat. Open the
     model picker, and read the suggestions. Both load without the "cannot
     tell this session's row" error.
  2. Ask a Claude Code session for a two-question `AskUserQuestion`. On the
     phone, choose answers on page 1 and page 2, and submit from page 2.
     Both answers reach the session.
  3. Have a Claude Code session call `request_access` for computer use. The
     phone shows the card's heading with Deny and "Allow for this session"
     (plus "Always allow" if the card shows it). Choosing one presses the
     same button on the desktop.
