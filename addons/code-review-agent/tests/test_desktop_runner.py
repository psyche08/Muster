from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

import pytest

from review_agent.desktop_runner import (PREFIX, DesktopAgentRunner, FallbackRunner, MusterError, parse_answer,
                                         restore)
from review_agent.runner import AgentRequest, AgentResult

from conftest import make_config

SCHEMA = {"type": "object", "required": ["verdict", "findings"]}


class FakeMuster:
    """The daemon: a session that answers each turn with a scripted final message."""

    def __init__(self, answers: list[str], *, states: list[str] | None = None, create_status: str = "APPLIED",
                 busy: list[str] | None = None):
        self.busy = busy or []
        self.answers = answers
        self.states = states or []
        self.create_status = create_status
        self.calls: list[dict[str, Any]] = []
        self.messages: list[dict[str, Any]] = []

    async def call(self, request: dict[str, Any], *, timeout_s: int = 120) -> dict[str, Any]:
        self.calls.append(request)
        if "agent_dispatch" in request:
            action = request["agent_dispatch"]["action"]
            if self.busy:
                return {"op_result": {"status": 2, "message": self.busy.pop(0)}}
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


@pytest.fixture(autouse=True)
def no_settling(monkeypatch):
    monkeypatch.setattr("review_agent.desktop_runner.SETTLE_S", (0.0,))


class Clock:
    def __init__(self) -> None:
        self.now = 0.0

    def __call__(self) -> float:
        self.now += 1.0
        return self.now


def _cfg(tmp_path: Path, repos, **desktop: Any):
    return make_config(tmp_path, repos, desktop={"enabled": True, "poll_s": 0.001,
                                                 "directory": str(tmp_path / "ws"),
                                                 "transcripts": str(tmp_path / "projects"), **desktop})


def _req(tmp_path: Path, **kw: Any) -> AgentRequest:
    cwd = tmp_path / "ws" / "pr-api-1"
    cwd.mkdir(parents=True, exist_ok=True)
    return AgentRequest(prompt="Review it.", system_prompt="You review.", cwd=cwd, tools=None,  # type: ignore[arg-type]
                        max_budget_usd=0.0, output_schema=SCHEMA, **kw)


def _instructions(message: str) -> str:
    return Path(re.search(r"file (\S+\.md) and", message).group(1)).read_text()  # type: ignore[union-attr]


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
    # The message only names the file: a long prompt does not survive the composer.
    message = create["request"]["prompt"]
    assert "\n" not in message and len(message) < 600
    body = _instructions(message)
    assert body.startswith("You review.")
    assert create["request"]["directory"] == str(tmp_path / "ws")
    assert f"workspace is {tmp_path / 'ws' / 'pr-api-1'}" in body
    assert "Do not change any file" in body
    settings = json.loads((tmp_path / "ws" / ".claude" / "settings.json").read_text())
    assert settings == {"permissions": {"defaultMode": "auto"}}


async def test_a_later_step_continues_the_session_and_reads_only_the_new_answer(tmp_path, repos):
    muster = FakeMuster(['{"verdict": "comment", "findings": []}', '{"verdict": "approve", "findings": [1]}'])
    runner = DesktopAgentRunner(_cfg(tmp_path, repos), muster, clock=Clock())
    first = await runner.run(_req(tmp_path))
    second = await runner.run(_req(tmp_path, resume=first.session_id, stage="synthesis"))

    send = muster.calls[-3]["agent_dispatch"]["action"]["send"]
    assert send["request"]["session"] == "sess-1" and not _instructions(send["request"]["text"]).startswith("You review.")
    assert second.structured == {"verdict": "approve", "findings": [1]}


@pytest.mark.parametrize(("stage", "language", "name"), [
    ("review", "简体中文", "api PR 1 评审"), ("thread", "简体中文", "api PR 1 评审"),
    ("fix", "简体中文", "api PR 1 修复"), ("verify", "简体中文", "api PR 1 核查"),
    ("synthesis", "English", "api PR 1 review"), ("fix", "English", "api PR 1 fix"),
    ("verify", "English", "api PR 1 finding check")])
