#!/usr/bin/env python3
"""Install a signed, staged macOS bundle and confirm it from a second paired Mac."""
import argparse
import fcntl
import json
import mmap
import os
from pathlib import Path
import re
import secrets
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time

APP = Path("/Applications/Muster.app")
DAEMON = Path("Contents/MacOS/musterd")
GUI = APP / "Contents/MacOS/Muster"
CLI = APP / "Contents/Helpers/muster"
PLIST = Path("/Library/LaunchAgents/dev.linsheng.musterd.plist")
DOMAIN = f"gui/{os.getuid()}"
JOB = f"{DOMAIN}/dev.linsheng.musterd"


def run(*args, check=True, timeout=8, data=None):
    return subprocess.run(args, input=data, text=True, capture_output=True,
                          timeout=timeout, check=check)


def info(target=None):
    args = ["--target", target] if target else []
    result = run(CLI, *args, "rpc", "--request", "-", "--timeout", "3",
                 data='{"device_info":{}}', timeout=5)
    return json.loads(result.stdout)["response"]["device_info"]


def matches(reply, target, sha):
    short = reply.get("commit", "")
    return (reply.get("device_id") == target and re.fullmatch("[0-9a-f]{7,40}", short)
            and sha.startswith(short))


def wait_for(probe, deadline, description):
    while time.monotonic() < deadline:
        try:
            value = probe()
            if value and time.monotonic() < deadline:
                return value
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired, FileNotFoundError):
            pass
        time.sleep(0.4)
    raise TimeoutError(description)


def job_pid():
    status = run("launchctl", "print", JOB, check=False)
    if status.returncode or not re.search(r"^\s*state = running$", status.stdout, re.M):
        return None
    pid = re.search(r"^\s*pid = (\d+)$", status.stdout, re.M)
    return int(pid[1]) if pid else None


def processes(path):
    lines = run("ps", "-axo", "pid=,comm=").stdout.splitlines()
    return {int(pid) for line in lines if line.strip()
            for pid, _, exe in [line.strip().partition(" ")] if exe.strip() == str(path)}


def stop(deadline):
    old = processes(APP / DAEMON)
    for pid in processes(GUI):
        os.kill(pid, signal.SIGTERM)
    wait_for(lambda: not processes(GUI), deadline, "GUI did not exit")
    run("launchctl", "bootout", JOB, check=False)
    def gone():
        # A job can disappear from the domain before its process exits.
        for pid in old:
            try:
                os.kill(pid, 0)
                return False
            except ProcessLookupError:
                pass
        return (run("launchctl", "print", JOB, check=False).returncode != 0
                and not processes(APP / DAEMON))
    wait_for(gone, deadline, "previous daemon or launch job did not exit")


def gui_is_frontmost():
    # Read AppKit directly. No System Events automation permission is needed.
    try:
        reply = run("/usr/bin/osascript", "-l", "JavaScript", "-e",
                    "ObjC.import('AppKit'); $.NSWorkspace.sharedWorkspace.frontmostApplication.executableURL.path.js",
                    check=False, timeout=2)
        return reply.returncode == 0 and reply.stdout.strip() == str(GUI)
    except (OSError, subprocess.TimeoutExpired):
        return False


def reopen(foreground):
    if foreground:
        run("open", APP)
    elif not processes(GUI):
        # musterd has the same bundle ID. Its ordinary reopen handoff
        # starts the GUI in front and loses the hidden launch options.
        run("open", "-n", "-g", "-j", APP)


def start(deadline, target, sha, foreground):
    run("launchctl", "bootstrap", DOMAIN, PLIST)
    def running():
        pid = job_pid()
        if pid in processes(APP / DAEMON) and matches(info(), target, sha):
            return pid
    pid = wait_for(running, deadline, "replacement daemon not ready")
    reopen(foreground)
    wait_for(lambda: processes(GUI), deadline, "Muster GUI did not start")
    return pid


def stamp(app):
    run("codesign", "--verify", "--deep", "--strict", app, timeout=90)
    run("cmp", PLIST, app / "Contents/Resources/SystemLaunchAgent" / PLIST.name)
    with (app / DAEMON).open("rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as m:
        match = re.search(rb"MUSTER-BUILD-COMMIT:([0-9a-f]{40}(?:-dirty)?)", m)
        if not match:
            raise ValueError("Missing full daemon build stamp")
        return match[1].decode()


def write_record(path, record):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(record))
    tmp.replace(path)


