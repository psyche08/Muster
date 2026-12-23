"""Rules by file type, and splitting a large change into groups."""

from __future__ import annotations

from types import SimpleNamespace

import pytest

from conftest import FakeRunner, make_config, output
from review_agent import groups, rules
from review_agent.config import ConfigError
from review_agent.coverage import Coverage
from review_agent.orchestrator import Orchestrator
from review_agent.panel import ReviewPanel
from review_agent.prompts import build_catch_up_prompt
from review_agent.runner import AgentRequest
from review_agent.store import Store


def names(files, project="api", directory=None):
    return [r.name for r, _ in rules.matching(rules.load_rules(directory), files, project=project)]


def test_built_in_rules_follow_the_file_types():
    assert names(["a/B.java", "pom.xml"]) == ["java"]
    assert names(["src/main/resources/mapper/User.xml", "x/UserMapper.xml"]) == ["sql"]
    assert names(["cmd/main.go", "README.md", "conf/app.properties"]) == ["config", "docs", "go"]
    assert names(["LICENSE", "pic.png"]) == []


def test_operator_rules_add_replace_turn_off_and_pick_projects(tmp_path):
    (tmp_path / "thrift.md").write_text("---\npaths: api/*.thrift\nprojects: api\n---\n- Keep field ids.\n")
    (tmp_path / "go.md").write_text("---\npaths: *.go\n---\nOurs.\n")
    (tmp_path / "docs.md").write_text("---\npaths: *.md\n---\n")
    files = ["api/v1/user.thrift", "main.go", "README.md"]
    assert names(files, directory=tmp_path) == ["go", "thrift"]
    assert names(files, project="web", directory=tmp_path) == ["go"]
    assert names(["other/user.thrift"], directory=tmp_path) == []
    text = rules.render(rules.matching(rules.load_rules(tmp_path), files, project="api"))
    assert "Ours." in text and "Keep field ids." in text and "1 changed" in text


@pytest.mark.parametrize("text", ["- no header", "---\npaths: *.go\n", "---\nglobs: *.go\n---\nx", "---\n---\nx"])
def test_a_broken_operator_rule_is_reported_at_start(tmp_path, repos, text):
    (tmp_path / "rules").mkdir()
    (tmp_path / "rules" / "bad.md").write_text(text)
    with pytest.raises(ConfigError, match="bad"):
        make_config(tmp_path, repos)


def test_small_changes_are_not_split():
    files = [f"src/f{i}.py" for i in range(50)]
    assert groups.plan(files, {}, over_files=50, max_files=20) == []
    assert groups.plan(files + ["x.py"], {}, over_files=0, max_files=20) == []
    assert groups.plan(["one.py"], {"one.py": 99999}, over_files=50, max_files=20) == []


def test_groups_cover_every_file_once_and_follow_directories():
    files = ([f"app/src/main/java/a/S{i}.java" for i in range(18)] + ["app/src/test/java/a/S1Test.java"]
             + [f"core/src/main/java/b/T{i}.java" for i in range(30)] + ["README.md", "docs/x.md"])
    plan = groups.plan(files, {}, over_files=50, max_files=20)
    assert sorted(f for g in plan for f in g) == sorted(files)
    assert all(len(g) <= 20 for g in plan)
    with_test = next(g for g in plan if "app/src/test/java/a/S1Test.java" in g)
    assert "app/src/main/java/a/S1.java" in with_test and not any(f.startswith("core/") for f in with_test)


def test_groups_are_limited_by_lines_and_end_on_equal_places():
    files = ["a/x.py", "a/y.py", "b/z.py"]
    lines = {"a/x.py": 4000, "a/y.py": 1500, "b/z.py": 1000}
    assert groups.plan(files, lines, over_files=50, max_files=20) == [["a/x.py"], ["a/y.py", "b/z.py"]]
    same = ["m/src/main/A.java", "m/src/test/A.java"]
    assert groups.plan(same, dict.fromkeys(same, 2900), over_files=50, max_files=20) == [[same[0]], [same[1]]]


async def test_every_group_goes_to_one_other_reviewer_and_all_to_the_leads_subagents(tmp_path):
    plan = [["a.py"], ["b.py"], ["c.py"]]
    c = Coverage(tmp_path / "api", [("M", f) for g in plan for f in g])
    c.watch("claude")
    for g in plan:
        c.opened(f"api/{g[0]}", cwd=tmp_path)
    lead, one, two = (FakeRunner([lambda req: output()] * 3) for _ in range(3))
    req = AgentRequest(prompt="Review.", system_prompt="", cwd=tmp_path, tools=SimpleNamespace(coverage=c),
                       max_budget_usd=2.0, groups=plan)
    await ReviewPanel(lead, {"one": one, "two": two}).run(req)
    assert "each of the 3 groups" in lead.requests[0].prompt and "Your groups" not in lead.requests[0].prompt
    assert "Yours: 1, 3." in one.requests[0].prompt and "Yours: 2." in two.requests[0].prompt
    assert "project-reviewer" not in one.requests[0].prompt


def test_catch_up_keeps_the_groups():
    text = build_catch_up_prompt(["a.py", "c.py"], project="api", language="English",
                                 groups=[["a.py", "x.py"], ["b.py"], ["c.py"]])
    assert "- a.py\n\n- c.py" in text and "x.py" not in text and "one project-reviewer subagent per block" in text


async def test_a_large_round_carries_rules_and_groups(tmp_path, repos, clock):
    cfg = make_config(tmp_path, repos, review={"group_over_files": 2, "group_files": 2, "catch_up": False})
    store = Store(tmp_path / "s.db", clock=clock)
    runner = FakeRunner([lambda req: output(), lambda req: output()])
    orch = Orchestrator(cfg, store, runner)
    files = {"server.py": "x = 1\n", "说明.md": "a\nb\n", "go/a.go": "package a\n", "go/b.go": "package a\n"}
    head = repos["api"].commit(files, "c1", branch="feat")
    event, _ = orch.emit("pr.opened", {"project": "api", "pr": 1, "head_sha": head})
    assert (await orch.process(event)).status == "done"
    req = runner.requests[0]
    assert "### go (*.go; 2 changed)" in req.prompt and "### java" not in req.prompt
    assert "- go/a.go\n- go/b.go" in req.prompt and "(2 files, 2 lines)" in req.prompt and "- 说明.md" in req.prompt
    assert len(req.groups) == 2
    rules_file = req.cwd / ".review-logs" / "round-1" / "rules.md"
    assert "### go" in rules_file.read_text() and ".review-logs/round-1/rules.md" in req.prompt

    # A small follow-up is one pass again, with the rules of what changed.
    head = repos["api"].commit({"server.py": "x = 2\n"}, "c2", branch="feat")
    store.db.execute("UPDATE rounds SET output=json_remove(output, '$._coverage')")
    event, _ = orch.emit("pr.synchronize", {"project": "api", "pr": 1, "head_sha": head})
    assert (await orch.process(event)).status == "done"
    assert runner.requests[1].groups == [] and "### python" in runner.requests[1].prompt
    assert "### go" not in runner.requests[1].prompt
    store.close()
