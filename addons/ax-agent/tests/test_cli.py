from __future__ import annotations

import asyncio
import io
import json
import os
import signal
import sys
import threading
import time
import types

import pytest

from conftest import APP, TOKEN, FakeRunner, text_of
from ax_agent.cli import StopSignals, build_parser, main
from ax_agent.muster import MusterCli
from ax_agent.runner import AgentResult


@pytest.fixture
def cli_env(fake_muster, monkeypatch):
    """os.environ pointing at the fake muster, with credentials the run must remove."""
    saved = dict(os.environ)
    for name, value in fake_muster.environ().items():
        if name.startswith("MUSTER_"):
            monkeypatch.setenv(name, value)
    monkeypatch.setenv("ANTHROPIC_API_KEY", "sk-from-the-shell")
    monkeypatch.setenv("ANTHROPIC_BASE_URL", "https://api.example.com")
    monkeypatch.setenv("CLAUDE_CODE_USE_BEDROCK", "1")
    yield fake_muster
    os.environ.clear()
    os.environ.update(saved)


def run(argv, capsys, runner=None, **kw):
    def factory(env):
        runner.env = env
        return runner

    code = main(argv, runner_factory=factory, **kw)
    out = capsys.readouterr()
    return code, (json.loads(out.out) if out.out.strip() else None), out.err


def done(text: str = "Done.", **kw) -> AgentResult:
    return AgentResult(ok=True, subtype="success", text=text, **kw)


def assert_session_ended(calls: list[dict]) -> None:
    """The run's last muster call ended the gateway session, with the token on stdin only."""
    assert calls[-1]["argv"] == ["ax", "end-session"] and calls[-1]["stdin"] == TOKEN + "\n"
    assert [c["argv"][1] for c in calls].count("end-session") == 1
    for c in calls:
        assert TOKEN not in " ".join(c["argv"])


def test_parser_defaults_and_errors(capsys):
    args = build_parser().parse_args(["run", "--app", APP, "Tidy the list"])
    assert (args.max_actions, args.max_turns, args.confirm, args.model) == (40, None, False, None)
    for argv in (["run", "Tidy"], ["run", "--app", "com example", "Tidy"], ["run", "--app", APP, "--max-actions", "-1", "t"],
                 ["run", "--app", APP, "--max-actions", "501", "t"], ["run", "--app", APP, "--max-turns", "0", "t"],
                 ["run", "--app", APP, "--max-actions", "x", "t"], ["frobnicate"]):
        with pytest.raises(SystemExit) as info:
            build_parser().parse_args(argv)
        assert info.value.code == 2, argv
    assert main(["run", "--app", APP, "   "]) == 2
    capsys.readouterr()


