"""Run the opt-in socket fixture in a private X11 display on Linux x64 CI."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from Xlib import X, Xatom, display


def executable(records: Path, test: bool) -> str:
    with records.open() as lines:
        binary, = (r["executable"] for r in map(json.loads, lines)
                   if r.get("executable") and r["profile"]["test"] == test)
    return binary


def sample(x11, viewer: str, phase: str) -> None:
    # GPUI's render_to_image is unavailable on Linux. Read only the test
    # window, after the driver has acknowledged the preceding wait.
    atom = x11.intern_atom("_NET_WM_PID")
    candidates = []
    for window in x11.screen().root.query_tree().children:
        owner = window.get_full_property(atom, Xatom.CARDINAL)
        if owner and window.get_attributes().map_state == X.IsViewable:
            if Path(f"/proc/{owner.value[0]}/exe").resolve() == Path(viewer).resolve():
                candidates.append(window)
    window, = candidates
    size = window.get_geometry()
    # GPUI prefers a 32-bit ARGB visual even on a 24-bit Xvfb root.
    print(phase, "window", size.width, size.height, "depth", size.depth, flush=True)
    assert size.depth in (24, 32) and size.width >= 800 and size.height >= 460
    samples = []
    for x in (1, 2, 3):
        pixel = window.get_image(size.width * x // 4, size.height // 2, 1, 1,
                                 X.ZPixmap, 0xFFFFFF)
        b, g, r = pixel.data[:3]  # Little-endian RGB mask excludes alpha.
        samples.append((r, g, b))
    print(phase, size.width, size.height, samples, flush=True)
    assert all((b > 200 and r < 40 and g < 40) == (phase == "video")
               for r, g, b in samples)


def verify(build: Path, home: Path) -> None:
    test = executable(build / "test-binaries.jsonl", True)
    viewer = executable(build / "viewer.jsonl", False)
    env = dict(os.environ, HOME=str(home), XDG_RUNTIME_DIR=str(home),
               XDG_CONFIG_HOME=str(home), XDG_DATA_HOME=str(home),
               GPUI_KIT_DRIVER="stdin", GPUI_KIT_DRIVER_SIZE="1080x760",
               MUSTER_GPUI_TEST_APP=viewer, MUSTER_GPUI_TEST_REMOTE="1")
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("MUSTER_GPUI_ALLOW_SEND", None)
    # Only the private fixture grants this connection. Its read-only blue
    # frame is generated from a local bitstream, never a desktop capture.
    steps = """wait 2200
click id:remote
wait 600
click id:remote-device-0
wait 500
click id:remote-connect
wait 800
sample confirm
click id:remote-takeover
wait 2000
sample video
click id:remote-end
wait 750
sample ended
"""
    x11 = display.Display()
    with subprocess.Popen([test, "--ignored", "--nocapture", "isolated_window"],
                          cwd=home, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as process:
        for step in steps.splitlines():
            if step.startswith("sample "):
                sample(x11, viewer, step.split()[1])
                continue
            print(step, file=process.stdin, flush=True)
            for line in process.stdout:
                print(line, end="", flush=True)
                if line.startswith("{"):
                    assert json.loads(line)["ok"], step
                    break
            else:
                raise RuntimeError(f"Driver stopped during {step}")
        output, _ = process.communicate("quit\n", timeout=15)
        print(output)
        assert process.returncode == 0 and "1 passed" in output
    x11.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        verify(Path(sys.argv[1]), Path(folder))
