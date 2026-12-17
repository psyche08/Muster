"""One review round with one or two independent reviewers.

With Claude alone, the lead's review is the result. With Codex as well:

1. review: both review the same change in parallel, each in its own session
   for this PR;
2. challenge: each checks the other's findings against the code, resuming
   its own session so it keeps what it has read. A finding the other
   reviewer refutes with evidence is dropped (and listed in the report);
3. synthesis: the lead merges the rest into the final result and names, for
   each final finding, the candidates it merged. Provenance (found by both,
   confirmed by the other, or disputed) is computed from those ids here, not
   taken from the model's word.

Cross-model checking is the point of the second engine: the two models miss
different things and are wrong in different ways.
"""

from __future__ import annotations

import asyncio
from dataclasses import dataclass, field, replace
from typing import Any

from .prompts import (
    CHALLENGE_SCHEMA,
    SYNTHESIS_SCHEMA,
    build_challenge_prompt,
    build_synthesis_prompt,
)
from .runner import AgentRequest, AgentResult, AgentRunner

# Share of the round's Claude budget per turn when two engines review.
LEAD_SHARE = {"review": 0.6, "challenge": 0.15, "synthesis": 0.25}
ID_PREFIX = {"claude": "C", "codex": "X"}


@dataclass
class PanelResult:
    result: AgentResult              # the final review; findings carry "provenance"
    codex_thread_id: str | None = None
    dropped: list[dict[str, Any]] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)


class ReviewPanel:
    def __init__(self, lead: AgentRunner, second: AgentRunner | None = None, *, language: str = "English") -> None:
        self.lead = lead
        self.second = second
        self.language = language

    async def run(self, req: AgentRequest, *, codex_system_prompt: str = "",
                  codex_resume: str | None = None) -> PanelResult:
        if self.second is None:
            req.log("claude", "stage", "reviewing")
            result = await self.lead.run(req)
            _set_provenance(result, "claude")
            return PanelResult(result)

        lead_req = replace(req, max_budget_usd=req.max_budget_usd * LEAD_SHARE["review"])
        codex_req = replace(req, system_prompt=codex_system_prompt, resume=codex_resume, transcript_path=None)
        req.log("panel", "stage", "reviewing: claude and codex in parallel")
        lead, codex = await asyncio.gather(self.lead.run(lead_req), _guarded(self.second, codex_req))
        costs = [lead.cost_usd, codex.cost_usd]
        if not (lead.ok and lead.structured is not None):
            return PanelResult(_total(lead, costs), codex.session_id)
        if not (codex.ok and codex.structured is not None):
            note = f"Codex did not finish its review ({'; '.join(codex.errors) or codex.subtype}); Claude only."
            req.log("panel", "error", note)
            _set_provenance(lead, "claude")
            return PanelResult(_total(lead, costs), codex.session_id, notes=[note])

        candidates = {"claude": _number(lead.structured, "claude"), "codex": _number(codex.structured, "codex")}
        req.log("panel", "stage", f"challenging: {len(candidates['claude'])} claude and "
                                  f"{len(candidates['codex'])} codex findings")
        verdicts, lead_session, codex_session, challenge_costs = await self._challenge(
            req, lead_req, codex_req, lead.session_id, codex.session_id, candidates)
        costs += challenge_costs

        everything = candidates["claude"] + candidates["codex"]
        dropped = [c for c in everything if verdicts.get(c["_id"], {}).get("verdict") == "refuted"]
        kept = [c for c in everything if c not in dropped]

        req.log("panel", "stage", f"synthesizing: {len(kept)} findings kept, {len(dropped)} refuted")
        synth_req = replace(
            req, stage="synthesis", output_schema=SYNTHESIS_SCHEMA, resume=lead_session,
            max_budget_usd=req.max_budget_usd * LEAD_SHARE["synthesis"],
            prompt=build_synthesis_prompt(reports={"claude": lead.structured, "codex": codex.structured},
                                          candidates=kept, verdicts=verdicts, dropped=dropped,
                                          language=self.language))
        synth = await self.lead.run(synth_req)
        costs.append(synth.cost_usd)
        notes: list[str] = []
        if synth.ok and synth.structured is not None:
            final = synth
            for f in final.structured.get("findings", []):
                f["provenance"] = _provenance(f.pop("merged_from", []), everything, verdicts)
        else:
            # Fall back to the lead's own review, without what Codex refuted.
            notes.append(f"Merging the two reviews failed ({'; '.join(synth.errors) or synth.subtype}); "
                         "this is Claude's review without the findings Codex refuted.")
            req.log("panel", "error", notes[-1])
            refuted = {c["_id"] for c in dropped}
            structured = dict(lead.structured)
            structured["findings"] = []
            for c in candidates["claude"]:
                if c["_id"] not in refuted:
                    structured["findings"].append(_strip(c) | {"provenance": _provenance([c["_id"]], everything,
                                                                                         verdicts)})
            final = replace(lead, structured=structured)
        final = replace(_total(final, costs), session_id=final.session_id or lead_session)
        return PanelResult(final, codex_session, dropped=[_strip(c) | {"refuted_by": _other(c["_engine"]),
                                                                      "evidence": verdicts[c["_id"]]["evidence"]}
                                                          for c in dropped], notes=notes)

    async def _challenge(self, req: AgentRequest, lead_req: AgentRequest, codex_req: AgentRequest,
                         lead_session: str | None, codex_session: str | None,
                         candidates: dict[str, list[dict[str, Any]]]):
        """Each engine checks the other's findings; returns verdicts by candidate id."""
        jobs: dict[str, Any] = {}
        if candidates["codex"]:
            jobs["claude"] = self.lead.run(replace(
                lead_req, stage="challenge", output_schema=CHALLENGE_SCHEMA, resume=lead_session,
                max_budget_usd=req.max_budget_usd * LEAD_SHARE["challenge"],
                prompt=build_challenge_prompt(candidates["codex"], author="codex", language=self.language)))
        if candidates["claude"]:
            jobs["codex"] = _guarded(self.second, replace(
                codex_req, stage="challenge", output_schema=CHALLENGE_SCHEMA, resume=codex_session,
                prompt=build_challenge_prompt(candidates["claude"], author="claude", language=self.language)))
        results = dict(zip(jobs, await asyncio.gather(*jobs.values()), strict=True))
        verdicts: dict[str, dict[str, Any]] = {}
        for engine, result in results.items():
            if not (result.ok and result.structured):
                req.log(engine, "error", f"challenge failed: {'; '.join(result.errors) or result.subtype}")
                continue
            # Only verdicts on the other engine's candidates count.
            theirs = {c["_id"] for c in candidates[_other(engine)]}
            for v in result.structured.get("verdicts", []):
                if v.get("id") in theirs:
                    verdicts[v["id"]] = v
        lead_session = results["claude"].session_id if "claude" in results else lead_session
        codex_session = results["codex"].session_id if "codex" in results else codex_session
        return verdicts, lead_session, codex_session, [r.cost_usd for r in results.values()]


