# ADR 0010: Conversation view

- Date: 2026-12-18
- Status: Accepted
- Domain: conversation-ui
- Fact document: [CONVERSATION_WORKBENCH.md](../CONVERSATION_WORKBENCH.md)
- Related: [ADR 0005](0005-desktop-writers.md), [ADR 0006](0006-accessibility-control.md),
  [ADR 0007](0007-native-desktop-sessions.md), [ADR 0008](0008-native-cli-sessions.md),
  [ADR 0009](0009-session-catalog.md), [ADR 0011](0011-orca.md),
  [ADR 0012](0012-deepseek-harness.md), [ADR 0013](0013-agent-providers.md),
  [ADR 0015](0015-terminals.md), [ADR 0020](0020-mobile-apps.md)

## Context

An opened session shows its conversation: prompts, the agent's work, its
answers, cards that wait for the person, and turn footers. Below it is the
composer. Every shell renders the same view, and long sessions hold
thousands of records, most of them tool calls. The view must stay readable
while history loads, keep the reader's place, and decide nothing in a shell
that Shared Rust can decide once.

This record consolidates the archived records listed under "Records it
replaces". It owns the timeline, the history window, the Apple transcript
lists, turn footers and progress, the composer, voice input, session chrome
and styles. The catalog and history sources are
[ADR 0009](0009-session-catalog.md). Prompt delivery is
[ADR 0005](0005-desktop-writers.md). Running a reviewed shell command from a
message is [ADR 0015](0015-terminals.md).

## Decision

The local settings editor preserves CLI policy with a distinct save action. Translation and speech choices remain independent.
The shared Rust core validates host choices and rejects stale handles.
Personal CLI models and managed selections are mutually exclusive.

### 1. Shared Rust owns the timeline

- **Blocks.** Shared Rust projects messages into stable timeline blocks:
  user messages, a turn's work, the final Markdown answer, cards and turn
  summaries. Shells render blocks and own only disclosure and viewport
  state. (was 0029, 0034)
- **Stable group ids.** Rust computes group identities from cached history
  before the visible window, so a Working or activity group keeps its id
  when earlier messages appear. (was 0034)
- **Visible work.** Recorded reasoning and individual tool rows show in a
  turn's work. A tool row's title is the provider's description, else a
  bounded excerpt of the command, path or query; the trace uses the same
  title. Full arguments and output stay in the row's details. Codex
  reasoning summaries and Claude's displayable thinking are read. (was 0197)
- **Work visibility.** Shared Rust stores separate local Working and
  Worked preferences, using completion of each group. New readers use
  By message type for both phases.
  Existing saved choices survive. Live steps can also form a compact list.
  Either phase can show only recorded issues. Completed reviews combine
  changed files with command outcomes. Optional counts on outline spans
  let the viewer summarize unloaded work without fetching tool arguments.
  Older spans retain a disclosure when the outcome is unknown.
  By message type (the existing Collapse commands wire value) opens the
  turn so visible outlines can request details. Persist seven local row
  preferences alongside the two phase choices. Direct has no disclosure.
  Expanded and Collapsed specify its initial state. Default to direct user
  prose, assistant prose and recorded reasoning across Codex, Claude and
  DSH. Keep reads expanded. Collapse searches, shell commands and other
  calls separately by default so repeated searches occupy one line.
  Store an independent local merge preference for reasoning, intermediate
  assistant updates, commands, searches, reads and other tools. Keep each
  step separate, group consecutive calls by type, or assign types to a
  shared disclosure. Use six stable slots for the six eligible types.
  Retain the original three IDs and assignments on upgrade. Keep editable
  names and heading formats independent of disclosure identity. Deleting
  a group returns just its members to separate display. A group can
  override the initial expansion preference. In Shared Rust, preview and
  render the same bounded format using the group name, localized type
  names, step counts and completion. Validate both conditional branches
  before storing a format. Keep preview drafts out of durable settings.
  Apply grouping only after pairing results and
  computing compact previews. A single step keeps its presentation.
  Preserve prompt, answer, turn, interaction, card and notice boundaries.
  Keep native work children flat with stable member IDs, a shared disclosure
  ID and a heading on the first member. A CLI run uses a top-level work
  heading. Keep tool details, translations and the original order intact. Keep the provider in the
  projected timeline cache key. Show all steps opens work, reasoning
  and tool groups. Final output only omits intermediate work, tool rows
  and usage footers. Keep user prompts, final replies, interactions,
  notices and the live activity marker. The presentation choice never
  edits history or trace data. (was 0032, 0352)
- **Disclosure choices.** A reader's choice is kept in a store owned by the
  conversation's list, keyed by the root block id, the disclosure kind and
  the component id. It survives cell reuse, updates and history insertion,
  and is released with the conversation. It is not saved to disk.
  (was 0031)
- **Images.** Rust resolves images that Claude, Codex and DeepSeek record,
  bounds their input and decoded size, and sends small JPEG previews in the
  history message. A DeepSeek object must match its recorded SHA-256. A
  Codex file reference must stay inside the session directory or a native
  clipboard capture. A transcript URL never starts a network request. A
  missing source leaves a readable description. Every shell, Windows
  included, shows the preview inline in its message. (was 0176)
- **Recorded events.** Model fallback, handoff and provider activity render
  as information. (was 0176)
- **Mermaid.** A complete top-level `mermaid` fence becomes a
  `MessagePart { kind: "mermaid" }` that is never executable. Shells that
  do not render it show it as code. Apple renders it offline in a hidden
  `WKWebView` that loads only a blank page under a deny-all
  Content-Security-Policy, with the bundled, digest-pinned Mermaid script,
  `securityLevel: 'strict'`, one render at a time, a 15 s timeout, and a
  cache by source, color scheme, width bucket and scale. A failed diagram
  shows its source. (was 0392)
- **Codex questions in place.** The transcript keeps a Codex question's
  structured options and call id, and Apple shows it where it was asked.
  Controls appear only while that call has a current pending interaction,
  matched by the provider item id. Answered or archived questions stay
  readable. (was 0302)
