"""The review panel: parallel review, cross-challenge and synthesis, with
scripted engines keyed by stage."""

from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable

import pytest

from conftest import finding, output
from review_agent.panel import LEAD_SHARE, ReviewPanel
from review_agent.runner import AgentRequest, AgentResult


@dataclass
class StageRunner:
    """Answers each stage with a scripted function; records every request."""

    engine: str
    stages: dict[str, Callable[[AgentRequest], dict[str, Any] | None]]
    requests: list[AgentRequest] = field(default_factory=list)
    cost: float = 0.1

    async def run(self, req: AgentRequest) -> AgentResult:
        self.requests.append(req)
        out = self.stages[req.stage](req)
        n = len(self.requests)
        if out is None:
            return AgentResult(ok=False, subtype="error", structured=None, text="", session_id=f"{self.engine}-{n}",
                               cost_usd=self.cost, errors=["scripted failure"])
        return AgentResult(ok=True, subtype="success", structured=out, text="", session_id=f"{self.engine}-{n}",
                           cost_usd=self.cost)


def request(tmp_path: Path) -> AgentRequest:
    return AgentRequest(prompt="Review api#1", system_prompt="claude rules", cwd=tmp_path, tools=None,
                        max_budget_usd=2.0, resume="claude-old")


def by_title(findings: list[dict[str, Any]]) -> dict[str, dict[str, Any]]:
    return {f["title"]: f for f in findings}


async def test_single_engine_is_the_lead_review(tmp_path):
    lead = StageRunner("claude", {"review": lambda req: output(findings=[finding("api", "Null id")])})
    result = await ReviewPanel(lead).run(request(tmp_path))
    assert result.result.structured["findings"][0]["provenance"] == "claude"
    assert lead.requests[0].max_budget_usd == 2.0 and result.codex_thread_id is None


async def test_two_engines_challenge_each_other_then_merge(tmp_path):
    claude_findings = [finding("api", "Null id"), finding("api", "Retry loop duplicates the client's")]
    codex_findings = [finding("api", "Id can be None"), finding("api", "Handler swallows errors")]

    def claude_challenge(req):
        assert "X1" in req.prompt and "X2" in req.prompt and "C1" not in req.prompt
        return {"verdicts": [{"id": "X2", "verdict": "confirmed", "evidence": "server.py:2 has bare except"},
                             {"id": "C2", "verdict": "refuted", "evidence": "own finding: ignored"}]}

    def codex_challenge(req):
        assert "C1" in req.prompt and "C2" in req.prompt
        return {"verdicts": [{"id": "C2", "verdict": "refuted", "evidence": "client.py has no retry loop"},
                             {"id": "C1", "verdict": "uncertain", "evidence": "depends on caller"}]}

    def synthesis(req):
        candidates, dropped = req.prompt.split("## Refuted by more reviewers")
        assert "Retry loop duplicates" not in candidates and "Retry loop duplicates" in dropped
        return output(verdict="request_changes", findings=[
            {**finding("api", "Id may be None"), "merged_from": ["C1", "X1"]},
            {**finding("api", "Handler swallows errors"), "merged_from": ["X2"]},
            {**finding("api", "Missing test"), "merged_from": []},
        ])

    lead = StageRunner("claude", {"review": lambda req: output(findings=claude_findings),
                                  "challenge": claude_challenge, "synthesis": synthesis})
    codex = StageRunner("codex", {"review": lambda req: output(findings=codex_findings),
                                  "challenge": codex_challenge})
    result = await ReviewPanel(lead, codex).run(request(tmp_path), codex_system_prompt="codex rules",
                                                codex_resume="codex-old")

    final = by_title(result.result.structured["findings"])
    assert final["Id may be None"]["provenance"] == "claude+codex"
    assert final["Handler swallows errors"]["provenance"] == "codex; confirmed by claude"
    assert final["Missing test"]["provenance"] == "synthesis"
    assert all("merged_from" not in f for f in final.values())
    assert [(d["title"], d["refuted_by"]) for d in result.dropped] == [("Retry loop duplicates the client's",
                                                                       "codex")]
    assert result.dropped[0]["evidence"] == "client.py has no retry loop"

    # Each engine continues its own session; the lead's budget is shared out.
    review, challenge, synth = lead.requests
    assert review.resume == "claude-old" and challenge.resume == "claude-1" and synth.resume == "claude-2"
    assert [r.max_budget_usd for r in lead.requests] == pytest.approx(
        [2.0 * LEAD_SHARE[s] for s in ("review", "challenge", "synthesis")])
    assert codex.requests[0].system_prompt == "codex rules" and codex.requests[0].resume == "codex-old"
    assert codex.requests[1].resume == "codex-1" and result.codex_thread_id == "codex-2"
    assert result.result.session_id == "claude-3"
    assert result.result.cost_usd == pytest.approx(0.5)


