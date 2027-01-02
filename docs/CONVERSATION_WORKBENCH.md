# Conversation view and workbench

Decisions: [ADR 0010](adr/0010-conversation-view.md). Command execution:
[ADR 0015](adr/0015-terminals.md).

> Privacy note: operational identities in this record are anonymized examples; see [public content policy](PUBLIC_CONTENT.md). Technical outcomes and acceptance limits are unchanged.

This document describes an opened session in every Muster app: its chrome,
the conversation, the composer, the command workbench, and the desktop apps'
Chat mode. Session lists, history sources and caches are in
[CHAT_CATALOG.md](CHAT_CATALOG.md). Message layout limits, turn accounting
and the provider registry are in [AGENT_INTERFACE.md](AGENT_INTERFACE.md).

## Experimental GPUI desktop client

The [standalone desktop client](../src/native/gpui/) starts in live mode.
It connects through the existing desktop AppCore transport to a running
local `musterd`. It uses the normal state directory (or `MUSTER_DIR`) for
endpoint discovery and a private `gpui-desktop` subdirectory for its own
cache and instance lock. Closing the viewer leaves the daemon running.
Live commands, messages and saved model settings affect the selected
Muster service. No action is retried automatically after a disconnect.

The shell shows the projected session catalog, search, device selection,
creation form, desktop chat catalog, virtual transcript, history controls,
text editor, questions, queue actions, model choices, file and Git previews,
and [interactive terminals with searchable read-only history](TERMINAL_DEV.md#experimental-gpui-viewer).
When the connection fails, reconnect and reopen the same conversation to recover
the in-memory editor by its opaque key.

In Settings, press **⌘F** on macOS or **Ctrl+F** on Windows and Linux
to search in English or Chinese. You can combine terms such as `ASR 翻译`.
Use **↑** and **↓** to select a result and **Return** to open it. For
example, search for `TTS` to jump to **Read aloud** once the models load.
The page scrolls to the card once, so later refreshes keep your place.
Press **Esc** in the search field to clear the query and see all pages.

Under **Overview → Display language**, choose System, English or 简体中文.
This changes the viewer immediately and persists across launches.

Open **Models & translation → Translation preferences** or search for
**Translation preferences**. Choose separate target languages for outgoing
drafts and incoming replies. The default translates drafts to English and
replies to Simplified Chinese. Keep the original alongside each translated
paragraph or show the translation alone. You can also skip replies in a
selected language. These choices persist for this viewer. Turn automatic
translation on or off separately in each conversation.

**Host gateway** uses the session host's route, configured in
**Models & voice**. On macOS 15 or later, **Apple on device** runs English
and Simplified Chinese translation locally. The system may ask to download
language packs. Local translation bypasses the host gateway, glossary and
translation cache. If it fails, the draft remains in the editor. Only an
explicit switch to Host gateway enables gateway translation again.

In **Settings → Conversations**, choose how work appears during a turn
and after completion. Choose **By message type** for detailed control.
Under **Message types**, choose Direct for plain content or set the
initial state of a disclosure. In **Merge messages**, keep steps separate,
combine consecutive tools of the same type, or assign different types
to one group. The initial expansion setting applies to groups that do
not override it.

Search for **Message types**, **Merge messages** or **Group headings**
in the settings sidebar to go straight to that tab. Under
[Group headings](#editing-group-headings), add or edit a group.
Use a preset or append variables to the heading. Check the preview before
saving. If the name or format is invalid, fix the draft in place. Deleting
a group requires confirmation and makes its members separate. These
display settings persist in this viewer's profile. Changing a heading
does not change the conversation history.

Under Settings → Overview, turn on Background notifications to request
system banners while the window is inactive. This setting starts off and
is saved only in this viewer's private directory. On macOS use the app
bundle. The OS may ask for permission on first delivery and may suppress
banners. The switch records the preference, not a delivery receipt.

The viewer keeps one banner for the latest required input in the watched
conversation and one for the latest pending join. Banners omit titles,
prompts, names and fingerprints. A click brings the current window forward
without leaving an editor. Read the question in the conversation or use
Requests to review a join. Closing a request, switching targets, returning
to the window, disabling notifications or losing the connection invalidates
the corresponding click targets. The OS may keep a dismissed banner visible.

Use the session menu for pinning, archiving, opening a parent or ending a
process where offered. Check the host and session before confirming.
Return and Escape cancel the confirmation. In an open conversation, switch
between Conversation, Trace, Subagents and Sessions without losing the
draft or reading position. Filter the trace by event type and select a row
to inspect its details. A blank duration means the provider did not supply
enough evidence. Expand a turn summary to inspect its recorded changes.

Use Source to read the original Markdown and any raw translation in this
window. File links in original prose use the owning workspace. Translated
links are inert. Use Translate again to retry a reply or Adjust term to
provide the original term and preferred translation. A changed source or
session closes that editor. The local glossary and per-conversation
corrections follow the same AppCore rules as the installed clients.

Return submits the live draft. Shift+Return inserts a newline. Select
regular files with Attach, then review the names and sizes before sending.
The viewer limits reads to the current session allowance. An open picker
cannot add its result to a different editor. Selected files stay in memory
and do not follow a saved text draft when switching sessions. On uncertain
delivery, check the destination before using the explicit retry action.
More exposes suggestions, side chat and draft transfer where offered.

Select a thumbnail in a message to ask AppCore for the original image.
If an older host can only supply the thumbnail, the viewer identifies it.
Fit or zoom the image and scroll to inspect details. The same viewer shows
PNG, JPEG, GIF and WebP workspace files as a single frame. File and Git
text previews have selectable lines, case-insensitive search, previous and
next matching line, and one-based line navigation. Opening another file
resets the search and zoom. No image URL is loaded from Markdown.

Choose **Files** in a conversation with a workspace, including a
[native CLI session](NATIVE_CLI.md). Filter the current directory by
filename or folder name. **Back** from a file restores the folder filter.
In **Git history**, filter the loaded commits by subject, author or hash.
Open a commit to read its diff. Filters run locally and ignore letter case.
Changing the folder or session clears the corresponding filter.

When offered, choose **Record** and then **Transcribe** to append speech to
the current draft. Choose **Discard** to drop the in-memory clip. At two
minutes recording stops and waits for that choice. Leaving the window
before transcription discards the recording. After submission, **Ignore
result** suppresses insertion and cannot recall a service request. A
transcript never triggers Send. **Read aloud** asks AppCore for the
selected reply by ID. Use **Stop reading** in the header to stop playback.

Under Settings → Models & translation → Speech recognition, choose a preset
or a gateway and enable the composer button. An independent service and a
host gateway can both send audio off the device. Apple's recognizer prefers
local recognition and may use Apple's servers for unsupported languages.
Testing a saved service sends a silent clip and may incur charges. Confirm
before testing or removing a saved key. Select a TTS model and voice under
Read aloud. The host can supply speech where system voices are unavailable.

An unpaired desktop can paste an invitation or create a network. Settings
group relay configuration, membership, system permissions, conversation
display, model selection and translation. Administrators can generate
single-use QR invitations, review requests, rename or remove devices and
edit projected roles and grants. Reopen a draft if its member or permission
snapshot changes. Review the fingerprint on the joining device before
approval. An empty approval would retain the requested scopes, so the
viewer requires an explicit nonempty selection for approval.

Under Members, administrators can review a switch between Basic and
Advanced network access. The change affects all members and retains
stored port rules. Open a device's details to approve its current
Presence key, approve it together with locked control, or revoke a
post-pairing enrollment. Check the device fingerprint and the action
before confirming.

Under **This device → Hardware verification**, refresh the local
candidate, fingerprint and approval status. A provisioned Mac or a
Windows viewer can register a missing public key on a daemon that supports
conditional registration. Older daemons require an update for this action.
Approve the key separately
from another administrator. The network can have an approved key even
when the current viewer cannot sign. Read the reason for each protected
operation before choosing Continue. Return or Escape cancels. See
[Presence enrollment](PRESENCE_ENROLLMENT.md#experimental-gpui-viewer).

On macOS and Windows, Members also offers [Locked Use](LOCKED_USE.md#experimental-gpui-desktop)
for paired Macs. Review the target and its current status before starting
or ending a session. Return or Escape cancels the review. In This device,
choose whether to verify your local identity before each new session.
This applies to both desktop clients using the same Muster data directory.

Under Access, choose a service to change what this device offers. Review
the settings and save on this device. Agent sessions, terminals and remote
desktop can follow member permissions or use local assignments. Selecting
all paired desktops grants control on the unlocked desktop. Select phones
individually. An empty selection denies access in the current mode.
The external task runtime has an independent on/off switch.

Network services also require the signed member grant. In Advanced, set
the host's open ports (for example `tcp/443`) and, for assigned devices,
choose the matching selector (for example `net:tcp/443`). Basic retains
these detailed rules. Clearing saved ports changes the host port list
only. A change to the paired identities or policy closes a stale review.

Below the services, choose which desktop apps on this device can be controlled.
Review the list, then save it on this device. Cancel returns to the draft.
A changed local policy or draft closes the review. Selecting a network
member opens its separate grant editor.

On a Mac with Orca installed, Access also offers
[separate CLI history](ORCA_ADAPTER.md) for new Orca terminals. Review
the change to `~/.zshrc` before enabling it. Return or Escape cancels.

Under Integrations, AX Agent shows the local service's application list,
restriction switch and optional recovery image control. Review each change
before applying it. Choose a named route in Models & translation, or save
Custom endpoint there to manage the separate model and key in Integrations.
Testing the stored endpoint may incur charges. See the
[AX Agent guide](../addons/ax-agent/README.md).

Under Integrations, open **Chrome extension** to check the native host
and the connection. Review setup on the local desktop, copy the extensions
address and load the folder in Chrome. Chrome owns the approval prompt.
Open a member's Chrome extension page to check that device. The request
presets fill a plain text editor. Review the request and target before
running it. Remote operations require the platform Presence integration,
which is unavailable in the standalone build.

In General, [Report a problem](DIAGNOSTICS.md#problem-reports) lists
devices that accept reports. Select logs or sessions and review the file
excerpts before publishing. Logs start unchecked.

On supported Macs, [Shared Macs](architecture/desk-and-displays.md#510-shared-layout-without-an-arbiter)
shows each direction of keyboard, mouse and clipboard sharing. Review the
device before granting access. Stopping sharing takes effect immediately.
Choose the interface, relay and lock options below the member list. The
permissions section can open System Settings. Restarting the helper still
requires the signed app.

Choose Arrange to drag displays, edit X and Y or move by one point with
the arrow keys. Shift moves ten points. With the map focused, Return
applies a valid draft and Escape cancels. The separate placement buttons
move a Mac immediately. If another Mac edits the layout, load its revision
or explicitly apply yours.

Launch with `--menu-bar` on macOS for the experimental status item.
Click it or press Shift-Command-M in the main window. Open a waiting
session, review an invitation or adjust local brightness. The panel
can refresh provider-reported usage through the same local probes as
the signed client. Closing the main window hides it while the item
is active. Quit leaves sharing running. Hold Option to pause sharing
and quit when the service offers that action.

[Displays](architecture/desk-and-displays.md#7-displays-and-brightness)
shows local brightness, control methods and display actions. DDC/CI slider
changes commit on release. Review the display name before disconnecting.
Return or Escape cancels the confirmation.

Provider and route editors use the current configuration revision. The
provider form takes a write-only API key and clears that field on submission.
Review route order, protocols, model features and external access before
saving. A route test needs separate confirmation and can incur charges.
See [Model gateway](MODEL_GATEWAY.md). On macOS, the
[File protection editor](FILE_PROTECTION.md#standalone-gpui-editor-on-macos)
creates, validates and exports local policy drafts. Review and apply the
export in signed Muster. The portable has no extension or XPC access.

The [Multica workbench](architecture/multica.md#local-workbench) appears
when AppCore offers it. Connected peers are read-only. On the host, select
an issue or agent to edit it. Review uncertain submissions before allowing
another change. Configure the local container and runtime routes under
Settings → Integrations. Installation requires confirmation and continues
after leaving the page. Sharing uses the host's selected workspaces.

In [Remote](REMOTE_DESKTOP.md), select a paired desktop or open the
shortcut in member details. Edit and save the local stream profile before
connecting. Connect starts a session only when AppCore offers it. If the
desktop is occupied, review the current controller before taking over.
Switching tabs keeps the stream open. Disconnect closes it. On macOS,
Control+Option+Shift+X releases captured input. Windows embeds the installed
Moonlight viewer in a child window. On Linux, the experimental viewer needs
the [private Moonlight child](../addons/remote-desktop/README.md#linux-viewer)
beside the local daemon. Click the picture to control it when granted.
Ctrl+Alt+Shift+X releases input.

**Settings → Overview** includes viewer updates for
[packaged GPUI builds](DESKTOP_UPDATES.md#experimental-gpui-viewer).
This experiment still lacks full platform effects, a full terminal
emulator and an installer. Existing shipped clients use separate channels.

From `src/native/gpui` use Rust 1.101.0 and GPUI 0.3.
Run `cargo +1.101.0 build --locked` and launch
`$CARGO_TARGET_DIR/debug/muster-gpui` (add `.exe` on Windows).
On macOS 14 or later, build with the Xcode command line tools. To include
the updater, install Velopack CLI 1.2.158 and run
[`scripts/build-macos-debug.sh`](../src/native/gpui/scripts/build-macos-debug.sh)
with a local output directory and open the resulting ad-hoc signed
`Muster GPUI.app` for microphone and speech permission prompts. The bare
executable declines recording without those usage strings. Linux builds
need the ALSA development headers (`libasound2-dev` on Ubuntu).
Pass `--samples` to open the offline transcript examples without AppCore
or a daemon. Long history has 10,000 synthetic messages. Jump to First,
scroll, type in the local editor, switch sessions and return. Check both
the reading position and the text. Check IME candidate placement separately.

Run `cargo +1.101.0 test --locked` for projection, UI and Unix fixture
checks. On Unix, set `MUSTER_GPUI_TEST_APP` to the built executable and run
`cargo +1.101.0 test --locked isolated_window -- --ignored` for a manual
window backed by a temporary synthetic service.

To check both translation directions, batch ordering and cancellation with
installed language packs on a Mac, run these commands from `src/native/gpui`.
The probe exits with status 77 if the system or languages are unavailable.

```sh
probe_dir=$(mktemp -d)
swiftc -parse-as-library -swift-version 5 \
  src/live/device_translation/DeviceTranslation.swift \
  scripts/TranslationTest.swift -o "$probe_dir/translation-test"
"$probe_dir/translation-test"
```

The separate ignored test
`installed_daemon_projects_device_and_catalog` requires a running daemon
with sessions and prints only counts. On a paired desktop,
`installed_receiver_projection_without_writes` reads the local Access page
and counts its services without saving. `installed_remote_projection_without_connecting`
reads the desktop list and selects a member without starting a stream.
Close the GPUI client first. Set `MUSTER_GPUI_TEST_REMOTE=1` for
`isolated_window` to exercise an occupied synthetic desktop.
These checks do not establish provider delivery. For that use the
[paired GPUI workspace check](../tests/harness/README.md#experimental-gpui-viewer-on-mac).
The [Linux desktop workflow](../.github/workflows/gpui.yml) builds the
standalone executable and the separate Moonlight viewer and runs synthetic
engine, decoding and input tests on x64.

## Session chrome

Conversation pages use the shared session chrome with direct tabs:
Conversation, Trace, Subagents, Sessions and Terminal
([ADR 0012](adr/0012-deepseek-harness.md)). The tabs scroll horizontally;
empty views stay visible, and Terminal is disabled when Rust reports it
unavailable. Creating and ending a side chat sit beside the Conversation
tab. The iOS shell keeps native navigation bars and confirmation and result
sheets. The trace page is shared with the Mac: a time overview, a
turn-grouped ledger and a record inspector, styled after DeepSeek Harness's
Trajectory page. Focus, filtering and inspection are linked, and the trace
never invents timing.

On Apple the session header's style menu offers the Codex, Claude and
DeepSeek conversation styles. The choice is a local display preference: it
selects no agent or model, sends no intent and keeps the draft. Every Apple
session surface takes its type from `ChatFont` in `ChatStyle.swift`. macOS
uses Codex desktop's default sizes and line heights; iOS maps each role to a
Dynamic Type style. The same menu, Settings › Appearance and the iOS "…"
menu switch messages between rendered text and raw selectable source
(`conversationRendering`).

## Conversation

Shared Rust projects the transcript into timeline blocks: user messages, a
turn's work, the final Markdown answer, cards and turn summaries. Shells
render the blocks and own only disclosure choices and the viewport.

### Which steps appear

On Apple platforms, **Settings → Appearance** has two turn controls.
**Working** applies while the turn runs and **Worked** after it finishes.
Both default to **By message type**. This opens the turn and applies the
following local preferences, regardless of the conversation theme.

| Message type | Initial presentation |
|---|---|
| User messages, assistant messages, recorded reasoning | Direct |
| Commands, searches, other tool calls | Collapsed |
| File reads | Expanded |

Each of the seven controls offers **Direct** (content only), **Expanded**
(a heading with visible content) and **Collapsed** (a heading to open).

**Merge messages** controls which adjacent steps share a heading. Each
choice is local to this viewer. The defaults keep reasoning and assistant
updates separate and combine consecutive calls of the same type.

| Choice | How it appears |
|---|---|
| Keep separate | Apply the message type's display style to each step. |
| Same type | Combine consecutive calls of this tool type under one heading. Direct shows the rows without a heading. |
| Named group | Two or more consecutive steps assigned to the same group share one heading. A single step keeps its own display style. |

For example, assign reasoning and commands to Group A, searches and
file reads to Group B. A command, reasoning and another command share
one heading. A search starts a new run. Expanding a named group
shows the steps in order with their translations and individual tool
details. Each group can start expanded, collapsed or follow **Open merged groups by default**.
**Show all steps** opens all groups.

Only intermediate assistant updates are eligible. A turn boundary,
prompt, final answer, required action, provider card or notice ends
the run. The grouping affects display only.

#### Editing group headings

Open **Settings → Appearance → Group headings**. Choose an existing
group or use **Add group**. The three original groups retain their
assignments. You can have up to six groups, one for each eligible type.
The group name appears in each message type's picker. Renaming a group
preserves its assignments. Deleting it sets its members to **Keep separate**.

Leave the heading format empty for the localized name and count. Choose
**Name only** for a fixed label, type any literal heading or insert
variables. The preview uses a completed group with one reasoning step,
two commands and a search. Save applies the format to existing and new
conversations on this device.

| Format | Result for the preview with a group named Review |
|---|---|
| `{name}` | Review |
| `{types} · {count}` | Reasoning · Commands · Searches · 4 |
| `{if commands > 1}{commands} commands{else}{name}{end}` | 2 commands |
| `{if completed}Done{else}Running{end} · {count}` | Done · 4 |

Use `{reasoning}`, `{updates}`, `{commands}`, `{searches}`, `{reads}` and
`{tools}` for individual counts. Paired results belong to the original
call. `{types}` lists the types present in this order, using the viewer's
language. `{completed}` is 1 for a completed group and 0 otherwise.
A condition accepts a nonzero count or a comparison with a nonnegative
integer using `==`, `!=`, `<`, `<=`, `>` or `>=`. The else branch is optional.
If a branch produces no text, the group name remains visible.
Double braces produce literal braces. Use up to 48 characters for a
name, 512 for a single-line format and eight levels of nested conditions.
The formatter has no access to message bodies or commands.

| Source | Reasoning | Answer |
|---|---|---|
| Codex desktop and CLI | Show recorded summaries between tools, in source order. | Commentary stays in place. Final prose stays outside work. |
| Claude desktop and CLI | Show each displayable thinking block in place. | Preserve question, plan and wrap-up cards. |
| DeepSeek Harness (DSH) | Show each recorded reasoning block separately. | A tool-free assistant step supplies final text. Render the turn boundary separately. |

Only matched call IDs attach an output to a tool. The viewer preserves the
order of calls even when results arrive in reverse order. **Show all**
opens reasoning and tool groups. **Final output only** hides work, diffs
and usage footers. The compact modes show the latest step or step list
while running, a summary or changes and checks after completion, or issues
in either phase. User prompts, interactions and final answers remain in
the reading flow. Changing the presentation never rewrites the session.

### History and work groups

- **Turns.** Work groups follow the selected display mode. Expanding a
  group whose records are not loaded fetches them on demand, from memory,
  then the disk cache, then the host; a span over 2,000 records loads its
  newest 2,000 and says how many steps it leaves out. On macOS, an expanded
  group with more than 12 children uses separately recycled steps. The
  clicked header stays on screen while those rows are inserted or removed.
- **Window.** Opening a session shows its latest ten turns. Load earlier and
  Load newer add ten turns at a time, at most 200 records a step. A browsed
  window holds at most 1,000 records; the end the reader moved away from is
  dropped. The latest button and an authoritative reset return to the tail.
- **Work rows.** Recorded reasoning and tool rows show in a turn's work.
  Changed-file summaries keep their own disclosure. Direct reasoning
  remains visible between separate groups of tool calls.
  A tool row's title is
  the provider's description, else a short excerpt of its command, path or
  query.
- **Cards.** Codex questions show where they were asked; their controls
  appear only while that call is pending. Claude's optional wrap-up shows
  open on Apple: a subdued recap, the question and the provider's buttons.
  Windows shows the same recap and buttons above the composer.
- **Uploads.** The user turn shows the draft and attachment names. New
  uploads can carry bounded previews bound to the session, filename and
  content. Older uploads keep their names. Codex's encoded leading spaces
  are accounted for when retiring pending rows. Delivery still requires a
  provider receipt ([ADR 0025](adr/0025-reply-and-upload-display.md)).
- **Media.** Images that Claude, Codex and DeepSeek record arrive as small
  JPEG previews inline. Opening an image on Apple or Windows fetches and
  verifies the original from its session. A preview-only fallback is marked as
  truncated ([ADR 0026](adr/0026-original-conversation-images.md)).
  To share a local image up to 512 KiB outside a session, run
  `python3 scripts/export-session-image.py /path/to/image.png` in the
  workspace and link the printed path. An old absolute Mac image link
  resolves to that exported copy on updated viewers (ADR 0029).
  Apple file previews add zoom, selectable
  text and line navigation. Windows file previews add zoom, find, line
  wrapping and copy. Model fallback, handoff and provider activity
  show as information.
- **Mermaid.** A complete top-level `mermaid` fence renders as a diagram on
  Apple, offline, with the bundled script. Other shells show it as code.
- **Apple lists.** iOS and macOS recycle rows in collection views that host
  the same SwiftUI blocks. Scrolling within 160 pt of the top asks for one
  earlier page per gesture. The reader's row and its offset are kept when
  history arrives, rows resize or replies stream. On Mac, the list
  checks partly visible rows when scrolling stops and requests missing
  views without loading history.
- **Desktop chat history.** A desktop chat that the daemon has not yet
  observed reports unavailable history, not an empty conversation.

### Turn footers and progress

Every finished turn ends with a footer: time, model, input and output
tokens, cache hits and an estimated cost. How usage is read and priced is
in [AGENT_INTERFACE.md](AGENT_INTERFACE.md#turn-accounting). While a turn
runs, its Working group, or the live marker, shows
`title · tokens · clock`: output tokens from the provider and a stopwatch the
shell draws from the turn's start. "Needs you" and "Subagents need
attention" markers do not spin.

## Composer

The composer sits below the conversation with one toolbar, in this order on
macOS and iOS: attach, side chat, model menu, effort menu, microphone, Send
or Stop. On a phone the effort sits inside the model menu. On the Mac,
Return sends and Shift+Return inserts a newline; text still being composed
by an input method is never sent, and Command+Return still sends.

- **Model and effort.** The menu names the current model whenever Rust knows
  it. A CLI session reads its options when its chat opens, while its CLI
  child is running; any session reads them when the menu opens. A desktop
  app session reads them only when asked, because a read may drive the app
  ([Model and reasoning effort](#model-and-reasoning-effort) below).
- **Suggestions.** The placeholder shows the predicted next prompt when
  there is one, else the app's own placeholder. Tab in an empty composer, or
  **Use**, copies it into the draft. A suggestion belongs to one turn and is
  hidden while the session runs. Read suggestion reuses the current
  answer before asking the desktop to accept another Tab. A prediction
  arriving during a blank read remains available. `composer_suggestion_state` explains an
  empty one, and `muster agent-watch` prints it. Sources:

  | Session | Source |
  | --- | --- |
  | Codex desktop thread | An ephemeral fork of the newest completed turn, one low-effort turn |
  | Claude desktop session | The app's own suggestion when it has one, else a print-mode fork without tools ([ADR 0007](adr/0007-native-desktop-sessions.md)) |
  | Codex CLI run by Muster | `thread/sample` on the session's own app-server |
  | Claude CLI run by Muster | The CLI's own prompt suggestion, paused while no client watches |

  Forks and samples are never saved and never write the source session.
- **Queued messages.** A queued message offers Send now and Delete when the
  provider can do them. Phones show one button per option. A delete is
  confirmed when no queue item carries the message any more; a Claude delete
  needs an empty composer and clears only the exact returned text. Two
  queued messages with the same text cannot be acted on.
- **Drafts.** Apple editors keep keystrokes in the native buffer. Editing
  alone sends no intent, writes nothing to disk and publishes no new view
  model. The shell attaches the buffer to the next action with
  `ComposerAction`, and Shared Rust saves it before navigation, a session or
  device switch, or an app restart or update. A failed save keeps the page
  and its input. There is no periodic or per-keystroke save, so an abrupt
  exit can lose edits made since the last switch. Sending captures the
  submitted revision in memory; only a matching Applied or Duplicate receipt
  clears it, and failed or unknown outcomes and newer revisions survive.

### Working and Worked

Apple and Windows Settings → Appearance, Android Display settings and
HarmonyOS General settings offer two local choices. Working
applies to work in progress. Worked applies once a turn finishes, even
when another turn in the same conversation is running. The choices apply
to both desktop and CLI conversations and survive a restart.

| Choice | What appears |
| --- | --- |
| Latest step only (Working) | The latest tool or process update. Expand for earlier steps. |
| One-line summary (Worked) | Recorded duration, operation counts and command outcomes where available. Expand for details. |
| Issues only / Issue history | Failed or interrupted tools with their group. Waiting for permission and other notices remain visible. |
| Step list (Working) | Compact step titles with recorded statuses. |
| Changes and checks (Worked) | File changes, command results and issues, without token footers. A completed command does not establish how many tests passed. |
| Show all steps | Work, reasoning and tool groups start open. Individual arguments and output remain available on demand. |
| By message type (formerly Collapse commands) | Working and Worked open by default. Older turns request details when they come into view. Each message type uses its own preference. |
| Final output only | Prompts and final replies remain, along with active status, notices and required actions. Intermediate work, changes and token footers are hidden. |

The two choices have six options each. Previously saved preferences survive.
A legacy host can omit command statistics. Open the group for details.
Changing the display does not remove records. A reader can still toggle
individual disclosures. Conversation style controls typography and spacing
independently.

### LLM API gateways

A [model route](MODEL_GATEWAY.md) can stand in for a named provider for
translation and Mac AX. Keep private groups limited to loopback or paired
devices. Draft review stays on the generating member. Route groups skip
the persistent translation cache. ASR and TTS select single providers.

In Settings → Provider & Route on the Mac hosting the session, or in Settings → LLM API
on a Windows PC hosting it, add named API roots and keys.
On Windows, Service models holds the gateway and model ID of each service,
Save applies the page, and Default keeps the standalone voice settings.
On a Mac, click a provider to edit it, then save. In Agent choose routes and models
independently for AX, translation, voice input (ASR) and read aloud (TTS).
The translation section also holds the glossary. Save gateway settings applies the form.
The voice service picker lists the device recognizer, standalone presets
and named gateways. A local voice edit saves before any gateway switch.
If a gateway save fails, check the separate voice status before retrying.
For AX choose Custom endpoint to use the standalone connection. Save endpoint
updates that connection independently. Test connection probes its saved URL.
Save gateway settings activates a route change for new sessions.
Default translation is off.
Read aloud uses system voices on Mac, iPhone and iPad unless the host has
a TTS route. On Windows it needs that route. Change all services using a profile before removing it.
A blank key retains the saved credential
only for the same profile and root. A final `/v1` is optional.

| Service | Request | When it runs |
| --- | --- | --- |
| AX agent (Mac only) | Anthropic-compatible `/v1/messages` through the AX proxy, bearer or x-api-key | A new AX agent session uses the chosen endpoint and model |
| Translation agent | Bearer `/v1/chat/completions` | On Chinese Send and as assistant prose arrives in an enabled Codex, Claude or DSH session |
| ASR | Bearer multipart `/v1/audio/transcriptions` | The composer microphone is enabled and a recording is submitted |
| TTS | Apple system voices or bearer `/v1/audio/speech` with MP3 output | Read aloud uses the current Chinese translation when complete, otherwise the original. Gateway voice ID defaults to `alloy` |

For DeepSeek speech, select a gateway at `https://api.deepseek.com` with
an optional trailing `/v1`. Leave the ASR and TTS models blank. The host uses
[ASR](https://api-docs.deepseek.com/zh-cn/api/asr/) at `/v1/tools/asr`
with the recording as the only multipart field and
[TTS](https://api-docs.deepseek.com/zh-cn/api/tts/) at `/v1/tools/tts`
with WAV audio. Set Voice ID to `stella` (default) or `tide`. The existing
6 MiB audio limit applies. Other gateways retain the routes in the table.

On Mac, iPhone and iPad, System voice reads Chinese in Mandarin and switches to
an English voice for English words, including within a single reply. The
system needs the corresponding voices. For Mandarin dictation, select the
device recognizer in Voice input and set Language to `zh`.

iPhone and iPad have no LLM API editor. Voice input keeps the system
recognizer and language choice. A previous phone gateway is ignored.
When controlling a different computer, the viewer uses that host's configured
translation and speech routes for Codex, Claude and DSH. The host checks Agent
control for the selected provider before returning service availability
or running a request. It never shares gateway names, keys, models or the
glossary. Configure the host directly to make persistent changes.
Remote term corrections stay in the session's recent translation examples.

The API key is write-only. Roots must use HTTPS or loopback HTTP. A gateway sees the data needed by its
selected services. Manage AX app permissions in AX agent. The standalone
voice and AX tests exercise those standalone settings.

In **Settings → Agent → Translation**, choose these viewer preferences.

- **Never translate** applies to replies and reasoning only. The default
  skips text already in the target language. You can also exclude Chinese,
  English, Japanese or Korean. The viewer estimates language from script.
  It treats plain ASCII prose as English and may misidentify short phrases
  or other languages written with the same letters.
- **Reply and reasoning target** defaults to Simplified Chinese.
- **Draft target** defaults to English and applies to first prompts and
  follow-ups. Both targets offer Simplified Chinese and English. Changing
  a target never sends a message. If draft translation is in progress,
  changing its target leaves the original draft ready to edit.

For **Translation engine**, choose the remote gateway or
Apple on-device translation. The default gateway uses the host's encrypted
cache. Apple translation works on iOS 18 and macOS 15 or later. The system
can ask to download English and Simplified Chinese. This mode sends no
translation requests to a gateway and saves no translations to disk.
It skips gateway glossary and model review. A failed translation leaves
the original draft in the composer.

Choose **Original and translation** to keep both versions or
**Translation only** to show translated replies and the actual submitted
user message. Missing translations leave the original visible. Switching
display modes reuses the current translation. Switching engines clears
active translations and pending requests.

Use **Auto-translate** in New session. In a conversation, open the
upper-right **…** menu on iPhone or use the switch beside **Read
suggestion** on Mac or above the composer on Windows. The desktop switch
stays available while typing. A
configured translation route enables it by default for Codex, Claude and DSH desktop
sessions. Codex CLI and Claude Code CLI start with it off. Each choice is
saved on the viewer for that session. Turning it off cancels pending draft
translation, clears the in-memory translations and leaves original messages
visible. Requests already received by the gateway cannot be withdrawn.

The gateway translator keeps up to six small source/translation pairs per
conversation, across up to 32 recent conversations in memory. A settings
change or restart clears this context. The device glossary uses one
`Chinese = English` entry per line. Select a term in a draft or reply to set its
preferred translation. By default, only Chinese draft prose is translated
into English. With a Chinese target, Chinese prose stays unchanged. The original draft
waits for the normal delivery receipt. The local viewer shows each
original paragraph above the corresponding submitted text when it
can match the user turn. These pairs are in memory only.

The host caches successful translation results separately under
`translations.sqlite.enc`. It resolves the original session file from
its own catalog. The key includes the caller, provider, session, file,
direction, settings revision, term corrections and hashes of the original
and masked inputs. Initial drafts use a project scope until creation.
Retries can reuse a reviewed translation even when submission failed.
Manual retranslation requests a fresh result. Changing settings invalidates
previous results. Disabling translation removes viewer context and stops
lookups. The encrypted host cache survives restarts.

SQLite keeps up to 2,048 entries and 4 MiB of translation text in memory.
Muster atomically replaces an AES-256-GCM encrypted database image with a
fresh nonce. The random key stays in the host's gateway record: its
Keychain item on a Mac, a file sealed for the signed-in user on Windows.
An unavailable key disables persistence. Authentication failure discards
the cache. The provider's files remain unmodified.

Fenced and indented code, recognizable command lines, tools,
attachments, side chats and approvals stay out of translation. Inline
code is replaced by placeholders and restored locally. Use fences or
backticks for unusual commands and code fragments.

The gateway translates numbered segments. For a draft, the same model
checks the candidate against the original and glossary in a separate call.
A rejected draft can be translated and reviewed once more. If verification fails, the draft remains
editable and nothing is sent. Review can still miss semantic errors.
Live display updates use segment checks without the extra review call.

Muster automatically retries temporary connection errors, HTTP 408, 429
and 5xx responses, and incomplete translations. The first retry waits
two seconds. The wait doubles to at most one minute. Each draft or reply
snapshot has one ten-minute limit, including requests and waiting. Explicit
errors such as invalid credentials, refusal or failed review stop the wait.
Only translation repeats. Sending and creating a conversation still happen
once after a successful draft check. A newer snapshot supersedes retries for older text.

The viewer forwards assistant prose for translation as it arrives, even
when the reader scrolls back, collapses the work or backgrounds a Mac or
Windows window. On desktop, it also follows up to four recent enabled sessions
after switching away. Only those sessions are watched, with a bounded
tail read on handover. A disconnected follow stops until reopening the
session. Disabling translation, changing the route, losing access or
quitting ends the follow. A suspended phone catches up on return.

The viewer checks each prose line and table cell before requesting a
translation. With the default settings, a Chinese sentence with an English product name, acronym
or version stays in Chinese. In a mixed line such as “已完成。One step
left.” only “One step left.” goes to the translator. The same rule applies
to reasoning and manual retries. English sentences in a Chinese draft
stay in English. Both engines use this selection before making a request.

Each original paragraph appears above its translation. In comparison
mode an unchanged line in a mixed paragraph appears only in the
original. Translation only retains that line in the complete paragraph.
For Markdown pipe tables, the original stays intact. A translated comparison
grid below it preserves column order, numbers, commands and inline code.
A pending, incomplete or unchanged comparison leaves only the original.
Chinese-only paragraphs and unchanged text appear once. Rendered mode
formats translated prose as Markdown and formats inline text in table
cells. Raw mode preserves whole messages with their Markdown source.
The viewer considers up to 64 distinct assistant
prose records, starting with the live turn and filling remaining slots
from the open page, newest first. This includes prose in loaded work
groups and recorded reasoning shown by the provider. When older rows
appear or expand, the viewer asks for any missing translation by ID and
prioritizes these IDs even when the event queue is full. The viewer holds
up to 256 pairs or 8 MiB per session. Translation never requests missing steps. Starting a new prompt does not cancel
the previous answer. A manual request for another answer while busy takes
the next slot if that answer is still on the open page. One snapshot is
translated at a time per session. While a response grows, intermediate
updates coalesce and a translated prefix stays visible. Original text
remains available on failure. Each completed turn shows a single compact
action row under its final answer. Use the translation icon to request a
fresh Chinese translation, the speaker to read the answer aloud, or More
actions to adjust a term. Hover or use an accessibility reader for labels.
On Windows the three actions are in **Reply actions**.
The available actions depend on configured services. Interim steps keep
their translations without repeated controls. Translations cannot open
links or supply executable message parts.

### Voice input

The microphone records one 16 kHz mono WAV clip of at most 120 s. On macOS
and iOS the default provider recognizes speech on the device
(`SFSpeechRecognizer`), with no endpoint, model or key; the app asks for the
microphone and then Speech Recognition before it records. The locale is the
configured one, else Simplified Chinese for a Chinese system and English
otherwise. DeepSeek, OpenAI and a custom OpenAI-compatible endpoint are
available on every desktop, and on Windows one of them or the host's ASR
gateway is the only way. Their requests use HTTPS, or HTTP to loopback,
and carry at most 6 MiB of audio. The key is write-only and stays on the
transcribing device: in its keychain, or in a file sealed for the signed-in
user on Windows. Voice settings are local only, so a remote
member can neither read them nor spend the key. The transcript is appended
to the draft of the chat that recorded it. Use Settings › Agent › Voice input (ASR)
on Mac, Settings › General › Voice input (ASR) on iPhone and iPad, or
Settings › This device › Voice input on Windows.

## Command workbench

A complete top-level `sh`, `bash`, `shell`, or `zsh` Markdown fence in a user or
assistant text message can be reviewed for execution. Rust projects the original
code, language and an opaque content handle. Console transcripts, unlabelled code,
reasoning and incomplete streaming fences are display-only. Read-only subagents
cannot execute commands. Opening a preview does not execute anything.

The user confirms the exact code, device and working directory. Rust revalidates
the displayed content and the server revalidates the current directory. The
command runs in a separate window of the conversation's tmux session, leaving
existing interactive programs alone. The terminal tab provides the live terminal
and recent execution records; Start, End and Restart retain their existing scope
of the whole conversation terminal, including command windows.

Each execution has a durable record and a unique operation ID. A repeated or
ambiguous request cannot execute the command a second time. Each record retains
up to 32 KiB / 2,000 terminal history lines of output, an explicit truncation flag,
and a known exit code only after tmux reports completion. The retained pane
does not add tmux exit notices to captured command output. Commands may be
interactive; their window remains available in the terminal tab. Lost panes have
an unavailable outcome and cannot automatically send a fabricated result.

After completion, the initiating client waits for fresh provider idle evidence
(the final text can precede turn completion), then returns code, directory, exit code and
output to the original conversation through the existing AgentSend/Locked Use
path. Navigation cannot change the destination. Native authorization remains in
force. The server records the authenticated initiating device for automatic
return. While the phone is backgrounded, execution continues; return resumes
when Muster is foregrounded. After restarting the app, reopening the original
conversation restores the return intent from the server. A different device can
inspect the result and explicitly request its return, but cannot inherit the
original device's automatic-return consent.

The return operation ID is stable across clients and restarts. Pending/unknown
receipts are not automatically replayed. A late confirmed receipt repairs the
status without clearing or changing the currently open conversation's draft.
Local authentication cancellation keeps the result and displays an unconfirmed
return. Users can copy the output and inspect the original conversation.

Up to 32 records are retained per conversation. Starting another command can
rotate the oldest completed record only when its provider receipt is confirmed.
Unreturned/unknown records are preserved; a full set must be resolved before
another command starts. tmux pane identity is checked before reading or closing
it, including after a tmux server restart.

## Desktop Chat mode

Besides Code sessions (Claude Code in the Claude app, Codex threads in the
ChatGPT app), Muster reaches the apps' ordinary conversations: the Claude
app's "Claude" mode and the ChatGPT app's ChatGPT mode. These conversations
have no transcript on disk, so the target Mac reads and drives them through
Accessibility only. Every Muster app (iPhone, iPad, Mac) has a **Chat** tab,
left of Agents and Terminals, with Claude and ChatGPT at its top. The list
shows the conversations from a Mac the core picked. The ChatGPT list comes
from the app's own directory on disk; see
[CHAT_CATALOG.md](CHAT_CATALOG.md#desktop-chats-directory).

### Listing, opening and sending

- **Listing.** Host probes (`AgentChats`, `agent.view`) are read-only.
  Entering or returning to the Chat tab refreshes the full history
  (`full_history`, `agent.control`) on the picked Mac. Under that provider's
  queue it switches to Chat mode, opens Claude's View all page, and drains
  explicit history paging controls. Stable conversation ids are preferred;
  repeated titles without ids stay ambiguous. An incomplete Accessibility
  snapshot, unsupported paging or a timeout gives a warning, never a
  complete list.
- **Opening** a conversation (`AgentChatOpen`, `agent.control`) switches the
  app to Chat mode if needed, presses that conversation's sidebar entry and
  waits until the page shows it. The conversation must be on screen to be
  read, so opening changes what the Mac shows. Opening needs an unlocked
  console and a steady local input counter; a title-only entry must be
  unique in the sidebar.
- **New chat** opens an empty `<provider>-chat-new` session in Muster
  without touching the Mac. Its first send switches the app to Chat mode,
  presses New chat, drafts and sends; that send also works through Locked
  Use. The send answers with the conversation it became, and the chat view
  follows it. If the app has not named the conversation within the
  initial wait, delivery remains unconfirmed. Windows Claude Chat waits
  up to 20 seconds and keeps looking for the original receipt in the
  background. A status check never sends the message again.
- **Sending and Stop** use the Code-mode write rules
  ([ADR 0005](adr/0005-desktop-writers.md)): the page must resolve to the
  requested conversation before drafting and again before the press,
  exactly one prompt field and one send button, the exact draft echoed, the
  local input counter unchanged, and no automatic retry after a press whose
  outcome is unknown. When the echoed draft has no send button, Muster
  focuses the prompt through Accessibility once and looks again, because
  Claude shows its send button only while the prompt has focus. It waits up
  to 2 s for one enabled send button, because ChatGPT enables Send a moment
  after the draft lands. After a send the page is observed for 60 s even
  without a watcher, so the reply and ChatGPT's automatic title are
  recorded.
- **Scope.** Chats have no approvals or question cards. Files and Git are
  hidden because a chat has no working directory. Chats take text only:
  Rust offers no attachments for them and the daemon rejects any.
- **Locked Use** needs a requester with an enrolled presence key. Only
  phones enrol one, so a desktop cannot send to a locked Mac
  ([ADR 0004](adr/0004-locked-use.md)).

### The picked Mac

Every Mac signed in to the same account lists the same conversations under
the same ids, so the core asks every reachable desktop (`AgentChats`, after
`DeviceInfo` shows `agent.chat`) and picks one
(`muster-app-core/src/chat_hosts.rs`). The app must be running and not held
by an agent operation. Preferred are, in order: the app already in Chat
mode, then no agent session of that app running (`agent_working`), then no
chat operation in progress, then the nearest (this Mac first). The picked
Mac is kept while it stays usable and is named in the list's footer; when
it is not, another is picked and a toast says why. With no usable Mac, the
list says why for each one.

On a Mac the Chat and Agents tabs are split: the list on the left quarter,
the conversation on the right, and a welcome page there until a
conversation is chosen. The core names the tab a screen belongs to
(`ViewModel.workspace`); the shell only lays it out. Agents is the default
root after network activation, and the legacy Home intent maps to it.

### One lock per app per Mac

Agent operations (send, answer, stop, and the session selection before
them) and chat operations (open, send, model and effort) drive the same
app, so each takes that app's lock for its whole duration and releases it
when done, success or failure (`muster-agent/src/desktop_lock.rs`).

- The lock is a file in
  `~/Library/Application Support/Muster/desktop-locks/<app>.lock`, shared by
  every daemon of the user; a development daemon with `$MUSTER_DIR` uses the
  same directory. It is created atomically (a private file hard-linked into
  place) and removed only by its holder, identified by a random token.
- It expires after at most five minutes, so a daemon that dies holding it
  blocks nothing longer. An expired lock is moved aside, checked and only
  then removed, so a fresh lock placed meanwhile survives.
- An agent operation waits up to 30 s for the app. A chat operation waits
  up to 20 s behind another chat operation but fails at once with `BUSY`
  when an agent operation holds the app. The client then picks another Mac
  and opens the conversation there, once. A chat send that meets `BUSY`
  moves the chat view to another Mac without resending; the draft stays in
  the composer and the user sends again.
- The catalog reports `busy` (`agent` or `chat`), so a list never picks a
  held Mac.

### Agents return to Code

Before an agent session is selected, its app is brought back to its Code
(Codex) mode: from Chat mode, from its settings, and from a dialog over the
page. Claude's `/settings/…` pages are left through Go › Code and ChatGPT's
settings through "Back to app". Of a dialog, only its Close or Dismiss
button is pressed; a dialog without one, such as a delete confirmation, is
left alone and the selection fails. Chat operations leave settings and
dialogs the same way on their way to Chat mode. An app that shows no mode
these rules know is not touched.

### Session ids and messages

Session ids are `claude-chat-<uuid>` from claude.ai's `/chat/<uuid>` page
and `codex-chat-<id>` from a ChatGPT `/c/<id>` URL or the sidebar link
marked current; otherwise the id is derived from the title. The Claude
app's sidebar lists titles while its pages carry ids: opening a title-only
row answers with the page's own session, and the list shows that id from
then on. A ChatGPT title-only conversation renamed on screen (same opening
message) keeps its id while the daemon runs.

Messages are what the page renders, parsed in Shared Rust
(`muster-agent/src/desktop_chat.rs`): controls and status regions are
skipped, and lists and headings become Markdown. Message ids are positional
(`ax<generation>-<index>`), so a streaming reply updates in place; a page
that no longer matches the known prefix starts a new generation and
watchers reload. A shorter snapshot (a partial walk) changes nothing. The
daemon reads the page every second only while an agent watch is open, and
otherwise every three seconds for process liveness only. History is what
the app currently renders; it is kept in memory and not saved. A ChatGPT
turn can still carry a localized "thought for" line from the page.

### App rules

These are the Accessibility shapes the parser and the drivers expect. They
follow the apps' current versions and change with them.

- **Claude:** a Mode radio group ("Claude" / "Code", which can read "Code,
  working"); a "New" sidebar button; recents are title buttons, each with a
  "More options for <title>" menu; the prompt is "Write your prompt to
  Claude". Turns are articles with a "You said:" heading.
- **ChatGPT:** "Switch mode, current mode: …" opens a menu whose entries
  read "ChatGPT Create, learn, and explore" and "Codex Build, debug, and
  ship". The sidebar has Pinned, Projects and Recents. Project rows carry
  "Project actions for …" and are not chats; a project's chats are listed
  under it. A conversation row carries "Chat actions" and "Pin chat". The
  new chat page offers Chat and Work: Muster selects Chat before a new
  chat's first message and refuses to send from a Work page. Turns are split
  at "You said:" and "ChatGPT said:"; the disclaimer and the "Latest
  response" landmark are not message text.

### Model and reasoning effort

Use the model control in the composer to choose a model and reasoning
effort on mobile. The Mac also offers **Model and effort** in the session
header. The core requires `agent.options.v1` from
the Mac before sending the options RPCs for a coding session; older hosts
show an update request. Read-only and cloud sessions have no entry. The
daemon resolves and selects the requested native session, keeps its
controller, and holds the same provider queue as other native operations.
Reads and writes require an unlocked, idle console. The native adapter
scopes all controls to that session's web area, rejects incomplete or
ambiguous menus, and reads back the selection before reporting success.
Model names and independent effort-menu choices come from the live enabled
entries. Unsupported controls are explained in the panel instead of
reporting a change.

The chat view's model button reads the choices from the app on the Mac
(`AgentChatOptions`, `agent.control`, unlocked console): it shows the
conversation, opens the picker next to its prompt, reads it and closes it
without a new choice. Choosing a model (`AgentChatSetOptions`) presses that
entry and is confirmed by the picker's label (Claude) or a fresh read
(ChatGPT). Names come from the app's own list; a description is display
only.

- **Claude:** models in the main list can be chosen. The effort is read
  from "Effort <level>". Its levels and "More models" are submenus that open
  on hover only: AXPress, AXShowMenu and focus leave them closed, so they
  are not offered for an existing conversation.
- **ChatGPT:** the models behind "Select model" can be chosen. The effort is
  the "Power" slider, read from the panel's status (for example "Medium, 2
  of 5."). It moves with the arrow keys and exposes no settable value. Its
  nested parts all span the whole track, so AXPress on the track clicks its
  centre and lands on the middle level. While Power is below the middle
  level, Muster offers one effort choice, "Middle": it reads the level
  again, presses the track only if still lower, and confirms the middle
  level. At or above the middle nothing is offered, and a "Middle" request
  changes nothing, because a centre click would lower it. Any other effort
  is refused before anything moves. The slider has no AXSlider element:
  its real thumb is hidden from Accessibility, and keyboard control lives
  on the "Power" menu item. The app's picker marks every Power option as
  not requiring explicit selection, so no per-option buttons appear.

Any other effort change in either app would need synthetic keyboard or
pointer input, which the Accessibility-only rule excludes; such a request is
refused before anything moves on the Mac, with the app's reason.

A new desktop session can also be created with a model and effort; the
form-picker rules for that are part of native session creation
([ADR 0007](adr/0007-native-desktop-sessions.md)).

### Diagnostics

On the Mac:

- `muster debug ax-chat Claude|ChatGPT` gives a read-only report of mode,
  sidebar, conversation and composer.
- `muster debug ax-chat-options Claude|ChatGPT` opens and closes the model
  picker, listing entries and Accessibility actions.
- `muster debug ax-chat-mode "<Claude|ChatGPT> <chat|code>"` switches the
  app's mode either way under the navigation guards.
- Saved `muster debug ax-dump` output can be parsed with
  `MUSTER_AX_DUMP=<file> MUSTER_AX_APP=claude|codex cargo test -p muster-agent dump_file -- --ignored --nocapture`.
- `muster chats`, `chat-open`, `chat-options` and `chat-set` exercise the
  RPCs.

On Windows, `muster debug ax-code` is a read-only report, in counts and
flags only, of what the Codex desktop thread adapter sees: Codex processes
and windows, the snapshot, dialogs, page address kinds, the composer
verdict, Chat actions buttons, and Send and Stop buttons. It presses,
focuses and copies nothing, and only the PC's own user can run it
([ADR 0005](adr/0005-desktop-writers.md)). On a Windows host Muster only
sends prompts to Codex desktop threads: clients offer no Stop, cards, model
choice, organization or completion there, and the Windows daemon refuses
them. Chat-mode conversations are not limited this way.

## Display cache and update boundaries

Shared Rust keeps display-only session lists and messages in
`view-cache-v1`, scoped by network, source host and session (chat catalogs
by network and provider). Pending questions, permissions and send results
are never restored from the cache. Entering a conversation first establishes the authorized watch.
After a matching session state, the cache read runs alongside the history
connection. A cold Codex reader can send recent records before accounting
finishes. Only the final response supplies the reconciled history and its
cache proof. The request
carries the first and last ids and a hash of the cached prefix; the server
returns the mutable last message plus new messages in bounded pages. A
missing cursor or rewritten prefix invalidates the cached range. Older
peers ignore the proof and return their usual tail. Archived agent sessions
are excluded from restored caches and live catalogs; an ordinary ended
session stays visible until it is archived. Cache writes coalesce streaming
updates and use private files; memory and disk are each bounded to 64 MiB.
Cache or disk errors never authorize an operation or prevent a live
refresh.

Rendering coalesces reducer events within a 16 ms frame. Unchanged
presentation metadata and an unchanged chat-content revision produce no
encoded snapshot or shell callback. Chat timelines are reused until
messages or running state change, and hidden conversations are left out of
other screens. Round-trip time and uptime alone do not invalidate the agent
and chat workspaces; their latest values stay in Rust and appear on detail
pages. Permission, lock, cover, membership and connection changes still
invalidate at once. Unchanged Apple message blocks skip body and Markdown
evaluation. Changed message caches are encoded once per frame, with an
explicit flush before switching conversations or terminating; repeated
identical events do not rewrite the cache.

The Agent and Chat lists keep only their displayed sections and selection
ids. Row closures capture the core and scalar presentation values rather
than the whole view model or catalog. `ChatView` receives only chat data,
so SwiftUI row comparison does not traverse unrelated session arrays.

## Validation

- Conversation view, composer and voice tests are listed in
  [ADR 0010](adr/0010-conversation-view.md#verification).
- Command workbench: the isolated real-tmux test covers an occupied
  original shell, literal working directory characters, nonzero exit
  status, recorded output after reconnect and end, duplicate prevention,
  directory-change rejection, initiating-device persistence and bounded
  large output. Reducer tests cover original-conversation delivery and
  unknown outcomes. Handler tests cover terminal control and read access and
  routing. An installed-daemon run against an independent Codex CLI
  conversation returned exactly one result for both a normal completion and
  a still-generating provider, which visibly waited before sending; see the
  [release evidence](validation/DESKTOP-RELEASES-2026-09-29-TO-10-26.md#2026-10-20-mobile-conversation-workbench-and-mac-c-acceptance-1072--build-63).
- Desktop Chat mode: Rust unit and integration tests cover the parser on
  fixtures modelled on the observed trees (ChatGPT's mode menu, project
  rows and Chat/Work page, and the Claude app's sidebar), session ids,
  transcript growth and reset, title aliasing and rename following, the
  service projection, the platform gate, and the app-core list, open, live
  update, model choice, new chat and follow flow against a fake daemon.
  `desktop_lock` tests cover one holder at a time, the capped expiry and
  takeover, and agents waiting for chats while chats give way to agents.
  Live runs on a Mac listed, opened and read conversations, chose models,
  sent one message through each app, and exercised the ChatGPT Middle rule
  and the lock between agent and chat operations.
- Not verified live: leaving Claude's or ChatGPT's settings and closing a
  dialog (unit tests only), the Mac split view and Chat tab on a screen, a
  Locked Use chat send from a phone, and model and effort changes for
  existing coding sessions. Device installation, provider receipt, physical
  mobile UI and OTA verification are separate release gates; compilation
  alone does not establish them.

### Managed CLI selection

The local settings editor preserves CLI policy with a distinct save action. Translation and speech choices remain independent.
The shared Rust core validates host choices and rejects stale handles.
Personal CLI models and managed selections are mutually exclusive.
See [model gateway](MODEL_GATEWAY.md).
