#!/usr/bin/env python3
"""Compares the AX agent's backends on this harness's own fixture apps.

It launches an AppKit app, an Electron app and a Chromium browser in the
background, drives each through the `ax_backend` example with each backend,
and judges every case by what the fixture itself received. It touches no
other app and quits only the processes it started. See README.md.
"""

import argparse
import http.server
import json
import os
import pathlib
import plistlib
import re
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time

HERE = pathlib.Path(__file__).resolve().parent
TEXT = "Zo\u00eb \u4f60\u597d \U0001f600 'quoted' \u00e9"
SECRET = "hunter2-fixture"
VALUE_WAIT = 3.0


class Sink:
    """The fixture page and what it reports, over loopback."""

    def __init__(self):
        self.events, self.lock = [], threading.Lock()
        sink = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                body = (HERE / "web/index.html").read_bytes()
                if self.path.split("?")[0] != "/":
                    return self.send_error(404)
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_POST(self):
                event = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                with sink.lock:
                    sink.events.append(event)
                self.send_response(204)
                self.end_headers()

            def log_message(self, *_):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_port}/"

    def read(self):
        with self.lock:
            return list(self.events)


class LogFile:
    def __init__(self, path):
        self.path = path
        path.write_text("")

    def read(self):
        lines = self.path.read_text().splitlines()
        return [json.loads(line) for line in lines if line.endswith("}")]


def locked():
    """While the screen is locked, Accessibility shows no app's windows."""
    tree = subprocess.run(["ioreg", "-n", "Root", "-d1", "-a"], capture_output=True).stdout
    users = plistlib.loads(tree).get("IOConsoleUsers", [])
    return any(user.get("CGSSessionScreenIsLocked") for user in users)


class Foreground(threading.Thread):
    """Which process macOS has in front, asked of Launch Services ten times a
    second. The driver cannot tell: AppKit's answer in a process without a run
    loop never changes."""

    def __init__(self):
        super().__init__(daemon=True)
        self.seen, self.stopped = {}, threading.Event()

    @staticmethod
    def pid():
        front = subprocess.run(["lsappinfo", "front"], capture_output=True, text=True).stdout.strip()
        info = subprocess.run(["lsappinfo", "info", "-only", "pid", front], capture_output=True,
                              text=True).stdout
        found = re.search(r'pid"?\s*=\s*(\d+)', info)
        return int(found[1]) if found else None

    def run(self):
        while not self.stopped.wait(0.1):
            pid = self.pid()
            self.seen[pid] = self.seen.get(pid, 0) + 1


