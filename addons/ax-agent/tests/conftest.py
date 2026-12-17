from __future__ import annotations

import json
import sys
import time
from dataclasses import dataclass, field, replace
from pathlib import Path
from typing import Any, Awaitable, Callable

import pytest

from ax_agent.muster import AxApp, AxNode, AxOutcome, AxSnapshot
from ax_agent.runner import AgentRequest, AgentResult

APP = "com.example.notes"
TOKEN = "session-token-for-tests"

# A stand-in for `muster`: answers `muster ax ...` from a scenario file and logs
# every call (argv, stdin, environment names) to a JSON-lines file.
FAKE_MUSTER = r'''
import json, os, signal, sys, time
scenario = json.load(open(os.environ["MUSTER_FAKE_SCENARIO"]))
log_path = os.environ["MUSTER_FAKE_LOG"]
argv = sys.argv[1:]
stdin = sys.stdin.read() if sys.stdin is not None else ""
with open(log_path, "a") as fh:
    fh.write(json.dumps({"argv": argv, "stdin": stdin, "env": dict(os.environ)}) + "\n")
if argv[:1] != ["ax"] or len(argv) < 2:
    sys.stderr.write("usage: muster ax <verb>\n")
    sys.exit(2)
verb = argv[1]
time.sleep(scenario.get("sleep", {}).get(verb, 0))
if verb in scenario.get("kill", {}):
    os.kill(os.getpid(), getattr(signal, scenario["kill"][verb]))
fail = scenario.get("fail", {}).get(verb)
if fail:
    sys.stderr.write("warning: first line\n" + fail.get("stderr", "refused") + "\n")
    sys.exit(fail.get("code", 1))
if verb in scenario.get("raw", {}):
    sys.stdout.write(scenario["raw"][verb])
    sys.exit(0)
if verb == "session":
    out = scenario["session"]
elif verb == "apps":
    out = {"apps": scenario["apps"]}
elif verb == "end-session":
    out = {"supported": True, "base_url": "https://api.example.com", "model": "", "auth": "x-api-key",
           "key_stored": True, "apps": [], "message": "the session was ended" if stdin.strip() else "no session"}
elif verb == "snapshot":
    counter = log_path + ".captures"
    n = (int(open(counter).read()) if os.path.exists(counter) else 0) + 1
    open(counter, "w").write(str(n))
    capture = "c%d" % n
    nodes = [dict(node, ref="%s.%d" % (capture, i)) for i, node in enumerate(scenario["nodes"])]
    out = {"pid": 4242, "bundle_id": argv[2], "capture": capture, "window": "Untitled",
           "complete": True, "nodes": nodes}
else:
    op = argv[argv.index("--op") + 1] if "--op" in argv else "generated"
    out = {"status": scenario.get("outcomes", {}).get(verb, "applied"), "op_id": op, "message": "",
           "took_foreground": False, "value": stdin if verb == "set-value" else "",
           "value_read": verb == "set-value", "repeated": False}
print(json.dumps(out))
'''

NODES = [
    {"depth": 0, "role": "AXWindow", "title": "Untitled", "actions": [], "enabled": True},
    {"depth": 1, "role": "AXButton", "title": "Save", "actions": ["AXPress"], "enabled": True},
    {"depth": 1, "role": "AXTextField", "title": "Name", "value": "", "actions": [], "enabled": True,
     "value_settable": True},
    {"depth": 1, "role": "AXTextField", "subrole": "AXSecureTextField", "title": "Password", "actions": [],
     "enabled": True, "secure": True},
]


def app_entry(bundle_id: str = APP, *, allowed: bool = True, refused: str = "", name: str = "Notes") -> dict[str, Any]:
    return {"pid": 4242, "bundle_id": bundle_id, "name": name, "frontmost": False, "allowed": allowed,
            "refused": refused}


@dataclass
class FakeMuster:
    """The fake `muster` executable, its scenario and its call log."""

    path: Path
    scenario_path: Path
    log_path: Path
    scenario: dict[str, Any]

    def save(self) -> None:
        self.scenario_path.write_text(json.dumps(self.scenario))

    def calls(self) -> list[dict[str, Any]]:
        if not self.log_path.exists():
            return []
        return [json.loads(line) for line in self.log_path.read_text().splitlines()]

    def environ(self, **extra: str) -> dict[str, str]:
        return {"PATH": "/usr/bin:/bin", "HOME": str(self.path.parent), "MUSTER_CLI": str(self.path),
                "MUSTER_FAKE_SCENARIO": str(self.scenario_path), "MUSTER_FAKE_LOG": str(self.log_path), **extra}


