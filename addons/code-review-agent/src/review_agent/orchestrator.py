"""Event handling and review rounds.

Events arrive from an external CLI (`review-agent emit <type>`) or the app,
are queued in SQLite and handled here.

Every PR has exactly one review, keyed `pr:<project>#<number>`, and one
review session per engine: every round on the PR, and every question the
operator asks about it, continues that session. A requirement groups PRs
across projects without merging their sessions: when one of its PRs is
reviewed, the other open PRs (at their heads) and the PR project's related
projects (at their default branch) are checked out beside it as read-only
context, and the knowledge kept about them is put in the prompt.

A round checks out the projects, works out what changed since the previous
round, builds the prompt from the database (open and dismissed findings,
comments, operator messages, memories, earlier PRs), runs the review panel
(one or two engines, see panel.py), reconciles the result into the findings
table, publishes the report and updates the knowledge base.
"""

from __future__ import annotations

import json
import logging
import os
import re
import socket
from dataclasses import dataclass, field
from datetime import timedelta
from pathlib import Path
from typing import Any, Callable

from . import groups, knowledge, knowledge_repo, maintenance, mcode, meter, rules, verify
from .activity import Activity
from . import budget as budget_mod
from .config import REQUIREMENT_ID, Config
from .context import CommentView, FindingView, ProjectScope, RoundContext
from .coverage import Coverage
from .memory import MemoryStore
from .panel import LEAD_SHARE, ReviewPanel
from .prompts import (
    change_block,
    ANSWER_SCHEMA,
    FIX_SCHEMA,
    THREAD_SCHEMA,
    build_answer_prompt,
    build_fix_prompt,
    build_round_prompt,
    build_thread_prompt,
    system_prompt,
)
from .report import Publisher, limit_text, render_markdown
from .desktop_runner import DesktopAgentRunner, FallbackRunner, Muster
from .evidence import Evidence, lower_unquoted
from .runner import AgentRequest, AgentRunner
from .sandbox import Sandbox
from .store import DISMISSED_STATUSES, Store, fingerprint, iso, local
from .tools import ReviewTools
from .workspace import GitError, Workspaces, git, slug

log = logging.getLogger(__name__)

PR_EVENTS = ("pr.opened", "pr.synchronize", "pr.reopened")
EVENT_TYPES = (*PR_EVENTS, "pr.comment", "pr.thread", "pr.fix", "pr.closed", "review.run", "review.feedback",
               "requirement.link", "requirement.review", "session.message", *maintenance.EVENTS)
FEEDBACK_VERDICTS = ("false_positive", "wont_fix", "acknowledged", "resolved", "open")
MESSAGE_MODES = ("ask", "review")
LIMIT_PREFIX = "round-limit."      # round-limit.<review key> = the max_rounds the PR was told about
LEASE_TTL = timedelta(hours=3)


class EventError(ValueError):
    """The event payload is invalid; the event fails without retry."""


@dataclass
class Outcome:
    event_id: int
    status: str                # done | skipped | deferred | failed
    message: str
    review_key: str | None = None
    round: int | None = None
    verdict: str | None = None
    cost_usd: float = 0.0
    report: str | None = None
    not_before: str | None = None
    details: dict[str, Any] = field(default_factory=dict)

    def as_dict(self) -> dict[str, Any]:
        return {k: v for k, v in self.__dict__.items() if v not in (None, {}, [])}


def event_subject(type_: str, payload: dict[str, Any]) -> str | None:
    if "project" in payload and "pr" in payload:
        return f"{payload['project']}#{payload['pr']}"
    if "requirement" in payload:
        return f"req:{payload['requirement']}"
    return None


def review_key(project: str, number: int) -> str:
    return f"pr:{project}#{number}"


def parse_review_key(key: str) -> tuple[str, int]:
    match = re.match(r"^pr:([a-z0-9][a-z0-9_-]{0,39})#(\d+)$", key)
    if not match:
        raise EventError(f"not a review key: {key!r} (expected pr:<project>#<number>)")
    return match.group(1), int(match.group(2))


