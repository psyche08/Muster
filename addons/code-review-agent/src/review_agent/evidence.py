"""Check that the code a finding quotes is really there.

A reviewer can report a problem in code that does not exist, or at a line
that shows something else. So every finding cites one to three places, each
with a file, a line and the text at it, and this module looks the quotes up
in the commits under review. No model is asked, and the checkout is not
read: a sandbox run may have changed it.

A quote found on another line of its file counts, and the line is corrected.
Whitespace is ignored. A citation marked `base` is looked up at the base of
the change: lines it removed, or code that was there before it.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

MAX_CITATIONS = 3
# Shorter quotes ("}", "0") are found almost anywhere and show nothing.
MIN_QUOTE = 4
MAX_QUOTE = 600
# A finding whose quotes are not in the code goes down by one.
LOWER = {"blocker": "major", "major": "minor"}

# (project, path, base) -> the file's text, or None when it is not there.
Reader = Callable[[str, str, bool], "str | None"]


class Evidence:
    def __init__(self, read: Reader, projects: tuple[str, ...] = ()) -> None:
        self._read = read
        self.projects = projects
        self._texts: dict[tuple[str, str, bool], str | None] = {}

    def _text(self, project: str, path: str, base: bool) -> str | None:
        key = (project, path, base)
        if key not in self._texts:
            self._texts[key] = self._read(project, path, base)
        return self._texts[key]

    def _file(self, project: str, path: str, base: bool) -> str | None:
        """A path in the finding's project, or one that starts with a project's directory."""
        text = self._text(project, path, base)
        if text is None:
            first, _, rest = path.partition("/")
            if rest and first in self.projects:
                text = self._text(first, rest, base)
        return text

    def check(self, project: str, citations: Any) -> tuple[list[dict[str, Any]], list[str]]:
        """The citations that hold, their lines corrected, and what is wrong with the others."""
        good: list[dict[str, Any]] = []
        problems: list[str] = []
        for c in citations if isinstance(citations, list) else []:
            if not isinstance(c, dict):
                continue
            path = str(c.get("file") or "").strip().removeprefix("./")
            quote, base = str(c.get("quote") or ""), bool(c.get("base"))
            line = c.get("line") if isinstance(c.get("line"), int) else 0
            where = f"{path}:{line}" + (" (base)" if base else "")
            if len("".join(quote.split())) < MIN_QUOTE:
                problems.append(f"{where}: the quote is too short")
                continue
            text = self._file(project, path, base)
            if text is None:
                problems.append(f"{where}: no such file at the {'base' if base else 'head'}")
                continue
            found = locate(text, quote, line)
            if found is None:
                problems.append(f"{where}: the quoted text is not in the file at the {'base' if base else 'head'}")
                continue
            good.append({"file": path, "line": found, "quote": quote.strip("\n")[:MAX_QUOTE], "base": base})
        if not good and not problems:
            problems.append("no code was quoted")
        return good[:MAX_CITATIONS], problems

    def check_finding(self, finding: dict[str, Any]) -> list[str]:
        """Keep the finding's citations that hold and correct its line; the
        problems when none holds."""
        given = finding.get("evidence")
        good, problems = self.check(str(finding.get("project") or ""), given)
        if isinstance(given, list):
            for c in given:
                if isinstance(c, dict) and c.get("line") == finding.get("line") and not c.get("base"):
                    moved, _ = self.check(str(finding.get("project") or ""), [c])
                    if moved and moved[0]["file"] == finding.get("file"):
                        finding["line"] = moved[0]["line"]
                        break
        finding["evidence"] = good
        return [] if good else problems


def locate(text: str, quote: str, line: int) -> int | None:
    """The line where the quote starts, the nearest one to `line`; None when it is not in the text."""
    rows = [(n, " ".join(row.split())) for n, row in enumerate(text.splitlines(), start=1) if row.strip()]
    wanted = [" ".join(row.split()) for row in quote.splitlines() if row.strip()]
    if not wanted:
        return None
    variants = [wanted]
    for mark in "+-":   # copied from a diff
        if all(row.startswith(mark) for row in wanted):
            variants.append([row[1:].strip() for row in wanted])
    for lines in variants:
        needle, size = " ".join(lines).strip(), len(lines)
        if len(needle) < MIN_QUOTE:
            continue
        hits = [rows[i][0] for i in range(len(rows) - size + 1)
                if needle in " ".join(row for _, row in rows[i:i + size])]
        if hits:
            return min(hits, key=lambda n: abs(n - line))
    return None


def lower_unquoted(findings: list[dict[str, Any]], *, skip: Callable[[dict[str, Any]], bool]) -> int:
    """Lower the severity of findings without a quote that holds, unless a
    check confirmed them on its own; returns how many were lowered."""
    from .verify import parse_note

    lowered = 0
    for f in findings:
        problem = f.get("evidence_problem")
        if not problem or skip(f):
            continue
        note = f"No quoted code was found for this finding: {problem}"
        if (parse_note(f.get("verification")) or {}).get("verdict") != "confirmed" and f["severity"] in LOWER:
            note = f"Lowered from {f['severity']}. {note}"
            f["severity"] = LOWER[f["severity"]]
            lowered += 1
        f["evidence_note"] = note
    return lowered
