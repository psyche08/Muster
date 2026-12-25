from __future__ import annotations

import subprocess
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Callable

import pytest

from review_agent.config import parse_config
from review_agent.runner import AgentRequest, AgentResult
from review_agent.store import Store


def sh(*args: str, cwd: Path) -> str:
    return subprocess.run(args, cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


class Repo:
    """A synthetic upstream repository with a main branch."""

    def __init__(self, path: Path) -> None:
        self.path = path
        path.mkdir(parents=True)
        sh("git", "init", "-q", "-b", "main", cwd=path)
        sh("git", "config", "user.email", "dev@example.invalid", cwd=path)
        sh("git", "config", "user.name", "Example Dev", cwd=path)

    def commit(self, files: dict[str, str], message: str, branch: str = "main") -> str:
        current = sh("git", "symbolic-ref", "--short", "HEAD", cwd=self.path)
        if current != branch:
            exists = subprocess.run(["git", "rev-parse", "--verify", "-q", branch], cwd=self.path,
                                    capture_output=True).returncode == 0
            sh("git", "checkout", "-q", *([] if exists else ["-b"]), branch, cwd=self.path)
        for name, text in files.items():
            target = self.path / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text)
        sh("git", "add", "-A", cwd=self.path)
        sh("git", "commit", "-q", "-m", message, cwd=self.path)
        return sh("git", "rev-parse", "HEAD", cwd=self.path)


@pytest.fixture
def repos(tmp_path: Path) -> dict[str, Repo]:
    api = Repo(tmp_path / "upstream" / "api")
    api.commit({"server.py": "def handler(req):\n    return {'id': req.id}\n"}, "api base")
    web = Repo(tmp_path / "upstream" / "web")
    web.commit({"client.js": "export const getId = (r) => r.id;\n"}, "web base")
    return {"api": api, "web": web}


def make_config(tmp_path: Path, repos: dict[str, Repo], **overrides: Any):
    raw: dict[str, Any] = {
        "state_dir": str(tmp_path / "state"),
        "auth": {"mode": "api_key", "api_key_env": "TEST_REVIEW_KEY"},
        "budget": {"monthly_usd": 10.0, "per_round_usd": 2.0, "min_round_usd": 0.5},
        "sandbox": {"backend": "local", "timeout_s": 30},
        # Scripted findings quote no code, except in test_evidence.py.
        "review": {"resume_sessions": True, "check_evidence": False},
        # Off unless a test scripts the verifier's turns (test_verify.py).
        "verify": {"enabled": False},
        "projects": {
            "api": {"repo": str(repos["api"].path), "fetch_pr_refs": False,
                    "steps": {"build": "python3 -m py_compile server.py", "test": "test -f server.py"}},
            "web": {"repo": str(repos["web"].path), "fetch_pr_refs": False,
                    "steps": {"build": "test -f client.js"}},
        },
    }
    for section, values in overrides.items():
        if isinstance(values, dict) and isinstance(raw.get(section), dict):
            raw[section] = {**raw[section], **values}
        else:
            raw[section] = values
    return parse_config(raw, base_dir=tmp_path)


@dataclass
class FakeRunner:
    """Scripted agent: each call pops a function that builds the structured output."""

    script: list[Callable[[AgentRequest], dict[str, Any]]] = field(default_factory=list)
    requests: list[AgentRequest] = field(default_factory=list)
    cost: float = 0.25

    async def run(self, request: AgentRequest) -> AgentResult:
        self.requests.append(request)
        build = self.script.pop(0)
        out = build(request)
        if hasattr(out, "__await__"):
            out = await out
        return AgentResult(ok=True, subtype="success", structured=out, text="", session_id=f"sess-{len(self.requests)}",
                           cost_usd=self.cost, num_turns=3,
                           uses=[{"engine": "claude", "model": "fake", "output_tokens": 100, "usd": self.cost,
                                  "unit": "", "units": 0.0, "show": "cost", "budget": True}])


def output(**kw: Any) -> dict[str, Any]:
    base = {"verdict": "comment", "summary": "Summary.", "findings": [], "previous_findings": [], "checks": [],
            "cross_project": [], "memory_suggestions": []}
    base.update(kw)
    return base


def finding(project: str, title: str, *, file: str = "server.py", line: int | None = 2, severity: str = "major",
            category: str = "correctness", existing_id: str | None = None) -> dict[str, Any]:
    return {"project": project, "file": file, "line": line, "severity": severity, "category": category,
            "title": title, "detail": "Detail.", "suggestion": "Fix it.", "existing_id": existing_id}


class Clock:
    def __init__(self, start: datetime | None = None) -> None:
        self.now = start or datetime(2026, 12, 16, 12, 0, tzinfo=timezone.utc)

    def __call__(self) -> datetime:
        return self.now


@pytest.fixture
def clock() -> Clock:
    return Clock()


@pytest.fixture
def store(tmp_path: Path, clock: Clock) -> Store:
    s = Store(tmp_path / "test.db", clock=clock)
    yield s
    s.close()