- **Claude wrap-up.** Shared Rust marks an optional Claude wrap-up with its
  existing card classifier. Apple shows it open: a subdued recap, the
  question and the provider's buttons in order. A button sends the existing
  question and option ids. (was 0174)

### 2. History window and turn pages

- **The outline.** `muster_proto::outline` defines a session's outline: the
  transcript with the work of each completed turn replaced by one `work`
  record (`work:<first record id>`). The record carries the span's first and
  last ids, its count, its end time and a SHA-256 over its records. A turn
  is complete once a later prompt or a turn summary follows it; the running
  turn is never collapsed. The outline and the timeline use one
  classification, so a collapsed turn and a loaded one render the same
  blocks with the same ids. (was 0160)
- **First display.** After a matching authorized State, a viewer may show
  cached history or a bounded recent Codex outline while the full viewer
  loads. Only the final response completes reconciliation or updates the
  durable history proof. Late or cancelled previews cannot overwrite it.
- **Turn pages.** `AgentMessagesRequest.turns` asks for outline pages: the
  last ten turns before `before_id`, at most `tail` records (200 when
  unset). A daemon that pages the outline sets `AgentMessagePage.outline`.
  A page without it, from an older daemon or Orca, keeps the client in
  record mode. (was 0160)
- **Work on demand.** A collapsed group whose work is not loaded is a
  `working` block with `details = "unloaded"`. Expanding it sends
  `AgentLoadWork`. Rust serves the work from memory, then the disk cache,
  then the daemon (`work_id`, `work_hash`), shows loading, then the rows or a
  retryable failure. A load that a new watch interrupts, as each activation
  of a desktop window starts one, is asked for again. A span over 2,000
  records loads its newest 2,000 and says how many steps it leaves out.
  Loaded work is cached by session, work id and span hash. (was 0160)
- **Live turns.** The watch streams every record. When a turn completes,
  the client collapses it with the same shared function and keeps its
  records as loaded work. (was 0160)
- **A window that grows.** The window starts at the latest ten turns. Load
  earlier and Load newer add ten turns, at most 200 records a step, and keep
  the other end where it was. A browsed window holds at most 1,000 records
  (`CHAT_HISTORY_LIMIT`); beyond it the end the reader moved away from is
  dropped. Jump to latest and an authoritative reset return to the tail.
  The window keeps an id anchor, so streaming never evicts what is being
  read. (was 0029, 0037, 0159, 0160)
- **Interactions are independent.** Pending cards and the composer stay
  available whatever part of history is shown. (was 0029)

### Desktop rendering experiment

Evaluate GPUI and GPUI Kit in a standalone desktop client. The goal is to
share conversation rendering on macOS, Windows and Linux while retaining
the native mobile clients. Keep native Markdown and input, with no WebView
fallback. Keep the experiment outside the shipping Cargo workspace so its
toolchain and dependencies stay local to this build.

Connect the desktop viewer to the installed daemon through AppCore socket
mode. Reuse the same projections, intents, draft receipt rules and navigation
as other shells. Keep its writable view cache separate and allow only one
writer. Deliver the newest complete view to GPUI without dropping outstanding
platform effect requests. Do not substitute success for an unavailable system
integration. Display a failed connection, discard stale projections before
retry and never resend an action on reconnect.

Use the viewer's AppCore work display projection in GPUI. Offer separate
styles for working and completed turns, seven row preferences and six merge assignments under
Conversations. A row edit replaces a complete record. Wait for the next
changed row projection before allowing another edit. Enable a heading
save only for an error-free preview matching the entire current draft.
Confirm removal separately and let AppCore detach the affected members.

Render a direct step without a toggle. Share a disclosure across siblings
with the same nonempty StepGroup ID and show its title once. A top-level
group uses its existing Working disclosure. Apply the same visibility
rules when requesting a pending translation after layout. Never infer
membership from the heading, tool name or proximity.

Keep GPUI desktop notifications opt-in and private. AppCore sends a typed
show or withdraw event to participating viewers in place of the text-bearing
Notify effect. The shell knows whether its window is active even when it
remains visible. Keep alert delivery separate from snapshot coalescing.
Retire a question with its host, session or mandatory interaction, and a
join with its network, administrator access or pending request. Only the
category and a fresh opaque tag may reach the notification center. A click
can raise the existing window once. It cannot switch context, approve a
request or submit a draft.

Use the current catalog offer and its opaque key for organization and
process actions. Dismiss a stale confirmation. Keep the transcript anchor
and draft when inspecting a trace, subagents or related sessions. Use
AppCore's turn boundaries and known duration flags. Open a recorded change
by its summary ID and recorded path. Only original Markdown in a matching
file-capable conversation may request file navigation through AppCore.
Translated prose has no actionable links. For pending history, report a
visible row after layout and check its owner and disclosure again. Bind
terminology edits to the same original message. The core owns translation
scheduling and glossary scope.

Display only bounded raster bytes from the projected message or file.
Use the original message ID, image index, supplied source digest and fallback
thumbnail with OpenFile. Leave retrieval and verification to AppCore.
Decode one frame off the UI thread. Drop stale results on file changes and
release the previous rendered image. Never load a URL or arbitrary disk
path from the transcript.

Use the default audio devices through CPAL and rodio in the GPUI shell.
Keep one capture in memory and require a separate Transcribe action. Bind
the worker to the current editor and retire it on focus loss, session change
or disconnect. Leave route selection, transcript acceptance, chargeable
requests and the choice of prose for playback in Shared Rust. Use system
speech APIs only for the effects AppCore requests. On macOS require a bundle
with the microphone and speech recognition usage strings before recording.

Keep synthetic history available through an explicit samples option for
repeatable layout checks. Those samples open no connection. The live
experiment does not change any installed client's release or update path.

### 3. Apple transcript lists

- **Recycled rows.** iOS uses `UICollectionView` and macOS
  `NSCollectionView`, hosting the same SwiftUI blocks. The current
  interaction host is retained separately, so unsent selections survive
  scrolling. The opened conversation pane stays mounted across tabs and is
  released when the conversation closes. (was 0030, 0034, 0037)
