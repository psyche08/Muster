# ADR 0376: Draw terminals with their source application's appearance

- Date: 2026-12-03
- Status: Superseded by [ADR 0015](../0015-terminals.md) on 2026-12-18 (was: Accepted)
- Domain: terminals
- Related: [§3.6.3](../../architecture/services.md), [ADR 0036](0036-terminal-simulation-coverage.md), [ADR 0245](0245-windows-interactive-terminal-grid.md)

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
  as Windows and released Apple builds already read them (one character per
  column): the right half of a wide character is not a character, a cursor
  on it is on that character, and units past the text are blank cells. A new
  `TerminalLine.cell_widths` (one byte per character of `text`: 0 for a mark
  drawn with the character before it, 1 or 2; empty when every character
  takes one cell) tells a renderer where each character goes.
  `TerminalFrame.cols` counts cells (for sources a client cannot resize, the
  larger of the widest row's cells and characters, so a client drawing one
  character per column loses nothing). Rust computes every width from the
  `unicode-width` crate's Unicode tables (East Asian Width, emoji
  presentation, zero-width marks); renderers keep no tables of their own.
  Where that table parts from the `wcwidth` programs lay text out with, the
  program wins: a soft hyphen and U+FFA0 take one cell, U+3164 two. Text a
  terminal drew itself (Ghostty, and iTerm2 text without per-cell code
  points) is laid out as such terminals cluster an emoji sequence: an emoji
  presentation selector makes the character before it (an emoji or a keycap
  base) take two cells, and a skin tone, or an emoji joined to the one before
  it by a zero-width joiner, takes none. The VT grid follows the program's
  `wcwidth` instead and gives each character its own cells.