class Orchestrator:
    def __init__(self, cfg: Config, store: Store, runner: AgentRunner, *,
                 second_runner: AgentRunner | dict[str, AgentRunner] | None = None,
                 checkers: dict[str, AgentRunner] | None = None,
                 workspaces: Workspaces | None = None, sandbox: Sandbox | None = None,
                 publisher: Publisher | None = None, desktop_runner: AgentRunner | None = None,
                 archiver: AgentRunner | None = None) -> None:
        self.cfg = cfg
        self.store = store
        self.ledger = budget_mod.ledger(store, cfg)
        if cfg.desktop.enabled:
            # Claude in a desktop session when the budget runs short.
            runner = FallbackRunner(runner, desktop_runner or DesktopAgentRunner(cfg), self._short,
                                    always=cfg.desktop.always)
        self.runner = runner                  # Claude, the lead
        # Codex, or one Codex-route reviewer per codex.models entry, when
        # review.engines includes codex.
        self.second_runner = second_runner
        # One Codex-route checker per verify.models entry.
        self.checkers = checkers or {}
        # schedule.archive_model, which picks the desktop sessions to archive.
        self.archiver = archiver
        self.muster = Muster(cfg.desktop.muster)
        self.memory = MemoryStore(store)
        self.workspaces = workspaces or Workspaces(cfg.state_dir, cfg.projects)
        self.sandbox = sandbox or Sandbox(cfg.sandbox, cfg.projects)
        self.publisher = publisher or Publisher(cfg)
        self.knowledge_repo = knowledge_repo.from_config(cfg, store, self.memory)
        self.worker_id = f"{socket.gethostname()}:{os.getpid()}"

    def _short(self) -> bool:
        """Too little budget left for an Agent SDK step: use a desktop session."""
        allowance = self.ledger.round_allowance()
        return allowance is None or allowance < max(self.cfg.desktop.min_allowance_usd, 0.01)

    def _allowance(self) -> float | None:
        """The task's budget; None when it must wait for the next billing cycle.
        With desktop sessions on, a task never waits: its Claude steps run there."""
        allowance = self.ledger.round_allowance()
        if allowance is None and self.cfg.desktop.enabled:
            return 0.0
        return allowance

    # ---- queue ------------------------------------------------------------------

    def emit(self, type_: str, payload: dict[str, Any], *, delivery_id: str | None = None) -> tuple[int, bool]:
        if type_ not in EVENT_TYPES:
            raise EventError(f"unknown event type {type_!r}; known: {', '.join(EVENT_TYPES)}")
        if payload.get("project") == mcode.MCODE_PROJECT:
            repo = str(payload.get("repo") or "")
            try:
                payload = {**payload, "project": mcode.register(self.cfg, self.store, repo), "mcode_repo": repo}
            except mcode.McodeError as exc:
                raise EventError(str(exc)) from None
        self._validate(type_, payload)
        return self.store.enqueue_event(type_, payload, subject=event_subject(type_, payload),
                                        delivery_id=delivery_id)

    async def process(self, event_id: int | None = None) -> Outcome | None:
        row = self.store.claim_event(event_id)
        if row is None:
            return None
        payload = json.loads(row["payload"])
        if self.knowledge_repo and self.knowledge_repo.due():
            await self._knowledge("sync")
        try:
            uses: list[dict[str, Any]] = []
            token = meter.current.set(uses)
            try:
                outcome = await self._dispatch(row["id"], row["type"], payload, row["subject"])
            finally:
                meter.current.reset(token)
            if uses:
                outcome.details["usage"] = meter.total(uses)
        except EventError as exc:
            outcome = Outcome(row["id"], "failed", f"invalid event: {exc}")
        except GitError as exc:
            outcome = Outcome(row["id"], "failed", f"git: {exc}")
        except Exception as exc:  # noqa: BLE001 - the queue records any failure
            outcome = Outcome(row["id"], "failed", f"{type(exc).__name__}: {exc}")
        self.store.finish_event(
            row["id"], outcome.status, result=outcome.as_dict(),
            error=outcome.message if outcome.status == "failed" else None, not_before=outcome.not_before,
        )
        if self.knowledge_repo and self.cfg.knowledge.auto_propose and outcome.status == "done":
            await self._knowledge("propose")
        return outcome

    async def _knowledge(self, action: str) -> dict[str, Any] | None:
        """Sync with or propose to the knowledge repository; its failures never fail an event."""
        try:
            return await getattr(self.knowledge_repo, action)()
        except Exception as exc:  # noqa: BLE001 - e.g. the repository is unreachable
            log.warning("knowledge %s failed: %s", action, exc)
            self.store.set_meta(knowledge_repo.ERROR_KEY, f"{action}: {type(exc).__name__}: {exc}"[:2000])
            return None

    async def drain(self, *, max_events: int | None = None,
                    on_outcome: Callable[[Outcome], None] | None = None) -> list[Outcome]:
        """Handle runnable events oldest first; on_outcome sees each as soon as it is done."""
        self.store.requeue_stale_running(LEASE_TTL)
        outcomes: list[Outcome] = []
        while max_events is None or len(outcomes) < max_events:
            outcome = await self.process()
            if outcome is None:
                break
            outcomes.append(outcome)
            if on_outcome is not None:
                on_outcome(outcome)
        return outcomes

    # ---- dispatch ---------------------------------------------------------------

    def _validate(self, type_: str, p: dict[str, Any]) -> None:
        def need(*keys: str) -> None:
            missing = [k for k in keys if p.get(k) in (None, "")]
            if missing:
                raise EventError(f"{type_} needs {', '.join(missing)}")

        # reply_to is opaque to the agent: it tells the notify command which
        # chat (or thread) asked, so the result goes back there.
        if "reply_to" in p and (not isinstance(p["reply_to"], str) or len(p["reply_to"]) > 512):
            raise EventError("reply_to must be a string of at most 512 characters")

        pr_scoped = (*PR_EVENTS, "pr.comment", "pr.thread", "pr.fix", "pr.closed", "session.message")
        if type_ in pr_scoped or (type_ == "review.run" and "project" in p):
            need("project", "pr")
            self._known_project(p["project"])
            if not isinstance(p["pr"], int) or p["pr"] <= 0:
                raise EventError("pr must be a positive integer")
        if type_ in ("pr.comment", "session.message"):
            need("body")
        if type_ == "session.message" and p.get("mode", "ask") not in MESSAGE_MODES:
            raise EventError(f"mode must be one of {MESSAGE_MODES}")
        if type_ == "review.feedback":
            need("finding", "verdict")
            if p["verdict"] not in FEEDBACK_VERDICTS:
                raise EventError(f"verdict must be one of {FEEDBACK_VERDICTS}")
        if type_ in ("requirement.link", "requirement.review") or (type_ == "review.run" and "project" not in p):
            need("requirement")
        # Checked on every event that carries one: PR events store it too, and
        # the knowledge repository uses it as a file name.
        if p.get("requirement") not in (None, "") and not REQUIREMENT_ID.match(str(p["requirement"])):
            raise EventError("requirement ids use letters, digits, '.', '_' and '-'")
        if type_ == "requirement.link":
            prs = p.get("prs") or []
            if not isinstance(prs, list):
                raise EventError("prs must be a list of {project, pr}")
            for item in prs:
                self._known_project(item.get("project"))
                if not isinstance(item.get("pr"), int):
                    raise EventError("each linked pr needs an integer pr")

    def _known_project(self, name: Any) -> None:
        if name not in self.cfg.projects and not (isinstance(name, str) and mcode.restore(self.cfg, self.store, name)):
            raise EventError(f"unknown project {name!r}; configured: {sorted(self.cfg.projects)}")

    async def _dispatch(self, event_id: int, type_: str, p: dict[str, Any], subject: str | None) -> Outcome:
        self._validate(type_, p)
        if type_ in PR_EVENTS:
            newer = self.store.newer_pending_event(subject or "", event_id, PR_EVENTS)
            if newer:
                return Outcome(event_id, "skipped", f"superseded by event {newer}")
            p, skip = self._mcode_sync(event_id, p)
            if skip:
                return skip
            self._record_pr(p)
            return await self.run_round(review_key(p["project"], p["pr"]), event_id=event_id, trigger=type_,
                                        require_new_commits=True)
        if type_ == "pr.comment":
            self._record_pr(_pr_only(p))  # body and author are the comment's, not the PR's
            self.store.add_comment(p["project"], p["pr"], str(p.get("author", "")), str(p["body"]))
            command = self.cfg.review.trigger_command
            if command and command in str(p["body"]):
                comment = CommentView(p["project"], p["pr"], str(p.get("author", "")), str(p["body"]))
                return await self.run_round(review_key(p["project"], p["pr"]), event_id=event_id,
                                            trigger="review requested in a comment", trigger_comment=comment)
            return Outcome(event_id, "done", "comment stored for the next round")
        if type_ == "pr.thread":
            return await self._thread(event_id, p)
        if type_ == "pr.fix":
            return await self._fix(event_id, p)
        if type_ == "review.run" and "project" in p:
            p, skip = self._mcode_sync(event_id, p)
            if skip:
                return skip
            self._record_pr(p)
            return await self.run_round(review_key(p["project"], p["pr"]), event_id=event_id, trigger="manual run")
        if type_ in ("review.run", "requirement.review"):
            return await self._review_requirement(event_id, str(p["requirement"]))
        if type_ == "session.message":
            return await self._message(event_id, p)
        if type_ == "review.feedback":
            return self._feedback(event_id, p)
        if type_ == "requirement.link":
            return self._link(event_id, p)
        if type_ == "pr.closed":
            return self._closed(event_id, p)
        if type_ == maintenance.CLOSE:
            return maintenance.close_prs(self, event_id)
        if type_ == maintenance.ARCHIVE:
            return await maintenance.archive_sessions(self, event_id)
        if type_ == maintenance.MEMORY:
            return await maintenance.tidy_memory(self, event_id)
        raise EventError(f"no handler for {type_}")

    def _language(self, project: str) -> str:
        return self.cfg.projects[project].language or self.cfg.review.language

    def _subject(self, project: str, number: Any) -> str:
        """The PR as people name it: the repository's own name where MCode hosts it, not the project's key."""
        repo = self.cfg.projects[project].mcode
        return f"{repo.rsplit('/', 1)[-1] if repo else project} PR {number}"

    def _mcode_sync(self, event_id: int, p: dict[str, Any]) -> tuple[dict[str, Any], Outcome | None]:
        """For an MCode PR: its title, author, branches and head from MCode, and new comments by people."""
        repo = self.cfg.projects[p["project"]].mcode
        if not repo:
            return p, None
        client = mcode.Client(self.cfg.mcode.tool, timeout_s=self.cfg.mcode.timeout_s)
        try:
            view = client.view(repo, p["pr"])
        except mcode.McodeError as exc:
            raise EventError(str(exc)) from None
        fields = mcode.pr_fields(view)
        if view.get("state") != "OPEN":
            self.store.upsert_pr(p["project"], p["pr"], **{k: v for k, v in fields.items() if k != "head_sha"},
                                 state="merged" if view.get("state") == "MERGED" else "closed")
            return p, Outcome(event_id, "skipped", f"{repo}#{p['pr']} is {view.get('state')}")
        wanted = p.get("head_sha")
        if wanted and fields["head_sha"] and not fields["head_sha"].startswith(str(wanted)):
            return p, Outcome(event_id, "skipped", f"{repo}#{p['pr']} has a newer head "
                                                   f"{fields['head_sha'][:8]}; a later event reviews it")
        merged = {**p, **{k: v for k, v in fields.items() if v and not p.get(k)}}
        merged["head_sha"] = fields["head_sha"] or p.get("head_sha")
        try:
            listing = client.comments(repo, p["pr"])
        except mcode.McodeError as exc:
            log.warning("%s", exc)
            return merged, None
        seen_key = f"mcode.seen.{p['project']}#{p['pr']}"
        seen = int(self.store.get_meta(seen_key) or 0)
        newest = seen
        for c in sorted(listing.get("comments") or [], key=lambda c: int(c.get("id") or 0)):
            cid = int(c.get("id") or 0)
            newest = max(newest, cid)
            if cid <= seen or c.get("ai") or c.get("author") == listing.get("me"):
                continue
            place = f"{c.get('path')}:{c.get('line')}: " if c.get("path") else ""
            state = f" [{c['state']}]" if c.get("state") else ""
            self.store.add_comment(p["project"], p["pr"], str(c.get("author", "")),
                                   f"{place}{c.get('text', '')}{state}")
        self.store.set_meta(seen_key, str(newest))
        return merged, None

    def _record_pr(self, p: dict[str, Any]) -> Any:
        fields = {k: p.get(k) for k in ("title", "body", "author", "base_ref", "head_ref", "head_sha")}
        if p.get("requirement"):
            self.store.upsert_requirement(str(p["requirement"]))
            fields["requirement"] = str(p["requirement"])
        row = self.store.upsert_pr(p["project"], p["pr"], **fields)
        if not row["base_ref"]:
            row = self.store.upsert_pr(p["project"], p["pr"], base_ref=self.cfg.project(p["project"]).default_branch)
        if row["state"] != "open" and p.get("head_sha"):
            row = self.store.upsert_pr(p["project"], p["pr"], state="open")
        return row

    # ---- requirements, messages, feedback, close --------------------------------

    def _link(self, event_id: int, p: dict[str, Any]) -> Outcome:
        req = str(p["requirement"])
        self.store.upsert_requirement(req, title=p.get("title"), description=p.get("description"))
        for item in p.get("prs") or []:
            self._record_pr({**item, "requirement": req})
        prs = self.store.prs_for_requirement(req, open_only=False)
        listed = ", ".join(f"{r['project']}#{r['number']}" for r in prs)
        return Outcome(event_id, "done", f"requirement {req} links {listed or 'no PRs'}")

    async def _review_requirement(self, event_id: int, req: str) -> Outcome:
        """Review every open PR of a requirement, each in its own session.

        Each PR gets its own review.run event, handled here at once; one that
        is deferred stays queued for the worker.
        """
        prs = self.store.prs_for_requirement(req, open_only=True)
        if not prs:
            return Outcome(event_id, "skipped", f"requirement {req} has no open PRs")
        results = []
        for pr in prs:
            child, _ = self.emit("review.run", {"project": pr["project"], "pr": pr["number"]})
            outcome = await self.process(child)
            results.append(outcome.as_dict() if outcome else {"event_id": child, "status": "queued"})
        listed = "; ".join(f"{r.get('review_key', r['event_id'])}: {r['status']}" for r in results)
        return Outcome(event_id, "done", f"requirement {req}: {listed}", cost_usd=sum(r.get("cost_usd", 0.0)
                                                                                    for r in results),
                       details={"reviews": results})

    async def _message(self, event_id: int, p: dict[str, Any]) -> Outcome:
        """An operator message from the app, in the PR's session."""
        key = review_key(p["project"], p["pr"])
        self._record_pr(_pr_only(p))
        self.store.ensure_review(key)
        author = str(p.get("author", "")).strip()
        self.store.add_message(key, "operator", str(p["body"]), author=author)
        if p.get("mode", "ask") == "review":
            return await self.run_round(key, event_id=event_id, trigger="operator message")
        return await self._answer(key, event_id=event_id, message=str(p["body"]), author=author)

    def _feedback(self, event_id: int, p: dict[str, Any]) -> Outcome:
        finding = self.store.get_finding(str(p["finding"]))
        if finding is None:
            raise EventError(f"unknown finding {p['finding']}")
        verdict, note = p["verdict"], str(p.get("note", "")).strip()
        author = str(p.get("author", "")).strip()
        outcome = {"resolved": "fixed", "false_positive": "false_positive", "wont_fix": "wont_fix"}.get(verdict, "")
        self.store.update_finding(finding["id"], status=verdict, outcome=outcome,
                                  outcome_by="person" if outcome else "",
                                  resolution_note=(f"{author}: {note}" if author and note else note))
        if not outcome:
            self.store.settle_findings(finding["review_key"])   # opened again on a PR that has ended
        learned = None
        if verdict in DISMISSED_STATUSES:
            text = (f"{finding['category']} concern '{finding['title']}' in {finding['file'] or 'this project'} "
                    f"was judged {verdict.replace('_', ' ')} by a reviewer")
            text += f": {note}" if note else "."
            learned = self.memory.add(text, kind="false_positive", project=finding["project"],
                                      tags=[finding["category"], Path(finding["file"] or "").name],
                                      source="feedback", status="active", confidence=0.8)
        message = f"{finding['id']} marked {verdict}"
        if learned:
            message += f"; remembered as M{learned}"
        return Outcome(event_id, "done", message, review_key=finding["review_key"])

    def _closed(self, event_id: int, p: dict[str, Any]) -> Outcome:
        state = "merged" if p.get("merged") else "closed"
        pr = self.store.upsert_pr(p["project"], p["pr"], state=state,
                                  **({"head_sha": p["head_sha"]} if p.get("head_sha") else {}))
        key = review_key(p["project"], p["pr"])
        if self.store.get_review(key) is not None:
            self.store.set_review(key, status="closed")
            self.store.settle_findings(key)
        learned: list[int] = []
        if state == "merged":
            learned = self._learn_from_merge(key, p["project"], p["pr"], pr["requirement"])
        self._export(p["project"], p["pr"], pr["requirement"])
        return Outcome(event_id, "done", f"{p['project']}#{p['pr']} {state}; review {key} closed"
                       + (f"; {len(learned)} memories" if learned else ""),
                       review_key=key, details={"memories": learned})

    def _learn_from_merge(self, key: str, project: str, number: int, requirement: str | None) -> list[int]:
        """Fixed major findings become recurring-pitfall memories, and the
        merged design decision a decision memory."""
        if self.cfg.memory.agent_writes == "off":
            return []
        status = "active" if self.cfg.memory.agent_writes == "auto" else "pending"
        ids = []
        for f in self.store.findings(key, ("resolved",)):
            if f["severity"] not in ("blocker", "major") or f["outcome"] != "fixed":
                continue
            text = f"Recurring {f['category']} pitfall: {f['title']} (fixed during review of {key})."
            ids.append(self.memory.add(text, kind="pattern", project=f["project"], tags=[f["category"]],
                                       source="agent", status=status, confidence=0.6))
        ctx = knowledge.get_pr(self.store, project, number)
        decision = knowledge.decision_text(ctx) if ctx else None
        if decision:
            ids.append(self.memory.add(decision, kind="decision", project=project, requirement=requirement,
                                       source="agent", status=status, confidence=0.6))
        return ids

    def _export(self, project: str, number: int, requirement: str | None) -> None:
        if self.cfg.knowledge.export_dir:
            knowledge.export(self.store, Path(self.cfg.knowledge.export_dir), project=project, pr=number,
                             requirement=requirement)

    # ---- rounds -----------------------------------------------------------------

    async def run_round(self, key: str, *, event_id: int, trigger: str, require_new_commits: bool = False,
                        trigger_comment: CommentView | None = None) -> Outcome:
        project, number = parse_review_key(key)
        review = self.store.ensure_review(key)
        pr = self.store.get_pr(project, number)
        if pr is None or pr["state"] != "open":
            return Outcome(event_id, "skipped", f"{project}#{number} is not open", review_key=key)
        if review["status"] != "open":
            # A closed review with an open PR again: the PR was reopened.
            self.store.set_review(key, status="open")
            for f in self.store.findings(key, ("open", "acknowledged")):
                if f["outcome"]:
                    self.store.update_finding(f["id"], outcome="", outcome_by="")

        completed = [r for r in self.store.rounds(key) if r["status"] == "completed"]
        if len(completed) >= self.cfg.review.max_rounds:
            return self._at_limit(event_id, key, pr, completed[-1])

        allowance = self._allowance()
        if allowance is None:
            when = iso(self.ledger.next_cycle_start())
            return Outcome(event_id, "deferred", f"monthly credit budget exhausted; retry after {local(when)}",
                           review_key=key, not_before=when,
                           details={"reason": "budget", "budget": self.ledger.status().as_dict()})

        if not self.store.acquire_lease(key, self.worker_id, LEASE_TTL):
            later = iso(self.store.clock() + timedelta(minutes=2))
            return Outcome(event_id, "deferred", f"another worker is reviewing {key}", review_key=key,
                           not_before=later, details={"reason": "busy"})
        try:
            return await self._round(key, pr, event_id=event_id, trigger=trigger, allowance=allowance,
                                     require_new_commits=require_new_commits, trigger_comment=trigger_comment)
        finally:
            self.store.release_lease(key, self.worker_id)

    def _at_limit(self, event_id: int, key: str, pr: Any, last: Any) -> Outcome:
        """No more rounds for this PR: say so on it, once per limit, or its
        author would wait for a review that never comes."""
        limit = self.cfg.review.max_rounds
        out = Outcome(event_id, "skipped", f"{key} reached max_rounds={limit}", review_key=key)
        project, number = pr["project"], pr["number"]
        head = json.loads(last["heads"] or "{}").get(f"{project}#{number}", "")
        told = LIMIT_PREFIX + key
        if pr["head_sha"] == head or self.store.get_meta(told) == str(limit):
            return out
        cfg, targets = self.cfg.projects[project], self.cfg.review.publish
        left = self.store.findings(key, ("open", "acknowledged"))
        problems: list[str] = []
        sent = False
        if cfg.mcode and "mcode" in targets:
            sent, why = mcode.McodePublisher(self.cfg, self.store).limit_notice(cfg.mcode, number, head=head,
                                                                                 limit=limit, findings=left)
            problems += [why] if why else []
        if cfg.github and "github" in targets:
            reply = self.publisher.post_github(cfg.github, number, limit_text(head=head, limit=limit, findings=left))
            sent = sent or reply["ok"]
            problems += [] if reply["ok"] else [reply["error"]]
        if sent:
            self.store.set_meta(told, str(limit))
            out.message += "; said so on the PR"
        for why in problems:
            out.message += f"; the notice was not posted: {why}"
        return out

    def _workspace(self, key: str, pr: Any, previous_heads: dict[str, str]) -> tuple[dict[str, ProjectScope],
                                                                                      dict[str, str], list[str]]:
        """Check out the PR and its context projects; return scopes, heads and notes."""
        scopes: dict[str, ProjectScope] = {}
        heads: dict[str, str] = {}
        notes: list[str] = []
        linked = [r for r in self.store.prs_for_requirement(pr["requirement"], open_only=True)
                  if (r["project"], r["number"]) != (pr["project"], pr["number"])] if pr["requirement"] else []
        for row, role in [(pr, "primary"), *((r, "linked") for r in linked)]:
            project, number = row["project"], row["number"]
            if project in scopes:
                notes.append(f"{project}#{number} is not in the workspace: {project}#{scopes[project].pr} of the "
                             "same requirement is.")
                continue
            head = self.workspaces.ensure_head(project, pr=number, head_sha=row["head_sha"] or None,
                                               head_ref=row["head_ref"] or None)
            if row["head_sha"] != head:
                self.store.upsert_pr(project, number, head_sha=head)
            label = f"{project}#{number}"
            heads[label] = head
            pcfg = self.cfg.projects[project]
            scopes[project] = ProjectScope(
                project=project, role=role, worktree=self.workspaces.checkout(key, project, head),
                steps=tuple(pcfg.steps), has_setup=bool(pcfg.setup), review_notes=pcfg.review_notes,
                pr=number, title=row["title"], body=row["body"], author=row["author"], base_ref=row["base_ref"],
                head_sha=head,
                changes=self.workspaces.changeset(
                    project, pr=number, base_ref=row["base_ref"], head_sha=head,
                    previous_head=previous_heads.get(label) if role == "primary" else None),
            )
        for project in self.cfg.projects[pr["project"]].related:
            if project in scopes:
                continue
            head = self.workspaces.default_head(project)
            pcfg = self.cfg.projects[project]
            scopes[project] = ProjectScope(
                project=project, role="related", worktree=self.workspaces.checkout(key, project, head),
                steps=tuple(pcfg.steps), has_setup=bool(pcfg.setup), review_notes=pcfg.review_notes,
                head_sha=head,
            )
        return scopes, heads, notes

    async def _round(self, key: str, pr: Any, *, event_id: int, trigger: str, allowance: float,
                     require_new_commits: bool, trigger_comment: CommentView | None) -> Outcome:
        project, number = pr["project"], pr["number"]
        primary_label = f"{project}#{number}"
        last = self.store.last_completed_round(key)
        last_output = json.loads(last["output"] or "{}") if last else {}
        previous_heads: dict[str, str] = json.loads(last["heads"]) if last else {}

        scopes, heads, notes = self._workspace(key, pr, previous_heads)
        if require_new_commits and last and heads[primary_label] == previous_heads.get(primary_label):
            return Outcome(event_id, "skipped", f"no new commits since round {last['number']}", review_key=key)

        req_id = pr["requirement"]
        requirement = self.store.get_requirement(req_id) if req_id else None
        last_comment = int(last_output.get("_last_comment_id", 0))
        comment_rows = self.store.comments_after([(project, number)], last_comment)
        comments = [CommentView(c["project"], c["pr"], c["author"], c["body"]) for c in comment_rows
                    if not (trigger_comment and c["body"] == trigger_comment.body)]
        max_comment = max([c["id"] for c in comment_rows], default=last_comment)
        message_rows = self.store.messages(key, after_id=int(last_output.get("_last_message_id", 0)),
                                           role="operator")
        max_message = max([m["id"] for m in message_rows], default=int(last_output.get("_last_message_id", 0)))

        primary = scopes[project]
        changed = [path for _, path in primary.changes.files]
        open_rows = self.store.findings(key, ("open", "acknowledged"))
        dismissed_rows = self.store.findings(key, DISMISSED_STATUSES)
        hints = [s.title for s in scopes.values()] + changed[:80]
        memories = self.memory.relevant(projects=list(scopes), requirement=req_id, hints=hints,
                                        limit=self.cfg.memory.inject_limit)
        integrations = [n for n, i in self.cfg.integrations.items() if set(i.projects) <= set(scopes)]
        limit = self.cfg.knowledge.earlier_prs

        round_row = self.store.start_round(key, trigger_event=event_id, trigger=trigger, heads=heads)
        round_no = round_row["number"]
        log_dir = self.workspaces.review_dir(key) / ".review-logs" / f"round-{round_no}"
        log_dir.mkdir(parents=True, exist_ok=True)
        activity = Activity(log_dir / "activity.jsonl")
        activity("panel", "stage", f"round {round_no} started ({trigger})")

        language = self._language(project)
        tools = self._tools(key, scopes, integrations, log_dir, req_id, f"review-{slug(key).lower()}-{round_no}")
        # The files this round must open; one missed in an earlier round stays on the list.
        ch = primary.changes
        in_scope = ch.files
        if ch.incremental_files is not None:
            again = set((last_output.get("_coverage") or {}).get("missed", []))
            since = {path for _, path in ch.incremental_files}
            in_scope = [f for f in ch.files if f[1] in since or f[1] in again]
        tools.coverage = Coverage(primary.worktree, in_scope)
        plan = groups.plan(tools.coverage.files, ch.lines, over_files=self.cfg.review.group_over_files,
                           max_files=self.cfg.review.group_files)
        matched = rules.matching(rules.load_rules(Path(self.cfg.review.rules_dir)), tools.coverage.files,
                                 project=project)
        rules_text = rules.render(matched)
        (log_dir / "rules.md").write_text(rules_text)
        if matched or plan:
            activity("panel", "stage", f"rules: {', '.join(r.name for r, _ in matched) or 'none'}"
                     + (f"; {len(tools.coverage.files)} files in {len(plan)} groups" if plan else ""))
        # Keep part of the budget back for checking severe findings one by one.
        verify_cfg = self.cfg.verify
        one_by_one = verify_cfg.enabled and verify_cfg.max_findings
        panel_budget = allowance * (1 - verify_cfg.share) if one_by_one else allowance
        ctx = RoundContext(
            review_key=key, round_no=round_no, trigger=trigger, trigger_comment=trigger_comment,
            requirement_id=req_id,
            requirement_title=requirement["title"] if requirement else "",
            requirement_description=requirement["description"] if requirement else "",
            scopes=scopes,
            open_findings=[_view(r) for r in open_rows],
            dismissed_findings=[_view(r) for r in dismissed_rows],
            refuted_findings=knowledge.refuted_findings(self.store, key),
            comments=comments, memories=memories, integrations=integrations, budget_usd=panel_budget,
            environments=tools.env_profiles,
            language=language, previous_summary=last["summary"] if last else None, notes=notes,
            operator_messages=[(f"{m['author']}: " if m["author"] else "") + m["body"] for m in message_rows],
            earlier_prs=knowledge.earlier_prs(self.store, project=project, pr=number, files=changed, limit=limit),
            sibling_prs=knowledge.sibling_prs(self.store, requirement=req_id, project=project,
                                              pr=number)[:limit] if req_id else [],
            rules=rules_text, groups=plan,
            rules_file=str((log_dir / "rules.md").relative_to(self.workspaces.review_dir(key))),
        )
        review = self.store.get_review(key)
        resume = self.cfg.review.resume_sessions
        request = AgentRequest(
            prompt=build_round_prompt(ctx, max_files=self.cfg.review.max_files_in_prompt),
            system_prompt=system_prompt("claude", language=language, primary=project),
            cwd=self.workspaces.review_dir(key), tools=tools, max_budget_usd=panel_budget,
            resume=review["session_id"] if resume else None,
            transcript_path=log_dir / "transcript.jsonl", activity=activity, primary_project=project,
            groups=plan, subject=self._subject(project, number), language=language,
        )
        (log_dir / "prompt.md").write_text(request.prompt)

        evidence = self._evidence(scopes) if self.cfg.review.check_evidence else None
        panel = ReviewPanel(self.runner, self.second_runner if "codex" in self.cfg.review.engines else None,
                            language=language, catch_up=self.cfg.review.catch_up, checkers=self.checkers,
                            change=change_block(primary), evidence=evidence)
        try:
            try:
                outcome = await panel.run(request, codex_system_prompt=system_prompt("codex", language=language,
                                                                                     primary=project),
                                          codex_resume=review["codex_thread_id"] if resume else None)
            except Exception as exc:
                activity("panel", "error", f"{type(exc).__name__}: {exc}")
                self.store.finish_round(round_row["id"], status="failed", error=f"{type(exc).__name__}: {exc}")
                raise
            result = outcome.result

            self.ledger.record(review_key=key, round_no=round_no, auth_mode=self.cfg.auth.mode,
                               cost_usd=result.cost_usd, usage=result.usage, model_usage=result.model_usage,
                               session_id=result.session_id, uses=result.uses)
            self.store.set_review(key, **{k: v for k, v in (("session_id", result.session_id),
                                                             ("codex_thread_id", outcome.codex_thread_id)) if v})

            if not result.ok or result.structured is None:
                error = f"{result.subtype}: {'; '.join(result.errors) or result.text[:500]}"
                if result.subtype == "error_max_budget_usd":
                    per_round = self.cfg.budget.per_round_usd
                    source = (f"budget.per_round_usd ${per_round:.2f}" if per_round and per_round <= allowance + 1e-9
                              else "what is left of the month's budget")
                    error = (f"{'; '.join(result.errors)}. This round had ${allowance:.2f} ({source}"
                             + (f", less {verify_cfg.share:.0%} kept for checking findings"
                                if panel_budget < allowance else "")
                             + "); Claude's steps get " + " / ".join(f"{k} {v:.0%}" for k, v in LEAD_SHARE.items())
                             + " of the rest. Raise budget.per_round_usd, or set it to 0 for no cap per round, "
                               "then retry.")
                activity("panel", "error", error)
                self.store.finish_round(round_row["id"], status="failed", error=error, cost_usd=result.cost_usd,
                                        session_id=result.session_id)
                return Outcome(event_id, "failed", f"round {round_no} did not finish: {error}", review_key=key,
                               round=round_no, cost_usd=result.cost_usd)

            checked = await self._verify(key, scopes, result.structured, request,
                                         budget=max(0.0, allowance - result.cost_usd))
        finally:
            await tools.close()
        for r in checked.results:
            self.ledger.record(review_key=key, round_no=round_no, auth_mode=self.cfg.auth.mode,
                               cost_usd=r.cost_usd, usage=r.usage, model_usage=r.model_usage, session_id=r.session_id,
                               uses=r.uses)
        cost = result.cost_usd + checked.cost_usd
        lowered = 0
        if evidence is not None:
            known = self._known(key)
            open_ids = {r["id"] for r in open_rows}
            lowered = lower_unquoted(
                checked.findings, skip=lambda f: f.get("project") != project or f.get("existing_id") in open_ids
                or _print_of(project, f) in known)
            if lowered:
                activity("panel", "stage", f"{lowered} finding(s) lowered: the code they quote is not there")
        structured = {**result.structured, "findings": checked.findings}

        activity("panel", "stage", "publishing")
        summary = self._reconcile(key, round_no, primary, structured, tools)
        output = dict(structured)
        output["_last_comment_id"] = max_comment
        output["_last_message_id"] = max_message
        output["_sandbox_runs"] = [r.as_dict() for r in tools.runs]
        output["_reconcile"] = summary
        output["_usage"] = meter.total(result.uses + [u for r in checked.results for u in r.uses])
        output["_panel"] = {"engines": list(self.cfg.review.engines), "dropped": outcome.dropped + checked.dropped,
                            "notes": outcome.notes, "verified": checked.checked, "checkers": list(self.checkers),
                            "lowered": lowered, "unquoted_refutations": outcome.unquoted_refutations}
        output["_coverage"] = tools.coverage.as_dict()
        report_md = render_markdown(
            key=key, round_no=round_no, output=output, findings=self.store.findings(key),
            scopes=scopes, runs=tools.runs, reconcile=summary, cost_usd=cost,
            budget=self.ledger.status(), requirement=requirement,
        )
        report_paths = self.publisher.publish(key=key, round_no=round_no, markdown=report_md, output=output,
                                              scopes={project: primary})
        repo = self.cfg.projects[project].mcode
        if repo and "mcode" in self.cfg.review.publish:
            activity("panel", "stage", "posting on MCode")
            posted = mcode.McodePublisher(self.cfg, self.store).publish(
                repo=repo, pr=number, head=primary.head_sha, round_no=round_no,
                findings=self.store.findings(key), verdict=structured["verdict"])
            report_paths["mcode"] = posted.as_dict()
        self.store.finish_round(
            round_row["id"], status="completed", verdict=structured["verdict"],
            summary=structured["summary"], output=output, cost_usd=cost,
            session_id=result.session_id, report_path=report_paths.get("file"),
        )
        knowledge.record_pr(self.store, project=project, pr=number, output=structured, files=changed,
                            round_no=round_no)
        self._export(project, number, req_id)
        activity("panel", "stage", f"done: {structured['verdict']}")
        return Outcome(
            event_id, "done",
            f"round {round_no}: {structured['verdict']} - {summary['new']} new, "
            f"{summary['still_open']} still open, {summary['resolved']} resolved",
            review_key=key, round=round_no, verdict=structured["verdict"], cost_usd=cost,
            report=report_paths.get("file"),
            details={"summary": structured["summary"], "reconcile": summary, "published": report_paths},
        )

    async def _verify(self, key: str, scopes: dict[str, ProjectScope], structured: dict[str, Any],
                      base: AgentRequest, *, budget: float) -> verify.VerifyOutcome:
        primary = next(s for s in scopes.values() if s.role == "primary")
        # Findings already in this review (open, or dismissed by a person) were checked or settled before.
        known = self._known(key)
        findings = structured.get("findings", [])
        picked = verify.select(
            findings, self.cfg.verify, project=primary.project,
            skip=lambda f: _print_of(primary.project, f) in known)
        if not picked:
            return verify.VerifyOutcome(findings=findings)

        def reset() -> None:
            for s in scopes.values():
                try:
                    self.workspaces.checkout(key, s.project, s.head_sha)
                except Exception as exc:  # noqa: BLE001 - a dirty checkout must not stop the round
                    base.log("verify", "error", f"could not reset {s.project}: {exc}")

        return await verify.verify(self.runner, findings, picked, base=base, budget_usd=budget, review_key=key,
                                   language=self._language(primary.project), reset=reset,
                                   max_usd=self.cfg.verify.max_usd,
                                   # The checkers have read them already: only running the code adds anything.
                                   needs_tools=bool(self.checkers))

    def _known(self, key: str) -> set[str]:
        """Fingerprints of this review's findings that are open or that a person dismissed."""
        return {r["fingerprint"] for r in self.store.findings(key)
                if r["status"] in ("open", "acknowledged", *DISMISSED_STATUSES)}

    def _evidence(self, scopes: dict[str, ProjectScope]) -> Evidence:
        """Looks quotes up in the commits under review."""
        def read(project: str, path: str, base: bool) -> str | None:
            scope = scopes.get(project)
            if scope is None or not path:
                return None
            sha = (scope.changes.base_sha if scope.changes else None) if base else scope.head_sha
            return self.workspaces.show(project, sha, path) if sha else None

        return Evidence(read, tuple(scopes))

    def _tools(self, key: str, scopes: dict[str, ProjectScope], integrations: list[str], log_dir: Path,
               requirement: str | None, compose_project: str) -> ReviewTools:
        return ReviewTools(
            memory=self.memory, memory_policy=self.cfg.memory.agent_writes, sandbox=self.sandbox,
            workspaces=self.workspaces, scopes=scopes,
            integrations={n: self.cfg.integrations[n] for n in integrations}, log_dir=log_dir,
            requirement=requirement, compose_project=compose_project, allow_exec=self.cfg.sandbox.exec_allowed,
        )

    async def _answer(self, key: str, *, event_id: int, message: str, author: str) -> Outcome:
        """Answer an operator's question in the PR's Claude session."""
        last = self.store.last_completed_round(key)
        if last is None:
            return Outcome(event_id, "done", "message stored; the first review round will take it into account",
                           review_key=key)
        allowance = self._allowance()
        if allowance is None:
            when = iso(self.ledger.next_cycle_start())
            return Outcome(event_id, "deferred", f"monthly credit budget exhausted; retry after {local(when)}",
                           review_key=key, not_before=when, details={"reason": "budget"})
        if not self.store.acquire_lease(key, self.worker_id, LEASE_TTL):
            return Outcome(event_id, "deferred", f"another worker is reviewing {key}", review_key=key,
                           not_before=iso(self.store.clock() + timedelta(minutes=2)), details={"reason": "busy"})
        try:
            project, number = parse_review_key(key)
            pr = self.store.get_pr(project, number)
            scopes, _, _ = self._workspace(key, pr, json.loads(last["heads"]))
            log_dir = self.workspaces.review_dir(key) / ".review-logs" / f"message-{event_id}"
            log_dir.mkdir(parents=True, exist_ok=True)
            activity = Activity(log_dir / "activity.jsonl")
            activity("claude", "stage", "answering the operator")
            integrations = [n for n, i in self.cfg.integrations.items() if set(i.projects) <= set(scopes)]
            tools = self._tools(key, scopes, integrations, log_dir, pr["requirement"],
                                f"review-{slug(key).lower()}-msg")
            review = self.store.get_review(key)
            try:
                result = await self.runner.run(AgentRequest(
                    prompt=build_answer_prompt(review_key=key, message=message, author=author,
                                               open_findings=[_view(r) for r in
                                                              self.store.findings(key, ("open", "acknowledged"))],
                                               language=self._language(project)),
                    system_prompt=system_prompt("claude", language=self._language(project), primary=project),
                    cwd=self.workspaces.review_dir(key), tools=tools, max_budget_usd=allowance,
                    resume=review["session_id"] if self.cfg.review.resume_sessions else None,
                    transcript_path=log_dir / "transcript.jsonl", stage="answer", output_schema=ANSWER_SCHEMA,
                    activity=activity, subject=self._subject(project, number), language=self._language(project),
                ))
            finally:
                await tools.close()
        finally:
            self.store.release_lease(key, self.worker_id)
        self.ledger.record(review_key=key, round_no=None, auth_mode=self.cfg.auth.mode, cost_usd=result.cost_usd,
                           usage=result.usage, model_usage=result.model_usage, session_id=result.session_id,
                           uses=result.uses)
        if result.session_id:
            self.store.set_review(key, session_id=result.session_id)
        if not result.ok or not result.structured:
            error = f"{result.subtype}: {'; '.join(result.errors) or result.text[:500]}"
            activity("claude", "error", error)
            return Outcome(event_id, "failed", f"no answer: {error}", review_key=key, cost_usd=result.cost_usd)
        reply = str(result.structured.get("reply", "")).strip()
        self.store.add_message(key, "agent", reply)
        activity("claude", "stage", "answered")
        return Outcome(event_id, "done", reply, review_key=key, cost_usd=result.cost_usd,
                       details={"reply": reply, "memories": tools.proposed_memories})

    async def _thread(self, event_id: int, p: dict[str, Any]) -> Outcome:
        """A comment thread on an MCode PR: check what others said against the
        code. In a thread I started, resolve it when they are right, else
        reply; in any other thread, only report to me."""
        repo = self.cfg.projects[p["project"]].mcode
        if not repo:
            raise EventError(f"pr.thread is for MCode PRs; {p['project']} is not one")
        number = p["pr"]
        client = mcode.Client(self.cfg.mcode.tool, timeout_s=self.cfg.mcode.timeout_s)
        comment = p.get("comment")
        listing = client.thread(repo, number, comment)
        if listing.code == 3:
            return Outcome(event_id, "done", f"{repo}#{number}: comment {comment} was deleted")
        if not listing.ok:
            raise EventError(f"tusk-mcode list {repo}#{number} failed ({listing.code}): {listing.error}")
        me = str(listing.data.get("me") or "")
        comments = listing.data.get("comments") or []
        by_id = {c.get("id"): c for c in comments}
        trigger = by_id.get(comment) if comment else next(
            (c for c in sorted(comments, key=lambda c: -int(c.get("id") or 0)) if c.get("author") != me), None)
        if trigger is None:
            return Outcome(event_id, "skipped", f"{repo}#{number}: comment {comment or '(newest)'} not found")
        if not comment:
            # No commentId in the notice: find the thread by walking up its replies.
            root = trigger
            while root.get("reply_to") in by_id:
                root = by_id[root["reply_to"]]
            listing = client.thread(repo, number, root.get("id"))
            if not listing.ok:
                raise EventError(f"tusk-mcode list {repo}#{number} failed ({listing.code}): {listing.error}")
            comments = listing.data.get("comments") or [trigger]
        thread = sorted(comments, key=lambda c: int(c.get("id") or 0))
        root = thread[0]
        updated = "更新了" in str(p.get("notice", ""))
        if trigger.get("author") == me and not updated:
            return Outcome(event_id, "skipped", f"{repo}#{number}: my own comment")
        seen_key = mcode.THREAD_PREFIX + str(root.get("id"))
        signature = f"{max(int(c.get('id') or 0) for c in thread)}:{root.get('state') or ''}"
        if self.store.get_meta(seen_key) == signature:
            return Outcome(event_id, "skipped", f"{repo}#{number}: thread #{root.get('id')} has nothing new")

        synced, skip = self._mcode_sync(event_id, _pr_only(p))
        if skip:
            return skip
        pr_row = self._record_pr(synced)
        key = review_key(p["project"], number)
        mine = root.get("author") == me
        can_resolve = mine and root.get("state") == "open"
        finding = next((r for r in self.store.findings(key)
                        if self.store.get_meta(mcode.COMMENT_PREFIX + r["id"]) == str(root.get("id"))), None)

        allowance = self._allowance()
        if allowance is None:
            when = iso(self.ledger.next_cycle_start())
            return Outcome(event_id, "deferred", f"monthly credit budget exhausted; retry after {local(when)}",
                           review_key=key, not_before=when, details={"reason": "budget"})
        if not self.store.acquire_lease(key, self.worker_id, LEASE_TTL):
            return Outcome(event_id, "deferred", f"another worker is reviewing {key}", review_key=key,
                           not_before=iso(self.store.clock() + timedelta(minutes=2)), details={"reason": "busy"})
        try:
            head = pr_row["head_sha"] or ""
            scopes, _, _ = self._workspace(key, pr_row, {f"{p['project']}#{number}": head})
            log_dir = self.workspaces.review_dir(key) / ".review-logs" / f"thread-{event_id}"
            log_dir.mkdir(parents=True, exist_ok=True)
            activity = Activity(log_dir / "activity.jsonl")
            activity("claude", "stage", f"checking thread #{root.get('id')}")
            tools = self._tools(key, scopes, [], log_dir, pr_row["requirement"], f"review-{slug(key).lower()}-thr")
            review = self.store.get_review(key)
            language = self._language(p["project"])
            try:
                result = await self.runner.run(AgentRequest(
                    prompt=build_thread_prompt(review_key=key, thread=thread, me=me, mine=mine,
                                               can_resolve=can_resolve, trigger=trigger.get("id"), head=head,
                                               finding=_view(finding) if finding is not None else None,
                                               language=language),
                    system_prompt=system_prompt("claude", language=language, primary=p["project"]),
                    cwd=self.workspaces.review_dir(key), tools=tools,
                    max_budget_usd=allowance,
                    resume=review["session_id"] if review and self.cfg.review.resume_sessions else None,
                    transcript_path=log_dir / "transcript.jsonl", stage="thread", output_schema=THREAD_SCHEMA,
                    activity=activity, primary_project=p["project"],
                    subject=self._subject(p["project"], number), language=language,
                ))
            finally:
                await tools.close()
        finally:
            self.store.release_lease(key, self.worker_id)
        self.ledger.record(review_key=key, round_no=None, auth_mode=self.cfg.auth.mode, cost_usd=result.cost_usd,
                           usage=result.usage, model_usage=result.model_usage, session_id=result.session_id,
                           uses=result.uses)
        if result.session_id:
            self.store.set_review(key, session_id=result.session_id)
        if not result.ok or not result.structured:
            error = f"{result.subtype}: {'; '.join(result.errors) or result.text[:500]}"
            activity("claude", "error", error)
            return Outcome(event_id, "failed", f"thread not checked: {error}", review_key=key,
                           cost_usd=result.cost_usd)

        out = result.structured
        action = out.get("action") if mine else "none"
        text = str(out.get("reply") or "").strip()
        done = "nothing posted"
        if action == "resolve" and not can_resolve:
            action = "reply" if text else "none"
        if action in ("resolve", "reply") and "mcode" not in self.cfg.review.publish:
            done = f"would {action}; MCode publishing is off"
        elif action == "resolve":
            answer = client.resolve(repo, number, str(root.get("id")))
            if not answer.ok:
                return Outcome(event_id, "failed", f"resolve failed ({answer.code}): {answer.error}",
                               review_key=key, cost_usd=result.cost_usd)
            done = f"thread #{root.get('id')} resolved"
            if finding is not None:
                outcome = {"fixed": "fixed", "not_a_problem": "false_positive",
                           "accepted": "wont_fix"}.get(str(out.get("reason")), "unclear")
                self.store.update_finding(finding["id"], status="resolved", outcome=outcome, outcome_by="thread",
                                          resolution_note=f"MCode thread resolved: {clip_line(out['assessment'])}")
        elif action == "reply" and text:
            answer = client.reply(repo, number, int(trigger.get("id")), text)
            if not answer.ok:
                return Outcome(event_id, "failed", f"reply failed ({answer.code}): {answer.error}",
                               review_key=key, cost_usd=result.cost_usd)
            done = f"replied in thread #{root.get('id')}"
        self.store.set_meta(seen_key, signature)
        activity("claude", "stage", done)
        holds = {"yes": "holds", "no": "does not hold", "partly": "holds in part", "unclear": "unclear"}.get(
            str(out.get("holds")), str(out.get("holds")))
        message = (f"{repo}#{number} thread #{root.get('id')} ({'mine' if mine else 'not mine'}): {holds}; {done}"
                   f"\n{str(out.get('assessment', '')).strip()}")
        if text and action == "reply":
            message += f"\n\nReply: {text}"
        return Outcome(event_id, "done", message, review_key=key, cost_usd=result.cost_usd,
                       details={"thread": root.get("id"), "action": action, "holds": out.get("holds"),
                                "reason": out.get("reason"),
                                "reply": text if action == "reply" else ""})

    async def _fix(self, event_id: int, p: dict[str, Any]) -> Outcome:
        """The AI review's open issues on the owner's own MCode PR: check each,
        fix those that hold in a checkout of their own, and commit and push
        to the PR's source branch when the tests passed or could not run."""
        repo = self.cfg.projects[p["project"]].mcode
        if not repo:
            raise EventError(f"pr.fix is for MCode PRs; {p['project']} is not one")
        number, project = p["pr"], p["project"]
        client = mcode.Client(self.cfg.mcode.tool, timeout_s=self.cfg.mcode.timeout_s)
        try:
            view = client.view(repo, number)
        except mcode.McodeError as exc:
            raise EventError(str(exc)) from None
        listing = client.thread(repo, number, None)
        if not listing.ok:
            raise EventError(f"tusk-mcode list {repo}#{number} failed ({listing.code}): {listing.error}")
        me = str(listing.data.get("me") or "")
        fields = mcode.pr_fields(view)
        head, branch, source = fields["head_sha"] or "", fields["head_ref"] or "", mcode.source_repo(view)
        if view.get("state") != "OPEN":
            return Outcome(event_id, "skipped", f"{repo}#{number} is {view.get('state')}")
        if fields["author"] != me:
            return Outcome(event_id, "skipped", f"{repo}#{number} is not my PR; its issues are not mine to fix")
        if not (head and branch and source):
            raise EventError(f"{repo}#{number}: MCode gave no source branch, repository or head")

        issues, skipped = [], []
        for cid in dict.fromkeys(p.get("comments") or []):
            reply = client.thread(repo, number, cid)
            if reply.code == 3:
                skipped.append(f"#{cid} deleted")
                continue
            if not reply.ok:
                raise EventError(f"tusk-mcode list {repo}#{number} --comment {cid} failed ({reply.code}): "
                                 f"{reply.error}")
            thread = sorted(reply.data.get("comments") or [], key=lambda c: int(c.get("id") or 0))
            if not thread:
                skipped.append(f"#{cid} not found")
                continue
            root = thread[0]
            if root.get("state") and root.get("state") != "open":
                skipped.append(f"#{root.get('id')} {root.get('state')}")
                continue
            signature = f"{head}:{max(int(c.get('id') or 0) for c in thread)}"
            if self.store.get_meta(mcode.FIX_PREFIX + str(root.get("id"))) == signature:
                skipped.append(f"#{root.get('id')} handled at this head")
                continue
            issues.append({"id": root.get("id"), "thread": thread, "signature": signature})
        if not issues:
            return Outcome(event_id, "skipped", f"{repo}#{number}: no open issue to fix"
                           + (f" ({'; '.join(skipped)})" if skipped else ""))

        key = review_key(project, number)
        pr_row = self._record_pr({**_pr_only(p), **{k: v for k, v in fields.items() if v}})
        allowance = self._allowance()
        if allowance is None:
            when = iso(self.ledger.next_cycle_start())
            return Outcome(event_id, "deferred", f"monthly credit budget exhausted; retry after {local(when)}",
                           review_key=key, not_before=when, details={"reason": "budget"})
        if not self.store.acquire_lease(key, self.worker_id, LEASE_TTL):
            return Outcome(event_id, "deferred", f"another worker is reviewing {key}", review_key=key,
                           not_before=iso(self.store.clock() + timedelta(minutes=2)), details={"reason": "busy"})
        try:
            head = self.workspaces.ensure_head(project, pr=number, head_sha=head, head_ref=branch)
            fix_key = f"{key} fix"
            worktree = self.workspaces.checkout(fix_key, project, head)
            root_dir = self.workspaces.review_dir(fix_key)
            pcfg = self.cfg.projects[project]
            scopes = {project: ProjectScope(
                project=project, role="primary", worktree=worktree, steps=tuple(pcfg.steps),
                has_setup=bool(pcfg.setup), review_notes=pcfg.review_notes, pr=number, title=pr_row["title"],
                body=pr_row["body"], author=pr_row["author"], base_ref=pr_row["base_ref"], head_sha=head)}
            log_dir = self.workspaces.review_dir(key) / ".review-logs" / f"fix-{event_id}"
            log_dir.mkdir(parents=True, exist_ok=True)
            activity = Activity(log_dir / "activity.jsonl")
            activity("claude", "stage", f"fixing {len(issues)} issue(s)")
            can_exec = self.cfg.mcode.fix_exec
            tools = ReviewTools(
                memory=self.memory, memory_policy=self.cfg.memory.agent_writes, sandbox=self.sandbox,
                workspaces=self.workspaces, scopes=scopes, integrations={}, log_dir=log_dir,
                requirement=pr_row["requirement"], compose_project=f"review-{slug(key).lower()}-fix",
                allow_exec=can_exec)
            language = self._language(project)
            try:
                result = await self.runner.run(AgentRequest(
                    prompt=build_fix_prompt(review_key=key, project=project, head=head, issues=issues, me=me,
                                            can_exec=can_exec, language=language),
                    system_prompt=system_prompt("claude", language=language, primary=project),
                    cwd=root_dir, tools=tools, max_budget_usd=allowance,
                    transcript_path=log_dir / "transcript.jsonl", stage="fix", output_schema=FIX_SCHEMA,
                    activity=activity, primary_project=project, writable=True,
                    subject=self._subject(project, number), language=language,
                ))
            finally:
                await tools.close()
            self.ledger.record(review_key=key, round_no=None, auth_mode=self.cfg.auth.mode,
                               cost_usd=result.cost_usd, usage=result.usage, model_usage=result.model_usage,
                               session_id=result.session_id, uses=result.uses)
            if not result.ok or not result.structured:
                self.workspaces.checkout(fix_key, project, head)
                error = f"{result.subtype}: {'; '.join(result.errors) or result.text[:500]}"
                activity("claude", "error", error)
                return Outcome(event_id, "failed", f"issues not fixed: {error}", review_key=key,
                               cost_usd=result.cost_usd)
            out = result.structured
            changed = git("status", "--porcelain", cwd=worktree).strip()
            done, commit = self._fix_land(fix_key, project, worktree, head=head, changed=bool(changed), out=out,
                                          client=client, repo=repo, number=number, source=source, branch=branch)
        finally:
            self.store.release_lease(key, self.worker_id)

        for issue in issues:
            self.store.set_meta(mcode.FIX_PREFIX + str(issue["id"]), issue["signature"])
        activity("claude", "stage", done)
        marks = {"holds": "holds", "partly": "holds in part", "does_not_hold": "does not hold",
                 "unclear": "unclear", "already_fixed": "already fixed"}
        lines = [f"{repo}#{number} AI review issues: {len(issues)}; {done}"]
        for item in out.get("items") or []:
            lines.append(f"- #{item.get('comment')}: {marks.get(item.get('verdict'), item.get('verdict'))}"
                         f"{' (changed)' if item.get('changed') else ''}: {clip_line(item.get('reason', ''), 200)}")
        if out.get("test_notes"):
            lines.append(f"Tests ({out.get('tests')}): {clip_line(out['test_notes'], 300)}")
        lines += [f"Skipped: {'; '.join(skipped)}"] if skipped else []
        lines.append(str(out.get("summary") or "").strip())
        return Outcome(event_id, "done", "\n".join(lines), review_key=key, cost_usd=result.cost_usd,
                       details={"fix": {"commit": commit, "result": done, "tests": out.get("tests"),
                                        "items": out.get("items") or []}})

    def _fix_land(self, fix_key: str, project: str, worktree: Path, *, head: str, changed: bool,
                  out: dict[str, Any], client: mcode.Client, repo: str, number: int, source: str,
                  branch: str) -> tuple[str, str | None]:
        """Commit and push the fix turn's edits; what happened and the commit."""
        def reset() -> None:
            self.workspaces.checkout(fix_key, project, head)

        if not changed:
            return "no code changed", None
        if out.get("tests") == "failed":
            diff = git("diff", cwd=worktree)[:4000]
            reset()
            return f"tests failed, nothing committed; the change was:\n{diff}", None
        view = client.view(repo, number)
        now = mcode.pr_fields(view)
        if view.get("state") != "OPEN" or now["head_sha"] != head:
            reset()
            return f"the PR moved on ({view.get('state')}, head {str(now['head_sha'])[:8]}); nothing committed", None
        message = str(out.get("commit_message") or "").strip() or "Fix the AI review's issues"
        who = re.fullmatch(r"\s*(.+?)\s*<([^<>\s]+)>\s*", self.cfg.mcode.git_author or "")
        identity = ["-c", f"user.name={who.group(1)}", "-c", f"user.email={who.group(2)}"] if who else []
        if not who and not git("config", "user.email", cwd=worktree, check=False).strip():
            diff = git("diff", cwd=worktree)[:4000]
            reset()
            return ("not committed: no commit identity (set mcode.git_author or git's user.email); "
                    f"the change was:\n{diff}"), None
        git("add", "-A", cwd=worktree)
        git(*identity, "commit", "--quiet", "--no-verify", "-m", message, cwd=worktree)
        commit = git("rev-parse", "HEAD", cwd=worktree).strip()
        if "mcode" not in self.cfg.review.publish:
            return f"committed {commit[:10]}, not pushed: MCode publishing is off", commit
        url = self.cfg.mcode.git_url.format(repo=source)
        try:
            git("push", "--quiet", url, f"HEAD:refs/heads/{branch}", cwd=worktree, timeout=300)
        except GitError as exc:
            return f"committed {commit} but the push to {branch} failed: {clip_line(str(exc), 300)}", commit
        return f"pushed {commit[:10]} to {branch}", commit

    def _reconcile(self, key: str, round_no: int, primary: ProjectScope, out: dict[str, Any],
                   tools: ReviewTools) -> dict[str, Any]:
        summary: dict[str, Any] = {"new": 0, "updated": 0, "suppressed": [], "still_open": 0, "resolved": 0,
                                   "memories": list(tools.proposed_memories), "other_projects": 0}
        open_ids = {r["id"] for r in self.store.findings(key, ("open", "acknowledged"))}

        for item in out.get("previous_findings", []):
            fid = item.get("id")
            if fid not in open_ids:
                continue
            note = str(item.get("note", ""))
            if item.get("status") in ("resolved", "obsolete"):
                self.store.update_finding(fid, status="resolved", last_round=round_no, outcome_by="review",
                                          outcome="fixed" if item["status"] == "resolved" else "obsolete",
                                          resolution_note=f"round {round_no}: {item['status']}: {note}")
                summary["resolved"] += 1
            else:
                self.store.update_finding(fid, last_round=round_no)

        for f in out.get("findings", []):
            if f.get("project") != primary.project:
                # Each project's problems belong to its own PR's session.
                summary["other_projects"] += 1
                continue
            fields = {
                "project": primary.project, "pr": primary.pr, "file": f.get("file", ""), "line": f.get("line"),
                "severity": f["severity"], "category": f["category"], "title": f["title"].strip(),
                "detail": f.get("detail", ""), "suggestion": f.get("suggestion", ""),
                "provenance": f.get("provenance", ""), "verification": f.get("verification", ""),
                "evidence": evidence_json(f),
            }
            fields["fingerprint"] = fingerprint(primary.project, fields["file"], fields["category"], fields["title"])
            # A later round does not check a known finding again: keep its earlier verification and quotes.
            updates = {k: v for k, v in fields.items()
                       if k not in ("project", "pr", "fingerprint") and (k not in ("verification", "evidence") or v)}
            existing = f.get("existing_id")
            if existing:
                row = self.store.get_finding(existing)
                if row is not None and row["review_key"] == key and row["status"] in ("open", "acknowledged",
                                                                                      "resolved"):
                    self.store.update_finding(existing, last_round=round_no, status=(
                        "open" if row["status"] == "resolved" else row["status"]), outcome="", outcome_by="", **updates)
                    summary["updated"] += 1
                    continue
            matches = self.store.findings_by_fingerprint(key, fields["fingerprint"])
            dismissed = [m for m in matches if m["status"] in DISMISSED_STATUSES]
            if dismissed:
                summary["suppressed"].append({"title": fields["title"], "dismissed_as": dismissed[0]["id"]})
                continue
            live = [m for m in matches if m["status"] in ("open", "acknowledged")]
            if live:
                self.store.update_finding(live[0]["id"], last_round=round_no, **updates)
                summary["updated"] += 1
                continue
            self.store.insert_finding(key, round_no, fields)
            summary["new"] += 1

        if self.cfg.memory.agent_writes != "off":
            status = "active" if self.cfg.memory.agent_writes == "auto" else "pending"
            requirement = self.store.get_pr(primary.project, primary.pr)["requirement"]
            for m in out.get("memory_suggestions", []):
                project = m.get("project")
                if project is not None and project not in self.cfg.projects:
                    continue
                kind = m.get("kind", "note")
                try:
                    mid = self.memory.add(m.get("content", ""), kind=kind, project=project,
                                          requirement=requirement if kind in ("contract", "decision") else None,
                                          source="agent", status=status, confidence=0.5)
                except ValueError:
                    continue
                if mid not in summary["memories"]:
                    summary["memories"].append(mid)

        summary["still_open"] = len(self.store.findings(key, ("open", "acknowledged")))
        return summary


def _pr_only(p: dict[str, Any]) -> dict[str, Any]:
    return {k: p[k] for k in ("project", "pr", "head_sha", "requirement") if k in p}


def _print_of(project: str, f: dict[str, Any]) -> str:
    return fingerprint(project, f.get("file", ""), f["category"], f["title"].strip())


def evidence_json(f: dict[str, Any]) -> str:
    """The evidence column of a finding: its checked quotes, and the note when it has none."""
    value = {k: v for k, v in (("citations", f.get("evidence")), ("note", f.get("evidence_note"))) if v}
    return json.dumps(value, ensure_ascii=False) if value else ""


def _view(row: Any) -> FindingView:
    return FindingView(
        id=row["id"], project=row["project"], file=row["file"], line=row["line"], severity=row["severity"],
        category=row["category"], title=row["title"], detail=row["detail"], status=row["status"],
        resolution_note=row["resolution_note"], first_round=row["first_round"],
    )


def clip_line(text: str, limit: int = 300) -> str:
    one = " ".join(str(text).split())
    return one if len(one) <= limit else one[:limit - 1] + "…"
