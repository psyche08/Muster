"""Exercise native desktop creation, navigation and delivery from a paired viewer."""
import argparse
import json
import time
import uuid
from pathlib import Path

from agent_workspace import rpc


def messages(host, sid):
    return rpc(host, "agent_messages", {"session": sid, "tail": 40})["messages"]


def await_turn(host, sid, prompt, token):
    end = time.monotonic() + 90
    while time.monotonic() < end:
        rows = messages(host, sid)
        users = [m for m in rows if m.get("role") == "user" and prompt == m.get("text", "").strip()]
        if len(users) > 1:
            raise RuntimeError("Duplicate native user turn")
        if users and any(m.get("role") == "assistant" and m["text"].strip() == token for m in rows):
            return
        time.sleep(1)
    raise RuntimeError("Native provider transcript did not confirm exact user and assistant turns")


def run(host, provider, fixture, evidence, project):
    spec = json.loads(fixture.read_text())
    directory = spec["directory"]
    if Path(directory).name != spec["marker"] or not spec["marker"].startswith("muster-agent-qa-"):
        raise ValueError("Expected dedicated QA fixture")
    if project:
        if not Path(project).is_absolute():
            raise ValueError("Expected an absolute registered project path on the host")
        directory = project
    with evidence.open("x") as output:
        def event(**kwargs):
            print(json.dumps(kwargs), file=output, flush=True)
            print(json.dumps(kwargs), flush=True)

        identity = rpc(host, "device_info", {})
        event(target=identity["device_id"], commit=identity["commit"], provider=provider, directory=directory)
        ids = []
        for label in ["A", "B"]:
            token = f"QA-{label}-{uuid.uuid4().hex[:10]}"
            prompt = f"Reply with only {token}. Do not use tools."
            request = dict(op_id=str(uuid.uuid4()), provider=provider, directory=directory, prompt=prompt)
            event(case="create-" + label, operation=request["op_id"], marker=token)
            result = rpc(host, "agent_native_create", request)
            if result["status"] != 0 or not result.get("result_id"):
                raise RuntimeError(f"Unconfirmed creation: {result}")
            sid = result["result_id"]
            event(session=sid)
            rows = rpc(host, "agent_list", {"provider": provider, "limit": 500})["sessions"]
            if not any(r["id"] == sid and r["cwd"] == directory and r["provider"] == provider for r in rows):
                raise RuntimeError("Cannot verify native test-session binding")
            if sid in ids:
                raise RuntimeError("Independent native session IDs required")
            ids.append(sid)
            await_turn(host, sid, prompt, token)
            event(case="create-" + label, result="pass")
        # B was created last. The send must reach A even when B is displayed.
        token = "QA-return-" + uuid.uuid4().hex[:10]
        prompt = f"Reply with only {token}. Do not use tools."
        request = dict(op_id=str(uuid.uuid4()), session=ids[0], text=prompt)
        event(case="return-to-A", operation=request["op_id"], marker=token)
        result = rpc(host, "agent_send", request)
        if result["status"] not in (0, 1):
            raise RuntimeError(f"Unconfirmed send: {result}")
        await_turn(host, ids[0], prompt, token)
        if rpc(host, "agent_send_status", request)["status"] not in (0, 1):
            raise RuntimeError("Unconfirmed delivery status")
        if any(token in m.get("text", "") for m in messages(host, ids[1])):
            raise RuntimeError("Cross-session delivery")
        event(case="return-to-A", result="pass", sessions=ids)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("target")
    p.add_argument("provider", choices=["codex", "claude"])
    p.add_argument("fixture", type=Path)
    p.add_argument("evidence", type=Path)
    p.add_argument("--registered-project", help="Existing native app project for new text-only QA conversations")
    a = p.parse_args()
    run(a.target, a.provider, a.fixture, a.evidence, a.registered_project)
