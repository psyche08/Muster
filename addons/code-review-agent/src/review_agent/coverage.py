"""Which changed files a round's reviewers opened.

A reviewer decides for itself what to read, and on a large change it skips
files without saying so. So the engine fixes the list of files to review
before the round starts, and records from the reviewers' tool calls which of
them were opened:

* Claude: Read of a file, and the files in the output of get_diff;
* Codex and Claude's desktop sessions: files a shell command reads, and the files in a diff it prints.
  Commands that only name or search files (ls, git diff --stat, grep) do not
  count.

"Opened" is a floor, not proof of a careful review. When a Claude
desktop session's own record cannot be read, what it opened is unknown; see
`unwatched`.
"""

from __future__ import annotations

import re
import shlex
from fnmatch import fnmatchcase
from pathlib import Path, PurePosixPath
from posixpath import normpath
from typing import Any, Iterable

# Changed files nobody is expected to read, by name.
EXCLUDED = (
    "*.lock", "package-lock.json", "npm-shrinkwrap.json", "pnpm-lock.yaml", "go.sum", "Package.resolved",
    "*.png", "*.jpg", "*.jpeg", "*.gif", "*.webp", "*.ico", "*.icns", "*.svg", "*.pdf",
    "*.woff", "*.woff2", "*.ttf", "*.otf", "*.mp3", "*.mp4", "*.mov",
    "*.zip", "*.gz", "*.tgz", "*.jar", "*.so", "*.dylib", "*.dll", "*.a", "*.bin",
    "*.min.js", "*.min.css", "*.map",
)
# Commands that name files without showing their content.
_NOT_READING = {"ls", "wc", "find", "stat", "test", "[", "echo", "printf", "grep", "egrep", "rg", "ag", "file", "du",
                "tree", "basename", "dirname", "realpath", "mkdir", "touch", "rm"}
_NAMES_ONLY = {"--stat", "--shortstat", "--numstat", "--name-only", "--name-status", "--summary"}
# The header every file has in a diff, empty and binary ones too. Git quotes
# names outside ASCII, with octal escapes.
_DIFF_FILE = re.compile(r'^diff --git (?:a/(.+) b/\1|"a/(.+)" "b/\2")$', re.MULTILINE)
_ASSIGNED = re.compile(r"([A-Za-z_]\w*)=(.*)$", re.DOTALL)
_VARIABLE = re.compile(r"\$(?:(\w+)|\{(\w+)\})")
_OCTAL = re.compile(rb"\\([0-7]{3})")


