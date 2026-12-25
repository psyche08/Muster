"""One review round with Claude and any number of further reviewers.

With Claude alone, the lead's review is the result. With others (Codex, or
several models through Codex, one reviewer each):

1. review: all review the same change in parallel, each in its own session
   for this PR;
   Changed files that no reviewer opened then go to the lead for one more
   turn (coverage.py), and what it finds joins its findings;
   The code each finding quotes is looked up (evidence.py). A reviewer gets
   its findings without a quote that is really there back once, to quote
   them again or withdraw them;
2. challenge: each checks the other reviewers' findings against the code,
   resuming its own session so it keeps what it has read. A finding that
   more reviewers refute with evidence than confirm is dropped (and listed
   in the report). A refutation must quote code too, or it does not count;
   With checkers (verify.models), models that did not review first check
   every finding, each in a fresh session. The challenge is then a debate:
   the reviewers see the checkers' evidence and also answer for their own
   findings that a checker contests, and the checkers go over the findings
   they disagree on. The last word of each counts; an author's word counts
   only when it withdraws its finding;
3. synthesis: the lead merges the rest into the final result and names, for
   each final finding, the candidates it merged. Provenance (who found it,
   who confirmed, disputed or refuted it) is computed from those ids here,
   not taken from the model's word.

Cross-model checking is the point of the other reviewers: models miss
different things and are wrong in different ways. A reviewer that fails
leaves the round to the others; only the lead's failure fails the round.
"""

from __future__ import annotations

import asyncio
import json
from dataclasses import dataclass, field, replace
from typing import Any

from .evidence import MAX_CITATIONS, Evidence
from .prompts import (
    CATCH_UP_SCHEMA,
    CHALLENGE_SCHEMA,
    EVIDENCE_SCHEMA,
    SYNTHESIS_SCHEMA,
    build_catch_up_prompt,
    build_challenge_prompt,
    build_check_prompt,
    build_debate_prompt,
    build_evidence_prompt,
    build_synthesis_prompt,
    checker_system_prompt,
    lead_group_plan,
    reviewer_group_plan,
)
from .desktop_runner import PREFIX as DESKTOP
from .runner import AgentRequest, AgentResult, AgentRunner

# Share of the round's Claude budget per turn when others review too.
LEAD_SHARE = {"review": 0.6, "challenge": 0.15, "synthesis": 0.25}
LEAD = "claude"
# A catch-up turn with less than this is not worth starting.
MIN_CATCH_UP_USD = 0.25
# Nor is a turn for quotes with less than this.
MIN_EVIDENCE_USD = 0.1
ID_PREFIX = {"claude": "C", "codex": "X"}


@dataclass
class PanelResult:
    result: AgentResult              # the final review; findings carry "provenance"
    # The other reviewers' threads: a plain id for a lone "codex" reviewer,
    # else JSON {name: id} (see encode_threads).
    codex_thread_id: str | None = None
    dropped: list[dict[str, Any]] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)
    # Refutations that did not count, because no quote of theirs is in the code.
    unquoted_refutations: int = 0


def encode_threads(threads: dict[str, str | None]) -> str | None:
    kept = {k: v for k, v in threads.items() if v}
    if not kept:
        return None
    if list(kept) == ["codex"]:
        return kept["codex"]
    return json.dumps(kept, sort_keys=True)


def decode_threads(value: str | dict[str, str] | None) -> dict[str, str]:
    if not value:
        return {}
    if isinstance(value, dict):
        return dict(value)
    if value.startswith("{"):
        try:
            return {str(k): str(v) for k, v in json.loads(value).items()}
        except (ValueError, AttributeError):
            return {}
    return {"codex": value}


