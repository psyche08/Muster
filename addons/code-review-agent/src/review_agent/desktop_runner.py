"""Claude steps in a Claude desktop Code session, when the budget runs short.

The Agent SDK runner is the default: it has Review Agent's own tools, a path
guard, structured output and a cost cap per step, and it is paid from
budget.monthly_usd. When too little of that budget is left ([desktop]
min_allowance_usd, or none at all), or an SDK step stops at its cap, the step
runs in a Claude desktop Code session instead. Muster creates the session and
sends to it through the dispatch grant the Mac's owner gave this service
(`muster rpc`, agent_dispatch create and send); the session runs on the
desktop app's own Claude sign-in.

Muster never adds a folder to the Claude app, so every session opens in one
folder ([desktop] directory, by default the folder holding every task's
workspace), which must be the main folder of one of the app's environments;
the prompt names the task's own workspace. A desktop session has none of the
SDK's guards, so the prompt says what it may do, that folder's project
settings put it in auto permission mode
(nobody answers a permission prompt), and the step's answer is read from the
last ```json block of the session's final message. Everything else the turn
did is copied from the session's own record (desktop_transcript.py).

The step's instructions go into a file in the task's workspace, and the
message only names it: the app can change a long prompt while it is written
into the composer, and Muster then submits nothing and leaves the text there,
where it blocks every later session.

A task's session can be archived or deleted in the app between two steps, or
while a step runs, which stops its turn. An archived one is restored and
continued; a deleted one is replaced by a new session.
"""

from __future__ import annotations

import asyncio
import json
import logging
import re
import time
import uuid
from dataclasses import replace
from pathlib import Path
from typing import Any, Awaitable, Callable
from urllib.parse import quote

from . import meter
from .config import Config
from .desktop_transcript import Mirror, is_archived
from .meter import Use
from .runner import AgentRequest, AgentResult, AgentRunner

log = logging.getLogger(__name__)

# Waits before each look for a finished turn's last lines, which the app may still be writing.
SETTLE_S = (0.0, 1.0, 2.0)
PREFIX = "desktop:"
APPLIED = {"APPLIED", "applied", 0, "DUPLICATE", "duplicate", 1}
# Muster's refusals before anything was sent; only these are safe to repeat.
NOT_SENT = "nothing was sent"
# Refusals that waiting does not change (the model or effort is not in the picker).
PERMANENT = ("is not offered", "cannot be chosen")
# Muster's refusal to send to a session in the app's archive.
ARCHIVED = "is archived"
# Muster has no such session, or its grant does not know it: it cannot be continued.
GONE = ("not found: session", "session was not created through this grant")
# A session missing from Muster's list for this long was archived or deleted.
AWAY_S = 60.0
# How many times one step replaces or restores its session.
MAX_LOST = 3
FENCE = re.compile(r"```(?:json)?\s*\n(.*?)\n```", re.S)


class MusterError(RuntimeError):
    pass


class NotStarted(RuntimeError):
    """The step's message was not sent."""


class SessionLost(RuntimeError):
    """The step's session was archived or deleted, so its turn did not start or was stopped."""

    def __init__(self, session: str, *, archived: bool) -> None:
        super().__init__(f"desktop session {session[:8]} {'is archived' if archived else 'no longer exists'}")
        self.session, self.archived = session, archived


async def restore(session: str) -> None:
    """Have the Claude app take a session out of its archive.

    This is the app's own link for resuming a session. For one that it already
    has, the app unarchives it and shows it in its window.
    """
    process = await asyncio.create_subprocess_exec(
        "/usr/bin/open", "-g", f"claude://resume?session={quote(session, safe='')}",
        stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.PIPE)
    _, stderr = await asyncio.wait_for(process.communicate(), 30)
    if process.returncode:
        raise OSError(f"could not open the Claude app: {stderr.decode(errors='replace').strip()[:300]}")


