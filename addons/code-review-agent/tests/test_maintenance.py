"""Housekeeping: the schedule, closing finished PRs, tidying the memory."""

from __future__ import annotations

import asyncio
import json
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

import pytest

from conftest import Clock, FakeRunner, Repo, make_config, output, sh
from review_agent import maintenance
from review_agent.config import ConfigError
from review_agent.desktop_runner import session_name
from review_agent.orchestrator import Orchestrator
from review_agent.runner import AgentResult
from review_agent.store import Store
from review_agent.workspace import git

CST = timezone(timedelta(hours=8))


def at(text: str) -> datetime:
    return datetime.strptime(text, "%Y-%m-%d %H:%M").replace(tzinfo=CST)


@pytest.mark.parametrize("entries, now, slot", [
    (("12:00", "18:00", "22:00"), "2026-12-24 18:00", "2026-12-24 18:00"),
    (("12:00", "18:00", "22:00"), "2026-12-24 21:59", "2026-12-24 18:00"),
    (("12:00", "18:00", "22:00"), "2026-12-25 03:00", "2026-12-24 22:00"),
    (("2026-12-25 00:00",), "2026-12-24 23:59", None),
    (("2026-12-25 00:00",), "2026-12-25 00:00", "2026-12-25 00:00"),
    (("2026-12-25 00:00",), "2026-12-26 00:01", None),
    ((), "2026-12-25 00:00", None),
])
def test_due_is_the_latest_slot_that_has_come(entries, now, slot):
    assert maintenance.due(entries, at(now)) == (at(slot) if slot else None)


def test_a_slot_is_queued_once(tmp_path: Path, repos: dict[str, Repo], store: Store):
    cfg = make_config(tmp_path, repos, schedule={"close_prs": ["12:00", "18:00"], "tidy_memory": ["2026-12-25 00:00"]})
    orch = Orchestrator(cfg, store, FakeRunner())
    assert len(maintenance.queue_due(orch, cfg.schedule, at("2026-12-24 18:00"))) == 1
    assert maintenance.queue_due(orch, cfg.schedule, at("2026-12-24 23:59")) == []
    assert len(maintenance.queue_due(orch, cfg.schedule, at("2026-12-25 00:01"))) == 1
    assert [e["type"] for e in reversed(store.list_events())] == [maintenance.CLOSE, maintenance.MEMORY]


@pytest.mark.parametrize("entry", ["24:00", "9:00", "noon", "2026-13-01 00:00"])
def test_a_wrong_schedule_entry_is_refused(tmp_path: Path, repos: dict[str, Repo], entry: str):
    with pytest.raises(ConfigError, match="schedule"):
        make_config(tmp_path, repos, schedule={"close_prs": [entry]})


@pytest.fixture
def reviewed(tmp_path: Path, repos: dict[str, Repo], store: Store):
    """Three reviewed PRs of one project, and the app's record of their desktop sessions."""
    apps = tmp_path / "app-sessions"
    cfg = make_config(tmp_path, repos, desktop={"app_sessions": str(apps)})
    runner = FakeRunner()
    orch = Orchestrator(cfg, store, runner)
    (apps / "a" / "b").mkdir(parents=True)
    for pr in (1, 2, 3):
        head = repos["api"].commit({"server.py": f"x = {pr}\n"}, f"pr {pr}", branch=f"pr-{pr}")
        sh("git", "checkout", "-q", "main", cwd=repos["api"].path)
        runner.script.append(lambda _: output())
        orch.emit("pr.opened", {"project": "api", "pr": pr, "head_sha": head, "head_ref": f"pr-{pr}",
                                "base_ref": "main"})
        assert asyncio.run(orch.process()).status == "done"
        store.set_review(f"pr:api#{pr}", session_id=f"desktop:cli-{pr}")
        (apps / "a" / "b" / f"local_{pr}.json").write_text(json.dumps(
            {"sessionId": f"local_{pr}", "cliSessionId": f"cli-{pr}", "title": f"api PR {pr}"}))
    return orch


