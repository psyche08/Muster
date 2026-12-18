# ADR 0392: Render Mermaid diagrams and offer raw message text

- Date: 2026-12-07
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted; source, tests and Apple builds verified, iOS device acceptance and two fixes recorded below)
- Domain: conversation-ui
- Related: [ADR 0003](0003-confirmed-conversation-workbench.md), [ADR 0029](0029-bounded-conversation-projection.md), [ADR 0041](0041-macos-transcript-geometry.md), [ADR 0276](0276-windows-chat-markdown-and-composer.md), [ADR 0373](0373-settings-general-about-and-acknowledgements.md)

## Context

The Apple shells render conversation Markdown with MarkdownUI by default.
Agents often answer with Mermaid diagrams, which showed only as their source
in a code block. There was also no way to read a message's raw text: tables,
lists and escaped characters were only ever shown rendered.

ADR 0276 rejected an embedded browser for Windows Markdown because it adds a
navigation surface and bypasses the native reading anchors.

## Decision

- **Shared Rust.** `muster_terminal::commands::parts` turns a complete
  top-level fence whose language is `mermaid` into a
  `MessagePart { kind: "mermaid" }`. It carries the diagram source and is
  never executable.
  - Shells show any part kind they do not know as code.
  - The Android, HarmonyOS and Windows shells previously treated every kind
    except `code` as prose. They now test for `markdown` instead, so a
    Mermaid part stays a code block there.
- **Rendering on iOS and macOS.** A hidden, offscreen `WKWebView` turns the
  diagram into a PNG, which the row shows as a native image. The renderer is
  never displayed and takes no input, so it is not a browser surface:
  - It loads only its blank page, from `loadHTMLString` with no base URL,
    under a deny-all Content-Security-Policy and a content rule list that
    blocks every load except `about:` and `data:`. The navigation delegate
    refuses everything after that page.
  - It uses a non-persistent data store and has no URL scheme handlers.
  - Its only JavaScript is two bundled files, injected as user scripts.
    Mermaid 12.4.1's `mermaid.min.js` (5.5 MiB) is checked against its
    SHA-256 `9b5293fd4b93ee841010d1089147c585d2a29a7f9605070d2a0d8d3c32f90820`
    before loading; the npm tarball matched its published SHA-512 integrity.
  - Diagram text reaches the page as a `callAsyncJavaScript` argument, never
    as script text. Mermaid runs with `securityLevel: 'strict'` and no HTML
    labels, and its theme follows light or dark.
  - Renders run one at a time with a 15-second timeout. The web view is torn
    down after 60 seconds idle.
  - Results, failures included, are cached by source hash, color scheme,
    100-point width bucket and scale, so recycled rows never render again.
  - Rows keep a known height while rendering (ADRs 0029 and 0041).
  - A diagram that fails shows its source as a code card with a short note.
    Long-press or right-click copies the source.
- **Rendered or raw.** A shell-local display preference,
  `conversationRendering`, defaults to rendered.
  - **Raw** shows every message (user, assistant, reasoning) as its plain,
    selectable source, fences included, and renders no Mermaid.
  - **Where to switch it:** Settings › Appearance, the iOS conversation's
    "…" menu, and the macOS session header's style menu.
  - **Re-measuring:** it joins the recycled rows' appearance key, so rows are
    measured again after a switch.
  - **Scope:** like the conversation style, it changes display only, not
    what Shared Rust projects.
- **Acknowledgements.** The acknowledgements page (ADR 0373) gains a
  "bundled scripts" section. It lists Mermaid and the libraries its bundle
  contains: cytoscape, d3, DOMPurify, elkjs, KaTeX and lodash.

## Alternatives

- **Draw Mermaid layouts natively, in Swift or Rust.** That means
  reimplementing Mermaid's many diagram types and layouts.
- **Use a remote rendering service.** It would send conversation content off
  the device.
- **Show an on-screen web view per row.** That brings back the browser surface
  ADR 0276 rejected, and row heights would become unstable.
- **Store the toggle in Shared Rust.** It is a pure display preference like
  the conversation style, so it stays in the shell.

## Consequences

- Mermaid diagrams render offline on Apple devices. The app grows by about
  5.5 MiB.
- Android, HarmonyOS and Windows show Mermaid as code until they get their own
  renderer.
- A Mermaid update means replacing the file, its pinned digest, and the
  acknowledgements row.

## Verification

- **Rust:** `cargo test -p muster-terminal` passed: 55 tests, 3 ignored. That
  includes the two new Mermaid split tests.
- **Swift:** `swift test` ran 153 tests with no failures. Eight new
  `MermaidRenderingTests` run a real offline render, check the cache key and
  the raw/rendered choice, and confirm that a navigation from JavaScript is
  refused.
- **Diagram types:** a probe rendered 12 types (flowchart, sequence, class,
  state, ER, gantt, pie, mindmap, timeline, gitGraph, journey, quadrant) in
  light and dark.
- **iOS build:** the iOS Simulator app builds, and its `MusterUI` resource
  bundle holds the three Mermaid files with the expected digest.
- **Not built:** the Android, HarmonyOS and Windows one-line changes were not
  compiled here.
- **Pending:** rendering inside the iOS app on a device.

## Device acceptance: iOS (2026-12-07)

A wired iPhone ran a Debug build of `main` at 80f1b6fc (1.4.6 (165)),
driven through Xcode's Device Hub.

- **Mermaid: passed, with one cosmetic defect.** A flowchart in a
  conversation rendered as an image. A broken diagram fell back to its
  source card with the note. Edge labels such as "ok" looked struck
  through: the edge line showed through each label.
- **Rendered or raw: defect.** Switching to raw from the conversation's "…"
  menu, or in Settings, stored the choice, but the open conversation stayed
  rendered. Raw text appeared only after leaving and reopening it.

## Fixes after device acceptance (2026-12-07)

Both continue this decision.

- **Edge labels.** With SVG labels, Mermaid draws edge-label backgrounds at
  half opacity. After rendering, `mermaid-render.js` appends a
  `#<id> .edgeLabel rect{opacity:1}` style to the SVG, so labels sit on an
  opaque box as Mermaid's HTML labels do.
- **Live switch.** Transcript rows are hosted outside the SwiftUI tree, in
  UIKit and AppKit collection views, and each row receives the
  representable's environment with `.environment(\.self, …)`. After a
  display preference changed, the row was rebuilt with the new
  environment, but views nested inside it, such as the `MessageBubble`
  inside `ConversationBlock`, still saw the old value. Only a view at the
  row's root saw the new one. Rows now also set the four values that make
  up their appearance key (conversation style, rendering, color scheme and
  text size) one by one, on iOS and macOS.

Verification of the fixes:

- Headless Chrome rendered a flowchart with labelled edges through the
  same renderer script, before and after the change, in light and dark.
  The labels now hide the edge behind them.
- `MusterMobileTests` gains `testRawTextSwitchRedrawsTheOpenConversation`.
  It shows a pushed conversation under a root that reads the preference,
  switches it, and compares the row's height with a conversation opened
  raw. On an iOS 27 simulator it failed before the fix (181.7 against
  243.7 points) and passes after it. The rest of `RecycledConversationTests`
  is unchanged by the fix: two scrolling-geometry tests fail on this
  simulator both before and after it.
- `MacConversationTests` gains the same test for the macOS
  `RecycledConversation`. It failed before the fix (157 against 210
  points) and passes after it. The other 17 tests in that class pass.

