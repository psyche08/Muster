# ADR 0531: Keep the Windows conversation stable during streaming

- Date: 2026-12-17
- Status: Superseded by [ADR 0019](../0019-windows-app.md) on 2026-12-18 (was: Accepted, Windows form tests verified, paired refresh pending)
- Domain: windows-app
- Related: [ADR 0530](0530-windows-desktop-workspace.md), [ADR 0276](0276-windows-chat-markdown-and-composer.md), [ADR 0259](0259-windows-jump-to-latest.md), [ADR 0411](0411-working-turn-elapsed-time-and-tokens.md), [ADR 0377](0377-orca-style-composer-model-and-voice.md)

## Context

Each Windows chat refresh first resets the title, editor hint and Send
visibility. Updating a native document can expose intermediate formatting,
link selections and scroll positions. A wide detail pane also spreads the
conversation across the whole window while the Mac centers its reading column.
The running Mac session measured 760 points inside a 1380-point pane, with
a 728-point editor above a separate row of actions inside the same surface.

## Decision

Apply the final control state once. Keep the header across the detail pane,
center the conversation and composer together and place the attachment,
model and send controls below the editor. Distinguish ordinary turns by
alignment and prompt shading. Keep explicit labels for other roles.

Append an unstyled suffix when the existing text, formatting, links and
block anchors are unchanged and there are no images. Batch native document
mutations and restore the viewport after RichEdit recalculates its range,
before the queued paint. Ignore the stale range of a hidden scrollbar and
the one pixel RichEdit can report after scrolling to the bottom. Keep the
same Rust-projected conversation, blocks, draft and action gates.

## Alternatives

Throttling the view stream delays changes to actions and can still flash
on every update. Replacing RichEdit would require rebuilding native selection,
links, accessibility and inline images.

## Consequences

The reader must resume painting even on exceptions. A user reading earlier
history should keep that position while a reader at the end follows new text.

## Verification

Run the Windows form and reader suites. Exercise repeated projections, growing
messages, a selected range, scrolling, control visibility and session changes.
Inspect synthetic captures. Record the paired AX-08 prerequisites separately
from local tests, installation, signing and publication.

WindowsAgentCatalog and WindowsWorktree passed at 192 DPI. The form test
covered three widths, a short reply growing past one page, wrapped text,
twelve plain suffixes without a full document replacement, a Markdown
and link change, an earlier selection and an unsent draft. The installed
Mac session showed a history timeout. AX-08 requires a paired, streaming
test conversation and remains open. No signing, installation or publication.
