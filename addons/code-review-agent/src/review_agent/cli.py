"""Command line entry point.

External systems (a CI job, a git hook, a webhook relay) call
`review-agent emit <event> --payload ...`. By default the event is queued and
handled at once in the same process; with --no-wait it is only queued and a
long-running `review-agent worker` handles it.

Exit codes: 0 done or skipped, 1 failed, 2 usage or configuration error,
3 deferred (budget exhausted or another worker holds the review).
"""

from __future__ import annotations

import argparse
import asyncio
import json
import sys
import time
from pathlib import Path
from typing import Any, Callable

from .budget import CreditLedger
from .config import Config, ConfigError, load_config
from .memory import KINDS, MemoryStore
from .orchestrator import EVENT_TYPES, EventError, Orchestrator
from .runner import AgentRunner
from .store import Store

EXIT = {"done": 0, "skipped": 0, "failed": 1, "deferred": 3}
RunnerFactory = Callable[[Config], AgentRunner]


def _default_runner(cfg: Config) -> AgentRunner:
    from .runner import make_runner

    return make_runner(cfg)


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(prog="review-agent", description=__doc__.split("\n\n")[0])
    ap.add_argument("--config", "-c", help="config file (default $REVIEW_AGENT_CONFIG or ./review-agent.toml)")
    sub = ap.add_subparsers(dest="command", required=True)

    emit = sub.add_parser("emit", help="queue an event and (by default) handle it now")
    emit.add_argument("type", choices=EVENT_TYPES)
    emit.add_argument("--payload", "-p", default="-",
                      help="JSON object, @file, or - for stdin (default)")
    emit.add_argument("--delivery-id", help="idempotency key; a repeated id is not queued twice")
    emit.add_argument("--no-wait", action="store_true", help="only queue the event")

    worker = sub.add_parser("worker", help="handle queued events")
    worker.add_argument("--once", action="store_true", help="drain the queue and exit")
    worker.add_argument("--poll", type=float, default=10.0, help="seconds between polls")

    sub.add_parser("budget", help="show this billing cycle's credit use")

    status = sub.add_parser("status", help="list reviews, or show one review's rounds")
    status.add_argument("key", nargs="?")

    findings = sub.add_parser("findings", help="list a review's findings")
    findings.add_argument("key")
    findings.add_argument("--all", action="store_true", help="include resolved and dismissed findings")

    events = sub.add_parser("events", help="list recent events")
    events.add_argument("--status")
    events.add_argument("--limit", type=int, default=30)

    retry = sub.add_parser("retry", help="queue a failed or deferred event again")
    retry.add_argument("event_id", type=int)

    mem = sub.add_parser("memory", help="manage review memory")
    msub = mem.add_subparsers(dest="action", required=True)
    m_list = msub.add_parser("list")
    m_list.add_argument("--status", default="active", choices=["active", "pending", "archived", "all"])
    m_list.add_argument("--project")
    m_search = msub.add_parser("search")
    m_search.add_argument("query")
    m_search.add_argument("--project", action="append")
    m_add = msub.add_parser("add")
    m_add.add_argument("content")
    m_add.add_argument("--kind", choices=KINDS, default="convention")
    m_add.add_argument("--project")
    m_add.add_argument("--requirement")
    m_add.add_argument("--tag", action="append", default=[])
    for name in ("approve", "archive"):
        m = msub.add_parser(name)
        m.add_argument("id", type=int)

    check = sub.add_parser("sandbox-check", help="run a project's sandbox steps at a commit, without the model")
    check.add_argument("project")
    check.add_argument("--ref", required=True, help="commit or branch to check out")
    check.add_argument("--steps", help="comma-separated steps (default: all)")
    return ap


def main(argv: list[str] | None = None, *, runner_factory: RunnerFactory = _default_runner) -> int:
    args = build_parser().parse_args(argv)
    try:
        cfg = load_config(args.config)
    except ConfigError as exc:
        print(f"review-agent: {exc}", file=sys.stderr)
        return 2
    store = Store(cfg.state_dir / "review-agent.db")
    try:
        return _dispatch(args, cfg, store, runner_factory)
    except (EventError, ValueError) as exc:
        print(f"review-agent: {exc}", file=sys.stderr)
        return 2
    finally:
        store.close()