def install(a):
    peer, state = a.peer_id, a.state.absolute()
    if not a.bundle.is_dir() or a.bundle.resolve() == APP:
        raise ValueError("Supply a staged app bundle")
    state.mkdir(mode=0o700)
    lock = os.open(APP.parent, os.O_RDONLY)
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    old_sha = stamp(APP)
    target = info()["device_id"]
    if target == peer:
        raise ValueError("Confirmation requires a different paired device")
    old_pid = job_pid()
    if old_pid not in processes(APP / DAEMON):
        raise RuntimeError("Cannot identify the original running daemon")
    if stamp(a.bundle) != a.commit:
        raise ValueError("Staged daemon does not match the requested commit")
    stage = Path(tempfile.mkdtemp(prefix=".muster-install-", dir=APP.parent))
    candidate, previous = stage / "candidate.app", stage / "previous.app"
    try:
        run("ditto", a.bundle, candidate, timeout=120)
        if stamp(candidate) != a.commit:
            raise ValueError("Copied bundle failed commit verification")
        if a.before_stop:
            run(a.before_stop.resolve(), timeout=120)
        foreground = gui_is_frontmost()
        deadline = time.monotonic() + 60
        try:
            stop(deadline)
            APP.rename(previous)
            candidate.rename(APP)
            pid = start(deadline, target, a.commit, foreground)
            if pid == old_pid:
                raise RuntimeError("Outgoing PID was reused")
            ticket = dict(nonce=secrets.token_hex(24), pid=pid, peer=peer,
                          target=target, commit=a.commit)
            write_record(state / "ready", ticket)
            def confirmed():
                return json.loads((state / "ack").read_text()) == ticket
            wait_for(confirmed, deadline, "paired viewer did not confirm")
            if (job_pid() != pid or pid not in processes(APP / DAEMON)
                    or not processes(GUI) or not matches(info(), target, a.commit)):
                raise RuntimeError("Replacement changed during peer confirmation")
            write_record(state / "success", ticket)
        except BaseException:
            recovery = time.monotonic() + 60
            if previous.exists():
                stop(recovery)
                if APP.exists():
                    APP.rename(stage / "failed.app")
                previous.rename(APP)
                start(recovery, target, old_sha.removesuffix("-dirty"), foreground)
            elif not job_pid():
                stop(recovery)
                start(recovery, target, old_sha.removesuffix("-dirty"), foreground)
            else:
                reopen(foreground)
            raise
    finally:
        # Leave the original bundle available if automatic recovery itself failed.
        if not previous.exists() or (state / "success").exists():
            shutil.rmtree(stage)
        else:
            print(f"Recovery copy: {previous}", file=sys.stderr)
        os.close(lock)
    print(f"Installed {a.commit}; daemon {pid}, GUI and peer RPC verified")


def confirm(a):
    peer = info()["device_id"]
    if peer == a.target_id:
        raise ValueError("Run confirm on the paired viewer")
    def remote(command, data=None):
        return run("ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=3",
                   "--", a.ssh_host, command, data=data, timeout=6).stdout
    state = a.state
    if not state.is_absolute():
        raise ValueError("Supply the target's absolute receipt directory")
    def read_record(name):
        return json.loads(remote("cat " + shlex.quote(str(state / name))))
    deadline = time.monotonic() + 90
    ticket = wait_for(lambda: read_record("ready"), deadline, "no local readiness receipt")
    if (ticket["peer"], ticket["target"], ticket["commit"]) != (peer, a.target_id, a.commit):
        raise ValueError("Unexpected viewer, target or build in readiness receipt")
    wait_for(lambda: matches(info(a.target_id), a.target_id, a.commit), deadline,
             "target commit unreachable over Muster")
    ack = state / "ack"
    temp = shlex.quote(str(state / ("ack-" + secrets.token_hex(12))))
    remote(f"umask 077; cat > {temp} && mv {temp} {shlex.quote(str(ack))}", json.dumps(ticket))
    wait_for(lambda: read_record("success") == ticket, deadline, "target did not accept receipt")
    print(f"Confirmed {a.target_id} at {a.commit} from {peer}")


def main():
    os.environ.pop("MUSTER_DIR", None)
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    apply = modes.add_parser("install", help="Run on the target, using a fresh receipt directory")
    apply.add_argument("bundle", type=Path)
    apply.add_argument("commit")
    apply.add_argument("peer_id")
    apply.add_argument("state", type=Path)
    apply.add_argument("--before-stop", type=Path, help="Target-local idle check")
    check = modes.add_parser("confirm", help="Run on the designated paired viewer")
    check.add_argument("target_id")
    check.add_argument("commit")
    check.add_argument("state", type=Path)
    check.add_argument("ssh_host", help="Target SSH alias for transporting receipts only")
    a = parser.parse_args()
    if not re.fullmatch("[0-9a-f]{40}", a.commit):
        parser.error("Supply the full clean target commit")
    try:
        (install if a.mode == "install" else confirm)(a)
    except subprocess.CalledProcessError as err:
        sys.exit(err.stderr.strip() or str(err))


if __name__ == "__main__":
    main()
