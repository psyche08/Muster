"""The `muster ax` commands (archived ADR 0534 D1), run as child processes.

The addon talks to musterd only through the muster CLI. Each call runs one
`muster ax ...` command with a short allowlisted environment, so no Claude
credential and no gateway token reaches it, and reads one JSON object from
its stdout. A refusal is a nonzero exit with one line on stderr and nothing
on stdout. A write (press, focus, set-value, key) that was sent to musterd
and whose outcome was lost, for example because the connection closed, exits
3 with the reason on stderr: it may have been done.

Every write names the run's app with --app, so musterd refuses a reference
captured in any other app, and carries a fresh --op id, so musterd never
applies it twice and never retries an `unknown` one.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import time
from dataclasses import dataclass, field
from typing import Any, Mapping
from urllib.parse import urlsplit

APP_BUNDLE_CLI = "/Applications/Muster.app/Contents/Helpers/muster"
KEYS = ("tab", "space", "left", "right", "up", "down", "return", "escape", "backspace")
STATUSES = ("applied", "rejected", "unknown")
MAX_NODES_LIMIT = 4000
END_SESSION_TIMEOUT_S = 5.0
# The exit code of a write whose outcome was lost after it reached musterd.
EXIT_OUTCOME_LOST = 3

_PASS_EXACT = frozenset({"PATH", "HOME", "USER", "LANG", "TMPDIR"})
# MUSTER_* variables pass to the CLI unless their name suggests a secret.
_SECRET_NAME = re.compile(r"TOKEN|KEY|SECRET|PASS|CREDENTIAL|AUTH|COOKIE|PRIVATE", re.I)
_LOOPBACK = frozenset({"127.0.0.1", "::1", "localhost"})
# musterd's rule (muster_agent::ax_agent::checked_bundle_id): ASCII letters,
# digits, ".", "_" and "-", at most 255 characters, with a dot that is neither
# the first nor the last character. musterd also accepts a leading "-", which
# is refused here so that a bundle id can never be read as an option.
_BUNDLE_ID = re.compile(r"[A-Za-z0-9_][A-Za-z0-9._-]{0,254}")
_REF = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}\.\d{1,9}$")
_CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f]")


class MusterError(RuntimeError):
    """The muster CLI refused, failed, or printed something unexpected."""

    def __init__(self, message: str, *, code: int | None = None) -> None:
        super().__init__(message)
        self.code = code


class MusterBadReply(MusterError):
    """The command exited 0 but printed something that is not one JSON object."""


class MusterUncertain(MusterError):
    """The command may have acted, and its outcome is not known: a write maps to `unknown`."""


class MusterTimeout(MusterUncertain):
    """The command did not finish in time. A write may have been done."""


class MusterKilled(MusterUncertain):
    """The command died from a signal (Ctrl-C reaches it too). A write may have been done."""


def find_muster(environ: Mapping[str, str] | None = None) -> str:
    """$MUSTER_CLI, else `muster` on PATH, else the copy inside Muster.app."""
    env = os.environ if environ is None else environ
    explicit = env.get("MUSTER_CLI", "").strip()
    if explicit:
        return explicit
    found = shutil.which("muster", path=env.get("PATH", ""))
    if found:
        return found
    if os.access(APP_BUNDLE_CLI, os.X_OK):
        return APP_BUNDLE_CLI
    raise MusterError("the muster CLI was not found: set MUSTER_CLI, put muster on PATH, or install Muster.app")


def child_env(environ: Mapping[str, str] | None = None) -> dict[str, str]:
    """The environment a `muster ax` child gets: PATH, HOME, USER, locale, TMPDIR and non-secret MUSTER_*."""
    env = os.environ if environ is None else environ
    out: dict[str, str] = {}
    for name, value in env.items():
        if name in _PASS_EXACT or name.startswith("LC_"):
            out[name] = value
        elif name.startswith("MUSTER_") and not _SECRET_NAME.search(name[len("MUSTER_"):]):
            out[name] = value
    return out


def valid_bundle_id(value: str) -> bool:
    value = value or ""
    return bool(_BUNDLE_ID.fullmatch(value)) and "." in value and not value.endswith(".")


def valid_ref(value: str) -> bool:
    return bool(_REF.match(value or ""))


# ---- replies --------------------------------------------------------------------


def _str(raw: Mapping[str, Any], key: str) -> str:
    value = raw.get(key)
    if value is None:
        return ""
    if not isinstance(value, str):
        raise MusterError(f"field {key} is {type(value).__name__}, not a string")
    return value


def _int(raw: Mapping[str, Any], key: str) -> int:
    value = raw.get(key)
    if value is None:
        return 0
    if isinstance(value, bool):
        raise MusterError(f"field {key} is a boolean, not an integer")
    if isinstance(value, int):
        return value
    if isinstance(value, str) and re.fullmatch(r"-?\d{1,19}", value):
        return int(value)  # protobuf JSON writes 64-bit integers as strings
    raise MusterError(f"field {key} is not an integer")


def _bool(raw: Mapping[str, Any], key: str) -> bool:
    value = raw.get(key)
    if value is None:
        return False
    if not isinstance(value, bool):
        raise MusterError(f"field {key} is not a boolean")
    return value


@dataclass(frozen=True)
class AxApp:
    pid: int
    bundle_id: str
    name: str
    frontmost: bool
    allowed: bool
    refused: str

    @classmethod
    def parse(cls, raw: Any) -> AxApp:
        if not isinstance(raw, dict):
            raise MusterError("an app entry is not a JSON object")
        return cls(pid=_int(raw, "pid"), bundle_id=_str(raw, "bundle_id"), name=_str(raw, "name"),
                   frontmost=_bool(raw, "frontmost"), allowed=_bool(raw, "allowed"), refused=_str(raw, "refused"))


@dataclass(frozen=True)
class AxNode:
    ref: str
    depth: int
    role: str
    subrole: str = ""
    title: str = ""
    description: str = ""
    value: str = ""
    identifier: str = ""
    placeholder: str = ""
    enabled: bool = True
    focused: bool = False
    selected: bool = False
    actions: tuple[str, ...] = ()
    secure: bool = False
    value_settable: bool = False

    @classmethod
    def parse(cls, raw: Any) -> AxNode:
        if not isinstance(raw, dict):
            raise MusterError("a snapshot node is not a JSON object")
        actions = raw.get("actions") or []
        if not isinstance(actions, list) or not all(isinstance(a, str) for a in actions):
            raise MusterError("field actions is not a list of strings")
        return cls(
            ref=_str(raw, "ref"), depth=_int(raw, "depth"), role=_str(raw, "role"), subrole=_str(raw, "subrole"),
            title=_str(raw, "title"), description=_str(raw, "description"), value=_str(raw, "value"),
            identifier=_str(raw, "identifier"), placeholder=_str(raw, "placeholder"),
            enabled=_bool(raw, "enabled") if "enabled" in raw else True,
            focused=_bool(raw, "focused"), selected=_bool(raw, "selected"), actions=tuple(actions),
            secure=_bool(raw, "secure"), value_settable=_bool(raw, "value_settable"),
        )


@dataclass(frozen=True)
class AxSnapshot:
    pid: int
    bundle_id: str
    capture: str
    window: str
    complete: bool
    nodes: tuple[AxNode, ...]
    _index: dict[str, AxNode] = field(default_factory=dict, repr=False, compare=False)

    @classmethod
    def parse(cls, raw: Mapping[str, Any]) -> AxSnapshot:
        nodes = raw.get("nodes") or []
        if not isinstance(nodes, list):
            raise MusterError("field nodes is not a list")
        parsed = tuple(AxNode.parse(n) for n in nodes)
        capture = _str(raw, "capture")
        if not capture:
            raise MusterError("the snapshot has no capture id")
        return cls(pid=_int(raw, "pid"), bundle_id=_str(raw, "bundle_id"), capture=capture,
                   window=_str(raw, "window"), complete=_bool(raw, "complete"), nodes=parsed,
                   _index={n.ref: n for n in parsed})

    def node(self, ref: str) -> AxNode | None:
        return self._index.get(ref)


@dataclass(frozen=True)
class AxOutcome:
    status: str
    op_id: str
    message: str = ""
    took_foreground: bool = False
    value: str = ""  # set-value: the value read back; meaningless unless value_read
    repeated: bool = False
    value_read: bool = False  # set-value: whether the value could be read back

    @classmethod
    def parse(cls, raw: Mapping[str, Any]) -> AxOutcome:
        status = _str(raw, "status").lower()
        if status not in STATUSES:
            raise MusterError("the outcome has no valid status")
        value_read = _bool(raw, "value_read")
        return cls(status=status, op_id=_str(raw, "op_id"), message=_str(raw, "message"),
                   took_foreground=_bool(raw, "took_foreground"), value=_str(raw, "value") if value_read else "",
                   repeated=_bool(raw, "repeated"), value_read=value_read)


@dataclass(frozen=True)
class AxSession:
    """A loopback endpoint and a per-session token from musterd's gateway (archived ADR 0534 D3)."""

    base_url: str
    token: str = field(repr=False)
    model: str = ""
    expires_unix: int = 0

    @classmethod
    def parse(cls, raw: Mapping[str, Any], *, now: float | None = None) -> AxSession:
        base_url = _str(raw, "base_url").rstrip("/")
        token = _str(raw, "token")
        try:
            parts = urlsplit(base_url)
            port = parts.port
        except ValueError:
            parts, port = None, None
        if (parts is None or parts.scheme != "http" or parts.hostname not in _LOOPBACK or port is None
                or parts.username or parts.password or parts.path or parts.query or parts.fragment):
            # The token is only ever sent to musterd's own loopback gateway.
            raise MusterError("muster ax session did not return a loopback http://127.0.0.1:<port> endpoint")
        if not token:
            raise MusterError("muster ax session returned no token")
        expires = _int(raw, "expires_unix")
        if expires and expires <= (time.time() if now is None else now):
            raise MusterError("the AX agent session has already expired")
        return cls(base_url=base_url, token=token, model=_str(raw, "model").strip(), expires_unix=expires)