@pytest.fixture
def fake_muster(tmp_path: Path) -> FakeMuster:
    path = tmp_path / "muster"
    path.write_text(f"#!{sys.executable}\n{FAKE_MUSTER}")
    path.chmod(0o755)
    fake = FakeMuster(path=path, scenario_path=tmp_path / "scenario.json", log_path=tmp_path / "calls.jsonl",
                      scenario={
                          "session": {"base_url": "http://127.0.0.1:47611", "token": TOKEN, "model": "",
                                      "expires_unix": int(time.time()) + 3600},
                          "apps": [app_entry(), app_entry("com.example.mail", allowed=False, refused="not on the list")],
                          "nodes": NODES,
                      })
    fake.save()
    return fake


def snapshot(capture: str = "c1", nodes: list[dict[str, Any]] | None = None, bundle_id: str = APP) -> AxSnapshot:
    raw_nodes = [dict(n, ref=f"{capture}.{i}") for i, n in enumerate(NODES if nodes is None else nodes)]
    return AxSnapshot.parse({"pid": 4242, "bundle_id": bundle_id, "capture": capture, "window": "Untitled",
                             "complete": True, "nodes": raw_nodes})


@dataclass
class FakeCli:
    """An in-process MusterCli: numbered captures, scripted outcomes, a call log."""

    apps_list: list[AxApp] = field(default_factory=lambda: [AxApp.parse(app_entry())])
    outcomes: list[Any] = field(default_factory=list)  # AxOutcome, status string, or an exception
    calls: list[tuple] = field(default_factory=list)
    captures: int = 0
    nodes: list[dict[str, Any]] | None = None  # None: NODES

    def apps(self) -> list[AxApp]:
        self.calls.append(("apps",))
        return self.apps_list

    def snapshot(self, bundle_id: str, max_nodes: int | None = None) -> AxSnapshot:
        self.calls.append(("snapshot", bundle_id, max_nodes))
        self.captures += 1
        return snapshot(f"c{self.captures}", nodes=self.nodes, bundle_id=bundle_id)

    def _outcome(self, verb: str, ref: str, op_id: str, app: str, *extra: Any) -> AxOutcome:
        # (verb, ref, *extra, app, op_id): the op id is always last.
        self.calls.append((verb, ref, *extra, app, op_id))
        nxt = self.outcomes.pop(0) if self.outcomes else "applied"
        if isinstance(nxt, BaseException):
            raise nxt
        if isinstance(nxt, AxOutcome):
            return replace(nxt, op_id=op_id)
        read_back = verb == "set_value"
        return AxOutcome(status=nxt, op_id=op_id, value=extra[0] if read_back else "", value_read=read_back)

    def press(self, ref: str, op_id: str, *, app: str) -> AxOutcome:
        return self._outcome("press", ref, op_id, app)

    def focus(self, ref: str, op_id: str, *, app: str) -> AxOutcome:
        return self._outcome("focus", ref, op_id, app)

    def set_value(self, ref: str, text: str, op_id: str, *, app: str) -> AxOutcome:
        return self._outcome("set_value", ref, op_id, app, text)

    def key(self, ref: str, key: str, op_id: str, *, app: str) -> AxOutcome:
        return self._outcome("key", ref, op_id, app, key)

    def end_session(self, token: str) -> None:
        self.calls.append(("end_session", token))


def text_of(result: dict[str, Any]) -> str:
    return "\n".join(c["text"] for c in result["content"])


@dataclass
class FakeRunner:
    """Plays the model: calls the AX tools from a script, then returns a result."""

    script: Callable[[AgentRequest], Awaitable[AgentResult]]
    env: dict[str, str] = field(default_factory=dict)
    requests: list[AgentRequest] = field(default_factory=list)

    async def run(self, request: AgentRequest) -> AgentResult:
        self.requests.append(request)
        return await self.script(request)


def node(**kw: Any) -> AxNode:
    base: dict[str, Any] = {"ref": "c1.0", "depth": 0, "role": "AXButton"}
    base.update(kw)
    return AxNode.parse(base)
