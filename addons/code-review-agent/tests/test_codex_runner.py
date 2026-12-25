"""CodexRunner against a stand-in for the openai-codex SDK (not installed in CI).

The stand-in mirrors the parts of openai-codex 0.178 the runner uses; the
shapes were checked against the real package's notification models."""

from __future__ import annotations

import asyncio
import enum
import json
import sys
import types
from dataclasses import dataclass
from types import SimpleNamespace

import pytest

from conftest import make_config
from review_agent.codex_runner import CONFIG_OVERRIDES, CodexRunner
from review_agent.kit import REVIEW_SKILLS
from review_agent.prompts import CHALLENGE_SCHEMA
from review_agent.runner import AgentRequest


class ApprovalMode(enum.Enum):
    deny_all = "deny_all"
    auto_review = "auto_review"


class Sandbox(enum.Enum):
    read_only = "read_only"
    full_access = "full_access"


class TurnStatus(enum.Enum):
    completed = "completed"
    failed = "failed"


@dataclass
class TextInput:
    text: str


@dataclass
class SkillInput:
    name: str
    path: str


class ThreadTokenUsageUpdatedNotification(SimpleNamespace):
    pass


class TurnCompletedNotification(SimpleNamespace):
    pass


class AgentMessageThreadItem(SimpleNamespace):
    pass


class CommandExecutionThreadItem(SimpleNamespace):
    pass


def event(method, payload):
    return SimpleNamespace(method=method, payload=payload)


def usage(last=None, **tokens):
    """A usage update: the thread's total, and the last request's (default: all of it)."""
    return ThreadTokenUsageUpdatedNotification(token_usage=SimpleNamespace(
        total=SimpleNamespace(model_dump=lambda: tokens),
        last=SimpleNamespace(model_dump=lambda: last if last is not None else tokens)))


def completed(status="completed", error=None):
    return event("turn/completed", TurnCompletedNotification(turn=SimpleNamespace(
        status=TurnStatus[status], error=SimpleNamespace(message=error) if error else None)))


def message(text, phase="final_answer"):
    return event("item/completed", SimpleNamespace(item=AgentMessageThreadItem(
        text=text, phase=SimpleNamespace(value=phase))))


class FakeSdk:
    """Records how the runner drives Codex; plays back scripted events."""

    def __init__(self, events, delay=0.0, more=None):
        self.events = events
        self.delay = delay
        self.calls = []
        self.more = list(more or [])  # events for later turns, one list each

    def module(self):
        sdk = self

        class Thread:
            id = "thread-9"

            async def turn(self, inputs, **kw):
                sdk.calls.append(("turn", inputs, kw))
                return SimpleNamespace(stream=sdk.stream)

        class AsyncCodex:
            def __init__(self, config):
                sdk.calls.append(("config", config))

            async def __aenter__(self):
                return self

            async def __aexit__(self, *exc):
                return False

            async def thread_start(self, **kw):
                sdk.calls.append(("start", kw))
                return Thread()

            async def thread_resume(self, thread_id, **kw):
                sdk.calls.append(("resume", thread_id, kw))
                return Thread()

        mod = types.ModuleType("openai_codex")
        mod.ApprovalMode, mod.Sandbox, mod.TextInput, mod.SkillInput = ApprovalMode, Sandbox, TextInput, SkillInput
        mod.AsyncCodex = AsyncCodex
        mod.CodexConfig = lambda **kw: kw
        sub = types.ModuleType("openai_codex.types")
        sub.ThreadTokenUsageUpdatedNotification = ThreadTokenUsageUpdatedNotification
        sub.TurnCompletedNotification = TurnCompletedNotification
        sub.TurnStatus = TurnStatus
        return mod, sub

    async def stream(self):
        await asyncio.sleep(self.delay)
        events = self.events
        if self.more and sum(c[0] == "turn" for c in self.calls) > 1:
            events = self.more.pop(0)
        for e in events:
            yield e