class ReviewPanel:
    def __init__(self, lead: AgentRunner, others: AgentRunner | dict[str, AgentRunner] | None = None, *,
                 language: str = "English", catch_up: bool = True,
                 checkers: dict[str, AgentRunner] | None = None, change: str = "",
                 evidence: Evidence | None = None) -> None:
        self.lead = lead
        self.catch_up = catch_up
        if others is None:
            others = {}
        elif not isinstance(others, dict):
            others = {"codex": others}
        self.others: dict[str, AgentRunner] = dict(others)
        self.checkers = dict(checkers or {})
        self.evidence = evidence      # None: quotes are not looked up
        self._unquoted: set[tuple[str, str]] = set()   # (who, candidate id)
        self.change = change          # tells the checkers which change it is
        self.prefix = _prefixes([LEAD, *self.others])
        self.language = language

    async def run(self, req: AgentRequest, *, codex_system_prompt: str = "",
                  codex_resume: str | dict[str, str] | None = None) -> PanelResult:
        shared = req.prompt
        if req.groups:
            req = replace(req, prompt=shared + lead_group_plan(req.groups))
        if not self.others and not self.checkers:
            req.log(LEAD, "stage", "reviewing")
            result = await self.lead.run(req)
            notes: list[str] = []
            if result.ok and result.structured is not None:
                result = await self._catch_up(req, result, notes)
                result = await self._quotes(LEAD, self.lead, req, result, notes)
            _set_provenance(result, LEAD)
            return PanelResult(result, notes=notes)

        old_threads = decode_threads(codex_resume)
        lead_req = replace(req, max_budget_usd=req.max_budget_usd * LEAD_SHARE["review"])
        other_reqs = {name: replace(req, system_prompt=codex_system_prompt, resume=old_threads.get(name),
                                    transcript_path=None, prompt=shared + self._share(name, req.groups))
                      for name in self.others}
        req.log("panel", "stage", f"reviewing: {', '.join([LEAD, *self.others])} in parallel")
        results = await asyncio.gather(self.lead.run(lead_req),
                                       *(_guarded(self.others[n], other_reqs[n]) for n in self.others))
        lead, others = results[0], dict(zip(self.others, results[1:], strict=True))
        notes = []
        if lead.ok and lead.structured is not None:
            lead = await self._catch_up(lead_req, lead, notes)
            lead, *quoted = await asyncio.gather(
                self._quotes(LEAD, self.lead, lead_req, lead, notes),
                *(self._quotes(n, self.others[n], other_reqs[n], r, notes) for n, r in others.items()))
            others = dict(zip(others, quoted, strict=True))
        costs = [r.cost_usd for r in (lead, *others.values())]
        uses = [u for r in (lead, *others.values()) for u in r.uses]
        threads = {n: others[n].session_id or old_threads.get(n) for n in self.others}
        if not (lead.ok and lead.structured is not None):
            return PanelResult(_total(lead, costs, uses), encode_threads(threads))

        for name, r in others.items():
            if not (r.ok and r.structured is not None):
                notes.append(f"{name} did not finish its review ({'; '.join(r.errors) or r.subtype}).")
                req.log("panel", "error", notes[-1])
        done = {n: r for n, r in others.items() if r.ok and r.structured is not None}
        found = any(r.structured.get("findings") for r in (lead, *done.values()))
        if not done and not (self.checkers and found):
            if self.others:
                notes.append("Claude only.")
            _set_provenance(lead, LEAD)
            return PanelResult(_total(lead, costs, uses), encode_threads(threads), notes=notes)

        reports = {LEAD: lead.structured, **{n: r.structured for n, r in done.items()}}
        candidates = {n: self._number(rep, n) for n, rep in reports.items()}
        counts = ", ".join(f"{len(c)} {n}" for n, c in candidates.items())
        sessions = {LEAD: lead.session_id, **{n: r.session_id for n, r in done.items()}}
        checks: dict[str, list[dict[str, Any]]] = {}
        checkers: list[str] = []
        if self.checkers and found:
            req.log("panel", "stage", f"checking: {counts} findings with {', '.join(self.checkers)}")
            checker_req = replace(req, stage="check", resume=None,
                                  system_prompt=checker_system_prompt(language=self.language),
                                  transcript_path=None, groups=[], output_schema=CHALLENGE_SCHEMA)
            checks, checked = await self._check(checker_req, candidates)
            costs += [r.cost_usd for r in checked.values()]
            uses += [u for r in checked.values() for u in r.uses]
            for name, r in checked.items():
                if any(v["by"] == name for vs in checks.values() for v in vs):
                    checkers.append(name)
                    sessions[name] = r.session_id
                    other_reqs[name] = checker_req
                else:
                    notes.append(f"{name} did not finish its check "
                                 f"({'; '.join(r.errors) or ('no verdict' if r.ok else r.subtype)}).")
                    req.log("panel", "error", notes[-1])
        req.log("panel", "stage", f"{'debating' if checkers else 'challenging'}: {counts} findings")
        verdicts, sessions, challenged = await self._challenge(req, lead_req, other_reqs, sessions, candidates,
                                                               checkers=checkers, checks=checks)
        costs += [r.cost_usd for r in challenged]
        uses += [u for r in challenged for u in r.uses]
        threads.update({n: sessions[n] for n in done if sessions.get(n)})

        everything = [c for cs in candidates.values() for c in cs]
        dropped = [c for c in everything if _refuted(verdicts.get(c["_id"], []))]
        kept = [c for c in everything if c not in dropped]

        req.log("panel", "stage", f"synthesizing: {len(kept)} findings kept, {len(dropped)} refuted")
        synth_req = replace(
            req, stage="synthesis", output_schema=SYNTHESIS_SCHEMA, resume=sessions[LEAD],
            max_budget_usd=req.max_budget_usd * LEAD_SHARE["synthesis"],
            prompt=build_synthesis_prompt(reports=reports, candidates=kept, verdicts=verdicts, dropped=dropped,
                                          language=self.language, checkers=checkers))
        synth = await self.lead.run(synth_req)
        costs.append(synth.cost_usd)
        uses += synth.uses
        if synth.ok and synth.structured is not None:
            final = synth
            for f in final.structured.get("findings", []):
                ids = f.pop("merged_from", [])
                f["provenance"] = _provenance(ids, everything, verdicts)
                if self.evidence is not None:
                    self._carry_evidence(f, [c for c in everything if c["_id"] in ids])
        else:
            # Fall back to the lead's own review, without what the others refuted.
            notes.append(f"Merging the reviews failed ({'; '.join(synth.errors) or synth.subtype}); "
                         "this is Claude's review without the findings the others refuted.")
            req.log("panel", "error", notes[-1])
            refuted = {c["_id"] for c in dropped}
            structured = dict(lead.structured)
            structured["findings"] = [_strip(c) | {"provenance": _provenance([c["_id"]], everything, verdicts)}
                                      for c in candidates[LEAD] if c["_id"] not in refuted]
            final = replace(lead, structured=structured)
        final = replace(_total(final, costs, uses), session_id=final.session_id or sessions[LEAD])
        return PanelResult(final, encode_threads(threads), notes=notes, unquoted_refutations=len(self._unquoted), dropped=[
            _strip(c) | {"refuted_by": ", ".join(v["by"] for v in verdicts[c["_id"]] if v["verdict"] == "refuted"),
                         "evidence": "\n".join(v.get("evidence", "") for v in verdicts[c["_id"]]
                                               if v["verdict"] == "refuted")}
            for c in dropped])

    def _share(self, name: str, groups: list[list[str]]) -> str:
        """The part of the prompt that gives this reviewer its groups of a large change."""
        names = list(self.others)
        numbers = list(range(1, len(groups) + 1))
        mine = numbers[names.index(name)::len(names)]
        return reviewer_group_plan(mine) if mine else ""

    async def _catch_up(self, req: AgentRequest, lead: AgentResult, notes: list[str]) -> AgentResult:
        """The lead's review, extended by the changed files nobody opened."""
        coverage = req.coverage
        if coverage is None:
            return lead
        coverage.close()
        # A lead whose tool calls are not seen may have opened them all.
        if not coverage.watched or LEAD in coverage.unwatched:
            return lead
        missed = coverage.missed()
        budget = req.max_budget_usd - lead.cost_usd
        if not missed or not self.catch_up:
            return lead
        # A desktop session goes on in its own sign-in, whatever is left.
        if budget < MIN_CATCH_UP_USD and not (lead.session_id or "").startswith(DESKTOP):
            notes.append(f"Too little budget was left to review {len(missed)} files no reviewer opened.")
            return lead
        req.log("panel", "stage", f"catching up: {len(missed)} of {len(coverage.files)} files not opened yet")
        coverage.start_catch_up()
        more = await _guarded(self.lead, replace(
            req, stage="catch_up", output_schema=CATCH_UP_SCHEMA, resume=lead.session_id, max_budget_usd=budget,
            prompt=build_catch_up_prompt(missed, project=req.primary_project or "the PR", language=self.language,
                                         groups=req.groups)))
        total = {"cost_usd": lead.cost_usd + more.cost_usd, "uses": lead.uses + more.uses}
        ok = more.ok and more.structured is not None
        coverage.end_catch_up(ok=ok)
        if not ok:
            notes.append(f"Reviewing {len(missed)} files no reviewer had opened did not finish "
                         f"({'; '.join(more.errors) or more.subtype}).")
            req.log("panel", "error", notes[-1])
            return replace(lead, **total)
        structured = {**lead.structured, "summary": more.structured["summary"], "verdict": more.structured["verdict"],
                      "findings": [*lead.structured.get("findings", []), *more.structured["findings"]]}
        return replace(lead, structured=structured, session_id=more.session_id or lead.session_id, **total)

    async def _quotes(self, name: str, runner: AgentRunner, req: AgentRequest, result: AgentResult,
                      notes: list[str]) -> AgentResult:
        """Look up the code the findings quote. Those without a quote that
        holds go back to their reviewer once; what still has none keeps the
        reason in evidence_problem, which costs it severity later on."""
        if self.evidence is None or not result.ok or result.structured is None:
            return result
        findings = [dict(f) for f in result.structured.get("findings", [])]
        # Another project's finding is not published here, and one that repeats an open finding was quoted before.
        failing = {}
        for i, f in enumerate(findings):
            problems = self.evidence.check_finding(f)
            if problems and not f.get("existing_id") and f.get("project") in (None, "", req.primary_project):
                failing[f"{self.prefix[name]}{i + 1}"] = (i, problems)
        withdrawn: set[int] = set()
        extra: AgentResult | None = None
        on_desktop = (result.session_id or "").startswith(DESKTOP)
        left = req.max_budget_usd - result.cost_usd
        if failing and (name != LEAD or on_desktop or left >= MIN_EVIDENCE_USD):
            req.log(name, "stage", f"{len(failing)} of {len(findings)} findings quote no code that is there; asking again")
            extra = await _guarded(runner, replace(
                req, stage="evidence", output_schema=EVIDENCE_SCHEMA, resume=result.session_id, groups=[],
                max_budget_usd=max(left, MIN_EVIDENCE_USD),
                prompt=build_evidence_prompt([(n, findings[i], why) for n, (i, why) in failing.items()])))
            if extra.ok and extra.structured is not None:
                for answer in extra.structured.get("findings", []):
                    if answer.get("id") not in failing:
                        continue
                    i, _ = failing[answer["id"]]
                    if answer.get("withdraw"):
                        withdrawn.add(i)
                        continue
                    findings[i]["evidence"] = answer.get("evidence")
                    problems = self.evidence.check_finding(findings[i])
                    if problems:
                        failing[answer["id"]] = (i, problems)
                    else:
                        del failing[answer["id"]]
            else:
                req.log(name, "error", f"no better quotes: {'; '.join(extra.errors) or extra.subtype}")
        for i, problems in failing.values():
            findings[i]["evidence_problem"] = "; ".join(problems)
        if withdrawn:
            notes.append(f"{name} withdrew {len(withdrawn)} finding(s) after its quotes were not found in the code: "
                         + "; ".join(findings[i]["title"] for i in sorted(withdrawn)) + ".")
        structured = {**result.structured, "findings": [f for i, f in enumerate(findings) if i not in withdrawn]}
        if extra is None:
            return replace(result, structured=structured)
        return replace(result, structured=structured, session_id=extra.session_id or result.session_id,
                       cost_usd=result.cost_usd + extra.cost_usd, uses=result.uses + extra.uses)

    def _carry_evidence(self, finding: dict[str, Any], merged: list[dict[str, Any]]) -> None:
        """The quotes of the candidates a final finding merges."""
        quotes: list[dict[str, Any]] = []
        for c in merged:
            quotes += [q for q in c.get("evidence") or [] if q not in quotes]
        finding["evidence"] = quotes[:MAX_CITATIONS]
        problems = [c["evidence_problem"] for c in merged if c.get("evidence_problem")]
        if not quotes and (problems or not merged):
            finding["evidence_problem"] = "; ".join(problems) or "no reviewer's finding stands behind it"

    def _count(self, verdict: dict[str, Any], candidate: dict[str, Any], by: str) -> dict[str, Any]:
        """A refutation counts only with a quote that is in the code."""
        if self.evidence is None or verdict.get("verdict") != "refuted":
            return verdict
        good, problems = self.evidence.check(str(candidate.get("project") or ""), verdict.get("citations"))
        if good:
            return {**verdict, "citations": good}
        self._unquoted.add((by, candidate["_id"]))
        return {**verdict, "citations": [], "verdict": "uncertain",
                "evidence": f"{verdict.get('evidence', '')} [Refuted without a quote that is in the code, so it does "
                            f"not count: {'; '.join(problems)}]"}

    async def _check(self, req: AgentRequest, candidates: dict[str, list[dict[str, Any]]]):
        """Every checker judges every finding on its own; returns verdicts by
        candidate id and the results by checker."""
        everything = [c for cs in candidates.values() for c in cs]
        prompt = build_check_prompt(everything, author=", ".join(n for n, cs in candidates.items() if cs),
                                    change=self.change, language=self.language)
        results = dict(zip(self.checkers, await asyncio.gather(
            *(_guarded(runner, replace(req, prompt=prompt)) for runner in self.checkers.values())), strict=True))
        by_id = {c["_id"]: c for c in everything}
        checks: dict[str, list[dict[str, Any]]] = {}
        for name, result in results.items():
            if result.ok and result.structured:
                for i, v in _verdicts(result, set(by_id)).items():
                    checks.setdefault(i, []).append({**self._count(v, by_id[i], name), "by": name})
        return checks, results

    async def _challenge(self, req: AgentRequest, lead_req: AgentRequest, other_reqs: dict[str, AgentRequest],
                         sessions: dict[str, str | None], candidates: dict[str, list[dict[str, Any]]], *,
                         checkers: list[str], checks: dict[str, list[dict[str, Any]]]):
        """Each reviewer checks the others' findings; returns verdicts by candidate id.
        After checks it is a debate, which the checkers join (see the module's text)."""
        everything = [c for cs in candidates.values() for c in cs]
        said = {i: {v["verdict"] for v in vs} for i, vs in checks.items()}
        judged: dict[str, list[dict[str, Any]]] = {}
        for name in candidates:
            judged[name] = [c for c in everything
                            if c["_engine"] != name or said.get(c["_id"], set()) - {"confirmed"}]
        for name in checkers:   # only what they disagree on: the rest is settled between them
            judged[name] = [c for c in everything if len(said.get(c["_id"], ())) > 1]
        jobs: dict[str, Any] = {}
        for name, theirs in judged.items():
            if not theirs:
                continue
            authors = ", ".join(n for n in candidates if any(c["_engine"] == n for c in theirs))
            prompt = (build_debate_prompt(theirs, name=name, author=authors, verdicts=checks, language=self.language)
                      if checkers else build_challenge_prompt(theirs, author=authors, language=self.language))
            if name == LEAD:
                jobs[name] = self.lead.run(replace(
                    lead_req, stage="challenge", output_schema=CHALLENGE_SCHEMA, resume=sessions[LEAD],
                    max_budget_usd=req.max_budget_usd * LEAD_SHARE["challenge"], prompt=prompt))
            else:
                jobs[name] = _guarded(self.others.get(name) or self.checkers[name], replace(
                    other_reqs[name], stage="challenge", output_schema=CHALLENGE_SCHEMA, resume=sessions[name],
                    prompt=prompt))
        results = dict(zip(jobs, await asyncio.gather(*jobs.values()), strict=True))
        # A checker's word from its check stands until the debate replaces it.
        by_id: dict[str, dict[str, dict[str, Any]]] = {i: {v["by"]: v for v in vs} for i, vs in checks.items()}
        for name, result in results.items():
            if not (result.ok and result.structured):
                req.log(name, "error", f"challenge failed: {'; '.join(result.errors) or result.subtype}")
                continue
            # Only verdicts on the candidates it was given count, one per reviewer.
            given = {c["_id"]: c for c in judged[name]}
            for i, v in _verdicts(result, set(given)).items():
                own = given[i]["_engine"] == name   # withdrawing one's own needs no quote
                by_id.setdefault(i, {})[name] = {**(v if own else self._count(v, given[i], name)), "by": name,
                                                 **({"own": True} if own else {})}
            if result.session_id:
                sessions[name] = result.session_id
        verdicts = {i: list(vs.values()) for i, vs in by_id.items()}
        return verdicts, sessions, list(results.values())

    def _number(self, report: dict[str, Any], engine: str) -> list[dict[str, Any]]:
        return [{**f, "_id": f"{self.prefix[engine]}{i}", "_engine": engine}
                for i, f in enumerate(report.get("findings", []), start=1)]


