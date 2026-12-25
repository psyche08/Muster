"""SQLite state: the event queue, PRs, requirements, reviews, rounds, findings,
comments, memories, the credit ledger and per-review leases.

The database is the source of truth across rounds. Agent sessions may be
resumed for context, but every round's prompt is rebuilt from these tables.
"""

from __future__ import annotations

import hashlib
import json
import re
import sqlite3
import unicodedata
import uuid
from contextlib import contextmanager
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any, Callable, Iterator

SCHEMA = """
CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY,
    delivery_id TEXT UNIQUE,
    type TEXT NOT NULL,
    subject TEXT,
    payload TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'queued',
    attempts INTEGER NOT NULL DEFAULT 0,
    not_before TEXT,
    result TEXT,
    error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS events_status ON events(status, not_before, id);
CREATE INDEX IF NOT EXISTS events_subject ON events(subject, id);

CREATE TABLE IF NOT EXISTS requirements (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS prs (
    project TEXT NOT NULL,
    number INTEGER NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    body TEXT NOT NULL DEFAULT '',
    author TEXT NOT NULL DEFAULT '',
    base_ref TEXT NOT NULL DEFAULT '',
    head_ref TEXT NOT NULL DEFAULT '',
    head_sha TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'open',
    requirement TEXT REFERENCES requirements(id),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (project, number)
);

CREATE TABLE IF NOT EXISTS reviews (
    key TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open',
    session_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS rounds (
    id INTEGER PRIMARY KEY,
    review_key TEXT NOT NULL REFERENCES reviews(key),
    number INTEGER NOT NULL,
    trigger_event INTEGER,
    trigger TEXT NOT NULL DEFAULT '',
    heads TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL DEFAULT 'running',
    verdict TEXT,
    summary TEXT,
    output TEXT,
    cost_usd REAL NOT NULL DEFAULT 0,
    session_id TEXT,
    report_path TEXT,
    error TEXT,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    UNIQUE (review_key, number)
);

CREATE TABLE IF NOT EXISTS findings (
    id TEXT PRIMARY KEY,
    review_key TEXT NOT NULL REFERENCES reviews(key),
    fingerprint TEXT NOT NULL,
    project TEXT NOT NULL,
    pr INTEGER,
    file TEXT NOT NULL DEFAULT '',
    line INTEGER,
    severity TEXT NOT NULL,
    category TEXT NOT NULL,
    title TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '',
    suggestion TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'open',
    first_round INTEGER NOT NULL,
    last_round INTEGER NOT NULL,
    resolution_note TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS findings_review ON findings(review_key, status);
CREATE INDEX IF NOT EXISTS findings_fingerprint ON findings(review_key, fingerprint);

CREATE TABLE IF NOT EXISTS comments (
    id INTEGER PRIMARY KEY,
    project TEXT NOT NULL,
    pr INTEGER NOT NULL,
    author TEXT NOT NULL DEFAULT '',
    body TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS comments_pr ON comments(project, pr, id);

CREATE TABLE IF NOT EXISTS memories (
    id INTEGER PRIMARY KEY,
    project TEXT,
    requirement TEXT,
    kind TEXT NOT NULL,
    content TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active',
    confidence REAL NOT NULL DEFAULT 1.0,
    hits INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    last_used_at TEXT
);
CREATE INDEX IF NOT EXISTS memories_scope ON memories(status, project, kind);

CREATE TABLE IF NOT EXISTS spend (
    id INTEGER PRIMARY KEY,
    at TEXT NOT NULL,
    review_key TEXT,
    round INTEGER,
    auth_mode TEXT NOT NULL,
    cost_usd REAL NOT NULL,
    usage TEXT,
    model_usage TEXT,
    session_id TEXT
);
CREATE INDEX IF NOT EXISTS spend_at ON spend(at);

CREATE TABLE IF NOT EXISTS leases (
    key TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

-- The PR session's conversation with the operator (app messages and the
-- agent's replies). Rounds are listed from the rounds table.
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY,
    review_key TEXT NOT NULL,
    role TEXT NOT NULL,
    author TEXT NOT NULL DEFAULT '',
    body TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS messages_review ON messages(review_key, id);

-- Knowledge kept per PR after each completed round: what it does, its
-- design decision and the files it touches (to find later PRs on the same
-- code).
CREATE TABLE IF NOT EXISTS pr_contexts (
    project TEXT NOT NULL,
    pr INTEGER NOT NULL,
    summary TEXT NOT NULL DEFAULT '',
    design TEXT NOT NULL DEFAULT '{}',
    files TEXT NOT NULL DEFAULT '[]',
    verdict TEXT NOT NULL DEFAULT '',
    round INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (project, pr)
);

-- Small runtime state, such as when the knowledge repository was last synced.
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"""

