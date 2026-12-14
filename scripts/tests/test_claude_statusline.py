import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


class ClaudeStatusLine(unittest.TestCase):
    def test_only_windows_persist_and_input_passes_through(self):
        script = Path(__file__).resolve().parents[1] / "claude-statusline.py"
        with tempfile.TemporaryDirectory() as home:
            directory = Path(home) / ".claude"
            directory.mkdir()
            cache = directory / "muster-rate-limits.json"

            def send(data):
                result = subprocess.run([sys.executable, script], env={"HOME": home},
                                        input=data, capture_output=True, check=True)
                self.assertEqual(result.stdout, data)
                self.assertEqual(result.stderr, b"")

            pair = {"used_percentage": 22.5, "resets_at": 1800000000}
            send(json.dumps({"extra": "omit", "rate_limits": {
                "five_hour": dict(pair, extra="omit"),
                "seven_day": {"used_percentage": "text", "resets_at": 10}
            }}).encode())
            self.assertEqual(json.loads(cache.read_bytes()), {"five_hour": pair})
            self.assertEqual(cache.stat().st_mode & 0o777, 0o600)
            send(b"invalid")
            send(b"{}\n")
            self.assertFalse(cache.exists())
