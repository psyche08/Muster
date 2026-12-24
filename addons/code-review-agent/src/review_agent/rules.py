"""Review rules by file type, for the files a round changes.

The review kit's skills say how to review any change. A rule file says what
goes wrong in one kind of file, and is put into the round's prompt only when
the round has such files. Built-in rules are in review_kit/rules; the
operator's own go into `review.rules_dir`, in the same format:

    ---
    paths: *.java, api/*.thrift
    projects: my-service
    ---
    - What to look for.

A pattern without a slash matches the file's name, one with a slash the whole
path (`*` also matches slashes). `projects` is optional. A file named like a
built-in rule replaces it, and an empty text turns it off. Rules in a
reviewed repository are never read: they are the PR author's text.
"""

from __future__ import annotations

from dataclasses import dataclass
from fnmatch import fnmatchcase
from pathlib import Path
from typing import Iterable

from .kit import KIT_DIR

BUILTIN_DIR = KIT_DIR / "rules"
_KEYS = {"paths", "projects"}


@dataclass(frozen=True)
class Rule:
    name: str
    paths: tuple[str, ...]
    projects: tuple[str, ...]
    text: str

    def matches(self, path: str) -> bool:
        name = path.rsplit("/", 1)[-1]
        return any(fnmatchcase(path if "/" in p else name, p) for p in self.paths)


def parse_rule(name: str, text: str) -> Rule:
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---" or "---" not in (line.strip() for line in lines[1:]):
        raise ValueError(f"rule {name} must start with a header between two --- lines")
    end = next(i for i, line in enumerate(lines[1:], start=1) if line.strip() == "---")
    fields: dict[str, tuple[str, ...]] = {}
    for line in lines[1:end]:
        if not line.strip():
            continue
        key, colon, value = line.partition(":")
        if not colon or key.strip() not in _KEYS:
            raise ValueError(f"rule {name}: unknown header line {line.strip()!r}; known: {', '.join(sorted(_KEYS))}")
        fields[key.strip()] = tuple(v.strip() for v in value.split(",") if v.strip())
    if not fields.get("paths"):
        raise ValueError(f"rule {name} names no paths")
    return Rule(name, fields["paths"], fields.get("projects", ()), "\n".join(lines[end + 1:]).strip())


def load_rules(operator_dir: Path | None = None) -> list[Rule]:
    """Built-in rules, with the operator's added or in their place."""
    files: dict[str, Path] = {}
    for directory in (BUILTIN_DIR, operator_dir):
        if directory is not None and directory.is_dir():
            files.update((p.stem, p) for p in sorted(directory.glob("*.md")))
    return [parse_rule(name, path.read_text()) for name, path in files.items()]


def matching(rules: Iterable[Rule], files: list[str], *, project: str) -> list[tuple[Rule, int]]:
    """The rules for these files, each with how many it matches."""
    found = []
    for rule in rules:
        count = sum(rule.matches(f) for f in files)
        if count and rule.text and (not rule.projects or project in rule.projects):
            found.append((rule, count))
    return found


def render(rules: list[tuple[Rule, int]]) -> str:
    return "\n\n".join(f"### {rule.name} ({', '.join(rule.paths)}; {count} changed)\n{rule.text}"
                       for rule, count in rules)