async def _guarded(runner: AgentRunner, req: AgentRequest) -> AgentResult:
    """Run another reviewer; its failure must not fail the round."""
    try:
        return await runner.run(req)
    except Exception as exc:  # noqa: BLE001 - e.g. Codex not installed or not signed in
        return AgentResult(ok=False, subtype="error", structured=None, text="", session_id=req.resume,
                           cost_usd=0.0, errors=[f"{type(exc).__name__}: {exc}"])


def _prefixes(names: list[str]) -> dict[str, str]:
    """Candidate id prefixes: C for Claude, X for a lone Codex, else the first
    letter, or the whole name when that letter is taken."""
    out: dict[str, str] = {}
    for name in names:
        prefix = ID_PREFIX.get(name) or name[:1].upper()
        if prefix in out.values() or not prefix.isalpha():
            prefix = "".join(ch for ch in name.upper() if ch.isalnum()) or f"R{len(out)}"
        out[name] = prefix
    return out


def _verdicts(result: AgentResult, ids: set[str]) -> dict[str, dict[str, Any]]:
    """An answer's first verdict on each of these candidates."""
    out: dict[str, dict[str, Any]] = {}
    for v in result.structured.get("verdicts", []):
        if v.get("id") in ids:
            out.setdefault(v["id"], v)
    return out


