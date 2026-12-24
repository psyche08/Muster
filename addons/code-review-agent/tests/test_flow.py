"""End-to-end review flows with a scripted agent: real git, real SQLite,
the local sandbox backend, and no model calls."""

from __future__ import annotations

import json
from datetime import datetime, timezone

import pytest

from conftest import FakeRunner, finding, make_config, output
from review_agent.memory import MemoryStore
from review_agent.orchestrator import Orchestrator
from review_agent.store import Store


@pytest.fixture
def setup(tmp_path, repos, clock):
    cfg = make_config(tmp_path, repos)
    store = Store(cfg.state_dir / "review-agent.db", clock=clock)
    runner = FakeRunner()
    orch = Orchestrator(cfg, store, runner)
    yield cfg, store, runner, orch
    store.close()


async def emit(orch, type_, payload, **kw):
    event_id, _ = orch.emit(type_, payload, **kw)
    return await orch.process(event_id)


async def test_multi_round_pr_review(setup, repos):
    cfg, store, runner, orch = setup
    api = repos["api"]
    head1 = api.commit({"server.py": "def handler(req):\n    return {'id': req.ident}\n"}, "rename", branch="feat")

    runner.script.append(lambda req: output(
        verdict="request_changes",
        findings=[finding("api", "Attribute ident does not exist"), finding("api", "No tests for handler",
                                                                             category="tests", line=None)]))
    first = await emit(orch, "pr.opened", {"project": "api", "pr": 7, "head_sha": head1, "base_ref": "main",
                                           "title": "Rename id", "author": "dev-a"})
    assert first.status == "done", first.message
    assert first.round == 1 and first.verdict == "request_changes"
    req1 = runner.requests[0]
    assert req1.resume is None
    assert (req1.subject, req1.language) == ("api PR 7", "English")
    assert "first review of this PR" in req1.prompt
    assert (req1.cwd / "api" / "server.py").read_text().endswith("req.ident}\n")
    assert len(store.findings("pr:api#7", ("open",))) == 2
    report = json.loads(store.rounds("pr:api#7")[0]["output"])
    assert report["verdict"] == "request_changes"

    # Same head again: nothing new to review, no model call.
    again = await emit(orch, "pr.synchronize", {"project": "api", "pr": 7, "head_sha": head1})
    assert again.status == "skipped" and "no new commits" in again.message
    assert len(runner.requests) == 1

    open_ids = {f["title"]: f["id"] for f in store.findings("pr:api#7", ("open",))}
    head2 = api.commit({"server.py": "def handler(req):\n    return {'id': req.id}\n",
                        "test_server.py": "def test_ok(): pass\n"}, "fix", branch="feat")

    def round2(req):
        assert "incremental since" in req.prompt and "test_server.py" in req.prompt
        assert open_ids["Attribute ident does not exist"] in req.prompt
        return output(
            verdict="comment",
            previous_findings=[
                {"id": open_ids["Attribute ident does not exist"], "status": "resolved", "note": "Fixed."},
                {"id": open_ids["No tests for handler"], "status": "still_open", "note": "Test is empty."},
            ],
            findings=[finding("api", "Test asserts nothing", file="test_server.py", line=1, severity="minor",
                              category="tests")])

    runner.script.append(round2)
    second = await emit(orch, "pr.synchronize", {"project": "api", "pr": 7, "head_sha": head2})
    assert second.status == "done", second.message
    assert runner.requests[1].resume == "sess-1"  # session continues across rounds
    rows = {f["title"]: f for f in store.findings("pr:api#7")}
    assert rows["Attribute ident does not exist"]["status"] == "resolved"
    assert rows["No tests for handler"]["status"] == "open"
    assert rows["Test asserts nothing"]["first_round"] == 2
    md = (cfg.state_dir / "reports" / "pr-api-7" / "round-2.md").read_text()
    assert "Resolved this round" in md and "Test asserts nothing" in md


async def test_feedback_suppresses_repeat_and_learns(setup, repos):
    cfg, store, runner, orch = setup
    head1 = repos["api"].commit({"server.py": "x = 1\n"}, "c1", branch="feat")
    runner.script.append(lambda req: output(findings=[finding("api", "Global state is not thread safe")]))
    await emit(orch, "pr.opened", {"project": "api", "pr": 3, "head_sha": head1})
    fid = store.findings("pr:api#3")[0]["id"]

    fb = await emit(orch, "review.feedback", {"finding": fid, "verdict": "false_positive",
                                              "note": "Module is only imported in one thread", "author": "lead"})
    assert fb.status == "done" and "remembered" in fb.message
    mem = MemoryStore(store).list(project="api")
    assert mem and mem[0].kind == "false_positive" and mem[0].source == "feedback"

    head2 = repos["api"].commit({"server.py": "x = 2\n"}, "c2", branch="feat")

    def round2(req):
        assert "dismissed by a person" in req.prompt and fid in req.prompt
        assert "Module is only imported in one thread" in req.prompt  # memory injected
        return output(findings=[finding("api", "Global state is NOT thread-safe")])

    runner.script.append(round2)
    out = await emit(orch, "pr.synchronize", {"project": "api", "pr": 3, "head_sha": head2})
    assert out.details["reconcile"]["suppressed"]
    assert len(store.findings("pr:api#3", ("open",))) == 0


