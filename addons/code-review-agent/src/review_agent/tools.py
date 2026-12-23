"""The review's own tools, served to the agent as an in-process MCP server.

Each round builds a fresh ReviewTools bound to that round's worktrees, so a
tool can only reach the projects in scope.
"""

from __future__ import annotations

import asyncio
import json
import subprocess
from pathlib import Path
from typing import Any

from .config import IntegrationConfig
from .context import ProjectScope
from .coverage import Coverage
from .memory import KINDS, MemoryStore
from .sandbox import RunResult, Sandbox, SandboxError
from .workspace import Workspaces

SERVER_NAME = "review"
# Memory kinds the agent may propose; false positives come only from people.
AGENT_KINDS = ("convention", "pattern", "hotspot", "contract", "decision", "note")


def _text(text: str, *, error: bool = False) -> dict[str, Any]:
    result: dict[str, Any] = {"content": [{"type": "text", "text": text}]}
    if error:
        result["is_error"] = True
    return result


class ReviewTools:
    def __init__(
        self,
        *,
        memory: MemoryStore,
        memory_policy: str,
        sandbox: Sandbox,
        workspaces: Workspaces,
        scopes: dict[str, ProjectScope],
        integrations: dict[str, IntegrationConfig],
        log_dir: Path,
        requirement: str | None,
        compose_project: str,
        allow_exec: bool,
    ) -> None:
        self.memory = memory
        self.memory_policy = memory_policy
        self.sandbox = sandbox
        self.workspaces = workspaces
        self.scopes = scopes
        self.integrations = integrations
        self.log_dir = log_dir
        self.requirement = requirement
        self.compose_project = compose_project
        self.allow_exec = allow_exec
        self.runs: list[RunResult] = []
        self.proposed_memories: list[int] = []
        self._setup_locks: dict[str, asyncio.Lock] = {p: asyncio.Lock() for p in scopes}
        self._setup_done: dict[str, list[RunResult]] = {}
        self._exec_count = 0
        # Set for a review round: records which changed files the reviewers open.
        self.coverage: Coverage | None = None
        # Started integration environments: profile name -> result of `compose up`.
        self._envs: dict[str, RunResult] = {}
        self._env_locks: dict[str, asyncio.Lock] = {n: asyncio.Lock() for n in self.env_profiles}

    @property
    def env_profiles(self) -> list[str]:
        """Profiles reviewers can start and run their own commands in."""
        if not self.allow_exec:
            return []
        return sorted(n for n, p in self.integrations.items() if p.probe_service)

    @property
    def env_project(self) -> str:
        # Separate from integration_run's compose project, which it tears down after each run.
        return f"{self.compose_project}-env"

    # ---- helpers ----------------------------------------------------------------

    def _scope(self, args: dict[str, Any]) -> ProjectScope:
        name = str(args.get("project", ""))
        if name not in self.scopes:
            raise KeyError(f"project {name!r} is not in this review; in scope: {sorted(self.scopes)}")
        return self.scopes[name]

    async def _ensure_setup(self, scope: ProjectScope) -> list[RunResult]:
        async with self._setup_locks[scope.project]:
            if scope.project not in self._setup_done:
                results = await asyncio.to_thread(
                    self.sandbox.setup, scope.project, scope.worktree, log_dir=self.log_dir
                )
                self.runs.extend(results)
                self._setup_done[scope.project] = results
            return self._setup_done[scope.project]

    # ---- memory -----------------------------------------------------------------

    async def memory_search(self, args: dict[str, Any]) -> dict[str, Any]:
        projects = [args["project"]] if args.get("project") else list(self.scopes)
        kinds = [k for k in (args.get("kinds") or []) if k in KINDS]
        limit = max(1, min(int(args.get("limit") or 8), 30))
        found = self.memory.search(str(args.get("query", "")), projects=projects, requirement=self.requirement,
                                   kinds=kinds, limit=limit)
        if not found:
            return _text("No matching memories.")
        return _text("\n".join(m.render() for m in found))

    async def memory_propose(self, args: dict[str, Any]) -> dict[str, Any]:
        project = args.get("project") or None
        if project is not None and project not in self.scopes:
            return _text(f"project {project!r} is not in this review", error=True)
        kind = str(args.get("kind", "note"))
        if kind not in AGENT_KINDS:
            return _text(f"kind must be one of {', '.join(AGENT_KINDS)}", error=True)
        status = "active" if self.memory_policy == "auto" else "pending"
        try:
            mid = self.memory.add(str(args.get("content", "")), kind=kind, project=project,
                                  requirement=self.requirement if kind in ("contract", "decision") else None,
                                  source="agent", status=status, confidence=0.5)
        except ValueError as exc:
            return _text(str(exc), error=True)
        self.proposed_memories.append(mid)
        return _text(f"Saved memory M{mid} as {status}.")

    # ---- changes ----------------------------------------------------------------

    async def list_changed_files(self, args: dict[str, Any]) -> dict[str, Any]:
        try:
            scope = self._scope(args)
        except KeyError as exc:
            return _text(str(exc), error=True)
        ch = scope.changes
        if ch is None:
            return _text(f"{scope.project} is checked out at its default branch as context; it has no PR changes.")
        incremental = args.get("scope") == "incremental"
        if incremental and ch.incremental_files is None:
            return _text("No earlier round to compare with; use scope=full.")
        files = ch.incremental_files if incremental else ch.files
        return _text("\n".join(f"{s}\t{p}" for s, p in files) or "(no changes)")

    async def get_diff(self, args: dict[str, Any]) -> dict[str, Any]:
        try:
            scope = self._scope(args)
        except KeyError as exc:
            return _text(str(exc), error=True)
        ch = scope.changes
        if ch is None:
            return _text(f"{scope.project} is checked out at its default branch as context; it has no PR changes.")
        if args.get("scope") == "incremental":
            if ch.incremental_files is None or not ch.previous_head:
                return _text("No incremental range for this round; use scope=full.", error=True)
            a = ch.previous_head
        else:
            a = ch.base_sha
        max_chars = max(2000, min(int(args.get("max_chars") or 40000), 150000))
        path = args.get("path") or None
        diff = await asyncio.to_thread(self.workspaces.diff, scope.project, a, ch.head_sha,
                                       path=path, max_chars=max_chars)
        if self.coverage is not None and scope.role == "primary":
            self.coverage.showed_diff(diff)
        return _text(diff or "(empty diff)")

    # ---- sandbox ----------------------------------------------------------------

    async def sandbox_run(self, args: dict[str, Any]) -> dict[str, Any]:
        try:
            scope = self._scope(args)
        except KeyError as exc:
            return _text(str(exc), error=True)
        step = str(args.get("step", ""))
        if step not in scope.steps:
            return _text(f"{scope.project} has no step {step!r}; steps: {list(scope.steps)}", error=True)
        try:
            setup = await self._ensure_setup(scope)
            if setup and not setup[-1].passed:
                return _text("Setup failed, so the step was not run.\n" + setup[-1].render(), error=True)
            result = await asyncio.to_thread(self.sandbox.run_step, scope.project, scope.worktree, step,
                                             log_dir=self.log_dir)
        except SandboxError as exc:
            return _text(f"sandbox error: {exc}", error=True)
        self.runs.append(result)
        return _text(result.render())

    async def sandbox_exec(self, args: dict[str, Any]) -> dict[str, Any]:
        if not self.allow_exec:
            return _text("sandbox_exec is disabled by the operator; use sandbox_run.", error=True)
        try:
            scope = self._scope(args)
        except KeyError as exc:
            return _text(str(exc), error=True)
        command = str(args.get("command", "")).strip()
        if not command:
            return _text("command is empty", error=True)
        timeout = max(10, min(int(args.get("timeout_s") or 600), self.sandbox.cfg.timeout_s))
        self._exec_count += 1
        try:
            setup = await self._ensure_setup(scope)
            if setup and not setup[-1].passed:
                return _text("Setup failed, so the command was not run.\n" + setup[-1].render(), error=True)
            result = await asyncio.to_thread(
                self.sandbox.run, scope.project, scope.worktree, command,
                log_path=self.log_dir / f"{scope.project}-exec-{self._exec_count}.log",
                label=f"{scope.project}:exec[{self._exec_count}]", timeout_s=timeout,
            )
        except SandboxError as exc:
            return _text(f"sandbox error: {exc}", error=True)
        self.runs.append(result)
        return _text(result.render())

    async def integration_run(self, args: dict[str, Any]) -> dict[str, Any]:
        name = str(args.get("profile", ""))
        profile = self.integrations.get(name)
        if profile is None:
            return _text(f"unknown integration profile {name!r}; available: {sorted(self.integrations)}",
                         error=True)
        worktrees = {p: s.worktree for p, s in self.scopes.items()}
        try:
            result = await asyncio.to_thread(self.sandbox.integration, profile, worktrees,
                                             project_name=self.compose_project, log_dir=self.log_dir)
        except SandboxError as exc:
            return _text(f"sandbox error: {exc}", error=True)
        self.runs.append(result)
        return _text(result.render())

    async def _ensure_env(self, name: str) -> RunResult:
        async with self._env_locks[name]:
            if name not in self._envs:
                worktrees = {p: s.worktree for p, s in self.scopes.items()}
                try:
                    result = await asyncio.to_thread(self.sandbox.integration_up, self.integrations[name],
                                                     worktrees, project_name=self.env_project,
                                                     log_dir=self.log_dir)
                except SandboxError as exc:
                    result = RunResult(label=f"env:{name}:up", command="compose up --detach --wait", exit_code=-1,
                                       duration_s=0.0, timed_out=False, output_tail=str(exc), log_path="",
                                       backend=self.sandbox.cfg.backend)
                self.runs.append(result)
                self._envs[name] = result
            return self._envs[name]

    def _env_profile(self, args: dict[str, Any]) -> str:
        name = str(args.get("profile", ""))
        if name not in self.env_profiles:
            raise KeyError(f"no integration environment {name!r}; available: {self.env_profiles}")
        return name

    async def integration_exec(self, args: dict[str, Any]) -> dict[str, Any]:
        try:
            name = self._env_profile(args)
        except KeyError as exc:
            return _text(str(exc), error=True)
        command = str(args.get("command", "")).strip()
        if not command:
            return _text("command is empty", error=True)
        up = await self._ensure_env(name)
        if not up.passed:
            return _text("The environment did not start, so the command was not run.\n" + up.render(), error=True)
        timeout = max(10, min(int(args.get("timeout_s") or 300), self.sandbox.cfg.timeout_s))
        self._exec_count += 1
        worktrees = {p: s.worktree for p, s in self.scopes.items()}
        try:
            result = await asyncio.to_thread(
                self.sandbox.integration_exec, self.integrations[name], worktrees, command,
                project_name=self.env_project, log_path=self.log_dir / f"env-{name}-exec-{self._exec_count}.log",
                label=f"env:{name}:exec[{self._exec_count}]", timeout_s=timeout,
            )
        except SandboxError as exc:
            return _text(f"sandbox error: {exc}", error=True)
        self.runs.append(result)
        return _text(result.render())

    async def integration_logs(self, args: dict[str, Any]) -> dict[str, Any]:
        try:
            name = self._env_profile(args)
        except KeyError as exc:
            return _text(str(exc), error=True)
        up = await self._ensure_env(name)
        if not up.passed:
            return _text("The environment did not start.\n" + up.render(), error=True)
        service = str(args.get("service", ""))
        tail = max(10, min(int(args.get("tail") or 200), 2000))
        self._exec_count += 1
        worktrees = {p: s.worktree for p, s in self.scopes.items()}
        try:
            result = await asyncio.to_thread(
                self.sandbox.integration_logs, self.integrations[name], worktrees, service,
                project_name=self.env_project, log_path=self.log_dir / f"env-{name}-logs-{self._exec_count}.log",
                tail=tail,
            )
        except SandboxError as exc:
            return _text(f"sandbox error: {exc}", error=True)
        return _text(result.render())

    async def close(self) -> None:
        """Stop the integration environments this round started."""
        worktrees = {p: s.worktree for p, s in self.scopes.items()}
        for name in list(self._envs):
            try:
                await asyncio.to_thread(self.sandbox.integration_down, self.integrations[name], worktrees,
                                        project_name=self.env_project)
            except (SandboxError, OSError, subprocess.SubprocessError):
                pass
            del self._envs[name]

    # ---- MCP server -------------------------------------------------------------

    def tool_specs(self) -> list[tuple[str, str, dict[str, Any], Any, bool]]:
        """(name, description, JSON schema, handler, read_only)."""
        project = {"type": "string", "enum": sorted(self.scopes)}
        scope = {"type": "string", "enum": ["full", "incremental"]}
        specs: list[tuple[str, str, dict[str, Any], Any, bool]] = [
            ("list_changed_files", "List files changed in a project's PR, against the base (full) or since the "
             "last reviewed round (incremental).",
             {"type": "object", "properties": {"project": project, "scope": scope}, "required": ["project"]},
             self.list_changed_files, True),
            ("get_diff", "Unified diff of a project's PR, against the base (full) or since the last reviewed "
             "round (incremental). Pass path to diff one file; large diffs are truncated to max_chars.",
             {"type": "object", "properties": {"project": project, "scope": scope, "path": {"type": "string"},
                                               "max_chars": {"type": "integer"}}, "required": ["project"]},
             self.get_diff, True),
            ("memory_search", "Search the team's review memory: conventions, recurring pitfalls, known false "
             "positives, decisions and cross-project contracts.",
             {"type": "object", "properties": {
                 "query": {"type": "string"}, "project": {"type": "string"},
                 "kinds": {"type": "array", "items": {"type": "string", "enum": list(KINDS)}},
                 "limit": {"type": "integer"}}, "required": ["query"]},
             self.memory_search, True),
            ("sandbox_run", "Run one of a project's configured steps (for example build, test, lint) "
             f"{self._where()} at the PR head. Setup commands run first, once per round.",
             {"type": "object", "properties": {"project": project, "step": {"type": "string"}},
              "required": ["project", "step"]},
             self.sandbox_run, False),
        ]
        if self.allow_exec:
            specs.append(
                ("sandbox_exec", f"Run a shell command {self._where()} at the PR head, for targeted "
                 "follow-up such as one failing test.",
                 {"type": "object", "properties": {"project": project, "command": {"type": "string"},
                                                   "timeout_s": {"type": "integer"}},
                  "required": ["project", "command"]},
                 self.sandbox_exec, False))
        if self.integrations:
            specs.append(
                ("integration_run", "Bring the projects up together with Docker Compose and run the profile's "
                 "integration test service.",
                 {"type": "object", "properties": {"profile": {"type": "string", "enum": sorted(self.integrations)}},
                  "required": ["profile"]},
                 self.integration_run, False))
        if self.env_profiles:
            env = {"type": "string", "enum": self.env_profiles}
            specs.append(
                ("integration_exec", "Run a shell command in the probe service of a running integration "
                 "environment (all projects of the profile started together at the PR heads), to reproduce a "
                 "problem by actually running it: send a request, call an API, query the database. The "
                 "environment starts on first use and stays up for this round.",
                 {"type": "object", "properties": {"profile": env, "command": {"type": "string"},
                                                   "timeout_s": {"type": "integer"}},
                  "required": ["profile", "command"]},
                 self.integration_exec, False))
            specs.append(
                ("integration_logs", "Recent log lines of one service of a running integration environment.",
                 {"type": "object", "properties": {"profile": env, "service": {"type": "string"},
                                                   "tail": {"type": "integer"}},
                  "required": ["profile", "service"]},
                 self.integration_logs, False))
        if self.memory_policy != "off":
            specs.append(
                ("memory_propose", "Propose a durable memory about a project (convention, recurring pitfall, "
                 "hotspot, cross-project contract). A person may need to approve it.",
                 {"type": "object", "properties": {
                     "project": {"type": "string"}, "content": {"type": "string"},
                     "kind": {"type": "string", "enum": list(AGENT_KINDS)}},
                  "required": ["content", "kind"]},
                 self.memory_propose, False))
        return specs

    def _where(self) -> str:
        if self.sandbox.cfg.backend == "docker":
            return f"in the project's isolated container (network: {self.sandbox.cfg.network})"
        return "in the project's checkout on the reviewer's machine (not isolated)"

    def tool_names(self) -> list[str]:
        return [f"mcp__{SERVER_NAME}__{name}" for name, *_ in self.tool_specs()]

    def build_server(self):
        from claude_agent_sdk import ToolAnnotations, create_sdk_mcp_server, tool

        tools = []
        for name, description, schema, handler, read_only in self.tool_specs():
            annotations = ToolAnnotations(readOnlyHint=read_only, destructiveHint=False, openWorldHint=False)
            tools.append(tool(name, description, schema, annotations=annotations)(handler))
        return create_sdk_mcp_server(SERVER_NAME, version="1.0.0", tools=tools)

    def runs_json(self) -> str:
        return json.dumps([r.as_dict() for r in self.runs], indent=2)
