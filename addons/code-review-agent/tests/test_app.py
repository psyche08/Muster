"""The local app's HTTP API, against a real server on a free port."""

from __future__ import annotations

import http.client
import json

import pytest

from conftest import FakeRunner, finding, make_config, output
from review_agent.app import App
from review_agent.orchestrator import Orchestrator
from review_agent.store import Store


@pytest.fixture
def app(tmp_path, repos):
    cfg = make_config(tmp_path, repos)
    runner = FakeRunner()
    app = App(cfg, lambda c, s: Orchestrator(c, s, runner))
    app.start(0, worker=False)
    yield app, cfg, runner
    app.shutdown()


def call(app, method, path, body=None, *, token=True, host=None):
    conn = http.client.HTTPConnection(app.address)
    headers = {"Host": host or app.address, "Content-Type": "application/json"}
    if token:
        headers["X-Review-Token"] = app.token
    conn.request(method, path, body=json.dumps(body) if body is not None else None, headers=headers)
    res = conn.getresponse()
    data = res.read()
    conn.close()
    return res.status, (json.loads(data) if res.getheader("Content-Type") == "application/json" else data), res


async def drain(cfg, runner):
    store = Store(cfg.state_dir / "review-agent.db")
    try:
        return await Orchestrator(cfg, store, runner).drain()
    finally:
        store.close()


async def test_session_api(app, repos):
    app, cfg, runner = app
    head = repos["api"].commit({"server.py": "x = 1\n"}, "c", branch="feat")
    store = Store(cfg.state_dir / "review-agent.db")
    Orchestrator(cfg, store, runner).emit("pr.opened", {"project": "api", "pr": 7, "head_sha": head,
                                                        "title": "Rename id"})
    store.close()
    runner.script.append(lambda req: output(findings=[finding("api", "Null id")]))
    await drain(cfg, runner)

    status, page, res = call(app, "GET", "/", token=False)
    assert status == 200 and b"<html" in page.lower()
    assert "default-src 'none'" in res.getheader("Content-Security-Policy")

    status, repo, _ = call(app, "GET", "/api/knowledge")
    assert status == 200 and repo is None              # no knowledge repository configured

    status, overview, _ = call(app, "GET", "/api/overview")
    assert status == 200 and overview["engines"] == ["claude"]
    assert [(r["key"], r["title"], r["open"], r["verdict"]) for r in overview["reviews"]] == [
        ("pr:api#7", "Rename id", 1, "comment")]

    status, review, _ = call(app, "GET", "/api/review?key=pr:api%237")
    assert status == 200 and review["pr"]["title"] == "Rename id" and review["live_log"] == "round-1"
    assert [f["title"] for f in review["findings"]] == ["Null id"] and review["rounds"][0]["status"] == "completed"
    status, activity, _ = call(app, "GET", "/api/activity?key=pr:api%237&log=round-1")
    assert status == 200 and any("round 1 started" in e["text"] for e in activity["entries"])
    assert activity["offset"] > 0

    # Typing in the page queues a message in the PR's session; the worker answers it.
    status, queued, _ = call(app, "POST", "/api/message", {"key": "pr:api#7", "body": "Is the null id real?"})
    assert status == 200 and queued["event_id"]
    runner.script.append(lambda req: {"reply": "Yes: req.id is optional."})
    [answered] = await drain(cfg, runner)
    assert answered.status == "done"
    _, review, _ = call(app, "GET", "/api/review?key=pr:api%237")
    assert [m["role"] for m in review["messages"]] == ["operator", "agent"]

    fid = review["findings"][0]["id"]
    status, _, _ = call(app, "POST", "/api/feedback", {"finding": fid, "verdict": "false_positive",
                                                        "note": "id is always set"})
    assert status == 200
    await drain(cfg, runner)
    _, review, _ = call(app, "GET", "/api/review?key=pr:api%237")
    assert review["findings"][0]["status"] == "false_positive" and not review["problems"]

    # A message that cannot be answered shows up in the session with the reason.
    call(app, "POST", "/api/message", {"key": "pr:api#7", "body": "And the retry path?"})
    runner.script.append(lambda req: (_ for _ in ()).throw(RuntimeError("no credentials")))
    await drain(cfg, runner)
    _, review, _ = call(app, "GET", "/api/review?key=pr:api%237")
    [problem] = review["problems"]
    assert problem["type"] == "session.message" and problem["status"] == "failed"
    assert "no credentials" in problem["text"]


def test_requests_need_the_token_and_this_host(app):
    app, _, _ = app
    assert call(app, "GET", "/api/overview", token=False)[0] == 401
    assert call(app, "GET", "/api/overview", host="evil.example:8765")[0] == 403
    assert call(app, "GET", "/", token=False, host="evil.example")[0] == 403
    assert call(app, "POST", "/api/message", {"key": "pr:api#7", "body": "x"}, token=False)[0] == 401


def test_bad_requests_are_refused(app):
    app, _, _ = app
    assert call(app, "GET", "/api/activity?key=pr:api%237&log=../../etc")[0] == 404
    assert call(app, "GET", "/api/review?key=pr:api%2399")[0] == 404
    assert call(app, "POST", "/api/message", {"key": "pr:mobile#1", "body": "x"})[0] == 400
    assert call(app, "POST", "/api/feedback", {"finding": "F-1", "verdict": "maybe"})[0] == 400
    assert call(app, "POST", "/api/nothing", {})[0] == 404
    assert call(app, "POST", "/api/message", [1, 2])[0] == 400
    assert call(app, "POST", "/api/memory", {"status": "active"})[0] == 400  # no id
    assert call(app, "POST", "/api/memory", {"id": [1], "status": "active"})[0] == 400


def test_a_pr_can_be_opened_from_the_app(app):
    app, cfg, _ = app
    _, overview, _ = call(app, "GET", "/api/overview")
    assert overview["projects"] == ["api", "web"]
    status, queued, _ = call(app, "POST", "/api/open-pr", {"project": "api", "pr": 9, "title": "Retry"})
    assert status == 200 and queued["event_id"]
    assert call(app, "POST", "/api/open-pr", {"project": "api", "pr": "9"})[0] == 400
    assert call(app, "POST", "/api/open-pr", {"project": "mobile", "pr": 1})[0] == 400
    assert call(app, "POST", "/api/open-pr", {"project": "api", "pr": 1, "requirement": "../x"})[0] == 400
    store = Store(cfg.state_dir / "review-agent.db")
    try:
        [event] = store.list_events("queued", 10)
        assert event["type"] == "pr.opened" and json.loads(event["payload"]) == {
            "project": "api", "pr": 9, "title": "Retry"}
    finally:
        store.close()
