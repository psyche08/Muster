"""Which changed files the reviewers opened, and the lead's catch-up turn."""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

import pytest

from conftest import FakeRunner, Repo, finding, make_config, output, sh
from review_agent.coverage import Coverage
from review_agent.orchestrator import Orchestrator
from review_agent.panel import ReviewPanel
from review_agent.report import _coverage_lines
from review_agent.runner import AgentRequest
from review_agent.store import Store

CHANGED = [("M", "src/a.py"), ("A", "src/b.py"), ("M", "docs/使用 说明.md"), ("D", "gone.py"), ("M", "uv.lock")]


def cover(tmp_path: Path) -> Coverage:
    return Coverage(tmp_path / "api", CHANGED)


def test_deleted_and_generated_files_are_not_expected(tmp_path):
    c = cover(tmp_path)
    assert c.files == ["src/a.py", "src/b.py", "docs/使用 说明.md"] and c.excluded == ["uv.lock"]


@pytest.mark.parametrize(("command", "opened"), [
    ("sed -n 1,80p api/src/a.py", ["src/a.py"]),
    ("/bin/zsh -lc \"cd api && sed -n '1,80p' src/a.py && cat 'docs/使用 说明.md'\"", ["src/a.py", "docs/使用 说明.md"]),
    ("git -C api show HEAD:src/b.py | head -50", ["src/b.py"]),
    ("cat api/src/*.py", ["src/a.py", "src/b.py"]),
    ("bash -c 'cat api/src/a.py\ncat api/src/b.py'", ["src/a.py", "src/b.py"]),
    # Naming or searching a file does not open it.
    ("ls api/src/a.py", []),
    ("rg -n handler api/src/a.py", []),
    ("git -C api diff --stat main -- src/a.py", []),
    ("cat other/src/a.py", []),
])
def test_what_a_command_opens(tmp_path, command, opened):
    c = cover(tmp_path)
    c.ran(command, "", cwd=str(tmp_path))
    assert [f for f in c.files if f not in c.missed()] == opened


@pytest.mark.parametrize("quote", ["true", "false"])
def test_a_printed_diff_opens_its_files(tmp_path, quote):
    repo = Repo(tmp_path / "api")
    base = repo.commit({"src/a.py": "x\n"}, "base")
    head = repo.commit({"src/a.py": "y\n", "docs/使用 说明.md": "z\n", "src/__init__.py": ""}, "change")
    c = Coverage(repo.path, [*CHANGED, ("A", "src/__init__.py")])
    c.ran("git -C api diff", sh("git", "-c", f"core.quotePath={quote}", "diff", base, head, cwd=repo.path),
          cwd=str(tmp_path))
    assert c.missed() == ["src/b.py"]


def request(tmp_path: Path, c: Coverage, budget: float = 2.0) -> AgentRequest:
    return AgentRequest(prompt="Review", system_prompt="", cwd=tmp_path, tools=SimpleNamespace(coverage=c),
                        max_budget_usd=budget, primary_project="api")


def reads(*files: str, **out):
    """A scripted turn that opens files of the api checkout."""
    def turn(req):
        req.coverage.watch("claude")
        for f in files:
            req.coverage.opened(f"api/{f}", cwd=req.cwd)
        return out
    return turn


async def test_missed_files_get_one_more_turn(tmp_path):
    c = cover(tmp_path)
    lead = FakeRunner([
        reads("src/a.py", **output(findings=[finding("api", "One")])),
        reads("src/b.py", findings=[finding("api", "Two")], summary="All of it.", verdict="request_changes")])
    result = await ReviewPanel(lead).run(request(tmp_path, c))
    second = lead.requests[1]
    assert second.stage == "catch_up" and second.resume == "sess-1" and second.max_budget_usd == 1.75
    assert "src/b.py" in second.prompt and "src/a.py" not in second.prompt and "uv.lock" not in second.prompt
    got = result.result.structured
    assert [f["title"] for f in got["findings"]] == ["One", "Two"]
    assert got["summary"] == "All of it." and got["verdict"] == "request_changes"
    assert result.result.cost_usd == 0.5 and result.result.session_id == "sess-2" and len(result.result.uses) == 2
    # Opened after the reviews, such as to check a finding: not reviewed.
    c.opened("api/docs/使用 说明.md", cwd=tmp_path)
    assert c.missed() == ["docs/使用 说明.md"] and c.caught_up == ["src/b.py"]


