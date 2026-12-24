"""What a Claude desktop session did in a turn, copied from its own record.

Claude Code writes every session to <projects>/<folder>/<session>.jsonl, and
its subagents to <session>/subagents/. While a turn runs, a Mirror reads what
was added there and passes it on the way the Agent SDK runner does: tool calls
and text to the progress view and the round's transcript, opened files to
Coverage, and tokens to the meter.

The format is Claude Code's own and may change. So nothing here fails a step:
an unknown line is skipped, and a session without a readable record counts as
not watched.
"""

from __future__ import annotations

import json
import logging
import re
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from .runner import AgentRequest, describe_tool

log = logging.getLogger(__name__)

# The line numbers Read puts before each line.
_NUMBERED = re.compile(r"^\s*\d+\t", re.MULTILINE)
# The app's own bookkeeping, not part of the review.
IGNORED = ("mcp__ccd_",)
TOKENS = {"input_tokens": "input_tokens", "cache_read_input_tokens": "cached_input_tokens",
          "cache_creation_input_tokens": "cache_write_tokens", "output_tokens": "output_tokens"}


def is_archived(projects: Path, session: str) -> bool:
    """Whether the app marked the session's record as archived."""
    for mark in projects.glob(f"*/{session}/archived.json"):
        try:
            if json.loads(mark.read_text(encoding="utf-8")).get("archived") is True:
                return True
        except (OSError, ValueError, AttributeError):
            continue
    return False


@dataclass
class _Call:
    name: str
    input: dict[str, Any]
    cwd: str


@dataclass
class Mirror:
    projects: Path
    session: str
    offsets: dict[Path, int] = field(default_factory=dict)
    seen: bool = False
    _calls: dict[str, _Call] = field(default_factory=dict)
    _done: set[str] = field(default_factory=set)
    _usage: dict[str, tuple[str, dict[str, int]]] = field(default_factory=dict)

    def files(self) -> list[tuple[Path, str | None]]:
        """The session's record and its subagents', each with the subagent's name."""
        try:
            mains = sorted(self.projects.glob(f"*/{self.session}.jsonl"))
            return [(m, None) for m in mains] + [
                (s, s.stem.removeprefix("agent-")) for m in mains
                for s in sorted((m.parent / self.session / "subagents").glob("*.jsonl"))]
        except OSError:
            return []

    def skip(self) -> None:
        """Leave out what earlier turns wrote."""
        for path, _ in self.files():
            try:
                self.offsets[path] = path.stat().st_size
            except OSError:
                continue

    def poll(self, req: AgentRequest) -> None:
        """Pass on what was written since the last call."""
        for path, subagent in self.files():
            try:
                with path.open("rb") as fh:
                    fh.seek(self.offsets.get(path, 0))
                    data = fh.read()
            except OSError as exc:
                log.warning("could not read %s: %s", path, exc)
                continue
            end = data.rfind(b"\n") + 1   # the last line may still be being written
            self.offsets[path] = self.offsets.get(path, 0) + end
            for line in data[:end].splitlines():
                try:
                    self._line(json.loads(line), subagent, req)
                except (ValueError, TypeError, AttributeError, KeyError) as exc:
                    log.debug("skipped a line of %s: %s", path, exc)

    @property
    def settled(self) -> bool:
        """Every tool call read so far has its result."""
        return self.seen and self._calls.keys() <= self._done

    def _line(self, record: dict[str, Any], subagent: str | None, req: AgentRequest) -> None:
        message = record.get("message")
        if record.get("type") not in ("assistant", "user") or not isinstance(message, dict):
            return
        content = message.get("content")
        blocks = [b for b in content if isinstance(b, dict)] if isinstance(content, list) else []
        if record["type"] == "user":
            for block in blocks:
                if block.get("type") == "tool_result":
                    self._result(str(block.get("tool_use_id")), block, req)
            return
        self.seen = True
        if isinstance(message.get("usage"), dict) and message.get("id"):
            # One message spans several lines, each with the count so far.
            self._usage[message["id"]] = (str(message.get("model") or ""), {
                ours: int(message["usage"].get(theirs) or 0) for theirs, ours in TOKENS.items()})
        for block in blocks:
            if block.get("type") == "text" and str(block.get("text") or "").strip():
                if subagent is None:
                    req.log("claude", "text", block["text"])
            elif block.get("type") == "tool_use" and not str(block.get("name")).startswith(IGNORED):
                if block["id"] in self._calls:
                    continue
                args = block.get("input") if isinstance(block.get("input"), dict) else {}
                self._calls[block["id"]] = _Call(block["name"], args, str(record.get("cwd") or req.cwd))
                req.log("claude", "tool", describe_tool(block["name"], args))
                if req.transcript_path:
                    with req.transcript_path.open("a") as fh:
                        fh.write(json.dumps({"tool": block["name"], "input": args, "subagent": subagent}) + "\n")

    def _result(self, call_id: str, block: dict[str, Any], req: AgentRequest) -> None:
        call = self._calls.get(call_id)
        if call is None or call_id in self._done:
            return
        self._done.add(call_id)
        coverage = req.coverage
        if coverage is None:
            return
        if call.name == "Read" and not block.get("is_error"):
            path = str(call.input.get("file_path") or "")
            coverage.opened(path, cwd=Path(call.cwd))
            if "/tool-results/" in path:   # a long output, such as a diff, saved to be read in parts
                coverage.showed_diff(_NUMBERED.sub("", _text(block.get("content"))))
        elif call.name == "Bash":
            coverage.ran(str(call.input.get("command") or ""), _text(block.get("content")), cwd=call.cwd)

    @property
    def turns(self) -> int:
        return len(self._usage)

    def tokens(self) -> dict[str, dict[str, int]]:
        """Tokens per model."""
        out: dict[str, dict[str, int]] = {}
        for model, counts in self._usage.values():
            if not any(counts.values()):
                continue   # a message the app made up, such as an API error
            row = out.setdefault(model, dict.fromkeys(TOKENS.values(), 0))
            for name, n in counts.items():
                row[name] += n
        return out


def _text(content: Any) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(str(b.get("text") or "") for b in content if isinstance(b, dict))
    return ""