def close(orch: Orchestrator, monkeypatch, *states: str):
    monkeypatch.setattr(maintenance, "_states", lambda _, prs: [states[p["number"] - 1] for p in prs])
    event, _ = orch.emit(maintenance.CLOSE, {})
    return asyncio.run(orch.process(event))


def test_closed_prs_are_closed_and_their_checkouts_removed(reviewed, monkeypatch):
    orch = reviewed
    out = close(orch, monkeypatch, "merged", "open", "error: host is down")
    assert out.status == "done", out.message
    assert out.details["closed"] == ["pr:api#1 (merged)"] and out.details["freed_bytes"] > 0
    assert out.details["problems"] == ["pr:api#3: host is down"]
    assert orch.store.get_review("pr:api#1")["status"] == "closed"
    assert orch.store.get_pr("api", 1)["state"] == "merged"
    folders = [orch.workspaces.review_dir(f"pr:api#{n}") for n in (1, 2, 3)]
    assert [(f / "api").exists() for f in folders] == [False, True, True]
    assert (folders[0] / ".review-logs").is_dir()
    listed = json.loads((orch.cfg.state_dir / maintenance.SESSIONS_FILE).read_text())["sessions"]
    assert listed == [{"session_id": "local_1", "title": "api PR 1", "pr": "pr:api#1"}]


def test_an_archived_session_is_not_listed_again(reviewed, monkeypatch):
    path = Path(reviewed.cfg.desktop.app_sessions) / "a" / "b" / "local_1.json"
    path.write_text(json.dumps(json.loads(path.read_text()) | {"isArchived": True}))
    assert close(reviewed, monkeypatch, "merged", "open", "open").details["sessions"] == []


def test_a_session_shared_with_an_open_pr_is_not_listed(reviewed, monkeypatch):
    reviewed.store.set_review("pr:api#2", session_id="desktop:cli-1")
    assert close(reviewed, monkeypatch, "merged", "open", "open").details["sessions"] == []


def test_unsaved_work_is_kept(reviewed, monkeypatch):
    orch = reviewed
    (orch.workspaces.review_dir("pr:api#1") / "api" / "notes.txt").write_text("mine")
    fix = orch.workspaces.checkout("pr:api#2 fix", "api", orch.store.get_pr("api", 2)["head_sha"])
    git("-c", "user.name=x", "-c", "user.email=x@example.invalid", "commit", "-q", "--allow-empty", "-m", "fix",
        cwd=fix)
    clean = orch.workspaces.checkout("pr:api#3 fix", "api", orch.store.get_pr("api", 3)["head_sha"])
    out = close(orch, monkeypatch, "merged", "closed", "merged")
    kept = "\n".join(out.details["kept"])
    assert "uncommitted" in kept and "not pushed" in kept and len(out.details["kept"]) == 2
    assert (orch.workspaces.review_dir("pr:api#1") / "api" / "notes.txt").exists() and fix.exists()
    assert not clean.exists()
    # The next run looks at what was kept again, and closes nothing twice.
    again = close(orch, monkeypatch, "merged", "closed", "merged")
    assert again.details["closed"] == [] and len(again.details["kept"]) == 2


def test_a_pr_under_review_is_left_alone(reviewed, monkeypatch):
    assert reviewed.store.acquire_lease("pr:api#1", "someone else", timedelta(hours=1))
    out = close(reviewed, monkeypatch, "merged", "open", "open")
    assert "being reviewed" in out.details["problems"][0]
    assert reviewed.store.get_review("pr:api#1")["status"] == "open"


