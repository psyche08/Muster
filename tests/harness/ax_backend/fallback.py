#!/usr/bin/env python3
"""Runs the fallback from Cua to the native backend on the AppKit fixture.

`fallback.py <AXFixture.app>`: the Rust test makes Cua's read fail and panic,
and this judges by the fixture that each native press landed once.
"""

import os
import pathlib
import subprocess
import sys
import tempfile
import types

import run

RUST = run.HERE.parents[2] / "src/muster"
TEST = "a_failed_capture_of_a_real_window_still_reads_and_writes"


def main():
    if run.locked():
        sys.exit("unlock the screen first")
    options = types.SimpleNamespace(native=str(pathlib.Path(sys.argv[1]).resolve(strict=True)))
    with tempfile.TemporaryDirectory(prefix="ax-backend-", ignore_cleanup_errors=True) as scratch:
        fixture = run.Fixture("native", options, 5, scratch)
        try:
            command = ["cargo", "test", "-q", "-p", "muster-platform", "--lib", TEST, "--", "--ignored"]
            environment = {**os.environ, "AX_FIXTURE_PID": str(fixture.pid)}
            tested = subprocess.run(command, cwd=RUST, env=environment)
            fixture.wait(lambda: fixture.state().get("name") == "fallback")
            clicks, name = fixture.count("click", "increment"), fixture.state().get("name")
        finally:
            fixture.quit()
    passed = tested.returncode == 0 and clicks == 2 and name == "fallback"
    print(f"fallback: {'PASS' if passed else 'FAIL'} clicks={clicks} name={name!r}")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
