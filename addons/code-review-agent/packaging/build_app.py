#!/usr/bin/env python3
"""Build the review agent as a standalone app with its own Python runtime.

    python3 packaging/build_app.py [--out dist] [--no-codex] [--sign IDENTITY]

The result needs nothing installed on the target machine except, for the
docker sandbox backend, Docker:

    review-agent-<version>-<platform>/
      bin/review-agent        launcher: the bundled Python, isolated (-I)
      python/                 CPython from python-build-standalone, with the
                              review agent, the Claude Agent SDK (which
                              carries the Claude Code CLI) and, unless
                              --no-codex, the Codex SDK and CLI installed
    Review Agent.app          (macOS) the native app (macos/, ADR 0024):
      Contents/MacOS/ReviewAgent        SwiftUI, built here with `swift build`
      Contents/Resources/engine/        the tree above, which the app runs as
                                        `review-agent app --shell`

and a .tar.gz of it next to the folder. The runtime is fetched with uv, which
checks each download against the SHA-256 recorded in uv's own release; the
uv and Python versions are pinned below, so a build is repeatable.

The app is signed ad hoc unless --sign names a Developer ID: then every
binary inside is signed with it, with the hardened runtime and
macos/Bundle/ReviewAgent.entitlements, ready to notarize (see the README).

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
# PYTHONPATH, user site-packages and the current directory out of it, and -B
# keeps it from writing bytecode into the app, which would break its signature.
here=$(cd "$(dirname "$0")" && pwd -P)
exec "$here/../python/bin/python3" -I -B -m review_agent "$@"
"""

MACOS = PROJECT / "macos"
# Mach-O magic numbers: thin 32/64-bit either byte order, and universal.
MACHO = {b"\xfe\xed\xfa\xce", b"\xfe\xed\xfa\xcf", b"\xce\xfa\xed\xfe", b"\xcf\xfa\xed\xfe"}
UNIVERSAL = b"\xca\xfe\xba\xbe"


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


def build(out: Path, *, codex: bool, sign: str | None = None) -> Path:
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
        mac_app(out / f"{APP_NAME}.app", engine=root, version=version, sign=sign)

    archive = out / f"{name}.tar.gz"
    with tarfile.open(archive, "w:gz") as tar:
        tar.add(root, arcname=name)
        if sys.platform == "darwin":
            tar.add(out / f"{APP_NAME}.app", arcname=f"{name}/{APP_NAME}.app")
    print(f"built {archive}")
    return archive


def mac_app(app: Path, *, engine: Path, version: str, sign: str | None) -> None:
    """Review Agent.app: the SwiftUI app with the engine in its resources."""
    if not shutil.which("swift"):
        raise SystemExit("the macOS app needs Swift: install Xcode or the Command Line Tools (xcode-select --install)")
    run("swift", "build", "-c", "release", "--product", "ReviewAgent", "--package-path", MACOS)
    bin_dir = subprocess.run(["swift", "build", "-c", "release", "--package-path", str(MACOS), "--show-bin-path"],
                             check=True, capture_output=True, text=True).stdout.strip()
    if app.exists():
        shutil.rmtree(app)
    contents = app / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    shutil.copy2(Path(bin_dir) / "ReviewAgent", contents / "MacOS" / "ReviewAgent")
    (contents / "Info.plist").write_text((MACOS / "Bundle" / "Info.plist").read_text().replace("__VERSION__", version))
    resources = contents / "Resources"
    shutil.copytree(engine, resources / "engine", symlinks=True)
    for strings in (MACOS / "Bundle").glob("*.lproj"):
        shutil.copytree(strings, resources / strings.name)
    sign_app(app, sign)
    run("plutil", "-lint", contents / "Info.plist")
    # Verified after a run: the engine must not write into the signed app.
    run(resources / "engine" / "bin" / "review-agent", "--help", stdout=subprocess.DEVNULL)
    run("codesign", "--verify", "--strict", "--verbose=1", app)


def sign_app(app: Path, identity: str | None) -> None:
    """Ad hoc, or with a Developer ID: then each binary inside first, deepest first."""
    if identity is None:
        run("codesign", "--force", "--sign", "-", app)
        return
    flags = ["--force", "--timestamp", "--options", "runtime", "--entitlements",
             str(MACOS / "Bundle" / "ReviewAgent.entitlements"), "--sign", identity]
    inner = [p for p in (app / "Contents" / "Resources" / "engine").rglob("*")
             if p.is_file() and not p.is_symlink() and is_macho(p)]
    for path in sorted(inner, key=lambda p: len(p.parts), reverse=True):
        run("codesign", *flags, path, stdout=subprocess.DEVNULL)
    run("codesign", *flags, app / "Contents" / "MacOS" / "ReviewAgent")
    run("codesign", *flags, app)


def is_macho(path: Path) -> bool:
    with path.open("rb") as fh:
        head = fh.read(8)
    if head[:4] in MACHO:
        return True
    # A universal binary; Java class files share the magic but have a large second word.
    return head[:4] == UNIVERSAL and 0 < int.from_bytes(head[4:8], "big") < 20


def smoke_test(root: Path, *, codex: bool) -> None:
    """The launcher starts, and the package data and SDKs are importable."""
    run(root / "bin" / "review-agent", "--help", stdout=subprocess.DEVNULL)
    modules = "review_agent, claude_agent_sdk" + (", openai_codex" if codex else "")
    check = (f"import {modules}\n"
             "from importlib import resources\n"
             "pkg = resources.files('review_agent')\n"
             "assert pkg.joinpath('web/index.html').is_file()\n"
             "assert pkg.joinpath('review_kit/.claude-plugin/plugin.json').is_file()\n"
             "assert pkg.joinpath('review_kit/skills/correctness-review/SKILL.md').is_file()\n"
             "assert pkg.joinpath('review_kit/rules/java.md').is_file()\n")
    run(root / "python" / "bin" / "python3", "-I", "-c", check, cwd=root)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--out", type=Path, default=PROJECT / "dist", help="output directory (default ./dist)")
    ap.add_argument("--no-codex", action="store_true", help="leave out the Codex SDK and CLI (Claude only)")
    ap.add_argument("--sign", metavar="IDENTITY",
                    help="macOS: sign the app with this Developer ID instead of ad hoc, ready to notarize")
    args = ap.parse_args()
    build(args.out.resolve(), codex=not args.no_codex, sign=args.sign)


if __name__ == "__main__":
    main()