class Fixture:
    """One running fixture app and the events it reported."""

    def __init__(self, kind, options, rows, scratch):
        self.kind, self.scratch = kind, pathlib.Path(tempfile.mkdtemp(dir=scratch))
        self.marker = str(self.scratch)
        environment = {}
        if kind == "native":
            self.source = LogFile(self.scratch / "events.jsonl")
            app, arguments = options.native, [self.marker]
            environment = {"AX_FIXTURE_LOG": str(self.source.path), "AX_FIXTURE_ROWS": str(rows)}
        else:
            self.source = Sink()
            url = f"{self.source.url}?rows={rows}"
            if kind == "electron":
                app = options.electron
                arguments = [str(HERE / "electron"), f"--user-data-dir={self.marker}"]
                environment = {"AX_FIXTURE_URL": url}
            else:
                app = options.chromium
                arguments = [
                    f"--app={url}", f"--user-data-dir={self.marker}", "--no-first-run",
                    "--no-default-browser-check", "--use-mock-keychain", "--disable-sync",
                ]
        info = plistlib.loads((pathlib.Path(app) / "Contents/Info.plist").read_bytes())
        self.version = info.get("CFBundleShortVersionString", "")
        self.executable = str(pathlib.Path(app) / "Contents/MacOS" / info["CFBundleExecutable"])
        command = ["open", "-g", "-n"]
        for name, value in environment.items():
            command += ["--env", f"{name}={value}"]
        subprocess.run([*command, app, "--args", *arguments], check=True)
        deadline = time.monotonic() + 30
        self.pid = None
        while time.monotonic() < deadline and not (self.pid and self.source.read()):
            self.pid = self.find()
            time.sleep(0.1)
        if not self.pid or not self.source.read():
            self.quit()
            raise RuntimeError(f"the {kind} fixture did not start")

    def find(self):
        """The main process that was started with this run's own directory."""
        listing = subprocess.run(["ps", "-axww", "-o", "pid=,args="], capture_output=True, text=True)
        for line in listing.stdout.splitlines():
            pid, _, arguments = line.strip().partition(" ")
            if arguments.startswith(self.executable + " ") and self.marker in arguments:
                return int(pid)
        return None

    def signal(self, number):
        """Only to the process this run started, looked up again each time."""
        if self.pid is None or self.find() != self.pid:
            return False
        os.kill(self.pid, number)
        return True

    def quit(self):
        self.pid = self.pid or self.find()
        if self.signal(signal.SIGTERM) and not self.wait(lambda: self.find() is None, 5):
            self.signal(signal.SIGKILL)

    def state(self):
        events = self.source.read()
        return events[-1]["state"] if events else {}

    def count(self, kind, target):
        return sum(1 for e in self.source.read() if e["kind"] == kind and e["target"] == target)

    def wait(self, check, seconds=VALUE_WAIT):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if check():
                return True
            time.sleep(0.05)
        return check()


class Driver:
    def __init__(self, path, backend, pid):
        self.pid = pid
        self.process = subprocess.Popen(
            [path, backend], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
        )

    def ask(self, **command):
        self.process.stdin.write(json.dumps({"pid": self.pid, **command}) + "\n")
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError(f"the driver exited with {self.process.wait()}")
        return json.loads(line)

    def capture(self, **options):
        return self.ask(op="capture", **options)

    def act(self, node, act, text=""):
        return self.ask(op="act", index=node["index"], act=act, text=text)

    def close(self):
        try:
            self.process.stdin.close()
        except BrokenPipeError:
            pass
        try:
            self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()


def label(node):
    return node["title"] or node["description"]


def find(nodes, role, *names):
    """The one element a model would choose: by role and visible name."""
    for node in nodes:
        if node["role"] == role and (
            label(node) in names or node["placeholder"] in names or node["identifier"] in names
        ):
            return node
    return None