async def test_the_first_message_opens_with_the_pr_so_the_app_names_the_session_after_it(
        tmp_path, repos, stage, language, name):
    muster = FakeMuster(['{"verdict": "approve", "findings": []}'])
    runner = DesktopAgentRunner(_cfg(tmp_path, repos), muster, clock=Clock())
    await runner.run(_req(tmp_path, stage=stage, subject="api PR 1", language=language))
    message = muster.calls[0]["agent_dispatch"]["action"]["create"]["request"]["prompt"]
    assert message.startswith(f"Session title: {name}. Read the whole file ") and "\n" not in message
    assert _instructions(message)


BUSY = "conflict: Native composer is not empty; not started, nothing was sent"


async def test_a_busy_window_is_asked_again_until_it_is_free(tmp_path, repos):
    waits: list[float] = []

    async def sleep(s: float) -> None:
        waits.append(s)

    muster = FakeMuster(['{"verdict": "approve", "findings": []}', '{"verdict": "comment", "findings": []}'],
                        busy=[BUSY, BUSY])
    runner = DesktopAgentRunner(_cfg(tmp_path, repos), muster, clock=Clock(), sleep=sleep)
    first = await runner.run(_req(tmp_path))
    assert first.ok and waits == [60.0, 60.0]
    ops = [c["agent_dispatch"]["action"]["create"]["request"]["op_id"] for c in muster.calls if "agent_dispatch" in c]
    assert len(ops) == 3 and len(set(ops)) == 3
    muster.busy = [BUSY]
    second = await runner.run(_req(tmp_path, resume=first.session_id, stage="synthesis"))
    assert second.structured["verdict"] == "comment" and len(waits) == 3


@pytest.mark.parametrize("message, wait_s, tries", [
    (BUSY, 130, 3),  # gives up after busy_wait_s (the test clock adds a second per reading)
    (BUSY, 0, 1),
    ("effort \"Max\" is not offered; not started, nothing was sent", 1800, 1),
    ("Native submission has no unique receipt yet; never replay", 1800, 1),
])
async def test_only_a_refusal_that_sent_nothing_is_repeated_and_not_for_ever(tmp_path, repos, message, wait_s, tries):
    clock = Clock()

    async def sleep(s: float) -> None:
        clock.now += s

    muster = FakeMuster([], busy=[message] * 50)
    result = await DesktopAgentRunner(_cfg(tmp_path, repos, busy_wait_s=wait_s), muster, clock=clock,
                                      sleep=sleep).run(_req(tmp_path))
    assert not result.ok and message in result.errors[0]
    assert len(muster.calls) == tries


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


ARCHIVED = ("unavailable: Claude Code session sess-1 is archived, so Claude.app no longer lists it; unarchive it "
            "there first. Nothing was sent.; not started, nothing was sent")
APPROVE, COMMENT = '{"verdict": "approve", "findings": []}', '{"verdict": "comment", "findings": []}'


class App(FakeMuster):
    """The app and its archive: its resume link takes a session out of it, unless the app ignores it."""

    def __init__(self, answers: list[str], projects: Path, *, follows: bool = True):
        super().__init__(answers)
        self.follows, self.gone, self.made = follows, set(), 0
        self.restored: list[str] = []
        self.silent = False   # the next turn is cut short
        self.folder = projects / "ws"
        self.folder.mkdir(parents=True)

    def mark(self, session: str) -> Path:
        return self.folder / session / "archived.json"

    def archive(self, session: str) -> None:
        self.mark(session).parent.mkdir(exist_ok=True)
        self.mark(session).write_text('{"archived": true}')
        self.hidden = session

    hidden = ""

    async def restore(self, session: str) -> None:
        self.restored.append(session)
        if self.follows and self.hidden == session:
            self.hidden = ""

    def _archived(self, session: str) -> bool:
        return self.hidden == session

    def sent(self, kind: str) -> list[dict[str, Any]]:
        return [c["agent_dispatch"]["action"][kind]["request"] for c in self.calls
                if kind in c.get("agent_dispatch", {}).get("action", {})]

    async def call(self, request: dict[str, Any], *, timeout_s: int = 120) -> dict[str, Any]:
        (kind, body), = request.items()
        if kind == "agent_messages" and body["session"] in self.gone:
            raise MusterError(f"remote error NotFound: not found: session {body['session']}")
        if kind == "agent_list":
            ids = [f"sess-{n + 1}" for n in range(self.made)]
            return {"agent_sessions": {"sessions": [{"id": i, "state": "idle"} for i in ids
                                                    if i not in self.gone and not self._archived(i)]}}
        if kind != "agent_dispatch":
            return await super().call(request)
        (what, inner), = body["action"].items()
        if what == "send" and self._archived(inner["request"]["session"]):
            self.calls.append(request)
            return {"op_result": {"status": 2, "message": ARCHIVED}}
        answer = await super().call(request)
        if self.silent:
            self.silent = False
            del self.messages[-2:]
        if what == "create":
            self.made += 1
            (self.folder / f"sess-{self.made}.jsonl").write_text("")
            answer["op_result"]["result_id"] = f"sess-{self.made}"
        return answer


