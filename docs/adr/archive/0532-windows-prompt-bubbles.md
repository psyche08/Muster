# ADR 0532: Group Windows prompt text in rounded bubbles

- Date: 2026-12-17
- Status: Superseded by [ADR 0019](../0019-windows-app.md) on 2026-12-18 (was: Accepted, Windows form tests verified, paired refresh pending)
- Domain: windows-app
- Related: [ADR 0531](0531-windows-session-refresh.md), [ADR 0276](0276-windows-chat-markdown-and-composer.md)

## Context

The Windows prompt highlight follows the glyphs on each line. The Mac
desktop places a single neutral, rounded surface around a user turn with
left-aligned text and a trailing edge aligned to the reading column.
Windows also switches readers when a page contains only notices or loading
text. The requested text selection should work across all three roles.

## Decision

Use the existing prompt projection to reserve paragraph margins and draw
one rounded surface for each prompt. Use the Mac default radius of 20 and
insets of 16 horizontally and 10 vertically in logical pixels. Keep the
native RichEdit document, selection, block offsets and streaming append
path. Compose the text and surface in one buffered paint. Use an outline
in high contrast. Keep user, system and assistant messages in the same
read-only RichEdit control, including notice-only and loading projections.
Reserve the plain details control for other pages. Use secondary text for
projected notices and keep Markdown in assistant replies. Cap wide prompts
at the 525 logical pixels used in the Mac DeepSeek conversation layout
([ADR 0086](0086-dsh-session-chrome-and-trace.md)). Keep message meaning
and order in Shared Rust.

## Alternatives

Character backgrounds leave gaps at line breaks and have square corners.
Separate child controls would split the selectable transcript and require
new scrolling and accessibility handling.

## Consequences

The reader must account for wrapping, scrolling and changes in column
width. Decoration must add no copyable whitespace or extra objects.

## Verification

Exercise the Windows form and reader suites with narrow and wide layouts,
wrapped Chinese text, blank lines, mixed-role copying, scrolling and repeated reply
updates. Check navigation from 130 embedded pictures to another session.
Inspect synthetic captures and report paired AX-08, signing,
installation and release independently.

WindowsAgentCatalog and WindowsWorktree passed at 192 DPI. Synthetic
captures and pixel assertions covered bubble corners, padding, wrapped
Chinese, a final short prompt and mixed-role selection on resize and
streaming. The image navigation test stalled with a separate UI automation
session open and passed twice after it closed. The interaction with an
active observer remains unverified. Paired AX-08 still requires a live
test conversation. No signing, installation or publication was performed.
