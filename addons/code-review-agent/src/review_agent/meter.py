"""What each task used, per model, in money or in the operator's own unit.

A task (a review round, a thread check, a fix) runs one or more agents. Each
agent turn reports its tokens; a [meters."<model glob>"] rule in the config
prices them (USD per million tokens) and may show the amount in another unit,
such as a gateway's quota, with per_usd. Without a rule, Claude's own cost
(from the Agent SDK) is used and Codex is priced with the [codex] prices.

Only amounts with budget = true count against budget.monthly_usd.
"""

from __future__ import annotations

import contextvars
import fnmatch
from dataclasses import asdict, dataclass
from typing import Any

from .config import Config, MeterConfig

SHOW = ("cost", "units", "both")


@dataclass
class Use:
    engine: str          # the agent: claude, or a Codex reviewer's name
    model: str
    input_tokens: int = 0         # without cached input
    cached_input_tokens: int = 0
    cache_write_tokens: int = 0
    output_tokens: int = 0
    usd: float = 0.0
    unit: str = ""                # the rule's own unit, when it has one
    units: float = 0.0
    show: str = "cost"
    budget: bool = True

    def as_dict(self) -> dict[str, Any]:
        return asdict(self)


def rule(cfg: Config, model: str) -> MeterConfig | None:
    for pattern, meter in cfg.meters.items():
        if fnmatch.fnmatchcase(model, pattern):
            return meter
    return None


def priced(cfg: Config, *, engine: str, model: str, input_tokens: int, cached_input_tokens: int,
           cache_write_tokens: int, output_tokens: int, usd: float | None) -> Use:
    """One agent turn's use. usd is what the agent reported itself (Claude);
    a matching rule prices the tokens instead."""
    use = Use(engine=engine, model=model, input_tokens=input_tokens, cached_input_tokens=cached_input_tokens,
              cache_write_tokens=cache_write_tokens, output_tokens=output_tokens, usd=usd or 0.0)
    meter = rule(cfg, model)
    if meter is None:
        return use
    if meter.input_usd_per_mtok or meter.cached_input_usd_per_mtok or meter.output_usd_per_mtok or usd is None:
        use.usd = (input_tokens * meter.input_usd_per_mtok
                   + cached_input_tokens * meter.cached_input_usd_per_mtok
                   + cache_write_tokens * (meter.cache_write_usd_per_mtok or meter.input_usd_per_mtok)
                   + output_tokens * meter.output_usd_per_mtok) / 1_000_000
    use.unit, use.units = meter.unit, use.usd * meter.per_usd if meter.unit else 0.0
    use.show, use.budget = (meter.show if meter.unit else "cost"), meter.budget
    return use


def budgeted(uses: list[Use]) -> float:
    return sum(u.usd for u in uses if u.budget)


# The uses of the event being handled, gathered as its agents finish.
current: contextvars.ContextVar[list[dict[str, Any]] | None] = contextvars.ContextVar("meter_current",
                                                                                     default=None)


def note(uses: list[dict[str, Any]] | None) -> None:
    bucket = current.get()
    if bucket is not None and uses:
        bucket.extend(uses)


def total(uses: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The uses added up per agent and model, in the order first seen."""
    out: dict[tuple[str, str], dict[str, Any]] = {}
    for u in uses:
        key = (u.get("engine", ""), u.get("model", ""))
        row = out.setdefault(key, {**u, "input_tokens": 0, "cached_input_tokens": 0, "cache_write_tokens": 0,
                                   "output_tokens": 0, "usd": 0.0, "units": 0.0})
        for k in ("input_tokens", "cached_input_tokens", "cache_write_tokens", "output_tokens", "usd", "units"):
            row[k] += u.get(k) or 0
    return list(out.values())


def amount(u: dict[str, Any]) -> str:
    cost = f"${u.get('usd', 0):.2f}"
    if not u.get("unit") or u.get("show") == "cost":
        return cost
    units = f"{u.get('units', 0):,.0f} {u['unit']}"
    return units if u.get("show") == "units" else f"{cost} ≈ {units}"


def line(uses: list[dict[str, Any]]) -> str:
    """One line for a result: each agent's use, then the money counted."""
    rows = total(uses)
    if not rows:
        return ""
    parts = [f"{r['engine']} {amount(r)}" for r in rows]
    counted = sum(r["usd"] for r in rows if r.get("budget", True))
    return "Use: " + " · ".join(parts) + (f" (budget ${counted:.2f})" if len(rows) > 1 else "")