def _desktop(tmp_path: Path, repos, app: App, **desktop: Any) -> DesktopAgentRunner:
    async def sleep(_: float) -> None:
        pass
    return DesktopAgentRunner(_cfg(tmp_path, repos, **desktop), app, clock=Clock(), sleep=sleep, restore=app.restore)


async def test_an_archived_session_is_restored_and_continued(tmp_path, repos):
    app = App([APPROVE, COMMENT], tmp_path / "projects")
    runner = _desktop(tmp_path, repos, app)
    first = await runner.run(_req(tmp_path))
    app.archive("sess-1")
    second = await runner.run(_req(tmp_path, resume=first.session_id, stage="thread"))
    assert second.ok and second.structured["verdict"] == "comment" and second.session_id == PREFIX + "sess-1"
    assert app.made == 1 and len(app.sent("send")) == 2
    assert app.restored == ["sess-1"]


async def test_restoring_opens_the_apps_resume_link(monkeypatch):
    calls = []

    class Done:
        returncode = 0

        async def communicate(self):
            return b"", b""

    async def execute(*args: str, **_: Any) -> Done:
        calls.append(args)
        return Done()

    monkeypatch.setattr("asyncio.create_subprocess_exec", execute)
    await restore("a&b")
    assert calls == [("/usr/bin/open", "-g", "claude://resume?session=a%26b")]
    Done.returncode = 1
    with pytest.raises(OSError, match="could not open the Claude app"):
        await restore("a")


@pytest.mark.parametrize("how", ["deleted", "never restored", "no record"])
async def test_a_session_that_cannot_be_continued_is_replaced(tmp_path, repos, how):
    app = App([APPROVE, COMMENT], tmp_path / "projects", follows=how != "never restored")
    runner = _desktop(tmp_path, repos, app, unarchive_wait_s=20)
    first = await runner.run(_req(tmp_path))
    if how == "deleted":
        app.gone.add("sess-1")
    else:
        app.archive("sess-1")
    if how == "no record":
        (app.folder / "sess-1.jsonl").unlink()
    second = await runner.run(_req(tmp_path, resume=first.session_id, stage="thread"))
    assert second.ok and second.structured["verdict"] == "comment" and second.session_id == PREFIX + "sess-2"
    assert app.restored == (["sess-1"] if how == "never restored" else [])
    body = _instructions(app.sent("create")[1]["prompt"])
    assert body.startswith("You review.") and "An earlier session of this task is gone" in body
    assert "An earlier session" not in _instructions(app.sent("create")[0]["prompt"])


@pytest.mark.parametrize("how, creates, sends", [("archived", 1, 1), ("deleted", 2, 0), ("archived, answered", 1, 0)])
async def test_a_session_lost_while_it_runs(tmp_path, repos, monkeypatch, how, creates, sends):
    app = App([APPROVE, COMMENT], tmp_path / "projects")
    app.silent = "answered" not in how
    runner = _desktop(tmp_path, repos, app)
    states, state = 0, runner._state

    async def lose(session: str) -> str | None:
        nonlocal states
        states += 1
        if states == 1:
            return "running"
        if states == 2:
            app.archive(session) if "archived" in how else app.gone.add(session)
        return await state(session)

    monkeypatch.setattr(runner, "_state", lose)
    result = await runner.run(_req(tmp_path))
    assert result.ok and result.structured["verdict"] == ("approve" if "answered" in how else "comment")
    assert len(app.sent("create")) == creates and len(app.sent("send")) == sends


