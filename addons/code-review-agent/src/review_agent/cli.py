"""Command line entry point.

External systems (a CI job, a git hook, a webhook relay) call
`review-agent emit <event> --payload ...`. By default the event is queued and
handled at once in the same process; with --no-wait it is only queued and a
long-running `review-agent worker` handles it.

Output is JSON, or with --format im (or REVIEW_AGENT_FORMAT=im) a few lines
meant to be posted to a chat as they are. With [notify] command set, results
of events nobody waits on (queued, deferred, handled by the worker) are sent
to that command too.

`review-agent mcode-notice` takes an MCode PR notice as Tusk Server passes it
on (on stdin) and handles it like `emit` (see mcode.py).

`review-agent app` runs the worker together with a local web UI that shows
each PR's session, the progress of running rounds and the team memory, and
takes messages for a PR's session. `review-agent claude-login` and
`review-agent codex-login` sign the reviewers in, each in its own home; with
auth.mode = "gateway" neither needs it.

Exit codes: 0 done or skipped, 1 failed, 2 usage or configuration error,
3 deferred (budget exhausted or another worker holds the review).
"""

from __future__ import annotations

import argparse
import asyncio
import json
import os
import sys
import time
from pathlib import Path
from typing import Any, Callable

from . import mcode, stats
from . import budget as budget_mod
from .config import Config, ConfigError, checker_names, load_config, reviewer_names
from .memory import KINDS, MemoryStore
from .notify import (Notifier, render_budget, render_findings, render_outcome, render_queued, render_review,
                     render_reviews)
from .orchestrator import EVENT_TYPES, EventError, Orchestrator, Outcome
from .runner import AgentRunner
from .store import Store

EXIT = {"done": 0, "skipped": 0, "failed": 1, "deferred": 3}
FORMATS = ("json", "im")
RunnerFactory = Callable[[Config], AgentRunner]


def _default_runner(cfg: Config) -> AgentRunner:
    from .runner import make_runner

    return make_runner(cfg)


def _orchestrator(cfg: Config, store: Store, runner_factory: RunnerFactory) -> Orchestrator:
    others, checkers = None, None
    if "codex" in cfg.review.engines:
        from .codex_runner import CodexRunner

        others, checkers = ({name: CodexRunner(cfg, model=model, name=name) for name, model in names.items()}
                            for names in (reviewer_names(cfg.codex), checker_names(cfg.codex, cfg.verify)))
    archiver = None
    if cfg.schedule.archive_model:
        from .codex_runner import CodexRunner

        archiver = CodexRunner(cfg, model=cfg.schedule.archive_model, name="archiver")
    return Orchestrator(cfg, store, _LazyRunner(cfg, runner_factory), second_runner=others, checkers=checkers,
                        archiver=archiver)


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(prog="review-agent", description=__doc__.split("\n\n")[0])
    ap.add_argument("--config", "-c", help="config file (default $REVIEW_AGENT_CONFIG or ./review-agent.toml)")
    ap.add_argument("--format", choices=FORMATS, default=os.environ.get("REVIEW_AGENT_FORMAT") or "json",
                    help="json (default), or im for short chat-ready text ($REVIEW_AGENT_FORMAT)")
    # Also accepted after the subcommand; SUPPRESS keeps the global value otherwise.
    fmt = argparse.ArgumentParser(add_help=False)
    fmt.add_argument("--format", choices=FORMATS, default=argparse.SUPPRESS)
    sub = ap.add_subparsers(dest="command", required=True)

    def add(name: str, **kw: Any) -> argparse.ArgumentParser:
        return sub.add_parser(name, parents=[fmt], **kw)

    emit = add("emit", help="queue an event and (by default) handle it now")
    emit.add_argument("type", choices=EVENT_TYPES)
    emit.add_argument("--payload", "-p", default="-",
                      help="JSON object, @file, or - for stdin (default)")
    emit.add_argument("--delivery-id", help="idempotency key; a repeated id is not queued twice")
    emit.add_argument("--no-wait", action="store_true", help="only queue the event")

    notice = add("mcode-notice", help="handle an MCode PR notice (text on stdin), as Tusk Server passes it on")
    notice.add_argument("--delivery-id", help="idempotency key; a repeated id is not queued twice")
    notice.add_argument("--no-wait", action="store_true", help="only queue the event")

    worker = add("worker", help="handle queued events")
    worker.add_argument("--once", action="store_true", help="drain the queue and exit")
    worker.add_argument("--poll", type=float, default=10.0, help="seconds between polls")

    add("budget", help="show this billing cycle's credit use")

    stat = add("stats", help="what became of the findings on merged PRs: fix and false positive rates")
    stat.add_argument("--project")
    stat.add_argument("--days", type=int, help="only findings first reported in the last DAYS days")

    status = add("status", help="list reviews, or show one review's rounds")
    status.add_argument("key", nargs="?")

    findings = add("findings", help="list a review's findings")
    findings.add_argument("key")
    findings.add_argument("--all", action="store_true", help="include resolved and dismissed findings")

    events = add("events", help="list recent events")
    events.add_argument("--status")
    events.add_argument("--limit", type=int, default=30)

    retry = add("retry", help="queue a failed or deferred event again")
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

    app = sub.add_parser("app", help="run the worker with the local web UI")
    app.add_argument("--port", type=int, default=8765, help="port (default 8765; 0 picks a free one)")
    app.add_argument("--no-browser", action="store_true", help="do not open the browser")
    app.add_argument("--shell", action="store_true",
                     help="engine of the macOS app: print a JSON ready line, no browser, exit with the parent")

    init = sub.add_parser("init", help="write a starter config (to --config, $REVIEW_AGENT_CONFIG or "
                                       "~/.config/review-agent/review-agent.toml) unless it exists")
    init.add_argument("--language", default="English", help="language of the reviews (default English)")

    c_login = sub.add_parser("claude-login", help="sign the Claude reviewer in (claude auth login, in model.home)")
    c_login.add_argument("status", nargs="?", choices=["status"], help="show whether it is signed in")

    login = sub.add_parser("codex-login", help="sign the Codex reviewer in (codex login, in codex.home)")
    login.add_argument("status", nargs="?", choices=["status"], help="show whether it is signed in")
    login.add_argument("--with-api-key", action="store_true", help="read an OpenAI API key from stdin")
    login.add_argument("--device-auth", action="store_true", help="sign in with a code, without a local browser")

    know = sub.add_parser("knowledge", help="the knowledge base")
    ksub = know.add_subparsers(dest="action", required=True)
    k_export = ksub.add_parser("export", help="write projects, requirements and PRs as Markdown")
    k_export.add_argument("--dir", help="target directory (default: knowledge.export_dir)")
    ksub.add_parser("sync", help="import the knowledge repository (knowledge.repo) into memory")
    ksub.add_parser("propose", help="propose memories that are not in the knowledge repository yet, as a PR")
    ksub.add_parser("status", help="the knowledge repository's sync and proposal state")
    return ap


