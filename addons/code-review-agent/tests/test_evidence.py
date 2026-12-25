"""Quoted code is looked up in the commits; refutations need a quote too."""

from __future__ import annotations

import json
from dataclasses import replace

import pytest

from conftest import FakeRunner, finding, make_config, output
from review_agent.evidence import Evidence, locate
from review_agent.orchestrator import Orchestrator
from review_agent.panel import ReviewPanel
from review_agent.store import Store
from test_panel import StageRunner, request

HEAD = "def handler(req):\n    user = req.user\n\n    return {'id': user.id}\n"
BASE = "def handler(req):\n    check(req)\n    return {'id': req.id}\n"


def cite(quote: str, line: int = 1, file: str = "server.py", base: bool = False) -> dict:
    return {"file": file, "line": line, "quote": quote, "base": base}


def lookup() -> Evidence:
    files = {("api", "server.py", False): HEAD, ("api", "server.py", True): BASE, ("web", "client.js", False): "go();\n"}
    return Evidence(lambda *key: files.get(key), ("api", "web"))


@pytest.mark.parametrize(("quote", "line", "found"), [
    ("user = req.user", 2, 2), ("return {'id':   user.id}", 1, 4), ("+    user = req.user", 2, 2),
    ("user = req.user\nreturn {'id': user.id}", 2, 2), ("user = req.usr", 2, None), ("", 2, None)])
def test_locate(quote, line, found):
    assert locate(HEAD, quote, line) == found


def test_the_nearest_of_several_places_counts():
    assert locate("a = 10\nb = 2\na = 10\n", "a = 10", 3) == 3


def test_check_keeps_what_is_there_and_says_what_is_not():
    good, problems = lookup().check("api", [
        cite("user = req.user", 9), cite("check(req)"), cite("}"), cite("anything", file="gone.py")])
    assert good == [cite("user = req.user", 2)]
    assert ["not in the file at the head" in problems[0], "too short" in problems[1], "no such file" in problems[2]] \
        == [True] * 3
    assert lookup().check("api", [cite("check(req)", 2, base=True)])[0]
    assert lookup().check("api", [cite("go();", file="web/client.js")])[0]
    assert lookup().check("api", None) == ([], ["no code was quoted"])


def test_the_finding_moves_to_the_line_its_quote_is_on():
    f = {**finding("api", "Null user", line=3), "evidence": [cite("user = req.user", 3)]}
    assert lookup().check_finding(f) == [] and f["line"] == 2


async def test_a_reviewer_is_asked_once_for_quotes_that_are_there(tmp_path):
    def again(req):
        assert "C2" in req.prompt and "C3" in req.prompt and "C4" in req.prompt and "C1" not in req.prompt
        return {"findings": [{"id": "C2", "evidence": [cite("user = req.user", 2)], "withdraw": False},
                             {"id": "C3", "evidence": [], "withdraw": True},
                             {"id": "C4", "evidence": [cite("still wrong")], "withdraw": False}]}

    lead = StageRunner("claude", {"review": lambda req: output(findings=[
        {**finding("api", "Good"), "evidence": [cite("return {'id': user.id}", 4)]},
        *({**finding("api", t), "evidence": [cite("made up")]} for t in ("Better", "Withdrawn", "Wrong")),
        finding("api", "Known", existing_id="F-1"), finding("web", "Elsewhere")]), "evidence": again})
    result = await ReviewPanel(lead, evidence=lookup()).run(replace(request(tmp_path), primary_project="api"))
    assert [r.stage for r in lead.requests] == ["review", "evidence"]
    assert lead.requests[1].resume == "claude-1" and result.result.session_id == "claude-2"
    found = {f["title"]: f for f in result.result.structured["findings"]}
    assert set(found) == {"Good", "Better", "Wrong", "Known", "Elsewhere"}
    assert [t for t, f in found.items() if f.get("evidence_problem")] == ["Wrong"]
    assert "Withdrawn" in result.notes[0]


async def test_a_refutation_without_a_quote_does_not_drop_a_finding(tmp_path):
    reviewed = [{**finding("api", t), "evidence": [cite("user = req.user", 2)]} for t in ("Kept", "Dropped")]

    def challenge(req):
        return {"verdicts": [
            {"id": "C1", "evidence": "No.", "citations": [cite("if user is None")], "verdict": "refuted"},
            {"id": "C2", "evidence": "No.", "citations": [cite("return {'id': user.id}", 4)], "verdict": "refuted"}]}

    lead = StageRunner("claude", {
        "review": lambda req: output(findings=reviewed),
        "synthesis": lambda req: output(findings=[{**finding("api", "Kept"), "merged_from": ["C1"]}])})
    codex = StageRunner("codex", {"review": lambda req: output(), "challenge": challenge})
    result = await ReviewPanel(lead, codex, evidence=lookup()).run(request(tmp_path))
    assert [d["title"] for d in result.dropped] == ["Dropped"] and result.unquoted_refutations == 1
    [kept] = result.result.structured["findings"]
    assert kept["evidence"] == [cite("user = req.user", 2)] and "evidence_problem" not in kept


async def test_a_round_lowers_what_it_cannot_find_unless_it_was_reproduced(tmp_path, repos):
    cfg = make_config(tmp_path, repos, review={"check_evidence": True}, verify={"enabled": True, "max_findings": 2})
    runner = FakeRunner()
    store = Store(cfg.state_dir / "review-agent.db")
    orch = Orchestrator(cfg, store, runner)
    head = repos["api"].commit({"server.py": HEAD}, "c", branch="f")
    orch.emit("pr.opened", {"project": "api", "pr": 9, "head_sha": head, "title": "Orders"})
    bad = [cite("made up")]
    runner.script += [
        lambda req: output(findings=[
            {**finding("api", "Reproduced", severity="blocker"), "evidence": bad},
            {**finding("api", "Not reproduced", severity="blocker"), "evidence": bad},
            {**finding("api", "Quoted", severity="minor"), "evidence": [cite("user = req.user", 2)]},
            {**finding("api", "Nit", severity="nit"), "evidence": bad}]),
        lambda req: {"findings": []},
        lambda req: {"verdict": "confirmed", "evidence": "Crashes.", "reproduction": "$ x"},
        lambda req: {"verdict": "unverified", "evidence": "Needs a database.", "reproduction": ""}]
    [out] = await orch.drain()
    assert out.status == "done", out.message
    rows = {r["title"]: r for r in store.findings("pr:api#9")}
    assert {t: r["severity"] for t, r in rows.items()} == {
        "Reproduced": "blocker", "Not reproduced": "major", "Quoted": "minor", "Nit": "nit"}
    assert json.loads(rows["Quoted"]["evidence"]) == {"citations": [cite("user = req.user", 2)]}
    assert json.loads(rows["Not reproduced"]["evidence"])["note"].startswith("Lowered from blocker.")
    [row] = store.rounds("pr:api#9")
    assert json.loads(row["output"])["_panel"]["lowered"] == 1
    report = next(cfg.state_dir.glob("reports/**/round-1.md")).read_text()
    assert "Code: `server.py:2`" in report and "Lowered from blocker." in report
    store.close()
