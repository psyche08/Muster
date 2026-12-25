"""What became of the findings, and the rates made of it."""

from __future__ import annotations

import json
import sqlite3

import pytest

from conftest import FakeRunner, finding, make_config, output
from review_agent import stats
from review_agent.orchestrator import Orchestrator
from review_agent.store import Store


@pytest.fixture
def setup(tmp_path, repos):
    cfg = make_config(tmp_path, repos)
    store = Store(cfg.state_dir / "review-agent.db")
    runner = FakeRunner()
    yield cfg, store, Orchestrator(cfg, store, runner), runner, repos["api"]
    store.close()


async def step(orch, type_, payload):
    event_id, _ = orch.emit(type_, payload)
    out = await orch.process(event_id)
    assert out.status == "done", out.message


def outcomes(store, key="pr:api#7"):
    return {r["title"]: r["outcome"] for r in store.findings(key)}


async def two_rounds(orch, runner, store, repo):
    titles = ("Null id", "Slow loop", "Gone code", "Bad name", "Left open")
    runner.script.append(lambda req: output(findings=[finding("api", t, file=f"{i}.py") for i, t in enumerate(titles)]))
    await step(orch, "pr.opened", {"project": "api", "pr": 7, "head_sha": repo.commit({"a.py": "1\n"}, "a", branch="f"),
                                   "title": "Orders"})
    ids = {r["title"]: r["id"] for r in store.findings("pr:api#7")}
    await step(orch, "review.feedback", {"finding": ids["Bad name"], "verdict": "false_positive"})
    await step(orch, "review.feedback", {"finding": ids["Slow loop"], "verdict": "wont_fix"})
    runner.script.append(lambda req: output(previous_findings=[
        {"id": ids["Null id"], "status": "resolved", "note": "Fixed."},
        {"id": ids["Gone code"], "status": "obsolete", "note": "Removed."}]))
    head = repo.commit({"a.py": "2\n"}, "b", branch="f")
    await step(orch, "pr.synchronize", {"project": "api", "pr": 7, "head_sha": head})
    return head


async def test_every_finding_ends_with_an_outcome(setup):
    _, store, orch, runner, repo = setup
    await two_rounds(orch, runner, store, repo)
    before = {"Null id": "fixed", "Gone code": "obsolete", "Bad name": "false_positive", "Slow loop": "wont_fix"}
    assert outcomes(store) == {**before, "Left open": ""}
    assert stats.collect(store)["merged"]["findings"] == 0   # nothing merged yet: no rate
    await step(orch, "pr.closed", {"project": "api", "pr": 7, "merged": False})
    assert outcomes(store)["Left open"] == "not_merged"
    await step(orch, "pr.closed", {"project": "api", "pr": 7, "merged": True})
    assert outcomes(store) == {**before, "Left open": "unaddressed"}
    s = stats.collect(store)
    assert s["merged"]["judged"] == 4 and s["merged"]["fix_rate"] == s["merged"]["false_positive_rate"] == 0.25
    assert s["groups"]["found_by"]["claude"]["findings"] == 5 and set(s["groups"]["first_seen"]) == {"round 1"}
    assert s["rounds"] == 2 and s["cost_per_fixed_usd"] == 0.5
    assert "25% fixed of 4 (few)" in stats.render(s)
    assert stats.collect(store, project="web")["merged"]["fix_rate"] is None
    # Only what was seen to be fixed becomes a lesson.
    lessons = [r["content"] for r in store.db.execute("SELECT content FROM memories").fetchall()]
    assert [t for t in lessons if t.startswith("Recurring")] == [
        "Recurring correctness pitfall: Null id (fixed during review of pr:api#7)."]


async def test_commits_after_the_last_review_leave_it_unclear(setup):
    _, store, orch, runner, repo = setup
    await two_rounds(orch, runner, store, repo)
    await step(orch, "pr.closed", {"project": "api", "pr": 7, "merged": True, "head_sha": "e" * 40})
    assert outcomes(store)["Left open"] == "unclear"


async def test_reopening_the_pr_opens_the_question_again(setup):
    _, store, orch, runner, repo = setup
    await two_rounds(orch, runner, store, repo)
    await step(orch, "pr.closed", {"project": "api", "pr": 7, "merged": False})
    runner.script.append(lambda req: output())
    await step(orch, "pr.reopened", {"project": "api", "pr": 7, "head_sha": repo.commit({"a.py": "3\n"}, "c", branch="f")})
    assert outcomes(store)["Left open"] == ""


async def test_old_records_get_their_outcome_once(setup):
    cfg, store, orch, runner, repo = setup
    await two_rounds(orch, runner, store, repo)
    ids = {r["title"]: r["id"] for r in store.findings("pr:api#7")}
    store.update_finding(ids["Gone code"], resolution_note="MCode thread resolved: fine now")
    store.upsert_pr("api", 7, state="merged")
    store.close()
    db = sqlite3.connect(cfg.state_dir / "review-agent.db")
    for column in ("outcome", "outcome_by", "evidence"):
        db.execute(f"ALTER TABLE findings DROP COLUMN {column}")
    db.execute("DELETE FROM meta WHERE key='outcomes_version'")
    db.commit()
    db.close()
    again = Store(cfg.state_dir / "review-agent.db")
    assert outcomes(again) == {"Null id": "fixed", "Gone code": "unclear", "Bad name": "false_positive",
                               "Slow loop": "wont_fix", "Left open": "unaddressed"}
    assert {r["outcome_by"] for r in again.findings("pr:api#7")} == {"history"}
    json.dumps(stats.collect(again))
    again.close()