def _dispatch(args: argparse.Namespace, cfg: Config, store: Store, runner_factory: RunnerFactory) -> int:
    cmd = args.command
    if cmd == "emit":
        payload = _read_payload(args.payload)
        orch = Orchestrator(cfg, store, _LazyRunner(cfg, runner_factory))
        event_id, created = orch.emit(args.type, payload, delivery_id=args.delivery_id)
        if args.no_wait or not created:
            _print({"event_id": event_id, "status": "queued" if created else "duplicate"})
            return 0
        outcome = asyncio.run(orch.process(event_id))
        if outcome is None:
            row = store.get_event(event_id)
            _print({"event_id": event_id, "status": row["status"] if row else "unknown"})
            return 0
        _print(outcome.as_dict())
        return EXIT.get(outcome.status, 1)

    if cmd == "worker":
        orch = Orchestrator(cfg, store, _LazyRunner(cfg, runner_factory))
        while True:
            for outcome in asyncio.run(orch.drain()):
                _print(outcome.as_dict())
            if args.once:
                return 0
            time.sleep(args.poll)

    if cmd == "budget":
        _print(CreditLedger(store, cfg.budget).status().as_dict() | {"auth_mode": cfg.auth.mode})
        return 0

    if cmd == "status":
        if args.key:
            review = store.get_review(args.key)
            if review is None:
                raise ValueError(f"no review {args.key}")
            rounds = [{k: r[k] for k in ("number", "status", "trigger", "verdict", "cost_usd", "report_path",
                                         "error", "started_at")} for r in store.rounds(args.key)]
            _print({"key": review["key"], "status": review["status"], "session_id": review["session_id"],
                    "rounds": rounds})
        else:
            _print([{k: r[k] for k in ("key", "kind", "status", "updated_at")} for r in store.list_reviews()])
        return 0

    if cmd == "findings":
        statuses = None if args.all else ("open", "acknowledged")
        rows = store.findings(args.key, statuses)
        _print([{k: r[k] for k in ("id", "status", "severity", "category", "project", "file", "line", "title",
                                   "first_round", "last_round", "resolution_note")} for r in rows])
        return 0

    if cmd == "events":
        rows = store.list_events(args.status, args.limit)
        _print([{k: r[k] for k in ("id", "type", "subject", "status", "attempts", "not_before", "error",
                                   "created_at")} for r in rows])
        return 0

    if cmd == "retry":
        row = store.get_event(args.event_id)
        if row is None or row["status"] not in ("failed", "deferred"):
            raise ValueError("only failed or deferred events can be retried")
        store.finish_event(args.event_id, "queued")
        _print({"event_id": args.event_id, "status": "queued"})
        return 0

    if cmd == "memory":
        return _memory(args, MemoryStore(store))

    if cmd == "sandbox-check":
        return _sandbox_check(args, cfg)
    raise ValueError(f"unknown command {cmd}")


def _memory(args: argparse.Namespace, memory: MemoryStore) -> int:
    if args.action == "list":
        status = None if args.status == "all" else args.status
        _print([m.__dict__ for m in memory.list(status=status, project=args.project)])
    elif args.action == "search":
        _print([m.__dict__ for m in memory.search(args.query, projects=args.project, include_pending=True)])
    elif args.action == "add":
        mid = memory.add(args.content, kind=args.kind, project=args.project, requirement=args.requirement,
                         tags=args.tag, source="human")
        _print({"id": mid})
    elif args.action in ("approve", "archive"):
        ok = memory.set_status(args.id, "active" if args.action == "approve" else "archived")
        if not ok:
            raise ValueError(f"no memory {args.id}")
        _print({"id": args.id, "status": "active" if args.action == "approve" else "archived"})
    return 0


def _sandbox_check(args: argparse.Namespace, cfg: Config) -> int:
    from .sandbox import Sandbox
    from .workspace import Workspaces

    project = cfg.project(args.project)
    ws = Workspaces(cfg.state_dir, cfg.projects)
    ws.fetch(project.name)
    sha = ws.resolve(project.name, args.ref) if ws.has_commit(project.name, args.ref) else \
        ws.resolve(project.name, f"refs/heads/{args.ref}")
    key = f"check:{project.name}"
    worktree = ws.checkout(key, project.name, sha)
    log_dir = ws.review_dir(key) / ".review-logs" / time.strftime("%Y%m%d-%H%M%S")
    sandbox = Sandbox(cfg.sandbox, cfg.projects)
    results = sandbox.setup(project.name, worktree, log_dir=log_dir)
    if all(r.passed for r in results):
        steps = args.steps.split(",") if args.steps else list(project.steps)
        for step in steps:
            results.append(sandbox.run_step(project.name, worktree, step.strip(), log_dir=log_dir))
    for r in results:
        print(r.render(), file=sys.stderr)
    _print([{k: v for k, v in r.as_dict().items() if k != "output_tail"} for r in results])
    return 0 if all(r.passed for r in results) else 1


class _LazyRunner:
    """Build the SDK runner (and check credentials) only when a round runs."""

    def __init__(self, cfg: Config, factory: RunnerFactory) -> None:
        self.cfg = cfg
        self.factory = factory
        self._runner: AgentRunner | None = None

    async def run(self, request):
        if self._runner is None:
            self._runner = self.factory(self.cfg)
        return await self._runner.run(request)


def _read_payload(arg: str) -> dict[str, Any]:
    if arg == "-":
        text = sys.stdin.read()
    elif arg.startswith("@"):
        text = Path(arg[1:]).read_text()
    else:
        text = arg
    try:
        payload = json.loads(text)
    except json.JSONDecodeError as exc:
        raise ValueError(f"payload is not JSON: {exc}") from exc
    if not isinstance(payload, dict):
        raise ValueError("payload must be a JSON object")
    return payload


def _print(value: Any) -> None:
    print(json.dumps(value, indent=2, default=str, ensure_ascii=False))


if __name__ == "__main__":
    sys.exit(main())
