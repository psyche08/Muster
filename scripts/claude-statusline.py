#!/usr/bin/env python3
"""Pipe Claude Code statusLine JSON through this before the existing command.

Only the two subscription window values are persisted. Do not log stdin.
"""
import json
import os
from pathlib import Path
import sys
import tempfile


def collect(data, directory):
    payload = json.loads(data)
    rates = payload.get("rate_limits") or {}
    result = {}
    for name in ("five_hour", "seven_day"):
        window = rates.get(name)
        if not isinstance(window, dict):
            continue
        used, reset = window.get("used_percentage"), window.get("resets_at")
        if type(used) in (int, float) and type(reset) is int and 0 <= used <= 100:
            result[name] = {"used_percentage": used, "resets_at": reset}
    path = directory / "muster-rate-limits.json"
    if not result:
        path.unlink(missing_ok=True)
        return
    with tempfile.NamedTemporaryFile(mode="w", dir=directory, delete=False) as stream:
        json.dump(result, stream, allow_nan=False)
    try:
        os.replace(stream.name, path)
    finally:
        Path(stream.name).unlink(missing_ok=True)


if __name__ == "__main__":
    data = sys.stdin.buffer.read()
    try:
        collect(data, Path.home() / ".claude")
    except (ValueError, AttributeError, TypeError, OSError, RecursionError):
        pass
    sys.stdout.buffer.write(data)
