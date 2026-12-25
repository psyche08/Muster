"""Running one review round with the Claude Agent SDK.

The agent is locked down for reviewing untrusted code:

* setting_sources=[]: no .claude/ settings, hooks, skills or CLAUDE.md are
  loaded from the checked-out PRs (or from this machine's user settings);
* permission_mode="dontAsk" with an explicit allow list: Read, Grep, Glob,
  the Agent tool for the three review subagents, this review's own MCP
  tools, and the Skill tool limited to the review kit's skills (loaded as a
  local plugin). Bash, file writes and web access are removed outright,
  except that a fix turn (pr.fix) may Edit and Write inside its own fix
  checkout;
* a PreToolUse hook keeps Read, Grep and Glob inside the review workspace
  (and the read-only review kit) and denies any tool on the deny list, for
  subagents too;
* max_budget_usd caps the round, and subagents cannot spawn subagents;
* Claude Code runs with its own home (model.home, CLAUDE_CONFIG_DIR), so its
  sign-in and session transcripts are kept apart from the operator's
  ~/.claude.
"""

from __future__ import annotations

import json
import logging
import os
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Protocol

from . import meter
from .activity import Activity
from .config import Config
from .coverage import Coverage
from .kit import KIT_DIR, REVIEW_SKILLS, claude_skill
from .prompts import (
    BUILD_VERIFIER_PROMPT,
    CROSS_PROJECT_PROMPT,
    PROJECT_REVIEWER_PROMPT,
    REVIEW_OUTPUT_SCHEMA,
)
from .tools import SERVER_NAME, ReviewTools

log = logging.getLogger(__name__)

DENIED_TOOLS = [
    "Bash", "BashOutput", "KillShell", "Write", "Edit", "MultiEdit", "NotebookEdit",
    "WebFetch", "WebSearch", "SlashCommand", "Workflow", "SendMessage",
    "CronCreate", "CronDelete", "CronList", "EnterWorktree", "ExitWorktree", "ScheduleWakeup",
    "ReportFindings", "ListAgents", "Monitor", "PushNotification", "AskUserQuestion", "DesignSync",
    "Agent(fork)",
]
_PATH_TOOLS = {"Read": ("file_path",), "Grep": ("path",), "Glob": ("path",)}
WRITE_TOOLS = ("Write", "Edit", "MultiEdit")


@dataclass
class AgentRequest:
    prompt: str
    system_prompt: str
    cwd: Path
    tools: ReviewTools
    max_budget_usd: float
    resume: str | None = None
    transcript_path: Path | None = None
    # Which turn this is (review, challenge, synthesis, answer) and the
    # schema its structured output must match.
    stage: str = "review"
    output_schema: dict[str, Any] = field(default_factory=lambda: REVIEW_OUTPUT_SCHEMA)
    activity: Activity | None = None
    # The PR's own project: a finding that names none belongs to it.
    primary_project: str | None = None
    # A large change's groups of files, each to be read in full (groups.py).
    groups: list[list[str]] = field(default_factory=list)
    # The step is of no use without Review Agent's own tools, so it must not
    # fall back to a desktop session, which has none.
    needs_tools: bool = False
    # Fixing (pr.fix): Edit and Write are allowed, inside cwd only.
    writable: bool = False
    # What the task is about ("api PR 12"), and the language its reader uses:
    # a desktop session is named after them.
    subject: str = ""
    language: str = ""

    def log(self, engine: str, kind: str, text: str) -> None:
        if self.activity is not None:
            self.activity(engine, kind, text)

    @property
    def coverage(self) -> Coverage | None:
        return getattr(self.tools, "coverage", None)


@dataclass
class AgentResult:
    ok: bool
    subtype: str
    structured: dict[str, Any] | None
    text: str
    session_id: str | None
    cost_usd: float
    usage: dict[str, Any] | None = None
    model_usage: dict[str, Any] | None = None
    num_turns: int = 0
    duration_ms: int = 0
    errors: list[str] = field(default_factory=list)
    # What this turn used, per agent and model (meter.Use as dicts).
    uses: list[dict[str, Any]] = field(default_factory=list)


