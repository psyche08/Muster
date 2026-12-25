"""MCode PRs: projects made from the repository name, PR data from
`tusk-mcode view`, findings posted, resolved and the PR approved through it.

A fake tusk-mcode (a Python script) answers from a JSON file and logs every
call; git runs against a local repository with MCode's PR ref layout."""

from __future__ import annotations

import json
from dataclasses import replace
import stat
import subprocess
import sys
from pathlib import Path

import pytest

from conftest import FakeRunner, Repo, finding, make_config, output
from review_agent import mcode
from review_agent.config import ConfigError
from review_agent.notify import render_outcome
from review_agent.prompts import FIX_SCHEMA, THREAD_SCHEMA
from review_agent.orchestrator import EventError, Orchestrator
from review_agent.store import Store

FAKE_TOOL = r'''#!{python}
import json, sys
state_path, log_path = {state!r}, {log!r}
state = json.load(open(state_path))
args = sys.argv[1:]
cmd = args[0]
opts = dict(zip(args[1::2], args[2::2]))
entry = {{"cmd": cmd, "opts": opts}}
if "--file" in opts:
    entry["items"] = json.load(open(opts["--file"]))
open(log_path, "a").write(json.dumps(entry, ensure_ascii=False) + "\n")
if cmd == "view":
    print(json.dumps(state["view"]))
elif cmd == "list":
    comments = state.get("comments", [])
    if "--comment" in opts:
        if int(opts["--comment"]) in state.get("deleted", []):
            sys.exit(3)
        comments = state.get("threads", {{}}).get(opts["--comment"], comments)
    print(json.dumps({{"me": state["me"], "state": state["view"]["state"],
                      "head": state["view"]["fromRef"]["commitId"], "comments": comments}}))
elif cmd == "reply":
    print(json.dumps({{"id": 777}}))
elif cmd == "resolve":
    print(json.dumps({{"resolved": True}}))
elif cmd == "post":
    off = state.get("off_diff", [])
    posted = [{{"path": i["path"], "line": i["line"], "side": "new", "id": 500 + n}}
              for n, i in enumerate(entry["items"]) if i["line"] not in off]
    skipped = [{{"path": i["path"], "line": i["line"], "reason": "not in the diff"}}
               for i in entry["items"] if i["line"] in off]
    print(json.dumps({{"posted": posted, "skipped": skipped}}))
elif cmd == "approve":
    state["view"]["reviewers"][0]["approved"] = True
    json.dump(state, open(state_path, "w"))
    print(json.dumps({{"approved": True}}))
else:
    print(json.dumps({{"id": 900}}))
'''


class FakeMcode:
    def __init__(self, tmp_path: Path, head: str, base: str = "main") -> None:
        self.state = tmp_path / "mcode-state.json"
        self.log = tmp_path / "mcode-calls.jsonl"
        self.tool = tmp_path / "tusk-mcode"
        self.tool.write_text(FAKE_TOOL.format(python=sys.executable, state=str(self.state), log=str(self.log)))
        self.tool.chmod(self.tool.stat().st_mode | stat.S_IEXEC)
        self.write(view={
            "id": 7, "title": "Rename id", "description": "Why.", "state": "OPEN",
            "author": {"mis": "dev-a", "name": "Dev A"},
            "fromRef": {"branch": "feat", "commitId": head, "repo": "sec/api"},
            "toRef": {"branch": base, "commitId": "0" * 40, "repo": "sec/api"},
            "reviewers": [{"mis": "me-x", "approved": False}],
        }, me="me-x", comments=[])

    def write(self, **state) -> None:
        self.state.write_text(json.dumps(state))

    def read(self) -> dict:
        return json.loads(self.state.read_text())

    def calls(self) -> list[dict]:
        return [json.loads(line) for line in self.log.read_text().splitlines()] if self.log.exists() else []


@pytest.fixture
def mc(tmp_path, repos, clock):
    upstream = Repo(tmp_path / "mcode" / "sec" / "api")
    upstream.commit({"server.py": "def handler(req):\n    return {'id': req.id}\n"}, "base")
    head = upstream.commit({"server.py": "def handler(req):\n    return {'id': req.ident}\n"}, "rename",
                           branch="feat")
    subprocess.run(["git", "update-ref", "refs/pull-requests/7/from", head], cwd=upstream.path, check=True)
    fake = FakeMcode(tmp_path, head)
    cfg = make_config(tmp_path, repos, review={"resume_sessions": True, "publish": ["file", "mcode"]},
                      mcode={"repos": ["sec/*"], "git_url": str(tmp_path / "mcode") + "/{repo}",
                             "tool": str(fake.tool), "git_author": "Me X <me-x@example.invalid>"})
    store = Store(cfg.state_dir / "review-agent.db", clock=clock)
    runner = FakeRunner()
    yield cfg, store, runner, Orchestrator(cfg, store, runner), fake, upstream, head
    store.close()