def test_states_come_from_the_host(tmp_path: Path, repos: dict[str, Repo], store: Store, monkeypatch):
    cfg = make_config(tmp_path, repos)
    orch = Orchestrator(cfg, store, FakeRunner())
    cfg.projects["code"] = maintenance.mcode.project_config(cfg, "code", "team/code")
    answers = {1: "OPEN", 2: "MERGED", 3: "DECLINED", 4: "SURPRISE"}
    monkeypatch.setattr(maintenance.mcode.Client, "view", lambda self, repo, pr: {
        "state": answers[pr], "fromRef": {"commitId": "f" * 40}})
    prs = [store.upsert_pr("code", n) for n in answers] + [store.upsert_pr("api", 9, state="merged")]
    assert maintenance._states(orch, prs) == ["open", "merged", "closed", "error: unknown state 'SURPRISE'", "merged"]
    # The head an ended PR had is kept, for the findings still open in it.
    assert [store.get_pr("code", n)["head_sha"] == "f" * 40 for n in answers] == [False, True, True, False]


# ---- archiving ------------------------------------------------------------------

class FakeMuster:
    """Archives in the app's record like Muster does, after `refuse` refusals."""

    def __init__(self, orch: Orchestrator, *, refuse: int = 0, **listed) -> None:
        self.folder, self.refuse, self.listed, self.archived = Path(orch.cfg.desktop.app_sessions), refuse, listed, []

    async def call(self, request, *, timeout_s: int = 120):
        if "agent_list" in request:
            return {"agent_sessions": {"sessions": [{"id": f"cli-{n}", "state": "idle"} | self.listed
                                                    for n in (1, 2, 3)]}}
        assert request["agent_organize"]["action"] == 6
        if self.refuse:
            self.refuse -= 1
            return {"op_result": {"status": 2, "message": "conflict: Close the native menu"}}
        cli = request["agent_organize"]["session"]
        path = self.folder / "a" / "b" / f"local_{cli.removeprefix('cli-')}.json"
        path.write_text(json.dumps(json.loads(path.read_text()) | {"isArchived": True}))
        self.archived.append(cli)
        return {"op_result": {"status": 0, "message": ""}}


def archive(orch: Orchestrator, monkeypatch, answer, muster: FakeMuster, *states: str, cwd: str | None = None):
    monkeypatch.setattr(maintenance, "ARCHIVE_WAIT_S", 0)
    for path in Path(orch.cfg.desktop.app_sessions).glob("*/*/*.json"):
        path.write_text(json.dumps(json.loads(path.read_text()) | {"cwd": cwd or orch.cfg.desktop.directory}))
    object.__setattr__(orch.cfg.schedule, "archive_model", "gw/some-model")
    orch.archiver, orch.muster = FakeRunner([lambda _: {"sessions": answer}]), muster
    lead = len(orch.runner.requests)
    assert close(orch, monkeypatch, *(states or ("merged", "open", "open"))).status == "done"
    out = asyncio.run(orch.process())
    assert len(orch.runner.requests) == lead   # never the lead reviewer
    return out


def yes(*sessions: int):
    return [{"session_id": f"local_{n}", "archive": True, "reason": "done"} for n in sessions]


def test_closed_sessions_are_archived_by_the_set_model(reviewed, monkeypatch):
    muster = FakeMuster(reviewed)
    out = archive(reviewed, monkeypatch, yes(1), muster)
    assert out.status == "done" and out.details["archived"] == ["api PR 1 (pr:api#1)"]
    assert muster.archived == ["cli-1"]
    request = reviewed.archiver.requests[0]
    assert request.stage == "archive" and "local_1" in request.prompt and "local_2" not in request.prompt


def test_a_refusal_is_tried_again_and_then_reported(reviewed, monkeypatch):
    assert archive(reviewed, monkeypatch, yes(1), FakeMuster(reviewed, refuse=2)).status == "done"


def test_a_session_that_is_never_archived_fails_the_event(reviewed, monkeypatch):
    out = archive(reviewed, monkeypatch, yes(1), FakeMuster(reviewed, refuse=99))
    assert out.status == "failed" and "Close the native menu" in out.details["failed"][0]


def test_the_model_can_keep_a_session_but_not_name_others(reviewed, monkeypatch):
    muster = FakeMuster(reviewed)
    out = archive(reviewed, monkeypatch, [{"session_id": "local_1", "archive": False, "reason": "other work"},
                                          *yes(2, 3)], muster)
    assert out.status == "done" and "other work" in out.details["kept"][0] and muster.archived == []


