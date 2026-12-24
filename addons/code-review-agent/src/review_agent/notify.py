"""Short chat messages, and pushing them to an IM.

The agent is often driven from a chat: a bot turns a message into
`review-agent emit ...` and posts what comes back. `--format im` makes every
command print a few lines that read well there instead of JSON.

A round can take many minutes, and an event can also wait in the queue (for
a worker, for another round of the same review, or for next month's
credits). Nobody is waiting on stdout for those, so with [notify] command
set, the agent runs your own send command after it handles an event and
writes the message to its stdin. The event's `reply_to` (any string your
bot understands, such as a chat id) is passed along, so the answer goes back
to the conversation that asked.
"""

from __future__ import annotations

import json
import os
import subprocess
from typing import Any, Iterable

from . import meter
from .auth import secret_env_names
from .budget import BudgetStatus
from .config import AuthConfig, NotifyConfig
from .orchestrator import Outcome
from .store import Store, local

SEVERITY_ORDER = {"blocker": 0, "major": 1, "minor": 2, "nit": 3}
VERDICT_MARK = {"approve": "✅ Approve", "comment": "💬 Comment", "request_changes": "❌ Request changes"}
OPEN_STATUSES = ("open", "acknowledged")
SUMMARY_CHARS = 400


def outcome_kind(outcome: Outcome) -> str:
    """round, done, skipped, deferred or failed: what notify.on filters on."""
    if outcome.status == "done":
        return "round" if outcome.round is not None else "done"
    return outcome.status


def clip(text: str, limit: int) -> str:
    text = text.strip()
    return text if len(text) <= limit else text[: max(0, limit - 1)].rstrip() + "…"


def finding_line(f: Any, *, round_no: int | None = None) -> str:
    loc = f"{f['project']}/{f['file']}" if f["file"] else f["project"]
    if f["line"]:
        loc += f":{f['line']}"
    new = " (new)" if round_no is not None and f["first_round"] == round_no else ""
    return f"• {f['severity']} {f['id']} {clip(f['title'], 120)} ({loc}){new}"


def sorted_findings(rows: Iterable[Any]) -> list[Any]:
    return sorted(rows, key=lambda f: (SEVERITY_ORDER.get(f["severity"], 9), f["project"], f["file"] or "",
                                       f["line"] or 0))


def mcode_line(posted: dict[str, Any]) -> str:
    parts = [f"{len(posted.get('posted', []))} line comment(s) posted"]
    if posted.get("skipped"):
        parts.append(f"{len(posted['skipped'])} skipped ({clip(posted['skipped'][0].get('reason', ''), 40)})")
    if posted.get("docs_comment"):
        parts.append("docs comment posted")
    if posted.get("resolved"):
        parts.append(f"{len(posted['resolved'])} resolved")
    if posted.get("approved"):
        parts.append(f"approval: {posted['approved']}")
    line = "MCode: " + " · ".join(parts)
    if posted.get("errors"):
        line += "\n⚠️ " + clip("; ".join(posted["errors"]), 300)
    return line


def render_outcome(outcome: Outcome, store: Store, *, max_findings: int = 5, max_chars: int = 1800) -> str:
    where = f" {outcome.review_key}" if outcome.review_key else ""
    lines: list[str] = []
    if outcome.status == "done" and outcome.round is not None and outcome.verdict:
        lines.append(f"{VERDICT_MARK.get(outcome.verdict, outcome.verdict)} ·{where} round {outcome.round}")
        rec = outcome.details.get("reconcile") or {}
        lines.append(f"{rec.get('new', 0)} new · {rec.get('still_open', 0)} open · {rec.get('resolved', 0)} resolved"
                     f" · ${outcome.cost_usd:.2f}")
        summary = str(outcome.details.get("summary") or "")
        if summary:
            lines.append(clip(summary, SUMMARY_CHARS))
        rows = sorted_findings(store.findings(outcome.review_key, OPEN_STATUSES)) if outcome.review_key else []
        for f in rows[:max_findings]:
            lines.append(finding_line(f, round_no=outcome.round))
        if len(rows) > max_findings:
            lines.append(f"… {len(rows) - max_findings} more: review-agent findings {outcome.review_key}")
        posted = (outcome.details.get("published") or {}).get("mcode")
        if posted is not None:
            lines.append(mcode_line(posted))
        if outcome.report:
            lines.append(f"Report: {outcome.report}")
    elif outcome.status == "failed":
        lines.append(f"⚠️ Failed ·{where} event {outcome.event_id}")
        lines.append(clip(outcome.message, 600))
        lines.append(f"Retry: review-agent retry {outcome.event_id}")
    elif outcome.status == "deferred":
        lines.append(f"⏸ Deferred ·{where} event {outcome.event_id}")
        lines.append(outcome.message)
    elif outcome.status == "skipped":
        lines.append(f"⏭ Skipped ·{where} event {outcome.event_id}")
        lines.append(outcome.message)
    else:
        lines.append(f"✔ {outcome.message}")
    uses = meter.total(outcome.details.get("usage") or [])
    # One agent paid in USD adds nothing to the round's "$x"; show the line
    # when there are several agents or a rule shows its own unit.
    used = meter.line(uses) if len(uses) > 1 or any(u.get("unit") and u.get("show") != "cost" for u in uses) \
        else ""
    if used:
        # Before the report path, which stays last when there is one.
        at = len(lines) - 1 if lines and lines[-1].startswith("Report: ") else len(lines)
        lines.insert(at, used)
    return clip("\n".join(lines), max_chars)


