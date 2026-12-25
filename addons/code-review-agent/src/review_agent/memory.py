"""Long-term review memory.

Three scopes share one table:

* global (project NULL): rules for every review, written by people;
* project: conventions, recurring patterns, hotspots and known false positives
  of one repository;
* requirement: cross-project contracts noted while reviewing one requirement.

Memories come from four sources. People add them with the CLI ("human").
Review feedback adds them ("feedback"), for example when a finding is judged
a false positive. The agent may propose them ("agent"); because the agent
reads untrusted PR content, its proposals stay "pending" until a person
approves them unless the configuration says otherwise. With a knowledge
repository (knowledge_repo.py), its reviewed content is imported as "repo"
memories, and the others are proposed to it in a pull request; `proposal`
names the branch a memory was proposed on.
"""

from __future__ import annotations

import math
import re
import sqlite3
import unicodedata
from collections import Counter
from dataclasses import dataclass
from typing import Iterable

from .config import REQUIREMENT_ID
from .store import Store

KINDS = ("convention", "pattern", "false_positive", "decision", "contract", "hotspot", "note")
SOURCES = ("human", "feedback", "agent", "repo")
STATUSES = ("active", "pending", "archived")
_WORD = re.compile(r"[a-z0-9_]{3,}")
# Chinese characters, kana and Hangul.
_CJK = re.compile("[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\u3040-\u30ff\uac00-\ud7af]+")


@dataclass(frozen=True)
class Memory:
    id: int
    project: str | None
    requirement: str | None
    kind: str
    content: str
    tags: str
    source: str
    status: str
    confidence: float
    hits: int
    proposal: str = ""

    @classmethod
    def from_row(cls, row: sqlite3.Row) -> "Memory":
        return cls(
            id=row["id"], project=row["project"], requirement=row["requirement"], kind=row["kind"],
            content=row["content"], tags=row["tags"], source=row["source"], status=row["status"],
            confidence=row["confidence"], hits=row["hits"], proposal=row["proposal"],
        )

    def render(self) -> str:
        scope = self.project or "global"
        if self.requirement:
            scope += f"/{self.requirement}"
        flag = "" if self.source != "agent" else " (agent-written)"
        return f"[M{self.id} {self.kind} @{scope}{flag}] {self.content}"


