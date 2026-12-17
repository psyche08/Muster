from __future__ import annotations

import asyncio
import os
import time

import pytest

from conftest import APP, TOKEN, text_of
from ax_agent import muster as muster_mod
from ax_agent.cli import build_parser
from ax_agent.muster import (AxOutcome, AxSession, MusterCli, MusterError, MusterKilled, MusterTimeout,
                             MusterUncertain, child_env, find_muster, valid_bundle_id)
from ax_agent.tools import AxTools


def test_find_muster_order(tmp_path, monkeypatch):
    assert find_muster({"MUSTER_CLI": "/opt/muster/bin/muster", "PATH": "/usr/bin"}) == "/opt/muster/bin/muster"
    bindir = tmp_path / "bin"
    bindir.mkdir()
    exe = bindir / "muster"
    exe.write_text("#!/bin/sh\n")
    exe.chmod(0o755)
    assert find_muster({"PATH": str(bindir)}) == str(exe)
    monkeypatch.setattr(muster_mod, "APP_BUNDLE_CLI", str(exe))
    assert find_muster({"PATH": str(tmp_path / "empty")}) == str(exe)
    monkeypatch.setattr(muster_mod, "APP_BUNDLE_CLI", str(tmp_path / "missing"))
    with pytest.raises(MusterError, match="not found"):
        find_muster({"PATH": str(tmp_path / "empty")})


