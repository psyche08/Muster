"""Running the agent with the Claude Agent SDK.

The agent reads untrusted app content and can act on an app, so it is
locked down to the six AX tools:

* tools=[]: no built-in tool is loaded at all (no Bash, files or web);
* allowed_tools lists only mcp__ax__*, disallowed_tools denies the
  built-ins by name as well, and permission_mode="dontAsk" denies anything
  not allowed instead of asking;
* setting_sources=[]: no settings, hooks, skills, plugins or CLAUDE.md from
  this machine, and --strict-mcp-config: no MCP server but "ax";
* a PreToolUse hook (for every tool) denies anything but the AX tools;
* max_turns caps the conversation; AxTools caps the writes;
* CLAUDE_CONFIG_DIR points the Claude Code binary at a directory inside the
  run's temporary directory, so the transcript it saves (snapshots, typed
  text) is deleted with that directory instead of staying in ~/.claude.
"""

from __future__ import annotations

import collections
import json
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Iterable, Protocol

from .tools import SERVER_NAME, AxTools

DENIED_TOOLS = [
    "Bash", "BashOutput", "KillShell", "KillBash", "Read", "Write", "Edit", "MultiEdit", "NotebookEdit",
    "NotebookRead", "Glob", "Grep", "LS", "WebFetch", "WebSearch", "Agent", "Task", "Skill", "SlashCommand",
    "TodoWrite", "TodoRead", "ExitPlanMode", "EnterPlanMode", "AskUserQuestion", "ToolSearch", "Workflow",
    "SendMessage", "ListAgents", "CronCreate", "CronDelete", "CronList", "EnterWorktree", "ExitWorktree",
    "ScheduleWakeup", "Monitor", "PushNotification", "ReportFindings", "DesignSync", "LSP",
    "ListMcpResourcesTool", "ReadMcpResourceTool",
]


@dataclass
class AgentRequest:
    prompt: str
    system_prompt: str
    tools: AxTools
    max_turns: int
    model: str | None
    cwd: Path
    config_dir: Path  # CLAUDE_CONFIG_DIR: Claude Code's config and transcripts for this run only


@dataclass
class AgentResult:
    ok: bool
    subtype: str
    text: str
    session_id: str | None = None
    cost_usd: float | None = None
    num_turns: int = 0
    duration_ms: int = 0
    usage: dict[str, Any] | None = None
    errors: list[str] = field(default_factory=list)


class AgentRunner(Protocol):
    async def run(self, request: AgentRequest) -> AgentResult: ...


def agent_env(env: dict[str, str], req: AgentRequest) -> dict[str, str]:
    """options.env: the session's variables, and this run's own Claude Code config directory."""
    return {**env, "CLAUDE_CONFIG_DIR": str(req.config_dir)}


def tool_guard(allowed: Iterable[str]):
    """PreToolUse hook: deny every tool that is not one of this run's mcp__ax__ tools."""
    names = frozenset(n for n in allowed if n.startswith(f"mcp__{SERVER_NAME}__"))

    async def hook(input_data: dict[str, Any], tool_use_id: str | None, context: Any) -> dict[str, Any]:
        name = str(input_data.get("tool_name") or "")
        if name in names:
            return {}
        return {"hookSpecificOutput": {
            "hookEventName": "PreToolUse", "permissionDecision": "deny",
            "permissionDecisionReason": f"{name[:80] or 'this tool'} is not available to the AX agent; "
                                        f"use the mcp__{SERVER_NAME}__ tools only",
        }}

    return hook


class ClaudeAgentRunner:
    def __init__(self, env: dict[str, str]) -> None:
        self.env = dict(env)
        self.stderr_tail: collections.deque[str] = collections.deque(maxlen=20)

    def _on_stderr(self, line: str) -> None:
        self.stderr_tail.append(line.rstrip("\n")[:500])

    def build_options(self, req: AgentRequest):
        from claude_agent_sdk import ClaudeAgentOptions, HookMatcher

        allowed = req.tools.tool_names()
        return ClaudeAgentOptions(
            system_prompt=req.system_prompt,
            model=req.model or None,  # None: the SDK's default model
            cwd=str(req.cwd),
            tools=[],
            allowed_tools=list(allowed),
            disallowed_tools=list(DENIED_TOOLS),
            permission_mode="dontAsk",
            setting_sources=[],
            mcp_servers={SERVER_NAME: req.tools.build_server()},
            hooks={"PreToolUse": [HookMatcher(matcher=None, hooks=[tool_guard(allowed)])]},
            max_turns=req.max_turns,
            env=agent_env(self.env, req),
            extra_args={"strict-mcp-config": None},
            stderr=self._on_stderr,
        )

    async def run(self, req: AgentRequest) -> AgentResult:
        from claude_agent_sdk import AssistantMessage, ResultMessage, TextBlock, query

        options = self.build_options(req)
        result: Any = None
        last_text = ""
        failure: Exception | None = None
        try:
            async for message in query(prompt=req.prompt, options=options):
                if isinstance(message, AssistantMessage):
                    for block in message.content:
                        if isinstance(block, TextBlock):
                            last_text = block.text
                elif isinstance(message, ResultMessage):
                    result = message
        except Exception as exc:  # noqa: BLE001 - query() raises after yielding an error result
            failure = exc

        if result is None:
            errors = [f"{type(failure).__name__}: {failure}" if failure else "the agent ended without a result"]
            return AgentResult(ok=False, subtype="error", text=last_text, errors=errors + list(self.stderr_tail))

        errors = [str(e) for e in (getattr(result, "errors", None) or [])]
        if failure is not None:
            errors.append(f"{type(failure).__name__}: {failure}")
        cost = getattr(result, "total_cost_usd", None)
        return AgentResult(
            ok=not result.is_error and failure is None,
            subtype=str(result.subtype),
            text=result.result or last_text,
            session_id=result.session_id,
            cost_usd=float(cost) if cost is not None else None,
            num_turns=int(result.num_turns or 0),
            duration_ms=int(result.duration_ms or 0),
            usage=_jsonable(result.usage),
            errors=errors,
        )


def _jsonable(value: Any) -> Any:
    try:
        json.dumps(value)
        return value
    except TypeError:
        return json.loads(json.dumps(value, default=lambda o: getattr(o, "__dict__", str(o))))