def main(argv: list[str] | None = None, *, runner_factory: RunnerFactory = _default_runner) -> int:
    args = build_parser().parse_args(argv)
    if args.command == "init":
        from .starter import write_starter

        path = Path(args.config or os.environ.get("REVIEW_AGENT_CONFIG")
                    or "~/.config/review-agent/review-agent.toml").expanduser()
        try:
            written = write_starter(path, language=args.language)
        except ValueError as exc:
            print(f"review-agent: {exc}", file=sys.stderr)
            return 2
        _print({"config": str(path), "written": written})
        return 0
    try:
        cfg = load_config(args.config)
    except ConfigError as exc:
        print(f"review-agent: {exc}", file=sys.stderr)
        return 2
    if args.format == "im" and args.command in ("memory", "sandbox-check", "knowledge"):
        args.format = "json"  # no chat rendering for these; keep them machine-readable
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
    im = args.format == "im"
    if cmd in ("emit", "mcode-notice"):
        if cmd == "emit":
            type_, payload = args.type, _read_payload(args.payload)
        else:
            parsed = mcode.parse_notice(sys.stdin.read())
            if parsed is None:
                message = "Not an MCode PR notice (created, updated, comment or AI review issues); skipped."
                print(message if im else json.dumps({"status": "skipped", "message": message}))
                return 0
            type_, payload = parsed
        orch = _orchestrator(cfg, store, runner_factory)
        notifier = Notifier(cfg.notify, store, auth=cfg.auth)
        event_id, created = orch.emit(type_, payload, delivery_id=args.delivery_id)
        if args.no_wait or not created:
            status = "queued" if created else "duplicate"
            if im:
                row = store.get_event(event_id)
                print(render_queued(event_id, status, row["subject"] if row else None,
                                    will_notify=created and notifier.will_notify_rounds()))
            else:
                _print({"event_id": event_id, "status": status})
            return 0
        outcome = asyncio.run(orch.process(event_id))
        if outcome is None:
            row = store.get_event(event_id)
            state = row["status"] if row else "unknown"
            if im:
                print(f"Event {event_id} is {state}; another process is handling it.")
            else:
                _print({"event_id": event_id, "status": state})
            return 0
        _report(outcome, cfg, store, notifier, im=im, foreground=True)
        return EXIT.get(outcome.status, 1)

    if cmd == "worker":
        orch = _orchestrator(cfg, store, runner_factory)
        notifier = Notifier(cfg.notify, store, auth=cfg.auth)
        while True:
            asyncio.run(orch.drain(on_outcome=lambda o: _report(o, cfg, store, notifier, im=im)))
            if args.once:
                return 0
            time.sleep(args.poll)

    if cmd == "budget":
        status = budget_mod.ledger(store, cfg).status()
        if im:
            print(render_budget(status, cfg.auth.mode))
        else:
            _print(status.as_dict() | {"auth_mode": cfg.auth.mode})
        return 0

    if cmd == "stats":
        result = stats.collect(store, project=args.project, days=args.days)
        if im:
            print(stats.render(result))
        else:
            _print(result)
        return 0

    if cmd == "status":
        if args.key:
            review = store.get_review(args.key)
            if review is None:
                raise ValueError(f"no review {args.key}")
            if im:
                print(render_review(review, store.rounds(args.key),
                                    len(store.findings(args.key, ("open", "acknowledged")))))
                return 0
            rounds = [{k: r[k] for k in ("number", "status", "trigger", "verdict", "cost_usd", "report_path",
                                         "error", "started_at")} for r in store.rounds(args.key)]
            _print({"key": review["key"], "status": review["status"], "session_id": review["session_id"],
                    "rounds": rounds})
        elif im:
            print(render_reviews(store.list_reviews()))
        else:
            _print([{k: r[k] for k in ("key", "kind", "status", "updated_at")} for r in store.list_reviews()])
        return 0

    if cmd == "findings":
        statuses = None if args.all else ("open", "acknowledged")
        rows = store.findings(args.key, statuses)
        if im:
            print(render_findings(store, args.key, rows, max_chars=cfg.notify.max_chars))
            return 0
        _print([{k: r[k] for k in ("id", "status", "severity", "category", "project", "file", "line", "title",
                                   "first_round", "last_round", "resolution_note", "outcome")} for r in rows])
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
        if im:
            print(f"📥 Event {args.event_id} is queued again; a worker will pick it up.")
        else:
            _print({"event_id": args.event_id, "status": "queued"})
        return 0

    if cmd == "memory":
        return _memory(args, MemoryStore(store))

    if cmd == "sandbox-check":
        return _sandbox_check(args, cfg)

    if cmd == "app":
        from .app import App, run_app

        def push(worker_store: Store, outcome: Outcome) -> None:
            _report(outcome, cfg, worker_store, Notifier(cfg.notify, worker_store, auth=cfg.auth), im=im)

        app = App(cfg, lambda c, s: _orchestrator(c, s, runner_factory), on_outcome=push)
        return run_app(app, port=0 if args.shell else args.port, open_browser=not (args.no_browser or args.shell),
                       shell=args.shell)

    if cmd in ("claude-login", "codex-login") and cfg.auth.mode == "gateway":
        print(f"auth.mode is gateway: the reviewers use the gateway at {cfg.auth.gateway_url} "
              "and need no sign-in.")
        return 0
    if cmd == "claude-login":
        import subprocess

        from .auth import secret_env_names
        from .runner import claude_bin, claude_home

        # Signs in to the plan; a key or token in this environment would
        # shadow that sign-in, so the CLI does not see them.
        secrets = secret_env_names(cfg.auth)
        env = {k: v for k, v in os.environ.items() if k not in secrets}
        env["CLAUDE_CONFIG_DIR"] = claude_home(cfg)
        return subprocess.run([claude_bin(), "auth", "status" if args.status else "login"], env=env).returncode
    if cmd == "codex-login":
        import subprocess

        from .codex_runner import codex_bin, codex_home

        env = {**os.environ, "CODEX_HOME": codex_home(cfg)}
        argv = [codex_bin(cfg), "login", *(["status"] if args.status else []),
                *(["--with-api-key"] if args.with_api_key else []), *(["--device-auth"] if args.device_auth else [])]
        return subprocess.run(argv, env=env).returncode

    if cmd == "knowledge" and args.action != "export":
        from .knowledge_repo import from_config

        repo = from_config(cfg, store, MemoryStore(store))
        if repo is None:
            raise ValueError("set knowledge.repo to use a knowledge repository")
        if args.action == "status":
            _print(repo.status())
        else:
            _print(asyncio.run(getattr(repo, args.action)()))
        return 0
    if cmd == "knowledge":
        from .knowledge import export

        target = args.dir or cfg.knowledge.export_dir
        if not target:
            raise ValueError("give --dir or set knowledge.export_dir")
        _print({"written": [str(p) for p in export(store, Path(target).expanduser())]})
        return 0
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


def _report(outcome: Outcome, cfg: Config, store: Store, notifier: Notifier, *, im: bool,
            foreground: bool = False) -> None:
    """Print one outcome and push it to the IM when [notify] asks for it."""
    try:
        sent = notifier.notify(outcome, foreground=foreground)
    except Exception as exc:  # noqa: BLE001 - a push must never stop the worker
        sent = {"ok": False, "error": f"{type(exc).__name__}: {exc}"}
    if sent is not None and not sent["ok"]:
        print(f"review-agent: notify failed for event {outcome.event_id}: {sent['error']}", file=sys.stderr)
    if im:
        print(render_outcome(outcome, store, max_findings=cfg.notify.max_findings, max_chars=cfg.notify.max_chars))
        if not foreground:
            print()  # the worker prints a stream of messages; keep them apart
    else:
        _print(outcome.as_dict() | ({"notified": sent} if sent is not None else {}))
    sys.stdout.flush()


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