- **Earlier history near the top.** When the reader scrolls within 160 pt of
  the top, the list asks for one earlier page, at most once per gesture.
  Layout, tab restoration and incoming updates never page. The explicit
  button stays for retry and accessibility. (was 0037, 0041)
- **Geometry.** macOS measures each row at its displayed width and handles
  scroll-wheel events at the scroll view, phase-less wheels included. It
  caches a recycled item's height at its width and measures again on a
  content, reuse, attachment, intrinsic-size or width change. (was 0041,
  0139)
- **Long turns.** On macOS lay out the children of large expanded work
  groups as reusable rows under their original disclosure path. Pin the
  header across a toggle. Invalidate the changed row's preferred height
  when SwiftUI content grows. At the end of a scroll, check the visible
  area for unmounted edge rows before the delayed diagnostic pass.
  Reconcile a settled blank or displaced
  viewport once per incident using the existing snapshot and anchors,
  without loading history. Keep the interaction host and disclosure store.
- **One reading-anchor policy on both platforms.** The anchors are the
  visible rows in order with their screen offsets, rows starting at or below
  the top first. A projection change is a geometry transaction, reconciled
  synchronously and not suppressed during a gesture. An offset the
  controller never saw is the new reading position and is adopted. No
  layout callback requests history. (was 0042, 0047)
- **Live rows in place.** When a visible row's identity survives a content
  update, its hosted view stays attached. A structural snapshot is applied
  only when rows are added, removed or reordered. (was 0365)
- **Opening** a conversation starts at its latest content. A latest button
  resumes following after the reader scrolls away. (was 0030; fact
  document)

### 4. Turn footers and progress

- **One accounting.** Every finished turn ends with a `turn_summary`: time,
  model, input and output tokens, cache hit percentage and an estimated USD
  cost. Prices and their rules are [ADR 0013](0013-agent-providers.md).
  (was 0375)
- **Paginated Codex threads** read usage from the rollout bound to the
  thread, incrementally from a byte offset, and place each finished turn's
  footer after that turn's last item. A turn the rollout does not describe
  has no footer. (was 0375)
- **CLI sessions** store usage in the journal with the turn boundary,
  priced per request. Codex counts each `thread/tokenUsage/updated` for its
  own thread once. Claude prices each response at `result`, 1-hour cache
  writes at their own rate; result totals stand in only when exact.
  (was 0375)
- **No cache expiry row.** The Apple footer shows no cache expiry. The
  metadata stays on the wire for compatibility. (was 0032)
- **Working progress.** `AgentSession.turn_progress` carries the running
  turn's start, output tokens and whether a count is known, only while the
  session runs or waits for approval. Rust puts `ChatTurnProgress` on one
  block, the running Working group or the live marker, with a token label
  such as "3.4k tokens". Shells add a stopwatch since the start, drawn as
  `title · tokens · clock`; on Apple it is system timer text, so a tick
  re-measures nothing. Output tokens are the measure. (was 0411)
- **Waiting is not working.** "Needs you" and "Subagents need attention"
  markers are complete and do not spin. (was 0411)

### 5. Composer

- **Return.** On the Mac, Return sends and Shift+Return inserts a newline
  through the text view's own command. Marked text belongs to the input
  method, so confirming Chinese input never sends. Command+Return still
  sends. (was 0069)
- **Toolbar.** One toolbar below the editor, in this order on macOS and iOS:
  attach, side chat, model menu, effort menu, microphone, Send or Stop. On a
  phone the effort sits inside the model menu. (was 0377)
- **Model and effort.** `ChatView` carries `current_model`,
  `current_effort` and `model_editable`. The menu names the model whenever
  Rust knows it, from the read options or the transcript's last turn. A CLI
  session's options load when its chat opens, only while its CLI child is
  running; any session loads them when the person opens the menu. An app
  session never reads options unasked, because a read may drive the app or
  need Locked Use. CLI model and effort choices are
  [ADR 0008](0008-native-cli-sessions.md). (was 0377)
- **Suggestions.** `ChatView.composer_placeholder` is the predicted next
  prompt when there is one, else the app's own placeholder. Tab in an empty
  composer, or a small Use control, copies it into the draft. A suggestion
  belongs to one turn and is hidden while the session runs. Read suggestion
  reuses an available suggestion because native Tab consumes the app's
  ghost text. Ignore late results after a change of turn or access.
  `composer_suggestion_state` explains an empty one (`pending`, `ready`,
  `empty`, `unavailable:<class>`). Sources per session type are in the fact
  document; how a desktop suggestion is obtained is
  [ADR 0007](0007-native-desktop-sessions.md). (was 0413)
- **Queued messages.** A queued message offers `Send now` and `Delete` when
  the provider can do them (`queue::Action`). Claude's queue is replayed
  by priority: a dequeue retires the oldest slot of the most urgent
  priority, a Send now is recognized as a requeue, and a remove retires the
  slot with its text. A delete is confirmed when no queue item carries the
  message any more; a Claude delete needs an empty composer and clears only
  the exact returned text. Codex paginated threads are matched to an open
  rollout by the UUID in its file name for runtime state. (was 0158)
- **Drafts.** Apple editors keep keystrokes in the native buffer and hand
  it to Rust with the next action (`ComposerAction`). Only a matching
  Applied or Duplicate receipt clears a sent draft. (fact document)

### 5a. Gateway routes and bilingual translation

The viewer stores its translation engine, display mode, reply exclusion,
reply target and draft target separately from the per-session switch.
The native Apple viewers expose these preferences in Agent. GPUI desktop
viewers expose them under Models & translation. Each GPUI edit changes
one field in AppCore. A second click based on an older view must never
restore a previous translation route. Zero values retain the
original directions. Changing reply preferences invalidates the previous
output and its queue without cancelling a pending draft. A new draft
target cancels pending draft translations and preserves input for review.
Direction changes clear terminology history. Preserve the existing host gateway and bilingual
comparison by default on all desktops. Apple viewers, including GPUI on
Mac, may explicitly select the system
translator on iOS 18 or macOS 15 and later. A local selection works without
a configured gateway and never falls back to one. Switching engines cancels
outstanding translations and discards their context. Changing presentation
reuses the current result without another translation.

