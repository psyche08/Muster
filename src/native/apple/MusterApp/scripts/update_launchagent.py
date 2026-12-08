"""Reconcile the macOS system LaunchAgent after an attended bundle exchange."""
import argparse
import os
import re
import subprocess
import sys
import time

LABEL = "dev.linsheng.musterd"
DOMAIN = f"gui/{os.getuid()}"
SERVICE = f"{DOMAIN}/{LABEL}"
PLIST = f"/Library/LaunchAgents/{LABEL}.plist"


def launchctl(*args):
    return subprocess.run(["/bin/launchctl", *args], text=True, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, timeout=10)


def job():
    result = launchctl("print", SERVICE)
    if result.returncode:
        if "Could not find service" in result.stdout:
            return None
        raise RuntimeError(f"launchctl print failed ({result.returncode}): {result.stdout.strip()}")
    # Nested resource coalitions also have a state. Only read the job's own fields.
    fields = dict(re.findall(r"^\t(path|state|pid) = (.+)$", result.stdout, re.MULTILINE))
    if "state" not in fields:
        raise RuntimeError("launchctl print did not report the job state")
    return fields


def restore(old_pid, timeout=60):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        current = job()
        if current is None:
            action = ("bootstrap", DOMAIN, PLIST)
            observation = "absent"
        else:
            state = current["state"]
            pid = int(current.get("pid", 0))
            observation = f"{state} pid={pid}"
            action = None
            if pid != old_pid or not pid:
                if current.get("path") != PLIST:
                    raise RuntimeError("unexpected launchd job origin: " + str(current.get("path")))
                if state == "running" and pid > 0:
                    print(f"system LaunchAgent running: pid={pid} (previous={old_pid})", flush=True)
                    return
                if state in ("not running", "waiting"):
                    action = ("kickstart", SERVICE)
        if observation != last:
            print(f"launchd: {observation}", flush=True)
            last = observation
        if action:
            result = launchctl(*action)
            print(f"launchctl {action[0]}: exit={result.returncode} {result.stdout.strip()}", flush=True)
        time.sleep(1)
    raise RuntimeError(f"timed out restoring {SERVICE}; last observed {last}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("current-pid")
    commands.add_parser("restore").add_argument("old_pid", type=int)
    args = parser.parse_args()
    if args.command == "current-pid":
        print((job() or {}).get("pid", 0))
    elif args.old_pid >= 0:
        restore(args.old_pid)
    else:
        parser.error("old PID must be nonnegative")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, ValueError, OSError, subprocess.TimeoutExpired) as error:
        sys.exit(str(error))
