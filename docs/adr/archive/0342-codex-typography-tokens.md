# ADR 0342: Codex typography tokens for the Agent-session surfaces

- Date: 2026-11-27
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Implemented. macOS package tests and both Apple Release builds passed.
  The iOS simulator suite passed 31 of 34 tests. Installation on a Mac or a
  physical iOS device and visual acceptance remain pending.)
- Domain: conversation-ui
- Related: [0086](0086-dsh-session-chrome-and-trace.md) (session chrome and
  conversation styles), [0106](0106-deepseek-harness-session-adaptation.md)
  (DeepSeek process rows), [AGENT_INTERFACE.md](../../AGENT_INTERFACE.md)

## Context

The owner asked for Muster's Agent-session interface to use the same fonts and
sizes as the Codex desktop app. The Apple shell set type in about 135 places
across the session list, conversation, code blocks and diffs, tool rows,
question and approval cards, composer, session header and metadata text. Most
of those used SwiftUI text styles such as `.caption` or `.subheadline`. On
macOS these styles are much smaller than Codex: `.caption`, `.caption2` and
`.footnote` are 10pt, `.subheadline` is 11pt, `.callout` is 12pt and `.body`
is 13pt. A few places used fixed sizes from `ChatStyle`, `DeepSeekChat` and
`SessionChromeMetrics`. There was no single table to compare with Codex.

### Codex baseline

Source: the installed Codex desktop app (`/Applications/ChatGPT.app`, bundle
`com.openai.codex`, version 26.1120.50957), read from its `app.asar` without
using the app. The main stylesheet is `webview/assets/async/4ff0598cbb79.css`;
the Markdown module is `70bc91d30928.css`; the settings and the root
variables come from the JavaScript chunks `858935`, `976185` and `49792`. The
extracted copy was temporary and has been deleted.

At launch, the Electron window sets these variables on `<html>` and `<body>`
from the appearance settings. `sansFontSize` defaults to 14 (range 11–16) and
`codeFontSize` defaults to 12 (range 8–24). With the defaults, the variables
are `--font-ui-size` 14px, `--text-base` 14px, `--text-sm` 13px, `--text-xs`
12px, `--text-lg` 16px, `--text-heading-sm` 18px and `--font-code-size` 12px.
`--codex-chat-font-size` resolves to 14px and `--codex-chat-code-font-size` to
12px. Tailwind's `--spacing` is 0.25rem (4px).

Fonts: the default theme has no font override, so `--font-ui-family` resolves
to `--font-sans-default` (`-apple-system`, `system-ui`, …), which is SF Pro on
macOS. Code uses `ui-monospace, "SFMono-Regular", "SF Mono", …`, which is SF
Mono. The bundle also ships OpenAI Sans, but uses it only for ChatGPT web
accounts that are enrolled in it (`useOpenAISans`) and for a few
`font-openai-sans` elements outside these surfaces.

| Role | Codex source | Size | Weight | Line height |
| --- | --- | --- | --- | --- |
| Conversation body | `text-size-chat`, `MarkdownRoot` | 14px | 430 (body) | 1.625 (22.75px) |
| Secondary text | `text-size-chat-sm`, `text-sm` | 13px | 430 | 1.25/0.875 (18.57px) |
| Metadata | `text-xs` | 12px | 430 | 1/0.75 (16px) |
| Badges, counters | `text-[11px] leading-[14px] font-medium` | 11px | 500 | 14px |
| Smallest marks | `text-[10px] leading-none` | 10px | — | 10px |
| Markdown h1 / h2 / h3 / h4 | `Heading` | 1.5 / 1.25 / 1.125 / 1em | 600 | 8 / 7 / 7 / 6 quarter-ems |
| Inline code | `InlineCode` | 0.92em | — | — |
| Code block, diff | `text-size-code`, `--diffs-font-size` | 12px | normal | `--diffs-line-height` 1.8 |
| Tool output | `text-size-code-sm leading-5` | 11px | — | 20px |
| Markdown table | `--markdown-small-font-size` | max(12px, 0.875em) | — | — |
| Sidebar row | nav row `text-base` | 14px | 430 | 1.5 (21px) |
| Session title | `text-conversation-title font-[510]` | 13px | 510 | `text-sm` |
| Tool / command row | `--slot-line-height` | 14px | — | chat size + 8px (22px) |
| Composer | `--line-height-composer` | 14px | — | 20px |
| Controls | `--control-font-size-md`, `--text-button-composer` | 13px | — | 18px |
| Screen title | `text-heading-sm leading-6 font-semibold` | 18px | 600 | 24px |

