"""How good the reviews are: what became of the findings.

Rates count only findings on merged PRs. On an open PR the fixed ones are
already settled while the others still wait, so its rate would look better
than it is. Two rates are given:

* fix_rate: fixed, of those fixed, wrong, left or unaddressed at the merge;
* false_positive_rate: shown to be no problem, of the same.

A finding left open at the merge is not proof that it was wrong, and nobody
says so of most wrong ones: false_positive_rate is a lower bound.
"""

from __future__ import annotations

import json
from collections import Counter
from datetime import timedelta
from typing import Any

from .config import SEVERITIES
from .store import OUTCOMES, Store, iso
from .verify import parse_note

# Outcomes that say how good the finding was.
JUDGED = ("fixed", "false_positive", "wont_fix", "unaddressed")
# On a merged PR whose review is not closed yet (Housekeeping does that daily).
PENDING = "pending"
# Fewer than this say little; the text output marks them.
FEW = 10


def _row(outcomes: Counter[str]) -> dict[str, Any]:
    judged = sum(outcomes[o] for o in JUDGED)
    return {
        "findings": sum(outcomes.values()), **{o: outcomes[o] for o in (*OUTCOMES, PENDING) if outcomes[o]},
        "judged": judged,
        "fix_rate": round(outcomes["fixed"] / judged, 3) if judged else None,
        "false_positive_rate": round(outcomes["false_positive"] / judged, 3) if judged else None,
    }


def finders(provenance: str) -> list[str]:
    """Who found a finding: "claude+gemini; confirmed by glm" -> claude, gemini."""
    return [n for n in provenance.split(";")[0].strip().split("+") if n] or ["unknown"]


def _groups(f: Any) -> list[tuple[str, str]]:
    note = parse_note(f["verification"])
    if note is None:
        check = "not run"
    elif note.get("verdict") == "confirmed":
        check = "reproduced" if note.get("reproduction") else "confirmed by reading"
    else:
        check = str(note.get("verdict"))
    quoted = parse_note(f["evidence"])
    evidence = "not recorded" if quoted is None else ("quoted" if quoted.get("citations") else "quote not found")
    first = f["first_round"]
    return [("severity", f["severity"]), ("category", f["category"]),
            ("first_seen", "round 3+" if first > 2 else f"round {first}"), ("check", check), ("evidence", evidence),
            *(("found_by", name) for name in finders(f["provenance"]))]


def collect(store: Store, *, project: str | None = None, days: int | None = None) -> dict[str, Any]:
    where, args = ["1=1"], []
    if project:
        where.append("p.project=?")
        args.append(project)
    if days:
        where.append("r.started_at>=?")
        args.append(iso(store.clock() - timedelta(days=days)))
    joined = ("rounds r JOIN prs p ON r.review_key='pr:' || p.project || '#' || p.number "
              f"WHERE {' AND '.join(where)}")
    findings = store.db.execute(
        "SELECT f.*, p.state AS pr_state FROM findings f JOIN rounds r ON r.review_key=f.review_key "
        "AND r.number=f.first_round JOIN prs p ON r.review_key='pr:' || p.project || '#' || p.number "
        f"WHERE {' AND '.join(where)}", args).fetchall()
    merged = [f for f in findings if f["pr_state"] == "merged"]
    overall = Counter(f["outcome"] or PENDING for f in merged)
    groups: dict[str, dict[str, Counter[str]]] = {}
    for f in merged:
        for kind, name in _groups(f):
            groups.setdefault(kind, {}).setdefault(name, Counter())[f["outcome"] or PENDING] += 1

    def order(kind: str, name: str, outcomes: Counter[str]) -> tuple[int, str]:
        if kind == "severity":
            return SEVERITIES.index(name), name
        return (0 if kind == "first_seen" else -sum(outcomes.values())), name

    dropped: Counter[str] = Counter()
    cost, lowered, unquoted, completed = 0.0, 0, 0, 0
    for r in store.db.execute(f"SELECT r.* FROM {joined}", args).fetchall():
        cost += r["cost_usd"]
        if r["status"] != "completed":
            continue
        completed += 1
        panel = json.loads(r["output"] or "{}").get("_panel") or {}
        dropped.update("reproduction" if d.get("refuted_by") == "verification" else "reviewers"
                       for d in panel.get("dropped", []))
        lowered += panel.get("lowered", 0)
        unquoted += panel.get("unquoted_refutations", 0)
    states = Counter(r["state"] for r in store.db.execute(
        f"SELECT DISTINCT p.project, p.number, p.state FROM {joined}", args))
    fixed = overall["fixed"]
    return {
        "project": project, "days": days, "prs": dict(states), "rounds": completed, "cost_usd": round(cost, 2),
        "cost_per_fixed_usd": round(_merged_cost(store, joined, args) / fixed, 2) if fixed else None,
        "merged": _row(overall),
        "groups": {kind: {name: _row(o) for name, o in sorted(rows.items(), key=lambda kv: order(kind, *kv))}
                   for kind, rows in groups.items()},
        "not_on_merged_prs": len(findings) - len(merged),
        "before_publishing": {"dropped_by_reviewers": dropped["reviewers"],
                              "dropped_by_reproduction": dropped["reproduction"], "lowered_without_quote": lowered,
                              "refutations_without_quote": unquoted},
    }


def _merged_cost(store: Store, joined: str, args: list[Any]) -> float:
    return store.db.execute(f"SELECT COALESCE(SUM(r.cost_usd), 0) FROM {joined} AND p.state='merged'",
                            args).fetchone()[0]


def render(s: dict[str, Any]) -> str:
    def line(name: str, r: dict[str, Any]) -> str:
        rate = "no rate" if r["fix_rate"] is None else f"{r['fix_rate']:.0%} fixed of {r['judged']}"
        parts = [f"{r[o]} {o.replace('_', ' ')}" for o in (*OUTCOMES, PENDING) if o != "fixed" and r.get(o)]
        few = " (few)" if 0 < r["judged"] < FEW else ""
        return f"• {name}: {rate}{few}" + (f" · {', '.join(parts)}" if parts else "")

    m, b = s["merged"], s["before_publishing"]
    lines = [f"📊 {s['prs'].get('merged', 0)} merged PRs, {m['findings']} findings"
             + (f" in {s['project']}" if s["project"] else "") + (f", last {s['days']} days" if s["days"] else ""),
             line("All", m)]
    for kind, title in (("severity", "Severity"), ("found_by", "Found by"), ("first_seen", "First seen"),
                        ("check", "Check")):
        rows = s["groups"].get(kind) or {}
        if rows:
            lines += ["", title, *(line(name, r) for name, r in rows.items())]
    lines += ["", f"Before publishing: {b['dropped_by_reviewers']} dropped by reviewers, "
                  f"{b['dropped_by_reproduction']} by reproduction, {b['lowered_without_quote']} lowered without a quote"]
    if s["cost_per_fixed_usd"] is not None:
        lines.append(f"${s['cost_per_fixed_usd']:.2f} per fixed finding")
    return "\n".join(lines)
