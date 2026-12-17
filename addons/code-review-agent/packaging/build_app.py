#!/usr/bin/env python3
"""Build the review agent as a standalone app with its own Python runtime.

    python3 packaging/build_app.py [--out dist] [--no-codex]

The result needs nothing installed on the target machine except, for the
docker sandbox backend, Docker:

    review-agent-<version>-<platform>/
      bin/review-agent        launcher: the bundled Python, isolated (-I)
      python/                 CPython from python-build-standalone, with the
                              review agent, the Claude Agent SDK (which
                              carries the Claude Code CLI) and, unless
                              --no-codex, the Codex SDK and CLI installed
    Review Agent.app          (macOS) opens the local web UI; same tree inside

and a .tar.gz of it next to the folder. The runtime is fetched with uv, which
checks each download against the SHA-256 recorded in uv's own release; the
uv and Python versions are pinned below, so a build is repeatable. The
bundled binaries are not code-signed (see the README).

This app is built and released on its own: no Muster package contains it.
"""

from __future__ import annotations

import argparse
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path

UV_VERSION = "0.11.32"
PYTHON_VERSION = "3.13.14"
PROJECT = Path(__file__).resolve().parents[1]
APP_NAME = "Review Agent"

LAUNCHER = """#!/bin/sh
# Runs the review agent with the Python bundled next to this script; -I keeps
# PYTHONPATH, user site-packages and the current directory out of it.
here=$(cd "$(dirname "$0")" && pwd -P)
exec "$here/../python/bin/python3" -I -m review_agent "$@"
"""

# The macOS app opens the web UI. Started from Finder it has no terminal and
# no working directory, so the config comes from a fixed place and the output
# goes to a log; a failure is shown in a dialog.
MAC_LAUNCHER = """#!/bin/sh
here=$(cd "$(dirname "$0")" && pwd -P)
export REVIEW_AGENT_CONFIG="${REVIEW_AGENT_CONFIG:-$HOME/.config/review-agent/review-agent.toml}"
log="$HOME/Library/Logs/review-agent.log"
mkdir -p "$(dirname "$log")"
"$here/../Resources/review-agent/bin/review-agent" app "$@" >>"$log" 2>&1 || {
  tail -n 5 "$log" | /usr/bin/osascript -e 'on run' -e 'set msg to do shell script "cat"' \\
    -e 'display alert "Review Agent stopped" message msg & return & "Log: ~/Library/Logs/review-agent.log"' \\
    -e 'end run' >/dev/null 2>&1
  exit 1
}
"""

INFO_PLIST = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>{name}</string>
  <key>CFBundleDisplayName</key><string>{name}</string>
  <key>CFBundleIdentifier</key><string>dev.muster.review-agent</string>
  <key>CFBundleVersion</key><string>{version}</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleExecutable</key><string>review-agent-app</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
"""


def run(*cmd: str | Path, **kw) -> None:
    print("+", " ".join(str(c) for c in cmd), flush=True)
    subprocess.run([str(c) for c in cmd], check=True, **kw)


def uv(work: Path) -> str:
    """A uv of the pinned version: the one on PATH if it matches, else one installed into work."""
    found = shutil.which("uv")
    if found and subprocess.run([found, "--version"], capture_output=True, text=True).stdout.split()[1:2] == [
            UV_VERSION]:
        return found
    run(sys.executable, "-m", "venv", work / "uv")
    run(work / "uv" / "bin" / "python", "-m", "pip", "install", "--quiet", f"uv=={UV_VERSION}")
    return str(work / "uv" / "bin" / "uv")


def fetch_runtime(target: Path, work: Path) -> None:
    # --no-bin: do not put a python3 on the build machine's PATH.
    run(uv(work), "python", "install", PYTHON_VERSION, "--install-dir", work / "python", "--no-bin")
    [installed] = [p for p in (work / "python").glob(f"cpython-{PYTHON_VERSION}-*") if not p.is_symlink()]
    shutil.copytree(installed, target, symlinks=True)
    # The copy is this app's private runtime, so pip may install into it.
    for marker in target.glob("lib/python3*/EXTERNALLY-MANAGED"):
        marker.unlink()


def platform_tag() -> str:
    system = {"darwin": "macos", "linux": "linux"}.get(sys.platform)
    if system is None:
        raise SystemExit(f"unsupported build platform {sys.platform}; build on macOS or Linux")
    machine = platform.machine().lower()
    return f"{system}-{ {'aarch64': 'arm64', 'amd64': 'x86_64'}.get(machine, machine) }"


def build(out: Path, *, codex: bool) -> Path:
    version = tomllib.loads((PROJECT / "pyproject.toml").read_text())["project"]["version"]
    name = f"review-agent-{version}-{platform_tag()}"
    root = out / name
    if root.exists():
        shutil.rmtree(root)
    root.mkdir(parents=True)

    with tempfile.TemporaryDirectory(prefix="review-agent-build-") as work:
        fetch_runtime(root / "python", Path(work))
    python = root / "python" / "bin" / "python3"
    run(python, "-I", "-m", "pip", "install", "--quiet", "--no-cache-dir", "--no-warn-script-location",
        "--disable-pip-version-check", "--root-user-action=ignore",
        f"{PROJECT}[codex]" if codex else str(PROJECT))
    launcher = root / "bin" / "review-agent"
    launcher.parent.mkdir()
    launcher.write_text(LAUNCHER)
    launcher.chmod(0o755)
    smoke_test(root, codex=codex)

    if sys.platform == "darwin":
        app = out / f"{APP_NAME}.app"
        if app.exists():
            shutil.rmtree(app)
        (app / "Contents" / "MacOS").mkdir(parents=True)
        (app / "Contents" / "Info.plist").write_text(INFO_PLIST.format(name=APP_NAME, version=version))
        exe = app / "Contents" / "MacOS" / "review-agent-app"
        exe.write_text(MAC_LAUNCHER)
        exe.chmod(0o755)
        shutil.copytree(root, app / "Contents" / "Resources" / "review-agent", symlinks=True)

    archive = out / f"{name}.tar.gz"
    with tarfile.open(archive, "w:gz") as tar:
        tar.add(root, arcname=name)
        if sys.platform == "darwin":
            tar.add(out / f"{APP_NAME}.app", arcname=f"{name}/{APP_NAME}.app")
    print(f"built {archive}")
    return archive


def smoke_test(root: Path, *, codex: bool) -> None:
    """The launcher starts, and the package data and SDKs are importable."""
    run(root / "bin" / "review-agent", "--help", stdout=subprocess.DEVNULL)
    modules = "review_agent, claude_agent_sdk" + (", openai_codex" if codex else "")
    check = (f"import {modules}\n"
             "from importlib import resources\n"
             "pkg = resources.files('review_agent')\n"
             "assert pkg.joinpath('web/index.html').is_file()\n"
             "assert pkg.joinpath('review_kit/.claude-plugin/plugin.json').is_file()\n"
             "assert pkg.joinpath('review_kit/skills/correctness-review/SKILL.md').is_file()\n")
    run(root / "python" / "bin" / "python3", "-I", "-c", check, cwd=root)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--out", type=Path, default=PROJECT / "dist", help="output directory (default ./dist)")
    ap.add_argument("--no-codex", action="store_true", help="leave out the Codex SDK and CLI (Claude only)")
    args = ap.parse_args()
    build(args.out.resolve(), codex=not args.no_codex)


if __name__ == "__main__":
    main()
