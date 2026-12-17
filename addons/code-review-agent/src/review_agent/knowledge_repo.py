"""The team's curated knowledge as a git repository, changed through pull requests.

Reviews learn conventions, decisions, contracts and false positives as they
go, but a reviewer that reads untrusted PR content should not be able to
change, on its own, what every later review is told. So when
`knowledge.repo` is set, a git repository is the reviewed source of that
knowledge:

    memory/_global.md                 rules for every project
    memory/<project>.md               one project's knowledge
    memory/requirements/<id>.md       one requirement's contracts and decisions;
                                      "- [project] text" scopes an item to a project

Each file has a section per kind of memory ("## Conventions", "## Decisions",
see HEADINGS) holding one list item per memory. Other text, and files of
projects this agent does not review, are ignored, so the files can carry
explanations for people and the repository can serve several teams.

sync(): import the base branch's items as active "repo" memories. A memory
whose line was removed from the repository is archived.

propose(): memories learned here (by people, feedback or reviews) that are
not in the repository yet are written to a proposal branch, and with
`knowledge.github` set a pull request is opened. People merge what is right
and edit or delete the rest; on the next sync the merged lines become "repo"
memories, and once the proposal is closed (the PR closed, or the branch
deleted) the memories that did not make it are archived. One proposal is
open at a time; later memories are added to it. Agent proposals stay
pending, unused in reviews, until merged.

Git and gh run in worker threads; the database is used on the caller's
thread only, because its connection belongs to that thread.
"""

from __future__ import annotations

import asyncio
import contextlib
import json
import re
import subprocess
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from datetime import timedelta
from pathlib import Path
from typing import Any

from .config import Config
from .memory import KINDS, Memory, MemoryStore
from .store import Store, parse_iso
from .workspace import git

HEADINGS = {
    "convention": "Conventions",
    "pattern": "Recurring problems",
    "false_positive": "Known false positives",
    "decision": "Decisions",
    "contract": "Contracts",
    "hotspot": "Hotspots",
    "note": "Notes",
}
_KIND_BY_HEADING = {**{h.lower(): k for k, h in HEADINGS.items()}, **{k.replace("_", " "): k for k in KINDS},
                    **{k: k for k in KINDS}}
_ITEM = re.compile(r"^[-*]\s+(.*)$")
_SCOPED = re.compile(r"^\[([A-Za-z0-9][A-Za-z0-9._-]*)\]\s+(.*)$")
_NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
PROPOSAL_KEY = "knowledge.proposal"
SYNCED_KEY = "knowledge.synced_at"
ERROR_KEY = "knowledge.error"
COMMITTER = ("-c", "user.name=review-agent", "-c", "user.email=review-agent@example.invalid")


class KnowledgeRepoError(RuntimeError):
    pass


@dataclass(frozen=True)
class Item:
    kind: str
    content: str
    project: str | None
    requirement: str | None


GhApi = Callable[[list[str], "dict[str, Any] | None"], dict[str, Any]]


def gh_api(args: list[str], payload: dict[str, Any] | None = None) -> dict[str, Any]:
    proc = subprocess.run(["gh", "api", *args, *(["--input", "-"] if payload is not None else [])],
                          input=json.dumps(payload) if payload is not None else None,
                          capture_output=True, text=True, timeout=60)
    if proc.returncode != 0:
        raise KnowledgeRepoError(f"gh api {args[-1]} failed: {proc.stderr.strip()[-500:]}")
    return json.loads(proc.stdout or "{}")


# ---- files ----------------------------------------------------------------------


def parse(text: str) -> list[tuple[str, str]]:
    """(kind, text) of each list item in a known section; continuation lines are joined."""
    items: list[tuple[str, str]] = []
    kind: str | None = None
    current: list[str] | None = None

    def flush() -> None:
        nonlocal current
        if current is not None and kind is not None:
            text = " ".join(" ".join(current).split())
            if text:
                items.append((kind, text))
        current = None

    for line in text.splitlines():
        if line.startswith("#"):
            flush()
            heading = line.lstrip("#").strip().rstrip("#").strip().lower()
            kind = _KIND_BY_HEADING.get(heading) if line.startswith("## ") else None
            continue
        match = _ITEM.match(line)
        if match and kind:
            flush()
            current = [match.group(1)]
        elif current is not None and line[:1] in (" ", "\t") and line.strip():
            current.append(line.strip())
        else:
            flush()
    flush()
    return items