def _refuted(said: list[dict[str, Any]]) -> bool:
    refuted = sum(v.get("verdict") == "refuted" for v in said)
    confirmed = sum(v.get("verdict") == "confirmed" and not v.get("own") for v in said)
    return refuted > confirmed


def _strip(candidate: dict[str, Any]) -> dict[str, Any]:
    return {k: v for k, v in candidate.items() if not k.startswith("_")}


def _provenance(ids: list[str], candidates: list[dict[str, Any]],
                verdicts: dict[str, list[dict[str, Any]]]) -> str:
    """Who found a finding and what the other reviewers said about it."""
    by_id = {c["_id"]: c for c in candidates}
    found = [by_id[i] for i in ids if i in by_id]
    engines = sorted({c["_engine"] for c in found}, key=lambda e: (e != LEAD, e))
    if not engines:
        return "synthesis"
    head = "+".join(engines)
    said: dict[str, set[str]] = {}
    for c in found:
        for v in verdicts.get(c["_id"], []):
            if v["by"] not in engines:
                said.setdefault(v["verdict"], set()).add(v["by"])
    parts = [f"{word} by {', '.join(sorted(said[key], key=lambda e: (e != LEAD, e)))}"
             for key, word in (("confirmed", "confirmed"), ("uncertain", "disputed"), ("refuted", "refuted"))
             if said.get(key)]
    if len(engines) > 1:
        return "; ".join([head, *parts])
    return "; ".join([head, *(parts or ["not challenged"])])


def _set_provenance(result: AgentResult, value: str) -> None:
    if result.structured:
        for f in result.structured.get("findings", []):
            f.setdefault("provenance", value)


def _total(result: AgentResult, costs: list[float], uses: list[dict[str, Any]]) -> AgentResult:
    return replace(result, cost_usd=sum(costs), uses=uses)
