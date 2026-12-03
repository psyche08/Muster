"""Drive one action against an explicitly identified native QA conversation."""
import argparse
import json
import subprocess
import threading
import time
import uuid

from agent_workspace import CLI, rpc
from contextlib import suppress
from ax_sessions import await_turn


def wait_for(probe, timeout):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if probe():
            return True
        time.sleep(0.5)
    return False


def run(args, evidence):
    sid = args.session
    nonce = "QA-" + uuid.uuid4().hex[:12]

    def event(**fields):
        line = json.dumps(fields)
        print(line, file=evidence, flush=True)
        print(line, flush=True)

    def call(method, **fields):
        return rpc(args.target, method, {"session": sid, **fields})

    def row():
        page = rpc(args.target, "agent_list", {"provider": args.provider, "limit": 500})
        return next(r for r in page["sessions"] if r["id"] == sid and r["provider"] == args.provider)

    def history():
        return call("agent_messages", tail=100)["messages"]

    def send(prompt):
        req = dict(op_id=str(uuid.uuid4()), text=prompt)
        event(operation="agent_send", op_id=req["op_id"])
        if call("agent_send", **req)["status"] not in (0, 1):
            raise RuntimeError("Send not confirmed")
        return req

    if not any(m["role"] == "user" and m["text"].strip() == args.marker for m in history()):
        raise ValueError("Dedicated-session marker missing")
    if row()["state"] in ("running", "waiting_approval"):
        raise RuntimeError("Finish the previous QA interaction first")
    host = rpc(args.target, "device_info", {})
    event(case=args.case, target=host["device_id"], build=host["commit"], session=sid, nonce=nonce)

    cards = []
    proc = subprocess.Popen([CLI, "--target", args.target, "rpc", "--request", "-", "--timeout", "240"],
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    def consume():
        for line in proc.stdout:
            agent = json.loads(line).get("event", {}).get("agent_event", {})
            card = agent.get("ev", {}).get("interaction", {})
            if card.get("session") == sid:
                cards.append(card)
    try:
        proc.stdin.write(json.dumps({"agent_watch": {"session": sid}}))
        proc.stdin.close()
        threading.Thread(target=consume, daemon=True).start()
        if args.case == "idle":
            prompt = "Reply with only " + nonce + ". Do not use tools."
            req = send(prompt)
            await_turn(args.target, sid, prompt, nonce)
            if call("agent_send_status", **req)["status"] not in (0, 1):
                raise RuntimeError("Missing original receipt")
        elif args.case == "questions":
            send("QA " + nonce + ". Use AskUserQuestion with exactly two questions: choose a test color "
                 "(Blue or Green), then a shape (Circle or Square). Wait and reply with the chosen "
                 "color and shape. Do not use other tools.")
            if not wait_for(lambda: any(c["kind"] == "question" and len(c["questions"]) == 2 for c in cards), 75):
                raise RuntimeError("Two-page card missing")
            card = next(c for c in cards if c["kind"] == "question" and len(c["questions"]) == 2)
            event(result="AWAITING_OPERATOR", interaction=card["id"], questions=[q["id"] for q in card["questions"]])
            return
        else:
            send("QA " + nonce + ". Write 150 numbered short sentences explaining the seasons, "
                 "one per line. Do not use tools.")
            if not wait_for(lambda: row()["state"] == "running", 25):
                raise RuntimeError("Running state missing; no follow-up action sent")
            if args.case == "queue":
                prompt = "Reply with only " + nonce + ". Do not use tools."
                req = send(prompt)
                await_turn(args.target, sid, prompt, nonce)
                if not any(c["kind"] == "queued_message" and nonce in c.get("prompt", "") for c in cards):
                    raise RuntimeError("Reply arrived; matching queue card unverified")
                if call("agent_send_status", **req)["status"] not in (0, 1):
                    raise RuntimeError("Queue send receipt missing")
            else:
                op = str(uuid.uuid4())
                event(operation="agent_interrupt", op_id=op)
                if call("agent_interrupt", op_id=op)["status"] not in (0, 1):
                    raise RuntimeError("Stop not confirmed")
                if not wait_for(lambda: row().get("last_turn_outcome") in ("interrupted", "cancelled"), 25):
                    raise RuntimeError("Provider interruption outcome unverified")
                prompt = "Reply with only " + nonce + ". Do not use tools."
                send(prompt)
                await_turn(args.target, sid, prompt, nonce)
        event(result="PASS")
    finally:
        with suppress(ProcessLookupError):
            proc.terminate()
        proc.wait(timeout=8)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("target")
    p.add_argument("provider", choices=["codex", "claude"])
    p.add_argument("session")
    p.add_argument("marker", help="Exact initial user message from this dedicated QA conversation")
    p.add_argument("case", choices=["idle", "stop", "queue", "questions"])
    p.add_argument("evidence")
    a = p.parse_args()
    with open(a.evidence, "x", encoding="utf-8") as f:
        run(a, f)
