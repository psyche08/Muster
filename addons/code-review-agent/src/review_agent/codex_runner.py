"""Running a review turn with OpenAI Codex (the `openai-codex` Python SDK).

Codex is the second, independent reviewer of a round. It is locked down for
untrusted code in its own way:

* the read-only sandbox: shell commands can read and search, but cannot write
  or reach the network, and approvals for anything more are denied;
* web search is off, and shell commands get only a core set of environment
  variables, so credentials in this process are not visible to them;
* project instruction files are not loaded (`project_doc_max_bytes=0`), so an
  AGENTS.md in a PR cannot steer the review; the review kit's skills are
  attached to each review turn instead;
* Codex runs with its own home (codex.home, CODEX_HOME): the operator's
  ~/.codex settings, MCP servers, skills, hooks and global instructions are
  not loaded, so they cannot widen what a review can do.

The read-only sandbox can still read files outside the workspace. Reports are
redacted before they are published (see report.redact), and untrusted
repositories should be reviewed on a machine without other secrets.

Codex signs in once into that home (`review-agent codex-login`, with a
ChatGPT plan or an API key). With auth.mode = "gateway" it needs no sign-in:
it gets a model provider of its own for the gateway's Responses API
(gateway_overrides). Token usage is turned into an estimated cost with the
prices in [codex], which stay 0 for a plan.
"""

from __future__ import annotations

import asyncio
import json
from pathlib import Path
from typing import Any

from .auth import gateway_key
from .config import Config
from .kit import REVIEW_SKILLS, skill_file
from .runner import AgentRequest, AgentResult

CONFIG_OVERRIDES = (
    'web_search="disabled"',
    "project_doc_max_bytes=0",
    'shell_environment_policy.inherit="core"',
)
# The model provider Codex uses with auth.mode = "gateway".
GATEWAY_PROVIDER = "review_gateway"


class CodexRunner:
    engine = "codex"

    def __init__(self, cfg: Config) -> None:
        self.cfg = cfg

    async def run(self, req: AgentRequest) -> AgentResult:
        try:
            return await asyncio.wait_for(self._run(req), timeout=self.cfg.codex.timeout_s)
        except asyncio.TimeoutError:
            return AgentResult(ok=False, subtype="timeout", structured=None, text="", session_id=req.resume,
                               cost_usd=0.0, errors=[f"Codex did not finish within {self.cfg.codex.timeout_s}s"])

    async def _run(self, req: AgentRequest) -> AgentResult:
        from openai_codex import ApprovalMode, AsyncCodex, Sandbox, SkillInput, TextInput
        from openai_codex import CodexConfig as SdkConfig

        gateway, gateway_env = gateway_overrides(self.cfg)
        sdk_config = SdkConfig(codex_bin=self.cfg.codex.codex_bin or None,
                               config_overrides=CONFIG_OVERRIDES + gateway,
                               env={"CODEX_HOME": codex_home(self.cfg), **gateway_env})
        model = self.cfg.codex.model or None
        async with AsyncCodex(sdk_config) as codex:
            thread_options = {"cwd": str(req.cwd), "sandbox": Sandbox.read_only,
                              "approval_mode": ApprovalMode.deny_all, "model": model,
                              "developer_instructions": req.system_prompt}
            if req.resume:
                thread = await codex.thread_resume(req.resume, **thread_options)
            else:
                thread = await codex.thread_start(**thread_options)
            inputs: list[Any] = [TextInput(req.prompt)]
            if req.stage == "review":
                inputs += [SkillInput(name, str(skill_file(name))) for name in REVIEW_SKILLS]
            turn = await thread.turn(inputs, output_schema=req.output_schema, effort=self.cfg.codex.effort)
            final, usage, error = await self._follow(turn, req)
        structured = _parse_json(final)
        errors = [error] if error else []
        if final and structured is None:
            errors.append("the final answer is not JSON matching the output schema")
        return AgentResult(
            ok=error is None and structured is not None, subtype="success" if error is None else "error",
            structured=structured, text=final or "", session_id=thread.id, cost_usd=self._cost(usage),
            usage=usage, errors=errors,
        )

    async def _follow(self, turn: Any, req: AgentRequest) -> tuple[str | None, dict[str, Any] | None, str | None]:
        """Read the turn's events: log progress, keep the final answer and usage."""
        from openai_codex.types import ThreadTokenUsageUpdatedNotification, TurnCompletedNotification, TurnStatus

        final: str | None = None
        usage: dict[str, Any] | None = None
        error: str | None = None
        async for event in turn.stream():
            payload = event.payload
            if isinstance(payload, ThreadTokenUsageUpdatedNotification):
                usage = payload.token_usage.total.model_dump()
            elif isinstance(payload, TurnCompletedNotification):
                if payload.turn.status == TurnStatus.failed:
                    error = (payload.turn.error.message if payload.turn.error else "") or "Codex turn failed"
            elif event.method == "item/completed":
                item = getattr(payload.item, "root", payload.item)
                kind = type(item).__name__
                if kind == "CommandExecutionThreadItem":
                    req.log("codex", "tool", f"$ {item.command}")
                elif kind == "AgentMessageThreadItem":
                    phase = getattr(item.phase, "value", item.phase)
                    if phase in (None, "final_answer"):
                        final = item.text
                    if phase != "final_answer":
                        req.log("codex", "text", item.text)
        return final, usage, error

    def _cost(self, usage: dict[str, Any] | None) -> float:
        if not usage:
            return 0.0
        prices = self.cfg.codex
        cached = usage.get("cached_input_tokens", 0)
        fresh = max(usage.get("input_tokens", 0) - cached, 0)
        return (fresh * prices.input_usd_per_mtok + cached * prices.cached_input_usd_per_mtok
                + usage.get("output_tokens", 0) * prices.output_usd_per_mtok) / 1_000_000


def gateway_overrides(cfg: Config) -> tuple[tuple[str, ...], dict[str, str]]:
    """With auth.mode = "gateway": Codex's settings for the gateway's Responses
    API, and the environment that carries the gateway's key, if it has one."""
    if cfg.auth.mode != "gateway":
        return (), {}
    provider = f"model_providers.{GATEWAY_PROVIDER}"
    overrides = (
        f'model_provider="{GATEWAY_PROVIDER}"',
        f'{provider}.name="Review gateway"',
        f"{provider}.base_url={json.dumps(cfg.auth.gateway_url + '/v1')}",
        f'{provider}.wire_api="responses"',
    )
    key = gateway_key(cfg.auth)
    if not key:
        return overrides, {}
    env_name = cfg.auth.gateway_key_env
    return (*overrides, f"{provider}.env_key={json.dumps(env_name)}"), {env_name: key}


def codex_home(cfg: Config) -> str:
    home = Path(cfg.codex.home)
    home.mkdir(mode=0o700, parents=True, exist_ok=True)
    return str(home)


def codex_bin(cfg: Config) -> str:
    """The Codex CLI the SDK runs: codex.codex_bin, else the one from openai-codex-cli-bin."""
    if cfg.codex.codex_bin:
        return cfg.codex.codex_bin
    from codex_cli_bin import bundled_codex_path

    return str(bundled_codex_path())


def _parse_json(text: str | None) -> dict[str, Any] | None:
    if not text:
        return None
    try:
        value = json.loads(text)
    except json.JSONDecodeError:
        return None
    return value if isinstance(value, dict) else None
