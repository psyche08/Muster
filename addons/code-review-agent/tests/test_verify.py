"""Generate, then verify: severe findings are checked one at a time before they are published."""

from __future__ import annotations

import json

import pytest

from conftest import FakeRunner, finding, make_config, output
from review_agent.orchestrator import Orchestrator
from review_agent.prompts import VERIFY_SCHEMA
from review_agent.report import report_dir
from review_agent.store import Store
from review_agent.verify import parse_note


def verdict(v: str, evidence: str, reproduction: str = ""):
    return lambda req: {"verdict": v, "evidence": evidence, "reproduction": reproduction}


@pytest.fixture
def setup(tmp_path, repos):
    cfg = make_config(tmp_path, repos, verify={"enabled": True})
    runner = FakeRunner()
    store = Store(cfg.state_dir / "review-agent.db")
    orch = Orchestrator(cfg, store, runner)
    head = repos["api"].commit({"server.py": "def handler(req):\n    return {'id': req.id}\n# x\n"}, "c", branch="f")
    orch.emit("pr.opened", {"project": "api", "pr": 9, "head_sha": head, "title": "Orders"})
    yield cfg, store, orch, runner
    store.close()


async def test_findings_are_checked_and_refuted_ones_dropped(setup):
    cfg, store, orch, runner = setup
    worktree = {}

    def first_check(req):
        # Each check starts from a clean checkout: leave a file behind to see it go.
        worktree["path"] = req.cwd / "api"
        (worktree["path"] / "probe_test.py").write_text("assert False\n")
        return {"verdict": "refuted", "evidence": "The id is validated in parse().",
                "reproduction": "$ pytest probe_test.py\n1 passed"}

    def second_check(req):
        assert not (worktree["path"] / "probe_test.py").exists()
        return {"verdict": "confirmed", "evidence": "None reaches handler().",
                "reproduction": "$ python -c 'handler(None)'\nAttributeError"}

    runner.script += [
        lambda req: output(findings=[finding("api", "Null id", severity="major"),
                                     finding("api", "Race on cache", severity="blocker", file="cache.py"),
                                     finding("api", "Misleading comment", severity="minor", category="comments")]),
        first_check, second_check,
    ]
    out = (await orch.drain())[0]
    assert out.status == "done", out.message

    review, *checks = runner.requests
    allowance = cfg.budget.per_round_usd
    assert review.max_budget_usd == pytest.approx(allowance * (1 - cfg.verify.share))
    assert len(checks) == 2
    for req in checks:
        assert req.stage == "verify" and req.resume is None and req.output_schema is VERIFY_SCHEMA
        assert "You check one finding" in req.system_prompt and "<untrusted source=\"finding\">" in req.prompt
    # Most severe first; the budget left after the review is shared by the checks.
    assert "Race on cache" in checks[0].prompt and "Null id" in checks[1].prompt
    assert checks[0].max_budget_usd == pytest.approx((allowance - 0.25) / 2)

    rows = {r["title"]: r for r in store.findings("pr:api#9")}
    assert set(rows) == {"Null id", "Misleading comment"}
    assert parse_note(rows["Null id"]["verification"])["verdict"] == "confirmed"
    assert rows["Misleading comment"]["verification"] == ""
    assert out.cost_usd == pytest.approx(0.75)
    assert len(store.db.execute("SELECT * FROM spend").fetchall()) == 3

    md = (report_dir(cfg, "pr:api#9") / "round-1.md").read_text()
    assert "Reproduced: None reaches handler()." in md and "AttributeError" in md
    assert "Dropped after checking" in md and "Race on cache" in md and "refuted by a reproduction check" in md
    output_json = json.loads(store.rounds("pr:api#9")[0]["output"])
    assert output_json["_panel"]["verified"] == 2
    assert [d["refuted_by"] for d in output_json["_panel"]["dropped"]] == ["verification"]


async def test_known_findings_are_not_checked_again(setup):
    cfg, store, orch, runner = setup
    runner.script += [lambda req: output(findings=[finding("api", "Null id")]),
                      verdict("confirmed", "Reproduced.")]
    await orch.drain()
    fid = store.findings("pr:api#9")[0]["id"]
    orch.emit("review.run", {"project": "api", "pr": 9})
    runner.script += [lambda req: output(findings=[finding("api", "Null id", existing_id=fid),
                                                   finding("api", "Null id")])]
    out = (await orch.drain())[0]
    assert out.status == "done" and len(runner.requests) == 3   # two reviews, one check
    assert parse_note(store.get_finding(fid)["verification"])["verdict"] == "confirmed"


async def test_check_that_cannot_run_leaves_the_finding_unverified(setup, tmp_path, repos):
    cfg, store, orch, runner = setup

    def broken(req):
        raise RuntimeError("session failed")

    runner.script += [lambda req: output(findings=[finding("api", "Null id"), finding("api", "Leak", file="db.py")]),
                      broken, verdict("unverified", "Needs a database.")]
    out = (await orch.drain())[0]
    assert out.status == "done"
    notes = {r["title"]: parse_note(r["verification"]) for r in store.findings("pr:api#9")}
    assert notes["Null id"]["verdict"] == "unverified" and "session failed" in notes["Null id"]["evidence"]
    assert notes["Leak"] == {"verdict": "unverified", "evidence": "Needs a database.", "reproduction": ""}


async def test_no_checks_without_budget(tmp_path, repos):
    cfg = make_config(tmp_path, repos, verify={"enabled": True})
    runner = FakeRunner(cost=1.95)   # the review spends almost the whole round
    store = Store(cfg.state_dir / "review-agent.db")
    orch = Orchestrator(cfg, store, runner)
    head = repos["api"].commit({"server.py": "y = 2\n"}, "c", branch="g")
    orch.emit("pr.opened", {"project": "api", "pr": 2, "head_sha": head, "title": "T"})
    runner.script += [lambda req: output(findings=[finding("api", "Null id")])]
    out = (await orch.drain())[0]
    assert out.status == "done" and len(runner.requests) == 1
    note = parse_note(store.findings("pr:api#2")[0]["verification"])
    assert note["verdict"] == "unverified" and "budget" in note["evidence"]
    store.close()
