"""Chat output, IM push, and running on a machine without Docker."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from conftest import FakeRunner, finding, make_config, output
from review_agent.auth import AuthError, prepare_auth
from review_agent.cli import main
from review_agent.config import AuthConfig, ConfigError, NotifyConfig, SandboxConfig, load_config, parse_config
from review_agent.notify import Notifier, outcome_kind, render_outcome
from review_agent.orchestrator import Outcome
from review_agent.sandbox import Sandbox
from review_agent.store import Store

EXAMPLES = Path(__file__).resolve().parents[1] / "examples"


def write_config(tmp_path, repos, extra: str = "", budget: str = "monthly_usd = 10.0") -> str:
    path = tmp_path / "review-agent.toml"
    path.write_text(f"""
state_dir = "{tmp_path / 'state'}"
[auth]
mode = "api_key"
api_key_env = "TEST_REVIEW_KEY"
[budget]
{budget}
per_round_usd = 2.0
[review]
check_evidence = false
[sandbox]
backend = "local"
[projects.api]
repo = "{repos['api'].path}"
fetch_pr_refs = false
steps = {{ build = "true" }}
{extra}
""")
    return str(path)


def notify_section(out: Path, *, command: str = 'cat > "$0"; env > "$0.env"; printf %s "$1" > "$0.to"',
                   **extra: str) -> str:
    lines = ["[notify]", f"command = {json.dumps(['sh', '-c', command, str(out), '{reply_to}'])}"]
    lines += [f"{k} = {v}" for k, v in extra.items()]
    return "\n".join(lines)


def test_personal_example_loads():
    cfg = load_config(EXAMPLES / "personal.toml")
    assert cfg.sandbox.backend == "local" and not cfg.sandbox.exec_allowed
    assert cfg.auth.mode == "api_key" and cfg.auth.api_key_command[0] == "security"
    assert Path(cfg.notify.command[0]).is_absolute() and cfg.notify.command[0].endswith("/.code-review-agent/im-send.sh")
    assert cfg.notify.on == ("round", "failed", "deferred") and not cfg.integrations
    reference = load_config(EXAMPLES / "review-agent.toml")
    assert reference.sandbox.exec_allowed and reference.notify.command == ()


def test_new_settings_are_validated(tmp_path, repos):
    with pytest.raises(ConfigError, match="credentials"):
        make_config(tmp_path, repos, sandbox={"backend": "local", "env_passthrough": ["TEST_REVIEW_KEY"]})
    with pytest.raises(ConfigError, match="notify.on"):
        make_config(tmp_path, repos, notify={"command": ["true"], "on": ["sometimes"]})
    with pytest.raises(ConfigError, match="notify.format"):
        make_config(tmp_path, repos, notify={"format": "xml"})
    with pytest.raises(ConfigError, match="list of strings"):
        make_config(tmp_path, repos, notify={"command": "send-to-chat --all"})
    with pytest.raises(ConfigError, match="need sandbox.backend"):
        make_config(tmp_path, repos, integrations={"e2e": {"projects": ["api"], "compose_file": "c.yml",
                                                            "test_service": "t"}})
    cfg = parse_config({"sandbox": {"backend": "local"}, "notify": {"command": ["./send.sh", "{reply_to}"]}},
                       base_dir=tmp_path)
    assert cfg.notify.command == (str(tmp_path / "send.sh"), "{reply_to}")
    assert parse_config({"notify": {"command": ["curl", "-d@-"]}}, base_dir=tmp_path).notify.command[0] == "curl"


def test_api_key_command():
    cfg = AuthConfig(api_key_env="TEST_UNSET_KEY", api_key_command=("printf", "test-key-from-store"))
    env = {"CLAUDE_CODE_OAUTH_TOKEN": "plan-token"}
    assert prepare_auth(cfg, env) == {"ANTHROPIC_API_KEY": "test-key-from-store"}
    assert "CLAUDE_CODE_OAUTH_TOKEN" not in env
    # The variable wins over the command.
    assert prepare_auth(cfg, {"TEST_UNSET_KEY": "from-env"}) == {"ANTHROPIC_API_KEY": "from-env"}
    failing = AuthConfig(api_key_env="TEST_UNSET_KEY", api_key_command=("sh", "-c", "echo locked >&2; exit 3"))
    with pytest.raises(AuthError, match="exited 3: locked"):
        prepare_auth(failing, {})
    with pytest.raises(AuthError, match="could not run"):
        prepare_auth(AuthConfig(api_key_env="X", api_key_command=("/nonexistent/key-tool",)), {})


def test_local_sandbox_keeps_credentials_out(tmp_path, repos, monkeypatch):
    monkeypatch.setenv("TEST_REVIEW_KEY", "secret-api-key")
    monkeypatch.setenv("ANTHROPIC_API_KEY", "secret-other-key")
    monkeypatch.setenv("CLAUDE_CODE_OAUTH_TOKEN", "secret-token")
    monkeypatch.setenv("MY_TOOL_HOME", "/opt/tool")
    monkeypatch.setenv("CARGO_HOME", "/opt/cargo")
    cfg = make_config(tmp_path, repos)
    plain = Sandbox(SandboxConfig(backend="local"), cfg.projects)
    result = plain.run("api", repos["api"].path, "env", log_path=tmp_path / "env.log", label="env")
    assert result.passed
    assert "secret" not in result.output_tail
    assert "CARGO_HOME=/opt/cargo" in result.output_tail and "CI=1" in result.output_tail
    assert "MY_TOOL_HOME" not in result.output_tail
    extra = Sandbox(SandboxConfig(backend="local", env_passthrough=("MY_TOOL_HOME",)), cfg.projects)
    assert extra.local_env()["MY_TOOL_HOME"] == "/opt/tool"


def test_local_backend_tools_say_they_are_not_isolated(tmp_path, repos):
    from review_agent.memory import MemoryStore
    from review_agent.tools import ReviewTools
    from review_agent.workspace import Workspaces

    cfg = make_config(tmp_path, repos)
    assert not cfg.sandbox.exec_allowed  # local backend: model-chosen commands are off by default
    assert make_config(tmp_path, repos, sandbox={"backend": "local", "allow_exec": True}).sandbox.exec_allowed
    store = Store(tmp_path / "db.sqlite")
    tools = ReviewTools(memory=MemoryStore(store), memory_policy="pending", sandbox=Sandbox(cfg.sandbox, cfg.projects),
                        workspaces=Workspaces(cfg.state_dir, cfg.projects), scopes={}, integrations={},
                        log_dir=tmp_path, requirement=None, compose_project="p", allow_exec=cfg.sandbox.exec_allowed)
    specs = {name: desc for name, desc, *_ in tools.tool_specs()}
    assert "not isolated" in specs["sandbox_run"] and "sandbox_exec" not in specs
    store.close()


def test_emit_prints_chat_text(tmp_path, repos, capsys):
    cfg = write_config(tmp_path, repos)
    head = repos["api"].commit({"server.py": "z = 1\n"}, "c", branch="feat")
    runner = FakeRunner(script=[lambda req: output(
        verdict="request_changes", summary="The new handler skips the auth check.",
        findings=[finding("api", "Missing auth check", severity="blocker"), finding("api", "Typo", severity="nit")])])
    payload = json.dumps({"project": "api", "pr": 1, "head_sha": head})
    code = main(["-c", cfg, "emit", "pr.opened", "--format", "im", "--payload", payload],
                runner_factory=lambda c: runner)
    text = capsys.readouterr().out
    assert code == 0
    lines = text.splitlines()
    assert lines[0] == "❌ Request changes · pr:api#1 round 1"
    assert lines[1] == "2 new · 2 open · 0 resolved · $0.25"
    assert lines[2] == "The new handler skips the auth check."
    assert lines[3].startswith("• blocker F-") and lines[3].endswith("Missing auth check (api/server.py:2) (new)")
    assert lines[4].startswith("• nit F-")
    assert lines[5].startswith("Report: ") and lines[5].endswith("round-1.md")

    assert main(["-c", cfg, "--format", "im", "findings", "pr:api#1"]) == 0
    assert capsys.readouterr().out.startswith("pr:api#1 · 2 finding(s)\n• blocker F-")
    assert main(["-c", cfg, "--format", "im", "budget"]) == 0
    assert "$0.25 of $10.00 used, $9.75 left (api_key)" in capsys.readouterr().out


def test_status_uses_format_from_environment(tmp_path, repos, capsys, monkeypatch):
    cfg = write_config(tmp_path, repos)
    head = repos["api"].commit({"server.py": "y = 1\n"}, "c", branch="feat")
    runner = FakeRunner(script=[lambda req: output(verdict="approve")])
    assert main(["-c", cfg, "emit", "pr.opened", "--payload", json.dumps({"project": "api", "pr": 3, "head_sha": head})],
                runner_factory=lambda c: runner) == 0
    capsys.readouterr()
    monkeypatch.setenv("REVIEW_AGENT_FORMAT", "im")
    assert main(["-c", cfg, "status", "pr:api#3"]) == 0
    assert capsys.readouterr().out.splitlines() == ["pr:api#3 · open · 0 open finding(s)",
                                                    "• round 1: ✅ Approve · $0.25"]
    assert main(["-c", cfg, "memory", "list"]) == 0  # memory output stays JSON
    assert json.loads(capsys.readouterr().out) == []


def test_worker_pushes_results_to_the_chat_that_asked(tmp_path, repos, capsys, monkeypatch):
    monkeypatch.setenv("TEST_REVIEW_KEY", "secret-api-key")
    out = tmp_path / "pushed.txt"
    cfg = write_config(tmp_path, repos, notify_section(out))
    head = repos["api"].commit({"server.py": "q = 1\n"}, "c", branch="feat")
    payload = json.dumps({"project": "api", "pr": 2, "head_sha": head, "reply_to": "chat-42"})
    assert main(["-c", cfg, "--format", "im", "emit", "pr.opened", "--no-wait", "--payload", payload]) == 0
    assert capsys.readouterr().out.strip() == (
        "📥 Queued as event 1 (api#2). The result will be sent here when it is done.")
    assert not out.exists()

    runner = FakeRunner(script=[lambda req: output(verdict="approve", summary="Looks good.")])
    assert main(["-c", cfg, "worker", "--once"], runner_factory=lambda c: runner) == 0
    printed = json.loads(capsys.readouterr().out)
    assert printed["notified"] == {"ok": True}
    message = out.read_text()
    assert message.startswith("✅ Approve · pr:api#2 round 1\n0 new · 0 open · 0 resolved")
    assert "Looks good." in message
    env = dict(line.split("=", 1) for line in Path(f"{out}.env").read_text().splitlines() if "=" in line)
    assert env["REVIEW_AGENT_REPLY_TO"] == "chat-42" and env["REVIEW_AGENT_KIND"] == "round"
    assert env["REVIEW_AGENT_VERDICT"] == "approve" and env["REVIEW_AGENT_REVIEW"] == "pr:api#2"
    assert "TEST_REVIEW_KEY" not in env  # the send command never sees the Claude key
    assert Path(f"{out}.to").read_text() == "chat-42"


def test_foreground_emit_is_not_pushed_unless_asked(tmp_path, repos, capsys):
    out = tmp_path / "pushed.txt"
    cfg = write_config(tmp_path, repos, notify_section(out))
    head = repos["api"].commit({"server.py": "f = 1\n"}, "c", branch="feat")
    payload = json.dumps({"project": "api", "pr": 4, "head_sha": head})
    runner = FakeRunner(script=[lambda req: output(verdict="comment")])
    assert main(["-c", cfg, "emit", "pr.opened", "--payload", payload], runner_factory=lambda c: runner) == 0
    assert "notified" not in json.loads(capsys.readouterr().out) and not out.exists()

    cfg = write_config(tmp_path, repos, notify_section(out, foreground="true", default_reply_to='"ops-room"'))
    head = repos["api"].commit({"server.py": "f = 2\n"}, "c2", branch="feat")
    runner = FakeRunner(script=[lambda req: output(verdict="comment")])
    payload = json.dumps({"project": "api", "pr": 4, "head_sha": head})
    assert main(["-c", cfg, "emit", "pr.synchronize", "--payload", payload], runner_factory=lambda c: runner) == 0
    assert json.loads(capsys.readouterr().out)["notified"] == {"ok": True}
    assert out.read_text().startswith("💬 Comment · pr:api#4 round 2")
    assert Path(f"{out}.to").read_text() == "ops-room"


def test_budget_deferral_is_pushed_and_failed_push_is_reported(tmp_path, repos, capsys):
    out = tmp_path / "pushed.txt"
    cfg = write_config(tmp_path, repos, notify_section(out), budget="monthly_usd = 0.4")
    head = repos["api"].commit({"server.py": "d = 1\n"}, "c", branch="feat")
    payload = json.dumps({"project": "api", "pr": 5, "head_sha": head, "reply_to": "chat-7"})
    assert main(["-c", cfg, "emit", "pr.opened", "--no-wait", "--payload", payload]) == 0
    assert main(["-c", cfg, "worker", "--once"]) == 0
    capsys.readouterr()
    assert out.read_text().startswith("⏸ Deferred · pr:api#5 event 1\nmonthly credit budget exhausted; retry after ")

    cfg = write_config(tmp_path, repos, notify_section(out, command="echo chat is down >&2; exit 7",
                                                       on='["failed"]'))
    assert main(["-c", cfg, "emit", "review.feedback", "--no-wait", "--payload",
                 json.dumps({"finding": "F-missing", "verdict": "open"})]) == 0
    assert main(["-c", cfg, "worker", "--once"]) == 0  # a failed push does not fail the worker
    captured = capsys.readouterr()
    assert "notify failed for event 2: exit 7: chat is down" in captured.err


def test_reply_to_must_be_a_short_string(tmp_path, repos):
    cfg = write_config(tmp_path, repos)
    assert main(["-c", cfg, "emit", "pr.opened", "--no-wait", "--payload",
                 json.dumps({"project": "api", "pr": 1, "reply_to": 42})]) == 2
    assert main(["-c", cfg, "emit", "pr.opened", "--no-wait", "--payload",
                 json.dumps({"project": "api", "pr": 1, "reply_to": "x" * 600})]) == 2


def test_notifier_filters_and_render_limits(tmp_path):
    store = Store(tmp_path / "db.sqlite")
    notifier = Notifier(NotifyConfig(command=("true",)), store)
    busy = Outcome(1, "deferred", "another worker is reviewing pr:api#1", details={"reason": "busy"})
    budget = Outcome(2, "deferred", "budget", details={"reason": "budget"})
    skipped = Outcome(3, "skipped", "no new commits")
    feedback = Outcome(4, "done", "F-1 marked wont_fix")
    assert [notifier.wants(o) for o in (busy, budget, skipped, feedback)] == [False, True, False, False]
    assert outcome_kind(feedback) == "done" and outcome_kind(Outcome(5, "done", "", round=1)) == "round"
    assert not Notifier(NotifyConfig(), store).wants(budget)
    failed = Outcome(6, "failed", "boom " * 500, review_key="pr:api#1")
    text = render_outcome(failed, store, max_chars=300)
    assert len(text) <= 300 and text.startswith("⚠️ Failed · pr:api#1 event 6") and text.endswith("…")
    store.close()


def test_a_task_shows_each_agents_use_in_its_unit():
    from review_agent.notify import render_outcome
    from review_agent.orchestrator import Outcome

    uses = [{"engine": "claude", "model": "m", "usd": 0.5},
            {"engine": "kimi", "model": "catpaw-cli/kimi-k3", "usd": 0.2, "unit": "额度", "units": 340.0,
             "show": "units", "budget": False}]
    text = render_outcome(Outcome(7, "done", "replied on thread 12", details={"usage": uses}), store=None)
    assert text.splitlines() == ["✔ replied on thread 12", "Use: claude $0.50 · kimi 340 额度 (budget $0.50)"]
    alone = render_outcome(Outcome(7, "done", "x", details={"usage": uses[:1]}), store=None)
    assert alone == "✔ x"