Shared Rust prepares ordered prose segments for the system translator and
retains literals, inline links, emphasis delimiters and line boundaries.
Discard extra full stops supplied at the ends of fragments before restoring
source punctuation. A typed shell effect runs Apple's English
and Simplified Chinese language pair in the requested direction. The app
root owns this task so recycling a row cannot cancel the translation. In
GPUI, bind each native job to its window and AppCore connection. Revoke
callbacks on cancellation and ignore queued results from an old connection
even if a new job reuses its effect ID. The OS may offer language downloads.
Validate the returned direction, segment
count and content before restoring the original structure. On failure
retain the draft and show the error. System results exist only in the
current viewer state. Only the host gateway uses the persistent cache,
model review and glossary. Sending still requires ordinary admission.

The desktop owner configures independent AX, translation, ASR and TTS
routes on the host computer, a Mac or a Windows PC. One record holds
profiles, keys, glossary and a random revision: a Keychain item on a Mac, a
sealed file on Windows ([ADR 0019](0019-windows-app.md) §8). Only the local
editor sees nonsecret settings. Changing the root requires a new key. HTTPS
or loopback only, no redirects; certificates are checked against the
system's own trust. A record that cannot be read stops the services and
every save until the owner clears it. After a refused save the Windows
editor reads the settings once more, so an older revision cannot block every
later save; it keeps an edited draft and asks for a reload. The Apple form
would replace the edits, so it reads them when it is opened again.
Translation may select an ordered Chat group under [ADR 0033](0033-model-gateway.md).
The group alias is local. Review uses the successful generating member.
Bypass persistent cache for groups so failover cannot mix translations.
Only group members may use the dedicated paired-device transport.
Direct speech, direct translation and native translation retain their contracts.

For speech only, the normalized official DeepSeek API root selects
model-free ASR and TTS tools. Use multipart file input and WAV output,
with stella or tide selected on the host. Custom roots keep the OpenAI
protocol. Never choose a destination from a model or display name.
Only a Mac runs the AX agent, so the AX route does nothing on Windows.
AX uses the host's separate admission and proxy rules ([ADR 0024](0024-add-ons.md)).

A Codex or Claude viewer queries the selected host for three service
flags and the revision when opening a conversation or choosing a new
session. Cache by network, host and provider. Ignore obsolete replies.
Remote calls require current Agent control for that provider on every
request ([ADR 0003](0003-identity-and-access.md)). The host chooses the
service and checks its revision before processing any payload. A remote
caller cannot read or change the configuration. An unavailable route
never redirects to a controller gateway. A host whose daemon predates the
gateways has none, so drafts go to it as they are; a host that could not be
asked stops them. The viewer keeps drafts on
failed translation. A separate send still requires ordinary admission.

On macOS and iOS, read-aloud uses system voices when no TTS route is
selected. The device can synthesize a reply locally. Shared Rust validates
the visible assistant message, selects its text and groups Chinese and
English into ordered runs. The Apple shell maps each locale to a system
voice and queues the utterances. A new request replaces playback. Missing
voices fail locally. An explicit TTS gateway keeps its existing behavior
and never falls back to a second provider on error.

Shared Rust gives each open Codex, Claude or DSH conversation an independent
in-memory translation history scoped to its history key, device, provider
and session. Translation is opt-in because user and assistant prose, recent
translation pairs and terminology go to the selected service. Drafts default
to Chinese prose translated into English. Alternatively translate drafts
to Simplified Chinese. Preserve the original draft and receipt semantics
and never send the source on translation failure. Discard stale draft
results after navigation, draft or route changes. Both first prompts and
follow-ups use the same draft rule. Replies and reasoning default to
Simplified Chinese and may target English. Their optional excluded
language applies to automatic, manual and history processing only for
incoming content. Separate operations `TRANSLATE_TO_CHINESE` and
`TRANSLATE_TO_ENGLISH` keep reply translations display-only. Shared
Rust selects prose before either engine is called. Check mixed lines
and table cells at sentence boundaries outside inline code. Treat Han
prose with embedded Latin names as Chinese, while kana and Hangul
distinguish Japanese and Korean. Skip sentences already in the target
language. Drop superseded work when a streaming update makes the
sentence ineligible. Include provider-recorded reasoning prose
under the same rules. Exclude questions, tools and decisions. A visible
row outside the bounded live scan can request translation by ID. Resolve
it against loaded source records in the selected session, deduplicate
work and use the selected engine. A separate bounded list of visible
IDs gives these records priority after a manual refresh even when the
live queue is full. Revalidate them before translating. Retry transient
host capability lookup failures and expose reconnect on failure.
Keep turn actions on final answers.

Pair each paragraph with its translation underneath. Keep the original
local draft above the actual submitted user message when it can
be matched to that turn. Keep the provider's original reply above the
selected translation. Translation only replaces completed reply paragraphs
and tables when the result is available. Preserve the submitted user
message and fall back to source wherever a result is missing. Render
translations as display-only Markdown with URL opening disabled. Never
derive commands, executable diagrams or attachments from a translation.
Raw mode shows the complete unparsed text in the selected languages.
Shared Rust excludes fenced and indented code and recognizable command
lines from the translation request and history, and restores inline code
from ordered placeholders. This preserves command bytes and execution
handles across language changes. Only an explicit read-aloud action
calls TTS. Shared Rust exposes the action row once under the last
top-level assistant answer in a finished turn. Keep inline translations
inside work and streaming messages without controls. The Apple viewer
uses labeled icon buttons and places term editing under More actions.
Local term edits update the host glossary. Remote edits add an
example only to the current conversation's in-memory translation history.

