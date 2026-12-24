"""The integration environment reviewers reproduce problems in, against a fake docker binary."""

from __future__ import annotations

import json
import stat
from pathlib import Path

import pytest

from conftest import FakeRunner, make_config, output
from review_agent.config import ConfigError
from review_agent.orchestrator import Orchestrator
from review_agent.store import Store

FAKE_DOCKER = """#!/usr/bin/env python3
# Records each call (argv and the worktree variables) and answers like docker compose would.
import json, os, sys
from pathlib import Path

here = Path(sys.argv[0]).parent
args = sys.argv[1:]
with open(here / "calls.jsonl", "a") as fh:
    fh.write(json.dumps({"argv": args, "api": os.environ.get("REVIEW_WS_API"),
                         "web": os.environ.get("REVIEW_WS_WEB")}) + "\\n")
if "up" in args:
    if (here / "up-fails").exists():
        print("build failed")
        sys.exit(1)
    print("services healthy")
elif "exec" in args:
    print("ran: " + args[-1])
    sys.exit(3 if "fail" in args[-1] else 0)
elif "logs" in args:
    print("api | GET /orders 500")
"""


@pytest.fixture
def docker(tmp_path):
    path = tmp_path / "bin" / "docker"
    path.parent.mkdir()
    path.write_text(FAKE_DOCKER)
    path.chmod(path.stat().st_mode | stat.S_IEXEC)
    return path


def calls(docker: Path) -> list[dict]:
    log = docker.parent / "calls.jsonl"
    return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []


def env_config(tmp_path, repos, docker, *, allow_exec: bool = True):
    (tmp_path / "compose.yml").write_text("services: {}\n")
    return make_config(tmp_path, repos,
                       sandbox={"backend": "docker", "docker_bin": str(docker), "allow_exec": allow_exec},
                       projects={name: {"repo": str(repo.path), "fetch_pr_refs": False, "image": "example/ci:1"}
                                 for name, repo in repos.items()},
                       integrations={"shop": {"projects": ["api", "web"], "compose_file": "compose.yml",
                                              "test_service": "e2e", "probe_service": "probe"}})


def open_prs(orch: Orchestrator, repos) -> None:
    """web#4, then api#3 of one requirement: api#3's round has both projects, so the profile applies."""
    web = repos["web"].commit({"client.js": "y\n"}, "c", branch="feat")
    head = repos["api"].commit({"server.py": "x = 1\n"}, "c", branch="feat")
    orch.emit("pr.opened", {"project": "web", "pr": 4, "head_sha": web, "title": "Orders UI", "requirement": "REQ-1"})
    orch.emit("pr.opened", {"project": "api", "pr": 3, "head_sha": head, "title": "Orders", "requirement": "REQ-1"})


async def test_reviewer_reproduces_in_a_running_environment(tmp_path, repos, docker):
    cfg = env_config(tmp_path, repos, docker)
    runner = FakeRunner()
    replies: dict[str, str] = {}

    async def review(req):
        tools = req.tools
        assert "mcp__review__integration_exec" in tools.tool_names()
        assert "Integration environments for reproducing problems" in req.prompt and "shop" in req.prompt
        replies["first"] = (await tools.integration_exec({"profile": "shop", "command": "curl -s $API_URL/orders"}))[
            "content"][0]["text"]
        replies["second"] = (await tools.integration_exec({"profile": "shop", "command": "psql -c 'select 1' fail"}))[
            "content"][0]["text"]
        replies["logs"] = (await tools.integration_logs({"profile": "shop", "service": "api", "tail": 50}))[
            "content"][0]["text"]
        bad = await tools.integration_logs({"profile": "shop", "service": "api; rm -rf /"})
        assert bad.get("is_error")
        return output()

    runner.script += [lambda req: output(), review]
    store = Store(cfg.state_dir / "review-agent.db")
    orch = Orchestrator(cfg, store, runner)
    open_prs(orch, repos)
    outcomes = await orch.drain()
    assert [o.status for o in outcomes] == ["done", "done"], [o.message for o in outcomes]

    assert "ran: curl -s $API_URL/orders" in replies["first"] and "PASSED" in replies["first"]
    assert "FAILED" in replies["second"] and "exit 3" in replies["second"]
    assert "GET /orders 500" in replies["logs"]
    made = calls(docker)
    verbs = [next(a for a in c["argv"] if a in ("up", "exec", "logs", "down")) for c in made]
    # Started once for the round, used three times, torn down after the round.
    assert verbs == ["up", "exec", "exec", "logs", "down"]
    up = made[0]["argv"]
    assert up[:4] == ["compose", "-p", "review-pr-api-3-1-env", "-f"]
    assert ["--detach", "--wait", "--scale", "e2e=0"] == up[-4:]
    assert made[1]["argv"][-6:] == ["exec", "-T", "probe", "sh", "-lc", "curl -s $API_URL/orders"]
    assert made[0]["api"].endswith("/api") and made[0]["web"].endswith("/web")
    assert made[-1]["argv"][-3:] == ["down", "-v", "--remove-orphans"]
    store.close()


async def test_environment_that_does_not_start_runs_nothing(tmp_path, repos, docker):
    (docker.parent / "up-fails").write_text("")
    cfg = env_config(tmp_path, repos, docker)
    runner = FakeRunner()
    seen = {}

    async def review(req):
        seen["reply"] = await req.tools.integration_exec({"profile": "shop", "command": "curl api"})
        return output()

    runner.script += [lambda req: output(), review]
    store = Store(cfg.state_dir / "review-agent.db")
    orch = Orchestrator(cfg, store, runner)
    open_prs(orch, repos)
    await orch.drain()
    assert seen["reply"]["is_error"] and "did not start" in seen["reply"]["content"][0]["text"]
    verbs = [next(a for a in c["argv"] if a in ("up", "exec", "logs", "down")) for c in calls(docker)]
    assert verbs == ["up", "down"]
    store.close()


def test_environment_tools_need_exec_and_a_probe_service(tmp_path, repos, docker):
    cfg = env_config(tmp_path, repos, docker, allow_exec=False)
    store = Store(cfg.state_dir / "review-agent.db")
    orch = Orchestrator(cfg, store, FakeRunner())
    tools = orch._tools("pr:api#1", {}, ["shop"], tmp_path, None, "review-x")
    assert tools.env_profiles == []
    assert "mcp__review__integration_run" in tools.tool_names()
    assert "mcp__review__integration_exec" not in tools.tool_names()
    store.close()

    with pytest.raises(ConfigError, match="probe_service"):
        make_config(tmp_path, repos, sandbox={"backend": "docker"},
                    projects={n: {"repo": str(r.path), "image": "example/ci:1"} for n, r in repos.items()},
                    integrations={"shop": {"projects": ["api"], "compose_file": "c.yml", "test_service": "e2e",
                                           "probe_service": "e2e"}})
