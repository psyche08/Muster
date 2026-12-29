"""Monthly credit ledger.

Max, Ultra and Team plans include monthly API credits that are spent when the
Agent SDK runs with an API key from the linked Claude Console organization.
The ledger keeps this agent inside a monthly allowance: it sums the SDK's
cost estimate (ResultMessage.total_cost_usd) per billing cycle, refuses to
start a round that the remaining allowance cannot cover, and caps every round
with max_budget_usd.

The SDK's figure is a client-side estimate, not the invoice; set
monthly_usd a little below the plan's credit, or use reserve_usd. In
subscription mode the ledger still throttles, but the plan's usage limits,
not dollars, are what is actually consumed.

All reviewers use local metering. The ledger makes no provider quota requests.
"""

from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime, timezone

from . import meter
from .config import BudgetConfig, Config
from .store import Store, iso


@dataclass(frozen=True)
class BudgetStatus:
    cycle_start: datetime
    cycle_end: datetime
    limit_usd: float
    spent_usd: float
    reserve_usd: float
    source: str = "ledger"

    @property
    def remaining_usd(self) -> float:
        return max(0.0, self.limit_usd - self.reserve_usd - self.spent_usd)

    def as_dict(self) -> dict[str, object]:
        return {
            "cycle_start": iso(self.cycle_start),
            "cycle_end": iso(self.cycle_end),
            "limit_usd": round(self.limit_usd, 4),
            "spent_usd": round(self.spent_usd, 4),
            "reserve_usd": round(self.reserve_usd, 4),
            "remaining_usd": round(self.remaining_usd, 4),
            "source": self.source,
        }


def cycle_bounds(now: datetime, anchor_day: int) -> tuple[datetime, datetime]:
    """The billing cycle containing `now`: [anchor day 00:00 UTC, next anchor day)."""
    now = now.astimezone(timezone.utc)
    if now.day >= anchor_day:
        start = datetime(now.year, now.month, anchor_day, tzinfo=timezone.utc)
    else:
        year, month = (now.year, now.month - 1) if now.month > 1 else (now.year - 1, 12)
        start = datetime(year, month, anchor_day, tzinfo=timezone.utc)
    year, month = (start.year, start.month + 1) if start.month < 12 else (start.year + 1, 1)
    return start, datetime(year, month, anchor_day, tzinfo=timezone.utc)


class CreditLedger:
    def __init__(self, store: Store, cfg: BudgetConfig) -> None:
        self.store = store
        self.cfg = cfg

    def status(self) -> BudgetStatus:
        start, end = cycle_bounds(self.store.clock(), self.cfg.cycle_anchor_day)
        spent = self.store.spent_between(iso(start), iso(end))
        return BudgetStatus(start, end, self.cfg.monthly_usd, spent, self.cfg.reserve_usd)

    def round_allowance(self) -> float | None:
        """The max_budget_usd for the next round, or None when it must wait.

        max_budget_usd can be overshot by the final turn, so a round is
        started only when the remaining allowance covers min_round_usd.
        """
        remaining = self.status().remaining_usd
        if remaining < self.cfg.min_round_usd:
            return None
        if not self.cfg.per_round_usd:  # no cap per round: what is left of the month
            return round(remaining, 4)
        return round(min(self.cfg.per_round_usd, remaining), 4)

    def next_cycle_start(self) -> datetime:
        return self.status().cycle_end

    def record(self, *, review_key: str | None, round_no: int | None, auth_mode: str, cost_usd: float | None,
               usage=None, model_usage=None, session_id: str | None = None, uses=None) -> None:
        self.store.record_spend(
            review_key=review_key, round_no=round_no, auth_mode=auth_mode, cost_usd=cost_usd or 0.0,
            usage=usage, model_usage=model_usage, session_id=session_id, uses=uses,
        )
        meter.note(uses)


def ledger(store: Store, cfg: Config) -> CreditLedger:
    return CreditLedger(store, cfg.budget)