Markdown spacing: one quarter-em is the body size / 4. Paragraphs are four
quarter-ems apart (1em). Headings have four quarter-ems above. Below, h1 has
two, h2 and h3 one, and h4 none. Code blocks have five above and below.

Tracking is `--tracking-normal` (0) for these roles. `--tracking-wide` belongs
to the `--font-text-*` design-system scale, which these surfaces do not use.

Not found in the source: separate type for question or approval cards, a
code-block language label, or sidebar section headers apart from the folder
row (`text-base`). These rows use the nearest token, listed below as "nearest".

## Decision

Add one typography table, `ChatFont`, to `ChatStyle.swift`, beside the existing
`ChatStyle` and `ChatPalette`. Every Agent-session surface takes its type from
it through `.chatFont(_:)`, which sets the font and the line spacing for the
token's line height. MarkdownUI reads the same tokens for point sizes and
relative line spacing. A token holds the macOS size, the iOS Dynamic Type
style, weight, design (default or monospaced), line height multiple and a
style scale. It is presentation only: no session, provider or send state, and
no new state of any kind.

- **macOS** uses the Codex values above as points.
- **iOS** keeps Dynamic Type: each role names a text style. The size is that
  style's size at the user's setting (`UIFont.preferredFont`), times the
  token's scale. Body uses `.body` (17pt at the default setting), secondary
  and code `.subheadline` (15pt), metadata and tool output `.footnote` (13pt),
  badges `.caption` (12pt) and marks `.caption2` (11pt). This keeps the Codex
  order of sizes at iOS sizes. The editor still scales itself with
  `UIFontMetrics` from the composer token's size.
- Line height is a multiple of the size. `lineSpacing` adds the difference
  between that height and the system font's natural line height
  (ascender − descender + leading), and never goes below zero.
- Font family: SF Pro and SF Mono, the system fonts that Codex itself selects
  by default. No font files are bundled.

Conversation styles keep their documented differences on top of the Codex
table. Codex uses the table unchanged. Claude's body and composer are 1.125×
(15.75pt on macOS) on a 1.575 line, and its replies keep the Georgia family and
16pt paragraph gap. DeepSeek's body uses a 1.5 line and a 14pt paragraph gap.
DSH's process-row sizes were 13pt secondary and 11pt code. These equal
`secondary` and `codeSmall`, so `DeepSeekChat` no longer defines its own
sizes. The session header (ADR 0086) keeps its geometry but takes its type
from the tokens; `SessionChromeMetrics` drops its four font sizes.

### Muster before and after (macOS)