The Apple new-session form and the conversation expose Auto-translate.
In a Mac session the switch shares the Read suggestion row and remains
visible during editing. On iOS the conversation actions menu owns the
toggle, including when the composer is read-only. Mobile model and
effort choices stay in the composer to avoid a duplicate menu entry.
Shared Rust stores a local preference per network, device, provider and
session. A configured translator defaults on for Codex, Claude and DSH desktop
sessions. Their native CLI sessions require explicit opt-in because their
transcripts were previously excluded. A disabled switch drops pending
translation results, local translated rows and context. The switch remains
visible but unavailable if the selected engine is unavailable. A first prompt has
no session yet. Use an empty translation history and attach the first pair
only to the confirmed session ID ([ADR 0007](0007-native-desktop-sessions.md)).

Both gateway directions use ordered source segments. The model receives
source, terminology and history as JSON data. The daemon rejects malformed,
truncated or tool responses, missing segments and dropped numeric tokens.
The composer uses `TRANSLATE_DRAFT` for English and
`TRANSLATE_DRAFT_TO_CHINESE` for Chinese. Separate operation IDs keep
unreviewed results out of the draft cache and make older hosts reject
unsupported directions. Before release, a separate request
to the same model compares source, candidate and glossary without history.
Only a positive verdict with no issue permits delivery. A failed fidelity
check permits one new translation attempt. An exhausted review leaves
the draft unsent. Display translations skip semantic review
to keep live updates responsive.

Shared Rust retries translation alone within one monotonic ten-minute
deadline per draft or reply snapshot. This includes connection setup,
in-flight calls and exponential waits from two to sixty seconds. Retry
connection loss, temporary gateway failures (408, 429, 5xx) and malformed
or incomplete translations. Bypass cached results after a failed literal
restore. Stop on explicit refusal, access, configuration or review errors.
Keep send and creation outside the retry loop to prevent duplicate writes.
Cancel work with its owner and skip obsolete streaming retries so a failed
partial reply cannot block the latest text. On Windows, work continues while
another app is in front: Windows reports the background then, macOS only
once no window is left.

Drive reply translation from authorized assistant events before display
compaction. Catch up from the live tail independently of scrolling, then
use remaining slots in the bounded scan for older prose on the open page.
Queue distinct manual refreshes while busy and revalidate the original
message on the open page before dispatch. Use the same Markdown paragraph
boundaries before and after a translation arrives. Keep the original pipe table in one
Markdown part. Translate reply cells as separate prose units, restoring
literals and separators locally. Display a complete changed translation
as a grid with inline formatting and no active links. Measure each cell
at the wrapping width before choosing a row height.
On desktop, retain up to four recently enabled conversations after navigation.
Subscribe to the original host and session, verify provider and identity,
then read one bounded tail to cover the transition. Each session coalesces
updates by message ID. Stop the follow on loss of the subscription, access,
network identity, settings, opt-out, eviction or exit. Keep the phone's
background suspension. Never open arbitrary catalog entries for translation.

### 5b. Host translation cache

Reuse successful translations after a failed send or takeover. Resolve
the original transcript through the host catalog, including the verified
Codex rollout. Partition by authenticated caller, file, provider, session,
direction, route revision, terminology and exact source before and after
literal masking. Scope initial drafts by project until a file exists.
An explicit retranslation bypasses lookup. Keep recent examples separate
so a sliding history does not invalidate an identical retry.

Keep SQLite in memory and persist only its authenticated AES-256-GCM
image under the daemon state directory. Use a new nonce on each save
and a random key in the host's gateway record. Rotate on settings
replacement. Never persist plaintext fallback data. An unreadable cache
is a miss. A hit returns text only and confers no delivery authority.

### 6. Voice input

- **On the device by default.** On macOS and iOS the default provider is
  `apple`, which needs no endpoint, model or key. Rust emits
  `Effect.transcribe_speech` with the audio, a BCP 47 locale and a timeout.
  The shell runs `SFSpeechRecognizer`, on the device whenever supported,
  and returns `SpeechFacts`; Rust words the transcript or the error. The
  shell asks for the microphone and then Speech Recognition before it
  records. (was 0503)
- **One ASR choice.** The Mac editor offers local recognition, standalone
  presets and named gateways in the same picker. A combined edit sends
  local microphone changes only to the local voice service. Complete that
  save before changing gateway routes so a failed recognizer edit cannot
  reactivate a previous endpoint. Each store reports its own result.
  When the host routes ASR the composer setup offers microphone activation
  and points to the host editor, without a competing service picker.
- **Cloud presets.** DeepSeek, OpenAI and a custom OpenAI-compatible
  endpoint are desktop options. iOS offers the system recognizer and
  ignores previously saved custom endpoints. A configured host ASR
  route takes precedence for the conversation. A device without a recognizer
  offers the microphone for such a route without any setup of its own, and
  hides it where the host has no route, because its own settings could not
  help there. `muster_agent::voice` owns the
  request rules: HTTPS or loopback only, at most 6 MiB of audio, a random
  multipart boundary, mapped status errors, key redaction and a transcript
  capped at 20,000 characters. musterd sends without redirects, with a 90 s
  budget, and keeps at most 1 MiB of reply. (was 0377)
- **The clip.** One 16 kHz mono 16-bit WAV of at most 120 s. Keep it in
  memory in GPUI or in a temporary file until read once in native shells. A transcript reaches only the chat and
  recording it answers and is appended to the draft. (was 0377)
- **Keys and settings.** The key is write-only and stored on the device
  that transcribes: in its keychain, or in a sealed file on Windows
  ([ADR 0019](0019-windows-app.md) §8). Voice settings requests are local
  only, so a remote member can neither read them nor spend the key. Preset
  labels and hints are catalog text in English and Chinese. (was 0377,
  0454, 0503)

### 7. Session chrome and styles

- **Tabs.** Conversation, Trace, Subagents, Sessions and Terminal sit
  directly in a horizontally scrolling tab strip. Empty views stay visible;
  Terminal is disabled when Rust reports it unavailable. (was 0103)
- **Styles.** Apple offers Codex, Claude and DeepSeek conversation styles
  from the session header's style menu. The choice is a local display
  preference: it selects no agent or model, sends no intent and keeps the
  draft. The Mac session header and the trace page follow DeepSeek
  Harness's design ([ADR 0012](0012-deepseek-harness.md)). (was 0086)