async def test_a_session_muster_only_stops_listing_is_not_sent_to_twice(tmp_path, repos, monkeypatch):
    app = App([APPROVE], tmp_path / "projects")
    app.silent = True
    runner = _desktop(tmp_path, repos, app, turn_timeout_s=300)
    states = 0

    async def away(_: str) -> str | None:
        nonlocal states
        states += 1
        return "running" if states == 1 else None

    monkeypatch.setattr(runner, "_state", away)
    result = await runner.run(_req(tmp_path))
    assert not result.ok and "did not finish within 300 s" in result.errors[0]
    assert len(app.sent("create")) == 1 and not app.sent("send")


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


async def test_a_capped_task_goes_on_in_the_pull_requests_desktop_session(tmp_path):
    sdk, desktop = Scripted("sdk", subtype="error_max_budget_usd"), Scripted("desktop")
    runner = FallbackRunner(sdk, desktop, lambda: False)
    for stage in ("review", "thread", "answer"):
        await runner.run(_req(tmp_path, resume=f"{PREFIX}old", stage=stage))
        assert sdk.requests[-1].stage == stage and sdk.requests[-1].resume is None
        assert desktop.requests[-1].resume == f"{PREFIX}old"


async def test_a_step_that_hits_its_cap_continues_on_the_desktop_and_keeps_its_cost(tmp_path):
    sdk, desktop = Scripted("sdk", subtype="error_max_budget_usd", cost=1.5), Scripted("desktop")
    result = await FallbackRunner(sdk, desktop, lambda: False).run(_req(tmp_path))
    assert result.ok and result.structured == {"by": "desktop"}
    assert result.cost_usd == 1.5 and [u["engine"] for u in result.uses] == ["sdk", "desktop"]


async def test_always_keeps_the_task_on_the_desktop_and_checks_on_the_sdk(tmp_path):
    sdk, desktop = Scripted("sdk"), Scripted("desktop")
    runner = FallbackRunner(sdk, desktop, lambda: False, always=True)
    for stage, resume in [("review", None), ("review", f"{PREFIX}old"), ("synthesis", f"{PREFIX}d"),
                          ("answer", "sdk-old")]:
        assert (await runner.run(_req(tmp_path, stage=stage, resume=resume))).structured == {"by": "desktop"}
    assert desktop.requests[1].resume == f"{PREFIX}old" and desktop.requests[-1].resume is None
    assert not sdk.requests
    assert (await runner.run(_req(tmp_path, stage="verify"))).structured == {"by": "sdk"}


class Refusing(Scripted):
    def __init__(self, error: str) -> None:
        super().__init__("sdk")
        self.error = error

    async def run(self, req: AgentRequest) -> AgentResult:
        self.requests.append(req)
        return AgentResult(ok=False, subtype="success", structured=None, text="", session_id=None, cost_usd=0.0,
                           errors=[self.error])


async def test_the_gateways_spend_cap_moves_a_step_to_the_desktop_but_another_error_does_not(tmp_path):
    desktop = Scripted("desktop")
    capped = Refusing("API Error: Request rejected (429) · spend cap reached: every key ...")
    result = await FallbackRunner(capped, desktop, lambda: False, always=True).run(_req(tmp_path, stage="verify"))
    assert result.ok and result.structured == {"by": "desktop"}
    other = await FallbackRunner(Refusing("API Error: 500"), desktop, lambda: False).run(_req(tmp_path))
    assert not other.ok and len(desktop.requests) == 1


async def test_a_step_that_runs_code_never_moves_to_the_desktop(tmp_path):
    desktop = Scripted("desktop")
    req = _req(tmp_path, stage="verify", needs_tools=True)
    capped = FallbackRunner(Refusing("API Error: 429 · spend cap reached: every key ..."), desktop, lambda: False)
    result = await capped.run(req)
    assert not result.ok and result.subtype == "error_no_budget" and "runs code" in result.errors[0]
    short = await FallbackRunner(Scripted("sdk"), desktop, lambda: True, always=True).run(req)
    assert short.subtype == "error_no_budget" and not desktop.requests
    assert (await FallbackRunner(Scripted("sdk"), desktop, lambda: False, always=True).run(req)).ok


def test_desktop_config_is_checked(tmp_path, repos):
    from review_agent.config import ConfigError
    with pytest.raises(ConfigError):
        make_config(tmp_path, repos, desktop={"enabled": True, "turn_timeout_s": 0})
    assert make_config(tmp_path, repos).desktop.enabled is False