async def _guarded(runner: AgentRunner, req: AgentRequest) -> AgentResult:
    """Run the second engine; its failure must not fail the round."""
    try:
        return await runner.run(req)
    except Exception as exc:  # noqa: BLE001 - e.g. Codex not installed or not signed in
        return AgentResult(ok=False, subtype="error", structured=None, text="", session_id=req.resume,
                           cost_usd=0.0, errors=[f"{type(exc).__name__}: {exc}"])


def _number(report: dict[str, Any], engine: str) -> list[dict[str, Any]]:
    return [{**f, "_id": f"{ID_PREFIX[engine]}{i}", "_engine": engine}
            for i, f in enumerate(report.get("findings", []), start=1)]


def _strip(candidate: dict[str, Any]) -> dict[str, Any]:
    return {k: v for k, v in candidate.items() if not k.startswith("_")}


def _other(engine: str) -> str:
    return "codex" if engine == "claude" else "claude"


def _provenance(ids: list[str], candidates: list[dict[str, Any]], verdicts: dict[str, dict[str, Any]]) -> str:
    """Who found a finding and what the other reviewer said about it."""
    by_id = {c["_id"]: c for c in candidates}
    found = [by_id[i] for i in ids if i in by_id]
    engines = sorted({c["_engine"] for c in found})
    if len(engines) == 2:
        return "claude+codex"
    if not engines:
        return "synthesis"
    engine = engines[0]
    said = {verdicts[c["_id"]]["verdict"] for c in found if c["_id"] in verdicts}
    if "confirmed" in said:
        return f"{engine}; confirmed by {_other(engine)}"
    if "uncertain" in said:
        return f"{engine}; disputed by {_other(engine)}"
    return f"{engine}; not challenged"


def _set_provenance(result: AgentResult, value: str) -> None:
    if result.structured:
        for f in result.structured.get("findings", []):
            f.setdefault("provenance", value)


def _total(result: AgentResult, costs: list[float]) -> AgentResult:
    return replace(result, cost_usd=sum(costs))