class Muster:
    """The local daemon through `muster rpc`, one request per call."""

    def __init__(self, path: str) -> None:
        self.path = path

    async def call(self, request: dict[str, Any], *, timeout_s: int = 120) -> dict[str, Any]:
        proc = await asyncio.create_subprocess_exec(
            self.path, "rpc", "--request", "-", "--timeout", str(timeout_s),
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
        out, err = await asyncio.wait_for(proc.communicate(json.dumps(request).encode()), timeout_s + 30)
        lines = [line for line in out.decode(errors="replace").splitlines() if line.strip()]
        for line in reversed(lines):
            try:
                body = json.loads(line)
            except json.JSONDecodeError:
                continue
            if "error" in body:
                raise MusterError(str(body["error"]))
            if "response" in body:
                return body["response"]
        raise MusterError((err.decode(errors="replace").strip() or f"muster rpc exited {proc.returncode}")[:500])


def _op(response: dict[str, Any]) -> dict[str, Any]:
    op = response.get("op_result") or next(iter(response.values()), {})
    return op if isinstance(op, dict) else {}


def parse_answer(text: str, schema: dict[str, Any]) -> dict[str, Any] | None:
    """The last JSON object of a final message that has the schema's required keys."""
    candidates = [m.group(1) for m in FENCE.finditer(text)]
    start, end = text.find("{"), text.rfind("}")
    if start != -1 and end > start:
        candidates.append(text[start:end + 1])
    required = schema.get("required", [])
    for raw in reversed(candidates):
        try:
            value = json.loads(raw)
        except json.JSONDecodeError:
            continue
        if isinstance(value, dict) and all(k in value for k in required):
            return value
    return None


def instructions(req: AgentRequest, *, first: bool, replaces: bool = False) -> str:
    rules = [
        f"This task's workspace is {req.cwd}: work there, and give file paths relative to it, as the task "
        "describes them.",
        "You are one step of Review Agent, running in a Claude Code desktop session that Muster started. "
        "Nobody watches this session: do not ask questions, and do not use browser, computer-use or other "
        "interactive tools.",
        "Review Agent's own tools (mcp__review__*, such as sandbox_exec, the memory tools and the integration "
        "tools) are not available here. Where the task asks for them, work from the code instead, and say what "
        "you could not check. Read a diff with git, one file or a few at a time.",
        "Where the task names a project-reviewer subagent, start a general-purpose subagent and tell it to review "
        "only: it changes nothing, reads every file you give it and reports candidate findings to you.",
        (f"You may change files only inside {req.cwd}, as the task asks." if req.writable else
         "Do not change any file, and run only commands that read."),
    ]
    if replaces:
        rules.append("An earlier session of this task is gone, and you replace it. Where this step refers to work "
                     "you have not done, read the earlier steps' instructions in .review-logs/desktop/ and the "
                     "round's files next to it.")
    tail = ("End your final message with exactly one ```json fenced block holding a JSON object that matches "
            "this JSON Schema; nothing after it:\n```json\n"
            + json.dumps(req.output_schema, ensure_ascii=False) + "\n```")
    head = (req.system_prompt + "\n\n---\n\n") if first else ""
    return head + "\n".join(f"- {r}" for r in rules) + "\n\n" + req.prompt + "\n\n" + tail


def _archived(op: dict[str, Any]) -> bool:
    message = str(op.get("message", ""))
    return op.get("status") not in APPLIED and NOT_SENT in message and ARCHIVED in message


def _busy(op: dict[str, Any]) -> bool:
    message = str(op.get("message", ""))
    return (op.get("status") not in APPLIED and NOT_SENT in message and not _archived(op)
            and not any(p in message for p in PERMANENT))


def session_name(req: AgentRequest) -> str:
    """What a person should see in the app's session list; "" when the task has no subject.

    Every later step of a review continues its session, so only a fix and a
    finding check, which have sessions of their own, are named differently.
    """
    chinese = "中文" in req.language
    kind = {"fix": "修复" if chinese else "fix",
            "verify": "核查" if chinese else "finding check",
            "tidy": "知识整理" if chinese else "memory"}.get(req.stage, "评审" if chinese else "review")
    return f"{req.subject} {kind}" if req.subject else ""


def write_instructions(req: AgentRequest, *, first: bool, replaces: bool = False) -> str:
    """Put the step's instructions in a file; return the message that names it."""
    folder = Path(req.cwd) / ".review-logs" / "desktop"
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / f"{time.strftime('%Y%m%d-%H%M%S')}-{req.stage}-{uuid.uuid4().hex[:8]}.md"
    path.write_text(instructions(req, first=first, replaces=replaces), encoding="utf-8")
    # The app names a session after its first message, in its own words unless told.
    name = session_name(req)
    return ((f"Session title: {name}. " if name else "")
            + f"Read the whole file {path} and carry out the instructions in it. "
            "They are this step's complete task, including the form of your final message.")


class DesktopAgentRunner:
    engine = "claude"

    def __init__(self, cfg: Config, muster: Muster | None = None, *,
                 clock: Callable[[], float] = time.monotonic,
                 sleep: Callable[[float], Awaitable[Any]] = asyncio.sleep,
                 restore: Callable[[str], Awaitable[None]] = restore) -> None:
        self.cfg = cfg
        self.sleep = sleep
        self.restore = restore
        self.muster = muster or Muster(cfg.desktop.muster)
        self.clock = clock

    def prepare(self, cwd: Path) -> None:
        """Auto permission mode for sessions in cwd (the workspaces' folder, not a repository)."""
        path = cwd / ".claude" / "settings.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        body = json.dumps({"permissions": {"defaultMode": "auto"}}, indent=2) + "\n"
        if not path.is_file() or path.read_text() != body:
            path.write_text(body)

    async def run(self, req: AgentRequest) -> AgentResult:
        began = self.clock()
        session = req.resume[len(PREFIX):] if req.resume and req.resume.startswith(PREFIX) else None
        mirror = Mirror(Path(self.cfg.desktop.transcripts), session or "")
        lost = 0
        try:
            while True:
                try:
                    session, baseline = await self._start(req, session, mirror, replaces=lost > 0)
                    text, error = await self._wait(req, session, baseline, self.clock(), mirror)
                    break
                except SessionLost as exc:
                    lost += 1
                    if lost > MAX_LOST:
                        return self._failed(req, session, f"the desktop session was lost {lost} times; "
                                            f"the last one {exc}", mirror=mirror)
                    session = await self._recover(req, exc, mirror)
            await self._finish(req, mirror)
        except NotStarted as exc:
            return self._failed(req, session, str(exc), mirror=mirror)
        except (MusterError, OSError, asyncio.TimeoutError) as exc:
            if req.coverage is not None and not mirror.seen:
                req.coverage.unwatch("claude")
            return self._failed(req, session, f"{type(exc).__name__}: {exc}", mirror=mirror)
        if error:
            return self._failed(req, session, error, text=text, mirror=mirror)
        structured = parse_answer(text, req.output_schema)
        return AgentResult(
            ok=structured is not None, subtype="success" if structured is not None else "error_desktop_output",
            structured=structured, text=text, session_id=PREFIX + session, cost_usd=0.0,
            duration_ms=int((self.clock() - began) * 1000), uses=self._uses(mirror),
            num_turns=mirror.turns, model_usage=mirror.tokens() or None,
            errors=[] if structured is not None else
            ["the desktop session's final message had no JSON object matching the step's schema"],
        )

    async def _start(self, req: AgentRequest, session: str | None, mirror: Mirror, *,
                     replaces: bool) -> tuple[str, str | None]:
        """Send the step to its session, or to a new one; the session and its last message before that."""
        d = self.cfg.desktop
        if session is None:
            self.prepare(Path(d.directory))
            req.log("claude", "stage", f"{req.stage}: starting a Claude desktop session")
            op = await self._dispatch(req, {"create": {
                "provider": "claude", "directory": d.directory,
                "prompt": write_instructions(req, first=True, replaces=replaces),
                "model": d.model, "effort": d.effort}})
            baseline = None
        else:
            try:
                baseline = await self._last_id(session)
                mirror.skip()
                req.log("claude", "stage", f"{req.stage}: continuing in Claude desktop session {session[:8]}")
                op = await self._dispatch(req, {"send": {
                    "session": session, "text": write_instructions(req, first=False)}})
            except MusterError as exc:
                if any(g in str(exc) for g in GONE):
                    raise SessionLost(session, archived=False) from exc
                raise
            if _archived(op):
                raise SessionLost(session, archived=True)
        if op.get("status") not in APPLIED:
            raise NotStarted(f"Muster did not {'send to' if session else 'create'} the desktop "
                             f"session ({op.get('status')}): {op.get('message', '')}")
        session = session or op.get("result_id") or ""
        if not session:
            raise NotStarted("Muster created a desktop session but did not name it")
        mirror.session = session
        return session, baseline

    async def _recover(self, req: AgentRequest, lost: SessionLost, mirror: Mirror) -> str | None:
        """The same session once it is out of the archive, or None for a new one."""
        d = self.cfg.desktop
        if not lost.archived:
            req.log("claude", "stage", f"{lost}; starting a new one")
            return None
        if not mirror.files():
            req.log("claude", "stage", f"{lost}, and has no record to restore it by; starting a new one")
            return None
        req.log("claude", "stage", f"{lost}; asking the Claude app to restore it")
        await self.restore(lost.session)
        started = self.clock()
        while self.clock() - started <= d.unarchive_wait_s:
            if await self._state(lost.session) is not None:
                return lost.session
            await self.sleep(d.poll_s)
        req.log("claude", "stage", f"the Claude app did not restore it within {d.unarchive_wait_s} s; "
                "starting a new one")
        return None

    async def _dispatch(self, req: AgentRequest, action: dict[str, dict[str, Any]]) -> dict[str, Any]:
        """Create or send, asking again while the Claude window is busy.

        Only a refusal that says nothing was sent is repeated. Any other
        answer, an unknown outcome above all, could start the turn twice.
        """
        d = self.cfg.desktop
        (kind, request), = action.items()
        started, told = self.clock(), ""
        while True:
            op = _op(await self.muster.call({"agent_dispatch": {"action": {kind: {
                "grant": d.grant, "request": {"op_id": f"review-agent-{uuid.uuid4()}", **request}}}}}))
            if not _busy(op) or self.clock() - started + d.busy_retry_s > d.busy_wait_s:
                return op
            if op.get("message") != told:
                told = str(op.get("message"))
                req.log("claude", "stage", f"the Claude window is busy ({told}); asking again every "
                        f"{d.busy_retry_s:g} s for up to {d.busy_wait_s // 60} min")
            await self.sleep(d.busy_retry_s)

    async def _last_id(self, session: str) -> str | None:
        messages = await self._messages(session, 5)
        return messages[-1]["id"] if messages else None

    async def _messages(self, session: str, tail: int) -> list[dict[str, Any]]:
        response = await self.muster.call({"agent_messages": {"session": session, "tail": tail}})
        return list(next(iter(response.values()), {}).get("messages", []))

    async def _state(self, session: str) -> str | None:
        """The session's state; None while Muster does not list it, as when it is archived or deleted."""
        response = await self.muster.call({"agent_list": {"limit": 500, "provider": "claude"}})
        for s in next(iter(response.values()), {}).get("sessions", []):
            if s.get("id") == session:
                return s.get("state") or "unknown"
        return None

    async def _wait(self, req: AgentRequest, session: str, baseline: str | None,
                    started: float, mirror: Mirror) -> tuple[str, str | None]:
        """The turn's final message once the session is idle again, or an error.

        Archiving or deleting a session stops its turn. A session that was
        listed and then stays away is therefore lost, unless its answer was
        already there.
        """
        d = self.cfg.desktop
        waiting_since: float | None = None
        listed, away_since = False, None
        while True:
            await asyncio.sleep(d.poll_s)
            mirror.poll(req)
            state = await self._state(session)
            if state is not None:
                listed, away_since = True, None
            elif listed:
                away_since = away_since or self.clock()
                if self.clock() - away_since > AWAY_S:
                    text = await self._answer_left_behind(req, session, baseline, mirror)
                    if text is not None:
                        return text, None
                    away_since = None   # nothing says it was archived: Muster itself may be restarting
            if state == "waiting_approval":
                waiting_since = waiting_since or self.clock()
                if self.clock() - waiting_since > 300:
                    await self._interrupt(session)
                    return "", "the desktop session waited 5 minutes for a permission or question nobody answers"
            else:
                waiting_since = None
            if state in ("idle", "ended"):
                finals = await self._finals(session, baseline)
                if finals:
                    return finals[-1], None
                if state == "ended":
                    return "", "the desktop session ended without a final message"
            if self.clock() - started > d.turn_timeout_s:
                await self._interrupt(session)
                return "", f"the desktop session did not finish within {d.turn_timeout_s} s"

    async def _finals(self, session: str, baseline: str | None) -> list[str]:
        """What the session said to the user since the message baseline."""
        messages = await self._messages(session, 40)
        ids = [m.get("id") for m in messages]
        newer = messages[ids.index(baseline) + 1:] if baseline in ids else messages
        return [m["text"] for m in newer if m.get("role") == "assistant" and m.get("kind") == "text"
                and m.get("phase") != "reasoning" and m.get("text")]

    async def _answer_left_behind(self, req: AgentRequest, session: str, baseline: str | None,
                                  mirror: Mirror) -> str | None:
        """The step's whole answer, given before the session went away.

        Without one: SessionLost when the session was archived or deleted, else None.
        """
        try:
            finals = await self._finals(session, baseline)
        except MusterError as exc:
            if any(g in str(exc) for g in GONE):
                raise SessionLost(session, archived=False) from exc
            raise
        if finals and parse_answer(finals[-1], req.output_schema) is not None:
            return finals[-1]
        if is_archived(mirror.projects, session):
            raise SessionLost(session, archived=True)
        return None

    async def _finish(self, req: AgentRequest, mirror: Mirror) -> None:
        """Copy the turn's last lines, and say whether its tool calls were seen."""
        for wait in SETTLE_S:
            if wait:
                await self.sleep(wait)
            mirror.poll(req)
            if mirror.settled:
                break
        if not mirror.seen:
            req.log("claude", "error", f"no record of desktop session {mirror.session[:8]} under "
                    f"{mirror.projects}; its tool calls and tokens are unknown")
        if req.coverage is not None:
            (req.coverage.watch if mirror.seen else req.coverage.unwatch)("claude")

    async def _interrupt(self, session: str) -> None:
        try:
            await self.muster.call({"agent_interrupt": {"session": session}})
        except MusterError as exc:
            log.warning("could not interrupt desktop session %s: %s", session, exc)

    def _uses(self, mirror: Mirror | None = None) -> list[dict[str, Any]]:
        """Tokens per model. They are on the app's own sign-in: never the budget's."""
        tokens = mirror.tokens() if mirror else {}
        if not tokens:
            return [Use(engine="claude", model=f"desktop/{self.cfg.desktop.model or 'app'}", budget=False).as_dict()]
        return [replace(meter.priced(self.cfg, engine="claude", model=f"desktop/{model}", usd=0.0, **counts),
                        budget=False).as_dict() for model, counts in tokens.items()]

    def _failed(self, req: AgentRequest, session: str | None, error: str, *, text: str = "",
                mirror: Mirror | None = None) -> AgentResult:
        req.log("claude", "error", error)
        return AgentResult(ok=False, subtype="error_desktop", structured=None, text=text,
                           session_id=PREFIX + session if session else None, cost_usd=0.0, errors=[error],
                           uses=self._uses(mirror))


# CatBoss's answer once the key's own spend cap is reached. That cap can be
# reached while the balance the budget is calibrated against still has money.
SPEND_CAP = "spend cap reached"


def _out_of_money(result: AgentResult) -> bool:
    return not result.ok and (result.subtype == "error_max_budget_usd"
                              or any(SPEND_CAP in e for e in result.errors))


# The first step of a task; the others go on with what an earlier step did.
STARTS = ("review", "answer", "thread", "fix", "verify", "tidy")


class FallbackRunner:
    """The Agent SDK first; a desktop session when the budget runs short.

    With always, a task's own session is on the desktop from the start, and
    only the checks of single findings still prefer the SDK.
    """

    engine = "claude"

    def __init__(self, sdk: AgentRunner, desktop: AgentRunner, short: Callable[[], bool], *,
                 always: bool = False) -> None:
        self.sdk, self.desktop, self.short, self.always = sdk, desktop, short, always

    async def run(self, req: AgentRequest) -> AgentResult:
        if req.needs_tools:
            if self.short():
                return AgentResult(ok=False, subtype="error_no_budget", structured=None, text="", session_id=None,
                                   cost_usd=0.0, errors=["no budget is left for a step that runs code"])
            result = await self.sdk.run(req)
            if any(SPEND_CAP in e for e in result.errors) and not result.ok:
                return replace(result, subtype="error_no_budget",
                               errors=["the gateway's spend cap is reached, and this step runs code"])
            return result
        always = self.always and req.stage != "verify"
        # The pull request's desktop session, continued if this step needs one.
        earlier = req.resume if req.resume and req.resume.startswith(PREFIX) else None
        if earlier:
            # A new task goes back to the SDK when there is budget again; a
            # later step of the same task stays in its desktop session.
            if req.stage not in STARTS or always or self.short():
                return await self.desktop.run(req)
            req = replace(req, resume=None)
        if req.stage in ("catch_up", "evidence"):   # after a review on the SDK
            # Both go on from the review, which a new session has not seen.
            return await self.sdk.run(req)
        if always:
            return await self.desktop.run(replace(req, resume=None))
        if self.short():
            req.log("claude", "stage", "too little budget left; using a Claude desktop session")
            return await self.desktop.run(replace(req, resume=None))
        result = await self.sdk.run(req)
        if not _out_of_money(result):
            return result
        reason = ("the gateway's spend cap is reached" if result.subtype != "error_max_budget_usd"
                  else "; ".join(result.errors))
        req.log("claude", "stage", f"{reason}; continuing in a Claude desktop session")
        fallback = await self.desktop.run(replace(req, resume=earlier))
        return replace(fallback, cost_usd=result.cost_usd + fallback.cost_usd, uses=result.uses + fallback.uses)
