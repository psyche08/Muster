#!/usr/bin/env python3
"""Copy one chosen image into the current session workspace (ADR 0029)."""
import argparse
import hashlib
import os
from pathlib import Path
import tempfile


def export(source: Path, workspace: Path) -> Path:
    source = source.absolute()
    suffix = source.suffix.lower()
    if suffix not in {".png", ".jpg", ".jpeg", ".gif", ".webp"} or not source.is_file():
        raise ValueError("Choose a local PNG, JPEG, GIF or WebP file")
    with source.open("rb") as image:
        data = image.read(512 * 1024 + 1)
    if not data or len(data) > 512 * 1024:
        raise ValueError("Session file previews must fit in 512 KiB")
    folder = workspace.resolve(strict=True)
    for name in ("build", "muster-previews"):
        folder = folder / name
        folder.mkdir(mode=0o700, exist_ok=True)
        if folder.is_symlink() or not folder.is_dir():
            raise ValueError("Choose a workspace with a local preview directory")
    key = hashlib.sha256(str(source).encode()).hexdigest()
    target = folder / (key + suffix)
    with tempfile.NamedTemporaryFile(dir=folder, delete=False) as tmp:
        tmp.write(data)
    try:
        os.replace(tmp.name, target)
    finally:
        Path(tmp.name).unlink(missing_ok=True)
    return target


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    args = parser.parse_args()
    print(export(args.image, Path.cwd()))
