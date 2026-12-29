"""The engine as the native macOS app runs it: starter config, shell mode and recovery after a quit."""

from __future__ import annotations

import http.client
import json
import os
import signal
import socket
import subprocess
import sys
import time
from datetime import timedelta

from conftest import make_config
from review_agent.cli import main
from review_agent.config import load_config
from review_agent.store import Store
from test_cli import write_config


def test_init_writes_a_starter_that_loads(tmp_path, capsys):
    path = tmp_path / "conf" / "review-agent.toml"
    assert main(["-c", str(path), "init", "--language", "Chinese"]) == 0
    assert json.loads(capsys.readouterr().out) == {"config": str(path), "written": True}
    cfg = load_config(path)
    assert cfg.review.language == "Chinese" and cfg.auth.mode == "subscription" and cfg.projects == {}
    path.write_text("# mine\n")
    assert main(["-c", str(path), "init"]) == 0
    assert json.loads(capsys.readouterr().out)["written"] is False and path.read_text() == "# mine\n"
    assert main(["-c", str(tmp_path / "other.toml"), "init", "--language", "x\"; y"]) == 2


def test_reviews_of_a_stopped_worker_are_resumed(tmp_path, repos):
    cfg = make_config(tmp_path, repos)
    store = Store(cfg.state_dir / "review-agent.db")
    host = socket.gethostname()
    store.ensure_review("pr:api#1")
    store.ensure_review("pr:web#2")
    for key, owner in (("pr:api#1", f"{host}:999991"), ("pr:web#2", f"{host}:{os.getpid()}")):
        store.acquire_lease(key, owner, timedelta(hours=3))
        event, _ = store.enqueue_event("pr.opened", {}, subject=key.removeprefix("pr:"))
        store.claim_event(event)
        store.start_round(key, trigger_event=event, trigger="pr.opened", heads={})
    store.acquire_lease("pr:api#9", "other-host:999991", timedelta(hours=3))

    assert store.recover_orphans(host, lambda pid: pid == os.getpid()) == ["pr:api#1"]
    events = {e["subject"]: e["status"] for e in store.list_events(limit=10)}
    assert events == {"api#1": "queued", "web#2": "running"}
    assert store.rounds("pr:api#1")[0]["status"] == "failed" and store.rounds("pr:web#2")[0]["status"] == "running"
    assert {r["key"] for r in store.db.execute("SELECT key FROM leases")} == {"pr:web#2", "pr:api#9"}
    store.close()


def test_shell_mode_reports_ready_and_ends_with_its_app(tmp_path, repos):
    cfg = write_config(tmp_path, repos)
    # A stand-in for the app: starts the engine, passes on its ready line and pid, and exits.
    app = subprocess.Popen([sys.executable, "-c", (
        "import subprocess, sys\n"
        f"p = subprocess.Popen([sys.executable, '-m', 'review_agent', '-c', {cfg!r}, 'app', '--shell'],"
        " stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)\n"
        "line = p.stdout.readline().decode()\n"
        "print(p.pid, flush=True)\n"
        "print(line, end='', flush=True)\n"
        "sys.stdin.readline()\n")], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    engine = int(app.stdout.readline())
    try:
        ready = json.loads(app.stdout.readline())
        assert ready["ready"] and ready["host"] == "127.0.0.1" and ready["port"] > 0
        assert ready["config"] == cfg and ready["state_dir"] == str(tmp_path / "state")
        conn = http.client.HTTPConnection("127.0.0.1", ready["port"], timeout=10)
        conn.request("GET", "/api/overview", headers={"X-Review-Token": ready["token"],
                                                      "Host": f"127.0.0.1:{ready['port']}"})
        overview = json.loads(conn.getresponse().read())
        assert overview["version"] == ready["version"] and overview["reviews"] == []
        assert overview["projects"] == ["api"]
        conn.close()
        app.stdin.close()                # the app quits
        assert app.wait(timeout=10) == 0
        deadline = time.monotonic() + 15
        while _running(engine) and time.monotonic() < deadline:
            time.sleep(0.2)
        assert not _running(engine), "the engine outlived its app"
    finally:
        if _running(engine):
            os.kill(engine, signal.SIGKILL)


def _running(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    # A zombie of an exited child of ours does not count.
    if sys.platform == "darwin":
        state = subprocess.run(["ps", "-p", str(pid), "-o", "stat="], capture_output=True, text=True).stdout.strip()
        return bool(state) and not state.startswith("Z")
    with open(f"/proc/{pid}/stat") as fh:
        return fh.read().split(") ")[-1][0] != "Z"