def test_run_end_to_end(cli_env, capsys):
    async def script(req):
        assert req.cwd.is_dir() and req.config_dir.is_dir()
        tools = req.tools
        snap = text_of(await tools.snapshot({}))
        assert '[c1.1] AXButton "Save" (AXPress)' in snap and "<untrusted" in snap
        await tools.set_value({"ref": "c1.2", "text": "Plan"})
        assert (await tools.press({"ref": "c1.1"}))["is_error"]  # stale: no snapshot since the write
        await tools.snapshot({})
        await tools.press({"ref": "c2.1"})
        return done("Renamed the note and saved it.", session_id="s-1", cost_usd=0.02, num_turns=5, duration_ms=1200)

    runner = FakeRunner(script)
    code, out, err = run(["run", "--app", APP, "Rename the note to Plan and save it"], capsys, runner)
    assert code == 0, err
    assert out["ok"] and out["exit_code"] == 0 and out["app"] == APP and out["model"] is None
    assert out["result"] == "Renamed the note and saved it." and out["subtype"] == "success"
    assert out["turns"] == 5 and out["cost_usd"] == 0.02 and out["session_id"] == "s-1"
    assert out["outcomes"] == {"applied": 2, "rejected": 0, "unknown": 0, "error": 0}
    assert [(a["tool"], a["ref"], a["status"]) for a in out["actions"]] == [("set_value", "c1.2", "applied"),
                                                                           ("press", "c2.1", "applied")]
    assert out["refused"] == {"stale_ref": 1} and out["stopped_by"] is None
    assert (out["actions_used"], out["max_actions"], out["snapshots"]) == (2, 40, 2)

    # The SDK gets the loopback session and nothing from the shell.
    assert runner.env["ANTHROPIC_API_KEY"] == TOKEN and runner.env["ANTHROPIC_BASE_URL"] == "http://127.0.0.1:47611"
    for name in ("ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDE_CODE_USE_BEDROCK"):
        assert name not in os.environ
    req = runner.requests[0]
    assert req.model is None and req.max_turns == 90
    assert "Rename the note to Plan and save it" in req.prompt and APP in req.system_prompt
    # A throwaway working directory, and Claude Code's config directory (with the
    # transcript) beside it in the same temporary directory, both gone after the run.
    root = req.cwd.parent
    assert root.name.startswith("ax-agent-") and req.config_dir.parent == root and req.config_dir != req.cwd
    assert not root.exists()
    assert "CLAUDE_CONFIG_DIR" not in runner.env  # the runner adds it per request (runner.agent_env)
    assert {"127.0.0.1", "localhost", "::1"} <= {e.lower() for e in runner.env["NO_PROXY"].split(",")}

    # muster saw the run's app only, the text on stdin, and never a credential.
    calls = cli_env.calls()
    assert [c["argv"][1] for c in calls] == ["session", "apps", "snapshot", "set-value", "snapshot", "press",
                                             "end-session"]
    assert calls[2]["argv"][2] == APP and calls[3]["stdin"] == "Plan"
    assert calls[3]["argv"][-4:-2] == ["--app", APP] and calls[5]["argv"][-4:-2] == ["--app", APP]
    for c in calls:
        assert "ANTHROPIC_API_KEY" not in c["env"] and TOKEN not in json.dumps(c["env"])
    assert_session_ended(calls)
    assert TOKEN not in json.dumps(out) and TOKEN not in err
    assert "press c2.1 -> applied" in err


def test_model_choice(cli_env, capsys):
    runner = FakeRunner(lambda req: _async(done()))
    cli_env.scenario["session"]["model"] = "model-from-settings"
    cli_env.save()
    run(["run", "--app", APP, "t"], capsys, runner)
    run(["run", "--app", APP, "--model", "model-from-flag", "--max-turns", "7", "t"], capsys, runner)
    assert [r.model for r in runner.requests] == ["model-from-settings", "model-from-flag"]
    assert runner.requests[1].max_turns == 7


async def _async(value):
    return value


class _Tty(io.StringIO):
    def isatty(self) -> bool:
        return True


def test_confirm_without_a_terminal_stops_before_the_agent(cli_env, capsys, monkeypatch):
    monkeypatch.setattr(sys, "stdin", io.StringIO("y\n"))  # an answer, but not a terminal
    runner = FakeRunner(lambda req: _async(done()))
    code, out, err = run(["run", "--app", APP, "--confirm", "Save the note"], capsys, runner)
    assert code == 2 and out is None and "not a terminal" in err
    assert runner.requests == [] and cli_env.calls() == []


def test_confirm_on_a_terminal(cli_env, capsys, monkeypatch):
    monkeypatch.setattr(sys, "stdin", _Tty("y\nn\n"))

    async def script(req):
        await req.tools.snapshot({})
        assert not (await req.tools.press({"ref": "c1.1"})).get("is_error")
        await req.tools.snapshot({})
        out = await req.tools.press({"ref": "c2.1"})
        assert out["is_error"] and "declined" in text_of(out)
        return done("Saved once; the second press was declined.")

    code, out, err = run(["run", "--app", APP, "--confirm", "Save the note"], capsys, FakeRunner(script))
    assert code == 0 and out["refused"] == {"declined": 1} and out["actions_used"] == 1
    assert err.count("[y/N]") == 2 and 'press [c1.1] AXButton "Save"' in err
    assert [c["argv"][1] for c in cli_env.calls()] == ["session", "apps", "snapshot", "press", "snapshot",
                                                       "end-session"]


