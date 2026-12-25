"""The review agent's app: a local web UI over the store, plus the worker.

`review-agent app` runs the worker in a background thread and serves a page
on this machine that shows every review (one per PR) as a session: its
rounds, the operator's messages and the agent's replies, the live progress of
whatever is running, the findings with feedback buttons, the knowledge kept
about the PR, and the team memory with approval. Text typed into the page
becomes a `session.message` event, handled by the worker like any other.

Only this machine can connect. Every API call needs the token in the URL
the app prints (and opens), and requests whose Host header is not this
server's are refused, so a web page open in the browser cannot drive the
agent.

`review-agent app --shell` is the engine of the native macOS app
(`macos/`): no browser, one JSON line on stdout once the server listens
(port, token, version, config and state paths), and the process ends with
its parent: when the app quits or crashes, or on SIGTERM. (Not on stdin's
end: the engine's own commands inherit stdin, and one waiting on it would
hang.)
"""

from __future__ import annotations

import asyncio
import getpass
import json
import os
import re
import secrets
import signal
import socket
import sys
import threading
import time
import webbrowser
from contextlib import contextmanager
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from importlib import resources
from typing import Any, Callable, Iterator
from urllib.parse import parse_qs, urlparse

from . import __version__, knowledge, knowledge_repo
from .activity import read_activity
from . import budget as budget_mod
from . import maintenance
from .config import Config
from .memory import MemoryStore
from .orchestrator import EventError, Orchestrator, Outcome, parse_review_key
from .store import Store
from .workspace import Workspaces

LOG_NAME = re.compile(r"^(round|message)-\d+$")
OrchestratorFactory = Callable[[Config, Store], Orchestrator]