class AgentRunner(Protocol):
    async def run(self, request: AgentRequest) -> AgentResult: ...


def denied_tools(writable: bool) -> list[str]:
    return [t for t in DENIED_TOOLS if not (writable and t in WRITE_TOOLS)]


def path_guard(allowed_root: Path, read_only_roots: tuple[Path, ...] = (KIT_DIR,), *, writable: bool = False):
    """PreToolUse hook: deny listed tools and file access outside the workspace.

    The review kit is readable too, so skills can point at their references.
    When writable, Write and Edit may change files inside the workspace only.
    """
    root = allowed_root.resolve()
    roots = (root, *(r.resolve() for r in read_only_roots))
    denied = denied_tools(writable)

    async def hook(input_data: dict[str, Any], tool_use_id: str | None, context: Any) -> dict[str, Any]:
        name = input_data.get("tool_name", "")
        tool_input = input_data.get("tool_input") or {}
        reason = None
        if name in denied or name.split("(")[0] in denied:
            reason = f"{name} is not available to the review agent"
        elif writable and name in WRITE_TOOLS:
            value = tool_input.get("file_path") or ""
            target = Path(value)
            target = (target if target.is_absolute() else Path(input_data.get("cwd") or root) / target).resolve()
            if not value or root not in target.parents or ".git" in target.relative_to(root).parts:
                reason = f"{name} may only change files inside the fix workspace {root} (not .git)"
        elif name in _PATH_TOOLS:
            pattern = str(tool_input.get("pattern") or "") if name == "Glob" else ""
            if pattern.startswith(("/", "~")) or ".." in Path(pattern).parts:
                reason = "Glob patterns must be relative to the review workspace"
            for key in _PATH_TOOLS[name]:
                value = tool_input.get(key)
                if not value:
                    continue
                target = Path(value)
                target = (target if target.is_absolute() else Path(input_data.get("cwd") or root) / target).resolve()
                if not any(target == r or r in target.parents for r in roots):
                    reason = f"{name} may only access files inside the review workspace {root}"
        if reason:
            return {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny",
                                           "permissionDecisionReason": reason}}
        return {}

    return hook


def subagents(cfg: Config, tools: ReviewTools) -> dict[str, Any]:
    from claude_agent_sdk import AgentDefinition

    names = set(tools.tool_names())

    def mcp(*wanted: str) -> list[str]:
        return [f"mcp__{SERVER_NAME}__{w}" for w in wanted if f"mcp__{SERVER_NAME}__{w}" in names]

    model = cfg.model.subagent_model
    return {
        "project-reviewer": AgentDefinition(
            description="Deep review of one project's changes in this review workspace. Give it the project, "
                        "its worktree directory, the scope (full or incremental) and what to focus on.",
            prompt=PROJECT_REVIEWER_PROMPT,
            tools=["Read", "Grep", "Glob", *mcp("list_changed_files", "get_diff", "memory_search")],
            skills=[claude_skill(s) for s in REVIEW_SKILLS if s != "cross-project-review"],
            model=model,
        ),
        "build-verifier": AgentDefinition(
            description="Builds and tests projects in the isolated sandbox and diagnoses failures. Give it the "
                        "projects and which steps matter.",
            prompt=BUILD_VERIFIER_PROMPT,
            tools=["Read", "Grep", "Glob",
                   *mcp("sandbox_run", "sandbox_exec", "integration_run", "integration_exec", "integration_logs",
                        "list_changed_files")],
            model=model,
        ),
        "cross-project-analyst": AgentDefinition(
            description="Checks contracts between the projects changed for one requirement (APIs, schemas, "
                        "shared types, events, migrations, config) and deploy-order compatibility.",
            prompt=CROSS_PROJECT_PROMPT,
            tools=["Read", "Grep", "Glob", *mcp("list_changed_files", "get_diff", "memory_search")],
            skills=[claude_skill("cross-project-review")],
            model=model,
        ),
    }


