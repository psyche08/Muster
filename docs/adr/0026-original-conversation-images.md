# ADR 0026 — Original conversation images

- Date: 2026-12-22
- Status: Accepted
- Domain: conversation-ui
- Fact document: [Conversation](../CONVERSATION_WORKBENCH.md)
- Related: supersedes the preview-only viewing decision in [0010](0010-conversation-view.md), extends [0025](0025-reply-and-upload-display.md)

## Context

Opening a conversation image enlarged the same 16 KiB JPEG that the
timeline used. Text in a screenshot had already been lost. A history page
has a 2 MiB budget, and a single source image can be larger.

## Decision

Keep small inline images in history and advertise the digest of the
validated source. On opening an image, Shared Rust requests the original
from the session service in bounded chunks. Resolve the message and
position in that session and verify the digest before returning bytes.
The caller never supplies a filesystem path. Check the assembled bytes
again before displaying them. Keep the existing source, format, size and
pixel limits. Original bytes stay out of history, logs and journal rows.
The Apple and Windows viewers decode at the original pixel dimensions up
to 24 megapixels and 16,384 pixels on a side, and a larger picture at
4,096 pixels on its longest side.

## Alternatives and consequences

Larger inline JPEGs still lose detail. Putting full files in each message
would break pagination and increase the cost of every refresh. Opening an
original requires a compatible host. Keep a clearly marked preview when
the original cannot be fetched. A bounded memory cache avoids repeated
decoding. Desktop history can be projected again on eviction. CLI journals
alone cannot recover originals after eviction.

## Verification

Compare source bytes across a multi-chunk transfer. Exercise wrong session,
message, slot, changed digest, invalid offset and older host fallback.
Verify the desktop build, upgrade support and installed host separately.

## Amendments

- 2026-12-27. Open originals on Windows, which only enlarged the inline
  preview. Its viewer takes the Apple viewer's size bounds, now stated
  above. Check a late decode, zoom and an unreadable file with the
  `PreviewTests` of `windows-worktree`.