- **iTerm2.** The adapter reads screen contents with styles and turns
  `CellStyle` runs into the existing 11-byte style runs, one unit per
  character, from `code_points_per_cell`: a blank for an uninitialized cell,
  width 2 for a character whose next cell is empty (its right half), width 0
  for further code points in a cell, then the styles of the blank cells past
  the text. Wide means wide in the shared table or followed by an emoji
  presentation selector: an uninitialized cell after a narrow character
  (common between TUI borders) is never taken for a right half, at the cost
  that a character iTerm2 draws wide but the table calls narrow keeps a blank
  after it (the layout still matches iTerm2's cells). The cursor iTerm2
  reports in cells becomes a character position.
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
  from the shared table. `cols` also covers the cell the cursor stands on
  after the last row's text.
- **VT grid (PTY, managed tmux, SSH).** A wide character occupies two cells
  (a text-less spacer on the right) and never splits across rows; without
  autowrap, one that cannot fit in the last column prints a blank. Printing
  over, erasing (EL, ECH), deleting (DCH) or inserting (ICH) at either half
  blanks the whole character; one pushed into the last column by ICH, or cut
  by a narrower resize, is blanked. Combining marks, joiners and variation
  selectors take no cell, as in the program's own layout: up to two stay on
  the character just printed (the whole of a wide one, also while a wrap is
  pending) and are sent after it with width 0; a third, or one with nothing
  before it, is dropped, and overwriting the character drops its marks.
  Frames, snapshots and history send each row through the same conversion
  (styled history included). Cursor visibility (DECTCEM) is published.
- **Apple renderer.** `TerminalAppearance` applies the theme with today's
  values as fallback; it uses the theme font when it is installed on the
  device (often not on iOS) and measures cells from it; places characters by
  the core's `cell_widths` (`TerminalRowLayout`: wide ones over two cells,
  marks on their character, styles and cursor by character); selects and
  copies by cell, taking a wide character when either half is selected; draws
  a bar, underline or block cursor in the theme colour only when visible and
  never past the grid (a cursor past it stands on the character drawn in the
  last cells, which stays readable under a block); and maps bold ANSI 0–7 to
  bright when the profile says so. A character with marks on it is drawn on
  its own at its column, so a glyph wider than its cells (an emoji
  presentation of a one-cell character) overlaps the next cell rather than
  moving the rest of the row. A window it cannot resize is laid out by the
  cells its rows take (text, styled blanks and the cursor's cell): when `cols`
  is only the widest row's character count, the font is not shrunk for it. A
  selection that starts on the right half of a wide character keeps the
  marks drawn on it. A row with no widths takes one cell per character,
  exactly as released clients draw frames from a core before this ADR.
- **Android, HarmonyOS and Windows renderers.** Each shell places a row with
  the same layout (`TerminalRowLayout.kt`, `TerminalRowLayout.ts`,
  `TerminalRowLayout.cs`): a column per character from `cell_widths`, a mark
  at its base's column, style runs and the cursor indexed by character, and
  UTF-16 offsets used only to cut the text for drawing. Android and HarmonyOS
  draw adjacent one-cell characters of one style together and a wide
  character, or one with marks, alone at its own column, so a fallback glyph
  wider or narrower than its cells moves nothing after it; Windows draws each
  character over its cells, shrinking a glyph wider than them. Backgrounds
  cover cells, styled units past the text colour one blank cell each, and the
  cursor covers both cells of a wide character and is kept inside the grid's
  columns. Windows selects and copies by cell as the Apple renderer does.
  Android and HarmonyOS keep fitting the font to `cols` for sources they
  cannot resize.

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
Windows, Android and HarmonyOS now place text, style runs and the cursor by
cell as the Apple renderer does; they do not yet apply `TerminalTheme` or
`cursor_hidden`. Their released builds draw one character per column and
ignore `cell_widths` (Android and HarmonyOS also index style runs by UTF-16
unit, so there a character outside the Basic Multilingual Plane, as most
emoji are, shifts the colours after it by one), and a full VT row whose
marks push its character count past `cols` loses its last characters on
them. A new build of any shell attached to an older core takes one cell per
character, as released builds do, including their known misalignment of wide
characters. The shared width
table adds the `unicode-width` crate to muster-terminal. A non-ASCII colour
value in a Ghostty configuration is ignored instead of crashing the parser.

## Verification

- Source/tests: `cargo test -p muster-terminal` (theme parsing for iTerm2 and
  Ghostty, styled rows with one unit per character and their cell widths,
  marks and empty cells, profile/grid requests at attach, refused appearance
  requests, wide characters on the wire with character cursor positions,
  a cursor on a right half, marks (decomposed Hangul, Thai, a third mark, a
  pending wrap), edits and resizes that cut a wide character, a wide
  character without autowrap, styled history, width helpers, widths that
  follow `wcwidth` over the table, emoji sequences in terminal-drawn text)
  and the
  app-core frame test that keeps a theme across deltas; `swift test --filter
  TerminalSelectionTests` (row layout, rows without widths, selecting wide
  characters and the marks on them, the character at a column, the columns
  a grid drawn by cell needs); `swift build --product MusterDev`; Swift bindings
  regenerated with the pinned SwiftProtobuf 1.38.1 generator.
- Other shells: Android `./gradlew --offline :app:testDebugUnitTest`
  (`TerminalRowLayoutTest`: columns, rows without widths, characters outside
  the Basic Multilingual Plane, drawing pieces and their UTF-16 offsets, style
  units past the text, cursor placement and clamping); HarmonyOS
  `tests/terminal-row-layout.test.cjs` (the same cases) and an unsigned
  `assembleHap` of the ArkTS code without the native bridge, with bindings
  regenerated by `scripts/gen-protos.sh` and the pinned protobufjs-cli 1.3.3;
  Windows `dotnet build` of `tests/windows-terminal` on macOS
  (`EnableWindowsTargeting`), whose fixture adds a row with a wide character,
  a style run and a cursor after a mark, and selections by cell.
- Not verified: a live iTerm2 3.x session's profile values and style runs,
  a real Ghostty configuration, the installed macOS/iOS apps, and rendering
  performance on device; the Windows fixture run (it needs Windows), and the
  Android, HarmonyOS and Windows renderers on a device or emulator.

### Paired desktop verification, 2026-12-04

A signed Mac installation created dedicated iTerm2 and Ghostty windows, sent styled text with a wide character and a combining mark, received the rendered text over Terminal Attach and closed both windows. The iTerm2 frames included style runs, sixteen palette entries, a font and point size. Ghostty returned display widths and point size without per-cell style runs. This run did not inspect the other platforms' renderers.