class App:
    def __init__(self, cfg: Config, make_orchestrator: OrchestratorFactory,
                 on_outcome: Callable[[Store, Outcome], None] | None = None) -> None:
        self.cfg = cfg
        self.make_orchestrator = make_orchestrator
        self.on_outcome = on_outcome
        self.token = secrets.token_urlsafe(24)
        self.db_path = cfg.state_dir / "review-agent.db"
        self.workspaces = Workspaces(cfg.state_dir, cfg.projects)
        self.wake = threading.Event()
        self.stop = threading.Event()
        self.server: ThreadingHTTPServer | None = None

    # ---- lifecycle --------------------------------------------------------------

    def start(self, port: int = 0, *, worker: bool = True) -> str:
        app = self

        class Handler(_Handler):
            pass

        Handler.app = app
        self.server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
        threading.Thread(target=self.server.serve_forever, name="review-app-http", daemon=True).start()
        if worker:
            threading.Thread(target=self._work, name="review-app-worker", daemon=True).start()
        return self.url

    @property
    def address(self) -> str:
        host, port = self.server.server_address[:2]
        return f"{host}:{port}"

    @property
    def url(self) -> str:
        return f"http://{self.address}/#token={self.token}"

    def shutdown(self) -> None:
        self.stop.set()
        self.wake.set()
        if self.server:
            self.server.shutdown()
            self.server.server_close()

    def _work(self) -> None:
        store = Store(self.db_path)
        freed = store.recover_orphans(socket.gethostname(), _alive)
        if freed:
            print(f"review-agent app: resumed reviews interrupted earlier: {', '.join(freed)}", file=sys.stderr)
        orch = self.make_orchestrator(self.cfg, store)

        def handled(outcome: Outcome) -> None:
            if self.on_outcome:
                self.on_outcome(store, outcome)

        try:
            while not self.stop.is_set():
                try:
                    maintenance.queue_due(orch, self.cfg.schedule)
                    asyncio.run(orch.drain(on_outcome=handled))
                except Exception as exc:  # noqa: BLE001 - keep serving; the event records the failure
                    print(f"review-agent app: worker error: {exc}", file=sys.stderr)
                self.wake.wait(timeout=10)
                self.wake.clear()
        finally:
            store.close()

    # ---- API --------------------------------------------------------------------

    def get(self, path: str, query: dict[str, str]) -> Any:
        with _store(self) as store:
            if path == "/api/overview":
                return self._overview(store)
            if path == "/api/review":
                return self._review(store, query["key"])
            if path == "/api/activity":
                return self._activity(query["key"], query["log"], int(query.get("offset", 0)))
            if path == "/api/memories":
                status = query.get("status", "pending")
                return [m.__dict__ for m in MemoryStore(store).list(status=None if status == "all" else status,
                                                                     limit=500)]
            if path == "/api/knowledge":
                repo = knowledge_repo.from_config(self.cfg, store, MemoryStore(store))
                return repo.status() if repo else None
        raise KeyError(path)

    def post(self, path: str, body: dict[str, Any]) -> Any:
        with _store(self) as store:
            if path == "/api/memory":
                if not MemoryStore(store).set_status(int(body["id"]), str(body["status"])):
                    raise KeyError(f"memory {body['id']}")
                return {"ok": True}
            if path == "/api/knowledge":
                repo = knowledge_repo.from_config(self.cfg, store, MemoryStore(store))
                action = str(body.get("action"))
                if repo is None or action not in ("sync", "propose"):
                    raise KeyError(f"knowledge {action}")
                # This request's thread has no event loop; git and gh run in worker threads of this one.
                return asyncio.run(getattr(repo, action)())
            orch = Orchestrator(self.cfg, store, runner=None)  # only queues events
            if path == "/api/message":
                project, pr = parse_review_key(str(body["key"]))
                event, _ = orch.emit("session.message", {
                    "project": project, "pr": pr, "body": str(body["body"]), "mode": body.get("mode", "ask"),
                    "author": getpass.getuser()})
            elif path == "/api/open-pr":
                # Start reviewing a PR the engine has not seen: its head is fetched from the PR ref.
                body_pr = {"project": str(body["project"]), "pr": body["pr"]}
                body_pr.update({k: str(body[k]) for k in ("title", "requirement") if body.get(k)})
                event, _ = orch.emit("pr.opened", body_pr)
            elif path == "/api/review-now":
                project, pr = parse_review_key(str(body["key"]))
                event, _ = orch.emit("review.run", {"project": project, "pr": pr})
            elif path == "/api/feedback":
                event, _ = orch.emit("review.feedback", {
                    "finding": str(body["finding"]), "verdict": str(body["verdict"]),
                    "note": str(body.get("note", "")), "author": getpass.getuser()})
            else:
                raise KeyError(path)
        self.wake.set()
        return {"event_id": event}

    def _overview(self, store: Store) -> dict[str, Any]:
        running = {r["subject"] for r in store.list_events("running", 200)}
        queued = store.list_events("queued", 200) + store.list_events("deferred", 200)
        reviews = []
        for r in store.list_reviews():
            if not r["key"].startswith("pr:"):
                continue  # requirement reviews from before 2026-12-17
            project, pr = parse_review_key(r["key"])
            row = store.get_pr(project, pr)
            last = store.rounds(r["key"])[-1:] or [None]
            reviews.append({
                "key": r["key"], "status": r["status"], "updated_at": r["updated_at"],
                "title": row["title"] if row else "", "requirement": row["requirement"] if row else None,
                "verdict": last[0]["verdict"] if last[0] else None,
                "open": len(store.findings(r["key"], ("open", "acknowledged"))),
                "running": f"{project}#{pr}" in running,
            })
        return {"reviews": reviews, "queued": len(queued), "running": len(running), "version": __version__,
                "engines": list(self.cfg.review.engines), "projects": sorted(self.cfg.projects),
                "language": self.cfg.review.language,
                "budget": budget_mod.ledger(store, self.cfg).status().as_dict()}

    def _review(self, store: Store, key: str) -> dict[str, Any]:
        project, number = parse_review_key(key)
        review = store.get_review(key)
        pr = store.get_pr(project, number)
        if review is None or pr is None:
            raise KeyError(key)
        rounds = []
        for row in store.rounds(key):
            output = json.loads(row["output"] or "{}")
            rounds.append({k: row[k] for k in ("number", "status", "trigger", "verdict", "summary", "cost_usd",
                                               "started_at", "finished_at", "error")}
                          | {"design": output.get("design"), "usage": output.get("_usage") or [],
                             "dropped": (output.get("_panel") or {}).get("dropped", [])})
        ctx = knowledge.get_pr(store, project, number)
        changed = ctx.files if ctx else []
        logs = self.workspaces.review_dir(key) / ".review-logs"
        latest = max((p for p in logs.glob("*") if LOG_NAME.match(p.name)), key=lambda p: p.stat().st_mtime,
                     default=None) if logs.is_dir() else None
        events = [e for e in store.list_events(limit=200) if e["subject"] == f"{project}#{number}"]
        # Failed and deferred events go into the session so the operator sees
        # why a message got no answer or a round did not run.
        problems = [{"id": e["id"], "t": e["updated_at"], "type": e["type"], "status": e["status"],
                     "text": e["error"] or json.loads(e["result"] or "{}").get("message", "")}
                    for e in events if e["status"] in ("failed", "deferred")]
        return {
            "key": key, "status": review["status"], "session_id": review["session_id"],
            "codex_thread_id": review["codex_thread_id"],
            "pr": {k: pr[k] for k in ("project", "number", "title", "author", "base_ref", "head_sha", "state",
                                      "requirement")},
            "rounds": rounds,
            "messages": [dict(m) for m in store.messages(key)],
            "findings": [dict(f) for f in store.findings(key)],
            "problems": problems,
            "busy": any(e["status"] in ("queued", "running") for e in events),
            "live_log": latest.name if latest else None,
            "knowledge": {
                "pr": ctx.__dict__ if ctx else None,
                "siblings": [c.__dict__ for c in knowledge.sibling_prs(store, requirement=pr["requirement"],
                                                                       project=project, pr=number)]
                if pr["requirement"] else [],
                "earlier": [c.__dict__ for c in knowledge.earlier_prs(store, project=project, pr=number,
                                                                      files=changed,
                                                                      limit=self.cfg.knowledge.earlier_prs)],
                "memories": [m.__dict__ for m in MemoryStore(store).search(
                    "", projects=[project], requirement=pr["requirement"], limit=30, include_pending=True)],
            },
        }

    def _activity(self, key: str, log: str, offset: int) -> dict[str, Any]:
        parse_review_key(key)
        if not LOG_NAME.match(log):
            raise KeyError(log)
        entries, offset = read_activity(self.workspaces.review_dir(key) / ".review-logs" / log / "activity.jsonl",
                                        offset)
        return {"entries": entries, "offset": offset}