def read_items(root: Path, projects: set[str]) -> list[Item]:
    """Items of the global file, of the configured projects' files and of the requirement files."""
    base = root / "memory"
    items: list[Item] = []
    files = [(base / "_global.md", None, None)]
    files += [(base / f"{p}.md", p, None) for p in sorted(projects)]
    files += [(p, None, p.stem) for p in sorted((base / "requirements").glob("*.md")) if _NAME.match(p.stem)]
    for path, project, requirement in files:
        if not path.is_file():
            continue
        for kind, text in parse(path.read_text(encoding="utf-8")):
            scoped = _SCOPED.match(text) if requirement else None
            items.append(Item(kind, scoped.group(2) if scoped else text,
                              scoped.group(1) if scoped else project, requirement))
    return items


def file_for(m: Memory) -> tuple[str, str]:
    """(relative path, item text) for a memory."""
    if m.requirement:
        return f"memory/requirements/{m.requirement}.md", (f"[{m.project}] " if m.project else "") + m.content
    if m.project:
        return f"memory/{m.project}.md", m.content
    return "memory/_global.md", m.content


def add_items(text: str, title: str, items: list[tuple[str, str]]) -> str:
    """Append (kind, text) items to their sections, creating sections as needed."""
    lines = text.splitlines() if text.strip() else [f"# {title}"]
    for kind in HEADINGS:
        new = [f"- {t}" for k, t in items if k == kind]
        if not new:
            continue
        start = next((i for i, line in enumerate(lines)
                      if line.startswith("## ") and _KIND_BY_HEADING.get(line[3:].strip().lower()) == kind), None)
        if start is None:
            lines += ["", f"## {HEADINGS[kind]}", "", *new]
            continue
        end = next((i for i in range(start + 1, len(lines)) if lines[i].startswith("#")), len(lines))
        last = max((i for i in range(start + 1, end) if lines[i].strip()), default=start)
        lines[last + 1:last + 1] = ([""] if last == start else []) + new
    return "\n".join(lines).rstrip("\n") + "\n"


# ---- repository -----------------------------------------------------------------