# Columns added after the first release, for databases created before them.
MIGRATIONS = (
    ("findings", "provenance", "TEXT NOT NULL DEFAULT ''"),
    ("reviews", "codex_thread_id", "TEXT"),
    ("findings", "verification", "TEXT NOT NULL DEFAULT ''"),
    ("memories", "proposal", "TEXT NOT NULL DEFAULT ''"),
    ("spend", "uses", "TEXT"),
    # {"citations": [...], "note": "..."}: the checked quotes, and what is wrong when there are none.
    ("findings", "evidence", "TEXT NOT NULL DEFAULT ''"),
    # What became of the finding (OUTCOMES), "" while that is open, and who
    # settled it: review, thread, person, merge or history (backfilled).
    ("findings", "outcome", "TEXT NOT NULL DEFAULT ''"),
    ("findings", "outcome_by", "TEXT NOT NULL DEFAULT ''"),
)

FTS_SCHEMA = """
CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
    content, tags, kind, content='memories', content_rowid='id'
);
CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories BEGIN
    INSERT INTO memories_fts(rowid, content, tags, kind) VALUES (new.id, new.content, new.tags, new.kind);
END;
CREATE TRIGGER IF NOT EXISTS memories_ad AFTER DELETE ON memories BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, content, tags, kind) VALUES ('delete', old.id, old.content, old.tags, old.kind);
END;
CREATE TRIGGER IF NOT EXISTS memories_au AFTER UPDATE OF content, tags, kind ON memories BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, content, tags, kind) VALUES ('delete', old.id, old.content, old.tags, old.kind);
    INSERT INTO memories_fts(rowid, content, tags, kind) VALUES (new.id, new.content, new.tags, new.kind);
END;
"""

OPEN = "open"
DISMISSED_STATUSES = ("false_positive", "wont_fix")
# What became of a finding, for the statistics (stats.py). A status says what
# later rounds do with it; "resolved" alone does not say whether it was right.
#   fixed: the code had the problem and no longer has it
#   false_positive: it was not a problem
#   wont_fix: it is real, and people left it
#   unaddressed: still open in the code that was merged
#   obsolete: the code it was about is gone
#   not_merged: still open when the PR was closed without merging
#   unclear: settled, but the record does not say how
OUTCOMES = ("fixed", "false_positive", "wont_fix", "unaddressed", "obsolete", "not_merged", "unclear")
OUTCOMES_VERSION = "1"
FINDING_STATUSES = ("open", "acknowledged", "resolved", "false_positive", "wont_fix")


def utcnow() -> datetime:
    return datetime.now(timezone.utc).replace(microsecond=0)


def iso(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def local(value: datetime | str | None) -> str:
    """A time for people to read: this computer's local time, with its offset.
    The database keeps UTC (iso); text shown to people uses this."""
    if not value:
        return ""
    dt = datetime.fromisoformat(value.replace("Z", "+00:00")) if isinstance(value, str) else value
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=timezone.utc)
    return dt.astimezone().strftime("%Y-%m-%d %H:%M %z")


def parse_iso(value: str) -> datetime:
    return datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)


def fingerprint(project: str, file: str, category: str, title: str) -> str:
    """Identifies a finding across rounds: its place and the words of its title, in any language."""
    words = " ".join(re.findall(r"[^\W_]+", unicodedata.normalize("NFKC", title).casefold()))
    raw = f"{project}|{file}|{category}|{words}"
    return hashlib.sha1(raw.encode()).hexdigest()[:16]


# Bump when fingerprint() changes: stored findings are then computed again.
FINGERPRINT_VERSION = "2"