# ---- the CLI --------------------------------------------------------------------


def _last_line(text: str) -> str:
    for line in reversed((text or "").splitlines()):
        line = _CONTROL.sub(" ", line).strip()
        if line:
            return line[:300]
    return ""


class MusterCli:
    """Runs `muster ax <verb> ...` and parses its one JSON object."""

    def __init__(self, binary: str, *, environ: Mapping[str, str] | None = None, timeout_s: float = 60.0) -> None:
        self.binary = binary
        self.env = child_env(environ)
        self.timeout_s = timeout_s

    def call(self, *args: str, stdin: str | None = None, timeout_s: float | None = None,
             write: bool = False) -> dict[str, Any]:
        """Run one command. write: it is a write, so exit 3 means its outcome was lost (MusterUncertain)."""
        label = "muster ax " + (args[0] if args else "")
        timeout = self.timeout_s if timeout_s is None else timeout_s
        kwargs: dict[str, Any] = {"stdin": subprocess.DEVNULL}
        if stdin is not None:
            try:
                data = stdin.encode("utf-8")  # strict: nothing is sent with characters replaced
            except UnicodeEncodeError as exc:
                raise MusterError(f"{label} was not run: its input has a surrogate code point at character "
                                  f"{exc.start + 1}, which UTF-8 cannot encode") from None
            kwargs = {"input": data}
        try:
            proc = subprocess.run([self.binary, "ax", *args], capture_output=True, env=self.env, timeout=timeout,
                                  **kwargs)
        except subprocess.TimeoutExpired:
            raise MusterTimeout(f"{label} did not finish within {timeout:g} s") from None
        except OSError as exc:
            raise MusterError(f"{label} could not run: {exc.strerror or exc}") from None
        if proc.returncode < 0:
            raise MusterKilled(f"{label} was killed by signal {-proc.returncode}", code=proc.returncode)
        if proc.returncode != 0:
            # stderr only: stdout is empty on a refusal, and for `session` it would hold the token.
            reason = _last_line(proc.stderr.decode("utf-8", errors="replace")) or "no message"
            if write and proc.returncode == EXIT_OUTCOME_LOST:
                raise MusterUncertain(f"{label} reached musterd and its outcome was lost (exit {proc.returncode}): "
                                      f"{reason}", code=proc.returncode)
            raise MusterError(f"{label} failed (exit {proc.returncode}): {reason}", code=proc.returncode)
        try:
            value = json.loads(proc.stdout.decode("utf-8", errors="replace"))
        except json.JSONDecodeError:
            raise MusterBadReply(f"{label} printed malformed JSON") from None
        if not isinstance(value, dict):
            raise MusterBadReply(f"{label} printed a JSON {type(value).__name__}, not an object")
        return value

    def _parsed(self, label: str, parse, raw: Any):
        try:
            return parse(raw)
        except MusterError as exc:
            raise MusterError(f"muster ax {label} printed an unexpected reply: {exc}") from None

    def session(self) -> AxSession:
        return self._parsed("session", AxSession.parse, self.call("session"))

    def end_session(self, token: str) -> None:
        """End a gateway session now instead of at its expiry. The token goes on stdin, never in argv."""
        if not token or "\n" in token or "\r" in token:
            raise MusterError("muster ax end-session needs one session token")
        self.call("end-session", stdin=token + "\n", timeout_s=min(self.timeout_s, END_SESSION_TIMEOUT_S))

    def apps(self) -> list[AxApp]:
        raw = self.call("apps").get("apps") or []
        if not isinstance(raw, list):
            raise MusterError("muster ax apps printed an unexpected reply: field apps is not a list")
        return [self._parsed("apps", AxApp.parse, a) for a in raw]

    def snapshot(self, bundle_id: str, max_nodes: int | None = None) -> AxSnapshot:
        if not valid_bundle_id(bundle_id):
            raise MusterError(f"{bundle_id[:80]!r} is not a bundle id")
        args = ["snapshot", bundle_id]
        if max_nodes:
            args += ["--max-nodes", str(max(1, min(int(max_nodes), MAX_NODES_LIMIT)))]
        return self._parsed("snapshot", AxSnapshot.parse, self.call(*args))

    def _write(self, verb: str, ref: str, *extra: str, app: str, op_id: str, stdin: str | None = None) -> AxOutcome:
        """`muster ax <verb> <ref> [extra] --app <bundle> --op <id>`."""
        if not valid_ref(ref):
            raise MusterError(f"{ref[:80]!r} is not a reference")
        if not valid_bundle_id(app):
            raise MusterError(f"{app[:80]!r} is not a bundle id")
        try:
            raw = self.call(verb, ref, *extra, "--app", app, "--op", op_id, stdin=stdin, write=True)
        except MusterBadReply as exc:
            # The command ran to the end, so the write may have been done.
            raise MusterUncertain(f"{exc}; the write may have been done") from None
        try:
            return AxOutcome.parse(raw)
        except MusterError as exc:
            raise MusterUncertain(f"muster ax {verb} printed an unexpected reply: {exc}; "
                                  "the write may have been done") from None

    def press(self, ref: str, op_id: str, *, app: str) -> AxOutcome:
        return self._write("press", ref, app=app, op_id=op_id)

    def focus(self, ref: str, op_id: str, *, app: str) -> AxOutcome:
        return self._write("focus", ref, app=app, op_id=op_id)

    def set_value(self, ref: str, text: str, op_id: str, *, app: str) -> AxOutcome:
        # The text goes on stdin, so it never shows in a process listing.
        return self._write("set-value", ref, app=app, op_id=op_id, stdin=text)

    def key(self, ref: str, key: str, op_id: str, *, app: str) -> AxOutcome:
        if key not in KEYS:
            raise MusterError(f"{key[:40]!r} is not one of {', '.join(KEYS)}")
        return self._write("key", ref, key, app=app, op_id=op_id)