@pytest.fixture
def codex(monkeypatch):
    def install(events, delay=0.0, more=None):
        sdk = FakeSdk(events, delay, more)
        mod, sub = sdk.module()
        monkeypatch.setitem(sys.modules, "openai_codex", mod)
        monkeypatch.setitem(sys.modules, "openai_codex.types", sub)
        return sdk
    return install


GOOD_FINDING = {"project": "api", "file": "a.py", "line": 3, "severity": "minor", "category": "docs",
                "title": "t", "detail": "d", "suggestion": "s", "evidence": [], "existing_id": None}


def review(findings):
    return json.dumps({"verdict": "comment", "summary": "s",
                       "design": {"applies": False, "approach": "", "alternatives": [], "verdict": "sound",
                                  "rationale": ""},
                       "findings": findings, "previous_findings": [], "checks": [], "cross_project": [],
                       "memory_suggestions": []})


def request(tmp_path, **kw):
    return AgentRequest(prompt="Review api#1", system_prompt="codex rules", cwd=tmp_path, tools=None,
                        max_budget_usd=1.0, **kw)


async def test_review_turn_is_read_only_with_the_kit(tmp_path, repos, codex):
    cfg = make_config(tmp_path, repos, codex={"model": "gpt-test", "effort": "medium", "input_usd_per_mtok": 2.0,
                                              "cached_input_usd_per_mtok": 0.5, "output_usd_per_mtok": 8.0})
    command = event("item/completed", SimpleNamespace(item=CommandExecutionThreadItem(command="git diff main")))
    sdk = codex([command, message("Reading server.py", "commentary"), message(review([])),
                 event("thread/tokenUsage/updated", usage(input_tokens=1_000_000, cached_input_tokens=400_000,
                                                          output_tokens=100_000)), completed()])
    logged = []
    req = request(tmp_path)
    req.log = lambda *a: logged.append(a)
    result = await CodexRunner(cfg).run(req)

    assert result.ok and result.structured == json.loads(review([])) and result.session_id == "thread-9"
    assert result.cost_usd == pytest.approx((600_000 * 2.0 + 400_000 * 0.5 + 100_000 * 8.0) / 1e6)
    (_, config), (_, start), (_, inputs, turn) = sdk.calls
    assert config["config_overrides"] == CONFIG_OVERRIDES and 'web_search="disabled"' in CONFIG_OVERRIDES
    assert start["sandbox"] is Sandbox.read_only and start["approval_mode"] is ApprovalMode.deny_all
    assert start["developer_instructions"] == "codex rules" and start["model"] == "gpt-test"
    assert inputs[0] == TextInput("Review api#1")
    assert [i.name for i in inputs[1:]] == list(REVIEW_SKILLS)
    assert all(i.path.endswith(f"{i.name}/SKILL.md") for i in inputs[1:])
    assert turn["effort"] == "medium" and turn["output_schema"]["required"]
    assert ("codex", "tool", "$ git diff main") in logged and ("codex", "text", "Reading server.py") in logged


async def test_a_resumed_thread_is_metered_for_its_new_turn_only(tmp_path, repos, codex):
    cfg = make_config(tmp_path, repos, codex={"model": "catpaw-cli/kimi-k3"},
                      meters={"catpaw-cli/*": {"input_usd_per_mtok": 1.0, "output_usd_per_mtok": 4.0,
                                               "unit": "额度", "per_usd": 1000, "budget": False}})
    # The thread had used 900k in / 90k out before; this turn's two requests
    # add 100k + 50k in and 10k + 5k out.
    codex([message('{"verdicts": []}'),
           event("thread/tokenUsage/updated", usage(input_tokens=1_000_000, output_tokens=100_000,
                                                    last={"input_tokens": 100_000, "output_tokens": 10_000})),
           event("thread/tokenUsage/updated", usage(input_tokens=1_050_000, output_tokens=105_000,
                                                    last={"input_tokens": 50_000, "output_tokens": 5_000})),
           completed()])
    result = await CodexRunner(cfg).run(request(tmp_path, resume="thread-9", stage="challenge",
                                                output_schema=CHALLENGE_SCHEMA))
    [use] = result.uses
    assert (use["model"], use["input_tokens"], use["output_tokens"]) == ("catpaw-cli/kimi-k3", 150_000, 15_000)
    assert use["usd"] == pytest.approx(0.15 + 0.06) and use["units"] == pytest.approx(210)
    assert result.cost_usd == 0.0  # paid from the gateway's quota, not the budget