class Store:
    def __init__(self, path: Path | str, *, clock=utcnow) -> None:
        self.path = Path(path)
        if str(path) != ":memory:":
            self.path.parent.mkdir(parents=True, exist_ok=True)
        self.clock = clock
        self.db = sqlite3.connect(str(path), timeout=30, isolation_level=None)
        self.db.row_factory = sqlite3.Row
        self.db.execute("PRAGMA journal_mode=WAL")
        self.db.execute("PRAGMA foreign_keys=ON")
        self.db.executescript(SCHEMA)
        for table, column, decl in MIGRATIONS:
            columns = {r["name"] for r in self.db.execute(f"PRAGMA table_info({table})")}
            if column not in columns:
                self.db.execute(f"ALTER TABLE {table} ADD COLUMN {column} {decl}")
        try:
            self.db.executescript(FTS_SCHEMA)
            self.has_fts = True
        except sqlite3.OperationalError:
            self.has_fts = False
        if self.get_meta("fingerprint_version") != FINGERPRINT_VERSION:
            self._refresh_fingerprints()
        if self.get_meta("outcomes_version") != OUTCOMES_VERSION:
            self._backfill_outcomes()

    def _backfill_outcomes(self) -> None:
        """Outcomes of findings settled before they were recorded, from the notes and the PRs' states."""
        with self.tx():
            self.db.execute("""
                UPDATE findings SET outcome_by='history', outcome=CASE
                    WHEN status IN ('false_positive', 'wont_fix') THEN status
                    WHEN resolution_note LIKE 'round %: resolved:%' THEN 'fixed'
                    WHEN resolution_note LIKE 'round %: obsolete:%' THEN 'obsolete'
                    ELSE 'unclear' END
                WHERE outcome='' AND status IN ('resolved', 'false_positive', 'wont_fix')""")
            for pr in self.db.execute("SELECT * FROM prs WHERE state IN ('merged', 'closed')").fetchall():
                self.settle_findings(f"pr:{pr['project']}#{pr['number']}", by="history")
            self.set_meta("outcomes_version", OUTCOMES_VERSION)

    def settle_findings(self, review_key: str, *, by: str = "merge") -> int:
        """Record what became of the findings still open when their PR ended."""
        project, _, number = review_key.removeprefix("pr:").rpartition("#")
        pr = self.get_pr(project, int(number))
        if pr is None or pr["state"] not in ("merged", "closed"):
            return 0
        outcome = "not_merged"
        if pr["state"] == "merged":
            last = self.last_completed_round(review_key)
            reviewed = json.loads(last["heads"] or "{}").get(f"{project}#{number}", "") if last else ""
            merged = pr["head_sha"] or ""
            # Code pushed after the last review may have fixed them; nobody looked.
            outcome = "unaddressed" if len(merged) >= 7 and reviewed.startswith(merged) else "unclear"
        cur = self.db.execute(
            "UPDATE findings SET outcome=?, outcome_by=? WHERE review_key=? "
            "AND outcome IN ('', 'not_merged', 'unaddressed', 'unclear') "
            "AND status IN ('open', 'acknowledged')", (outcome, by, review_key))
        return cur.rowcount

    def _refresh_fingerprints(self) -> None:
        self.db.execute("BEGIN IMMEDIATE")
        try:
            for r in self.db.execute("SELECT id, project, file, category, title FROM findings").fetchall():
                self.db.execute("UPDATE findings SET fingerprint=? WHERE id=?",
                                (fingerprint(r["project"], r["file"], r["category"], r["title"]), r["id"]))
            self.set_meta("fingerprint_version", FINGERPRINT_VERSION)
            self.db.execute("COMMIT")
        except BaseException:
            self.db.execute("ROLLBACK")
            raise

    def now(self) -> str:
        return iso(self.clock())

    def get_meta(self, key: str) -> str | None:
        row = self.db.execute("SELECT value FROM meta WHERE key=?", (key,)).fetchone()
        return row["value"] if row else None

    def set_meta(self, key: str, value: str | None) -> None:
        if value is None:
            self.db.execute("DELETE FROM meta WHERE key=?", (key,))
        else:
            self.db.execute("INSERT INTO meta(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                            (key, value))

    @contextmanager
    def tx(self) -> Iterator[sqlite3.Connection]:
        self.db.execute("BEGIN IMMEDIATE")
        try:
            yield self.db
        except BaseException:
            self.db.execute("ROLLBACK")
            raise
        else:
            self.db.execute("COMMIT")

    def close(self) -> None:
        self.db.close()

    # ---- events -------------------------------------------------------------

    def enqueue_event(
        self, type_: str, payload: dict[str, Any], *, subject: str | None, delivery_id: str | None = None
    ) -> tuple[int, bool]:
        now = self.now()
        with self.tx() as db:
            if delivery_id:
                row = db.execute("SELECT id FROM events WHERE delivery_id = ?", (delivery_id,)).fetchone()
                if row:
                    return int(row["id"]), False
            cur = db.execute(
                "INSERT INTO events(delivery_id, type, subject, payload, created_at, updated_at) VALUES (?,?,?,?,?,?)",
                (delivery_id, type_, subject, json.dumps(payload, sort_keys=True), now, now),
            )
            return int(cur.lastrowid), True

    def claim_event(self, event_id: int | None = None) -> sqlite3.Row | None:
        """Mark one runnable event as running and return it.

        With an id, claim exactly that event; otherwise the oldest queued or
        deferred event whose not_before has passed.
        """
        now = self.now()
        with self.tx() as db:
            if event_id is not None:
                row = db.execute(
                    "SELECT * FROM events WHERE id = ? AND status IN ('queued','deferred')", (event_id,)
                ).fetchone()
            else:
                row = db.execute(
                    "SELECT * FROM events WHERE status IN ('queued','deferred') "
                    "AND (not_before IS NULL OR not_before <= ?) ORDER BY id LIMIT 1",
                    (now,),
                ).fetchone()
            if row is None:
                return None
            db.execute(
                "UPDATE events SET status='running', attempts=attempts+1, updated_at=? WHERE id=?",
                (now, row["id"]),
            )
            return db.execute("SELECT * FROM events WHERE id = ?", (row["id"],)).fetchone()

    def finish_event(
        self,
        event_id: int,
        status: str,
        *,
        result: dict[str, Any] | None = None,
        error: str | None = None,
        not_before: str | None = None,
    ) -> None:
        self.db.execute(
            "UPDATE events SET status=?, result=?, error=?, not_before=?, updated_at=? WHERE id=?",
            (status, json.dumps(result) if result is not None else None, error, not_before, self.now(), event_id),
        )

    def get_event(self, event_id: int) -> sqlite3.Row | None:
        return self.db.execute("SELECT * FROM events WHERE id = ?", (event_id,)).fetchone()

    def list_events(self, status: str | None = None, limit: int = 50) -> list[sqlite3.Row]:
        if status:
            return self.db.execute(
                "SELECT * FROM events WHERE status = ? ORDER BY id DESC LIMIT ?", (status, limit)
            ).fetchall()
        return self.db.execute("SELECT * FROM events ORDER BY id DESC LIMIT ?", (limit,)).fetchall()

    def newer_pending_event(self, subject: str, after_id: int, types: tuple[str, ...]) -> int | None:
        marks = ",".join("?" * len(types))
        row = self.db.execute(
            f"SELECT id FROM events WHERE subject = ? AND id > ? AND type IN ({marks}) "
            "AND status IN ('queued','deferred','running') ORDER BY id DESC LIMIT 1",
            (subject, after_id, *types),
        ).fetchone()
        return int(row["id"]) if row else None

    def recover_orphans(self, host: str, alive: Callable[[int], bool]) -> list[str]:
        """Free the reviews of this host's workers that stopped mid-event (say, the app was quit).

        Their leases are released, their events queued again and their
        unfinished rounds marked failed, so the review does not wait for the
        lease to expire.
        """
        now = self.now()
        freed: list[str] = []
        with self.tx() as db:
            for row in db.execute("SELECT key, owner FROM leases").fetchall():
                owner_host, _, pid = row["owner"].rpartition(":")
                if owner_host != host or not pid.isdigit() or alive(int(pid)):
                    continue
                key = row["key"]
                db.execute("DELETE FROM leases WHERE key=?", (key,))
                db.execute("UPDATE events SET status='queued', updated_at=? WHERE status='running' AND subject=?",
                           (now, key.removeprefix("pr:")))
                db.execute("UPDATE rounds SET status='failed', error=?, finished_at=? "
                           "WHERE review_key=? AND status='running'", ("interrupted: the worker stopped", now, key))
                freed.append(key)
        return freed

    def requeue_stale_running(self, older_than: timedelta) -> int:
        """Return events left 'running' by a crashed process to the queue."""
        cutoff = iso(self.clock() - older_than)
        cur = self.db.execute(
            "UPDATE events SET status='queued', updated_at=? WHERE status='running' AND updated_at < ?",
            (self.now(), cutoff),
        )
        return cur.rowcount

    # ---- requirements and PRs ----------------------------------------------

    def upsert_requirement(self, req_id: str, *, title: str | None = None, description: str | None = None) -> None:
        now = self.now()
        self.db.execute(
            "INSERT INTO requirements(id, title, description, created_at, updated_at) VALUES (?,?,?,?,?) "
            "ON CONFLICT(id) DO UPDATE SET title=COALESCE(?, title), description=COALESCE(?, description), updated_at=?",
            (req_id, title or "", description or "", now, now, title, description, now),
        )

    def get_requirement(self, req_id: str) -> sqlite3.Row | None:
        return self.db.execute("SELECT * FROM requirements WHERE id = ?", (req_id,)).fetchone()

    def upsert_pr(self, project: str, number: int, **fields: Any) -> sqlite3.Row:
        allowed = {"title", "body", "author", "base_ref", "head_ref", "head_sha", "state", "requirement"}
        fields = {k: v for k, v in fields.items() if k in allowed and v is not None}
        now = self.now()
        with self.tx() as db:
            exists = db.execute("SELECT 1 FROM prs WHERE project=? AND number=?", (project, number)).fetchone()
            if not exists:
                db.execute("INSERT INTO prs(project, number, updated_at) VALUES (?,?,?)", (project, number, now))
            if fields:
                sets = ", ".join(f"{k}=?" for k in fields)
                db.execute(
                    f"UPDATE prs SET {sets}, updated_at=? WHERE project=? AND number=?",
                    (*fields.values(), now, project, number),
                )
            return db.execute("SELECT * FROM prs WHERE project=? AND number=?", (project, number)).fetchone()

    def get_pr(self, project: str, number: int) -> sqlite3.Row | None:
        return self.db.execute("SELECT * FROM prs WHERE project=? AND number=?", (project, number)).fetchone()

    def prs_for_requirement(self, req_id: str, *, open_only: bool = True) -> list[sqlite3.Row]:
        sql = "SELECT * FROM prs WHERE requirement = ?"
        if open_only:
            sql += " AND state = 'open'"
        return self.db.execute(sql + " ORDER BY project, number", (req_id,)).fetchall()

    # ---- reviews and rounds ---------------------------------------------------

    def ensure_review(self, key: str, kind: str = "pr") -> sqlite3.Row:
        now = self.now()
        self.db.execute(
            "INSERT INTO reviews(key, kind, created_at, updated_at) VALUES (?,?,?,?) ON CONFLICT(key) DO NOTHING",
            (key, kind, now, now),
        )
        return self.get_review(key)

    def get_review(self, key: str) -> sqlite3.Row | None:
        return self.db.execute("SELECT * FROM reviews WHERE key = ?", (key,)).fetchone()

    def list_reviews(self, status: str | None = None) -> list[sqlite3.Row]:
        if status:
            return self.db.execute("SELECT * FROM reviews WHERE status=? ORDER BY updated_at DESC", (status,)).fetchall()
        return self.db.execute("SELECT * FROM reviews ORDER BY updated_at DESC").fetchall()

    def set_review(self, key: str, **fields: Any) -> None:
        allowed = {"status", "session_id", "codex_thread_id"}
        fields = {k: v for k, v in fields.items() if k in allowed}
        if not fields:
            return
        sets = ", ".join(f"{k}=?" for k in fields)
        self.db.execute(f"UPDATE reviews SET {sets}, updated_at=? WHERE key=?", (*fields.values(), self.now(), key))

    def start_round(self, review_key: str, *, trigger_event: int | None, trigger: str, heads: dict[str, str]) -> sqlite3.Row:
        now = self.now()
        with self.tx() as db:
            row = db.execute(
                "SELECT COALESCE(MAX(number), 0) AS n FROM rounds WHERE review_key = ?", (review_key,)
            ).fetchone()
            number = int(row["n"]) + 1
            cur = db.execute(
                "INSERT INTO rounds(review_key, number, trigger_event, trigger, heads, started_at) VALUES (?,?,?,?,?,?)",
                (review_key, number, trigger_event, trigger, json.dumps(heads, sort_keys=True), now),
            )
            db.execute("UPDATE reviews SET updated_at=? WHERE key=?", (now, review_key))
            return db.execute("SELECT * FROM rounds WHERE id = ?", (cur.lastrowid,)).fetchone()

    def finish_round(self, round_id: int, **fields: Any) -> None:
        allowed = {"status", "verdict", "summary", "output", "cost_usd", "session_id", "report_path", "error"}
        fields = {k: (json.dumps(v) if k == "output" and v is not None else v) for k, v in fields.items() if k in allowed}
        sets = ", ".join(f"{k}=?" for k in fields)
        self.db.execute(
            f"UPDATE rounds SET {sets}, finished_at=? WHERE id=?", (*fields.values(), self.now(), round_id)
        )

    def rounds(self, review_key: str) -> list[sqlite3.Row]:
        return self.db.execute("SELECT * FROM rounds WHERE review_key=? ORDER BY number", (review_key,)).fetchall()

    def last_completed_round(self, review_key: str) -> sqlite3.Row | None:
        return self.db.execute(
            "SELECT * FROM rounds WHERE review_key=? AND status='completed' ORDER BY number DESC LIMIT 1",
            (review_key,),
        ).fetchone()

    # ---- findings -------------------------------------------------------------

    def new_finding_id(self) -> str:
        return "F-" + uuid.uuid4().hex[:8]

    def insert_finding(self, review_key: str, round_no: int, f: dict[str, Any]) -> str:
        fid = self.new_finding_id()
        self.db.execute(
            "INSERT INTO findings(id, review_key, fingerprint, project, pr, file, line, severity, category, title, "
            "detail, suggestion, provenance, verification, evidence, status, first_round, last_round, updated_at) "
            "VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (
                fid, review_key, f["fingerprint"], f["project"], f.get("pr"), f.get("file", ""), f.get("line"),
                f["severity"], f["category"], f["title"], f.get("detail", ""), f.get("suggestion", ""),
                f.get("provenance", ""), f.get("verification", ""), f.get("evidence", ""), OPEN, round_no, round_no, self.now(),
            ),
        )
        return fid

    def update_finding(self, finding_id: str, **fields: Any) -> None:
        allowed = {"file", "line", "severity", "category", "title", "detail", "suggestion", "status",
                   "last_round", "resolution_note", "fingerprint", "provenance", "verification", "evidence",
                   "outcome", "outcome_by"}
        fields = {k: v for k, v in fields.items() if k in allowed}
        if not fields:
            return
        sets = ", ".join(f"{k}=?" for k in fields)
        self.db.execute(f"UPDATE findings SET {sets}, updated_at=? WHERE id=?", (*fields.values(), self.now(), finding_id))

    def get_finding(self, finding_id: str) -> sqlite3.Row | None:
        return self.db.execute("SELECT * FROM findings WHERE id=?", (finding_id,)).fetchone()

    def findings(self, review_key: str, statuses: tuple[str, ...] | None = None) -> list[sqlite3.Row]:
        if statuses:
            marks = ",".join("?" * len(statuses))
            return self.db.execute(
                f"SELECT * FROM findings WHERE review_key=? AND status IN ({marks}) ORDER BY first_round, id",
                (review_key, *statuses),
            ).fetchall()
        return self.db.execute(
            "SELECT * FROM findings WHERE review_key=? ORDER BY first_round, id", (review_key,)
        ).fetchall()

    def findings_by_fingerprint(self, review_key: str, fingerprint: str) -> list[sqlite3.Row]:
        return self.db.execute(
            "SELECT * FROM findings WHERE review_key=? AND fingerprint=? ORDER BY first_round", (review_key, fingerprint)
        ).fetchall()

    # ---- comments -------------------------------------------------------------

    def add_comment(self, project: str, pr: int, author: str, body: str) -> int:
        cur = self.db.execute(
            "INSERT INTO comments(project, pr, author, body, created_at) VALUES (?,?,?,?,?)",
            (project, pr, author, body, self.now()),
        )
        return int(cur.lastrowid)

    def comments_after(self, prs: list[tuple[str, int]], after_id: int) -> list[sqlite3.Row]:
        rows: list[sqlite3.Row] = []
        for project, number in prs:
            rows += self.db.execute(
                "SELECT * FROM comments WHERE project=? AND pr=? AND id>? ORDER BY id", (project, number, after_id)
            ).fetchall()
        return sorted(rows, key=lambda r: r["id"])

    def max_comment_id(self) -> int:
        return int(self.db.execute("SELECT COALESCE(MAX(id),0) AS m FROM comments").fetchone()["m"])

    # ---- session messages -----------------------------------------------------

    def add_message(self, review_key: str, role: str, body: str, *, author: str = "") -> int:
        cur = self.db.execute(
            "INSERT INTO messages(review_key, role, author, body, created_at) VALUES (?,?,?,?,?)",
            (review_key, role, author, body, self.now()),
        )
        return int(cur.lastrowid)

    def messages(self, review_key: str, *, after_id: int = 0, role: str | None = None) -> list[sqlite3.Row]:
        sql, args = "SELECT * FROM messages WHERE review_key=? AND id>?", [review_key, after_id]
        if role:
            sql += " AND role=?"
            args.append(role)
        return self.db.execute(sql + " ORDER BY id", args).fetchall()

    # ---- PR knowledge -----------------------------------------------------------

    def upsert_pr_context(self, project: str, pr: int, **fields: Any) -> None:
        values = {k: (json.dumps(v) if k in ("design", "files") else v) for k, v in fields.items()}
        values["updated_at"] = self.now()
        cols = ", ".join(values)
        updates = ", ".join(f"{k}=excluded.{k}" for k in values)
        self.db.execute(
            f"INSERT INTO pr_contexts(project, pr, {cols}) VALUES (?,?,{','.join('?' * len(values))}) "
            f"ON CONFLICT(project, pr) DO UPDATE SET {updates}",
            (project, pr, *values.values()),
        )

    def pr_contexts(self, *, project: str | None = None, requirement: str | None = None) -> list[sqlite3.Row]:
        # Requirement, title and state come from the PR row, so linking a PR
        # to a requirement after its review is seen at once.
        sql = ("SELECT c.*, p.requirement, p.title, p.state FROM pr_contexts c "
               "JOIN prs p ON p.project = c.project AND p.number = c.pr WHERE 1=1")
        args: list[Any] = []
        if project:
            sql += " AND c.project=?"
            args.append(project)
        if requirement:
            sql += " AND p.requirement=?"
            args.append(requirement)
        return self.db.execute(sql + " ORDER BY c.updated_at DESC", args).fetchall()

    # ---- spend ----------------------------------------------------------------

    def record_spend(self, *, review_key: str | None, round_no: int | None, auth_mode: str, cost_usd: float,
                     usage: Any = None, model_usage: Any = None, session_id: str | None = None,
                     uses: list[dict[str, Any]] | None = None) -> None:
        self.db.execute(
            "INSERT INTO spend(at, review_key, round, auth_mode, cost_usd, usage, model_usage, session_id, uses) "
            "VALUES (?,?,?,?,?,?,?,?,?)",
            (self.now(), review_key, round_no, auth_mode, float(cost_usd or 0.0),
             json.dumps(usage) if usage is not None else None,
             json.dumps(model_usage) if model_usage is not None else None, session_id,
             json.dumps(uses, ensure_ascii=False) if uses else None),
        )

    def round_uses(self, review_key: str) -> dict[int, list[dict[str, Any]]]:
        """What each round of a review used, per spend row's uses."""
        out: dict[int, list[dict[str, Any]]] = {}
        for row in self.db.execute("SELECT round, uses FROM spend WHERE review_key=? AND round IS NOT NULL "
                                   "AND uses IS NOT NULL ORDER BY id", (review_key,)):
            out.setdefault(int(row["round"]), []).extend(json.loads(row["uses"]))
        return out

    def spent_between(self, start: str, end: str) -> float:
        row = self.db.execute(
            "SELECT COALESCE(SUM(cost_usd), 0) AS s FROM spend WHERE at >= ? AND at < ?", (start, end)
        ).fetchone()
        return float(row["s"])

    # ---- leases ---------------------------------------------------------------

    def acquire_lease(self, key: str, owner: str, ttl: timedelta) -> bool:
        now = self.clock()
        with self.tx() as db:
            row = db.execute("SELECT owner, expires_at FROM leases WHERE key=?", (key,)).fetchone()
            if row and row["owner"] != owner and parse_iso(row["expires_at"]) > now:
                return False
            db.execute(
                "INSERT INTO leases(key, owner, expires_at) VALUES (?,?,?) "
                "ON CONFLICT(key) DO UPDATE SET owner=excluded.owner, expires_at=excluded.expires_at",
                (key, owner, iso(now + ttl)),
            )
            return True

    def release_lease(self, key: str, owner: str) -> None:
        self.db.execute("DELETE FROM leases WHERE key=? AND owner=?", (key, owner))