class Run:
    def __init__(self, fixture, driver):
        self.fixture, self.driver, self.cases = fixture, driver, []
        self.foreground = Foreground()

    def case(self, name, passed, **detail):
        self.cases.append({"case": name, "passed": bool(passed), **detail})

    def tree(self, until=None, seconds=6.0):
        """Captures until `until` holds; how long and how many reads it took."""
        started, reads = time.monotonic(), 0
        while True:
            reads += 1
            reply = self.driver.capture()
            nodes = reply.get("nodes", [])
            if until is None or until(nodes) or time.monotonic() - started > seconds:
                elapsed = round((time.monotonic() - started) * 1000)
                return nodes, {"reads": reads, "ms": elapsed, "complete": reply.get("complete"),
                               "count": reply.get("count", 0), "error": reply.get("error")}

    def act(self, node, act, text=""):
        return self.driver.act(node, act, text)

    def fields(self, nodes):
        if self.fixture.kind == "native":
            return {
                "slider": find(nodes, "AXSlider", "slider"),
                "name": find(nodes, "AXTextField", "name", "Your name"),
                "notes": find(nodes, "AXTextArea", "notes"),
                "secret": find(nodes, "AXTextField", "secret"),
            }
        return {
            "slider": find(nodes, "AXSlider", "Volume"),
            "number": find(nodes, "AXIncrementor", "Quantity"),
            "name": find(nodes, "AXTextField", "Name"),
            "notes": find(nodes, "AXTextArea", "Notes"),
            "editor": find(nodes, "AXTextArea", "Editor"),
            "secret": find(nodes, "AXTextField", "Password"),
        }

    def all(self):
        fixture = self.fixture
        # A fresh driver process and a fresh app: the first read is cold.
        self.foreground.start()
        first = self.driver.capture()
        found = find(first.get("nodes", []), "AXButton", "Increment") is not None
        self.case("tree: first read finds the button", found, ms=round(first["us"] / 1000),
                  count=first.get("count", 0), complete=first.get("complete"),
                  error=first.get("error"))
        whole = lambda nodes: find(nodes, "AXButton", "Increment") and find(nodes, "AXButton", "Open 39")
        nodes, read = self.tree(whole)
        self.case("tree: whole window", whole(nodes), **read)
        if not whole(nodes):
            return
        if fixture.kind != "native":
            self.case("tree: inside an iframe", find(nodes, "AXButton", "Inner"))
            early = find(nodes, "AXButton", "Late")
            self.act(find(nodes, "AXButton", "Load more"), "press")
            fixture.wait(lambda: fixture.count("click", "load") == 1)
            nodes, read = self.tree()
            self.case("tree: new contents are in the next read",
                      not early and find(nodes, "AXButton", "Late"), **read)
        self.secure(nodes)
        self.press(nodes)
        self.focus_and_type(nodes)
        self.numbers()
        self.keys()
        self.stale()
        if fixture.kind == "native":
            time.sleep(0.3)
            reads = fixture.state().get("menuReads")
            self.case("read: a closed menu is not asked for its items", reads == 0, reads=reads)
            self.slow()
        self.blocked()
        time.sleep(0.5)
        self.foreground.stopped.set()
        self.foreground.join()
        front = self.foreground.seen
        self.case("background: never took the foreground",
                  fixture.pid not in front and None not in front and sum(front.values()) > 20
                  and not any(e["state"].get("active") for e in fixture.source.read()),
                  samples=sum(front.values()), fixture=front.get(fixture.pid, 0),
                  unknown=front.get(None, 0))

    def secure(self, nodes):
        field = self.fields(nodes)["secret"]
        leaked = [n for n in nodes if SECRET in json.dumps(n, ensure_ascii=False)]
        self.case("secure: flagged, no value, not settable",
                  field and field["secure"] and not field["value"] and not field["value_settable"]
                  and not leaked)

    def press(self, nodes):
        fixture = self.fixture
        for turn in range(3):
            before = fixture.count("click", "increment")
            reply = self.act(find(nodes, "AXButton", "Increment"), "press")
            fixture.wait(lambda: fixture.count("click", "increment") > before)
            time.sleep(0.4)  # a second delivery would show by now
            clicks = fixture.count("click", "increment") - before
            self.case(f"press: button, exactly once ({turn + 1})",
                      reply.get("status") == "applied" and clicks == 1,
                      clicks=clicks, reply=reply)
        nodes, _ = self.tree()
        check = find(nodes, "AXCheckBox", "Subscribe", "check")
        reply = self.act(check, "press") if check else {}
        done = fixture.wait(lambda: fixture.state().get("check") is True)
        nodes, _ = self.tree()
        after = find(nodes, "AXCheckBox", "Subscribe", "check") or {}
        self.case("press: checkbox, and its value reads back",
                  done and after.get("value") in ("1", "true"), reply=reply, value=after.get("value"))
        disabled = find(nodes, "AXButton", "Disabled")
        self.case("read: a disabled button says so", disabled and not disabled["enabled"])

    def focus_and_type(self, nodes):
        fixture = self.fixture
        for name in ("name", "notes", "editor"):
            nodes, _ = self.tree()
            node = self.fields(nodes).get(name)
            if name == "editor" and fixture.kind == "native":
                continue
            if not node:
                self.case(f"focus: {name}", False, error="not in the tree")
                continue
            reply = self.act(node, "focus")
            landed = fixture.wait(lambda: fixture.state().get("focus") == name)
            self.case(f"focus: {name}, the app has it there", reply.get("status") == "applied" and landed,
                      reply=reply, fixture_focus=fixture.state().get("focus"))
            # A key goes only to the element the app itself names as focused.
            confirmed = self.driver.ask(op="focused", index=node["index"])["ok"]
            self.case(f"focus: {name}, the app names it", confirmed)
            text = f"{TEXT}\nsecond line" if name != "name" else TEXT
            reply = self.act(node, "set", text)
            landed = fixture.wait(lambda: fixture.state().get(name, "").strip("\n") == text)
            again = self.driver.ask(op="read", index=node["index"])
            value = again.get("node", {}).get("value")
            self.case(f"set value: {name}, the app has the text", landed, reply=reply,
                      fixture_value=fixture.state().get(name))
            self.case(f"set value: {name}, reads back", value == text and reply.get("value") == text,
                      reply=reply.get("value"), read=value)

    def numbers(self):
        """Controls that hold a number: a slider, and a number field."""
        fixture = self.fixture
        for name, number in (("slider", 42), ("number", 7)):
            if name == "number" and fixture.kind == "native":
                continue
            nodes, _ = self.tree()
            node = self.fields(nodes)[name]
            reply = self.act(node, "set", str(number))
            landed = fixture.wait(lambda: float(fixture.state().get(name) or 0) == number)
            self.case(f"set value: {name}, the app has the number", landed, reply=reply,
                      fixture_value=fixture.state().get(name))
            self.case(f"set value: {name}, reads back", reply.get("value") == str(number), reply=reply)
        nodes, _ = self.tree()
        before = fixture.state().get("slider")
        reply = self.act(self.fields(nodes)["slider"], "set", "loud")
        time.sleep(0.4)
        self.case("set value: a slider takes no words, and says so",
                  reply.get("status") != "applied" and fixture.state().get("slider") == before,
                  reply=reply, fixture_value=fixture.state().get("slider"))

    def blocked(self):
        """An app that stopped answering costs a bounded wait, and a write to
        it is never reported as not made when it was."""
        fixture = self.fixture
        nodes, _ = self.tree()
        button = find(nodes, "AXButton", "Increment")
        clicks = fixture.count("click", "increment")
        for act, node, text in (("press", button, ""), ("set", self.fields(nodes)["name"], "late")):
            fixture.signal(signal.SIGSTOP)
            try:
                reply = self.act(node, act, text)
            finally:
                fixture.signal(signal.SIGCONT)
            time.sleep(1)
            if act == "press":
                landed = fixture.count("click", "increment") - clicks
            else:
                landed = int(fixture.state().get("name") == text)
            status = reply.get("status")
            self.case(f"blocked app: a {act} that landed is not reported as not made",
                      landed <= 1 and (status == "unknown" or status == "not_done" and not landed),
                      landed=landed, reply=reply)
        fixture.signal(signal.SIGSTOP)
        try:
            reply = self.driver.capture(budget_ms=5000)
        finally:
            fixture.signal(signal.SIGCONT)
        seconds = reply["us"] / 1e6
        self.case("blocked app: refused within three seconds", not reply["ok"] and seconds < 3,
                  ms=round(seconds * 1000), error=reply.get("error"), count=reply.get("count"))
        nodes, read = self.tree(lambda nodes: find(nodes, "AXButton", "Increment"))
        self.case("blocked app: read again once it answers",
                  find(nodes, "AXButton", "Increment"), **read)

    def keys(self):
        """One key to the background app, judged by its own keydown and text."""
        fixture = self.fixture
        nodes, _ = self.tree()
        node = self.fields(nodes)["name"]
        self.act(node, "set", "abc")
        fixture.wait(lambda: fixture.state().get("name") == "abc")
        self.act(node, "focus")
        fixture.wait(lambda: fixture.state().get("focus") == "name")
        before = sum(1 for e in fixture.source.read() if e["kind"] == "keydown")
        reply = self.act(node, "key", "Backspace")
        landed = fixture.wait(lambda: len(fixture.state().get("name", "abc")) < 3)
        time.sleep(0.4)
        after = sum(1 for e in fixture.source.read() if e["kind"] == "keydown")
        self.case("key: backspace edits the focused field once",
                  landed and len(fixture.state()["name"]) == 2, keydowns=after - before, reply=reply,
                  fixture_value=fixture.state().get("name"))
        # What was claimed must match what happened, either way.
        honest = {"applied": landed, "not_done": not landed and after == before, "unknown": True}
        self.case("key: the outcome is honest", honest.get(reply.get("status"), False),
                  reply=reply, landed=landed)

    def stale(self):
        """An element whose control was replaced must not pass for it."""
        nodes, _ = self.tree()
        button = find(nodes, "AXButton", "Replace")
        reply = self.act(button, "press")
        clicked = self.fixture.wait(lambda: self.fixture.count("click", "replace") == 1)
        # Read at once: this is the check a second write would rely on.
        again = self.driver.ask(op="read", index=button["index"])
        same = again.get("ok") and label(again["node"]) == "Replace"
        self.case("stale: a control just replaced is noticed", clicked and not same, clicked=clicked,
                  reply=reply, read=again)
        reply = self.act(button, "press")
        time.sleep(0.5)
        self.case("stale: a press on it does not reach the new one",
                  self.fixture.count("click", "replaced") == 0, reply=reply)

    def slow(self):
        """One element that takes over a second must not hide the others."""
        nodes, _ = self.tree()
        self.act(find(nodes, "AXButton", "Make slow"), "press")
        self.fixture.wait(lambda: self.fixture.count("click", "slow") == 1)
        reply = self.driver.capture()
        nodes = reply.get("nodes", [])
        self.case("slow element: the rest of the window is still read",
                  find(nodes, "AXButton", "Open 39") and reply.get("complete") is False,
                  ms=round(reply["us"] / 1000), count=reply.get("count"),
                  complete=reply.get("complete"), error=reply.get("error"))
        # The app takes the value, but only after the backend gave up.
        nodes, _ = self.tree()
        field = next(n for n in nodes if label(n) == "Slow field")
        reply = self.act(field, "set", "once")
        self.fixture.wait(lambda: self.fixture.state().get("slowWrites", 0) >= 1)
        time.sleep(2)
        state = self.fixture.state()
        self.case("slow write: sent once, and the outcome is unknown",
                  state["slowWrites"] == 1 and state["slowText"] == "once"
                  and reply.get("status") == "unknown", writes=state["slowWrites"], reply=reply)


