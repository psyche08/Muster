"""Live progress of a round or of an answered message, for the app.

Each round (and each answer) appends to `activity.jsonl` in its log
directory: one JSON object per line with the time, the engine, a kind
(`stage`, `tool`, `text`, `error`) and a short text. The app reads the file
from a byte offset, so it can follow a running round without a database
write per tool call.
"""

from __future__ import annotations

import json
from datetime import datetime
from pathlib import Path
from typing import Any

MAX_TEXT = 600


class Activity:
    def __init__(self, path: Path | None) -> None:
        self.path = path

    def __call__(self, engine: str, kind: str, text: str) -> None:
        if self.path is None:
            return
        text = " ".join(str(text).split())
        # Local time: the app shows it as it is.
        entry = {"t": datetime.now().astimezone().strftime("%H:%M:%S"), "engine": engine, "kind": kind,
                 "text": text if len(text) <= MAX_TEXT else text[: MAX_TEXT - 1] + "…"}
        with self.path.open("a") as fh:
            fh.write(json.dumps(entry, ensure_ascii=False) + "\n")


def read_activity(path: Path, offset: int = 0, limit: int = 500) -> tuple[list[dict[str, Any]], int]:
    """Entries after byte offset, and the offset to continue from."""
    if not path.is_file():
        return [], offset
    entries: list[dict[str, Any]] = []
    with path.open("rb") as fh:
        fh.seek(offset)
        while len(entries) < limit:
            line = fh.readline()
            if not line.endswith(b"\n"):  # nothing more, or a line still being written
                break
            offset = fh.tell()
            try:
                entries.append(json.loads(line))
            except json.JSONDecodeError:
                continue
    return entries, offset