async def emit(orch, type_, payload):
    event_id, _ = orch.emit(type_, payload)
    return await orch.process(event_id)


def test_project_names():
    assert mcode.project_name("sec/moa-server-v3") == "mc-sec-moa-server-v3"
    long = mcode.project_name("platform-infrastructure/very-long-repository-name-here")
    assert len(long) <= 40 and long.startswith("mc-platform")
    assert long != mcode.project_name("platform-infrastructure/very-long-repository-name-there")


def test_config(tmp_path, repos):
    cfg = make_config(tmp_path, repos, mcode={"repos": ["*/*"], "git_url": "ssh://git@git.example.com/{repo}.git"})
    assert cfg.mcode.language == "简体中文" and cfg.mcode.tool.endswith("tusk-mcode")
    with pytest.raises(ConfigError, match="repos is empty"):
        make_config(tmp_path, repos, review={"publish": ["mcode"]})
    with pytest.raises(ConfigError, match="needs git_url"):
        make_config(tmp_path, repos, mcode={"repos": ["*/*"]})
    with pytest.raises(ConfigError, match="min_severity"):
        make_config(tmp_path, repos, mcode={"repos": ["*/*"], "git_url": "x/{repo}", "min_severity": "low"})


def test_unlisted_repository_is_refused(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    with pytest.raises(EventError, match="not in mcode.repos"):
        orch.emit("pr.opened", {"project": "mcode", "repo": "other/api", "pr": 1})
    with pytest.raises(EventError, match="not in mcode.repos"):
        orch.emit("pr.opened", {"project": "mcode", "repo": "../x", "pr": 1})


async def test_review_posts_resolves_and_approves(mc, tmp_path):
    cfg, store, runner, orch, fake, upstream, head = mc
    fake.write(**{**fake.read(), "comments": [
        {"id": 40, "author": "dev-b", "path": "server.py", "line": 2, "text": "Why ident?"},
        {"id": 41, "author": "me-x", "ai": True, "text": "【AI 审查·建议】old"},
    ]})

    def round1(req):
        assert "简体中文" in req.system_prompt
        assert "MCode" in req.prompt and "Why ident?" in req.prompt and "old" not in req.prompt
        return output(verdict="request_changes", findings=[
            finding("mc-sec-api", "Attribute ident does not exist"),
            finding("mc-sec-api", "Add an ADR", file="", line=None, severity="minor", category="docs"),
            finding("mc-sec-api", "Spacing", line=1, severity="nit", category="style"),
        ])

    runner.script.append(round1)
    first = await emit(orch, "pr.opened", {"project": "mcode", "repo": "sec/api", "pr": 7, "head_sha": head[:12],
                                          "notice": "★ ...", "source": "tusk"})
    assert first.status == "done", first.message
    assert first.review_key == "pr:mc-sec-api#7"
    pr = store.get_pr("mc-sec-api", 7)
    assert (pr["base_ref"], pr["author"], pr["head_sha"]) == ("main", "dev-a", head)

    calls = fake.calls()
    posts = [c for c in calls if c["cmd"] == "post"]
    assert len(posts) == 1 and posts[0]["opts"]["--head"] == head
    assert [i["text"].split("】")[0] for i in posts[0]["items"]] == ["【AI 审查·阻塞"]  # the nit stays in the report
    docs = [c for c in calls if c["cmd"] == "comment"]
    assert len(docs) == 1 and docs[0]["opts"]["--text"].startswith("【AI 审查·文档】Add an ADR")
    assert not [c for c in calls if c["cmd"] == "approve"]  # a blocker is open
    published = first.details["published"]["mcode"]
    assert published["approved"] == "skipped: 1 blocking finding(s) open"
    text = render_outcome(first, store)
    assert "MCode: 1 line comment(s) posted" in text and "docs comment posted" in text

    # The author fixes it; the next round resolves the AI comment and approves.
    head2 = upstream.commit({"server.py": "def handler(req):\n    return {'id': req.id}\n"}, "fix", branch="feat")
    subprocess.run(["git", "update-ref", "refs/pull-requests/7/from", head2], cwd=upstream.path, check=True)
    state = fake.read()
    state["view"]["fromRef"]["commitId"] = head2
    fake.write(**state)
    blocker = next(f for f in store.findings(first.review_key) if f["severity"] == "major")
    runner.script.append(lambda req: output(verdict="approve", previous_findings=[
        {"id": blocker["id"], "status": "resolved", "note": "Fixed."}]))
    second = await emit(orch, "pr.synchronize", {"project": "mcode", "repo": "sec/api", "pr": 7, "head_sha": head2})
    assert second.status == "done", second.message
    calls = fake.calls()[len(calls):]
    assert [c["cmd"] for c in calls if c["cmd"] in ("post", "resolve", "comment", "approve")] == \
        ["resolve", "comment", "approve"]
    assert next(c for c in calls if c["cmd"] == "resolve")["opts"]["--comment"] == "500"
    assert next(c for c in calls if c["cmd"] == "comment")["opts"]["--text"] == "通过"
    assert second.details["published"]["mcode"]["approved"] == "approved"


async def test_a_finding_off_the_diff_goes_into_the_general_comment(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    fake.write(**{**fake.read(), "off_diff": [40]})
    runner.script.append(lambda req: output(verdict="comment", findings=[
        finding("mc-sec-api", "Mobile still waits", line=40, severity="minor"),
        finding("mc-sec-api", "Doc says MTU errors", file="docs/a.md", line=None, severity="minor",
                category="docs"),
        finding("mc-sec-api", "Spacing", line=1, severity="minor", category="style"),
    ]))
    out = await emit(orch, "pr.opened", {"project": "mcode", "repo": "sec/api", "pr": 7, "head_sha": head})
    assert out.status == "done", out.message
    calls = fake.calls()
    [post] = [c for c in calls if c["cmd"] == "post"]
    assert sorted(i["line"] for i in post["items"]) == [1, 40]
    [general] = [c["opts"]["--text"] for c in calls if c["cmd"] == "comment" and "AI 审查" in c["opts"]["--text"]]
    assert "`docs/a.md`\n【AI 审查·文档】Doc says MTU errors" in general
    assert "`server.py:40`\n【AI 审查·建议】Mobile still waits" in general
    published = out.details["published"]["mcode"]
    assert [p["place"] for p in published["posted"]] == ["server.py:1"]


async def test_stale_or_closed_pr_is_skipped(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    stale = await emit(orch, "pr.synchronize", {"project": "mcode", "repo": "sec/api", "pr": 7, "head_sha": "abc1234"})
    assert stale.status == "skipped" and "newer head" in stale.message
    state = fake.read()
    state["view"]["state"] = "MERGED"
    fake.write(**state)
    closed = await emit(orch, "pr.synchronize", {"project": "mcode", "repo": "sec/api", "pr": 7})
    assert closed.status == "skipped" and "MERGED" in closed.message
    assert store.get_pr("mc-sec-api", 7)["state"] == "merged"
    assert runner.requests == []


async def test_a_new_process_knows_the_project(mc, clock):
    cfg, store, runner, orch, fake, upstream, head = mc
    orch.emit("pr.opened", {"project": "mcode", "repo": "sec/api", "pr": 7, "no": "process"})
    del cfg.projects["mc-sec-api"]  # as in a worker that started before the event
    runner.script.append(lambda req: output())
    outcome = await orch.process()
    assert outcome.status == "done", outcome.message


async def test_own_pr_is_not_approved(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    state = fake.read()
    state["view"]["author"]["mis"] = "me-x"
    fake.write(**state)
    runner.script.append(lambda req: output(verdict="approve"))
    outcome = await emit(orch, "pr.opened", {"project": "mcode", "repo": "sec/api", "pr": 7})
    assert outcome.status == "done", outcome.message
    assert not [c for c in fake.calls() if c["cmd"] in ("comment", "approve", "post")]
    assert "approved" not in outcome.details["published"]["mcode"]


UPDATED = """📨 Tusk补发：Pull request源分支已更新
[原commit] e27168039a130bde55fd6114449531c2dd7b4560
[新commit] c162993e582a7ccf51bdc7df12bb4f673e7066e1
[标   题]  feature idcAgent
[目标仓库]  sec/moa-server-v3
[目标分支]  master
[链   接]  https://code.example.com/code/repo-detail/sec/moa-server-v3/pr/397
"""
CREATED = """📨 dev-a创建了Pull request
[标   题]  feature oversea hidden
[来源仓库]  sec/moa_refactoring
[链   接]  https://code.example.com/code/repo-detail/sec/moa_refactoring/pr/1532
"""


def test_notices():
    assert mcode.parse_notice(UPDATED) == ("pr.synchronize", {
        "project": "mcode", "repo": "sec/moa-server-v3", "pr": 397,
        "head_sha": "c162993e582a7ccf51bdc7df12bb4f673e7066e1"})
    assert mcode.parse_notice(CREATED) == ("pr.opened", {"project": "mcode", "repo": "sec/moa_refactoring",
                                                         "pr": 1532})
    assert mcode.parse_notice("📨 您的Pull request已合并\n" + CREATED.split("\n", 1)[1]) is None
    assert mcode.parse_notice("📨 dev-a创建了Pull request\nno link") is None
    assert mcode.parse_notice("") is None


def test_notice_command(mc, tmp_path, monkeypatch, capsys):
    import io
    from review_agent import cli
    cfg, store, runner, orch, fake, upstream, head = mc
    path = tmp_path / "review-agent.toml"
    path.write_text(f"""state_dir = "{tmp_path / 'cli-state'}"
[auth]
mode = "api_key"
api_key_env = "TEST_REVIEW_KEY"
[sandbox]
backend = "local"
[review]
publish = ["file"]
[mcode]
repos = ["sec/*"]
git_url = "{tmp_path / 'mcode'}/{{repo}}"
tool = "{fake.tool}"
""")
    monkeypatch.setattr("sys.stdin", io.StringIO("📨 您的Pull request已合并\n[链   接]  x/repo-detail/sec/api/pr/7"))
    assert cli.main(["-c", str(path), "--format", "im", "mcode-notice"]) == 0
    assert "skipped" in capsys.readouterr().out
    text = CREATED.replace("sec/moa_refactoring/pr/1532", "sec/api/pr/7")
    monkeypatch.setattr("sys.stdin", io.StringIO(text))
    assert cli.main(["-c", str(path), "--format", "im", "mcode-notice", "--no-wait",
                     "--delivery-id", "tusk-run-1"]) == 0
    out = capsys.readouterr().out
    assert "mc-sec-api#7" in out, out


THREAD_NOTICE = ("📨 dev-b回复了您的评论\n[评论内容]  It is fixed now\n"
                 "https://dev.example.com/code/repo-detail/sec/api/pr/7/diff?commentId={id}")


def thread_state(fake, *, root_state="open", root_author="me-x", replies=("It is fixed now",)):
    root = {"id": 41, "author": root_author, "ai": root_author == "me-x", "path": "server.py", "line": 2,
            "state": root_state, "text": "【AI 审查·阻塞】Attribute ident does not exist"}
    rest = [{"id": 50 + n, "author": "dev-b", "reply_to": 41, "text": t} for n, t in enumerate(replies)]
    state = fake.read()
    state["threads"] = {str(c["id"]): [root, *rest] for c in [root, *rest]}
    fake.write(**state)


def test_thread_notices():
    for first in ("dev-b回复了您的评论", "dev-b评论了您的Pull request", "dev-b为您的Pull request创建了待解决问题",
                  "dev-b更新了待解决问题", "dev-b回复了Pull request上的评论", "dev-b评论了Pull request"):
        parsed = mcode.parse_notice(f"📨 {first}\n[标   题]  x\n"
                                    "https://dev.example.com/code/repo-detail/sec/api/pr/7/diff?commentId=52")
        assert parsed == ("pr.thread", {"project": "mcode", "repo": "sec/api", "pr": 7, "notice": first,
                                        "comment": 52}), first


async def test_my_thread_is_resolved_when_they_are_right(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    thread_state(fake)

    def check(req):
        assert req.output_schema is THREAD_SCHEMA and "resolve:" in req.prompt and "It is fixed now" in req.prompt
        assert "<- this notice" in req.prompt
        return {"holds": "yes", "action": "resolve", "reply": "", "reason": "fixed",
                "assessment": "server.py:2 now reads req.id."}

    runner.script.append(check)
    kind, payload = mcode.parse_notice(THREAD_NOTICE.format(id=50))
    out = await emit(orch, kind, payload)
    assert out.status == "done", out.message
    assert "holds; thread #41 resolved" in out.message
    resolves = [c for c in fake.calls() if c["cmd"] == "resolve"]
    assert [c["opts"]["--comment"] for c in resolves] == ["41"]
    again = await emit(orch, kind, {**payload, "comment": 50})
    assert again.status == "skipped" and "nothing new" in again.message


@pytest.mark.parametrize(("reason", "outcome"), [
    ("fixed", "fixed"), ("not_a_problem", "false_positive"), ("accepted", "wont_fix"), (None, "unclear")])
async def test_a_settled_thread_says_what_became_of_its_finding(mc, reason, outcome):
    cfg, store, runner, orch, fake, upstream, head = mc
    thread_state(fake)
    kind, payload = mcode.parse_notice(THREAD_NOTICE.format(id=50))
    project = mcode.project_name("sec/api")
    store.upsert_pr(project, 7, head_sha=head)
    store.ensure_review(f"pr:{project}#7")
    row = store.insert_finding(f"pr:{project}#7", 1, {
        **finding(project, "Attribute ident does not exist"), "pr": 7, "fingerprint": "x"})
    fid = row if isinstance(row, str) else row["id"]
    store.set_meta(mcode.COMMENT_PREFIX + fid, "41")
    runner.script.append(lambda req: {"holds": "yes", "action": "resolve", "reply": "", "assessment": "Settled.",
                                      **({"reason": reason} if reason else {})})
    out = await emit(orch, kind, payload)
    assert out.status == "done", out.message
    got = store.get_finding(fid)
    assert (got["status"], got["outcome"], got["outcome_by"]) == ("resolved", outcome, "thread")


async def test_my_thread_gets_a_reply_when_they_are_wrong(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    thread_state(fake, replies=("ident is right",))
    runner.script.append(lambda req: {"holds": "no", "action": "reply", "reply": "server.py:2 still reads req.ident.",
                                      "assessment": "Still broken."})
    out = await emit(orch, *mcode.parse_notice(THREAD_NOTICE.format(id=50)))
    assert out.status == "done" and "replied in thread #41" in out.message
    [reply] = [c for c in fake.calls() if c["cmd"] == "reply"]
    assert reply["opts"]["--comment"] == "50" and reply["opts"]["--text"] == "server.py:2 still reads req.ident."


async def test_a_thread_i_did_not_start_is_only_reported(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    thread_state(fake, root_author="dev-c", root_state="open")

    def check(req):
        assert "I did not start this thread" in req.prompt and "resolve:" not in req.prompt
        return {"holds": "partly", "action": "resolve", "reply": "x", "assessment": "Half right."}

    runner.script.append(check)
    out = await emit(orch, *mcode.parse_notice(THREAD_NOTICE.format(id=50)))
    assert out.status == "done" and "(not mine): holds in part; nothing posted" in out.message
    assert not [c for c in fake.calls() if c["cmd"] in ("reply", "resolve", "comment")]


async def test_my_own_or_a_deleted_comment_needs_no_turn(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    thread_state(fake)
    state = fake.read()
    state["deleted"] = [60]
    fake.write(**state)
    own = await emit(orch, *mcode.parse_notice(THREAD_NOTICE.format(id=41)))
    assert own.status == "skipped" and "my own comment" in own.message
    gone = await emit(orch, *mcode.parse_notice(THREAD_NOTICE.format(id=60)))
    assert gone.status == "done" and "was deleted" in gone.message


FIX_NOTICE = ("📨 Tusk补发：AI 审查在您的Pull request上提了 2 个待解决问题\n[标   题]  Rename id\n"
              "[来源仓库]  sec/api\n[来源分支]  feat\n"
              "[链   接]  https://dev.example.com/code/repo-detail/sec/api/pr/7\n"
              "[问题 1] commentId=41 server.py:2 【AI 审查·阻塞】\n[问题 2] commentId=60\n")


def my_pr(fake, upstream):
    """The PR is mine, with one open AI issue (41) and one deleted (60)."""
    state = fake.read()
    state["view"]["author"] = {"mis": "me-x", "name": "Me"}
    state["deleted"] = [60]
    state["threads"] = {"41": [{"id": 41, "author": "me-x", "ai": True, "path": "server.py", "line": 2,
                                "state": "open", "text": "【AI 审查·阻塞】Attribute ident does not exist"}]}
    fake.write(**state)
    # The fake MCode remote is a working repository: let it take a push to feat.
    subprocess.run(["git", "checkout", "-q", "--detach"], cwd=upstream.path, check=True)


def fix_turn(verdict="holds", tests="passed", edit=True):
    def turn(req):
        assert req.output_schema is FIX_SCHEMA and req.writable and req.stage == "fix"
        assert req.subject == "api PR 7"   # the repository's name, not the project's key
        assert "Attribute ident does not exist" in req.prompt and "#60" not in req.prompt
        target = req.cwd / "mc-sec-api" / "server.py"
        if edit:
            target.write_text(target.read_text().replace("req.ident", "req.id"))
        return {"items": [{"comment": 41, "verdict": verdict, "changed": edit, "reason": "server.py:2 reads ident."}],
                "tests": tests, "test_notes": "pytest -q", "commit_message": "Read req.id again (41)",
                "summary": "Fixed."}
    return turn


def test_fix_notice():
    kind, payload = mcode.parse_notice(FIX_NOTICE)
    assert kind == "pr.fix" and payload["repo"] == "sec/api" and payload["pr"] == 7
    assert payload["comments"] == [41, 60]


async def test_an_issue_on_my_pr_is_fixed_and_pushed(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    my_pr(fake, upstream)
    runner.script.append(fix_turn())
    out = await emit(orch, *mcode.parse_notice(FIX_NOTICE))
    assert out.status == "done", out.message
    assert "pushed" in out.message and "#41: holds (changed)" in out.message and "#60 deleted" in out.message
    pushed = subprocess.run(["git", "log", "-1", "--format=%s", "feat"], cwd=upstream.path, capture_output=True,
                            text=True, check=True).stdout.strip()
    assert pushed == "Read req.id again (41)"
    author = subprocess.run(["git", "log", "-1", "--format=%an <%ae>", "feat"], cwd=upstream.path,
                            capture_output=True, text=True, check=True).stdout.strip()
    assert author == "Me X <me-x@example.invalid>"
    shown = subprocess.run(["git", "show", "feat:server.py"], cwd=upstream.path, capture_output=True, text=True,
                           check=True).stdout
    assert "req.id}" in shown
    again = await emit(orch, "pr.fix", {"project": "mcode", "repo": "sec/api", "pr": 7, "comments": [41]})
    assert again.status == "skipped" and "handled at this head" in again.message


async def test_failed_tests_leave_the_branch_alone(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    my_pr(fake, upstream)
    runner.script.append(fix_turn(tests="failed"))
    out = await emit(orch, *mcode.parse_notice(FIX_NOTICE))
    assert out.status == "done" and "tests failed, nothing committed" in out.message and "req.id" in out.message
    tip = subprocess.run(["git", "rev-parse", "feat"], cwd=upstream.path, capture_output=True, text=True,
                         check=True).stdout.strip()
    assert tip == head
    checkout = orch.workspaces.review_dir("pr:mc-sec-api#7 fix") / "mc-sec-api"
    assert subprocess.run(["git", "status", "--porcelain"], cwd=checkout, capture_output=True, text=True,
                          check=True).stdout == ""


async def test_issues_on_someone_elses_pr_are_not_fixed(mc):
    cfg, store, runner, orch, fake, upstream, head = mc
    out = await emit(orch, *mcode.parse_notice(FIX_NOTICE))
    assert out.status == "skipped" and "not my PR" in out.message and not runner.requests


async def test_no_commit_without_an_identity(mc, monkeypatch, tmp_path):
    cfg, store, runner, orch, fake, upstream, head = mc
    monkeypatch.setenv("GIT_CONFIG_GLOBAL", str(tmp_path / "no-gitconfig"))
    monkeypatch.setenv("GIT_CONFIG_NOSYSTEM", "1")
    orch.cfg = replace(cfg, mcode=replace(cfg.mcode, git_author=""))
    my_pr(fake, upstream)
    runner.script.append(fix_turn())
    out = await emit(orch, *mcode.parse_notice(FIX_NOTICE))
    assert out.status == "done" and "no commit identity" in out.message
    tip = subprocess.run(["git", "rev-parse", "feat"], cwd=upstream.path, capture_output=True, text=True,
                         check=True).stdout.strip()
    assert tip == head


def test_a_long_finding_is_posted_whole():
    from review_agent.mcode import comment_text

    detail = "第 169 行不检查托管是否已失效。" * 60
    text = comment_text({"category": "logic", "severity": "blocker", "title": "自动恢复永远不会触发",
                         "detail": detail, "suggestion": "先排除这两种状态。"})
    assert detail in text and text.endswith("建议：先排除这两种状态。") and "…" not in text
