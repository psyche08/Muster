"""The knowledge base as a git repository: imported as trusted memory, changed through proposals."""

from __future__ import annotations

import pytest

from conftest import FakeRunner, Repo, finding, make_config, output, sh
from review_agent.knowledge_repo import KnowledgeRepo, add_items, parse
from review_agent.memory import MemoryStore
from review_agent.orchestrator import Orchestrator
from review_agent.store import Store

GLOBAL = """# Global review knowledge

Rules every review follows.

## Conventions
- Errors are returned as problem+json.
- Public functions have a docstring
  that says what they return.

## Something else
- Not a memory.
"""
API = """# api

## Known false positives
- The retry loop in client.py is bounded by the caller.
"""
REQ = """# REQ-1

## Contracts
- [web] The client sends order ids as strings.
"""


class Gh:
    """Stands in for `gh api`: records calls and answers with the PR's state."""

    def __init__(self) -> None:
        self.calls: list[tuple[list[str], dict | None]] = []
        self.state = "open"

    def __call__(self, args, payload):
        self.calls.append((args, payload))
        if payload is not None:
            return {"number": 12, "html_url": "https://github.example/org/knowledge/pull/12"}
        return {"state": self.state}


@pytest.fixture
def upstream(tmp_path):
    repo = Repo(tmp_path / "upstream" / "knowledge")
    repo.commit({"memory/_global.md": GLOBAL, "memory/api.md": API, "memory/requirements/REQ-1.md": REQ,
                 "memory/other-team.md": "## Conventions\n- Not ours.\n"}, "knowledge")
    return repo


def knowledge_setup(tmp_path, repos, upstream, **knowledge):
    cfg = make_config(tmp_path, repos, knowledge={"repo": str(upstream.path), **knowledge})
    store = Store(cfg.state_dir / "review-agent.db")
    memory = MemoryStore(store)
    gh = Gh()
    return cfg, store, memory, KnowledgeRepo(cfg, store, memory, gh=gh), gh


def show(upstream: Repo, ref: str, path: str) -> str:
    return sh("git", "show", f"{ref}:{path}", cwd=upstream.path)


def test_parse_and_add_items():
    assert parse(GLOBAL) == [("convention", "Errors are returned as problem+json."),
                             ("convention", "Public functions have a docstring that says what they return.")]
    text = add_items(API, "api", [("false_positive", "Second."), ("decision", "Use UUIDs for ids.")])
    assert parse(text) == [("false_positive", "The retry loop in client.py is bounded by the caller."),
                           ("false_positive", "Second."), ("decision", "Use UUIDs for ids.")]
    assert add_items("", "web", [("convention", "One.")]) == "# web\n\n## Conventions\n\n- One.\n"


async def test_sync_imports_and_archives_removed_lines(tmp_path, repos, upstream):
    cfg, store, memory, repo, _ = knowledge_setup(tmp_path, repos, upstream)
    agent = memory.add("Errors are returned as problem+json.", kind="convention", source="agent", status="pending")
    result = await repo.sync()
    assert result["items"] == 4
    found = {(m.kind, m.project, m.requirement, m.content): m for m in memory.list(status="active", limit=50)}
    assert all(m.source == "repo" for m in found.values())
    assert ("contract", "web", "REQ-1", "The client sends order ids as strings.") in found
    assert ("false_positive", "api", None, "The retry loop in client.py is bounded by the caller.") in found
    assert not any(c == "Not ours." for *_, c in found)        # another team's project file
    # A pending agent memory that the repository holds is adopted as reviewed knowledge.
    assert memory.get(agent).source == "repo" and memory.get(agent).status == "active"
    # Repository memories are trusted: injected like a person's.
    assert "(agent-written)" not in memory.get(agent).render()

    upstream.commit({"memory/api.md": "# api\n"}, "drop the false positive")
    result = await repo.sync()
    assert len(result["archived"]) == 1
    assert memory.get(result["archived"][0]).status == "archived"
    store.close()


