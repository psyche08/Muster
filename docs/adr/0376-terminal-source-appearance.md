# ADR 0376: Draw terminals with their source application's appearance

- Date: 2026-12-03
- Status: Accepted
- Related: [§3.6.3](../architecture/services.md), [ADR 0036](0036-terminal-simulation-coverage.md), [ADR 0245](0245-windows-interactive-terminal-grid.md)

## Context

The Apple terminal view drew every session black on white with a built-in
16-colour palette, SF Mono 13 pt and an always-visible block cursor. For an
iTerm2 window it was worse than that: the adapter asked iTerm2 for text without
styles, so colours and attributes were lost, and the grid width was guessed
from the longest line. Ghostty's screen has no styles to read, but its
configuration says how it looks. Wide characters (CJK, emoji) took one column
in the shared VT grid and in the Swift renderer, so a line with Chinese text
drifted out of its cells. The result did not look like the terminal on the Mac.

## Decision

- **Shared frames carry the look.** `TerminalFrame` gains an optional
  `TerminalTheme` (foreground, background, cursor, cursor text, selection,
  bold colour, ANSI 0–15, font family and size, cursor shape and blink,
  bold-is-bright) on full frames, and `cursor_hidden`. App-core keeps the last
  theme across frames and projects both into `TerminalView`. Display only:
  never an authorization or session input.
- **iTerm2.** The adapter reads screen contents with styles and turns
  `CellStyle` runs into the existing 11-byte style runs, aligning text to
  cells with `code_points_per_cell` (a blank for an uninitialized cell, none
  for the right half of a wide character). Change detection compares text and
  styles, so a colour-only change is sent. At attach it reads the session
  profile (`GetProfileProperty`: colours, "Normal Font", cursor type, bright
  bold) and the real `grid_size`; both are best effort, so an iTerm2 that
  refuses them still attaches with default styling.
- **Ghostty.** The first frame carries a theme read from
  `~/.config/ghostty/config` and
  `~/Library/Application Support/com.mitchellh.ghostty/config`, over a named
  `theme` file (the `dark:` variant of a light/dark pair), over Ghostty's
  defaults. Cell styles remain unavailable through Accessibility.
- **VT grid (PTY, managed tmux, SSH).** A wide character occupies two cells
  (a text-less spacer on the right), never splits across rows, and overwriting
  either half blanks the other. Cursor visibility (DECTCEM) is published.
- **Apple renderer.** `TerminalAppearance` applies the theme with today's
  values as fallback; it uses the theme font when it is installed on the
  device (often not on iOS) and measures cells from it; places characters by
  column (wide ones over two cells); draws a bar, underline or block cursor
  in the theme colour only when visible, keeping the character under a block
  readable; and maps bold ANSI 0–7 to bright when the profile says so.

## Alternatives

- iTerm2's `Screenshot` request: pixel-exact but heavy, not selectable, and
  not confirmed on the accepted iTerm2 version.
- A client-side VT emulator (e.g. SwiftTerm): rejected as in ADR 0245; Shared
  Rust already owns the grid.
- Per-device themes chosen in Muster: does not show what the Mac shows.

## Consequences

iTerm2 frames are larger because they carry style runs. Profiles with separate
light and dark colours use the profile's plain keys, which may be the light set.
Theme changes made while a view is attached appear on the next attach. Fonts
absent from the viewing device fall back to the system monospaced font, so
cell width can differ from the Mac. Ghostty still has no per-cell colours.
Windows renders the new fields only after its own renderer adopts them.

## Verification

- Source/tests: `cargo test -p muster-terminal` (theme parsing for iTerm2 and
  Ghostty, styled-row cell alignment, profile/grid requests at attach, refused
  appearance requests, wide characters and cursor visibility in the grid) and
  the app-core frame test that keeps a theme across deltas; `swift build
  --product MusterDev`; Swift bindings regenerated with the pinned
  SwiftProtobuf 1.38.1 generator.
- Not verified: a live iTerm2 3.x session's profile values and style runs,
  a real Ghostty configuration, the installed macOS/iOS apps, and rendering
  performance on device.
