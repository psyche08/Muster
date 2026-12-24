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
