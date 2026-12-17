"""The PR session: related projects as context, operator messages, and the
knowledge kept between reviews."""

from __future__ import annotations

import pytest

from conftest import FakeRunner, finding, make_config, output
from review_agent.memory import MemoryStore
from review_agent.orchestrator import Orchestrator
from review_agent.prompts import ANSWER_SCHEMA
from review_agent.store import Store

API = {"repo": None, "fetch_pr_refs": False, "steps": {"build": "python3 -m py_compile server.py"}}


def setup_with(tmp_path, repos, clock, **overrides):
    cfg = make_config(tmp_path, repos, **overrides)
    store = Store(cfg.state_dir / "review-agent.db", clock=clock)
    runner = FakeRunner()
    return cfg, store, runner, Orchestrator(cfg, store, runner)


async def emit(orch, type_, payload):
    event_id, _ = orch.emit(type_, payload)
    return await orch.process(event_id)


async def test_related_project_is_checked_out_at_its_default_branch(tmp_path, repos, clock):
    cfg, store, runner, orch = setup_with(tmp_path, repos, clock, projects={
        "api": {**API, "repo": str(repos["api"].path), "related": ["web"]}})
    repos["web"].commit({"client.js": "export const getId = (r) => r.user_id;\n"}, "web main moves")
    head = repos["api"].commit({"server.py": "x = 1\n"}, "c", branch="feat")

    async def review(req):
        assert "### web (worktree ./web) - related project at its default branch" in req.prompt
        assert "r.user_id" in (req.cwd / "web" / "client.js").read_text()
        no_pr = await req.tools.get_diff({"project": "web"})
        assert "no PR changes" in no_pr["content"][0]["text"]
        return output(findings=[finding("web", "Client reads a field the API dropped", file="client.js")])

    runner.script.append(review)
    out = await emit(orch, "pr.opened", {"project": "api", "pr": 1, "head_sha": head})
    assert out.status == "done", out.message
    assert out.details["reconcile"]["other_projects"] == 1 and not store.findings("pr:api#1")
    md = (cfg.state_dir / "reports" / "pr-api-1" / "round-1.md").read_text()
    assert "context: web (default branch)" in md


def test_related_must_name_another_known_project(tmp_path, repos):
    from review_agent.config import ConfigError

    for related in (["mobile"], ["api"]):
        with pytest.raises(ConfigError):
            make_config(tmp_path, repos, projects={"api": {**API, "repo": str(repos["api"].path),
                                                           "related": related}})


async def test_operator_messages_stay_in_the_pr_session(tmp_path, repos, clock):
    cfg, store, runner, orch = setup_with(tmp_path, repos, clock)
    key = "pr:api#7"
    head = repos["api"].commit({"server.py": "x = 1\n"}, "c", branch="feat")

    early = await emit(orch, "session.message", {"project": "api", "pr": 7, "body": "Focus on error handling",
                                                 "author": "lead"})
    assert early.status == "done" and "first review round" in early.message and not runner.requests

    def round1(req):
        assert "From the operator" in req.prompt and "lead: Focus on error handling" in req.prompt
        return output(findings=[finding("api", "Errors are swallowed")])

    runner.script.append(round1)
    await emit(orch, "pr.opened", {"project": "api", "pr": 7, "head_sha": head})

    def answer(req):
        assert req.stage == "answer" and req.output_schema is ANSWER_SCHEMA and req.resume == "sess-1"
        assert "Why is this a major?" in req.prompt and "Errors are swallowed" in req.prompt
        return {"reply": "Callers cannot tell a failed save from a successful one."}

    runner.script.append(answer)
    asked = await emit(orch, "session.message", {"project": "api", "pr": 7, "body": "Why is this a major?"})
    assert asked.status == "done" and asked.message.startswith("Callers cannot tell")
    assert store.get_review(key)["session_id"] == "sess-2"

    def round2(req):
        assert req.resume == "sess-2" and "operator message" in req.prompt
        assert "Check the retry path too" in req.prompt and "Focus on error handling" not in req.prompt
        return output()

    runner.script.append(round2)
    again = await emit(orch, "session.message", {"project": "api", "pr": 7, "body": "Check the retry path too",
                                                 "mode": "review"})
    assert again.status == "done" and again.round == 2
    assert [(m["role"], m["body"].split()[0]) for m in store.messages(key)] == [
        ("operator", "Focus"), ("operator", "Why"), ("agent", "Callers"), ("operator", "Check")]
    # The PR's own description is not replaced by a message or a comment.
    await emit(orch, "pr.comment", {"project": "api", "pr": 7, "author": "dev-b", "body": "LGTM"})
    assert store.get_pr("api", 7)["body"] in ("", None)


async def test_knowledge_carries_over_to_later_prs(tmp_path, repos, clock):
    kb = tmp_path / "kb"
    cfg, store, runner, orch = setup_with(tmp_path, repos, clock, knowledge={"export_dir": str(kb)},
                                          memory={"agent_writes": "auto"})
    design = {"applies": True, "approach": "Rename the field in place", "verdict": "sound",
              "alternatives": [{"option": "Keep both names for a release", "tradeoff": "more code, safer"}],
              "rationale": "The only client moves in the same requirement."}
    head = repos["api"].commit({"server.py": "def handler(req):\n    return {'user_id': req.id}\n"}, "rename",
                               branch="feat")
    runner.script.append(lambda req: output(summary="Renames id to user_id.", design=design))
    await emit(orch, "pr.opened", {"project": "api", "pr": 1, "head_sha": head, "title": "Rename id"})
    await emit(orch, "requirement.link", {"requirement": "REQ-7", "title": "User ids",
                                          "prs": [{"project": "api", "pr": 1}]})

    closed = await emit(orch, "pr.closed", {"project": "api", "pr": 1, "merged": True})
    decisions = [m for m in MemoryStore(store).list(project="api") if m.kind == "decision"]
    assert len(decisions) == 1 and closed.details["memories"] == [decisions[0].id]
    assert "Rename the field in place" in decisions[0].content and decisions[0].requirement == "REQ-7"
    pr_md = (kb / "prs" / "api-1.md").read_text()
    assert "Renames id to user_id." in pr_md and "Keep both names for a release" in pr_md
    assert "State: merged" in pr_md
    assert "Rename the field in place" in (kb / "requirements" / "REQ-7.md").read_text()
    assert "api#1" in (kb / "projects" / "api.md").read_text()

    head2 = repos["api"].commit({"server.py": "def handler(req):\n    return {'user_id': req.uid}\n"}, "again",
                                branch="feat2")

    def later(req):
        assert "Earlier PRs that changed the same files" in req.prompt
        assert 'api#1 "Rename id" (merged' in req.prompt and "design (sound): Rename the field in place" \
            in req.prompt
        return output()

    runner.script.append(later)
    out = await emit(orch, "pr.opened", {"project": "api", "pr": 2, "head_sha": head2, "head_ref": "feat2"})
    assert out.status == "done", out.message