async def test_proposals_go_through_a_pull_request(tmp_path, repos, upstream):
    cfg, store, memory, repo, gh = knowledge_setup(tmp_path, repos, upstream, github="org/knowledge")
    await repo.sync()
    human = memory.add("Handlers validate ids before use.", kind="convention", project="api")
    agent = memory.add("Order totals are computed in cents.", kind="decision", project="api",
                       requirement="REQ-1", source="agent", status="pending")

    first = await repo.propose()
    branch = first["branch"]
    assert branch.startswith("review-agent/knowledge-") and first["number"] == 12
    assert sorted(first["added"]) == sorted([human, agent])
    create = [p for _, p in gh.calls if p is not None]
    assert len(create) == 1 and create[0]["head"] == branch and create[0]["base"] == "main"
    assert f"M{agent} decision @api/REQ-1 (agent-written, pending)" in create[0]["body"]
    assert "Handlers validate ids before use." in show(upstream, branch, "memory/api.md")
    assert "- [api] Order totals are computed in cents." in show(upstream, branch, "memory/requirements/REQ-1.md")
    assert memory.get(human).proposal == branch and repo.status()["not_proposed"] == 0
    assert await repo.propose() is None                       # nothing new

    later = memory.add("Retries use exponential backoff.", kind="convention")
    second = await repo.propose()
    assert second["branch"] == branch and second["added"] == [later]
    assert len([p for _, p in gh.calls if p is not None]) == 1   # same PR, one more commit
    assert "Retries use exponential backoff." in show(upstream, branch, "memory/_global.md")

    # A person merges the human and global lines and leaves the agent's out, then closes the PR.
    upstream.commit({"memory/api.md": show(upstream, branch, "memory/api.md"),
                     "memory/_global.md": show(upstream, branch, "memory/_global.md")}, "merge knowledge")
    gh.state = "closed"
    result = await repo.sync()
    assert result["proposal_closed"] and result["not_merged"] == [agent]
    assert memory.get(human).source == "repo" and memory.get(later).source == "repo"
    assert memory.get(agent).status == "archived"
    assert repo.proposal() is None
    store.close()


async def test_without_github_a_deleted_branch_closes_the_proposal(tmp_path, repos, upstream):
    cfg, store, memory, repo, gh = knowledge_setup(tmp_path, repos, upstream)
    mid = memory.add("Migrations are backward compatible for one release.", kind="convention", project="api")
    proposal = await repo.propose()
    assert "number" not in proposal and gh.calls == []
    sh("git", "branch", "-D", proposal["branch"], cwd=upstream.path)
    result = await repo.sync()
    assert result["not_merged"] == [mid] and memory.get(mid).status == "archived"
    store.close()


async def test_reviews_propose_what_they_learn(tmp_path, repos, upstream):
    cfg = make_config(tmp_path, repos, knowledge={"repo": str(upstream.path)})
    store = Store(cfg.state_dir / "review-agent.db")
    runner = FakeRunner()
    orch = Orchestrator(cfg, store, runner)
    head = repos["api"].commit({"server.py": "z = 3\n"}, "c", branch="h")
    orch.emit("pr.opened", {"project": "api", "pr": 5, "head_sha": head, "title": "T"})
    seen = {}

    def review(req):
        seen["prompt"] = req.prompt
        return output(findings=[finding("api", "Unbounded retry", file="client.py")])

    runner.script.append(review)
    await orch.drain()
    # Synced before the round: the repository's knowledge reached the reviewer.
    assert "Errors are returned as problem+json." in seen["prompt"]
    fid = store.findings("pr:api#5")[0]["id"]
    orch.emit("review.feedback", {"finding": fid, "verdict": "false_positive", "note": "bounded by caller"})
    await orch.drain()
    proposal = KnowledgeRepo(cfg, store, MemoryStore(store)).proposal()
    assert proposal and "Unbounded retry" in show(upstream, proposal["branch"], "memory/api.md")
    store.close()


async def test_repository_failures_do_not_fail_reviews(tmp_path, repos):
    cfg = make_config(tmp_path, repos, knowledge={"repo": str(tmp_path / "missing")})
    store = Store(cfg.state_dir / "review-agent.db")
    runner = FakeRunner(script=[lambda req: output()])
    orch = Orchestrator(cfg, store, runner)
    head = repos["api"].commit({"server.py": "w = 4\n"}, "c", branch="k")
    orch.emit("pr.opened", {"project": "api", "pr": 6, "head_sha": head, "title": "T"})
    out = (await orch.drain())[0]
    assert out.status == "done"
    assert store.get_meta("knowledge.error").startswith("sync: GitError")
    store.close()


def test_cli_knowledge_commands(tmp_path, repos, upstream, capsys):
    from test_cli import run, write_config

    cfg = write_config(tmp_path, repos, f'[knowledge]\nrepo = "{upstream.path}"\n')
    code, out = run(["-c", cfg, "knowledge", "sync"], capsys)
    assert code == 0 and out["items"] == 4
    code, out = run(["-c", cfg, "knowledge", "status"], capsys)
    assert out["synced_at"] and out["proposal"] is None and out["not_proposed"] == 0
    code, out = run(["-c", cfg, "knowledge", "propose"], capsys)
    assert code == 0 and out is None