async def test_challenge_resumes_the_thread_without_skills(tmp_path, repos, codex):
    sdk = codex([message('{"verdicts": []}'), completed()])
    result = await CodexRunner(make_config(tmp_path, repos)).run(
        request(tmp_path, resume="thread-9", stage="challenge", output_schema=CHALLENGE_SCHEMA))
    assert result.ok and result.cost_usd == 0.0
    (_, _), (kind, thread_id, _), (_, inputs, turn) = sdk.calls
    assert kind == "resume" and thread_id == "thread-9"
    assert inputs == [TextInput("Review api#1")] and turn["output_schema"] is CHALLENGE_SCHEMA


async def test_failed_turn_and_bad_answer_are_errors(tmp_path, repos, codex):
    codex([completed("failed", "usage limit reached")])
    failed = await CodexRunner(make_config(tmp_path, repos)).run(request(tmp_path))
    assert not failed.ok and failed.errors == ["usage limit reached"]

    codex([message("not json"), completed()])
    bad = await CodexRunner(make_config(tmp_path, repos)).run(request(tmp_path))
    assert not bad.ok and "not JSON" in bad.errors[0] and bad.text == "not json"


async def test_small_slips_are_patched_without_another_turn(tmp_path, repos, codex):
    # catpaw-cli/gemini-4-neon on 2026-12-21: no "project", "description" for
    # "detail", and later no "suggestion".
    off = ({k: v for k, v in GOOD_FINDING.items() if k not in ("project", "detail", "suggestion", "evidence")}
           | {"description": "d", "line": "3", "confidence": "high"})
    sdk = codex([message(review([off])), completed()])
    result = await CodexRunner(make_config(tmp_path, repos)).run(request(tmp_path, primary_project="api"))
    assert result.ok and result.structured["findings"] == [GOOD_FINDING | {"suggestion": ""}]
    assert sum(c[0] == "turn" for c in sdk.calls) == 1


def test_a_citation_without_line_or_base_is_filled_up():
    from review_agent.codex_runner import normalize, schema_problems
    from review_agent.prompts import REVIEW_OUTPUT_SCHEMA
    answer = json.loads(review([GOOD_FINDING | {"evidence": [{"path": "a.py", "quote": "x = 1"}]}]))
    fixed = normalize(answer, REVIEW_OUTPUT_SCHEMA, project="api", fixes=[])
    assert fixed["findings"][0]["evidence"] == [{"file": "a.py", "line": 0, "quote": "x = 1", "base": False}]
    assert schema_problems(fixed, REVIEW_OUTPUT_SCHEMA) == []


def test_a_design_alternative_given_as_text_becomes_an_option():
    from review_agent.codex_runner import normalize, schema_problems
    from review_agent.prompts import REVIEW_OUTPUT_SCHEMA
    answer = json.loads(review([]))
    answer["design"]["alternatives"] = ["keep the session cache"]
    fixed = normalize(answer, REVIEW_OUTPUT_SCHEMA, project="api", fixes=[])
    assert fixed["design"]["alternatives"] == [{"option": "keep the session cache", "tradeoff": ""}]
    assert schema_problems(fixed, REVIEW_OUTPUT_SCHEMA) == []


