import importlib.util
from pathlib import Path
import subprocess
import tempfile
import time
import unittest
from unittest.mock import patch

script = Path(__file__).resolve().parents[1] / "install-staged-macos.py"
spec = importlib.util.spec_from_file_location("staged_install", script)
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)


class StagedInstallTest(unittest.TestCase):
    def test_reopen_preserves_focus_and_defaults_to_hidden(self):
        for path, flags in [(str(installer.GUI), ()), ("/another/app", ("-n", "-g", "-j"))]:
            with patch.object(installer, "run", return_value=subprocess.CompletedProcess([], 0, path + "\n")) as run:
                with patch.object(installer, "processes", return_value=set()):
                    installer.reopen(installer.gui_is_frontmost())
                run.assert_called_with("open", *flags, installer.APP)
        with patch.object(installer, "run", side_effect=subprocess.TimeoutExpired("probe", 2)):
            self.assertFalse(installer.gui_is_frontmost())

    def test_recovery_leaves_a_running_background_gui_alone(self):
        with patch.object(installer, "processes", return_value={42}), patch.object(installer, "run") as run:
            installer.reopen(False)
            run.assert_not_called()

    def test_job_and_old_process_must_both_disappear(self):
        probes = []
        def probe(fn, deadline, description):
            if "GUI" in description:
                self.assertTrue(fn())
                return
            probes.extend(fn() for _ in range(3))
        missing = subprocess.CompletedProcess([], 113, "", "")
        present = subprocess.CompletedProcess([], 0, "", "")
        with patch.object(installer, "wait_for", side_effect=probe), \
             patch.object(installer, "processes", side_effect=[{42}, set(), set(), set()]), \
             patch.object(installer.os, "kill", side_effect=[None, ProcessLookupError(), ProcessLookupError()]), \
             patch.object(installer, "run", side_effect=[present, present, missing]):
            installer.stop(time.monotonic() + 60)
        self.assertEqual(probes, [False, False, True])

    def test_peer_info_must_match_target_and_clean_build(self):
        sha = "0123456789" * 4
        reply = {"device_id": "host", "commit": sha[:8]}
        self.assertTrue(installer.matches(reply, "host", sha))
        self.assertFalse(installer.matches(reply, "another", sha))
        for bad in ["", "0", "unknown", "76543210", sha[:8] + "-dirty"]:
            self.assertFalse(installer.matches(dict(reply, commit=bad), "host", sha))

    def test_missing_peer_receipt_cannot_complete(self):
        with tempfile.TemporaryDirectory() as tmp:
            missing = Path(tmp) / "ack"
            with self.assertRaises(TimeoutError):
                installer.wait_for(missing.read_text, time.monotonic() + 0.01, "no peer")


if __name__ == "__main__":
    unittest.main()