def test_action_budget_exit_code(cli_env, capsys):
    async def script(req):
        await req.tools.snapshot({})
        await req.tools.press({"ref": "c1.1"})
        await req.tools.snapshot({})
        assert (await req.tools.press({"ref": "c2.1"}))["is_error"]
        return done("Ran out of actions.")

    code, out, _ = run(["run", "--app", APP, "--max-actions", "1", "t"], capsys, FakeRunner(script))
    assert code == 3 and out["stopped_by"] == "action_budget" and out["refused"] == {"budget": 1}
    assert out["actions_used"] == 1 and not out["ok"]


def test_failures_and_limits(cli_env, capsys):
    cases = [
        (AgentResult(ok=False, subtype="error_max_turns", text="", num_turns=90), 3, "max_turns"),
        (AgentResult(ok=False, subtype="error_during_execution", text="", errors=["API Error: 401"]), 1, None),
    ]
    for result, code_wanted, stopped in cases:
        code, out, _ = run(["run", "--app", APP, "t"], capsys, FakeRunner(lambda req, r=result: _async(r)))
        assert code == code_wanted and out["stopped_by"] == stopped and not out["ok"]
        assert_session_ended(cli_env.calls())
        cli_env.log_path.unlink()

    async def boom(req):
        await req.tools.snapshot({})
        raise RuntimeError("the CLI exited")

    code, out, _ = run(["run", "--app", APP, "t"], capsys, FakeRunner(boom))
    assert code == 1 and out["errors"] == ["RuntimeError: the CLI exited"] and out["snapshots"] == 1
    assert_session_ended(cli_env.calls())  # a failed run still ends its session
    cli_env.log_path.unlink()

    async def interrupted(req):
        raise KeyboardInterrupt

    code, out, _ = run(["run", "--app", APP, "t"], capsys, FakeRunner(interrupted))
    assert code == 130 and out["stopped_by"] == "interrupted"
    assert_session_ended(cli_env.calls())


def test_ctrl_c_during_a_write_is_in_the_summary(cli_env, capsys):
    async def script(req):
        await req.tools.snapshot({})
        task = asyncio.ensure_future(req.tools.press({"ref": "c1.1"}))
        await asyncio.sleep(0.3)  # the fake muster is still running the press
        # Ctrl-C: asyncio.run cancels the run, then raises KeyboardInterrupt.
        signal.raise_signal(signal.SIGINT)
        await task
        raise AssertionError("not reached")

    cli_env.scenario["sleep"] = {"press": 1}
    cli_env.save()
    code, out, err = run(["run", "--app", APP, "t"], capsys, FakeRunner(script))
    assert code == 130 and out["stopped_by"] == "interrupted"
    assert out["outcomes"]["unknown"] == 1 and out["actions_used"] == 1
    assert "interrupted while the write was in flight" in out["actions"][0]["message"]
    assert "press c1.1 -> unknown" in err
    assert_session_ended(cli_env.calls())


SIGNALS = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)


@pytest.fixture
def handlers():
    """The signal handlers before the test; checked to be back afterwards, and put back regardless."""
    before = {sig: signal.getsignal(sig) for sig in SIGNALS}
    yield before
    after = {sig: signal.getsignal(sig) for sig in SIGNALS}
    for sig, handler in before.items():
        signal.signal(sig, handler)
    assert after == before