@pytest.mark.parametrize("listed, why", [({"state": "running"}, "running"), ({"state": "waiting_approval"}, "waiting"),
                                         ({"pinned": True}, "pinned"), ({"id": "other"}, "does not list")])
def test_a_session_in_use_is_left_alone(reviewed, monkeypatch, listed, why):
    muster = FakeMuster(reviewed, **listed)
    out = archive(reviewed, monkeypatch, yes(1), muster)
    assert why in out.details["failed"][0] and muster.archived == []


def test_a_session_in_another_folder_is_left_alone(reviewed, monkeypatch):
    muster = FakeMuster(reviewed)
    out = archive(reviewed, monkeypatch, yes(1), muster, cwd="/elsewhere")
    assert "another folder" in out.details["failed"][0] and muster.archived == []


@pytest.mark.parametrize("minutes_ago, edge, why", [(60, 5, None), (5, 5, "last 30 minutes"),
                                                    (60, -5, "may not have ended")])
def test_a_session_without_a_process_must_be_finished_and_quiet(reviewed, monkeypatch, minutes_ago, edge, why):
    active = int((time.time() - minutes_ago * 60) * 1000)
    path = Path(reviewed.cfg.desktop.app_sessions) / "a" / "b" / "local_1.json"
    path.write_text(json.dumps(json.loads(path.read_text()) | {
        "lastActivityAt": active, "latestUserFrameAt": active, "lastTurnEdgeAt": active + edge}))
    muster = FakeMuster(reviewed, state="unknown")
    out = archive(reviewed, monkeypatch, yes(1), muster)
    assert out.status == "done" if why is None else why in out.details["failed"][0]
    assert muster.archived == (["cli-1"] if why is None else [])


def test_an_old_list_archives_nothing(reviewed, monkeypatch):
    monkeypatch.setattr(maintenance, "SESSIONS_MAX_AGE", timedelta(seconds=-1))
    muster = FakeMuster(reviewed)
    assert archive(reviewed, monkeypatch, yes(1), muster).status == "skipped" and muster.archived == []


def test_without_a_model_sessions_are_only_listed(reviewed, monkeypatch):
    close(reviewed, monkeypatch, "merged", "open", "open")
    assert reviewed.store.list_events()[0]["type"] == maintenance.CLOSE


# ---- memory ---------------------------------------------------------------------

def tidy(tmp_path: Path, repos, store: Store, plan):
    runner = FakeRunner([lambda _: {"summary": "Done.", "merge": [], "archive": [], "suggestions": []} | plan])
    orch = Orchestrator(make_config(tmp_path, repos, review={"language": "English"}), store, runner)
    event, _ = orch.emit(maintenance.MEMORY, {})
    return orch, runner, asyncio.run(orch.process(event))


def add(orch_store: Store, text: str, *, status: str = "pending", project: str | None = "api", source: str = "agent"):
    from review_agent.memory import MemoryStore
    return MemoryStore(orch_store).add(text, kind="convention", project=project, source=source, status=status)


def test_pending_memories_are_merged_into_one_that_waits_for_approval(tmp_path, repos, store):
    a, b, c = (add(store, t) for t in ("Use A.", "Use A, always.", "Other."))
    orch, runner, out = tidy(tmp_path, repos, store, {
        "merge": [{"ids": [a, b], "kind": "convention", "content": "Always use A.", "reason": "same"}],
        "archive": [{"id": c, "covered_by": None, "reason": "about one PR"}], "suggestions": ["Approve it."]})
    assert out.status == "done", out.message
    assert [m.content for m in orch.memory.list(status="pending")] == ["Always use A."]
    assert {m.id for m in orch.memory.list(status="archived")} == {a, b, c}
    assert orch.memory.list(status="active") == []
    report = Path(out.report).read_text()
    assert "Always use A." in report and "about one PR" in report and "Approve it." in report
    assert len(list((orch.cfg.state_dir / "backups").glob("*.db"))) == 1
    request = runner.requests[0]
    assert request.stage == "tidy" and request.tools.tool_names() == [] and "Use A, always." in request.prompt
    assert session_name(request) == "Review Agent memory"


