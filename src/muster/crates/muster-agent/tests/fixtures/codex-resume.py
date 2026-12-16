#!/usr/bin/env python3
"""Deterministic `codex app-server` fixture for continuing a thread while the
Codex app is closed (ADR 0515); never runs a model or a command.

Like Codex 0.177/0.178 it takes the thread's writer lock on `thread/resume`
and appends the turn to the thread's rollout. It logs every frame it reads,
with its environment and directory, to `resume-requests.jsonl` in
`$CODEX_HOME`. The file `resume-mode` in `$CODEX_HOME` picks a scenario:
`held` refuses the resume as another writer's thread, `vanish` exits on
`turn/start` without answering, `refuse-turn` answers `turn/start` with an
error, `linger` starts the turn and never completes it, and anything else
runs the turn: it asks for a command approval and a user input, waits for
the answers, then completes."""
import json
import os
import signal
import sys
from pathlib import Path

if sys.argv[1:] != ["app-server", "--listen", "stdio://"]:
    sys.exit(2)
home = Path(os.environ["CODEX_HOME"])
log = home / "resume-requests.jsonl"
mode_file = home / "resume-mode"
mode = mode_file.read_text().strip() if mode_file.exists() else ""
lock = None
rollout = None


def note(value):
    with log.open("a") as f:
        f.write(json.dumps(value) + "\n")


def send(message):
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


def append(record):
    with open(rollout, "a") as f:
        f.write(json.dumps(record) + "\n")


def release(*_):
    # Codex removes the lock file when it lets the thread go.
    if lock is not None:
        os.unlink(lock.name)
    note({"exit": True})
    sys.exit(0)


signal.signal(signal.SIGTERM, release)
TURN = "019b0000-0000-7000-8000-000000000002"
thread = None
note({"start": True, "cwd": os.getcwd(), "codex_home": os.environ.get("CODEX_HOME")})
for line in sys.stdin:
    message = json.loads(line)
    note(message)
    method, params = message.get("method"), message.get("params") or {}
    if method == "initialize":
        send({"id": message["id"], "result": {"userAgent": "fixture/0.177.4 (macOS)"}})
    elif method == "thread/resume":
        thread = params["threadId"]
        if mode == "held":
            send({"id": message["id"], "error": {"code": -32600, "message": f"thread {thread} already has an active writer"}})
            continue
        found = [p for p in (home / "sessions").rglob(f"*{thread}.jsonl")]
        if not found:
            send({"id": message["id"], "error": {"code": -32600, "message": f"no rollout found for thread id {thread}"}})
            continue
        rollout = str(found[0])
        (home / "thread-writer-locks").mkdir(exist_ok=True)
        lock = open(home / "thread-writer-locks" / f"{thread}.lock", "w")
        send({"id": message["id"], "result": {
            "model": "model-a", "modelProvider": "fixture-provider", "cwd": os.getcwd(),
            "approvalPolicy": "on-request", "sandbox": {"type": "workspaceWrite"},
            "thread": {"id": thread, "path": rollout, "status": {"type": "idle"}, "turns": []},
        }})
    elif method == "turn/start":
        if mode == "vanish":
            sys.exit(0)
        if mode == "refuse-turn":
            send({"id": message["id"], "error": {"code": -32600, "message": "turn refused"}})
            continue
        text = params["input"][0]["text"]
        append({"type": "event_msg", "payload": {"type": "user_message", "message": text}})
        send({"id": message["id"], "result": {"turn": {"id": TURN, "status": "inProgress", "items": []}}})
        send({"id": 900, "method": "item/commandExecution/requestApproval",
              "params": {"threadId": params["threadId"], "turnId": TURN, "itemId": "item-1", "command": "true"}})
        send({"id": 901, "method": "item/tool/requestUserInput",
              "params": {"threadId": params["threadId"], "turnId": TURN, "itemId": "item-2", "questions": []}})
    elif message.get("id") == 901:
        # Another thread's turn of the same id does not end this one.
        send({"method": "turn/completed", "params": {"threadId": "other-thread", "turn": {"id": TURN, "status": "completed"}}})
        if mode == "linger":
            continue
        append({"type": "event_msg", "payload": {"type": "task_complete"}})
        send({"method": "turn/completed", "params": {"threadId": thread, "turn": {"id": TURN, "status": "completed"}}})
release()