@contextmanager
def _store(app: App) -> Iterator[Store]:
    """A short-lived connection per request; SQLite in WAL mode serves them concurrently."""
    store = Store(app.db_path)
    try:
        yield store
    finally:
        store.close()


class _Body(dict):
    """A POST body: a missing field is a bad request (400), not a missing record (404)."""

    def __missing__(self, key: str) -> Any:
        raise ValueError(f"missing field {key!r}")


class _Handler(BaseHTTPRequestHandler):
    app: App
    server_version = "review-agent"

    def log_message(self, format: str, *args: Any) -> None:  # noqa: A002 - keep the console quiet
        pass

    def do_GET(self) -> None:  # noqa: N802
        url = urlparse(self.path)
        if url.path in ("/", "/index.html"):
            if self._host_ok():
                page = resources.files("review_agent").joinpath("web/index.html").read_bytes()
                self._send(HTTPStatus.OK, page, "text/html; charset=utf-8")
            return
        self._api(lambda: self.app.get(url.path, {k: v[-1] for k, v in parse_qs(url.query).items()}))

    def do_POST(self) -> None:  # noqa: N802
        length = int(self.headers.get("Content-Length") or 0)
        try:
            body = json.loads(self.rfile.read(length) or b"{}")
        except json.JSONDecodeError:
            body = None
        if not isinstance(body, dict):
            self._json(HTTPStatus.BAD_REQUEST, {"error": "the body must be a JSON object"})
            return
        self._api(lambda: self.app.post(urlparse(self.path).path, _Body(body)))

    def _host_ok(self) -> bool:
        if self.headers.get("Host") not in (self.app.address, self.app.address.replace("127.0.0.1", "localhost")):
            self._json(HTTPStatus.FORBIDDEN, {"error": "unexpected Host header"})
            return False
        return True

    def _api(self, call: Callable[[], Any]) -> None:
        if not self._host_ok():
            return
        if not secrets.compare_digest(self.headers.get("X-Review-Token", ""), self.app.token):
            self._json(HTTPStatus.UNAUTHORIZED, {"error": "missing or wrong token"})
            return
        try:
            self._json(HTTPStatus.OK, call())
        except KeyError as exc:
            self._json(HTTPStatus.NOT_FOUND, {"error": f"not found: {exc}"})
        except (EventError, ValueError, TypeError) as exc:
            self._json(HTTPStatus.BAD_REQUEST, {"error": str(exc)})

    def _json(self, status: HTTPStatus, value: Any) -> None:
        self._send(status, json.dumps(value, default=str, ensure_ascii=False).encode(), "application/json")

    def _send(self, status: HTTPStatus, body: bytes, content_type: str) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Content-Security-Policy",
                         "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; "
                         "connect-src 'self'; frame-ancestors 'none'")
        self.end_headers()
        self.wfile.write(body)


def run_app(app: App, *, port: int, open_browser: bool, shell: bool = False) -> int:
    if shell:
        # A parent that starts us from a thread blocking signals (Swift
        # concurrency on Linux does) passes the block on: SIGTERM would never
        # arrive, nor reach the commands we start. Clear it before any thread exists.
        signal.pthread_sigmask(signal.SIG_SETMASK, [])
    url = app.start(port)
    if shell:
        host, bound = app.server.server_address[:2]
        print(json.dumps({"ready": True, "host": host, "port": bound, "token": app.token, "version": __version__,
                          "config": str(app.cfg.path or ""), "state_dir": str(app.cfg.state_dir),
                          "engines": list(app.cfg.review.engines)}), flush=True)
    else:
        print(f"review-agent app: {url}", flush=True)
        if open_browser:
            webbrowser.open(url)
    try:
        if shell:
            signal.signal(signal.SIGTERM, _stop)
            parent = os.getppid()
            while os.getppid() == parent:   # reparented: the app is gone
                time.sleep(1)
        else:
            threading.Event().wait()
    except (KeyboardInterrupt, SystemExit):
        pass
    finally:
        app.shutdown()
    return 0


def _stop(signum: int, frame: Any) -> None:
    raise SystemExit(0)


def _alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True