@pytest.mark.parametrize("sig", [signal.SIGTERM, signal.SIGHUP])
def test_sigterm_or_sighup_during_a_write_stops_the_run_like_ctrl_c(cli_env, capsys, handlers, sig):
    roots = []

    async def script(req):
        roots.append(req.cwd.parent)
        await req.tools.snapshot({})
        task = asyncio.ensure_future(req.tools.press({"ref": "c1.1"}))
        await asyncio.sleep(0.3)  # the fake muster is still running the press
        signal.raise_signal(sig)  # `timeout` sending SIGTERM, or the terminal closing
        await task
        raise AssertionError("not reached")

    cli_env.scenario["sleep"] = {"press": 1}
    cli_env.save()
    code, out, err = run(["run", "--app", APP, "t"], capsys, FakeRunner(script))
    assert code == 128 + sig and code == {signal.SIGTERM: 143, signal.SIGHUP: 129}[sig]
    assert out["exit_code"] == code and out["stopped_by"] == "interrupted" and not out["ok"]
    assert out["errors"] == [f"interrupted by {signal.Signals(sig).name}"]
    assert out["outcomes"]["unknown"] == 1 and out["actions_used"] == 1
    assert "interrupted while the write was in flight" in out["actions"][0]["message"]
    assert "press c1.1 -> unknown" in err
    assert_session_ended(cli_env.calls())
    assert roots and not roots[0].exists()  # the temporary directory with the transcript is gone


@pytest.mark.parametrize("first", [signal.SIGTERM, signal.SIGINT])
def test_a_second_signal_does_not_cut_the_cleanup_short(cli_env, capsys, handlers, first):
    cleaned = []

    async def script(req):
        await req.tools.snapshot({})
        task = asyncio.ensure_future(req.tools.press({"ref": "c1.1"}))
        await asyncio.sleep(0.3)
        signal.raise_signal(first)
        try:
            await task
        except asyncio.CancelledError:
            # More signals while the agent is being cancelled: they are ignored.
            signal.raise_signal(signal.SIGHUP)
            signal.raise_signal(signal.SIGTERM)
            await asyncio.sleep(0.05)
            cleaned.append("agent")
            raise
        raise AssertionError("not reached")

    original = MusterCli.end_session

    def end_session(self, token):
        # And while the session is being ended, after the agent has stopped.
        for sig in SIGNALS:
            signal.raise_signal(sig)
        cleaned.append("session")
        return original(self, token)

    cli_env.scenario["sleep"] = {"press": 1}
    cli_env.save()
    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(MusterCli, "end_session", end_session)
        code, out, _ = run(["run", "--app", APP, "t"], capsys, FakeRunner(script))
    assert code == 128 + first and out["errors"] == [f"interrupted by {signal.Signals(first).name}"]
    assert cleaned == ["agent", "session"] and out["outcomes"]["unknown"] == 1
    assert_session_ended(cli_env.calls())


def test_a_second_ctrl_c_cuts_only_the_agent_short(cli_env, capsys, handlers):
    roots = []

    async def script(req):
        roots.append(req.cwd.parent)
        await req.tools.snapshot({})
        task = asyncio.ensure_future(req.tools.press({"ref": "c1.1"}))
        await asyncio.sleep(0.3)
        signal.raise_signal(signal.SIGTERM)
        try:
            await task
        except asyncio.CancelledError:
            signal.raise_signal(signal.SIGINT)  # the agent's shutdown hangs; the owner presses Ctrl-C
            await asyncio.sleep(5)
        raise AssertionError("not reached")

    cli_env.scenario["sleep"] = {"press": 1}
    cli_env.save()
    code, out, _ = run(["run", "--app", APP, "t"], capsys, FakeRunner(script))
    assert code == 143 and out["errors"] == ["interrupted by SIGTERM"] and out["outcomes"]["unknown"] == 1
    assert_session_ended(cli_env.calls())
    assert roots and not roots[0].exists()


def test_a_signal_before_the_agent_starts(cli_env, capsys, handlers):
    def factory(env):
        try:
            signal.raise_signal(signal.SIGTERM)
        except KeyboardInterrupt:
            signal.raise_signal(signal.SIGHUP)  # a second one while it unwinds is ignored
            raise
        raise AssertionError("not reached")

    code = main(["run", "--app", APP, "t"], runner_factory=factory)
    out = capsys.readouterr()
    assert code == 143 and out.out == "" and "stopped by SIGTERM" in out.err
    assert_session_ended(cli_env.calls())