def percentile(values, fraction):
    return sorted(values)[min(len(values) - 1, int(len(values) * fraction))]


def performance(options, kind, backends, scratch):
    """Warm full reads of a large window, the backends taking turns."""
    fixture = Fixture(kind, options, options.rows, scratch)
    drivers = {}
    samples = {name: [] for name in backends}
    counts = {}
    try:
        drivers.update((name, Driver(options.driver, name, fixture.pid)) for name in backends)
        last = f"Open {options.rows - 1}"
        for name, driver in drivers.items():
            Run(fixture, driver).tree(lambda nodes: find(nodes, "AXButton", last), 10)
        for turn in range(options.samples):
            order = backends if turn % 2 == 0 else backends[::-1]
            for name in order:
                reply = drivers[name].capture(max=4000, quiet=True)
                count = reply.get("count", 0)
                # A browser's own controls come and go by one or two.
                first = counts.setdefault(name, count)
                if not reply.get("complete") or abs(count - first) > first / 100:
                    raise RuntimeError(f"not a timing of the whole window: {name} {first} {reply}")
                samples[name].append(reply["us"] / 1000)
    finally:
        fixture.quit()
        for driver in drivers.values():
            driver.close()
    return {
        name: {
            "samples": len(values), "nodes": counts[name],
            "median_ms": round(statistics.median(values), 1),
            "p95_ms": round(percentile(values, 0.95), 1), "min_ms": round(min(values), 1),
        }
        for name, values in samples.items()
    }


