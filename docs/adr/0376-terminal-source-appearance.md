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
- **Wide characters keep the wire's meaning.** `TerminalLine.text`, its
  style runs and `TerminalFrame.cursor_x` count characters (Unicode scalars),
  as Windows, Android, HarmonyOS and older Apple builds already read them: the
  right half of a wide character is not a character, and units past the text
  are blank cells. A new `TerminalLine.cell_widths` (one byte per character of
  `text`: 0 for a mark drawn with the character before it, 1 or 2; empty when
  every character takes one cell) tells a renderer where each character goes.
  `TerminalFrame.cols` counts cells. Rust computes every width; renderers do
  not keep their own tables.
- **iTerm2.** The adapter reads screen contents with styles and turns
  `CellStyle` runs into the existing 11-byte style runs, one unit per
  character, from `code_points_per_cell`: a blank for an uninitialized cell,
  width 2 for a character whose next cell is empty (its right half), width 0
  for further code points in a cell, then the styles of the blank cells past
  the text. The cursor iTerm2 reports in cells becomes a character position.
  Change detection compares text, styles and widths, so a colour-only change
  is sent. At attach it reads the session
  profile (`GetProfileProperty`: colours, "Normal Font", cursor type, bright
  bold) and the real `grid_size`; both are best effort, so an iTerm2 that
  refuses them still attaches with default styling.
- **Ghostty.** The first frame carries a theme read from
  `~/.config/ghostty/config` and
  `~/Library/Application Support/com.mitchellh.ghostty/config`, over a named
  `theme` file (the `dark:` variant of a light/dark pair), over Ghostty's
  defaults. Cell styles remain unavailable through Accessibility; widths come
  from the shared table and `cols` counts cells.
- **VT grid (PTY, managed tmux, SSH).** A wide character (East Asian Wide
  and Fullwidth, emoji presentation; Unicode 15) occupies two cells (a
  text-less spacer on the right) and never splits across rows. Printing over,
  erasing (EL, ECH), deleting (DCH) or inserting (ICH) at either half blanks
  the whole character, and one pushed into the last column by ICH is blanked.
  Combining marks, joiners and variation selectors take no cell, as in the
  program's own layout; the grid holds one character per cell, so they are
  not drawn. Frames, snapshots and history send each row through the same
  conversion (styled history included). Cursor visibility (DECTCEM) is
  published.
- **Apple renderer.** `TerminalAppearance` applies the theme with today's
  values as fallback; it uses the theme font when it is installed on the
  device (often not on iOS) and measures cells from it; places characters by
  the core's `cell_widths` (`TerminalRowLayout`: wide ones over two cells,
  marks on their character, styles and cursor by character); selects and
  copies by cell, taking a wide character when either half is selected; draws
  a bar, underline or block cursor in the theme colour only when visible,
  keeping the character under a block readable; and maps bold ANSI 0–7 to
  bright when the profile says so. A core from before this ADR sends no
  widths: CJK ranges inside the core's own wide table are drawn wide, so a
  newer core's empty widths never disagree with them.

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
Windows, Android and HarmonyOS keep drawing one character per column and
ignore `cell_widths` until their renderers adopt it; their text, styles and
cursor stay aligned, as before. Decomposed accents in a VT session (PTY, tmux,
SSH) are shown without the accent. A non-ASCII colour value in a Ghostty
configuration is ignored instead of crashing the parser.

## Verification

- Source/tests: `cargo test -p muster-terminal` (theme parsing for iTerm2 and
  Ghostty, styled rows with one unit per character and their cell widths,
  marks and empty cells, profile/grid requests at attach, refused appearance
  requests, wide characters on the wire with character cursor positions,
  edits that cut a wide character, styled history, width helpers) and the
  app-core frame test that keeps a theme across deltas; `swift test --filter
  TerminalSelectionTests` (row layout, legacy widths, selecting wide
  characters and marks); `swift build --product MusterDev`; Swift bindings
  regenerated with the pinned SwiftProtobuf 1.38.1 generator. HarmonyOS
  bindings were not regenerated (the field is unknown there and ignored).
- Not verified: a live iTerm2 3.x session's profile values and style runs,
  a real Ghostty configuration, the installed macOS/iOS apps, and rendering
  performance on device.