async def test_codex_failure_leaves_a_claude_review(tmp_path):
    class Missing:
        async def run(self, req):
            raise FileNotFoundError("codex not installed")

    lead = StageRunner("claude", {"review": lambda req: output(findings=[finding("api", "Null id")])})
    result = await ReviewPanel(lead, Missing()).run(request(tmp_path), codex_resume="codex-old")
    assert result.result.ok and result.result.structured["findings"][0]["provenance"] == "claude"
    assert "codex did not finish" in result.notes[0] and "codex not installed" in result.notes[0]
    assert result.codex_thread_id == "codex-old"  # the old thread is kept for the next round
    assert len(lead.requests) == 1


async def test_failed_synthesis_falls_back_to_the_lead_without_refuted(tmp_path):
    lead = StageRunner("claude", {
        "review": lambda req: output(findings=[finding("api", "Null id"), finding("api", "Wrong guess")]),
        "challenge": lambda req: {"verdicts": []},
        "synthesis": lambda req: None,
    })
    codex = StageRunner("codex", {
        "review": lambda req: output(findings=[finding("api", "Other")]),
        "challenge": lambda req: {"verdicts": [{"id": "C2", "verdict": "refuted", "evidence": "line 2 is fine"},
                                               {"id": "C1", "verdict": "confirmed", "evidence": "yes"}]},
    })
    result = await ReviewPanel(lead, codex).run(request(tmp_path))
    final = result.result.structured["findings"]
    assert [(f["title"], f["provenance"]) for f in final] == [("Null id", "claude; confirmed by codex")]
    assert "Merging the reviews failed" in result.notes[0]


async def test_failed_lead_review_fails_the_round(tmp_path):
    lead = StageRunner("claude", {"review": lambda req: None})
    codex = StageRunner("codex", {"review": lambda req: output()})
    result = await ReviewPanel(lead, codex).run(request(tmp_path))
    assert not result.result.ok and result.result.cost_usd == pytest.approx(0.2)
    assert result.codex_thread_id == "codex-1"