async def test_an_answer_off_the_schema_is_asked_for_again(tmp_path, repos, codex):
    off = {k: v for k, v in GOOD_FINDING.items() if k != "severity"}
    sdk = codex([message(review([off])), event("thread/tokenUsage/updated", usage(input_tokens=10, output_tokens=2)),
                 completed()],
                more=[[message(review([GOOD_FINDING])),
                       event("thread/tokenUsage/updated", usage(input_tokens=5, output_tokens=1)), completed()]])
    result = await CodexRunner(make_config(tmp_path, repos)).run(request(tmp_path, primary_project="api"))
    assert result.ok and result.structured["findings"] == [GOOD_FINDING]
    turns = [c for c in sdk.calls if c[0] == "turn"]
    assert len(turns) == 2 and "$.findings[0].severity is missing" in turns[1][1][0].text
    assert result.usage == {"input_tokens": 15, "output_tokens": 3}


async def test_an_answer_still_off_the_schema_fails_this_engine(tmp_path, repos, codex):
    off = {k: v for k, v in GOOD_FINDING.items() if k != "severity"}
    codex([message(review([off])), completed()], more=[[message(review([off])), completed()]])
    result = await CodexRunner(make_config(tmp_path, repos)).run(request(tmp_path, primary_project="api"))
    assert not result.ok and result.structured is None
    assert "does not match the output schema: $.findings[0].severity is missing" in result.errors[0]


def test_schema_problems():
    from review_agent.codex_runner import schema_problems
    from review_agent.prompts import REVIEW_OUTPUT_SCHEMA
    assert schema_problems(json.loads(review([GOOD_FINDING])), REVIEW_OUTPUT_SCHEMA) == []
    bad = json.loads(review([GOOD_FINDING | {"line": "3", "severity": "huge"}]))
    assert schema_problems(bad, REVIEW_OUTPUT_SCHEMA) == [
        "$.findings[0].line should be integer or null", "$.findings[0].severity should be one of "
        + str(REVIEW_OUTPUT_SCHEMA["properties"]["findings"]["items"]["properties"]["severity"]["enum"])]


async def test_timeout(tmp_path, repos, codex):
    codex([completed()], delay=5)
    cfg = make_config(tmp_path, repos, codex={"timeout_s": 0.05})
    result = await CodexRunner(cfg).run(request(tmp_path, resume="thread-1"))
    assert result.subtype == "timeout" and result.session_id == "thread-1"


def test_codex_login_uses_the_review_home(tmp_path, repos, capfd):
    from review_agent.cli import main

    fake = tmp_path / "codex"
    fake.write_text('#!/bin/sh\necho "home=$CODEX_HOME args=$*"\n')
    fake.chmod(0o755)
    cfg = make_config(tmp_path, repos)
    config = tmp_path / "review-agent.toml"
    config.write_text(f'state_dir = "{cfg.state_dir}"\n[codex]\ncodex_bin = "{fake}"\n[sandbox]\nbackend = "local"\n'
                      f'[projects.api]\nrepo = "{repos["api"].path}"\n')
    assert main(["-c", str(config), "codex-login", "--with-api-key"]) == 0
    assert main(["-c", str(config), "codex-login", "status"]) == 0
    out = capfd.readouterr().out.splitlines()
    home = cfg.state_dir / "codex"
    assert out == [f"home={home} args=login --with-api-key", f"home={home} args=login status"]
    assert home.stat().st_mode & 0o777 == 0o700


async def test_runner_passes_the_review_home(tmp_path, repos, codex):
    sdk = codex([message(review([])), completed()])
    cfg = make_config(tmp_path, repos, codex={"home": str(tmp_path / "ch")})
    await CodexRunner(cfg).run(request(tmp_path))
    assert sdk.calls[0][1]["env"] == {"CODEX_HOME": str(tmp_path / "ch")}


