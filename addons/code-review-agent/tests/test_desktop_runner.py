from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

from review_agent.desktop_runner import (PREFIX, DesktopAgentRunner, FallbackRunner, MusterError, parse_answer)
from review_agent.runner import AgentRequest, AgentResult

from conftest import make_config

SCHEMA = {"type": "object", "required": ["verdict", "findings"]}


class FakeMuster:
    """The daemon: a session that answers each turn with a scripted final message."""

    def __init__(self, answers: list[str], *, states: list[str] | None = None, create_status: str = "APPLIED"):
        self.answers = answers
        self.states = states or []
        self.create_status = create_status
        self.calls: list[dict[str, Any]] = []
        self.messages: list[dict[str, Any]] = []

    async def call(self, request: dict[str, Any], *, timeout_s: int = 120) -> dict[str, Any]:
        self.calls.append(request)
        if "agent_dispatch" in request:
            action = request["agent_dispatch"]["action"]
            if "create" in action and self.create_status != "APPLIED":
                return {"op_result": {"status": self.create_status, "message": "outside the grant"}}
            n = len(self.messages)
            self.messages += [{"id": str(n + 1), "role": "user", "kind": "text", "text": "prompt"},
                              {"id": str(n + 2), "role": "assistant", "kind": "text", "phase": "reasoning",
                               "text": "thinking"},
                              {"id": str(n + 3), "role": "assistant", "kind": "text", "phase": "final_answer",
                               "text": self.answers.pop(0)}]
            return {"op_result": {"status": "APPLIED", "result_id": "sess-1"}}
        if "agent_list" in request:
            state = self.states.pop(0) if self.states else "idle"
            return {"agent_sessions": {"sessions": [{"id": "sess-1", "state": state}]}}
        if "agent_messages" in request:
            return {"agent_messages": {"messages": self.messages[-request["agent_messages"]["tail"]:]}}
        if "agent_interrupt" in request:
            return {"op_result": {"status": "APPLIED"}}
        raise MusterError(f"unexpected {request}")


class Clock:
    def __init__(self) -> None:
        self.now = 0.0

    def __call__(self) -> float:
        self.now += 1.0
        return self.now


def _cfg(tmp_path: Path, repos, **desktop: Any):
    return make_config(tmp_path, repos, desktop={"enabled": True, "poll_s": 0.001,
                                                 "directory": str(tmp_path / "ws"), **desktop})


def _req(tmp_path: Path, **kw: Any) -> AgentRequest:
    cwd = tmp_path / "ws" / "pr-api-1"
    cwd.mkdir(parents=True, exist_ok=True)
    return AgentRequest(prompt="Review it.", system_prompt="You review.", cwd=cwd, tools=None,  # type: ignore[arg-type]
                        max_budget_usd=0.0, output_schema=SCHEMA, **kw)


def test_parse_answer_takes_the_last_object_with_the_required_keys():
    text = 'Done.\n```json\n{"verdict": "x"}\n```\n```json\n{"verdict": "approve", "findings": []}\n```'
    assert parse_answer(text, SCHEMA) == {"verdict": "approve", "findings": []}
    assert parse_answer('{"verdict": "approve", "findings": [1]}', SCHEMA)["findings"] == [1]
    assert parse_answer("no json here", SCHEMA) is None


async def test_a_step_creates_a_session_in_auto_mode_and_reads_its_answer(tmp_path, repos):
    muster = FakeMuster(['```json\n{"verdict": "approve", "findings": []}\n```'], states=["running", "idle"])
    runner = DesktopAgentRunner(_cfg(tmp_path, repos, model="Opus 5.5"), muster, clock=Clock())
    result = await runner.run(_req(tmp_path))

    assert result.ok and result.structured == {"verdict": "approve", "findings": []}
    assert result.session_id == PREFIX + "sess-1" and result.cost_usd == 0.0
    assert result.uses[0]["budget"] is False and result.uses[0]["model"] == "desktop/Opus 5.5"
    create = muster.calls[0]["agent_dispatch"]["action"]["create"]
    assert create["grant"] == "review-agent" and create["request"]["provider"] == "claude"
    assert create["request"]["model"] == "Opus 5.5"
    assert create["request"]["prompt"].startswith("You review.")
    assert create["request"]["directory"] == str(tmp_path / "ws")
    assert f"workspace is {tmp_path / 'ws' / 'pr-api-1'}" in create["request"]["prompt"]
    assert "Do not change any file" in create["request"]["prompt"]
    settings = json.loads((tmp_path / "ws" / ".claude" / "settings.json").read_text())
    assert settings == {"permissions": {"defaultMode": "auto"}}