async def test_orchestrator_round_with_both_engines(tmp_path, repos, clock):
    from conftest import make_config
    from review_agent.orchestrator import Orchestrator
    from review_agent.store import Store

    cfg = make_config(tmp_path, repos, review={"engines": ["claude", "codex"]})
    store = Store(cfg.state_dir / "review-agent.db", clock=clock)
    lead = StageRunner("claude", {
        "review": lambda req: output(findings=[finding("api", "Null id"), finding("api", "Speculative cache")]),
        "challenge": lambda req: {"verdicts": [{"id": "X1", "verdict": "confirmed", "evidence": "server.py:2"}]},
        "synthesis": lambda req: output(verdict="request_changes", findings=[
            {**finding("api", "Id may be None"), "merged_from": ["C1", "X1"]}]),
    })
    codex = StageRunner("codex", {
        "review": lambda req: output(findings=[finding("api", "Id can be None")]),
        "challenge": lambda req: {"verdicts": [
            {"id": "C2", "verdict": "refuted", "evidence": "the cache is used by two callers"}]},
    })
    orch = Orchestrator(cfg, store, lead, second_runner=codex)
    head = repos["api"].commit({"server.py": "x = 1\n"}, "c", branch="feat")
    event_id, _ = orch.emit("pr.opened", {"project": "api", "pr": 5, "head_sha": head})
    out = await orch.process(event_id)
    assert out.status == "done", out.message
    assert out.cost_usd == pytest.approx(0.5)

    from review_agent.prompts import system_prompt
    assert codex.requests[0].system_prompt == system_prompt("codex", language="English", primary="api")
    assert lead.requests[0].system_prompt == system_prompt("claude", language="English", primary="api")
    [row] = store.findings("pr:api#5")
    assert row["title"] == "Id may be None" and row["provenance"] == "claude+codex"
    review = store.get_review("pr:api#5")
    assert review["session_id"] == "claude-3" and review["codex_thread_id"] == "codex-2"
    md = (cfg.state_dir / "reports" / "pr-api-5" / "round-1.md").read_text()
    assert "claude+codex" in md and "Dropped after checking" in md and "Speculative cache" in md
    events = (cfg.state_dir / "workspaces").rglob("activity.jsonl")
    log = "".join(p.read_text() for p in events)
    assert "reviewing: claude, codex in parallel" in log and "synthesizing" in log
    store.close()


async def test_four_reviewers_challenge_each_other_and_the_lead_merges(tmp_path):
    import json

    def challenge(verdicts):
        return lambda req: {"verdicts": verdicts}

    def synthesis(req):
        candidates, dropped = req.prompt.split("## Refuted by more reviewers")
        assert "4 reviewers (claude, gemini, glm, kimi)" in candidates
        assert "Shared bug" in candidates and "Wrong claim" in dropped and "Contested" in candidates
        return output(verdict="request_changes", findings=[
            {**finding("api", "Shared bug"), "merged_from": ["C1", "G1"]},
            {**finding("api", "Contested"), "merged_from": ["K1"]},
        ])

    lead = StageRunner("claude", {"review": lambda req: output(findings=[finding("api", "Shared bug")]),
                                  "challenge": challenge([{"id": "G2", "verdict": "refuted", "evidence": "no"},
                                                          {"id": "K1", "verdict": "confirmed", "evidence": "yes"}]),
                                  "synthesis": synthesis})
    gemini = StageRunner("gemini", {"review": lambda req: output(findings=[finding("api", "Shared bug"),
                                                                           finding("api", "Wrong claim")]),
                                    "challenge": challenge([{"id": "K1", "verdict": "refuted", "evidence": "x"}])})
    glm = StageRunner("glm", {"review": lambda req: output(findings=[]),
                              "challenge": challenge([{"id": "G2", "verdict": "refuted", "evidence": "nope"},
                                                      {"id": "K1", "verdict": "uncertain", "evidence": "?"}])})
    kimi = StageRunner("kimi", {"review": lambda req: output(findings=[finding("api", "Contested")]),
                                "challenge": challenge([{"id": "G2", "verdict": "confirmed", "evidence": "y"},
                                                        {"id": "K1", "verdict": "confirmed", "evidence": "own"}])})
    result = await ReviewPanel(lead, {"gemini": gemini, "glm": glm, "kimi": kimi}).run(
        request(tmp_path), codex_resume=json.dumps({"glm": "glm-old"}))

    final = by_title(result.result.structured["findings"])
    assert final["Shared bug"]["provenance"] == "claude+gemini"
    # One confirmation and one refutation do not drop it; kimi's word on its own finding does not count.
    assert final["Contested"]["provenance"] == "kimi; confirmed by claude; disputed by glm; refuted by gemini"
    # Refuted by claude and glm, confirmed by kimi: dropped.
    assert [(d["title"], d["refuted_by"]) for d in result.dropped] == [("Wrong claim", "claude, glm")]
    # Each reviewer checks everyone else's findings, in its own thread.
    assert "K1" in glm.requests[1].prompt and "C1" in glm.requests[1].prompt and "G1" in glm.requests[1].prompt
    assert glm.requests[0].resume == "glm-old" and gemini.requests[0].resume is None
    assert json.loads(result.codex_thread_id) == {"gemini": "gemini-2", "glm": "glm-2", "kimi": "kimi-2"}


