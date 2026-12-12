#!/usr/bin/env python3
"""Manage only Muster's Claude Desktop permission hook in one explicit scope."""

import argparse
import json
import os
from pathlib import Path
import stat
import tempfile

COMMAND = "exec /Applications/Muster.app/Contents/MacOS/musterd --claude-permission-hook"
ENTRY = {"hooks": [{"type": "command", "command": COMMAND, "timeout": 260}]}
EVENT = "PermissionRequest"


def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("Duplicate settings key")
        result[key] = value
    return result


def load(path):
    if path.parent.is_symlink() or path.is_symlink():
        raise ValueError("Refusing a linked settings path")
    if not path.exists():
        return None
    info = path.stat()
    if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_nlink != 1:
        raise ValueError("Expected a user-owned regular settings file")
    return path.read_bytes()


def apply(path, action):
    initial = load(path)
    settings = json.loads(initial, object_pairs_hook=unique) if initial is not None else {}
    if not isinstance(settings, dict) or not isinstance(settings.get("hooks", {}), dict):
        raise ValueError("Unexpected settings structure")
    hooks = settings.setdefault("hooks", {})
    entries = hooks.setdefault(EVENT, [])
    if not isinstance(entries, list) or any(not isinstance(e, dict) for e in entries):
        raise ValueError("Unexpected PermissionRequest structure")
    if any("--claude-permission-hook" in json.dumps(e) and e != ENTRY for e in entries):
        raise ValueError("A customized Muster hook exists. Review it in Claude settings")
    active = ENTRY in entries
    if action == "status":
        return "configured" if active else "absent"
    if action == "enable" and settings.get("disableAllHooks"):
        raise ValueError("Hooks are disabled in this scope")
    if action == "enable" and not active:
        entries.append(ENTRY)
    elif action == "disable" and active:
        hooks[EVENT] = [e for e in entries if e != ENTRY]
        if not hooks[EVENT]:
            del hooks[EVENT]
        if not hooks:
            del settings["hooks"]
    else:
        return "unchanged"
    encoded = (json.dumps(settings, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode()
    path.parent.mkdir(mode=0o700, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        tmp.write(encoded)
        tmp.flush()
        os.fsync(tmp.fileno())
    temp = Path(tmp.name)
    try:
        if load(path) != initial:
            raise ValueError("Settings changed during update")
        if initial is None:
            os.link(temp, path)
        else:
            os.replace(temp, path)
    finally:
        temp.unlink(missing_ok=True)
    return "configured" if action == "enable" else "removed"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    scope = parser.add_mutually_exclusive_group(required=True)
    scope.add_argument("--project", type=Path)
    scope.add_argument("--user", action="store_true")
    parser.add_argument("action", choices=("status", "enable", "disable"))
    args = parser.parse_args()
    if args.user:
        path = Path.home() / ".claude/settings.json"
    else:
        root = args.project.resolve(strict=True)
        if not root.is_dir():
            parser.error("Choose a project directory")
        path = root / ".claude/settings.local.json"
    try:
        print(apply(path, args.action))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
