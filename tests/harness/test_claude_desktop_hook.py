"""A disposable project exercises opt-in, preservation, and rollback."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

apply = runpy.run_path(str(Path(__file__).resolve().parents[2] /
                           "scripts/claude-desktop-hook.py"))["apply"]


class ClaudeDesktopSettings(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / ".claude/settings.local.json"

    def test_empty_and_idempotent(self):
        self.assertEqual(apply(self.path, "status"), "absent")
        self.assertFalse(self.path.exists())
        self.assertEqual(apply(self.path, "enable"), "configured")
        self.assertEqual(apply(self.path, "enable"), "unchanged")
        self.assertEqual(apply(self.path, "status"), "configured")
        self.assertEqual(self.path.stat().st_mode & 0o077, 0)
        self.assertEqual(apply(self.path, "disable"), "removed")
        self.assertEqual(json.loads(self.path.read_text()), {})
        self.assertEqual(apply(self.path, "disable"), "unchanged")

    def test_preserves_other_commands_and_rules(self):
        self.path.parent.mkdir()
        other = {"hooks": [{"type": "command", "command": "example-hook"}]}
        original = {"hooks": {"PermissionRequest": [other], "Stop": [other]},
                    "permissions": {"deny": ["Read(./private)"]}}
        self.path.write_text(json.dumps(original))
        apply(self.path, "enable")
        current = json.loads(self.path.read_text())
        self.assertEqual(current["hooks"]["PermissionRequest"][0], other)
        self.assertEqual(len(current["hooks"]["PermissionRequest"]), 2)
        apply(self.path, "disable")
        self.assertEqual(json.loads(self.path.read_text()), original)

    def test_no_write_on_link_malformed_or_disabled_configuration(self):
        self.path.parent.mkdir()
        for value in ('{', '{"x":1,"x":2}', '{"hooks":[]}', '{"disableAllHooks":true}'):
            self.path.write_text(value)
            with self.assertRaises(ValueError):
                apply(self.path, "enable")
            self.assertEqual(self.path.read_text(), value)
        link = self.path.with_name("link")
        link.symlink_to(self.path)
        with self.assertRaises(ValueError):
            apply(link, "enable")


if __name__ == "__main__":
    unittest.main()
