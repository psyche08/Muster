"""What later rounds are told about refuted findings, and the notice at the round limit."""

from __future__ import annotations

import json

import pytest

from conftest import FakeRunner, finding, make_config, output
from review_agent import knowledge
from review_agent.orchestrator import Orchestrator
from test_mcode import emit, mc  # noqa: F401 - mc is a fixture

KEY = "pr:api#1"


def refuted(title: str, **kw) -> dict:
    return {**finding("api", title), "refuted_by": "glm, deepseek", "evidence": "Line 2 checks\nfor null.", **kw}


class Pr:
    """PR api#1: every push is one round."""

    def __init__(self, tmp_path, repos, store, **overrides) -> None:
        self.repo, self.store, self.runner = repos["api"], store, FakeRunner()
        self.orch = Orchestrator(make_config(tmp_path, repos, **overrides), store, self.runner)
        self.n = 0

    async def push(self, **out):
        self.n += 1
        self.head = self.repo.commit({"server.py": f"x = {self.n}\n"}, f"c{self.n}", branch="feat")
        self.runner.script[:] = [lambda _: output(**out)]
        return await emit(self.orch, "pr.synchronize", {"project": "api", "pr": 1, "head_sha": self.head,
                                                        "head_ref": "feat", "base_ref": "main"})

    def drop(self, *found: dict) -> None:
        """Record findings as refuted in the last round."""
        row = self.store.last_completed_round(KEY)
        data = json.loads(row["output"])
        data["_panel"]["dropped"] = list(found)
        self.store.finish_round(row["id"], status="completed", output=data)


async def test_a_later_round_is_told_what_was_refuted(tmp_path, repos, store):
    pr = Pr(tmp_path, repos, store)
    assert (await pr.push()).status == "done"
    assert "Refuted in earlier rounds" not in pr.runner.requests[-1].prompt
    pr.drop(refuted("Unboxing may throw"), refuted("Long story", evidence="e" * 2000))
    first = pr.head
    assert (await pr.push()).status == "done"
    prompt = pr.runner.requests[-1].prompt
    assert f"- api/server.py:2: Unboxing may throw (round 1, at {first[:12]})" in prompt
    assert "Evidence against it: Line 2 checks for null." in prompt
    assert "e" * 697 + "..." in prompt and "e" * 698 not in prompt


async def test_refuted_findings_are_listed_once_and_not_when_reported_after_all(tmp_path, repos, store):
    pr = Pr(tmp_path, repos, store)
    await pr.push()
    pr.drop(refuted("Same"), refuted("Real one"))
    await pr.push(findings=[finding("api", "Real one")])
    pr.drop(refuted("Same"), refuted("Other"))
    found = knowledge.refuted_findings(store, KEY)
    assert [(f.title, f.round) for f in found] == [("Same", 2), ("Other", 2)]
    assert [f.title for f in knowledge.refuted_findings(store, KEY, limit=1)] == ["Same"]


@pytest.mark.parametrize("publish", [["file"], ["file", "github"]])
async def test_the_limit_is_told_once_on_github(tmp_path, repos, store, publish):
    projects = {"api": {"repo": str(repos["api"].path), "github": "o/api"}}
    pr = Pr(tmp_path, repos, store, projects=projects, review={"max_rounds": 1, "publish": publish})
    said: list[str] = []
    answers = [{"ok": True}, {"ok": False, "error": "no network"}, {"ok": True}]
    pr.orch.publisher.post_github = lambda repo, n, body: said.append(body) or answers.pop(0)
    await pr.push(findings=[finding("api", "Still broken")])
    said.clear()        # the round's own report
    reviewed = pr.head
    # The same commit again: nothing is left unreviewed.
    again = await emit(pr.orch, "review.run", {"project": "api", "pr": 1})
    assert again.status == "skipped" and said == []
    out = await pr.push()
    assert out.status == "skipped" and "max_rounds=1" in out.message
    if publish == ["file"]:
        assert said == [] and out.message.endswith("max_rounds=1")
        return
    assert "not posted: no network" in out.message
    assert (await pr.push()).message.endswith("said so on the PR")      # tried again, as it was not posted
    assert (await pr.push()).message.endswith("max_rounds=1")
    assert len(said) == 2 and reviewed[:12] in said[1] and "[major] Still broken (`server.py`)" in said[1]


async def test_the_limit_is_told_once_on_mcode(mc):  # noqa: F811
    cfg, store, runner, orch, fake, upstream, head = mc
    object.__setattr__(cfg.review, "max_rounds", 1)
    event = {"project": "mcode", "repo": "sec/api", "pr": 7}
    runner.script.append(lambda _: output(findings=[finding("mc-sec-api", "Bad id")]))
    assert (await emit(orch, "pr.opened", event)).status == "done"

    async def push():
        new = upstream.commit({"server.py": f"# {len(fake.calls())}\n"}, "more", branch="feat")
        state = fake.read()
        state["view"]["fromRef"]["commitId"] = new
        fake.write(**state)
        return await emit(orch, "pr.synchronize", event)

    out = await push()
    assert out.status == "skipped" and out.message.endswith("said so on the PR"), out.message
    assert (await push()).message.endswith("max_rounds=1")
    texts = [c["opts"]["--text"] for c in fake.calls() if c["cmd"] == "comment"]
    assert len(texts) == 1 and "已完成 1 轮自动审查" in texts[0] and head[:12] in texts[0]
    assert "- 【阻塞】Bad id（`server.py`）" in texts[0]

    # A notice whose reply got lost is found on the PR, not posted twice.
    store.set_meta("round-limit.pr:mc-sec-api#7", None)
    fake.write(**{**fake.read(), "comments": [{"id": 9, "author": "me-x", "ai": True, "text": texts[0]}]})
    assert (await push()).message.endswith("said so on the PR")
    assert len([c for c in fake.calls() if c["cmd"] == "comment"]) == 1