async def test_gateway_gets_its_own_model_provider(tmp_path, repos, codex, monkeypatch):
    monkeypatch.delenv("GW_KEY", raising=False)
    gateway = {"mode": "gateway", "gateway_url": "http://127.0.0.1:3425", "gateway_key_env": "GW_KEY"}
    sdk = codex([message(review([])), completed()])
    cfg = make_config(tmp_path, repos, auth=gateway, codex={"model": "openai/gpt-test"})
    await CodexRunner(cfg).run(request(tmp_path))
    (_, config), (_, start), _ = sdk.calls
    assert config["config_overrides"] == (*CONFIG_OVERRIDES, 'model_provider="review_gateway"',
                                          'model_providers.review_gateway.name="Review gateway"',
                                          'model_providers.review_gateway.base_url="http://127.0.0.1:3425/v1"',
                                          'model_providers.review_gateway.wire_api="responses"')
    assert config["env"] == {"CODEX_HOME": str(cfg.state_dir / "codex")} and start["model"] == "openai/gpt-test"

    monkeypatch.setenv("GW_KEY", "gw-test")
    sdk = codex([message(review([])), completed()])
    await CodexRunner(cfg).run(request(tmp_path))
    config = sdk.calls[0][1]
    assert config["config_overrides"][-1] == 'model_providers.review_gateway.env_key="GW_KEY"'
    assert config["env"]["GW_KEY"] == "gw-test"


def test_logins_need_nothing_through_a_gateway(tmp_path, repos, capfd):
    from review_agent.cli import main

    cfg = make_config(tmp_path, repos)
    config = tmp_path / "review-agent.toml"
    config.write_text(f'state_dir = "{cfg.state_dir}"\n[auth]\nmode = "gateway"\ngateway_url = "http://gw.test"\n'
                      f'[sandbox]\nbackend = "local"\n[projects.api]\nrepo = "{repos["api"].path}"\n')
    assert main(["-c", str(config), "claude-login", "status"]) == 0
    assert main(["-c", str(config), "codex-login"]) == 0
    out = capfd.readouterr().out
    assert out.count("the gateway at http://gw.test and need no sign-in") == 2


def test_claude_login_uses_the_review_home(tmp_path, repos, capfd, monkeypatch):
    from review_agent import runner
    from review_agent.cli import main

    fake = tmp_path / "claude"
    fake.write_text('#!/bin/sh\necho "home=$CLAUDE_CONFIG_DIR key=${ANTHROPIC_API_KEY:-none} args=$*"\n')
    fake.chmod(0o755)
    monkeypatch.setattr(runner, "claude_bin", lambda: str(fake))
    monkeypatch.setenv("ANTHROPIC_API_KEY", "sk-test")
    cfg = make_config(tmp_path, repos)
    config = tmp_path / "review-agent.toml"
    config.write_text(f'state_dir = "{cfg.state_dir}"\n[auth]\nmode = "subscription"\n[sandbox]\nbackend = "local"\n'
                      f'[projects.api]\nrepo = "{repos["api"].path}"\n')
    assert main(["-c", str(config), "claude-login"]) == 0
    assert main(["-c", str(config), "claude-login", "status"]) == 0
    home = cfg.state_dir / "claude"
    assert capfd.readouterr().out.splitlines() == [f"home={home} key=none args=auth login",
                                                   f"home={home} key=none args=auth status"]
    assert home.stat().st_mode & 0o777 == 0o700


async def test_a_review_where_verdicts_were_asked_for_is_not_taken_as_an_empty_answer(tmp_path, repos, codex):
    # catpaw-cli/deepseek-v4.1-flash on 2026-12-24.
    from review_agent.prompts import CHALLENGE_SCHEMA
    verdicts = {"verdicts": [{"id": "C1", "evidence": "a.py:3", "citations": [
        {"file": "a.py", "line": 3, "quote": "x = 1", "base": False}], "verdict": "refuted"}]}
    sdk = codex([message(review([])), completed()], more=[[message(json.dumps(verdicts)), completed()]])
    result = await CodexRunner(make_config(tmp_path, repos)).run(
        request(tmp_path, stage="check", output_schema=CHALLENGE_SCHEMA))
    assert result.ok and result.structured == verdicts
    repair = [c for c in sdk.calls if c[0] == "turn"][1][1][0].text
    assert "$.verdicts is missing" in repair and json.dumps(CHALLENGE_SCHEMA) in repair