| Surface | Before | After token |
| --- | --- | --- |
| Conversation body, user message | 14pt, line spacing 0.28em (~20.6pt line) | `body` 14pt / 22.75pt |
| Markdown h1 / h2 / h3 | 1.5 / 1.25 / 1.1em; margins 20/10, 18/8, 16/8pt | `heading1–3` 1.5 / 1.25 / 1.125em, Codex lines and margins |
| Markdown h4 | MarkdownUI default | `heading4` 1em semibold |
| Paragraph gap (Codex style) | 12pt | 1em (14pt) |
| Inline code | 0.93em | 0.92em |
| Code block text | 0.93em (13pt), line spacing 0.25em | `code` 12pt / 21.6pt, margins 1.25em |
| Markdown table | body size | 0.875em |
| Workbench code part | 13pt mono, line spacing 5 | `code` |
| Diff lines (conversation) | 12pt mono | `code` |
| Turn changes, work-tree file view | `.caption` mono (10pt) | `code` |
| Diff file path | `.subheadline` mono (11pt) | `secondary` (Codex diff headers are sans) |
| Tool / activity rows | 14pt | `toolRow` 14pt / 22pt |
| Tool arguments and output | 12pt mono | `code` |
| Notices, compact tool output, DSH row bodies | `.caption` mono (10pt), 11pt mono | `codeSmall` 11pt / 20pt |
| Session list row title | `.body` medium (13pt) | `sidebarRow` 14pt regular |
| Session list section title | `.subheadline` semibold (11pt) | `sidebarRow` (Codex folder row) |
| Row metadata, state, counts, errors | `.caption`, `.caption2` (10pt) | `caption` 12pt |
| Launch badge | `.caption2` semibold (10pt) | `badge` 11pt medium |
| Search snippet, secondary labels | `.callout` (12pt), `.subheadline` (11pt) | `secondary` 13pt |
| Session header title / crumbs | 14pt medium / 14pt | `sessionTitle` 13pt medium / regular |
| Header chips | 12pt | `caption` 12pt |
| Header view tabs | 13pt medium (iOS 15pt fixed) | `secondary` medium (iOS 15pt Dynamic Type) |
| Composer text | inherited 14pt | `composer` 14pt / 20pt |
| Composer provider label, Use button, side controls | 12pt, `.callout`, `.caption` | `control` 13pt / 18pt |
| Card titles (Question, Approval, Run) | `.headline` (13pt bold) | `body` semibold (nearest) |
| Card body, question prompt, options | 14pt, `.body` (13pt) | `body` (prompt medium; selected option semibold) |
| Card option detail, errors | `.callout` (12pt) | `secondary` |
| Wrap-up option buttons | inherited, medium | `control` medium |
| Queue header / item / button | `.caption` medium, `.subheadline`, `.caption` semibold | `caption` medium, `secondary`, `control` medium |
| Screen titles (Your agents, Run in your workspace) | `.title2` semibold (17pt) | `screenTitle` 18pt / 24pt |
| Code-block language label, recent-runs label | `.caption2` semibold + tracking | `badge` semibold, tracking kept (nearest) |
| Disclosure chevrons | `.caption`, `.caption2` | `caption`, `micro` (same glyph size as before or larger) |

Icon glyphs sized by fixed numbers (send and stop buttons, attachment, header
icon buttons, jump-to-latest, copy) are geometry, not text roles, and are
unchanged. The trace page keeps its DSH sizes in `SessionChromeMetrics`.

### Differences from Codex

