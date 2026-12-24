# ADR 0545: Paint the Windows session list and conversation after layout

- Date: 2026-12-18
- Status: Superseded by [ADR 0019](../0019-windows-app.md) on 2026-12-18 (was: Accepted, native form and reader tests passed)
- Domain: windows-app
- Related: [ADR 0531](0531-windows-session-refresh.md), [ADR 0532](0532-windows-prompt-bubbles.md), [ADR 0416](0416-history-and-desktop-format-compatibility.md)

## Context

In the installed Windows viewer a refresh exposed a partially cleared
directory while the conversation remained readable. Opening a long thread
could show a right-aligned prompt without its surface until the next scroll.
Work headings and tool rows also competed visually with the answer.

## Decision

Keep the native list and its keyboard and accessibility behavior. Retain
unchanged entries and compose a complete list frame offscreen. Repaint
prompts after RichEdit settles on the intended viewport. Give projected
work headings extra space and indent secondary tool rows within the same
selectable document. Keep ordering, disclosure defaults, actions and session
identity in the existing Rust projection.

## Alternatives

Delaying refresh risks stale actions. Separate bubble windows would break
continuous selection. Removing work records would obscure running activity.

## Consequences

Buffer space scales with the visible client area. Repaint requests must
coalesce and must preserve selection, focus, scroll anchors and draft text.

## Verification

Exercise native list updates, long initial documents, bubble geometry,
work typography and existing stream and selection tests. Build the Windows
viewer and check installed paired AX-08 refresh, history, disclosure and
return to latest for both providers where available. Record live streaming
separately from idle refresh, signing and release.

WindowsAgentCatalog and WindowsWorktree passed at 192 DPI. The long-thread
test exposed focus scrolling to the start of the document. A newly opened
latest page now puts its initial caret at the end. Subsequent updates keep
the existing selection. Installed-device evidence is reported separately.

Paired Windows observation showed that a final tool row lost its indent
until the next item arrived. Apply the temporary paragraph terminator from
ADR 0532 to final work headings and details too. Compare the same tool row
before and after removing the following reply, including its copied text.