class ClaudeAgentRunner:
    engine = "claude"

    def __init__(self, cfg: Config, auth_env: dict[str, str]) -> None:
        self.cfg = cfg
        self.auth_env = auth_env

    def build_options(self, req: AgentRequest):
        from claude_agent_sdk import ClaudeAgentOptions, HookMatcher

        stderr_log = (req.transcript_path.with_suffix(".stderr.log") if req.transcript_path else None)

        def on_stderr(line: str) -> None:
            if stderr_log:
                with stderr_log.open("a") as fh:
                    fh.write(line.rstrip("\n") + "\n")

        allowed = ["Read", "Grep", "Glob", "Agent", *req.tools.tool_names(), *(WRITE_TOOLS if req.writable else ())]
        return ClaudeAgentOptions(
            system_prompt=req.system_prompt,
            model=self.cfg.model.name,
            effort=self.cfg.model.effort,
            thinking={"type": "adaptive"},
            cwd=str(req.cwd),
            setting_sources=[],
            permission_mode="dontAsk",
            allowed_tools=allowed,
            disallowed_tools=denied_tools(req.writable),
            mcp_servers={SERVER_NAME: req.tools.build_server()},
            agents=subagents(self.cfg, req.tools),
            plugins=[{"type": "local", "path": str(KIT_DIR)}],
            skills=[claude_skill(s) for s in REVIEW_SKILLS],
            hooks={"PreToolUse": [HookMatcher(matcher=None, hooks=[path_guard(req.cwd, writable=req.writable)])]},
            max_turns=self.cfg.model.max_turns,
            max_budget_usd=req.max_budget_usd,
            output_format={"type": "json_schema", "schema": req.output_schema},
            resume=req.resume,
            env={
                **self.auth_env,
                "CLAUDE_CONFIG_DIR": claude_home(self.cfg),
                # Load the review tools up front instead of behind ToolSearch:
                # there are only a few, and subagents need them on their first turn.
                "ENABLE_TOOL_SEARCH": "false",
                # Only the three review subagents; no general-purpose agent with inherited tools.
                "CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS": "1",
                "CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH": "1",
                "CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS": str(self.cfg.model.max_concurrent_subagents),
            },
            stderr=on_stderr,
        )

    async def run(self, req: AgentRequest) -> AgentResult:
        try:
            return await self._run_once(req)
        except Exception as exc:  # noqa: BLE001 - resume failures surface as generic SDK errors
            if not req.resume:
                raise
            log.warning("resuming session %s failed (%s); starting a fresh session", req.resume, exc)
            req.resume = None
            return await self._run_once(req)

    async def _run_once(self, req: AgentRequest) -> AgentResult:
        from claude_agent_sdk import AssistantMessage, ResultMessage, TextBlock, ToolUseBlock, query

        options = self.build_options(req)
        coverage = req.coverage
        if coverage is not None:
            coverage.watch("claude")
        result: ResultMessage | None = None
        last_text = ""
        transcript = req.transcript_path.open("a") if req.transcript_path else None
        failure: Exception | None = None
        try:
            async for message in query(prompt=req.prompt, options=options):
                if isinstance(message, AssistantMessage):
                    for block in message.content:
                        if isinstance(block, TextBlock):
                            last_text = block.text
                            req.log("claude", "text", block.text)
                        if isinstance(block, ToolUseBlock):
                            req.log("claude", "tool", describe_tool(block.name, block.input))
                            if coverage is not None and block.name == "Read":
                                coverage.opened(str(block.input.get("file_path") or ""), cwd=req.cwd)
                            if transcript:
                                transcript.write(json.dumps({
                                    "tool": block.name, "input": block.input,
                                    "subagent": message.parent_tool_use_id,
                                }, default=str) + "\n")
                elif isinstance(message, ResultMessage):
                    result = message
        except Exception as exc:  # noqa: BLE001 - query() raises after yielding an error result
            failure = exc
        finally:
            if transcript:
                transcript.close()

        if result is None:
            if failure is not None:
                raise failure
            raise RuntimeError("the agent ended without a result message")

        structured = result.structured_output if isinstance(result.structured_output, dict) else None
        errors = list(result.errors or [])
        if failure is not None:
            errors.append(str(failure))
        ok = (not result.is_error) and structured is not None
        usd = SessionCosts(Path(claude_home(self.cfg))).charge(
            req.resume, result.session_id, float(result.total_cost_usd or 0.0))
        if result.subtype == "error_max_budget_usd":
            # Claude Code says "Reached maximum budget ($x)", which reads as the
            # round's budget; x is this step's share of it.
            errors = [f"Claude's {req.stage} step reached its cap of ${req.max_budget_usd:.2f} "
                      f"and stopped after ${usd:.2f}"]
        tokens = result.usage or {}
        use = meter.priced(self.cfg, engine="claude", model=self.cfg.model.name,
                           input_tokens=int(tokens.get("input_tokens") or 0),
                           cached_input_tokens=int(tokens.get("cache_read_input_tokens") or 0),
                           cache_write_tokens=int(tokens.get("cache_creation_input_tokens") or 0),
                           output_tokens=int(tokens.get("output_tokens") or 0), usd=usd)
        return AgentResult(
            ok=ok,
            subtype=result.subtype,
            structured=structured,
            text=result.result or last_text,
            session_id=result.session_id,
            cost_usd=meter.budgeted([use]),
            uses=[use.as_dict()],
            usage=result.usage,
            model_usage=_jsonable(result.model_usage),
            num_turns=result.num_turns,
            duration_ms=result.duration_ms,
            errors=errors,
        )


