from __future__ import annotations

import asyncio
from pathlib import Path

import pytest

from conftest import APP, TOKEN, FakeCli
from ax_agent.auth import MCP_OUTPUT_TOKENS, scrub_environment, scrubbed_names, session_env
from ax_agent.muster import AxSession
from ax_agent.runner import DENIED_TOOLS, AgentRequest, ClaudeAgentRunner, agent_env, tool_guard
from ax_agent.tools import AxTools


def test_scrub_environment_removes_credentials_and_endpoints():
    env = {
        "ANTHROPIC_API_KEY": "k", "ANTHROPIC_AUTH_TOKEN": "t", "ANTHROPIC_BASE_URL": "https://api.example.com",
        "ANTHROPIC_CUSTOM_HEADERS": "x: y", "ANTHROPIC_MODEL": "m", "ANTHROPIC_SOMETHING_NEW": "z",
        "CLAUDE_CODE_OAUTH_TOKEN": "o", "CLAUDE_CODE_USE_BEDROCK": "1", "CLAUDE_CODE_USE_VERTEX": "1",
        "CLAUDE_CODE_USE_FOUNDRY": "1", "CLAUDE_CODE_SKIP_BEDROCK_AUTH": "1", "AWS_BEARER_TOKEN_BEDROCK": "b",
        "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR": "3", "OPENAI_API_KEY": "o",
        "PATH": "/usr/bin", "HOME": "/Users/example", "CLAUDE_CODE_MAX_OUTPUT_TOKENS": "100", "MUSTER_DIR": "/m",
    }
    assert scrubbed_names(env) == sorted(n for n in env if n not in
                                         {"PATH", "HOME", "CLAUDE_CODE_MAX_OUTPUT_TOKENS", "MUSTER_DIR"})
    removed = scrub_environment(env)
    assert "ANTHROPIC_API_KEY" in removed and "CLAUDE_CODE_USE_BEDROCK" in removed
    assert set(env) == {"PATH", "HOME", "CLAUDE_CODE_MAX_OUTPUT_TOKENS", "MUSTER_DIR"}


SESSION = AxSession(base_url="http://127.0.0.1:47611", token=TOKEN, model="")


def test_session_env():
    env = session_env(SESSION, {"PATH": "/usr/bin"})
    assert env == {
        "ANTHROPIC_BASE_URL": "http://127.0.0.1:47611", "ANTHROPIC_API_KEY": TOKEN, "ENABLE_TOOL_SEARCH": "false",
        "CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS": "1", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        "DISABLE_TELEMETRY": "1", "NO_PROXY": "127.0.0.1,localhost,::1", "no_proxy": "127.0.0.1,localhost,::1",
        "MAX_MCP_OUTPUT_TOKENS": str(MCP_OUTPUT_TOKENS),
    }


def test_mcp_output_limit_is_never_lowered():
    def limit(inherited: str) -> str:
        return session_env(SESSION, {"MAX_MCP_OUTPUT_TOKENS": inherited})["MAX_MCP_OUTPUT_TOKENS"]

    # A lower inherited limit would cut snapshot pages, which are a fixed size.
    assert limit("10000") == limit("9000") == str(MCP_OUTPUT_TOKENS)
    # The owner's own higher limit wins.
    assert limit("90000") == "90000" and limit(" 120000 ") == "120000"
    for junk in ("", "lots", "0", "-5", "1e6", "50000 tokens"):
        assert limit(junk) == str(MCP_OUTPUT_TOKENS), junk


def test_session_env_keeps_the_gateway_off_proxies():
    for inherited in ({"NO_PROXY": ".corp.example, LOCALHOST"}, {"no_proxy": ".corp.example,localhost"},
                      {"NO_PROXY": ".corp.example", "no_proxy": "localhost,intranet"}):
        env = session_env(SESSION, {"HTTPS_PROXY": "http://proxy.example:3128", **inherited})
        assert env["NO_PROXY"] == env["no_proxy"]
        entries = env["NO_PROXY"].split(",")
        assert entries[0] == ".corp.example"  # old entries survive, first
        assert {"127.0.0.1", "::1"} <= set(entries) and [e.lower() for e in entries].count("localhost") == 1
        assert len(entries) == len({e.lower() for e in entries})  # nothing twice
        assert "HTTPS_PROXY" not in env
    assert "intranet" in session_env(SESSION, {"NO_PROXY": "a", "no_proxy": "intranet"})["no_proxy"]


def test_agent_env_keeps_the_transcript_in_the_run_directory(tmp_path: Path):
    tools = AxTools(FakeCli(), app=APP, max_actions=3)
    env = session_env(SESSION, {})
    req = AgentRequest(prompt="p", system_prompt="s", tools=tools, max_turns=16, model=None, cwd=tmp_path / "work",
                       config_dir=tmp_path / "claude-config")
    out = agent_env(env, req)
    assert out == {**env, "CLAUDE_CONFIG_DIR": str(tmp_path / "claude-config")}
    assert "CLAUDE_CONFIG_DIR" not in env  # the runner's own env is left alone


def _decide(hook, name: str) -> str:
    out = asyncio.run(hook({"tool_name": name, "tool_input": {}}, None, {}))
    return out.get("hookSpecificOutput", {}).get("permissionDecision", "pass")


def test_tool_guard_allows_only_the_ax_tools():
    tools = AxTools(FakeCli(), app=APP, max_actions=1)
    hook = tool_guard(tools.tool_names() + ["Read"])  # a stray non-AX name is ignored
    for name in tools.tool_names():
        assert _decide(hook, name) == "pass"
    for name in ("Bash", "Read", "Write", "WebFetch", "Agent", "Task", "Skill", "mcp__ax__launch",
                 "mcp__other__snapshot", "mcp__ax", ""):
        assert _decide(hook, name) == "deny", name


def test_build_options_lock_down_the_agent(tmp_path: Path):
    pytest.importorskip("claude_agent_sdk")
    tools = AxTools(FakeCli(), app=APP, max_actions=3)
    env = session_env(SESSION, {})
    runner = ClaudeAgentRunner(env)
    req = AgentRequest(prompt="p", system_prompt="s", tools=tools, max_turns=16, model=None, cwd=tmp_path / "work",
                       config_dir=tmp_path / "claude-config")
    opts = runner.build_options(req)
    assert opts.tools == []
    assert opts.allowed_tools == tools.tool_names()
    assert all(n.startswith("mcp__ax__") for n in opts.allowed_tools)
    assert set(opts.disallowed_tools) == set(DENIED_TOOLS)
    for name in ("Bash", "Read", "Write", "Edit", "Glob", "Grep", "WebFetch", "WebSearch", "Agent", "Task", "Skill",
                 "TodoWrite"):
        assert name in opts.disallowed_tools
    assert opts.permission_mode == "dontAsk" and opts.setting_sources == []
    assert opts.max_turns == 16 and opts.model is None and opts.system_prompt == "s"
    assert set(opts.mcp_servers) == {"ax"}
    assert opts.extra_args == {"strict-mcp-config": None}
    (matcher,) = opts.hooks["PreToolUse"]
    assert matcher.matcher is None and _decide(matcher.hooks[0], "Bash") == "deny"
    assert opts.env == {**env, "CLAUDE_CONFIG_DIR": str(tmp_path / "claude-config")}
    assert opts.env["ANTHROPIC_API_KEY"] == TOKEN and opts.cwd == str(tmp_path / "work")
    req.model = "example-model"
    assert runner.build_options(req).model == "example-model"
