"""Event handling and review rounds.

Events arrive from an external CLI (`review-agent emit <type>`), are queued
in SQLite and handled here. A review is keyed by its subject:

* `pr:<project>#<number>` for a PR on its own;
* `req:<requirement>` for every PR linked to one requirement, across
  projects. Linking a PR moves its review (and open findings) into the
  requirement's review, and any later event on one of those PRs re-reviews
  the requirement as a whole.

Each review runs in rounds. A round checks out every PR in scope, works out
what changed since the previous round, builds the prompt from the database
(open findings, dismissed findings, new comments, team memory) and runs the
agent. Its structured output is reconciled into the findings table.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import socket
from dataclasses import dataclass, field
from datetime import timedelta
from pathlib import Path
from typing import Any, Callable

from .budget import CreditLedger
from .config import Config
from .context import CommentView, FindingView, ProjectScope, RoundContext
from .memory import MemoryStore
from .prompts import SYSTEM_PROMPT, build_round_prompt
from .report import Publisher, render_markdown
from .runner import AgentRequest, AgentRunner
from .sandbox import Sandbox
from .store import DISMISSED_STATUSES, Store, iso
from .tools import ReviewTools
from .workspace import GitError, Workspaces, slug

PR_EVENTS = ("pr.opened", "pr.synchronize", "pr.reopened")
EVENT_TYPES = (*PR_EVENTS, "pr.comment", "pr.closed", "review.run", "review.feedback",
               "requirement.link", "requirement.review")
FEEDBACK_VERDICTS = ("false_positive", "wont_fix", "acknowledged", "resolved", "open")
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


class Orchestrator:
    def __init__(self, cfg: Config, store: Store, runner: AgentRunner, *, workspaces: Workspaces | None = None,
                 sandbox: Sandbox | None = None, publisher: Publisher | None = None) -> None:
        self.cfg = cfg
        self.store = store
        self.runner = runner
        self.memory = MemoryStore(store)
        self.ledger = CreditLedger(store, cfg.budget)
        self.workspaces = workspaces or Workspaces(cfg.state_dir, cfg.projects)
        self.sandbox = sandbox or Sandbox(cfg.sandbox, cfg.projects)
        self.publisher = publisher or Publisher(cfg)
        self.worker_id = f"{socket.gethostname()}:{os.getpid()}"

    # ---- queue ------------------------------------------------------------------

    def emit(self, type_: str, payload: dict[str, Any], *, delivery_id: str | None = None) -> tuple[int, bool]:
        if type_ not in EVENT_TYPES:
            raise EventError(f"unknown event type {type_!r}; known: {', '.join(EVENT_TYPES)}")
        self._validate(type_, payload)
        return self.store.enqueue_event(type_, payload, subject=event_subject(type_, payload),
                                        delivery_id=delivery_id)

    async def process(self, event_id: int | None = None) -> Outcome | None:
        row = self.store.claim_event(event_id)
        if row is None:
            return None
        payload = json.loads(row["payload"])
        try:
            outcome = await self._dispatch(row["id"], row["type"], payload, row["subject"])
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
        return outcome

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

        if type_ in (*PR_EVENTS, "pr.comment", "pr.closed") or (type_ == "review.run" and "project" in p):
            need("project", "pr")
            self._known_project(p["project"])
            if not isinstance(p["pr"], int) or p["pr"] <= 0:
                raise EventError("pr must be a positive integer")
        if type_ == "pr.comment":
            need("body")
        if type_ == "review.feedback":
            need("finding", "verdict")
            if p["verdict"] not in FEEDBACK_VERDICTS:
                raise EventError(f"verdict must be one of {FEEDBACK_VERDICTS}")
        if type_ in ("requirement.link", "requirement.review") or (type_ == "review.run" and "project" not in p):
            need("requirement")
            if not re.match(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$", str(p["requirement"])):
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
        if name not in self.cfg.projects:
            raise EventError(f"unknown project {name!r}; configured: {sorted(self.cfg.projects)}")

    async def _dispatch(self, event_id: int, type_: str, p: dict[str, Any], subject: str | None) -> Outcome:
        self._validate(type_, p)
        if type_ in PR_EVENTS:
            newer = self.store.newer_pending_event(subject or "", event_id, PR_EVENTS)
            if newer:
                return Outcome(event_id, "skipped", f"superseded by event {newer}")
            pr = self._record_pr(p)
            key = self._review_key_for(pr["project"], pr["number"])
            return await self.run_round(key, event_id=event_id, trigger=type_, require_new_commits=True)
        if type_ == "pr.comment":
            self._record_pr(p)
            self.store.add_comment(p["project"], p["pr"], str(p.get("author", "")), str(p["body"]))
            command = self.cfg.review.trigger_command
            if command and command in str(p["body"]):
                key = self._review_key_for(p["project"], p["pr"])
                comment = CommentView(p["project"], p["pr"], str(p.get("author", "")), str(p["body"]))
                return await self.run_round(key, event_id=event_id, trigger="review requested in a comment",
                                            trigger_comment=comment)
            return Outcome(event_id, "done", "comment stored for the next round")
        if type_ == "review.run":
            if "project" in p:
                self._record_pr(p)
                key = self._review_key_for(p["project"], p["pr"])
            else:
                key = f"req:{p['requirement']}"
            return await self.run_round(key, event_id=event_id, trigger="manual run")
        if type_ == "review.feedback":
            return self._feedback(event_id, p)
        if type_ == "requirement.link":
            return self._link(event_id, p)
        if type_ == "requirement.review":
            return await self.run_round(f"req:{p['requirement']}", event_id=event_id, trigger="requirement review")
        if type_ == "pr.closed":
            return self._closed(event_id, p)
        raise EventError(f"no handler for {type_}")

    def _record_pr(self, p: dict[str, Any]) -> Any:
        fields = {k: p.get(k) for k in ("title", "body", "author", "base_ref", "head_ref", "head_sha")}
        row = self.store.upsert_pr(p["project"], p["pr"], **fields)
        if not row["base_ref"]:
            row = self.store.upsert_pr(p["project"], p["pr"], base_ref=self.cfg.project(p["project"]).default_branch)
        if row["state"] != "open" and p.get("head_sha"):
            row = self.store.upsert_pr(p["project"], p["pr"], state="open")
        if p.get("requirement"):
            self._link_pr(str(p["requirement"]), p["project"], p["pr"])
            row = self.store.get_pr(p["project"], p["pr"])
        return row

    def _review_key_for(self, project: str, number: int) -> str:
        pr = self.store.get_pr(project, number)
        if pr is not None and pr["requirement"]:
            return f"req:{pr['requirement']}"
        return f"pr:{project}#{number}"

    # ---- requirements, feedback, close ------------------------------------------

    def _link_pr(self, req: str, project: str, number: int) -> None:
        self.store.upsert_requirement(req)
        pr = self.store.upsert_pr(project, number)
        if pr["requirement"] == req:
            return
        old_key = f"req:{pr['requirement']}" if pr["requirement"] else f"pr:{project}#{number}"
        self.store.upsert_pr(project, number, requirement=req)
        new_key = f"req:{req}"
        self.store.ensure_review(new_key, "requirement")
        if self.store.get_review(old_key) is not None:
            moved = self.store.db.execute(
                "UPDATE findings SET review_key=? WHERE review_key=? AND project=? AND pr=?",
                (new_key, old_key, project, number),
            ).rowcount
            if old_key.startswith("pr:"):
                self.store.set_review(old_key, status="merged_into_requirement")
            if moved:
                self.store.db.execute(
                    "UPDATE rounds SET summary = COALESCE(summary,'') || ? WHERE review_key=? AND number=("
                    "SELECT MAX(number) FROM rounds WHERE review_key=?)",
                    (f"\n\n(Findings moved to {new_key}.)", old_key, old_key),
                )

    def _link(self, event_id: int, p: dict[str, Any]) -> Outcome:
        req = str(p["requirement"])
        self.store.upsert_requirement(req, title=p.get("title"), description=p.get("description"))
        for item in p.get("prs") or []:
            self.store.upsert_pr(item["project"], item["pr"],
                                 base_ref=item.get("base_ref"), head_sha=item.get("head_sha"),
                                 title=item.get("title"))
            row = self.store.get_pr(item["project"], item["pr"])
            if not row["base_ref"]:
                self.store.upsert_pr(item["project"], item["pr"],
                                     base_ref=self.cfg.project(item["project"]).default_branch)
            self._link_pr(req, item["project"], item["pr"])
        prs = self.store.prs_for_requirement(req, open_only=False)
        listed = ", ".join(f"{r['project']}#{r['number']}" for r in prs)
        return Outcome(event_id, "done", f"requirement {req} links {listed or 'no PRs'}", review_key=f"req:{req}")

    def _feedback(self, event_id: int, p: dict[str, Any]) -> Outcome:
        finding = self.store.get_finding(str(p["finding"]))
        if finding is None:
            raise EventError(f"unknown finding {p['finding']}")
        verdict, note = p["verdict"], str(p.get("note", "")).strip()
        author = str(p.get("author", "")).strip()
        self.store.update_finding(finding["id"], status=verdict,
                                  resolution_note=(f"{author}: {note}" if author and note else note))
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
        self.store.upsert_pr(p["project"], p["pr"], state=state)
        key = self._review_key_for(p["project"], p["pr"])
        remaining = []
        if key.startswith("req:"):
            remaining = self.store.prs_for_requirement(key[4:], open_only=True)
        learned = []
        if not remaining:
            if self.store.get_review(key) is not None:
                self.store.set_review(key, status="closed")
            if state == "merged":
                learned = self._learn_patterns(key)
        return Outcome(event_id, "done",
                       f"{p['project']}#{p['pr']} {state}"
                       + ("" if remaining else f"; review {key} closed")
                       + (f"; {len(learned)} pattern memories" if learned else ""),
                       review_key=key, details={"memories": learned})

    def _learn_patterns(self, key: str) -> list[int]:
        """Findings the author fixed become recurring-pitfall memories."""
        if self.cfg.memory.agent_writes == "off":
            return []
        status = "active" if self.cfg.memory.agent_writes == "auto" else "pending"
        ids = []
        for f in self.store.findings(key, ("resolved",)):
            if f["severity"] not in ("blocker", "major"):
                continue
            text = f"Recurring {f['category']} pitfall: {f['title']} (fixed during review of {key})."
            ids.append(self.memory.add(text, kind="pattern", project=f["project"], tags=[f["category"]],
                                       source="agent", status=status, confidence=0.6))
        return ids

    # ---- rounds -----------------------------------------------------------------

    async def run_round(self, key: str, *, event_id: int, trigger: str, require_new_commits: bool = False,
                        trigger_comment: CommentView | None = None) -> Outcome:
        kind = "requirement" if key.startswith("req:") else "pr"
        review = self.store.ensure_review(key, kind)
        prs = self._prs_in_scope(key)
        if not prs:
            return Outcome(event_id, "skipped", f"no open PRs in {key}", review_key=key)
        if review["status"] != "open":
            # A closed review with an open PR again: the PR was reopened.
            self.store.set_review(key, status="open")

        completed = [r for r in self.store.rounds(key) if r["status"] == "completed"]
        if len(completed) >= self.cfg.review.max_rounds:
            return Outcome(event_id, "skipped", f"{key} reached max_rounds={self.cfg.review.max_rounds}",
                           review_key=key)

        allowance = self.ledger.round_allowance()
        if allowance is None:
            when = iso(self.ledger.next_cycle_start())
            return Outcome(event_id, "deferred", f"monthly credit budget exhausted; retry after {when}",
                           review_key=key, not_before=when,
                           details={"reason": "budget", "budget": self.ledger.status().as_dict()})

        if not self.store.acquire_lease(key, self.worker_id, LEASE_TTL):
            later = iso(self.store.clock() + timedelta(minutes=2))
            return Outcome(event_id, "deferred", f"another worker is reviewing {key}", review_key=key,
                           not_before=later, details={"reason": "busy"})
        try:
            return await self._round(key, kind, prs, event_id=event_id, trigger=trigger, allowance=allowance,
                                     require_new_commits=require_new_commits, trigger_comment=trigger_comment)
        finally:
            self.store.release_lease(key, self.worker_id)

    def _prs_in_scope(self, key: str) -> list[Any]:
        if key.startswith("req:"):
            return self.store.prs_for_requirement(key[4:], open_only=True)
        project, number = key[3:].rsplit("#", 1)
        pr = self.store.get_pr(project, int(number))
        return [pr] if pr is not None and pr["state"] == "open" else []

    async def _round(self, key: str, kind: str, prs: list[Any], *, event_id: int, trigger: str, allowance: float,
                     require_new_commits: bool, trigger_comment: CommentView | None) -> Outcome:
        last = self.store.last_completed_round(key)
        previous_heads: dict[str, str] = json.loads(last["heads"]) if last else {}

        scopes: dict[str, ProjectScope] = {}
        heads: dict[str, str] = {}
        notes: list[str] = []
        for pr in prs:
            project, number = pr["project"], pr["number"]
            if project in scopes:
                notes.append(f"{project}#{number} is skipped: only one PR per project is reviewed per "
                             f"requirement (already reviewing #{scopes[project].pr}).")
                continue
            head = self.workspaces.ensure_head(project, pr=number, head_sha=pr["head_sha"] or None,
                                               head_ref=pr["head_ref"] or None)
            if pr["head_sha"] != head:
                self.store.upsert_pr(project, number, head_sha=head)
            label = f"{project}#{number}"
            heads[label] = head
            worktree = self.workspaces.checkout(key, project, head)
            changes = self.workspaces.changeset(project, pr=number, base_ref=pr["base_ref"], head_sha=head,
                                                previous_head=previous_heads.get(label))
            pcfg = self.cfg.projects[project]
            scopes[project] = ProjectScope(
                project=project, pr=number, title=pr["title"], body=pr["body"], author=pr["author"],
                base_ref=pr["base_ref"], worktree=worktree, changes=changes, steps=tuple(pcfg.steps),
                has_setup=bool(pcfg.setup), review_notes=pcfg.review_notes,
            )

        if require_new_commits and last and all(heads.get(k) == v for k, v in previous_heads.items()) \
                and set(heads) == set(previous_heads):
            return Outcome(event_id, "skipped", f"no new commits since round {last['number']}", review_key=key)

        req_id = key[4:] if kind == "requirement" else None
        requirement = self.store.get_requirement(req_id) if req_id else None
        last_comment = int(json.loads(last["output"] or "{}").get("_last_comment_id", 0)) if last else 0
        comment_rows = self.store.comments_after([(p["project"], p["number"]) for p in prs], last_comment)
        comments = [CommentView(c["project"], c["pr"], c["author"], c["body"]) for c in comment_rows
                    if not (trigger_comment and c["body"] == trigger_comment.body)]
        max_comment = max([c["id"] for c in comment_rows], default=last_comment)

        open_rows = self.store.findings(key, ("open", "acknowledged"))
        dismissed_rows = self.store.findings(key, DISMISSED_STATUSES)
        hints = [s.title for s in scopes.values()] + [p for s in scopes.values() for _, p in s.changes.files[:80]]
        memories = self.memory.relevant(projects=list(scopes), requirement=req_id, hints=hints,
                                        limit=self.cfg.memory.inject_limit)
        integrations = [n for n, i in self.cfg.integrations.items() if set(i.projects) <= set(scopes)]

        round_row = self.store.start_round(key, trigger_event=event_id, trigger=trigger, heads=heads)
        round_no = round_row["number"]
        log_dir = self.workspaces.review_dir(key) / ".review-logs" / f"round-{round_no}"
        log_dir.mkdir(parents=True, exist_ok=True)

        ctx = RoundContext(
            review_key=key, kind=kind, round_no=round_no, trigger=trigger, trigger_comment=trigger_comment,
            requirement_id=req_id,
            requirement_title=requirement["title"] if requirement else "",
            requirement_description=requirement["description"] if requirement else "",
            scopes=scopes,
            open_findings=[_view(r) for r in open_rows],
            dismissed_findings=[_view(r) for r in dismissed_rows],
            comments=comments, memories=memories, integrations=integrations, budget_usd=allowance,
            previous_summary=last["summary"] if last else None, notes=notes,
        )
        tools = ReviewTools(
            memory=self.memory, memory_policy=self.cfg.memory.agent_writes, sandbox=self.sandbox,
            workspaces=self.workspaces, scopes=scopes,
            integrations={n: self.cfg.integrations[n] for n in integrations}, log_dir=log_dir,
            requirement=req_id, compose_project=f"review-{slug(key).lower()}-{round_no}",
            allow_exec=self.cfg.sandbox.exec_allowed,
        )
        review = self.store.get_review(key)
        request = AgentRequest(
            prompt=build_round_prompt(ctx, max_files=self.cfg.review.max_files_in_prompt),
            system_prompt=SYSTEM_PROMPT, cwd=self.workspaces.review_dir(key), tools=tools,
            max_budget_usd=allowance,
            resume=review["session_id"] if (self.cfg.review.resume_sessions and review["session_id"]) else None,
            transcript_path=log_dir / "transcript.jsonl",
        )
        (log_dir / "prompt.md").write_text(request.prompt)

        try:
            result = await self.runner.run(request)
        except Exception as exc:
            self.store.finish_round(round_row["id"], status="failed", error=f"{type(exc).__name__}: {exc}")
            raise

        self.ledger.record(review_key=key, round_no=round_no, auth_mode=self.cfg.auth.mode,
                           cost_usd=result.cost_usd, usage=result.usage, model_usage=result.model_usage,
                           session_id=result.session_id)
        if result.session_id:
            self.store.set_review(key, session_id=result.session_id)

        if not result.ok or result.structured is None:
            error = f"{result.subtype}: {'; '.join(result.errors) or result.text[:500]}"
            self.store.finish_round(round_row["id"], status="failed", error=error, cost_usd=result.cost_usd,
                                    session_id=result.session_id)
            return Outcome(event_id, "failed", f"round {round_no} did not finish: {error}", review_key=key,
                           round=round_no, cost_usd=result.cost_usd)

        summary = self._reconcile(key, round_no, scopes, result.structured, tools)
        output = dict(result.structured)
        output["_last_comment_id"] = max_comment
        output["_sandbox_runs"] = [r.as_dict() for r in tools.runs]
        output["_reconcile"] = summary
        report_md = render_markdown(
            key=key, round_no=round_no, output=result.structured, findings=self.store.findings(key),
            scopes=scopes, runs=tools.runs, reconcile=summary, cost_usd=result.cost_usd,
            budget=self.ledger.status(), requirement=requirement,
        )
        report_paths = self.publisher.publish(key=key, round_no=round_no, markdown=report_md, output=output,
                                              scopes=scopes)
        self.store.finish_round(
            round_row["id"], status="completed", verdict=result.structured["verdict"],
            summary=result.structured["summary"], output=output, cost_usd=result.cost_usd,
            session_id=result.session_id, report_path=report_paths.get("file"),
        )
        return Outcome(
            event_id, "done",
            f"round {round_no}: {result.structured['verdict']} - {summary['new']} new, "
            f"{summary['still_open']} still open, {summary['resolved']} resolved",
            review_key=key, round=round_no, verdict=result.structured["verdict"], cost_usd=result.cost_usd,
            report=report_paths.get("file"),
            details={"summary": result.structured["summary"], "reconcile": summary, "published": report_paths},
        )

    def _reconcile(self, key: str, round_no: int, scopes: dict[str, ProjectScope], out: dict[str, Any],
                   tools: ReviewTools) -> dict[str, Any]:
        summary: dict[str, Any] = {"new": 0, "updated": 0, "suppressed": [], "still_open": 0, "resolved": 0,
                                   "memories": list(tools.proposed_memories)}
        open_ids = {r["id"] for r in self.store.findings(key, ("open", "acknowledged"))}

        for item in out.get("previous_findings", []):
            fid = item.get("id")
            if fid not in open_ids:
                continue
            note = str(item.get("note", ""))
            if item.get("status") in ("resolved", "obsolete"):
                self.store.update_finding(fid, status="resolved", last_round=round_no,
                                          resolution_note=f"round {round_no}: {item['status']}: {note}")
                summary["resolved"] += 1
            else:
                self.store.update_finding(fid, last_round=round_no)

        for f in out.get("findings", []):
            project = f.get("project")
            if project not in scopes:
                continue
            fields = {
                "project": project, "pr": scopes[project].pr, "file": f.get("file", ""), "line": f.get("line"),
                "severity": f["severity"], "category": f["category"], "title": f["title"].strip(),
                "detail": f.get("detail", ""), "suggestion": f.get("suggestion", ""),
            }
            fields["fingerprint"] = fingerprint(project, fields["file"], fields["category"], fields["title"])
            existing = f.get("existing_id")
            if existing:
                row = self.store.get_finding(existing)
                if row is not None and row["review_key"] == key and row["status"] in ("open", "acknowledged",
                                                                                      "resolved"):
                    self.store.update_finding(existing, last_round=round_no, status=(
                        "open" if row["status"] == "resolved" else row["status"]),
                        **{k: v for k, v in fields.items() if k not in ("project", "pr", "fingerprint")})
                    summary["updated"] += 1
                    continue
            matches = self.store.findings_by_fingerprint(key, fields["fingerprint"])
            dismissed = [m for m in matches if m["status"] in DISMISSED_STATUSES]
            if dismissed:
                summary["suppressed"].append({"title": fields["title"], "dismissed_as": dismissed[0]["id"]})
                continue
            live = [m for m in matches if m["status"] in ("open", "acknowledged")]
            if live:
                self.store.update_finding(live[0]["id"], last_round=round_no,
                                          **{k: v for k, v in fields.items() if k not in ("project", "pr",
                                                                                          "fingerprint")})
                summary["updated"] += 1
                continue
            self.store.insert_finding(key, round_no, fields)
            summary["new"] += 1

        if self.cfg.memory.agent_writes != "off":
            status = "active" if self.cfg.memory.agent_writes == "auto" else "pending"
            for m in out.get("memory_suggestions", []):
                project = m.get("project")
                if project is not None and project not in scopes:
                    continue
                try:
                    mid = self.memory.add(m.get("content", ""), kind=m.get("kind", "note"), project=project,
                                          requirement=key[4:] if (m.get("kind") == "contract" and
                                                                  key.startswith("req:")) else None,
                                          source="agent", status=status, confidence=0.5)
                except ValueError:
                    continue
                if mid not in summary["memories"]:
                    summary["memories"].append(mid)

        summary["still_open"] = len(self.store.findings(key, ("open", "acknowledged")))
        return summary


def fingerprint(project: str, file: str, category: str, title: str) -> str:
    words = " ".join(re.findall(r"[a-z0-9]+", title.lower()))
    raw = f"{project}|{file}|{category}|{words}"
    return hashlib.sha1(raw.encode()).hexdigest()[:16]


def _view(row: Any) -> FindingView:
    return FindingView(
        id=row["id"], project=row["project"], file=row["file"], line=row["line"], severity=row["severity"],
        category=row["category"], title=row["title"], detail=row["detail"], status=row["status"],
        resolution_note=row["resolution_note"], first_round=row["first_round"],
    )

