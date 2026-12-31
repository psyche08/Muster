"""Run the opt-in socket fixture in a private X11 display on Linux x64 CI."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from PIL import Image


def executable(records: Path, test: bool) -> str:
    with records.open() as lines:
        binary, = (r["executable"] for r in map(json.loads, lines)
                   if r.get("executable") and r["profile"]["test"] == test)
    return binary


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
    steps = f"""wait 2200
click id:remote
wait 600
click id:remote-device-0
wait 500
click id:remote-connect
wait 800
screenshot {home}/confirm.png
click id:remote-takeover
wait 2000
screenshot {home}/video.png
click id:remote-end
wait 750
screenshot {home}/ended.png
quit
"""
    output = subprocess.run([test, "--ignored", "--nocapture", "isolated_window"],
                            cwd=home, env=env, input=steps, capture_output=True,
                            text=True, timeout=60)
    print(output.stdout, output.stderr)
    output.check_returncode()
    assert "1 passed" in output.stdout and '"ok":false' not in output.stdout
    for name in ("confirm", "video", "ended"):
        with Image.open(home / f"{name}.png") as im:
            width, height = im.size
            samples = [im.getpixel((width * x // 4, height // 2))[:3] for x in (1, 2, 3)]
            print(name, im.size, samples)
            assert all((b > 200 and r < 40 and g < 40) == (name == "video")
                       for r, g, b in samples)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        verify(Path(sys.argv[1]), Path(folder))