async def test_a_failed_reviewer_leaves_the_round_to_the_others(tmp_path):
    lead = StageRunner("claude", {"review": lambda req: output(findings=[finding("api", "Null id")]),
                                  "challenge": lambda req: {"verdicts": []},
                                  "synthesis": lambda req: output(findings=[
                                      {**finding("api", "Null id"), "merged_from": ["C1"]}])})
    broken = StageRunner("gemini", {"review": lambda req: None})
    kimi = StageRunner("kimi", {"review": lambda req: output(findings=[]),
                                "challenge": lambda req: {"verdicts": [{"id": "C1", "verdict": "confirmed",
                                                                        "evidence": "yes"}]}})
    result = await ReviewPanel(lead, {"gemini": broken, "kimi": kimi}).run(request(tmp_path))
    assert result.result.ok and "gemini did not finish its review" in result.notes[0]
    assert result.result.structured["findings"][0]["provenance"] == "claude; confirmed by kimi"
    assert len(broken.requests) == 1


def test_reviewer_names_and_threads():
    from review_agent.config import CodexConfig, reviewer_names
    from review_agent.panel import _prefixes, decode_threads, encode_threads
    names = reviewer_names(CodexConfig(models=("catpaw-cli/gemini-4-neon", "catpaw-cli/glm-5.4",
                                               "catpaw-cli/kimi-k3")))
    assert names == {"gemini": "catpaw-cli/gemini-4-neon", "glm": "catpaw-cli/glm-5.4",
                     "kimi": "catpaw-cli/kimi-k3"}
    assert reviewer_names(CodexConfig(model="m")) == {"codex": "m"}
    assert list(reviewer_names(CodexConfig(models=("a/gpt-5", "b/gpt-6")))) == ["gpt-5", "gpt-6"]
    assert _prefixes(["claude", "gemini", "glm", "kimi"]) == {"claude": "C", "gemini": "G", "glm": "GLM",
                                                              "kimi": "K"}
    assert encode_threads({"codex": "t1"}) == "t1" and decode_threads("t1") == {"codex": "t1"}
    assert decode_threads(encode_threads({"glm": "a", "kimi": None})) == {"glm": "a"}


def said(*verdicts):
    return lambda req: {"verdicts": [{"id": i, "verdict": v, "evidence": f"{i} {v}"} for i, v in verdicts]}


