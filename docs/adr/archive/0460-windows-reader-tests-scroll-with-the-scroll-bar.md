# ADR 0460: Windows reader tests scroll the plain-text reader with its scroll bar

- Date: 2026-12-11
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted; Windows control tests verified, installed GUI not rechecked)
- Domain: repo-process
- Related: [ADR 0259](0259-windows-jump-to-latest.md)

## Context

The `windows-worktree` control tests had stopped in `HistoryImageTests` on
every Windows run since at least the w22 integration round:

```
A shorter latest projection lost the viewport after a local jump
```

The check covers ADR 0259's local jump: the reader has scrolled up on the
latest plain-text page, clicks Jump to latest, and the shorter latest window
then replaces the text. To put the reader above its last line, the test called
`plain.Select(0, 4)` and `plain.ScrollToCaret()`.

On Windows that does not scroll. `TextBox.ScrollToCaret` sends
`EM_SCROLLCARET`, and an Edit control that does not have focus and hides its
selection (`HideSelection = true`, the default and the product's setting)
ignores it. The test window sits off screen in a process started over ssh,
so it never becomes active and the reader never has focus. Logged on the
Windows test machine:

| Step | First visible line | Last line Y (client height 608) |
|---|---|---|
| Latest 400-line page, after the jump | 369 | 571 |
| `Select(0, 4)` + `ScrollToCaret()` | 369 | 571 |
| The same with `HideSelection = false` | 0 | 7582 |
| `WM_VSCROLL` with `SB_TOP` | 0 | 7582 |

So the reader stayed at its last line, Jump to latest stayed hidden, and
`PerformClick` did nothing: one history request went out instead of two, and
the shorter page was never scrolled to its end. The product is not involved.
Its plain-text reader never calls `ScrollToCaret`; a person scrolls it with
the wheel or the scroll bar, and `JumpToLatest` moves it with
`WM_VSCROLL`/`SB_BOTTOM`, which works without focus.

Because the program stops at its first failure, the rest of
`HistoryImageTests` and the source, binary, change and commit preview checks
after it in `Program.Main` had not run on Windows since then.

The run also prints `JPEG datastream contains no image` to standard error.
That text comes from the Windows JPEG decoder when the test decodes its
deliberately corrupt fixture (`FF D8 FF D9`, a start and end marker with no
image). `HistoryTranscript` catches the decoder's exception and shows "Image
preview unavailable", which the test checks. The line is expected.

## Decision

- In `HistoryImageTests`, move the plain-text reader back to its first line
  with `WM_VSCROLL`/`SB_TOP`, the message its scroll bar sends, in all three
  places that used `ScrollToCaret`. Keep the selection the test sets, since
  later checks read it.
- Check that the reader really left its last line before clicking Jump to
  latest, so a scroll that does not happen fails with its own message instead
  of a later, misleading one.
- Do not change product code. `ScrollToCaret` on the inline-image reader
  (a RichEdit control) stays; RichEdit scrolls without focus, and that check
  passes.
- Leave the decoder's standard-error line alone. It comes from the system
  codec, and the fallback it accompanies is asserted.

## Alternatives

- Set `HideSelection = false` on the test's reader. `ScrollToCaret` then
  works, but the test would no longer use the product's control settings, and
  it would still not be how a reader scrolls.
- Focus the reader first. Over ssh the off-screen window cannot become
  active, so focus does not land; the result would depend on how the test is
  started.
- Make the product scroll to the caret. Nothing in the product needs it.

## Consequences

The whole `windows-worktree` program runs on Windows again, including the
checks that came after the failure. Tests that need a plain-text reader at a
given position should scroll it with scroll messages, not with the caret.

## Verification

- Source: `src/native/tests/windows-worktree/HistoryImageTests.cs` only.
- Windows (96 DPI, over ssh): `dotnet run --project
  src/native/tests/windows-worktree/WindowsWorktree.csproj -c Release --
  --screenshots <dir>` exits 0. Before the change it stopped at the check
  above; after it, every step prints its pass line, through "Passed jump to
  latest in plain and image transcripts", "Passed inline history pixels,
  corrupt image, disclosure and selection" and "Passed source, binary,
  recorded change, directory and commit previews".
- Not rechecked: the installed Windows GUI. Its code did not change.