async def test_a_later_step_continues_the_session_and_reads_only_the_new_answer(tmp_path, repos):
    muster = FakeMuster(['{"verdict": "comment", "findings": []}', '{"verdict": "approve", "findings": [1]}'])
    runner = DesktopAgentRunner(_cfg(tmp_path, repos), muster, clock=Clock())
    first = await runner.run(_req(tmp_path))
    second = await runner.run(_req(tmp_path, resume=first.session_id, stage="synthesis"))

    send = muster.calls[-3]["agent_dispatch"]["action"]["send"]
    assert send["request"]["session"] == "sess-1" and not send["request"]["text"].startswith("You review.")
    assert second.structured == {"verdict": "approve", "findings": [1]}


async def test_a_refused_creation_or_a_missing_answer_fails_the_step(tmp_path, repos):
    refused = await DesktopAgentRunner(_cfg(tmp_path, repos), FakeMuster([], create_status="REJECTED"),
                                       clock=Clock()).run(_req(tmp_path))
    assert not refused.ok and "outside the grant" in refused.errors[0]

    prose = await DesktopAgentRunner(_cfg(tmp_path, repos), FakeMuster(["I looked, all fine."]),
                                     clock=Clock()).run(_req(tmp_path))
    assert not prose.ok and prose.subtype == "error_desktop_output" and prose.text == "I looked, all fine."


async def test_a_turn_that_runs_too_long_is_interrupted(tmp_path, repos):
    muster = FakeMuster(["{}"], states=["running"] * 100)
    result = await DesktopAgentRunner(_cfg(tmp_path, repos, turn_timeout_s=5), muster,
                                      clock=Clock()).run(_req(tmp_path))
    assert not result.ok and "did not finish within 5 s" in result.errors[0]
    assert any("agent_interrupt" in c for c in muster.calls)


class Scripted:
    def __init__(self, name: str, subtype: str = "success", cost: float = 0.0):
        self.name, self.subtype, self.cost = name, subtype, cost
        self.requests: list[AgentRequest] = []

    async def run(self, req: AgentRequest) -> AgentResult:
        self.requests.append(req)
        return AgentResult(ok=self.subtype == "success", subtype=self.subtype, structured={"by": self.name},
                           text="", session_id=f"{PREFIX}d" if self.name == "desktop" else "sdk-1",
                           cost_usd=self.cost, uses=[{"engine": self.name}], errors=["capped"])


async def test_the_fallback_prefers_the_sdk_and_uses_the_desktop_when_short(tmp_path):
    sdk, desktop = Scripted("sdk"), Scripted("desktop")
    short = [False]
    runner = FallbackRunner(sdk, desktop, lambda: short[0])
    req = _req(tmp_path, resume="sdk-0")
    assert (await runner.run(req)).structured == {"by": "sdk"}

    short[0] = True
    result = await runner.run(req)
    assert result.structured == {"by": "desktop"} and desktop.requests[-1].resume is None
    # The next step of the same task stays in its desktop session ...
    await runner.run(_req(tmp_path, resume=f"{PREFIX}d", stage="synthesis"))
    assert desktop.requests[-1].resume == f"{PREFIX}d"
    # ... but a catch-up turn needs the review it completes, so it stays on the SDK.
    await runner.run(_req(tmp_path, resume="sdk-1", stage="catch_up"))
    assert sdk.requests[-1].stage == "catch_up"
    # ... and a new round goes back to the SDK once there is budget again.
    short[0] = False
    await runner.run(_req(tmp_path, resume=f"{PREFIX}d", stage="review"))
    assert sdk.requests[-1].resume is None


async def test_a_step_that_hits_its_cap_continues_on_the_desktop_and_keeps_its_cost(tmp_path):
    sdk, desktop = Scripted("sdk", subtype="error_max_budget_usd", cost=1.5), Scripted("desktop")
    result = await FallbackRunner(sdk, desktop, lambda: False).run(_req(tmp_path))
    assert result.ok and result.structured == {"by": "desktop"}
    assert result.cost_usd == 1.5 and [u["engine"] for u in result.uses] == ["sdk", "desktop"]


def test_desktop_config_is_checked(tmp_path, repos):
    from review_agent.config import ConfigError
    with pytest.raises(ConfigError):
        make_config(tmp_path, repos, desktop={"enabled": True, "turn_timeout_s": 0})
    assert make_config(tmp_path, repos).desktop.enabled is False