async def test_checkers_test_every_finding_and_the_contested_ones_are_debated(tmp_path):
    def synthesis(req):
        assert "2 reviewers (claude, gemini)" in req.prompt and "checkers (glm, deepseek, gpt)" in req.prompt
        kept, dropped = req.prompt.split("## Refuted by more reviewers")
        assert "Solid" in kept and "Contested" in kept and "Withdrawn" in dropped
        assert "claude (its own finding): confirmed" in kept
        return output(findings=[{**finding("api", "Solid"), "merged_from": ["C1"]},
                                {**finding("api", "Contested"), "merged_from": ["C2"]}])

    lead = StageRunner("claude", {
        "review": lambda req: output(findings=[finding("api", "Solid"), finding("api", "Contested")]),
        "challenge": said(("G1", "confirmed"), ("C2", "confirmed"), ("C1", "refuted")), "synthesis": synthesis})
    gemini = StageRunner("gemini", {"review": lambda req: output(findings=[finding("api", "Withdrawn")]),
                                    "challenge": said(("C1", "confirmed"), ("C2", "uncertain"), ("G1", "refuted"))})
    glm = StageRunner("glm", {"check": said(("C1", "confirmed"), ("C2", "confirmed"), ("G1", "refuted"))})
    deepseek = StageRunner("deepseek", {"check": said(("C1", "confirmed"), ("C2", "refuted"), ("G1", "refuted"))})
    gpt = StageRunner("gpt", {"check": said(("C1", "confirmed"), ("C2", "refuted"), ("G1", "refuted"))})
    for checker, last in ((glm, "confirmed"), (deepseek, "confirmed"), (gpt, "refuted")):
        checker.stages["challenge"] = said(("C2", last), ("C1", "refuted"))
    result = await ReviewPanel(lead, {"gemini": gemini}, change="PR #1 of api, head abc\n",
                               checkers={"glm": glm, "deepseek": deepseek, "gpt": gpt}).run(
        request(tmp_path), codex_system_prompt="codex rules")

    for checker in (glm, deepseek, gpt):
        check, debate = checker.requests
        # A session of its own that knows the change but not the review.
        assert check.stage == "check" and check.resume is None and "You check the findings" in check.system_prompt
        assert "PR #1 of api, head abc" in check.prompt and "Review api#1" not in check.prompt
        assert all(i in check.prompt for i in ("C1", "C2", "G1"))
        # Then only what the checkers disagree on, with what each of them said.
        assert debate.stage == "challenge" and debate.resume == f"{checker.engine}-1"
        assert "C2" in debate.prompt and "- C1 " not in debate.prompt and "- G1 " not in debate.prompt
        assert "deepseek: refuted: C2 refuted" in debate.prompt
    # A reviewer judges the others' findings, and answers for its own contested ones only.
    debate = lead.requests[1].prompt
    assert "- G1 " in debate and "- C1 " not in debate and debate.count("This is your own finding.") == 1

    final = by_title(result.result.structured["findings"])
    # A word on a finding it was not asked about (claude and the checkers on C1) is ignored.
    assert final["Solid"]["provenance"] == "claude; confirmed by deepseek, gemini, glm, gpt"
    # deepseek changed its mind in the debate, so this one stays.
    assert final["Contested"]["provenance"] == "claude; confirmed by deepseek, glm; disputed by gemini; refuted by gpt"
    # The lead alone still backs it; its author withdrew it.
    assert [d["title"] for d in result.dropped] == ["Withdrawn"] and "gemini" in result.dropped[0]["refuted_by"]
    assert result.codex_thread_id == '{"gemini": "gemini-2"}'
    assert result.result.cost_usd == pytest.approx(0.1 * 11)


async def test_an_author_cannot_save_its_own_finding(tmp_path):
    lead = StageRunner("claude", {
        "review": lambda req: output(findings=[finding("api", "Wrong")]), "challenge": said(("C1", "confirmed")),
        "synthesis": lambda req: output()})
    glm = StageRunner("glm", {"check": said(("C1", "refuted"))})
    result = await ReviewPanel(lead, checkers={"glm": glm}).run(request(tmp_path))
    assert [d["refuted_by"] for d in result.dropped] == ["glm"] and len(glm.requests) == 1


async def test_failed_checkers_and_a_failed_reviewer_leave_the_round_to_the_rest(tmp_path):
    lead = StageRunner("claude", {
        "review": lambda req: output(findings=[finding("api", "Null id")]),
        "synthesis": lambda req: output(findings=[{**finding("api", "Null id"), "merged_from": ["C1"]}])})
    gemini = StageRunner("gemini", {"review": lambda req: None})
    glm = StageRunner("glm", {"check": lambda req: None})
    kimi = StageRunner("kimi", {"check": said()})   # an answer without a verdict checks nothing
    gpt = StageRunner("gpt", {"check": said(("C1", "confirmed"))})
    result = await ReviewPanel(lead, {"gemini": gemini}, checkers={"glm": glm, "kimi": kimi, "gpt": gpt}).run(request(tmp_path))
    assert result.result.structured["findings"][0]["provenance"] == "claude; confirmed by gpt"
    assert [n.split(" (")[0] for n in result.notes] == ["gemini did not finish its review",
                                                       "glm did not finish its check",
                                                       "kimi did not finish its check"]
    assert "no verdict" in result.notes[2]


