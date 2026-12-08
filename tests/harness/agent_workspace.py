"""Prepare on the host; run from a paired Mac viewer. See README.md."""
import argparse
import json
import subprocess
import tempfile
import time
import uuid
from pathlib import Path, PurePosixPath, PureWindowsPath

CLI = "/Applications/Muster.app/Contents/Helpers/muster"


def rpc(target, operation, body):
    args = [CLI, "--target", target, "rpc", "--request", "-", "--timeout", "40"]
    result = subprocess.run(args, input=json.dumps({operation: body}), text=True,
                            capture_output=True, timeout=48, check=False)
    if result.returncode:
        raise RuntimeError(f"{operation}: {result.stderr.strip() or result.stdout.strip()}")
    response = json.loads(result.stdout)["response"]
    return next(iter(response.values()))


def require(condition, message):
    if not condition:
        raise RuntimeError(message)
    print(message, flush=True)


def prepare(parent):
    root = Path(tempfile.mkdtemp(prefix="muster-agent-qa-", dir=parent)).resolve()
    marker = root.name
    (root / "sample.txt").write_text(marker + "\n", encoding="utf-8")
    git = ["git", "-C", str(root), "-c", "user.name=Example", "-c",
           "user.email=qa@example.invalid", "-c", "commit.gpgsign=false",
           "-c", "core.hooksPath=/dev/null"]
    for args in (["init", "-q"], ["add", "sample.txt"], ["commit", "-qm", marker]):
        subprocess.run(git + args, check=True)
    head = subprocess.check_output(git + ["rev-parse", "HEAD"], text=True).strip()
    print(json.dumps({"directory": str(root), "commit": head, "marker": marker}))


def host_path(platform, value):
    if platform != "windows":
        return PurePosixPath(value)
    # Rust canonicalizes Windows workspace paths to extended-length form.
    path = PureWindowsPath(value)
    if path.drive.upper().startswith("\\\\?\\UNC\\"):
        return PureWindowsPath("\\\\" + path.drive[8:], *path.parts[1:])
    if len(path.drive) == 6 and path.drive.startswith("\\\\?\\") and path.drive.endswith(":"):
        return PureWindowsPath(path.drive[4:] + "\\", *path.parts[1:])
    return path


def fixture_path(host, data):
    directory = host_path(host["platform"], data["directory"])
    if (not directory.is_absolute() or directory.name != data["marker"]
            or not directory.name.startswith("muster-agent-qa-") or ".." in directory.parts):
        raise ValueError("Expected a dedicated absolute QA fixture on the host")
    return directory


def verify_workspace(target, sid, data):
    marker = data["marker"]
    entries = rpc(target, "agent_files", {"session": sid})["entries"]
    require(any(e["name"] == "sample.txt" and not e["dir"] for e in entries), "Directory listing")
    result = rpc(target, "agent_file", {"session": sid, "path": "sample.txt", "max_bytes": 256})
    raw = result["content"]
    if isinstance(raw, str):
        import base64
        raw = base64.b64decode(raw, validate=True)
    require(bytes(raw) == (marker + "\n").encode(), "Exact file bytes")
    log = rpc(target, "agent_git", {"session": sid, "limit": 1})["commits"]
    require(log and (log[0]["hash"], log[0]["subject"]) == (data["commit"], marker), "Exact commit")
    change = rpc(target, "agent_git", {"session": sid, "diff_commit": data["commit"]})
    require("+" + marker in change["diff"].splitlines(), "Fixture diff")


def run(target, fixture, evidence):
    data = json.loads(fixture.read_text())
    root, marker = data["directory"], data["marker"]
    host = rpc(target, "device_info", {})
    directory = fixture_path(host, data)
    record = {"target": host["device_id"], "build": host["commit"], "fixture": data}
    # Reserve the report before the first mutation. Keep IDs even on failure.
    with evidence.open("x", encoding="utf-8") as out:
        def record_event(**fields):
            print(json.dumps(fields), file=out, flush=True)
        record_event(**record)
        op = str(uuid.uuid4())
        record_event(create_operation=op)
        created = rpc(target, "orca_create", dict(op_id=op, agent="codex-cli", directory=root))
        if created["status"] not in (0, 1) or not created.get("result_id"):
            raise RuntimeError(f"Unconfirmed CLI session creation: {created}")
        sid = created["result_id"]
        record_event(session=sid)
        rows = rpc(target, "agent_list", {"provider": "codex-cli", "limit": 500})["sessions"]
        require(any(r["id"] == sid and directory == host_path(host["platform"], r["cwd"]) for r in rows), "Owned session matches fixture")
        nonce = "QA-" + uuid.uuid4().hex[:12]
        turn = dict(session=sid, op_id=str(uuid.uuid4()), text="Reply with only " + nonce + ". Do not use tools.")
        record_event(send_operation=turn["op_id"], expected_reply=nonce)
        result = rpc(target, "agent_send", turn)
        require(result["status"] in (0, 1), "Send accepted")
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            msgs = rpc(target, "agent_messages", {"session": sid, "tail": 20})["messages"]
            if any(m.get("role") == "assistant" and m["text"].strip() == nonce for m in msgs):
                break
            time.sleep(1)
        else:
            raise RuntimeError("Provider reply missing")
        require(sum(m.get("role") == "user" and nonce in m["text"] for m in msgs) == 1,
                "One user turn and exact provider reply")
        require(rpc(target, "agent_send_status", turn)["status"] in (0, 1), "Operation receipt")
        verify_workspace(target, sid, data)
        record_event(result="pass")
        print("Same-session E2E passed:", sid)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="operation", required=True)
    prepare_cmd = sub.add_parser("prepare")
    prepare_cmd.add_argument("parent", type=Path)
    run_cmd = sub.add_parser("run")
    run_cmd.add_argument("target")
    run_cmd.add_argument("fixture", type=Path)
    run_cmd.add_argument("evidence", type=Path)
    verify = sub.add_parser("verify-existing", help="Read-only verification of a recorded session")
    verify.add_argument("target")
    verify.add_argument("evidence", type=Path)
    args = parser.parse_args()
    if args.operation == "prepare":
        prepare(args.parent)
    elif args.operation == "verify-existing":
        records = [json.loads(line) for line in args.evidence.read_text().splitlines()]
        header = records[0]
        require(rpc(args.target, "device_info", {})["device_id"] == header["target"], "Same host")
        sid = next(row["session"] for row in records if "session" in row)
        nonce = next(row["expected_reply"] for row in records if "expected_reply" in row)
        rows = rpc(args.target, "agent_messages", {"session": sid, "tail": 40})["messages"]
        require(any(row.get("role") == "assistant" and row["text"].strip() == nonce for row in rows),
                "Original provider reply survives")
        verify_workspace(args.target, sid, header["fixture"])
    else:
        run(args.target, args.fixture, args.evidence)