- **Typography.** Every Apple session surface takes its type from one
  table, `ChatFont` in `ChatStyle.swift`, through `.chatFont(_:)`. macOS
  uses Codex desktop's default sizes and line heights; iOS maps each role to
  a Dynamic Type style. Claude's body and composer are 1.125 times larger;
  DeepSeek keeps a 1.5 body line height. (was 0342)
- **Rendered or raw.** A local preference, `conversationRendering`, shows
  messages rendered (the default) or as plain selectable source. It joins
  the rows' appearance key, and rows set it directly so an open
  conversation redraws at once. (was 0392)
- **Inspection.** File previews show bounded native images with zoom, and
  text with selection and line navigation. The trace links focus, filtering
  and inspection and never invents timing. Creating and ending a side chat
  sit beside the Conversation tab. (was 0500)

### 8. Desktop chat history

- An existing desktop chat id reports unavailable history until the daemon
  has observed its page; a new chat's placeholder and an observed empty
  conversation stay empty. The message tells the person to reopen the chat
  from the desktop Chats list. (was 0246)
- When a provider has no usable window, the guidance asks for one main
  window and a retry. A window probe never infers that the process exited.
  (was 0246)
- The chat CLI accepts the human-facing provider label and resolves it
  through the shared app table. (was 0246)

### 9. Several views of one conversation

- When an app shows one conversation in several views,
  `choose_view` picks the one in the main window, else the frontmost
  non-minimized one, else refuses with "more than one view shows this
  session". The operation stays inside the chosen view. This is
  Accessibility control ([ADR 0006](0006-accessibility-control.md)).
  (was 0058)

## Alternatives

- **Slide a record window.** A tool-heavy page folds into two or three rows,
  and one earlier page moved the reader off the answer. (was 0159, 0160)
- **Size pages in rendered rows, or load all work in the background.** Rows
  are known only after projection, and background loading brings back the
  cost. (was 0159, 0160)
- **Per-row on-screen web views or a remote renderer for Mermaid.** They add
  a browser surface, unstable heights, or send content off the device.
  (was 0392)
- **Restyle every optional question as a wrap-up, or classify in Swift.** It
  changes forms and duplicates provider classification. (was 0174)
- **Per-second view models from Rust.** Exact, but re-encodes everything
  every second. (was 0411)
- **Read the desktop app's own ghost text.** It is in neither the
  Accessibility tree nor on disk. (was 0413)
- **Only a cloud voice provider.** Every owner would need an account and a
  key before the microphone does anything. (was 0503)
- **Fixed macOS type sizes on iOS, or bundled fonts.** That loses Dynamic
  Type, and Codex uses the system fonts. (was 0342)

## Consequences

- Opening a session transfers ten turns of outline, not 200 records.
  Expanding uncached work needs a round trip to the host.
- Android, HarmonyOS and Windows show Mermaid as code. Android and HarmonyOS
  footers still show the cache expiry metadata that Apple omits.
- Voice on Android, Windows and HarmonyOS needs a cloud provider and a key.
- Desktop suggestions cost one low-effort model call per completed turn
  while a client watches.
- Two queued messages with the same text cannot be acted on, because a row
  is found by its text.

## Verification

- Timeline and history: `muster-app-core` timeline, render and watch tests;
  `muster-proto` outline tests; `render/block_kinds.rs`.
- Apple lists: `MacConversationTests`, `RecycledConversationTests` and
  `ConversationLayoutTests`, including
  `testRawTextSwitchRedrawsTheOpenConversation` and
  `testFooterLayoutIgnoresCacheExpiryMetadata`;
  `src/native/apple/MusterApp/scripts/test-composer-return.sh`.
- Rendering: `MermaidRenderingTests`, `AgentRenderingTests`,
  `CacheFooterTests`, `ChatTypographyTests`.
- Usage and progress: `muster-agent` usage and `cli::render` tests;
  `timeline` tests for `tokens_label` and the block that carries progress.
- Composer: `muster-agent` queue and prediction tests; the `native_cli`
  integration test for model options; `VoiceInputTests`; `voice::` tests
  including `presets_send_their_label_and_hint_as_catalog_text`;
  `daemon_text::` `voice_presets_show_their_named_label_and_hint`.
- Desktop chat history: `musterd/tests/desktop_chat_history.rs`.
- Known issues: `testRecyclingPrependGrowthResizeAndRelease` once failed
  in a full run and passed alone; the cause is open.
  `testEarlierPagesDuringAnActiveGestureKeepTheReadersRow` has failed on an
  iOS simulator because it tracks the first message, not the row the
  controller anchors. (was 0342)
- Open: device acceptance of queued-message actions, on-device voice in
  English and Chinese, a real cloud transcription, and live streaming rows
  on an installed Mac.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0029](archive/0029-bounded-conversation-projection.md) | Page the conversation projection before native layout | In force: §1, §2. Page size amended by 0037; window replaced by 0160 |