async def test_without_findings_no_checker_runs(tmp_path):
    lead = StageRunner("claude", {"review": lambda req: output()})
    glm = StageRunner("glm", {})
    result = await ReviewPanel(lead, checkers={"glm": glm}).run(request(tmp_path))
    assert result.result.ok and not glm.requests and result.notes == []


async def test_a_round_with_checkers_still_reproduces_the_severe_findings(tmp_path, repos, clock):
    from conftest import make_config
    from review_agent.orchestrator import Orchestrator
    from review_agent.store import Store

    cfg = make_config(tmp_path, repos, review={"engines": ["claude", "codex"]},
                      verify={"enabled": True, "models": ["v/glm-5"]})
    store = Store(cfg.state_dir / "review-agent.db", clock=clock)
    lead = StageRunner("claude", {"review": lambda req: output(findings=[finding("api", "Null id")]),
                                  "synthesis": lambda req: output(findings=[
                                      {**finding("api", "Null id"), "merged_from": ["C1"]}]),
                                  "verify": lambda req: {"verdict": "confirmed", "evidence": "It crashes.",
                                                         "reproduction": "$ python probe.py\nAttributeError"}})
    codex = StageRunner("codex", {"review": lambda req: output(), "challenge": said(("C1", "confirmed"))})
    glm = StageRunner("glm", {"check": said(("C1", "confirmed"))})
    orch = Orchestrator(cfg, store, lead, second_runner=codex, checkers={"glm": glm})
    head = repos["api"].commit({"server.py": "x = 1\n"}, "c", branch="feat")
    event_id, _ = orch.emit("pr.opened", {"project": "api", "pr": 5, "head_sha": head, "title": "Orders"})
    assert (await orch.process(event_id)).status == "done"
    assert [r.stage for r in lead.requests] == ["review", "synthesis", "verify"]
    assert lead.requests[0].max_budget_usd == pytest.approx(
        cfg.budget.per_round_usd * (1 - cfg.verify.share) * LEAD_SHARE["review"])
    # Reading again would add nothing to the checkers' word.
    assert lead.requests[-1].needs_tools
    assert "PR #5 of api" in glm.requests[0].prompt and head[:12] in glm.requests[0].prompt
    [row] = store.findings("pr:api#5")
    assert row["provenance"] == "claude; confirmed by codex, glm"
    assert "AttributeError" in row["verification"]
    store.close()


def test_checker_names_and_config(tmp_path, repos):
    from conftest import make_config
    from review_agent.config import ConfigError, checker_names, reviewer_names

    both = {"engines": ["claude", "codex"]}
    cfg = make_config(tmp_path, repos, review=both, codex={"models": ["v/gemini-4"]},
                      verify={"enabled": True, "models": ["v/glm-5", "v/gemini-5"]})
    assert list(reviewer_names(cfg.codex)) == ["gemini"]
    assert checker_names(cfg.codex, cfg.verify) == {"glm": "v/glm-5", "gemini-5": "v/gemini-5"}
    assert checker_names(make_config(tmp_path, repos).codex, make_config(tmp_path, repos).verify) == {}
    for review, models in ((both, ["v/glm-5", "v/glm-5"]), (both, ["v/gemini-4"]), ({}, ["v/glm-5"])):
        with pytest.raises(ConfigError, match="verify.models"):
            make_config(tmp_path, repos, review=review, codex={"models": ["v/gemini-4"]}, verify={"models": models})
