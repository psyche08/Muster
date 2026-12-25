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
from . import meter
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

    def __init__(self, cfg: Config, *, model: str | None = None, name: str = "codex") -> None:
        self.cfg = cfg
        self.name = name  # how its activity is labeled
        # One of codex.models when several review; else codex.model.
        self.model = cfg.codex.model if model is None else model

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
        model = self.model or None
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
            structured, problems = self._check(final, req)
            if error is None and final and (structured is None or problems):
                # A model behind a gateway may not hold to the output schema
                # (seen with catpaw-cli/gemini-4-neon on 2026-12-21: findings
                # without "project", "description" for "detail"). Ask once more
                # in the same thread; a second miss fails this engine only.
                why = "; ".join(problems[:10]) or "the answer is not a JSON object"
                req.log(self.name, "error", f"answer does not match the output schema ({why}); asking again")
                turn = await thread.turn([TextInput(repair_prompt(why, req.output_schema))], output_schema=req.output_schema,
                                         effort=self.cfg.codex.effort)
                final, more, error = await self._follow(turn, req)
                usage = _add_usage(usage, more)
                structured, problems = self._check(final, req)
        errors = [error] if error else []
        if final and structured is None:
            errors.append("the final answer is not JSON matching the output schema")
        elif problems:
            errors.append("the final answer does not match the output schema: " + "; ".join(problems[:10]))
            structured = None
        tokens = usage or {}
        cached = int(tokens.get("cached_input_tokens") or 0)
        use = meter.priced(self.cfg, engine=self.name, model=self.model or self.cfg.codex.model or "codex",
                           input_tokens=max(int(tokens.get("input_tokens") or 0) - cached, 0),
                           cached_input_tokens=cached,
                           cache_write_tokens=int(tokens.get("cache_write_input_tokens") or 0),
                           output_tokens=int(tokens.get("output_tokens") or 0), usd=self._cost(usage))
        return AgentResult(
            ok=error is None and structured is not None, subtype="success" if error is None else "error",
            structured=structured, text=final or "", session_id=thread.id, cost_usd=meter.budgeted([use]),
            usage=usage, errors=errors, uses=[use.as_dict()],
        )

    def _check(self, final: str | None, req: AgentRequest) -> tuple[dict[str, Any] | None, list[str]]:
        """Parse the answer, patch the small slips a gateway model makes, and
        list what still breaks the schema."""
        structured = _parse_json(final)
        if structured is None:
            return None, []
        # An answer of another kind (a review where verdicts were asked for)
        # must not be filled up into an empty one.
        if not set(req.output_schema.get("required", [])) & set(structured):
            return structured, schema_problems(structured, req.output_schema)
        fixes: list[str] = []
        structured = normalize(structured, req.output_schema, project=req.primary_project, fixes=fixes)
        if fixes:
            req.log(self.name, "text", "patched the answer to the output schema: " + "; ".join(fixes[:10]))
        return structured, schema_problems(structured, req.output_schema)

    async def _follow(self, turn: Any, req: AgentRequest) -> tuple[str | None, dict[str, Any] | None, str | None]:
        """Read the turn's events: log progress, keep the final answer and usage."""
        from openai_codex.types import ThreadTokenUsageUpdatedNotification, TurnCompletedNotification, TurnStatus

        final: str | None = None
        usage: dict[str, Any] | None = None
        before: dict[str, Any] | None = None
        error: str | None = None
        async for event in turn.stream():
            payload = event.payload
            if isinstance(payload, ThreadTokenUsageUpdatedNotification):
                # total is the thread's, earlier turns included (a resumed
                # thread too): keep what this turn added.
                total = payload.token_usage.total.model_dump()
                if before is None:
                    last = payload.token_usage.last.model_dump()
                    before = {k: v - last.get(k, 0) for k, v in total.items() if isinstance(v, (int, float))}
                usage = {k: (v - before.get(k, 0)) if isinstance(v, (int, float)) else v for k, v in total.items()}
            elif isinstance(payload, TurnCompletedNotification):
                if payload.turn.status == TurnStatus.failed:
                    error = (payload.turn.error.message if payload.turn.error else "") or "Codex turn failed"
            elif event.method == "item/completed":
                item = getattr(payload.item, "root", payload.item)
                kind = type(item).__name__
                if kind == "CommandExecutionThreadItem":
                    req.log(self.name, "tool", f"$ {item.command}")
                    if req.coverage is not None:
                        req.coverage.watch(self.name)
                        req.coverage.ran(item.command, item.aggregated_output or "",
                                         cwd=str(getattr(item.cwd, "root", item.cwd)))
                elif kind == "AgentMessageThreadItem":
                    phase = getattr(item.phase, "value", item.phase)
                    if phase in (None, "final_answer"):
                        final = item.text
                    if phase != "final_answer":
                        req.log(self.name, "text", item.text)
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


def repair_prompt(problems: str, schema: dict[str, Any]) -> str:
    return ("Your final answer does not match the required JSON output schema: "
            f"{problems}. Reply again with only the corrected JSON object: the same content, "
            "every required field present under its exact name, and nothing else. The schema:\n"
            + json.dumps(schema, ensure_ascii=False))


# Values that claim nothing, used when an enum field is missing or holds a
# value of the model's own: a verdict of "comment" (Claude's synthesis makes
# the round's verdict), a design verdict of "n/a", a check "skipped", an
# earlier finding "still_open", a challenge "uncertain". A severity or
# category has none, so a wrong one is asked for again.
NEUTRAL = ("comment", "n/a", "skipped", "still_open", "uncertain")

