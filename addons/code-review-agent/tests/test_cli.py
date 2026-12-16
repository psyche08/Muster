from __future__ import annotations

import json

from conftest import FakeRunner, finding, output
from review_agent.cli import main


def write_config(tmp_path, repos, extra: str = "") -> str:
    path = tmp_path / "review-agent.toml"
    path.write_text(f"""
state_dir = "{tmp_path / 'state'}"
[auth]
mode = "api_key"
api_key_env = "TEST_REVIEW_KEY"
[budget]
monthly_usd = 10.0
per_round_usd = 2.0
[sandbox]
backend = "local"
[projects.api]
repo = "{repos['api'].path}"
fetch_pr_refs = false
steps = {{ build = "true" }}
{extra}
""")
    return str(path)


def run(argv, capsys, runner=None):
    code = main(argv, runner_factory=lambda cfg: runner)
    out = capsys.readouterr().out
    return code, (json.loads(out) if out.strip() else None)


def test_emit_runs_round_and_reports(tmp_path, repos, capsys):
    cfg = write_config(tmp_path, repos)
    head = repos["api"].commit({"server.py": "z = 1\n"}, "c", branch="feat")
    runner = FakeRunner(script=[lambda req: output(verdict="request_changes", findings=[finding("api", "Bad z")])])
    payload = json.dumps({"project": "api", "pr": 1, "head_sha": head, "title": "Add z"})
    code, out = run(["-c", cfg, "emit", "pr.opened", "--payload", payload, "--delivery-id", "gh-1"], capsys, runner)
    assert code == 0 and out["verdict"] == "request_changes" and out["round"] == 1

    # A repeated delivery is not handled twice.
    code, out = run(["-c", cfg, "emit", "pr.opened", "--payload", payload, "--delivery-id", "gh-1"], capsys, runner)
    assert code == 0 and out["status"] == "duplicate"

    code, out = run(["-c", cfg, "findings", "pr:api#1"], capsys)
    assert [f["title"] for f in out] == ["Bad z"]
    fid = out[0]["id"]

    code, out = run(["-c", cfg, "emit", "review.feedback", "--payload",
                     json.dumps({"finding": fid, "verdict": "wont_fix", "note": "Legacy path"})], capsys)
    assert code == 0 and "wont_fix" in out["message"]

    code, out = run(["-c", cfg, "budget"], capsys)
    assert out["spent_usd"] == 0.25 and out["auth_mode"] == "api_key"

    code, out = run(["-c", cfg, "status", "pr:api#1"], capsys)
    assert out["rounds"][0]["verdict"] == "request_changes"

    code, out = run(["-c", cfg, "memory", "list"], capsys)
    assert out[0]["kind"] == "false_positive"


def test_queue_then_worker(tmp_path, repos, capsys):
    cfg = write_config(tmp_path, repos)
    head = repos["api"].commit({"server.py": "q = 1\n"}, "c", branch="feat")
    code, out = run(["-c", cfg, "emit", "pr.opened", "--no-wait", "--payload",
                     json.dumps({"project": "api", "pr": 2, "head_sha": head})], capsys)
    assert code == 0 and out["status"] == "queued"
    runner = FakeRunner(script=[lambda req: output(verdict="approve")])
    assert main(["-c", cfg, "worker", "--once"], runner_factory=lambda c: runner) == 0
    assert '"verdict": "approve"' in capsys.readouterr().out


def test_usage_errors(tmp_path, repos, capsys):
    cfg = write_config(tmp_path, repos)
    assert main(["-c", cfg, "emit", "pr.opened", "--payload", "{not json"]) == 2
    assert main(["-c", cfg, "emit", "pr.opened", "--payload", json.dumps({"project": "nope", "pr": 1})]) == 2
    assert main(["-c", str(tmp_path / "missing.toml"), "budget"]) == 2


def test_budget_deferral_exit_code(tmp_path, repos, capsys):
    cfg = write_config(tmp_path, repos)
    text = open(cfg).read().replace("monthly_usd = 10.0", "monthly_usd = 0.4")
    open(cfg, "w").write(text)
    head = repos["api"].commit({"server.py": "d = 1\n"}, "c", branch="feat")
    code, out = run(["-c", cfg, "emit", "pr.opened", "--payload",
                     json.dumps({"project": "api", "pr": 3, "head_sha": head})], capsys, FakeRunner())
    assert code == 3 and out["status"] == "deferred"