class Coverage:
    def __init__(self, worktree: Path, changed: Iterable[tuple[str, str]]) -> None:
        self._roots = {str(worktree), str(worktree.resolve())}
        self.files: list[str] = []
        self.excluded: list[str] = []
        for status, path in changed:
            if status.startswith("D"):
                continue  # nothing is left to open at the head
            name = PurePosixPath(path).name
            skip = any(fnmatchcase(name, pattern) for pattern in EXCLUDED)
            (self.excluded if skip else self.files).append(path)
        self._wanted = set(self.files)
        self._opened: set[str] = set()
        # Set once the reviews are in: files opened later, to challenge or
        # check a finding, were not reviewed.
        self._closed = False
        self.caught_up: list[str] = []
        self._before: set[str] = set()
        # Reviewers whose tool calls are recorded here, and those whose are not.
        self.watched: set[str] = set()
        self.unwatched: set[str] = set()

    # ---- recording ----------------------------------------------------------

    def watch(self, reviewer: str) -> None:
        if not self._closed:
            self.watched.add(reviewer)

    def unwatch(self, reviewer: str) -> None:
        if not self._closed:
            self.unwatched.add(reviewer)

    def _add(self, paths: Iterable[str]) -> None:
        if not self._closed:
            self._opened.update(p for p in paths if p in self._wanted)

    def opened(self, path: str, *, cwd: Path) -> None:
        """A tool read this file (absolute, or relative to cwd)."""
        self._add([self._relative(path, str(cwd))])

    def showed_diff(self, text: str) -> None:
        """A tool printed this diff of the project."""
        self._add(plain or _unquote(quoted) for plain, quoted in _DIFF_FILE.findall(text))

    def ran(self, command: str, output: str, *, cwd: str) -> None:
        """A shell command ran in cwd and printed output."""
        self.showed_diff(output)
        for words, where in _commands(command, cwd):
            for word in words:
                # `git show <rev>:<path>` names the path from the repository's root.
                rel = self._relative(word, where)
                self._add([rel, word.partition(":")[2]])
                if any(ch in rel for ch in "*?["):
                    self._add(p for p in self.files if p.count("/") == rel.count("/") and fnmatchcase(p, rel))

    def _relative(self, path: str, cwd: str) -> str:
        """path from the project's root, or "" when it is outside it."""
        full = normpath(path if path.startswith("/") else f"{cwd}/{path}")
        for root in self._roots:
            if full.startswith(root + "/"):
                return full[len(root) + 1:]
        return ""

    # ---- result -------------------------------------------------------------

    def missed(self) -> list[str]:
        """Files to review that no watched reviewer opened, in the diff's order."""
        return [p for p in self.files if p not in self._opened]

    def close(self) -> None:
        self._closed = True

    def start_catch_up(self) -> None:
        self._before = set(self._opened)
        self._closed = False

    def end_catch_up(self, *, ok: bool) -> None:
        """Without a result, what the turn opened was not reported on and does not count."""
        if ok:
            self.caught_up = [p for p in self.files if p in self._opened - self._before]
        else:
            self._opened = self._before
        self._closed = True

    def as_dict(self) -> dict[str, Any]:
        return {"files": len(self.files), "observed": bool(self.watched), "missed": self.missed() if self.watched else [],
                "caught_up": self.caught_up, "excluded": self.excluded, "unwatched": sorted(self.unwatched)}


def _commands(command: str, cwd: str) -> list[tuple[list[str], str]]:
    """The simple commands of a shell line that may show files, each with the
    directory it runs in (following cd and git -C)."""
    words = _split(command)
    if len(words) >= 3 and PurePosixPath(words[0]).name in ("sh", "bash", "zsh") and re.fullmatch(r"-\w*c", words[1]):
        words = _split(words[2])
    out: list[tuple[list[str], str]] = []
    part: list[str] = []
    known: dict[str, str] = {}   # D=src/main; cat $D/a.go
    for word in [*words, ";"]:
        word = _VARIABLE.sub(lambda m: known.get(m[1] or m[2], m[0]), word)
        if not part and (assigned := _ASSIGNED.match(word)):
            known[assigned[1]] = assigned[2]
            continue
        if word and set(word) <= set(";&|\n()"):
            if part:
                name = PurePosixPath(part[0]).name
                if name == "cd" and len(part) > 1:
                    cwd = part[1] if part[1].startswith("/") else normpath(f"{cwd}/{part[1]}")
                elif name not in _NOT_READING and not _NAMES_ONLY & {w.split("=")[0] for w in part}:
                    where = cwd
                    if name == "git" and "-C" in part[:-1]:
                        target = part[part.index("-C") + 1]
                        where = target if target.startswith("/") else normpath(f"{cwd}/{target}")
                    out.append((part, where))
            part = []
        else:
            part.append(word)
    return out


def _unquote(name: str) -> str:
    return _OCTAL.sub(lambda m: bytes([int(m[1], 8) & 255]), name.encode()).decode(errors="replace")


def _split(text: str) -> list[str]:
    lexer = shlex.shlex(text, posix=True, punctuation_chars=";&|\n()")
    lexer.whitespace = " \t\r"
    lexer.whitespace_split = True
    lexer.commenters = ""
    try:
        return list(lexer)
    except ValueError:  # an unbalanced quote, such as in a here-document
        return text.split()