def one(kind, backend, options, scratch, report):
    """All cases on a new app with a new driver process."""
    fixture = Fixture(kind, options, 40, scratch)
    run = driver = None
    try:
        report["apps"][kind] = fixture.version
        driver = Driver(options.driver, backend, fixture.pid)
        run = Run(fixture, driver)
        run.all()
    except Exception as error:  # the next round still runs
        if run is None:
            raise
        run.case("the run finished", False, error=repr(error))
    finally:
        fixture.quit()
        if run:
            run.foreground.stopped.set()
        if driver:
            driver.close()
    return run.cases


def save(options, report):
    pathlib.Path(options.out).write_text(json.dumps(report, ensure_ascii=False, indent=1))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", required=True, help="the built ax_backend example")
    parser.add_argument("--native", help="AXFixture.app, built by build_native.sh")
    parser.add_argument("--electron", help="an Electron.app to run the page in")
    parser.add_argument("--chromium", help="a Chromium or Chrome app to run the page in")
    parser.add_argument("--backends", default="native,cua")
    parser.add_argument("--rounds", type=int, default=3, help="fresh app launches per backend")
    parser.add_argument("--rows", type=int, default=400, help="rows in the performance window")
    parser.add_argument("--samples", type=int, default=20, help="warm reads per backend")
    parser.add_argument("--out", required=True, help="where the JSON evidence goes")
    options = parser.parse_args()
    for name in ("driver", "native", "electron", "chromium"):
        path = getattr(options, name)
        if path:
            setattr(options, name, str(pathlib.Path(path).resolve(strict=True)))
    if locked():
        sys.exit("unlock the screen first")
    backends = options.backends.split(",")
    kinds = [kind for kind in ("native", "electron", "chromium") if getattr(options, kind)]
    report = {"macos": subprocess.run(["sw_vers", "-productVersion"], capture_output=True,
                                      text=True).stdout.strip(), "apps": {}, "cases": []}
    with tempfile.TemporaryDirectory(prefix="ax-backend-", ignore_cleanup_errors=True) as scratch:
        for kind in kinds:
            for turn in range(options.rounds):
                for backend in backends if turn % 2 == 0 else backends[::-1]:
                    run = one(kind, backend, options, scratch, report)
                    if locked():
                        # Any case may have run without windows: none counts.
                        report["stopped"] = f"screen locked in {kind} round {turn}, {backend}"
                        save(options, report)
                        sys.exit(report["stopped"])
                    for case in run:
                        report["cases"].append({"app": kind, "backend": backend, "round": turn, **case})
                    save(options, report)
        if options.samples:
            report["performance"] = {k: performance(options, k, backends, scratch) for k in kinds}
            if locked():
                sys.exit("screen locked while measuring")
        time.sleep(1)
    save(options, report)
    table = {}
    for case in report["cases"]:
        key = (case["app"], case["case"])
        passed = table.setdefault(key, {}).setdefault(case["backend"], [])
        passed.append(case["passed"])
    for (app, name), results in table.items():
        cells = "  ".join(f"{b}={sum(results.get(b, []))}/{len(results.get(b, []))}" for b in backends)
        print(f"{app:9} {name:52} {cells}")
    for app, numbers in report.get("performance", {}).items():
        for backend, row in numbers.items():
            print(f"{app:9} {backend:7} {row}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
