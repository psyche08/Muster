"""A desktop session's turn is copied from the record Claude Code keeps of it."""

from __future__ import annotations

import json
from pathlib import Path
from types import SimpleNamespace
from typing import Any

from review_agent.coverage import Coverage
from review_agent.desktop_runner import DesktopAgentRunner
from review_agent.desktop_transcript import Mirror
from review_agent.runner import AgentRequest

from conftest import make_config
from test_desktop_runner import SCHEMA, Clock, FakeMuster

ANSWER = '{"verdict": "approve", "findings": []}'


def _record(tmp_path: Path) -> Path:
    path = tmp_path / "projects" / "-ws" / "sess-1.jsonl"
    path.parent.mkdir(parents=True, exist_ok=True)
    return path


def _write(path: Path, *records: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a") as fh:
        for r in records:
            fh.write((r if isinstance(r, str) else json.dumps(r)) + "\n")


def _says(mid: str, *blocks: dict[str, Any], out: int = 10, cwd: str = "/ws") -> dict[str, Any]:
    return {"type": "assistant", "cwd": cwd, "message": {"id": mid, "model": "claude-x", "content": list(blocks), "usage": {
        "input_tokens": 1, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 5, "output_tokens": out}}}


def _uses(cid: str, name: str, **args: Any) -> dict[str, Any]:
    return {"type": "tool_use", "id": cid, "name": name, "input": args}


def _returns(cid: str, content: Any = "ok", **extra: Any) -> dict[str, Any]:
    return {"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": cid, "content": content, **extra}]}}


def _req(tmp_path: Path, files: str = "", **kw: Any) -> tuple[AgentRequest, list[tuple[str, str, str]]]:
    ws = tmp_path / "ws" / "pr-api-1"
    (ws / "api").mkdir(parents=True, exist_ok=True)
    lines: list[tuple[str, str, str]] = []
    tools = SimpleNamespace(coverage=Coverage(ws / "api", [("M", f) for f in files.split()]))
    return AgentRequest(prompt="Review.", system_prompt="", cwd=ws, tools=tools, max_budget_usd=0.0,  # type: ignore[arg-type]
                        output_schema=SCHEMA, transcript_path=tmp_path / "transcript.jsonl",
                        activity=lambda *a: lines.append(a), **kw), lines


def test_calls_text_files_and_tokens_are_copied(tmp_path):
    req, lines = _req(tmp_path, "a.py b.py c.py d.py e.py f.py")
    root = str(req.cwd / "api")
    record = _record(tmp_path)
    _write(record, {"type": "last-prompt"}, "not json", {"type": "assistant", "message": None},
           _says("m1", {"type": "text", "text": "Looking."}, out=3),
           _says("m1", _uses("t1", "Read", file_path=f"{root}/a.py"), out=9),
           _says("m2", _uses("t2", "Bash", command=f"D={root}; cat $D/b.py && ls c.py"),
                 _uses("t3", "Read", file_path=f"{root}/d.py"), _uses("t4", "mcp__ccd_turn__update_plan")),
           _returns("t1"), _returns("t2", [{"type": "text", "text": "x"}]), _returns("t3", "no such file", is_error=True),
           _says("m3", _uses("t5", "Read", file_path="/p/sess-1/tool-results/x.txt")),
           _returns("t5", "1\tdiff --git a/e.py b/e.py\n2\t--- a/e.py"))
    _write(record.parent / "sess-1" / "subagents" / "agent-z.jsonl",
           _says("s1", _uses("t6", "Read", file_path="f.py"), {"type": "text", "text": "sub"}, cwd=root), _returns("t6"))
    mirror = Mirror(tmp_path / "projects", "sess-1")
    mirror.poll(req)
    mirror.poll(req)   # nothing is copied twice

    assert req.coverage.missed() == ["c.py", "d.py"]
    assert [text for _, kind, text in lines if kind == "text"] == ["Looking."]
    assert sum(kind == "tool" for _, kind, _ in lines) == 5
    saved = [json.loads(x) for x in (tmp_path / "transcript.jsonl").read_text().splitlines()]
    assert [(s["tool"], s["subagent"]) for s in saved] == [
        ("Read", None), ("Bash", None), ("Read", None), ("Read", None), ("Read", "z")]
    assert mirror.settled
    assert mirror.tokens() == {"claude-x": {"input_tokens": 4, "cached_input_tokens": 400, "cache_write_tokens": 20,
                                            "output_tokens": 39}}


def test_a_line_still_being_written_waits_for_the_next_look(tmp_path):
    req, _ = _req(tmp_path, "a.py")
    record = _record(tmp_path)
    line = json.dumps(_says("m1", _uses("t1", "Read", file_path=str(req.cwd / "api/a.py"))))
    record.write_text(line[:40])
    mirror = Mirror(tmp_path / "projects", "sess-1")
    mirror.poll(req)
    assert not mirror.seen
    with record.open("a") as fh:
        fh.write(line[40:] + "\n")
    mirror.poll(req)
    assert mirror.seen and not mirror.settled   # the call has no result yet
    _write(record, _returns("t1"))
    mirror.poll(req)
    assert mirror.settled and req.coverage.missed() == []


async def test_a_later_step_copies_only_its_own_turn(tmp_path, repos):
    req, lines = _req(tmp_path, "a.py b.py", resume="desktop:sess-1", stage="catch_up")
    record = _record(tmp_path)
    _write(record, _says("m1", _uses("t1", "Read", file_path=str(req.cwd / "api/a.py"))), _returns("t1"))

    class Writing(FakeMuster):
        async def call(self, request, **kw):
            if "agent_dispatch" in request:
                _write(record, _says("m2", _uses("t2", "Read", file_path=str(req.cwd / "api/b.py"))), _returns("t2"))
            return await super().call(request, **kw)

    cfg = make_config(tmp_path, repos, desktop={"enabled": True, "poll_s": 0.001, "directory": str(tmp_path / "ws"),
                                                "transcripts": str(tmp_path / "projects")})
    result = await DesktopAgentRunner(cfg, Writing([ANSWER]), clock=Clock()).run(req)
    assert result.ok and result.num_turns == 1
    assert req.coverage.missed() == ["a.py"] and req.coverage.watched == {"claude"}
    use, = result.uses
    assert (use["model"], use["output_tokens"], use["budget"]) == ("desktop/claude-x", 10, False)


async def test_a_session_without_a_record_still_answers_and_counts_as_not_watched(tmp_path, repos, monkeypatch):
    monkeypatch.setattr("review_agent.desktop_runner.SETTLE_S", (0.0,))
    req, lines = _req(tmp_path, "a.py")
    cfg = make_config(tmp_path, repos, desktop={"enabled": True, "poll_s": 0.001, "directory": str(tmp_path / "ws"),
                                                "transcripts": str(tmp_path / "none")})
    result = await DesktopAgentRunner(cfg, FakeMuster([ANSWER]), clock=Clock()).run(req)
    assert result.ok and req.coverage.unwatched == {"claude"} and not req.coverage.watched
    assert any("no record of desktop session" in text for _, _, text in lines)
