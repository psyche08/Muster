"""Command line entry point.

    ax-agent run --app <bundle-id> [--max-actions N] [--max-turns N] [--confirm] [--model M] "<task>"
    ax-agent doctor [--app <bundle-id>]

`run` asks musterd for a loopback session (`muster ax session`), checks that
the app is running and allowed, and lets the agent act on that one app
through `muster ax`. Progress goes to stderr; a JSON summary goes to stdout
at the end. The session is ended (`muster ax end-session`, token on stdin)
when the run is over, whatever happened; `doctor` ends the one it opens too.
SIGTERM and SIGHUP stop a run the way Ctrl-C does (StopSignals).

Exit codes: 0 the agent finished; 1 the agent run failed; 2 usage or setup
error before the agent started (muster CLI missing, no session, the app not
running or not allowed, the SDK not installed, --confirm without a
terminal); 3 stopped at a limit (max turns, or the action budget ran out
while the agent still wanted to act); 128 + the signal number when a signal
stopped the run: 130 Ctrl-C (SIGINT), 143 SIGTERM, 129 SIGHUP. `doctor`
exits 0 when every check passes, else 1.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import os
import signal
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any, Callable

from .auth import scrub_environment, scrubbed_names, session_env
from .muster import AxSession, MusterCli, MusterError, find_muster, valid_bundle_id
from .prompts import build_system_prompt, build_task_prompt, clean
from .runner import AgentRequest, AgentResult, AgentRunner
from .tools import AxTools, Confirm, terminal_confirm

EXIT_OK, EXIT_FAILED, EXIT_SETUP, EXIT_LIMIT = 0, 1, 2, 3  # a signal: 128 + its number
DEFAULT_MAX_ACTIONS = 40
MAX_ACTIONS_LIMIT = 500
RunnerFactory = Callable[[dict[str, str]], AgentRunner]


class SetupError(RuntimeError):
    pass


class StopSignals:
    """SIGTERM and SIGHUP stop a run the way Ctrl-C does.

    Installed from just before the session is opened until it is ended. The
    first SIGTERM or SIGHUP is turned into SIGINT, so it takes the Ctrl-C path:
    before the agent starts it raises KeyboardInterrupt; while the agent runs,
    asyncio.run cancels it (a write in flight is recorded as unknown) and then
    raises KeyboardInterrupt. A later SIGTERM or SIGHUP, or one after Ctrl-C
    has started cancelling the agent or after its task is done (asyncio.run
    may still be closing), is ignored. A second Ctrl-C still stops
    the agent at once (asyncio's escape hatch when its shutdown hangs). A
    signal after the agent has finished does not change the result: a Ctrl-C
    while asyncio.run is still closing only cuts that short, and the run keeps
    what the agent returned. Once the agent has stopped (finishing) every one
    of these signals is ignored, so none cuts short the temporary directory's
    deletion, the summary or end-session. A signal ignored when the run starts
    (nohup) stays ignored, and the previous handlers are put back at the end.
    """

    def __init__(self) -> None:
        self.signum: int | None = None  # the SIGTERM or SIGHUP that stopped the run
        self.task: asyncio.Task[Any] | None = None  # the agent's task while it runs
        self._finishing = False
        self._previous: dict[int, Any] = {}

    def __enter__(self) -> StopSignals:
        for sig in (signal.SIGTERM, signal.SIGHUP):
            self._install(sig)
        return self

    def __exit__(self, *exc_info: object) -> None:
        for sig, previous in self._previous.items():
            signal.signal(sig, previous)
        self._previous.clear()

    @property
    def name(self) -> str:
        """The signal that stopped the run: SIGTERM, SIGHUP, else SIGINT (Ctrl-C)."""
        return signal.Signals(self.signum or signal.SIGINT).name

    @property
    def exit_code(self) -> int:
        return 128 + (self.signum or signal.SIGINT)

    def finishing(self) -> None:
        """The agent has stopped: from now on no signal interrupts the cleanup."""
        self._finishing = True
        self._install(signal.SIGINT)

    def _install(self, sig: int) -> None:
        if sig in self._previous or threading.current_thread() is not threading.main_thread():
            return
        previous = signal.getsignal(sig)
        if previous is signal.SIG_IGN or previous is None:
            return  # ignored on purpose (nohup), or set outside Python: left as it is
        signal.signal(sig, self._handle)
        self._previous[sig] = previous

    def _handle(self, signum: int, frame: object) -> None:
        task = self.task
        if self._finishing or self.signum is not None or (task is not None and (task.done() or task.cancelling())):
            return  # the run is already ending (asyncio.run may still be closing); let its cleanup finish
        self.signum = signum
        if signal.getsignal(signal.SIGINT) in (signal.SIG_IGN, signal.SIG_DFL, None):
            raise KeyboardInterrupt  # SIGINT is ignored (a background job): raise what it would
        signal.raise_signal(signal.SIGINT)


def _default_runner(env: dict[str, str]) -> AgentRunner:
    try:
        import claude_agent_sdk  # noqa: F401
    except ImportError as exc:
        raise SetupError("the claude-agent-sdk package is not installed (pip install -e addons/ax-agent)") from exc
    from .runner import ClaudeAgentRunner

    return ClaudeAgentRunner(env)


def _count(lo: int, hi: int) -> Callable[[str], int]:
    def parse(text: str) -> int:
        try:
            value = int(text)
        except ValueError:
            raise argparse.ArgumentTypeError(f"{text!r} is not an integer") from None
        if not lo <= value <= hi:
            raise argparse.ArgumentTypeError(f"must be from {lo} to {hi}")
        return value

    return parse


def _bundle_id(text: str) -> str:
    if not valid_bundle_id(text):
        raise argparse.ArgumentTypeError(f"{text[:80]!r} is not a bundle id such as com.example.notes")
    return text


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(prog="ax-agent", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="command", required=True)

    run = sub.add_parser("run", help="let the agent do a task in one app")
    run.add_argument("--app", required=True, type=_bundle_id, help="the app's bundle id; every tool acts on it only")
    run.add_argument("--max-actions", type=_count(0, MAX_ACTIONS_LIMIT), default=DEFAULT_MAX_ACTIONS,
                     help=f"most writes (press, focus, set_value, key) in this run; 0 is read-only "
                          f"(default {DEFAULT_MAX_ACTIONS})")
    run.add_argument("--max-turns", type=_count(1, 1000), help="most agent turns (default 2 * max-actions + 10)")
    run.add_argument("--confirm", action="store_true", help="ask y/N on the terminal before each write")
    run.add_argument("--model", help="model id (default: the model in Muster's settings, else the SDK's default)")
    run.add_argument("task", help="what to do, in plain words")

    doctor = sub.add_parser("doctor", help="check the muster CLI, the daemon, the settings and the app list")
    doctor.add_argument("--app", type=_bundle_id, help="also check that this app is running and allowed")
    return ap


def main(argv: list[str] | None = None, *, runner_factory: RunnerFactory = _default_runner,
         confirm: Confirm | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.command == "doctor":
        return _doctor(args)
    if not args.task.strip():
        _err("the task is empty")
        return EXIT_SETUP
    if args.confirm and confirm is None and not (sys.stdin is not None and sys.stdin.isatty()):
        # Every write would be refused; say so before the agent starts.
        _err("--confirm asks on the terminal, and stdin is not a terminal")
        return EXIT_SETUP
    return _run(args, runner_factory, confirm or terminal_confirm)


def _run(args: argparse.Namespace, runner_factory: RunnerFactory, confirm: Confirm) -> int:
    # Before anything else: no inherited key, token or endpoint may reach the SDK.
    scrub_environment(os.environ)
    with StopSignals() as stop:
        try:
            try:
                cli = MusterCli(find_muster(os.environ))
                session = cli.session()
            except MusterError as exc:
                _err(str(exc))
                return EXIT_SETUP
            try:
                return _run_session(args, cli, session, runner_factory, confirm, stop)
            finally:
                stop.finishing()
                _end_session(cli, session.token)
        except KeyboardInterrupt:
            # Stopped before the agent started; a stop while it runs is in the summary.
            _err(f"stopped by {stop.name}")
            return stop.exit_code


def _end_session(cli: MusterCli, token: str) -> None:
    """Best effort: end the gateway session now, so its token stops working before it expires."""
    try:
        cli.end_session(token)
    except Exception as exc:  # noqa: BLE001 - the session still expires on its own
        _err("could not end the gateway session (its token expires on its own): " + str(exc).replace(token, "…"))


def _run_session(args: argparse.Namespace, cli: MusterCli, session: AxSession, runner_factory: RunnerFactory,
                 confirm: Confirm, stop: StopSignals) -> int:
    try:
        instances = [a for a in cli.apps() if a.bundle_id == args.app]
        if not instances:
            raise SetupError(f"{args.app} is not running; start it first (the agent never launches or activates apps)")
        allowed = [a for a in instances if a.allowed]
        if not allowed:
            reason = clean(instances[0].refused, 200) or "it is not on the AX agent app list"
            raise SetupError(f"{args.app} is not allowed: {reason}. Add it in Muster's settings "
                             f"or with `muster ax allow {args.app}`.")
        runner = runner_factory(session_env(session))
    except (MusterError, SetupError) as exc:
        _err(str(exc))
        return EXIT_SETUP

    model = (args.model or "").strip() or session.model or None
    max_turns = args.max_turns or 2 * args.max_actions + 10
    tools = AxTools(cli, app=args.app, max_actions=args.max_actions, confirm=confirm if args.confirm else None,
                    log=_err)
    started = time.monotonic()
    interrupted = False
    # The agent's working directory and Claude Code's config directory (with the
    # transcript of the run) live in one private temporary directory, deleted at the end.
    with tempfile.TemporaryDirectory(prefix="ax-agent-", ignore_cleanup_errors=True) as tmp:
        root = Path(tmp)
        cwd, config_dir = root / "work", root / "claude-config"
        cwd.mkdir(mode=0o700)
        config_dir.mkdir(mode=0o700)
        request = AgentRequest(
            prompt=build_task_prompt(allowed[0], args.task, max_actions=args.max_actions, confirm=args.confirm),
            system_prompt=build_system_prompt(args.app, max_actions=args.max_actions),
            tools=tools, max_turns=max_turns, model=model, cwd=cwd, config_dir=config_dir,
        )

        async def agent() -> AgentResult:
            stop.task = asyncio.current_task()
            return await runner.run(request)

        try:
            try:
                result = asyncio.run(agent())
            finally:
                stop.finishing()
        except KeyboardInterrupt:  # Ctrl-C, or SIGTERM or SIGHUP turned into it
            task = stop.task
            if task is not None and task.done() and not task.cancelled() and task.exception() is None:
                # The agent had finished and asyncio.run was still closing: its result stands.
                result = task.result()
            else:
                interrupted = True
                result = AgentResult(ok=False, subtype="interrupted", text="", errors=[f"interrupted by {stop.name}"])
        except Exception as exc:  # noqa: BLE001 - report what was done so far, whatever failed
            result = AgentResult(ok=False, subtype="error", text="", errors=[f"{type(exc).__name__}: {exc}"])
    if root.exists():
        _err(f"could not delete {root}, which holds this run's transcript; delete it yourself")
    if not result.duration_ms:
        result.duration_ms = int((time.monotonic() - started) * 1000)

    code = _exit_code(result, tools, stop.exit_code if interrupted else None)
    _print(summary(args.app, model, result, tools, code))
    return code


def _exit_code(result: AgentResult, tools: AxTools, signal_exit: int | None) -> int:
    """signal_exit: 128 + the number of the signal that stopped the agent, if one did."""
    if signal_exit is not None:
        return signal_exit
    if result.subtype == "error_max_turns":
        return EXIT_LIMIT
    if not result.ok:
        return EXIT_FAILED
    if tools.refusals.get("budget"):
        return EXIT_LIMIT
    return EXIT_OK


def summary(app: str, model: str | None, result: AgentResult, tools: AxTools, code: int) -> dict[str, Any]:
    stopped_by = None
    if result.subtype == "interrupted":
        stopped_by = "interrupted"
    elif result.subtype == "error_max_turns":
        stopped_by = "max_turns"
    elif tools.refusals.get("budget"):
        stopped_by = "action_budget"
    return {
        "ok": code == EXIT_OK,
        "exit_code": code,
        "app": app,
        "model": model,
        "result": result.text,
        "subtype": result.subtype,
        "stopped_by": stopped_by,
        "actions": tools.actions_json(),
        "outcomes": tools.outcome_counts(),
        "refused": dict(sorted(tools.refusals.items())),
        "actions_used": tools.used,
        "max_actions": tools.max_actions,
        "snapshots": tools.snapshots,
        "turns": result.num_turns,
        "cost_usd": result.cost_usd,
        "duration_ms": result.duration_ms,
        "session_id": result.session_id,
        "errors": result.errors,
    }


def _doctor(args: argparse.Namespace) -> int:
    checks: list[dict[str, Any]] = []

    def check(name: str, ok: bool, detail: str) -> None:
        checks.append({"name": name, "ok": ok, "detail": detail})

    try:
        cli: MusterCli | None = MusterCli(find_muster(os.environ))
        check("muster_cli", True, cli.binary)
    except MusterError as exc:
        cli = None
        check("muster_cli", False, str(exc))

    if cli is not None:
        try:
            session = cli.session()
        except MusterError as exc:
            check("session", False, f"{exc} (is musterd running, and are the AX agent's base URL and key saved "
                                    "in Muster's settings?)")
        else:
            _end_session(cli, session.token)  # the check needed a session, not its token
            check("session", True, f"gateway {session.base_url}, model {session.model or '(SDK default)'}; "
                                   "a session was opened and ended")
        try:
            apps = cli.apps()
            allowed = sorted({a.bundle_id for a in apps if a.allowed})
            if args.app:
                mine = [a for a in apps if a.bundle_id == args.app]
                if not mine:
                    check("app", False, f"{args.app} is not running")
                elif not any(a.allowed for a in mine):
                    check("app", False, f"{args.app} is not allowed: {clean(mine[0].refused, 200) or 'no reason given'}")
                else:
                    check("app", True, f"{args.app} is running and allowed")
            check("apps", True, "running and allowed: " + (", ".join(allowed) if allowed else "none"))
        except MusterError as exc:
            check("apps", False, str(exc))

    try:
        import claude_agent_sdk

        check("claude_agent_sdk", True, f"version {getattr(claude_agent_sdk, '__version__', 'unknown')}")
    except ImportError:
        check("claude_agent_sdk", False, "not installed (pip install -e addons/ax-agent)")

    shadowing = scrubbed_names(os.environ)
    check("environment", True, ("run removes " + ", ".join(shadowing)) if shadowing
          else "no conflicting credential or endpoint variables")

    ok = all(c["ok"] for c in checks)
    _print({"ok": ok, "checks": checks})
    return 0 if ok else 1


def _err(message: str) -> None:
    try:
        print(f"ax-agent: {message}", file=sys.stderr, flush=True)
    except (OSError, ValueError):
        pass  # stderr is gone (the terminal was closed); a progress line must not stop the cleanup


def _print(value: Any) -> None:
    try:
        print(json.dumps(value, indent=2, default=str, ensure_ascii=False), flush=True)
    except (OSError, ValueError):
        _err("could not write the summary to stdout")  # closed after SIGHUP; end-session must still run


if __name__ == "__main__":
    sys.exit(main())
