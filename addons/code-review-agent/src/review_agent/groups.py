"""Splitting a large change into groups of files that are reviewed together.

One pass over a large change skims: in the first round of the largest PRs
reviewed here, many files were never opened. A group is small enough to read
in full, and follows the directories, so that files that belong together,
including a class and its test, stay together.
"""

from __future__ import annotations

# A change over this many changed lines is split too, however few its files.
OVER_LINES = 5000
MAX_LINES = 3000


def plan(files: list[str], lines: dict[str, int], *, over_files: int, max_files: int) -> list[list[str]]:
    """Groups of files, or none when the change is small enough for one pass."""
    if not over_files or len(files) < 2:
        return []
    if len(files) <= over_files and sum(lines.get(f, 0) for f in files) <= OVER_LINES:
        return []
    groups = _split(sorted(files, key=_place), 0, lines, max_files)
    return groups if len(groups) > 1 else []


def _place(path: str) -> str:
    """Where a file belongs: a Maven or Gradle test beside the code it tests."""
    return f"/{path}".replace("/src/test/", "/src/main/", 1)[1:]


def _fits(files: list[str], lines: dict[str, int], max_files: int) -> bool:
    return len(files) == 1 or (len(files) <= max_files and sum(lines.get(f, 0) for f in files) <= MAX_LINES)


def _split(files: list[str], depth: int, lines: dict[str, int], max_files: int) -> list[list[str]]:
    if _fits(files, lines, max_files):
        return [files]
    buckets: dict[str, list[str]] = {}
    if all(depth >= _place(f).count("/") + 1 for f in files):
        buckets = {f: [f] for f in files}  # same place: a file and a test of the same name
        files = []
    for f in files:
        parts = _place(f).split("/")
        # Files directly in this directory are buckets of their own.
        buckets.setdefault("/".join(parts[:depth + 1]), []).append(f)
    pieces = [piece for b in buckets.values() for piece in _split(b, depth + 1, lines, max_files)]
    merged: list[list[str]] = []
    for part in pieces:
        if merged and _fits(merged[-1] + part, lines, max_files):
            merged[-1] = merged[-1] + part
        else:
            merged.append(part)
    return merged