async def test_no_second_turn_when_everything_was_opened_or_is_unknown(tmp_path):
    c = cover(tmp_path)
    lead = FakeRunner([reads(*c.files, **output())])
    await ReviewPanel(lead).run(request(tmp_path, c))
    assert len(lead.requests) == 1

    c = cover(tmp_path)
    lead = FakeRunner([lambda req: req.coverage.unwatch("claude") or output()])
    await ReviewPanel(lead).run(request(tmp_path, c))
    c.watch("claude")  # a later check through the SDK does not change that
    assert len(lead.requests) == 1 and not c.as_dict()["observed"] and c.as_dict()["missed"] == []


async def test_the_second_turn_needs_budget_and_may_fail(tmp_path):
    c = cover(tmp_path)
    lead = FakeRunner([reads("src/a.py", **output())])
    result = await ReviewPanel(lead).run(request(tmp_path, c, budget=0.4))
    assert len(lead.requests) == 1 and "Too little budget" in result.notes[0]

    c = cover(tmp_path)

    def broken(req):
        req.coverage.opened("api/src/b.py", cwd=req.cwd)
        raise RuntimeError("connection lost")

    result = await ReviewPanel(FakeRunner([reads("src/a.py", **output()), broken])).run(request(tmp_path, c))
    assert result.result.ok and "connection lost" in result.notes[0]
    assert c.missed() == ["src/b.py", "docs/使用 说明.md"] and c.caught_up == []


async def test_a_desktop_session_catches_up_whatever_the_budget(tmp_path):
    c = cover(tmp_path)
    lead = FakeRunner([reads("src/a.py", **output()), reads("src/b.py", **output())])
    original = lead.run

    async def run(req):
        result = await original(req)
        result.session_id = f"desktop:{result.session_id}"
        return result

    lead.run = run
    result = await ReviewPanel(lead).run(request(tmp_path, c, budget=0.0))
    assert [r.stage for r in lead.requests][:2] == ["review", "catch_up"] and result.notes == []


def test_report_lines():
    base = {"files": 3, "observed": True, "missed": [], "caught_up": ["b"], "excluded": ["uv.lock"], "unwatched": []}
    text = "\n".join(_coverage_lines(base))
    assert "All 3 files in scope were opened, 1 of them" in text and "binaries): 1" in text
    assert "1 of 3 files" in "\n".join(_coverage_lines({**base, "missed": ["x.py"]}))
    text = "\n".join(_coverage_lines({**base, "observed": False, "unwatched": ["claude"]}))
    assert "not recorded" in text and "were opened" not in text


async def test_a_missed_file_stays_in_scope_next_round(tmp_path, repos, clock):
    cfg = make_config(tmp_path, repos)
    store = Store(tmp_path / "s.db", clock=clock)
    skim = dict(findings=[], summary="S", verdict="comment")

    def look(*files, **out):
        def turn(req):
            req.coverage.watch("claude")
            for f in files:
                req.coverage.opened(f"api/{f}", cwd=req.cwd)
            return out
        return turn

    runner = FakeRunner([look("server.py", **output()), look(**skim)])
    orch = Orchestrator(cfg, store, runner)
    head = repos["api"].commit({"server.py": "x = 1\n", "notes.md": "hi\n"}, "c1", branch="feat")
    event, _ = orch.emit("pr.opened", {"project": "api", "pr": 1, "head_sha": head})
    first = await orch.process(event)
    assert first.status == "done", first.message
    report = (tmp_path / "state" / "reports" / "pr-api-1" / "round-1.md").read_text()
    assert "1 of 2 files in scope were not opened" in report and "`notes.md`" in report

    head = repos["api"].commit({"server.py": "x = 2\n"}, "c2", branch="feat")
    runner.script += [look("server.py", **output()), look("notes.md", **skim)]
    event, _ = orch.emit("pr.synchronize", {"project": "api", "pr": 1, "head_sha": head})
    assert (await orch.process(event)).status == "done"
    assert "notes.md" in runner.requests[3].prompt
    assert "All 2 files in scope were opened, 1 of them" in \
        (tmp_path / "state" / "reports" / "pr-api-1" / "round-2.md").read_text()
    store.close()