def test_a_signal_after_the_agent_finished_does_not_change_the_run(cli_env, capsys, handlers):
    async def script(req):
        await req.tools.snapshot({})
        return done()

    original = MusterCli.end_session

    def end_session(self, token):
        signal.raise_signal(signal.SIGTERM)
        return original(self, token)

    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(MusterCli, "end_session", end_session)
        code, out, _ = run(["run", "--app", APP, "t"], capsys, FakeRunner(script))
    assert code == 0 and out["ok"] and out["errors"] == []
    assert_session_ended(cli_env.calls())


def _kill_main_later(delay: float, sig: int) -> None:
    """Send sig to the main thread after delay, from another thread, as another process would."""
    main_thread = threading.main_thread().ident
    threading.Timer(delay, lambda: signal.pthread_kill(main_thread, sig)).start()


def test_a_sigterm_while_asyncio_closes_after_ctrl_c_is_ignored(cli_env, capsys, handlers):
    async def script(req):
        await req.tools.snapshot({})
        task = asyncio.ensure_future(req.tools.press({"ref": "c1.1"}))
        await asyncio.sleep(0.3)
        signal.raise_signal(signal.SIGINT)
        # It arrives while asyncio.run's shutdown still waits for the press's thread.
        _kill_main_later(0.4, signal.SIGTERM)
        await task
        raise AssertionError("not reached")

    cli_env.scenario["sleep"] = {"press": 1.5}
    cli_env.save()
    code, out, _ = run(["run", "--app", APP, "t"], capsys, FakeRunner(script))
    assert code == 130 and out["errors"] == ["interrupted by SIGINT"] and out["outcomes"]["unknown"] == 1
    assert_session_ended(cli_env.calls())


def test_a_sigterm_while_asyncio_closes_after_a_finished_run_is_ignored(cli_env, capsys, handlers):
    async def script(req):
        await req.tools.snapshot({})
        asyncio.get_running_loop().run_in_executor(None, time.sleep, 0.8)  # work asyncio.run waits for
        _kill_main_later(0.3, signal.SIGTERM)
        return done("All done.")

    code, out, _ = run(["run", "--app", APP, "t"], capsys, FakeRunner(script))
    assert code == 0 and out["ok"] and out["result"] == "All done."
    assert_session_ended(cli_env.calls())


def test_a_ctrl_c_while_asyncio_closes_after_a_finished_run_keeps_the_result(cli_env, capsys, handlers):
    async def script(req):
        await req.tools.snapshot({})
        asyncio.get_running_loop().run_in_executor(None, time.sleep, 0.8)  # work asyncio.run waits for
        _kill_main_later(0.3, signal.SIGINT)  # raises KeyboardInterrupt in asyncio.run's shutdown
        return done("All done.")

    code, out, _ = run(["run", "--app", APP, "t"], capsys, FakeRunner(script))
    assert code == 0 and out["ok"] and out["result"] == "All done."
    assert out["subtype"] == "success" and out["stopped_by"] is None and out["errors"] == []
    assert_session_ended(cli_env.calls())


def test_stop_signals_leave_ignored_signals_alone(handlers):
    signal.signal(signal.SIGHUP, signal.SIG_IGN)  # nohup
    with StopSignals():
        assert signal.getsignal(signal.SIGHUP) is signal.SIG_IGN
        signal.raise_signal(signal.SIGHUP)  # still ignored
        assert signal.getsignal(signal.SIGTERM) is not handlers[signal.SIGTERM]
    assert signal.getsignal(signal.SIGHUP) is signal.SIG_IGN
    signal.signal(signal.SIGHUP, handlers[signal.SIGHUP])

    # A background job of a non-interactive shell ignores SIGINT: SIGTERM still stops it.
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    with StopSignals() as stop, pytest.raises(KeyboardInterrupt):
        signal.raise_signal(signal.SIGTERM)
    assert stop.signum == signal.SIGTERM and stop.exit_code == 143 and stop.name == "SIGTERM"
    signal.signal(signal.SIGINT, handlers[signal.SIGINT])


