"""Check severe findings one at a time before they are published.

The panel's reviewers report findings from one pass over the whole change,
and a confident-sounding finding can still be wrong. So each new blocker or
major finding of the PR under review gets a turn of its own after the panel:
a fresh Claude session that sees only that finding, reads the code at the
location and tries to reproduce the problem by running it (a focused test
with sandbox_exec, or a request against the started services with
integration_exec).

* confirmed: published, with the evidence and the reproduction;
* refuted: dropped, and listed in the report with the evidence;
* unverified: published, marked as not reproduced.

With verify.models, checkers have read every finding before; this step then
adds what they cannot do, which is to run the code.

The sessions are fresh on purpose: a verifier that inherited the reviewer's
reasoning would tend to confirm what it was told. Claude runs them because
it holds the sandbox tools; Codex's sandbox is read-only. The checkouts are
reset before each check, so files one check writes do not leak into the next.
"""

from __future__ import annotations

import asyncio
import json
from collections.abc import Callable
from dataclasses import dataclass, field, replace
from typing import Any

from .config import SEVERITIES, VerifyConfig
from .prompts import VERIFY_SCHEMA, build_verify_prompt, verifier_system_prompt
from .runner import AgentRequest, AgentResult, AgentRunner

# Below this a check cannot read the code and run anything; skip it.
MIN_CHECK_USD = 0.15
RUN_TOOLS = ("sandbox_run", "sandbox_exec", "integration_run", "integration_exec", "integration_logs")


@dataclass
class VerifyOutcome:
    findings: list[dict[str, Any]]           # what to publish; checked ones carry "verification"
    dropped: list[dict[str, Any]] = field(default_factory=list)
    results: list[AgentResult] = field(default_factory=list)
    checked: int = 0

    @property
    def cost_usd(self) -> float:
        return sum(r.cost_usd for r in self.results)


def select(findings: list[dict[str, Any]], cfg: VerifyConfig, *, project: str,
           skip: Callable[[dict[str, Any]], bool] = lambda f: False) -> list[int]:
    """Indexes of the findings to check, most severe first."""
    if not cfg.enabled:
        return []
    picked = [i for i, f in enumerate(findings)
              if f.get("project") == project and not f.get("existing_id")
              and f.get("severity") in cfg.severities and not skip(f)]
    picked.sort(key=lambda i: SEVERITIES.index(findings[i]["severity"]))
    return picked[:cfg.max_findings]


async def verify(runner: AgentRunner, findings: list[dict[str, Any]], picked: list[int], *,
                 base: AgentRequest, budget_usd: float, review_key: str, language: str,
                 reset: Callable[[], None], max_usd: float = 0.0, needs_tools: bool = False) -> VerifyOutcome:
    """Check the picked findings in order; base supplies cwd, tools and logging."""
    findings = [dict(f) for f in findings]
    outcome = VerifyOutcome(findings=findings)
    refuted: set[int] = set()
    remaining = budget_usd
    run_tools = [f"mcp__review__{name}" for name, *_ in base.tools.tool_specs() if name in RUN_TOOLS]
    stopped = ""
    for n, i in enumerate(picked, start=1):
        finding = findings[i]
        if stopped:
            finding["verification"] = _note("unverified", stopped)
            continue
        share = remaining / (len(picked) - n + 1)
        if max_usd:
            share = min(share, max_usd)
        if share < MIN_CHECK_USD:
            finding["verification"] = _note("unverified", "Not checked: the round's budget was spent.")
            continue
        base.log("verify", "stage", f"checking {n}/{len(picked)}: {finding['title']}")
        await asyncio.to_thread(reset)
        req = replace(
            base, stage="verify", output_schema=VERIFY_SCHEMA, resume=None, max_budget_usd=share,
            groups=[], needs_tools=needs_tools,
            system_prompt=verifier_system_prompt(language=language),
            prompt=build_verify_prompt(finding, review_key=review_key, tools=run_tools, language=language),
            transcript_path=base.transcript_path.with_name(f"verify-{n}.jsonl") if base.transcript_path else None,
        )
        try:
            result = await runner.run(req)
        except Exception as exc:  # noqa: BLE001 - a failed check leaves the finding unverified
            base.log("verify", "error", f"{type(exc).__name__}: {exc}")
            finding["verification"] = _note("unverified", f"The check failed: {type(exc).__name__}: {exc}")
            continue
        outcome.results.append(result)
        outcome.checked += 1
        remaining = max(0.0, remaining - result.cost_usd)
        if not (result.ok and result.structured):
            error = "; ".join(result.errors) or result.subtype
            base.log("verify", "error", f"check did not finish: {error}")
            finding["verification"] = _note("unverified", f"The check did not finish: {error}")
            if result.subtype == "error_no_budget":   # the next one would fare no better
                stopped = f"Not checked: {error}"
            continue
        verdict = result.structured.get("verdict", "unverified")
        evidence = str(result.structured.get("evidence", "")).strip()
        reproduction = str(result.structured.get("reproduction", "")).strip()
        base.log("verify", "stage", f"{verdict}: {finding['title']}")
        if verdict == "refuted":
            refuted.add(i)
            outcome.dropped.append({**finding, "refuted_by": "verification",
                                    "evidence": evidence + (f"\n\n{reproduction}" if reproduction else "")})
        else:
            finding["verification"] = _note(verdict, evidence, reproduction)
    outcome.findings = [f for i, f in enumerate(findings) if i not in refuted]
    return outcome


def _note(verdict: str, evidence: str, reproduction: str = "") -> str:
    return json.dumps({"verdict": verdict, "evidence": evidence, "reproduction": reproduction},
                      ensure_ascii=False)


def parse_note(text: str | None) -> dict[str, str] | None:
    if not text:
        return None
    try:
        value = json.loads(text)
    except ValueError:
        return None
    return value if isinstance(value, dict) else None