def render_queued(event_id: int, status: str, subject: str | None, *, will_notify: bool) -> str:
    about = f" ({subject})" if subject else ""
    if status == "duplicate":
        return f"Already received as event {event_id}{about}."
    tail = " The result will be sent here when it is done." if will_notify else ""
    return f"📥 Queued as event {event_id}{about}.{tail}"


def render_findings(store: Store, key: str, rows: list[Any], *, max_chars: int = 1800) -> str:
    if not rows:
        return f"{key}: no findings to show."
    head = f"{key} · {len(rows)} finding(s)"
    lines = [head]
    for f in sorted_findings(rows):
        status = "" if f["status"] in OPEN_STATUSES else f" [{f['status']}]"
        lines.append(finding_line(f) + status)
    return clip("\n".join(lines), max_chars)


def render_budget(status: BudgetStatus, auth_mode: str) -> str:
    return (f"💳 {status.cycle_start:%Y-%m-%d} → {status.cycle_end:%Y-%m-%d}: ${status.spent_usd:.2f} of "
            f"${status.limit_usd:.2f} used, ${status.remaining_usd:.2f} left ({auth_mode})"
            + (f"; calibrated to the gateway's balance ${status.balance_usd:.2f} at {local(status.balance_at)}"
               if status.source == "gateway" and status.balance_usd is not None else ""))


def render_review(review: Any, rounds: list[Any], open_count: int) -> str:
    lines = [f"{review['key']} · {review['status']} · {open_count} open finding(s)"]
    for r in rounds[-5:]:
        verdict = VERDICT_MARK.get(r["verdict"], r["verdict"]) if r["verdict"] else r["status"]
        cost = f" · ${r['cost_usd']:.2f}" if r["cost_usd"] else ""
        lines.append(f"• round {r['number']}: {verdict}{cost}")
    return "\n".join(lines)


def render_reviews(rows: list[Any]) -> str:
    if not rows:
        return "No reviews yet."
    return "\n".join(f"• {r['key']} · {r['status']} · {local(r['updated_at'])}" for r in rows[:20])


class Notifier:
    """Runs notify.command with the message on stdin after an event is handled."""

    def __init__(self, cfg: NotifyConfig, store: Store, *, auth: AuthConfig | None = None) -> None:
        self.cfg = cfg
        self.store = store
        # The send command is yours, but it has no use for Claude credentials.
        self._hidden = secret_env_names(auth or AuthConfig())

    @property
    def enabled(self) -> bool:
        return bool(self.cfg.command)

    def wants(self, outcome: Outcome, *, foreground: bool = False) -> bool:
        if not self.enabled or (foreground and not self.cfg.foreground):
            return False
        if outcome_kind(outcome) not in self.cfg.on:
            return False
        # Waiting for another worker's round is routine; it is retried in minutes.
        return not (outcome.status == "deferred" and outcome.details.get("reason") == "busy")

    def will_notify_rounds(self) -> bool:
        return self.enabled and "round" in self.cfg.on

    def notify(self, outcome: Outcome, *, foreground: bool = False) -> dict[str, Any] | None:
        if not self.wants(outcome, foreground=foreground):
            return None
        row = self.store.get_event(outcome.event_id)
        payload = json.loads(row["payload"]) if row is not None else {}
        reply_to = str(payload.get("reply_to") or self.cfg.default_reply_to)
        text = render_outcome(outcome, self.store, max_findings=self.cfg.max_findings, max_chars=self.cfg.max_chars)
        if self.cfg.format == "json":
            body = json.dumps({**outcome.as_dict(), "kind": outcome_kind(outcome), "reply_to": reply_to,
                               "text": text}, default=str, ensure_ascii=False)
        else:
            body = text
        argv = [arg.replace("{reply_to}", reply_to) for arg in self.cfg.command]
        env = {k: v for k, v in os.environ.items() if k not in self._hidden}
        env.update({
            "REVIEW_AGENT_REPLY_TO": reply_to,
            "REVIEW_AGENT_KIND": outcome_kind(outcome),
            "REVIEW_AGENT_STATUS": outcome.status,
            "REVIEW_AGENT_EVENT_ID": str(outcome.event_id),
            "REVIEW_AGENT_REVIEW": outcome.review_key or "",
            "REVIEW_AGENT_ROUND": "" if outcome.round is None else str(outcome.round),
            "REVIEW_AGENT_VERDICT": outcome.verdict or "",
            "REVIEW_AGENT_REPORT": outcome.report or "",
        })
        try:
            proc = subprocess.run(argv, input=body, capture_output=True, text=True, env=env,
                                  timeout=self.cfg.timeout_s)
        except (OSError, subprocess.TimeoutExpired) as exc:
            return {"ok": False, "error": f"{type(exc).__name__}: {exc}"}
        if proc.returncode != 0:
            return {"ok": False, "error": f"exit {proc.returncode}: {proc.stderr.strip()[-300:]}"}
        return {"ok": True}