class MemoryStore:
    def __init__(self, store: Store) -> None:
        self.store = store
        self.db = store.db

    def add(
        self,
        content: str,
        *,
        kind: str,
        project: str | None = None,
        requirement: str | None = None,
        tags: Iterable[str] = (),
        source: str = "human",
        status: str = "active",
        confidence: float = 1.0,
    ) -> int:
        if kind not in KINDS:
            raise ValueError(f"memory kind must be one of {KINDS}")
        if source not in SOURCES or status not in STATUSES:
            raise ValueError("invalid memory source or status")
        if requirement is not None and not REQUIREMENT_ID.match(requirement):
            raise ValueError("requirement ids use letters, digits, '.', '_' and '-'")
        content = " ".join(content.split())
        if not content:
            raise ValueError("memory content is empty")
        if len(content) > 2000:
            raise ValueError("memory content is longer than 2000 characters")
        dup = self.db.execute(
            "SELECT id, status FROM memories WHERE kind=? AND content=? AND project IS ? AND requirement IS ?",
            (kind, content, project, requirement),
        ).fetchone()
        if dup:
            # Seen again: reinforce instead of duplicating. A human or feedback
            # source upgrades an agent proposal to active.
            new_status = "active" if (status == "active" or dup["status"] == "active") else dup["status"]
            self.db.execute(
                "UPDATE memories SET confidence=MIN(1.0, confidence+0.1), status=? WHERE id=?", (new_status, dup["id"])
            )
            return int(dup["id"])
        cur = self.db.execute(
            "INSERT INTO memories(project, requirement, kind, content, tags, source, status, confidence, created_at) "
            "VALUES (?,?,?,?,?,?,?,?,?)",
            (project, requirement, kind, content, " ".join(tags), source, status, confidence, self.store.now()),
        )
        return int(cur.lastrowid)

    def adopt(self, content: str, *, kind: str, project: str | None, requirement: str | None) -> int:
        """Make a memory match a line of the knowledge repository: active, source repo."""
        content = " ".join(content.split())
        row = self.db.execute(
            "SELECT id FROM memories WHERE kind=? AND content=? AND project IS ? AND requirement IS ?",
            (kind, content, project, requirement),
        ).fetchone()
        if row:
            self.db.execute("UPDATE memories SET source='repo', status='active', confidence=1.0, proposal='' "
                            "WHERE id=?", (row["id"],))
            return int(row["id"])
        return self.add(content, kind=kind, project=project, requirement=requirement, source="repo")

    def set_proposal(self, memory_ids: Iterable[int], proposal: str) -> None:
        ids = list(memory_ids)
        if ids:
            self.db.execute(f"UPDATE memories SET proposal=? WHERE id IN ({','.join('?' * len(ids))})",
                            (proposal, *ids))

    def set_status(self, memory_id: int, status: str) -> bool:
        if status not in STATUSES:
            raise ValueError(f"status must be one of {STATUSES}")
        return self.db.execute("UPDATE memories SET status=? WHERE id=?", (status, memory_id)).rowcount == 1

    def get(self, memory_id: int) -> Memory | None:
        row = self.db.execute("SELECT * FROM memories WHERE id=?", (memory_id,)).fetchone()
        return Memory.from_row(row) if row else None

    def list(self, *, status: str | None = "active", project: str | None = None, limit: int = 100,
             source: str | None = None, proposal: str | None = None) -> list[Memory]:
        sql, args = "SELECT * FROM memories WHERE 1=1", []
        # proposal="" selects memories not proposed yet; the other filters ignore empty values.
        filters = {"status": status or None, "project": project or None, "source": source or None,
                   "proposal": proposal}
        for column, value in filters.items():
            if value is not None:
                sql += f" AND {column}=?"
                args.append(value)
        sql += " ORDER BY id DESC LIMIT ?"
        args.append(limit)
        return [Memory.from_row(r) for r in self.db.execute(sql, args).fetchall()]

    def search(
        self,
        query: str,
        *,
        projects: Iterable[str] | None = None,
        requirement: str | None = None,
        kinds: Iterable[str] | None = None,
        limit: int = 10,
        include_pending: bool = False,
    ) -> list[Memory]:
        """Rank memories in scope by text relevance, confidence and use."""
        statuses = ("active", "pending") if include_pending else ("active",)
        where = [f"m.status IN ({','.join('?' * len(statuses))})"]
        args: list[object] = list(statuses)
        projects = list(projects or [])
        if projects:
            where.append(f"(m.project IS NULL OR m.project IN ({','.join('?' * len(projects))}))")
            args += projects
        if requirement:
            where.append("(m.requirement IS NULL OR m.requirement = ?)")
            args.append(requirement)
        else:
            where.append("m.requirement IS NULL")
        kinds = list(kinds or [])
        if kinds:
            where.append(f"m.kind IN ({','.join('?' * len(kinds))})")
            args += kinds

        rows = self.db.execute(
            f"SELECT m.* FROM memories m WHERE {' AND '.join(where)} ORDER BY m.confidence DESC, m.hits DESC",
            args).fetchall()
        terms = set(_terms(query))
        if terms:
            rows = _rank(rows, terms)
        return [Memory.from_row(r) for r in rows[:limit]]

    def relevant(self, *, projects: list[str], requirement: str | None, hints: Iterable[str], limit: int) -> list[Memory]:
        """Memories injected into a round's prompt.

        Human and feedback memories for the projects in scope come first
        (conventions and known false positives always apply), then
        text-matched memories for the changed paths and titles.
        """
        chosen: dict[int, Memory] = {}
        for kind in ("convention", "false_positive", "decision", "contract"):
            for m in self.search("", projects=projects, requirement=requirement, kinds=[kind], limit=limit):
                if m.source != "agent":
                    chosen.setdefault(m.id, m)
        query = " ".join(hints)
        for m in self.search(query, projects=projects, requirement=requirement, limit=limit):
            chosen.setdefault(m.id, m)
        picked = list(chosen.values())[:limit]
        if picked:
            marks = ",".join("?" * len(picked))
            self.db.execute(
                f"UPDATE memories SET hits=hits+1, last_used_at=? WHERE id IN ({marks})",
                (self.store.now(), *[m.id for m in picked]),
            )
        return picked


def _terms(text: str) -> list[str]:
    """The words of a text to match on: Latin words and identifiers of three
    letters or more (snake_case also by its parts), and each pair of
    neighbouring characters where words are not separated by spaces."""
    text = unicodedata.normalize("NFKC", text).lower()
    terms: list[str] = []
    for word in _WORD.findall(text):
        parts = word.split("_")
        terms += [t for t in ([word, *parts] if len(parts) > 1 else [word]) if len(t) >= 3]
    for run in _CJK.findall(text):
        terms += [run[i:i + 2] for i in range(len(run) - 1)]
    return terms


def _rank(rows: list[sqlite3.Row], terms: set[str]) -> list[sqlite3.Row]:
    """The rows with any of the terms, best first: BM25 plus confidence and use.

    Computed here and not by SQLite FTS5, whose tokenizer takes a whole run of
    Chinese, with the identifiers next to it, for one word. A store holds
    hundreds of memories, so reading them all is cheap.
    """
    docs = [Counter(_terms(f"{r['content']} {r['tags']} {r['kind']}")) for r in rows]
    mean = sum(d.total() for d in docs) / len(docs) if docs else 0
    weight = {}
    for term in terms:
        n = sum(term in d for d in docs)
        weight[term] = math.log(1 + (len(docs) - n + 0.5) / (n + 0.5))
    scored = []
    for row, doc in zip(rows, docs, strict=True):
        found = [t for t in terms if t in doc]
        if found:
            norm = 1.2 * (0.25 + 0.75 * doc.total() / mean)
            text = sum(weight[t] * doc[t] * 2.2 / (doc[t] + norm) for t in found)
            scored.append((text + row["confidence"] + row["hits"] * 0.01, row))
    return [row for _, row in sorted(scored, key=lambda s: s[0], reverse=True)]