def describe_tool(name: str, tool_input: Any) -> str:
    """One line for the app's progress view: the tool and its main argument."""
    args = tool_input if isinstance(tool_input, dict) else {}
    for key in ("file_path", "pattern", "path", "step", "command", "query", "subagent_type", "skill", "project"):
        if args.get(key):
            return f"{name.removeprefix(f'mcp__{SERVER_NAME}__')} {args[key]}"
    return name.removeprefix(f"mcp__{SERVER_NAME}__")


def _jsonable(value: Any) -> Any:
    try:
        json.dumps(value)
        return value
    except TypeError:
        return json.loads(json.dumps(value, default=lambda o: getattr(o, "__dict__", str(o))))


def make_runner(cfg: Config) -> AgentRunner:
    from .auth import prepare_auth

    return ClaudeAgentRunner(cfg, prepare_auth(cfg.auth, os.environ))


class SessionCosts:
    """What each Claude session had cost when it last ended.

    Claude Code restores a session's cost when it is resumed, so a turn's
    total_cost_usd includes every earlier turn of the session. The ledger
    wants what this turn cost: the total less what the resumed session had
    cost before."""

    def __init__(self, home: Path) -> None:
        self.path = home / "review-agent-session-costs.json"

    def _read(self) -> dict[str, float]:
        try:
            data = json.loads(self.path.read_text())
            return {str(k): float(v) for k, v in data.items()} if isinstance(data, dict) else {}
        except (OSError, ValueError):
            return {}

    def charge(self, resumed: str | None, session_id: str | None, total: float) -> float:
        known = self._read()
        before = known.get(resumed, 0.0) if resumed else 0.0
        cost = total - before if total >= before else total
        if session_id:
            known[session_id] = total
            tmp = self.path.with_suffix(".tmp")
            tmp.write_text(json.dumps(known))
            os.replace(tmp, self.path)
        return round(cost, 6)


def claude_home(cfg: Config) -> str:
    home = Path(cfg.model.home)
    home.mkdir(mode=0o700, parents=True, exist_ok=True)
    return str(home)


def claude_bin() -> str:
    """The Claude Code CLI bundled with the Agent SDK, the one reviews run."""
    import claude_agent_sdk

    bundled = Path(claude_agent_sdk.__file__).parent / "_bundled" / "claude"
    if not bundled.is_file():
        raise FileNotFoundError(f"the Claude Agent SDK has no bundled Claude Code at {bundled}")
    return str(bundled)
