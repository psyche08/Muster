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


class Fixture:
    """One running fixture app and the events it reported."""

    def __init__(self, kind, options, rows, scratch):
        self.kind, self.scratch = kind, pathlib.Path(tempfile.mkdtemp(dir=scratch))
        self.marker = str(self.scratch)
        environment = {}
        if kind == "native":
            self.source = LogFile(self.scratch / "events.jsonl")
            app, arguments = options.native, []
            environment = {"AX_FIXTURE_LOG": str(self.source.path), "AX_FIXTURE_ROWS": str(rows)}
            self.executable = "AXFixture"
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
        executable = str(pathlib.Path(app) / "Contents/MacOS" / info["CFBundleExecutable"])
        command = ["open", "-g", "-n"]
        for name, value in environment.items():
            command += ["--env", f"{name}={value}"]
        before = self.pids(executable)
        subprocess.run([*command, app, *(["--args", *arguments] if arguments else [])], check=True)
        deadline = time.monotonic() + 30
        self.pid = None
        while time.monotonic() < deadline and not (self.pid and self.source.read()):
            started = self.pids(executable) - before
            self.pid = min(started) if started else None
            time.sleep(0.1)
        if not self.pid or not self.source.read():
            self.quit()
            raise RuntimeError(f"the {kind} fixture did not start")

    @staticmethod
    def pids(executable):
        listing = subprocess.run(["ps", "-axo", "pid=,comm="], capture_output=True, text=True).stdout
        rows = (line.strip().split(None, 1) for line in listing.splitlines())
        return {int(row[0]) for row in rows if len(row) == 2 and row[1] == executable}

    def quit(self):
        if self.pid:
            try:
                os.kill(self.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass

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
        self.process.stdin.close()
        self.process.wait(10)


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
        self.took_foreground = False

    def case(self, name, passed, **detail):
        self.cases.append({"case": name, "passed": bool(passed), **detail})

    def tree(self, until=None, seconds=6.0):
        """Captures until `until` holds; how long and how many reads it took."""
        started, reads = time.monotonic(), 0
        while True:
            reads += 1
            reply = self.driver.capture()
            self.took_foreground |= reply["took_foreground"]
            nodes = reply.get("nodes", [])
            if until is None or until(nodes) or time.monotonic() - started > seconds:
                elapsed = round((time.monotonic() - started) * 1000)
                return nodes, {"reads": reads, "ms": elapsed, "complete": reply.get("complete"),
                               "count": reply.get("count", 0), "error": reply.get("error")}

    def act(self, node, act, text=""):
        reply = self.driver.act(node, act, text)
        self.took_foreground |= reply["took_foreground"]
        return reply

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
        first = self.driver.capture()
        self.took_foreground |= first["took_foreground"]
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
            nodes, read = self.tree(lambda n: find(n, "AXButton", "Late"))
            self.case("tree: content added later", find(nodes, "AXButton", "Late"), **read)
        self.secure(nodes)
        self.press(nodes)
        self.focus_and_type(nodes)
        self.numbers()
        self.keys()
        self.stale()
        if fixture.kind == "native":
            updates = fixture.state().get("menuUpdates")
            self.case("read: a closed menu's delegate never ran", updates == 0, updates=updates)
        self.blocked()
        self.case("background: never took the foreground", not self.took_foreground)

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
        """An app that stopped answering costs a bounded wait, and nothing after."""
        os.kill(self.fixture.pid, signal.SIGSTOP)
        try:
            reply = self.driver.capture(budget_ms=5000)
        finally:
            os.kill(self.fixture.pid, signal.SIGCONT)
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
        # What was claimed must match what happened: applied means it landed.
        self.case("key: the outcome is honest", reply.get("status") != "applied" or landed,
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


def percentile(values, fraction):
    return sorted(values)[min(len(values) - 1, int(len(values) * fraction))]


def performance(options, kind, backends, scratch):
    """Warm full reads of a large window, the backends taking turns."""
    fixture = Fixture(kind, options, options.rows, scratch)
    drivers = {name: Driver(options.driver, name, fixture.pid) for name in backends}
    samples = {name: [] for name in backends}
    counts = {}
    try:
        last = f"Open {options.rows - 1}"
        for name, driver in drivers.items():
            Run(fixture, driver).tree(lambda nodes: find(nodes, "AXButton", last), 10)
        for turn in range(options.samples):
            order = backends if turn % 2 == 0 else backends[::-1]
            for name in order:
                reply = drivers[name].capture(max=4000, quiet=True)
                samples[name].append(reply["us"] / 1000)
                counts[name] = (reply.get("count"), reply.get("complete"))
    finally:
        for driver in drivers.values():
            driver.close()
        fixture.quit()
    return {
        name: {
            "samples": len(values), "nodes": counts[name][0], "complete": counts[name][1],
            "median_ms": round(statistics.median(values), 1),
            "p95_ms": round(percentile(values, 0.95), 1), "min_ms": round(min(values), 1),
        }
        for name, values in samples.items()
    }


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
    backends = options.backends.split(",")
    kinds = [kind for kind in ("native", "electron", "chromium") if getattr(options, kind)]
    report = {"macos": subprocess.run(["sw_vers", "-productVersion"], capture_output=True,
                                      text=True).stdout.strip(), "apps": {}, "cases": []}
    with tempfile.TemporaryDirectory(prefix="ax-backend-", ignore_cleanup_errors=True) as scratch:
        for kind in kinds:
            for turn in range(options.rounds):
                for backend in backends if turn % 2 == 0 else backends[::-1]:
                    fixture = Fixture(kind, options, 40, scratch)
                    driver = Driver(options.driver, backend, fixture.pid)
                    report["apps"][kind] = fixture.version
                    run = Run(fixture, driver)
                    try:
                        run.all()
                    except Exception as error:  # the next round still runs
                        run.case("the run finished", False, error=repr(error))
                    finally:
                        driver.close()
                        fixture.quit()
                    for case in run.cases:
                        report["cases"].append({"app": kind, "backend": backend, "round": turn, **case})
        if options.samples:
            report["performance"] = {k: performance(options, k, backends, scratch) for k in kinds}
        time.sleep(1)
    pathlib.Path(options.out).write_text(json.dumps(report, ensure_ascii=False, indent=1))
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