def test_a_merged_text_equal_to_one_entry_keeps_that_entry(tmp_path, repos, store):
    a, b = add(store, "Use A."), add(store, "Use A, always.")
    orch, _, _ = tidy(tmp_path, repos, store, {
        "merge": [{"ids": [a, b], "kind": "convention", "content": "Use A.", "reason": ""}]})
    assert [m.id for m in orch.memory.list(status="pending")] == [a]


def test_active_and_human_memories_are_protected(tmp_path, repos, store):
    act, act2 = add(store, "Active one.", status="active"), add(store, "Active two.", status="active")
    pend, web = add(store, "Pending."), add(store, "Web.", project="web")
    mine = add(store, "Mine.", source="human", status="active")
    orch, _, out = tidy(tmp_path, repos, store, {
        "merge": [{"ids": [act, pend], "kind": "convention", "content": "x", "reason": ""},
                  {"ids": [pend, web], "kind": "convention", "content": "x", "reason": ""},
                  {"ids": [pend, 999], "kind": "convention", "content": "x", "reason": ""}],
        "archive": [{"id": act, "covered_by": None, "reason": ""}, {"id": act, "covered_by": pend, "reason": ""},
                    {"id": mine, "covered_by": act, "reason": ""}, {"id": web, "covered_by": act, "reason": ""},
                    {"id": act2, "covered_by": act, "reason": "same"}, {"id": act, "covered_by": act2, "reason": ""}]})
    assert len(out.details["refused"]) == 8
    assert {m.id for m in orch.memory.list(status="active")} == {act, mine}
    assert {m.id for m in orch.memory.list(status="pending")} == {pend, web}


def test_a_memory_approved_while_the_model_worked_is_left_alone(tmp_path, repos, store):
    a, b = add(store, "Use A."), add(store, "Use A, always.")

    def plan(_):
        store.db.execute("UPDATE memories SET status='active' WHERE id=?", (a,))
        return {"summary": "", "archive": [], "suggestions": [],
                "merge": [{"ids": [a, b], "kind": "convention", "content": "Always.", "reason": ""}]}
    orch = Orchestrator(make_config(tmp_path, repos), store, FakeRunner([plan]))
    event, _ = orch.emit(maintenance.MEMORY, {})
    out = asyncio.run(orch.process(event))
    assert "changed meanwhile" in out.details["refused"][0]
    assert orch.memory.get(a).status == "active" and orch.memory.get(b).status == "pending"


def test_a_failed_step_changes_nothing(tmp_path, repos, store):
    a, b = add(store, "One."), add(store, "Two.")

    class Failing:
        async def run(self, _):
            return AgentResult(ok=False, subtype="error", structured=None, text="", session_id=None, cost_usd=0.0,
                               errors=["no model"])
    orch = Orchestrator(make_config(tmp_path, repos), store, Failing())
    event, _ = orch.emit(maintenance.MEMORY, {})
    out = asyncio.run(orch.process(event))
    assert out.status == "failed" and "no model" in out.message
    assert {m.id for m in orch.memory.list(status="pending")} == {a, b}
    assert store.acquire_lease(maintenance.MEMORY_LEASE, "x", timedelta(minutes=1))


def test_the_tool_server_of_this_task_is_empty():
    assert maintenance.NoTools().build_server()["name"] == "review"


def test_schedule_uses_the_stores_clock(tmp_path, repos, tmp_path_factory):
    store = Store(tmp_path / "s.db", clock=Clock())
    cfg = make_config(tmp_path, repos, schedule={"close_prs": ["00:00"]})
    assert len(maintenance.queue_due(Orchestrator(cfg, store, FakeRunner()), cfg.schedule)) == 1
    store.close()