async def test_requirement_links_prs_but_each_keeps_its_session(setup, repos):
    cfg, store, runner, orch = setup
    api_head = repos["api"].commit({"server.py": "def handler(req):\n    return {'user_id': req.id}\n"},
                                   "rename field", branch="feat")
    web_head = repos["web"].commit({"client.js": "export const getId = (r) => r.user_id;\n"}, "follow api",
                                   branch="feat")

    runner.script.append(lambda req: output(findings=[finding("api", "Field rename breaks clients")]))
    await emit(orch, "pr.opened", {"project": "api", "pr": 11, "head_sha": api_head, "title": "Rename id"})
    api_finding = store.findings("pr:api#11", ("open",))[0]

    # A plain comment is stored for the PR's next round, without a model call.
    plain = await emit(orch, "pr.comment", {"project": "api", "pr": 11, "author": "dev-a",
                                            "body": "The web PR follows in example-org/web#5"})
    assert plain.status == "done" and len(runner.requests) == 1

    link = await emit(orch, "requirement.link", {
        "requirement": "REQ-42", "title": "Rename id to user_id", "description": "API and web move together.",
        "prs": [{"project": "api", "pr": 11}, {"project": "web", "pr": 5, "head_sha": web_head}]})
    assert link.status == "done" and "api#11" in link.message and "web#5" in link.message

    async def web_round(req):
        assert req.prompt.startswith("# Review pr:web#5, round 1") and req.resume is None
        assert "Requirement REQ-42" in req.prompt and "review was requested in a comment" in req.prompt
        assert "### api (worktree ./api) - linked PR of the same requirement #11" in req.prompt
        assert "Latest review of the other PRs of this requirement" in req.prompt and 'api#11 "Rename id"' \
            in req.prompt
        assert "The web PR follows" not in req.prompt  # api#11's comments stay in api#11's session
        diff = await req.tools.get_diff({"project": "api"})
        assert "user_id" in diff["content"][0]["text"]
        run = await req.tools.sandbox_run({"project": "api", "step": "build"})
        assert "PASSED" in run["content"][0]["text"]
        assert (await req.tools.get_diff({"project": "mobile"})).get("is_error")
        return output(
            verdict="approve",
            findings=[finding("api", "Old field name still in docstring"),
                      finding("web", "getId has no test", file="client.js", line=1, severity="minor",
                              category="tests")],
            cross_project=[{"from_project": "api", "to_project": "web", "contract": "GET /item id field",
                            "risk": "low", "detail": "Both sides use user_id."}],
            checks=[{"target": "api", "command": "build", "status": "passed", "summary": "ok"}])

    runner.script.append(web_round)
    out = await emit(orch, "pr.comment", {"project": "web", "pr": 5, "author": "dev-b",
                                          "body": "/review please check both"})
    assert out.status == "done", out.message
    assert out.review_key == "pr:web#5" and out.verdict == "approve"
    assert out.details["reconcile"]["other_projects"] == 1  # the api finding is api#11's to raise
    assert [f["title"] for f in store.findings("pr:web#5")] == ["getId has no test"]
    assert [f["id"] for f in store.findings("pr:api#11", ("open",))] == [api_finding["id"]]
    md = (cfg.state_dir / "reports" / "pr-web-5" / "round-1.md").read_text()
    assert "Reviewed: web#5" in md and "context: api#11" in md
    assert "Cross-project contracts" in md and "sandbox api:build: passed" in md

    # Reviewing the requirement runs a round in each PR's own session.
    def next_round(req):
        if req.prompt.startswith("# Review pr:api#11, round 2"):
            assert req.resume == "sess-1" and "The web PR follows" in req.prompt
            assert 'web#5 "' in req.prompt  # web#5's review is now requirement knowledge
            return output(verdict="approve", previous_findings=[
                {"id": api_finding["id"], "status": "resolved", "note": "web#5 updates the client"}])
        assert req.prompt.startswith("# Review pr:web#5, round 2") and req.resume == "sess-2"
        return output(verdict="approve")

    runner.script += [next_round, next_round]
    both = await emit(orch, "requirement.review", {"requirement": "REQ-42"})
    assert both.status == "done" and "pr:api#11: done" in both.message and "pr:web#5: done" in both.message
    assert not store.findings("pr:api#11", ("open",))

    # Closing one PR closes only its own review.
    closed = await emit(orch, "pr.closed", {"project": "web", "pr": 5, "merged": True})
    assert "review pr:web#5 closed" in closed.message
    assert store.get_review("pr:web#5")["status"] == "closed"
    assert store.get_review("pr:api#11")["status"] == "open"