def test_child_env_is_an_allowlist():
    env = child_env({
        "PATH": "/usr/bin", "HOME": "/Users/example", "USER": "example", "LANG": "en_US.UTF-8", "LC_ALL": "C",
        "TMPDIR": "/tmp/x", "MUSTER_DIR": "/var/muster", "MUSTER_CLI": "/x/muster",
        "MUSTER_API_TOKEN": "t", "MUSTER_SECRET": "s", "MUSTER_APPLE_CREDENTIALS_FILE": "/c", "MUSTER_KEY": "k",
        "ANTHROPIC_API_KEY": "k", "ANTHROPIC_BASE_URL": "http://x", "CLAUDE_CODE_OAUTH_TOKEN": "o",
        "SSH_AUTH_SOCK": "/s", "AWS_SECRET_ACCESS_KEY": "a", "PYTHONPATH": "/p",
    })
    assert set(env) == {"PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "MUSTER_DIR", "MUSTER_CLI"}


def test_session_parse_and_validation():
    now = time.time()
    s = AxSession.parse({"base_url": "http://127.0.0.1:47611/", "token": TOKEN, "model": " m ",
                         "expires_unix": str(int(now) + 60)}, now=now)
    assert s.base_url == "http://127.0.0.1:47611" and s.model == "m" and s.expires_unix == int(now) + 60
    assert TOKEN not in repr(s)
    for bad in ("https://api.example.com", "http://192.0.2.1:80", "http://127.0.0.1", "http://u:p@127.0.0.1:1",
                "http://127.0.0.1:1/v1", "http://127.0.0.1:1?x=1", "ftp://127.0.0.1:1", ""):
        with pytest.raises(MusterError, match="loopback"):
            AxSession.parse({"base_url": bad, "token": TOKEN})
    with pytest.raises(MusterError, match="no token"):
        AxSession.parse({"base_url": "http://127.0.0.1:1", "token": ""})
    with pytest.raises(MusterError, match="expired"):
        AxSession.parse({"base_url": "http://127.0.0.1:1", "token": TOKEN, "expires_unix": int(now) - 1}, now=now)


def test_cli_reads_json_replies(fake_muster):
    cli = MusterCli(str(fake_muster.path), environ=fake_muster.environ(ANTHROPIC_API_KEY="sk-should-not-pass"))
    session = cli.session()
    assert session.token == TOKEN
    apps = cli.apps()
    assert [a.bundle_id for a in apps] == [APP, "com.example.mail"]
    assert apps[0].allowed and not apps[1].allowed and apps[1].refused == "not on the list"
    snap = cli.snapshot(APP, max_nodes=99999)
    assert snap.capture == "c1" and snap.node("c1.1").title == "Save" and snap.node("c1.3").secure
    out = cli.press("c1.1", "op-1", app=APP)
    assert out.status == "applied" and out.op_id == "op-1" and not out.value_read
    out = cli.set_value("c1.2", "hello\nworld", "op-2", app=APP)
    assert out.value == "hello\nworld" and out.value_read
    cli.key("c1.2", "return", "op-3", app=APP)
    cli.focus("c1.2", "op-4", app=APP)
    cli.end_session(TOKEN)

    calls = fake_muster.calls()
    # Every write names the run's app.
    assert [c["argv"] for c in calls] == [
        ["ax", "session"], ["ax", "apps"], ["ax", "snapshot", APP, "--max-nodes", "4000"],
        ["ax", "press", "c1.1", "--app", APP, "--op", "op-1"],
        ["ax", "set-value", "c1.2", "--app", APP, "--op", "op-2"],
        ["ax", "key", "c1.2", "return", "--app", APP, "--op", "op-3"],
        ["ax", "focus", "c1.2", "--app", APP, "--op", "op-4"],
        ["ax", "end-session"],
    ]
    assert calls[4]["stdin"] == "hello\nworld"  # the text is on stdin, not in argv
    assert calls[7]["stdin"] == TOKEN + "\n"  # so is the token
    assert all(c["stdin"] == "" for i, c in enumerate(calls) if i not in (4, 7))
    for c in calls:
        assert "ANTHROPIC_API_KEY" not in c["env"]
        assert TOKEN not in " ".join(c["env"].values()) and TOKEN not in " ".join(c["argv"])
    with pytest.raises(MusterError, match="not a bundle id"):
        cli.press("c1.1", "op-5", app="--help")
    with pytest.raises(MusterError, match="session token"):
        cli.end_session("")
    assert len(fake_muster.calls()) == len(calls)


def test_outcome_value_means_nothing_unless_read_back():
    out = AxOutcome.parse({"status": "applied", "op_id": "x", "value": "stale", "value_read": False})
    assert out.value == "" and not out.value_read
    out = AxOutcome.parse({"status": "applied", "op_id": "x", "value": "new", "value_read": True})
    assert out.value == "new" and out.value_read


def test_cli_errors(fake_muster):
    cli = MusterCli(str(fake_muster.path), environ=fake_muster.environ())
    fake_muster.scenario["fail"] = {"press": {"stderr": "the reference expired", "code": 1}}
    fake_muster.scenario["raw"] = {"session": "token=abc not json", "apps": "[1, 2]",
                                   "focus": '{"status": "maybe", "op_id": "x"}'}
    fake_muster.save()
    with pytest.raises(MusterError) as info:
        cli.press("c1.1", "op-1", app=APP)
    assert "exit 1" in str(info.value) and "the reference expired" in str(info.value) and info.value.code == 1
    assert not isinstance(info.value, MusterUncertain)  # refused before acting
    with pytest.raises(MusterError, match="malformed JSON") as info:
        cli.session()
    assert "abc" not in str(info.value)  # stdout is never echoed
    with pytest.raises(MusterError, match="not an object"):
        cli.apps()
    # A write that exited 0 with a reply that cannot be read may have been done.
    with pytest.raises(MusterUncertain, match="unexpected reply"):
        cli.focus("c1.1", "op-2", app=APP)
    with pytest.raises(MusterError, match="not a reference"):
        cli.press("--help", "op-3", app=APP)
    with pytest.raises(MusterError, match="not one of"):
        cli.key("c1.1", "cmd+q", "op-4", app=APP)
    with pytest.raises(MusterError, match="not a bundle id"):
        cli.snapshot("-x")
    missing = MusterCli(os.fspath(fake_muster.path.parent / "nope"), environ=fake_muster.environ())
    with pytest.raises(MusterError, match="could not run"):
        missing.apps()


def test_cli_timeout_is_its_own_error(fake_muster):
    fake_muster.scenario["sleep"] = {"press": 3}
    fake_muster.save()
    cli = MusterCli(str(fake_muster.path), environ=fake_muster.environ(), timeout_s=0.5)
    with pytest.raises(MusterTimeout):
        cli.press("c1.1", "op-1", app=APP)


def test_cli_killed_by_a_signal_is_uncertain(fake_muster):
    fake_muster.scenario["kill"] = {"press": "SIGINT", "apps": "SIGTERM"}
    fake_muster.save()
    cli = MusterCli(str(fake_muster.path), environ=fake_muster.environ())
    with pytest.raises(MusterKilled, match="killed by signal") as info:
        cli.press("c1.1", "op-1", app=APP)
    assert isinstance(info.value, MusterUncertain) and info.value.code < 0
    with pytest.raises(MusterKilled):
        cli.apps()


def test_a_write_whose_outcome_was_lost_is_uncertain(fake_muster):
    # muster exits 3 when a write reached musterd and its outcome was lost; the reason is on stderr.
    lost = {"stderr": "the connection to musterd closed while the write ran", "code": 3}
    fake_muster.scenario["fail"] = {verb: lost for verb in ("press", "focus", "set-value", "key", "apps", "snapshot")}
    fake_muster.save()
    cli = MusterCli(str(fake_muster.path), environ=fake_muster.environ())
    for write in (lambda: cli.press("c1.1", "op-1", app=APP), lambda: cli.focus("c1.1", "op-2", app=APP),
                  lambda: cli.set_value("c1.1", "x", "op-3", app=APP), lambda: cli.key("c1.1", "tab", "op-4", app=APP)):
        with pytest.raises(MusterUncertain, match="outcome was lost") as info:
            write()
        assert info.value.code == 3 and "the connection to musterd closed" in str(info.value)
    # Exit 3 from a command that is not a write is an ordinary failure.
    for read in (cli.apps, lambda: cli.snapshot(APP)):
        with pytest.raises(MusterError) as info:
            read()
        assert not isinstance(info.value, MusterUncertain) and "exit 3" in str(info.value)

    # The tool records the write as unknown, with the CLI's reason.
    fake_muster.scenario["fail"] = {"press": lost}
    fake_muster.save()
    tools = AxTools(cli, app=APP, max_actions=5)
    asyncio.run(tools.snapshot({}))
    out = asyncio.run(tools.press({"ref": "c1.1"}))
    assert not out.get("is_error") and "may have been done" in text_of(out)
    (action,) = tools.actions_json()
    assert action["status"] == "unknown" and "the connection to musterd closed" in action["message"]
    assert tools.outcome_counts() == {"applied": 0, "rejected": 0, "unknown": 1, "error": 0}


def test_text_is_sent_as_strict_utf8(fake_muster):
    cli = MusterCli(str(fake_muster.path), environ=fake_muster.environ())
    text = "Caf\u00e9 \u4e16\u754c \U0001f600\nzwei"
    assert cli.set_value("c1.2", text, "op-1", app=APP).value == text
    assert fake_muster.calls()[-1]["stdin"] == text
    # A surrogate cannot be encoded: nothing is run, and nothing is sent with "?" in its place.
    with pytest.raises(MusterError, match="surrogate") as info:
        cli.set_value("c1.2", "a\ud800b", "op-2", app=APP)
    assert not isinstance(info.value, MusterUncertain)
    assert len(fake_muster.calls()) == 1


def test_bundle_ids_follow_musterd():
    # musterd's checked_bundle_id: ASCII letters, digits, ".", "_" and "-", at most
    # 255 characters, a dot that is neither first nor last.
    for good in ("com.vendor.my_app", "com.apple.TextEdit", "com.example.notes", "org.mozilla.firefox-esr", "a.b",
                 "_vendor.app", "x" * 253 + ".y"):
        assert valid_bundle_id(good), good
    for bad in ("", "TextEdit", "my_app", ".com.x", "com.x.", "com apple", "com.apple.TextEdit\" or anchor trusted",
                "com.\u4f8b\u5b50.app", "com/x.y", "com.x\n", " com.x", "x" * 254 + ".y", None):
        assert not valid_bundle_id(bad), bad
    # musterd also takes a leading "-"; the addon refuses it, so it can never be read as an option.
    assert not valid_bundle_id("-com.x") and not valid_bundle_id("--app.x")
    assert build_parser().parse_args(["run", "--app", "com.vendor.my_app", "t"]).app == "com.vendor.my_app"