| [0030](archive/0030-ios-recycled-conversation.md) | Recycle iOS conversation rows while retaining Rust pagination | In force: §3 |
| [0031](archive/0031-transcript-disclosure-state.md) | Retain transcript disclosure choices across cell reuse | In force: §1 |
| [0032](archive/0032-remove-cache-ttl-display.md) | Simplify conversation metadata and collapse file changes | In force: §1, §4 |
| [0034](archive/0034-transcript-window-continuity.md) | Preserve transcript continuity across paging and tabs | In force: §1, §3 |
| [0037](archive/0037-apple-recycled-history.md) | Recycle desktop transcripts and load history near the top | In force: §3. Page size now counted in turns (0160) |
| [0041](archive/0041-macos-transcript-geometry.md) | Measure desktop transcript rows at their displayed width | In force: §3 |
| [0042](archive/0042-history-anchor-during-scroll.md) | Preserve the reading anchor when history arrives during scrolling | Amended by 0047: §3 |
| [0047](archive/0047-transcript-reading-anchor-parity.md) | One reading-anchor policy for both Apple transcripts | In force: §3 |
| [0058](archive/0058-duplicate-views-use-the-main-window.md) | Several views of one conversation use the main window's view | In force: §9 (Accessibility control, misfiled here) |
| [0069](archive/0069-composer-return-key.md) | Enter sends and Shift+Enter inserts a newline | In force: §5 |
| [0139](archive/0139-cache-macos-transcript-row-measurements.md) | Reuse unchanged macOS transcript row measurements | In force: §3 |
| [0158](archive/0158-queued-message-actions-and-codex-paginated-runtime.md) | Queued message actions and Codex paginated runtime state | In force: §5 |
| [0159](archive/0159-grow-the-history-window.md) | Grow the conversation history window instead of sliding it | Amended by 0160: §2 (window counted in turns) |
| [0160](archive/0160-turn-pages-and-work-on-demand.md) | Page history by turns and load a turn's work on demand | In force: §2 |
| [0174](archive/0174-compact-claude-wrap-up.md) | Show Claude's optional wrap-up as inline actions on Apple | In force: §1 |
| [0176](archive/0176-session-media-and-events.md) | Display provider images and recorded session events | In force: §1 |
| [0197](archive/0197-inline-recorded-work.md) | Show recorded reasoning and tool descriptions inline | Amended by 0352: §1 (reasoning starts collapsed) |
| [0246](archive/0246-desktop-chat-history-availability.md) | Distinguish unobserved desktop chat history from an empty conversation | In force: §8 |
| [0302](archive/0302-codex-transcript-question-cards.md) | Render Codex questions at their transcript position | In force: §1 |
| [0342](archive/0342-codex-typography-tokens.md) | Codex typography tokens for the Agent-session surfaces | In force: §7 |
| [0352](archive/0352-reasoning-collapsed-by-default.md) | Reasoning starts collapsed in a session | Amended by §1, default is now Direct |
| [0365](archive/0365-live-macos-transcript-items.md) | Update live macOS transcript items in place | In force: §3 |
| [0375](archive/0375-turn-usage-for-new-conversations.md) | Show per-turn usage for new conversations | In force: §4 |
| [0377](archive/0377-orca-style-composer-model-and-voice.md) | Name the model in the composer and add voice input | In force: §5, §6. Speech framework rejection reversed by 0503; option loading amended in [ADR 0008](0008-native-cli-sessions.md) (was 0540), which also owns CLI options |
| [0392](archive/0392-mermaid-diagrams-and-raw-text.md) | Render Mermaid diagrams and offer raw message text | In force: §1, §7 |
| [0411](archive/0411-working-turn-elapsed-time-and-tokens.md) | Show a running turn's elapsed time and tokens on its Working block | In force: §4 |
| [0413](archive/0413-composer-suggestions-from-every-source.md) | Show the predicted next prompt for every agent source | In force: §5. Claude Desktop source amended in [ADR 0007](0007-native-desktop-sessions.md) (was 0442, 0536) |
| [0454](archive/0454-voice-preset-labels-and-hints-as-catalog-text.md) | Voice preset labels and hints as catalog text | In force: §6 |
| [0500](archive/0500-apple-session-inspection.md) | Apple session inspection and local usage | In force: §7. Price source and quota moved to [ADR 0013](0013-agent-providers.md); Orca agent choice to [ADR 0011](0011-orca.md); release evidence to [RELEASES.md](../RELEASES.md) |
| [0503](archive/0503-on-device-voice-recognition.md) | Recognize voice input on the device by default | In force: §6 |

## Amendments

- 2026-12-31. Expose desktop translation preferences and connect the GPUI
  Mac window to Apple's translator (§5a). Preserve engine choice on rapid
  edits and protect links and code after a local translation changed a link
  and added punctuation. Check the two directions, cancellation, preference
  persistence, draft failure and a synthetic send without a gateway call.

- 2026-12-31. Bind GPUI to row preferences, group previews and projected
  disclosures so users can organize repeated work without hiding final
  answers inside a group. Verify stale previews, deletion and translation
  visibility in GPUI tests. Exercise persistence and tool results across
  macOS launches with a synthetic socket and run the paired viewer check.

- 2026-12-31. Add optional private background alerts to the desktop
  experiment. Keep prompts and device details off the lock screen and
  avoid reconstructing request identity in the viewer. Verify with reducer
  transitions, a coalesced socket stream and simulated OS responses.
  Actual delivery and permission prompts require platform acceptance.

- 2026-12-30. Bind the GPUI catalog and transcript actions to live AppCore
  projections to avoid addressing a recycled row or an unrelated session.
  Verify with reordered offers, a changed host, history prepends, filtered
  traces, recorded changes, translation visibility and stale glossary edits.

- 2026-12-30. Connect the GPUI image and source inspectors (§1 and §7).
  Keep the viewer on the session-bound media path so a transcript cannot
  trigger an external image request. Checked image limits, native pixel
  order, the original message and index, find and line navigation with
  synthetic files and messages.

- 2026-12-30. Add voice input and read aloud to the GPUI experiment (§6).
  Keep the clip in memory and cancel the worker when the editor changes so
  delayed audio cannot enter another conversation. Verified synthetic WAV
  conversion, AppCore IPC, draft and settings isolation, focus loss and
  playback cancellation. No physical microphone, speaker or live speech
  service was used.

- 2026-12-30. Connect the standalone experimental shell to the local daemon
  to evaluate real catalogs and the workbench. Checked the installed daemon's
  device, network and catalog views separately from synthetic IPC delivery,
  reconnect and headless UI tests. Paired provider and AX-08 checks remain
  outstanding.

- 2026-12-30. Isolate a GPUI desktop preview to compare native rendering
  without replacing a shipped client. Verified bounded history, scroll position
  and editor isolation in the preview tests, and inspected the macOS Metal
  rendering. Paired AX-08 remains unverified until there is a live viewer.

- 2026-12-29. Use shared managed selections to prevent account fallback. Verify form state and platform build checks. Hardware acceptance remains separate.

- 2026-12-29. Permit host-owned translation groups while keeping glossary,
  literal protection and review. Verify the host and app-core translation suites.

