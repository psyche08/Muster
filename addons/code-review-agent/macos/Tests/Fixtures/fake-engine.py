#!/usr/bin/env python3
"""A stand-in for `review-agent` in the Swift tests: same arguments, ready
line, token and Host checks as the real engine (app.py), answers from the
JSON files next to it, and every POST appended to $FAKE_ENGINE_RECORD.

$FAKE_ENGINE_MODE changes how it behaves:
  fail-config   exit 2 before the ready line, with an error on stderr
  silent        never print the ready line
  die-on-review exit 3 after answering POST /api/review-now
"""

from __future__ import annotations

import json
import os
import re
import secrets
import signal
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

HERE = Path(__file__).resolve().parent
MODE = os.environ.get("FAKE_ENGINE_MODE", "")


def load(name: str):
    return json.loads((HERE / name).read_text())


def main(argv: list[str]) -> int:
    config = argv[argv.index("-c") + 1] if "-c" in argv else ""
    command = [a for a in argv if not a.startswith("-") and a != config]
    if command[:1] == ["init"]:
        language = argv[argv.index("--language") + 1] if "--language" in argv else "English"
        if not re.fullmatch(r"[A-Za-z -]+", language):
            print(f"review-agent: bad language {language!r}", file=sys.stderr)
            return 2
        Path(config).parent.mkdir(parents=True, exist_ok=True)
        Path(config).write_text(f'[review]\nlanguage = "{language}"\n')
        print(json.dumps({"config": config, "written": True}))
        return 0
    if command[:1] == ["codex-login"]:
        if "--with-api-key" in argv:
            print(f"read a key of {len(sys.stdin.read().strip())} characters")
        print("Successfully logged in")
        return 0
    if command[:1] != ["app"] or "--shell" not in argv:
        print(f"fake engine: unexpected arguments {argv}", file=sys.stderr)
        return 64
    signal.pthread_sigmask(signal.SIG_SETMASK, [])   # as app.py does
    if MODE == "fail-config":
        print(f"review-agent: {config}: invalid TOML at line 3", file=sys.stderr)
        return 2
    print("fake engine: starting", file=sys.stderr, flush=True)
    if MODE == "silent":
        time.sleep(60)
        return 0
    return serve(config)


def serve(config: str) -> int:
    token = secrets.token_urlsafe(16)
    overview = load("overview.json")
    state = {"events": 0, "running": set()}
    lock = threading.Lock()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def reply(self, status: int, value) -> None:
            body = json.dumps(value).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def allowed(self) -> bool:
            if self.headers.get("Host") != f"127.0.0.1:{server.server_address[1]}":
                self.reply(403, {"error": "unexpected Host header"})
                return False
            if self.headers.get("X-Review-Token") != token:
                self.reply(401, {"error": "missing or wrong token"})
                return False
            return True

        def do_GET(self):  # noqa: N802
            if not self.allowed():
                return
            url = urlparse(self.path)
            q = {k: v[0] for k, v in parse_qs(url.query).items()}
            if url.path == "/api/overview":
                with lock:
                    reviews = [dict(r, running=r["key"] in state["running"]) for r in overview["reviews"]]
                    # A round shows as running for one poll, then finishes.
                    state["running"].clear()
                self.reply(200, dict(overview, reviews=reviews, running=0))
            elif url.path == "/api/review" and q.get("key") == "pr:api#11":
                self.reply(200, load("review.json"))
            elif url.path == "/api/review" and any(r["key"] == q.get("key") for r in overview["reviews"]):
                review = load("review.json")
                project, number = q["key"][3:].split("#")
                review.update(key=q["key"], rounds=[], messages=[], findings=[], live_log=None)
                review["pr"].update(project=project, number=int(number), title="Opened from the app")
                self.reply(200, review)
            elif url.path == "/api/activity" and q.get("key") == "pr:api#11":
                page = load("activity.json")
                offset = int(q.get("offset", 0))
                self.reply(200, page if offset == 0 else {"entries": [], "offset": offset})
            elif url.path == "/api/memories":
                self.reply(200, load("memories.json"))
            elif url.path == "/api/knowledge":
                self.reply(200, load("knowledge.json"))
            else:
                self.reply(404, {"error": f"not found: {url.path} {q}"})

        def do_POST(self):  # noqa: N802
            if not self.allowed():
                return
            body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
            path = urlparse(self.path).path
            record = os.environ.get("FAKE_ENGINE_RECORD")
            if record:
                with open(record, "a") as fh:
                    fh.write(json.dumps({"path": path, "body": body}) + "\n")
            with lock:
                state["events"] += 1
                event = state["events"]
            if path == "/api/memory":
                self.reply(200, {"ok": True})
            elif path == "/api/knowledge":
                self.reply(200, {"items": 3})
            elif path == "/api/open-pr" and body.get("project") not in overview["projects"]:
                self.reply(400, {"error": f"unknown project {body.get('project')!r}"})
            elif path in ("/api/message", "/api/review-now", "/api/feedback", "/api/open-pr"):
                self.reply(200, {"event_id": event})
                with lock:
                    if path == "/api/review-now":
                        state["running"].add(body["key"])
                    if path == "/api/open-pr":   # the worker records the PR
                        overview["reviews"].append(dict(overview["reviews"][0], key=f"pr:{body['project']}#{body['pr']}",
                                                        title=body.get("title", ""), open=0, verdict=None))
                if path == "/api/review-now" and MODE == "die-on-review":
                    print("fake engine: worker died", file=sys.stderr, flush=True)
                    os._exit(3)
            else:
                self.reply(404, {"error": f"not found: {path}"})

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"ready": True, "host": "127.0.0.1", "port": server.server_address[1], "token": token,
                      "version": overview["version"], "config": config, "state_dir": "/Users/developer/.review-agent",
                      "engines": overview["engines"]}), flush=True)

    def stop(signum, frame):
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, stop)
    parent = os.getppid()
    try:
        while os.getppid() == parent:
            time.sleep(0.2)
    finally:
        server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