class KnowledgeRepo:
    def __init__(self, cfg: Config, store: Store, memory: MemoryStore, *, gh: GhApi = gh_api) -> None:
        self.cfg = cfg.knowledge
        self.projects = set(cfg.projects)
        self.store = store
        self.memory = memory
        self.gh = gh
        self.dir = cfg.state_dir / "knowledge-repo"

    # Database side (caller's thread).

    def proposal(self) -> dict[str, Any] | None:
        raw = self.store.get_meta(PROPOSAL_KEY)
        return json.loads(raw) if raw else None

    def status(self) -> dict[str, Any]:
        pending = self._candidates()
        return {"repo": self.cfg.repo, "branch": self.cfg.branch, "proposal": self.proposal(),
                "synced_at": self.store.get_meta(SYNCED_KEY), "error": self.store.get_meta(ERROR_KEY),
                "not_proposed": len(pending)}

    def due(self) -> bool:
        synced = self.store.get_meta(SYNCED_KEY)
        return synced is None or self.store.clock() - parse_iso(synced) >= timedelta(
            minutes=self.cfg.sync_interval_min)

    async def sync(self) -> dict[str, Any]:
        current = self.proposal()
        # Ask before fetching: a proposal merged after the fetch must not count as closed unmerged.
        closed = bool(current) and not await asyncio.to_thread(self._is_open, current)
        items = await asyncio.to_thread(self._fetch_and_read)
        seen: set[int] = set()
        for item in items:
            try:
                seen.add(self.memory.adopt(item.content, kind=item.kind, project=item.project,
                                           requirement=item.requirement))
            except ValueError:
                continue
        removed = [m.id for m in self.memory.list(status="active", source="repo", limit=100000) if m.id not in seen]
        for mid in removed:
            self.memory.set_status(mid, "archived")
        dropped: list[int] = []
        if closed:
            dropped = [m.id for m in self.memory.list(status=None, proposal=current["branch"], limit=100000)
                       if m.source != "repo" and m.status != "archived"]
            for mid in dropped:
                self.memory.set_status(mid, "archived")
            self.store.set_meta(PROPOSAL_KEY, None)
        self.store.set_meta(SYNCED_KEY, self.store.now())
        self.store.set_meta(ERROR_KEY, None)
        return {"items": len(seen), "archived": removed, "proposal_closed": closed, "not_merged": dropped}

    def _candidates(self) -> list[Memory]:
        return [m for m in self.memory.list(status=None, proposal="", limit=100000)
                if m.source != "repo" and m.status in ("active", "pending")]

    def _pr_missing(self) -> bool:
        current = self.proposal()
        return bool(current and self.cfg.github and not current.get("number"))

    async def propose(self) -> dict[str, Any] | None:
        if not self._candidates() and not self._pr_missing():
            return None
        # Sync first: lines merged since the last sync are not proposed again.
        await self.sync()
        candidates = self._candidates()
        current = self.proposal()
        if not candidates and not self._pr_missing():
            return None
        stamp = self.store.clock().strftime("%Y%m%d-%H%M%S")
        current = await asyncio.to_thread(self._commit_and_push, candidates, current, stamp)
        self.store.set_meta(PROPOSAL_KEY, json.dumps(current))
        self.memory.set_proposal([m.id for m in candidates], current["branch"])
        return {**current, "added": [m.id for m in candidates]}

    # Git side (worker thread).

    @contextlib.contextmanager
    def _locked(self) -> Iterator[None]:
        """Serialize git work between the app's worker and CLI commands."""
        self.dir.parent.mkdir(parents=True, exist_ok=True)
        with open(self.dir.parent / "knowledge-repo.lock", "w") as fh:
            try:
                import fcntl
            except ImportError:  # Windows: no other process shares this state directory there
                yield
                return
            fcntl.flock(fh, fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(fh, fcntl.LOCK_UN)

    def _git(self, *args: str) -> str:
        return git(*args, cwd=self.dir)

    def _checkout_base(self) -> None:
        if not (self.dir / ".git").exists():
            git("clone", "--quiet", "--no-checkout", self.cfg.repo, str(self.dir))
        self._git("fetch", "--quiet", "--prune", "origin")
        self._git("checkout", "--quiet", "--force", "--detach", f"origin/{self.cfg.branch}")
        self._git("clean", "-ffdq")

    def _fetch_and_read(self) -> list[Item]:
        with self._locked():
            self._checkout_base()
            return read_items(self.dir, self.projects)

    def _is_open(self, current: dict[str, Any]) -> bool:
        try:
            if self.cfg.github and current.get("number"):
                return self.gh([f"repos/{self.cfg.github}/pulls/{current['number']}"], None).get("state") == "open"
            heads = git("ls-remote", "--heads", self.cfg.repo, f"refs/heads/{current['branch']}")
            return bool(heads.strip())
        except Exception:  # noqa: BLE001 - when unsure, keep the proposal open
            return True

    def _commit_and_push(self, candidates: list[Memory], current: dict[str, Any] | None,
                         stamp: str) -> dict[str, Any]:
        with self._locked():
            self._checkout_base()
            if current:
                self._git("checkout", "--quiet", "--force", "--detach", f"origin/{current['branch']}")
            else:
                current = {"branch": f"review-agent/knowledge-{stamp}"}
            by_file: dict[str, list[tuple[str, str]]] = {}
            for m in candidates:
                path, text = file_for(m)
                by_file.setdefault(path, []).append((m.kind, text))
            for rel, items in by_file.items():
                path = self.dir / rel
                path.parent.mkdir(parents=True, exist_ok=True)
                old = path.read_text(encoding="utf-8") if path.is_file() else ""
                title = "Global review knowledge" if path.stem == "_global" else path.stem
                path.write_text(add_items(old, title, items), encoding="utf-8")
            if by_file and self._git("status", "--porcelain", "--", *by_file).strip():
                self._git("add", "--", *by_file)
                self._git(*COMMITTER, "commit", "--quiet", "-m",
                          f"Propose {len(candidates)} review memories\n\n" + "\n".join(_line(m) for m in candidates))
                self._git("push", "--quiet", "origin", f"HEAD:refs/heads/{current['branch']}")
            self._git("checkout", "--quiet", "--force", "--detach", f"origin/{self.cfg.branch}")
        if self.cfg.github and not current.get("number"):
            pr = self.gh([f"repos/{self.cfg.github}/pulls"], {
                "title": "Review knowledge: proposed memories", "head": current["branch"], "base": self.cfg.branch,
                "body": PR_BODY + "\n".join(_line(m) for m in candidates),
            })
            current = {**current, "number": pr.get("number"), "url": pr.get("html_url")}
        return current


PR_BODY = """\
The review agent proposes these memories. Reviews read this repository as
trusted knowledge, so merge only what is right: edit or delete the other
lines in this PR. When the PR is closed, memories whose lines were not
merged are archived in the review agent. Agent-written memories come from
reviewing PR content; check them with care.

"""


def _line(m: Memory) -> str:
    scope = m.project or "global"
    if m.requirement:
        scope += f"/{m.requirement}"
    origin = "agent-written, pending" if m.source == "agent" and m.status == "pending" else m.source
    return f"- M{m.id} {m.kind} @{scope} ({origin}): {m.content}"


def from_config(cfg: Config, store: Store, memory: MemoryStore) -> KnowledgeRepo | None:
    return KnowledgeRepo(cfg, store, memory) if cfg.knowledge.repo else None
