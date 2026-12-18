from __future__ import annotations

import asyncio
import json
from pathlib import Path

from conftest import make_config
from review_agent.config import SandboxConfig
from review_agent.runner import DENIED_TOOLS, ClaudeAgentRunner, path_guard, subagents
from review_agent.sandbox import Sandbox


def test_local_sandbox_pass_fail_timeout(tmp_path, repos):
    cfg = make_config(tmp_path, repos)
    sb = Sandbox(SandboxConfig(backend="local", timeout_s=2), cfg.projects)
    wt = repos["api"].path
    ok = sb.run_step("api", wt, "build", log_dir=tmp_path / "logs")
    assert ok.passed and Path(ok.log_path).exists()
    bad = sb.run("api", wt, "echo boom >&2; exit 3", log_path=tmp_path / "logs" / "bad.log", label="bad")
    assert bad.exit_code == 3 and "boom" in bad.output_tail
    slow = sb.run("api", wt, "sleep 10", log_path=tmp_path / "logs" / "slow.log", label="slow", timeout_s=1)
    assert slow.timed_out and not slow.passed


def test_docker_argv_is_locked_down(tmp_path, repos):
    cfg = make_config(tmp_path, repos)
    sb = Sandbox(SandboxConfig(backend="docker"), cfg.projects)
    argv = sb.docker_run_argv("api", Path("/ws/api"), "make test", image="img:1", network="none", name="n1")
    joined = " ".join(argv)
    for flag in ("--network none", "--cap-drop ALL", "--security-opt no-new-privileges", "--pids-limit",
                 "-v /ws/api:/workspace", "--rm"):
        assert flag in joined
    assert argv[-4:-1] == ["img:1", "sh", "-lc"] and argv[-1].endswith("make test")


def _decide(hook, name, tool_input, cwd):
    out = asyncio.run(hook({"tool_name": name, "tool_input": tool_input, "cwd": str(cwd)}, None, {}))
    return out.get("hookSpecificOutput", {}).get("permissionDecision", "pass")


def test_path_guard(tmp_path):
    root = tmp_path / "ws"
    (root / "api").mkdir(parents=True)
    hook = path_guard(root)
    assert _decide(hook, "Read", {"file_path": str(root / "api" / "x.py")}, root) == "pass"
    assert _decide(hook, "Read", {"file_path": "/etc/passwd"}, root) == "deny"
    assert _decide(hook, "Read", {"file_path": str(root / ".." / "secret")}, root) == "deny"
    assert _decide(hook, "Grep", {"pattern": "x", "path": "/home"}, root) == "deny"
    assert _decide(hook, "Grep", {"pattern": "x"}, root) == "pass"
    assert _decide(hook, "Glob", {"pattern": "/root/**"}, root) == "deny"
    assert _decide(hook, "Glob", {"pattern": "../**/*.pem"}, root) == "deny"
    assert _decide(hook, "Bash", {"command": "ls"}, root) == "deny"
    assert _decide(hook, "mcp__review__get_diff", {"project": "api"}, root) == "pass"


def test_sdk_options_lock_down_the_agent(tmp_path, repos):
    from review_agent.memory import MemoryStore
    from review_agent.runner import AgentRequest
    from review_agent.store import Store
    from review_agent.tools import ReviewTools
    from review_agent.workspace import Workspaces

    cfg = make_config(tmp_path, repos)
    store = Store(tmp_path / "db.sqlite")
    tools = ReviewTools(memory=MemoryStore(store), memory_policy="pending", sandbox=Sandbox(cfg.sandbox, cfg.projects),
                        workspaces=Workspaces(cfg.state_dir, cfg.projects), scopes={}, integrations={},
                        log_dir=tmp_path, requirement=None, compose_project="p", allow_exec=False)
    runner = ClaudeAgentRunner(cfg, {"ANTHROPIC_API_KEY": "sk-test"})
    req = AgentRequest(prompt="p", system_prompt="s", cwd=tmp_path, tools=tools, max_budget_usd=1.5,
                       resume="sess-1", transcript_path=tmp_path / "t.jsonl")
    opts = runner.build_options(req)
    assert opts.setting_sources == [] and opts.permission_mode == "dontAsk"
    assert opts.model == "claude-opus-5-5" and opts.effort == "high"
    assert opts.thinking == {"type": "adaptive"}
    assert opts.max_budget_usd == 1.5 and opts.resume == "sess-1"
    assert opts.output_format["type"] == "json_schema"
    assert "Bash" in opts.disallowed_tools and "Bash" not in opts.allowed_tools
    assert "mcp__review__sandbox_exec" not in opts.allowed_tools  # allow_exec = False
    assert "mcp__review__memory_propose" in opts.allowed_tools
    assert opts.env["ANTHROPIC_API_KEY"] == "sk-test"
    assert opts.env["CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH"] == "1"
    assert opts.env["ENABLE_TOOL_SEARCH"] == "false"
    assert opts.env["CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS"] == "1"
    assert opts.env["CLAUDE_CONFIG_DIR"] == str(cfg.state_dir / "claude")
    assert (cfg.state_dir / "claude").stat().st_mode & 0o777 == 0o700
    assert set(opts.agents) == {"project-reviewer", "build-verifier", "cross-project-analyst"}
    for agent in opts.agents.values():
        assert not set(agent.tools) & set(DENIED_TOOLS) and "Agent" not in agent.tools
    assert set(subagents(cfg, tools)["project-reviewer"].tools) >= {"Read", "mcp__review__get_diff"}
    json.dumps(opts.output_format)  # the schema is plain JSON
    store.close()