def test_end_session_failure_is_ignored(cli_env, capsys):
    cli_env.scenario["fail"] = {"end-session": {"stderr": "musterd went away", "code": 1}}
    cli_env.save()
    code, out, err = run(["run", "--app", APP, "t"], capsys, FakeRunner(lambda req: _async(done())))
    assert code == 0 and out["ok"]
    assert "could not end the gateway session" in err and "musterd went away" in err and TOKEN not in err


def test_setup_errors_stop_before_the_agent(cli_env, capsys, monkeypatch):
    runner = FakeRunner(lambda req: _async(done()))
    code, out, err = run(["run", "--app", "com.example.absent", "t"], capsys, runner)
    assert code == 2 and out is None and "not running" in err
    assert_session_ended(cli_env.calls())  # the session opened before the app check is ended too
    cli_env.log_path.unlink()
    code, out, err = run(["run", "--app", "com.example.mail", "t"], capsys, runner)
    assert code == 2 and "not allowed: not on the list" in err and "muster ax allow com.example.mail" in err
    assert_session_ended(cli_env.calls())
    cli_env.log_path.unlink()

    cli_env.scenario["fail"] = {"session": {"stderr": "the AX agent has no API key saved", "code": 1}}
    cli_env.save()
    code, out, err = run(["run", "--app", APP, "t"], capsys, runner)
    assert code == 2 and "no API key saved" in err
    assert runner.requests == []
    assert [c["argv"][1] for c in cli_env.calls()] == ["session"]  # no session, nothing to end

    cli_env.scenario.pop("fail")
    cli_env.save()
    monkeypatch.setitem(sys.modules, "claude_agent_sdk", None)  # the SDK is not installed
    code = main(["run", "--app", APP, "t"])
    assert code == 2 and "claude-agent-sdk" in capsys.readouterr().err

    monkeypatch.setenv("MUSTER_CLI", str(cli_env.path.parent / "missing-muster"))
    code, out, err = run(["run", "--app", APP, "t"], capsys, runner)
    assert code == 2 and "could not run" in err


def test_doctor(cli_env, capsys, monkeypatch):
    monkeypatch.setitem(sys.modules, "claude_agent_sdk", types.SimpleNamespace(__version__="0.0.0-test"))
    assert main(["doctor", "--app", APP]) == 0
    out = json.loads(capsys.readouterr().out)
    checks = {c["name"]: c for c in out["checks"]}
    assert out["ok"] and set(checks) == {"muster_cli", "session", "app", "apps", "claude_agent_sdk", "environment"}
    assert "com.example.mail" not in checks["apps"]["detail"] and APP in checks["apps"]["detail"]
    assert "ANTHROPIC_API_KEY" in checks["environment"]["detail"]
    assert TOKEN not in json.dumps(out)
    calls = cli_env.calls()
    assert [c["argv"][1] for c in calls] == ["session", "end-session", "apps"]  # ended right after the check
    assert calls[1]["stdin"] == TOKEN + "\n" and all(TOKEN not in " ".join(c["argv"]) for c in calls)

    assert main(["doctor", "--app", "com.example.mail"]) == 1
    out = json.loads(capsys.readouterr().out)
    assert [c["name"] for c in out["checks"] if not c["ok"]] == ["app"]

    cli_env.scenario["fail"] = {"session": {"stderr": "musterd is not running"}}
    cli_env.save()
    assert main(["doctor"]) == 1
    out = json.loads(capsys.readouterr().out)
    assert "musterd is not running" in {c["name"]: c for c in out["checks"]}["session"]["detail"]