# Names a model may use for a field, by the field's name in the schema.
FIELD_ALIASES = {"detail": ("description", "details", "explanation"), "suggestion": ("fix", "recommendation"),
                 "file": ("path",), "title": ("summary",)}


def normalize(value: Any, schema: dict[str, Any], *, project: str | None, fixes: list[str],
              path: str = "$") -> Any:
    """Patch an answer toward the schema where the intent is plain: a field
    under a known other name, a missing string, list or nullable field, a
    number given as a string, a string where an object's first field is a
    string (a design alternative given as text), a missing project (the PR's own), and fields
    the schema does not have, and an enum field missing or off its values
    when the field has a neutral value (NEUTRAL; a design verdict given as
    prose moves into the rationale). Anything else wrong stays, for
    schema_problems to report."""
    types = schema.get("type")
    allowed = types if isinstance(types, list) else [types]
    if isinstance(value, str) and "integer" in allowed and value.strip().isdigit():
        fixes.append(f"{path} as integer")
        return int(value)
    if value is None and "string" in allowed and "null" not in allowed:
        fixes.append(f"{path} null as \"\"")
        return ""
    if value is None and allowed == ["integer"] and path.endswith(".line"):
        fixes.append(f"{path} null as 0")
        return 0
    if isinstance(value, list) and isinstance(schema.get("items"), dict):
        return [normalize(v, schema["items"], project=project, fixes=fixes, path=f"{path}[{i}]")
                for i, v in enumerate(value)]
    if isinstance(value, str) and "object" in allowed and schema.get("properties"):
        first = next(iter(schema["properties"]))
        if "string" in str(schema["properties"][first].get("type")):
            fixes.append(f"{path} as {{{first}: ...}}")
            value = {first: value}
    if not isinstance(value, dict) or "properties" not in schema:
        return value
    props = schema["properties"]
    out = dict(value)
    for key in props:
        if key in out:
            continue
        alias = next((a for a in FIELD_ALIASES.get(key, ()) if a in out and a not in props), None)
        if alias is not None:
            out[key] = out.pop(alias)
            fixes.append(f"{path}.{alias} as {key}")
    if schema.get("additionalProperties") is False:
        for key in [k for k in out if k not in props]:
            del out[key]
            fixes.append(f"{path}.{key} dropped")
    for key, sub in props.items():
        enum = sub.get("enum")
        if not enum or key not in out or out[key] in enum:
            continue
        neutral = next((v for v in NEUTRAL if v in enum), None)
        if neutral is None:
            continue
        said = out[key]
        out[key] = neutral
        fixes.append(f"{path}.{key} {said!r} as {neutral!r}")
        if isinstance(said, str) and said.strip() and isinstance(out.get("rationale"), str):
            out["rationale"] = f"{said.strip()}\n\n{out['rationale']}".strip()
    for key in schema.get("required", []):
        if key in out:
            continue
        sub = props.get(key, {})
        kinds = sub.get("type") if isinstance(sub.get("type"), list) else [sub.get("type")]
        neutral = next((v for v in NEUTRAL if v in (sub.get("enum") or ())), None)
        if neutral is not None:
            out[key] = neutral
        elif key == "project" and project and "string" in kinds:
            out[key] = project
        elif "null" in kinds:
            out[key] = None
        elif "array" in kinds:
            out[key] = []
        elif "boolean" in kinds:
            out[key] = False
        elif key == "line":
            out[key] = 0   # a citation without its line: the quote is searched in the whole file
        elif "string" in kinds and "enum" not in sub:
            out[key] = ""
        else:
            continue
        fixes.append(f"{path}.{key} filled")
    for key, sub in props.items():
        if key in out:
            out[key] = normalize(out[key], sub, project=project, fixes=fixes, path=f"{path}.{key}")
    return out


def schema_problems(value: Any, schema: dict[str, Any], path: str = "$") -> list[str]:
    """Where value breaks the subset of JSON Schema the output schemas use:
    type, enum, required, properties, additionalProperties false, items."""
    problems: list[str] = []
    types = schema.get("type")
    if types is not None:
        allowed = types if isinstance(types, list) else [types]
        if not any(_is_type(value, t) for t in allowed):
            return [f"{path} should be {' or '.join(allowed)}"]
    if "enum" in schema and value not in schema["enum"]:
        problems.append(f"{path} should be one of {schema['enum']}")
    if isinstance(value, dict):
        props = schema.get("properties", {})
        for key in schema.get("required", []):
            if key not in value:
                problems.append(f"{path}.{key} is missing")
        if schema.get("additionalProperties") is False:
            problems += [f"{path}.{key} is not allowed" for key in value if key not in props]
        for key, sub in props.items():
            if key in value:
                problems += schema_problems(value[key], sub, f"{path}.{key}")
    if isinstance(value, list) and isinstance(schema.get("items"), dict):
        for i, item in enumerate(value):
            problems += schema_problems(item, schema["items"], f"{path}[{i}]")
    return problems


def _is_type(value: Any, name: str) -> bool:
    if name == "integer":
        return isinstance(value, int) and not isinstance(value, bool)
    if name == "number":
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    return isinstance(value, {"string": str, "boolean": bool, "null": type(None), "array": list,
                              "object": dict}[name])


def _add_usage(a: dict[str, Any] | None, b: dict[str, Any] | None) -> dict[str, Any] | None:
    if not a or not b:
        return a or b
    return {k: (a.get(k, 0) + b.get(k, 0)) if isinstance(a.get(k, 0), (int, float)) else b.get(k)
            for k in {*a, *b}}