- Weight 430 (Codex's Electron UI weight) and 510 (session title) do not exist
  as SwiftUI system weights. Muster uses regular (400) and medium (500).
- A CSS line height also centres a single line in a taller box. SwiftUI line
  spacing only adds space between lines. Single-line rows therefore keep their
  current heights; the diff and tool rows keep their padding, because the task
  allows only spacing that the type change itself requires.
- iOS sizes follow Dynamic Type instead of Codex's pixel values, because there
  is no Codex iOS baseline in this bundle and the task requires Dynamic Type.
  The session header (iOS chips and tabs sit in fixed-height strips) stops
  growing at the default Dynamic Type size. This matches the fixed sizes it
  had before.
- The iOS text editor keeps UIKit's natural line height; only its size comes
  from the token.
- Claude and DeepSeek keep the deltas listed above. They are deliberate looks
  that the owner can choose, not Codex.

### Windows and HarmonyOS

Neither shell is changed in this decision. The table can be reused on both:

- **Windows** (WinForms) sets fonts in points, one control at a time
  (`Segoe UI`, `Consolas`). Codex itself selects Segoe UI and Consolas on
  Windows through the same font stacks. A shared static table can give the
  sizes at 0.75pt per Codex pixel (body 10.5pt, secondary 9.75pt, metadata
  9pt, code 9pt). Line height can only be set for `RichTextBox` paragraphs
  (`PARAFORMAT2`); other labels keep GDI's natural line height.
- **HarmonyOS** (ArkUI) has about 230 numeric `fontSize(...)` calls, 95 of
  them in `AgentViews`, `ChatViews` and `Markdown`, and very few
  `lineHeight(...)` calls. An `.ets` constants module with `fp` sizes and
  `lineHeight` values from this table would apply directly, using the system
  HarmonyOS Sans and `monospace` families.

Each port is its own change with its own build and device check. The Android
shell is outdated and was not considered.

## Alternatives

- **Keep SwiftUI text styles and only change which style each surface uses.**
  Rejected: macOS text styles cannot express 12, 13 or 14pt as caption or
  secondary roles, and they have no line height.
- **A second typography file.** Rejected: the task asks for one system;
  `ChatStyle.swift` already holds the conversation palette and style.
- **Bundle OpenAI Sans.** Rejected: Codex's default UI is the system font, and
  font files are not to be copied into the repository.
- **Fixed macOS sizes on iOS too.** Rejected: that would remove Dynamic Type.

## Consequences

- macOS session text becomes larger and closer to Codex: metadata goes from
  10pt to 12pt, secondary text from 11–12pt to 13pt, and the conversation body
  gets Codex's 1.625 line height. Lists and cards get taller.
- The session list row title loses its medium weight, as in Codex.
- Every surface listed here now changes with one token, and the unit tests
  hold the Codex numbers.
- Out of scope and unchanged: trace page, terminal, network, Multica, setup,
  keyboard and toasts.

## Verification

The coordinating session ran these checks in the primary checkout of
`feature/refactor` on 2026-11-28.

- All 130 macOS Swift package tests passed on the final full run. The six
  `ChatTypographyTests` cover token sizes, weights, designs, line heights,
  line-spacing arithmetic and the Claude and DeepSeek differences.
- The initial full run had one failure. After an explicit jump to the latest
  message, `testRecyclingPrependGrowthResizeAndRelease` measured a 90 pt gap
  against a limit of 5 pt. The same test passed three consecutive isolated
  runs and the final full run. The cause remains undetermined.
- The `MusterMac` (arm64 macOS) and `MusteriOS` (generic iOS device) schemes
  both built successfully in Release with `CODE_SIGNING_ALLOWED=NO`.
- The Debug `MusterMobileTests` suite ran on an iPad mini (A17 Pro) simulator
  with iOS 27.0. The initial link of Xcode's dynamic `MusterUI` package product
  failed on unresolved Rust FFI symbols. Passing the arm64 iOS simulator
  `libmuster_ffi.a` through `OTHER_LDFLAGS` along with VideoToolbox, AVFoundation,
  CoreMedia and CoreVideo allowed the suite to run. Of 34 tests, 31 passed and
  three failed with four assertions.
- Two failures reproduce observations recorded in [ADR 0106](0106-deepseek-harness-session-adaptation.md).
  The exported log lacked the expected high-CPU stack sample, and the built-in
  keyboard had no window after switching back to it. The keyboard fixture
  constructs the editor directly with a fixed 16 pt font. This decision left
  the editor's keyboard-switching code and the stack monitor unchanged.
- `testEarlierPagesDuringAnActiveGestureKeepTheReadersRow` reported the other
  two failures. The same row moved from −1 pt to 27 pt after older messages
  arrived and stayed at 27 pt after the gesture ended (4 pt tolerance). The
  test tracks the first message, while the controller prioritizes rows
  starting within 0.5 pt of the viewport top or below it. A row starting at
  −1 pt falls outside that priority group. The typography change preserved
  the test and controller but changed the Markdown metrics used by its rows.
  The run did not record which row the controller anchored. Attribution of
  the 28 pt shift remains open without a matching pre-change run.
- Visual acceptance remains pending. Compare the session list,
  conversation (Markdown headings, lists, code blocks and tables), tool and
  activity rows, turn changes and diffs, question and approval cards, queued
  messages, composer and session header with Codex at its defaults in light
  and dark mode. Check the Claude and DeepSeek styles and, on iOS, the largest
  Dynamic Type setting.