- 2026-12-27. Ask again for the steps whose load a new watch cancelled (§2).
  Their group showed that it was loading until the conversation was opened
  again. Verified with `a_step_load_survives_a_new_watch`, which fails
  without the change.

- 2026-12-27. Bring the gateways, translation and voice input to Windows
  (§5a, §5b, §6). A PC could neither keep a key nor ask a host for its
  routes. Read the settings again after a refused save there, let drafts reach
  a host from before the gateways, and keep a prompt that is being translated
  when another app comes to the front. A recording names its conversation, so
  Rust drops one that ends after another was opened. Verify the key store, damaged records and
  stale revisions with the `llm::`, `voice::` and `secret::` tests, and
  viewer behavior with the app-core `translation::` tests. A real gateway,
  a real recording and an installed PC remain open.

- 2026-12-27. Separate the incoming exclusion and target from the draft
  target to support reading and writing in different languages. Verify
  mixed prose, masked history, late results, cache isolation and separate
  draft review in both directions.

- 2026-12-26. Allowed a provisional recent outline after subscription, before accounting completes. The authoritative response still supplies the history proof. Checked cancellation, late delivery and final replacement in the shared reducer.

- 2026-12-26. Apply the same source-language check before queueing,
  selecting gateway segments and requesting on-device translation.
  Embedded Latin names had caused Chinese sentences to be translated
  again. Cover mixed drafts, streaming prefixes, retries, table cells,
  long replies and both comparison modes in the shared-core tests.

- 2026-12-25. Add an explicit on-device translation path and independent
  language display preference. Preserve the gateway cache boundary and
  prioritize visible reasoning when the live queue is full. Verify with
  local effect, route change, queue, raw text and wrapped table tests.

- 2026-12-25. Give merged steps editable names, conditional headings and
  initial expansion so readers can identify the work behind a disclosure.
  Verify format limits, preview isolation, saved assignments, deletion,
  stable identifiers and real transcript disclosure replay.

- 2026-12-25. Let readers choose consecutive step groups while preserving
  the existing defaults for older preferences. Verify boundaries, result
  pairing, persistence, scrolling and disclosure changes in Rust and Mac tests.

- 2026-12-25. Include recorded reasoning and DSH in bilingual rendering.
  Recover visible history beyond the live scan by message ID. Test the
  original, translation, controls and duplicate requests for all three providers.

- 2026-12-25. Separate reasoning from tools to keep it readable and fold
  repeated searches. Add local row preferences, table comparisons, a single
  voice picker and native Mac playback. Verify with core and Apple tests
  and local transcript replay.

- 2026-12-25. Isolate provider work presentation, avoid measuring entire
  expanded turns and keep translation slots stable during catch-up.
  Verify with reversed results, a busy translation queue, macOS viewport
  tests and the private disclosure replay described in Diagnostics.

- 2026-12-25. Place translation and speech controls once per completed
  turn to avoid repeating them below each progress update. Test nested
  work, adjacent answers, turn boundaries and streaming tails.

- 2026-12-25. Use session output events so hidden replies can translate
  immediately. Group interleaved Codex reasoning and tools and support the
  DeepSeek speech protocols. Verified with a detached local RPC stream,
  timeline and cancellation tests, local HTTP fixtures and Swift settings
  tests. Physical provider acceptance remains separate.

- 2026-12-25. Open the outer work disclosure so unloaded history honors
  Collapse commands. Give transient translation failures a bounded retry
  window so they cannot permanently suppress the same text. Check unloaded
  and loaded turns, cancellation, permanent errors and simulated timeouts.

- 2026-12-25. Cache completed translations to avoid paying for identical
  gateway work again after navigation fails. Verify restart, integrity,
  isolation, refresh, failed translation and bilingual delivery tests.

- 2026-12-25. Use the session host for gateway calls from Apple viewers.
  This avoids duplicating credentials or sending conversation data to a
  different gateway on the controller. Test provider authorization,
  capability-only replies, stale probes, mobile settings and host changes.

- 2026-12-24 — Retain the current suggestion on repeat reads. Exercise
  cached native answers, a concurrent host prediction and a turn starting
  while the read is in flight.

- 2026-12-24. Put the session translation control in the iOS conversation
  menu and beside Read suggestion on Mac. Keep model and effort in the
  mobile composer. Verify the Apple builds and conversation tests and
  compile the Android and HarmonyOS shells.

- 2026-12-24. Separate the two translation directions (§5a). English
  replies were skipped by a non-ASCII filter and other replies were
  translated into English. Verify actual send text, Chinese paragraph
  pairing, literal restoration, isolated context and unchanged command
  handles with gateway, conversation and Apple rendering tests.

- 2026-12-24. Expose the same controls and expandable previews on Android
  and HarmonyOS. Compact groups need their step titles even while folded.
  Check both SDK builds and both catalogs against the shared projection.

- 2026-12-24. Add compact live and historical views to reduce the cost of
  scanning long runs. Check all 36 pairs on desktop and CLI, cold outlines,
  later detail loading and preservation of interactive rows.

- 2026-12-24. Separate Working and Worked settings so live progress and
  completed history can have different detail levels. Test all nine
  combinations on desktop and CLI records, retained approvals and local
  preference persistence.

- 2026-12-24. Add on-device bilingual read-aloud on iOS (§5a) to keep
  speech available away from a desktop gateway. Verify voice order,
  punctuation, size limits and iOS voice mapping with the translation
  and mobile navigation tests.

- 2026-12-24. Add per-conversation control so the user can opt in or
  out before the first send. Test preference isolation, pending prompt
  cancellation and first-message failure in the shared reducer.

- 2026-12-24. Guard against partial translations and following the prompt
  instead of translating it. Verify with strict segment tests, a loopback
  gateway serving partial and answered prompts, and composer delivery tests.

- 2026-12-24. Added independent gateway and model choices, session-local
  English translation, selected terminology and read-aloud (§5a). A single
  endpoint cannot assume all four API capabilities. Verify with the
  `musterd` `llm::` loopback and route tests, app-core `translation::`
  tests and Apple composer, rendering and voice tests. Paired devices
  and owner-configured services require separate acceptance.