async def test_budget_exhaustion_defers_until_next_cycle(setup, repos, clock):
    cfg, store, runner, orch = setup
    orch.ledger.record(review_key=None, round_no=None, auth_mode="api_key", cost_usd=9.8)
    head = repos["api"].commit({"server.py": "y = 1\n"}, "c", branch="feat")
    out = await emit(orch, "pr.opened", {"project": "api", "pr": 9, "head_sha": head})
    assert out.status == "deferred" and out.not_before == "2027-01-01T00:00:00Z"
    assert not runner.requests
    assert await orch.process() is None  # not runnable yet

    clock.now = datetime(2027, 1, 1, 0, 5, tzinfo=timezone.utc)
    runner.script.append(lambda req: output(verdict="approve"))
    later = await orch.process()
    assert later is not None and later.status == "done"


async def test_superseded_event_is_skipped(setup, repos):
    cfg, store, runner, orch = setup
    h1 = repos["api"].commit({"server.py": "a = 1\n"}, "c1", branch="feat")
    h2 = repos["api"].commit({"server.py": "a = 2\n"}, "c2", branch="feat")
    first, _ = orch.emit("pr.opened", {"project": "api", "pr": 2, "head_sha": h1})
    orch.emit("pr.synchronize", {"project": "api", "pr": 2, "head_sha": h2})
    runner.script.append(lambda req: output())
    outcomes = await orch.drain()
    assert [o.status for o in outcomes] == ["skipped", "done"]
    assert "superseded" in outcomes[0].message
    assert json.loads(store.rounds("pr:api#2")[0]["heads"]) == {"api#2": h2}


async def test_failed_agent_round_records_spend(setup, repos):
    cfg, store, runner, orch = setup
    from review_agent.runner import AgentResult

    class Broken:
        requests = []

        async def run(self, req):
            return AgentResult(ok=False, subtype="error_max_budget_usd", structured=None, text="", session_id="s",
                               cost_usd=2.1, errors=["Claude's review step reached its cap of $1.20 and stopped "
                                                     "after $2.10"])

    orch.runner = Broken()
    head = repos["api"].commit({"server.py": "b = 1\n"}, "c", branch="feat")
    out = await emit(orch, "pr.opened", {"project": "api", "pr": 4, "head_sha": head})
    # The step's cap is told apart from the round's budget, and how it is split.
    assert out.status == "failed" and "review step reached its cap of $1.20" in out.message
    assert "This round had $2.00 (budget.per_round_usd $2.00)" in out.message
    assert "review 60% / challenge 15% / synthesis 25%" in out.message and "error_max_budget_usd" not in out.message
    assert orch.ledger.status().spent_usd == pytest.approx(2.1)
    assert store.rounds("pr:api#4")[0]["status"] == "failed"


def test_invalid_events_are_rejected(setup):
    cfg, store, runner, orch = setup
    from review_agent.orchestrator import EventError

    with pytest.raises(EventError):
        orch.emit("pr.opened", {"project": "mobile", "pr": 1})
    with pytest.raises(EventError):
        orch.emit("pr.opened", {"project": "api", "pr": "1"})
    with pytest.raises(EventError):
        orch.emit("review.feedback", {"finding": "F-1", "verdict": "maybe"})
    with pytest.raises(EventError):
        orch.emit("unknown.type", {})
    with pytest.raises(EventError):  # the knowledge repository names a file after it
        orch.emit("pr.opened", {"project": "api", "pr": 1, "requirement": "../x"})
    a, created = orch.emit("requirement.review", {"requirement": "REQ-1"}, delivery_id="d-1")
    b, created_again = orch.emit("requirement.review", {"requirement": "REQ-1"}, delivery_id="d-1")
    assert a == b and created and not created_again


async def test_budget_exhaustion_runs_on_the_desktop_when_enabled(tmp_path, repos, clock):
    cfg = make_config(tmp_path, repos, desktop={"enabled": True})
    store = Store(cfg.state_dir / "review-agent.db", clock=clock)
    sdk, desktop = FakeRunner(), FakeRunner()
    orch = Orchestrator(cfg, store, sdk, desktop_runner=desktop)
    try:
        orch.ledger.record(review_key=None, round_no=None, auth_mode="api_key", cost_usd=9.8)
        head = repos["api"].commit({"server.py": "y = 1\n"}, "c", branch="feat")
        desktop.script.append(lambda req: output(verdict="approve"))
        out = await emit(orch, "pr.opened", {"project": "api", "pr": 9, "head_sha": head})
        assert out.status == "done" and out.verdict == "approve"
        assert not sdk.requests and len(desktop.requests) == 1
        assert desktop.requests[0].resume is None
    finally:
        store.close()
