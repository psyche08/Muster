import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import update_launchagent as agent


def result(status, output=""):
    return subprocess.CompletedProcess([], status, output)


def job(state, pid=None):
    text = f"\tpath = {agent.PLIST}\n\tstate = {state}\n"
    if pid:
        text += f"\tpid = {pid}\n"
    return result(0, text + "\tresource coalition = {\n\t\tstate = active\n\t}\n")


class UpdateLaunchAgentTests(unittest.TestCase):
    def test_bootout_can_show_old_pid_then_absence_and_transient_bootstrap_failure(self):
        absent = result(113, "Could not find service")
        with patch.object(agent, "launchctl", side_effect=[
            job("running", 21), job("SIGTERMed", 21), absent, result(5, "I/O error"),
            absent, result(0), job("running", 34)
        ]) as ctl, patch.object(agent.time, "sleep"):
            agent.restore(21)
        actions = [c.args for c in ctl.call_args_list if c.args[0] != "print"]
        self.assertEqual(actions, [("bootstrap", agent.DOMAIN, agent.PLIST)] * 2)

    def test_stopped_job_starts_without_killing_or_reloading(self):
        with patch.object(agent, "launchctl", side_effect=[
            job("not running"), result(0), job("running", 34)
        ]) as ctl, patch.object(agent.time, "sleep"):
            agent.restore(21)
        ctl.assert_any_call("kickstart", agent.SERVICE)
        self.assertEqual(ctl.call_count, 3)

    def test_inspect_errors_and_foreign_jobs_are_not_treated_as_absence(self):
        for reply in (result(1, "Operation not permitted"),
                      result(0, "\tpath = /other.plist\n\tstate = running\n\tpid = 34\n")):
            with patch.object(agent, "launchctl", return_value=reply) as ctl:
                with self.assertRaises(RuntimeError):
                    agent.restore(21)
                ctl.assert_called_once_with("print", agent.SERVICE)

    def test_bootstrap_acknowledgement_alone_cannot_complete_recovery(self):
        with patch.object(agent, "launchctl", side_effect=[
            result(113, "Could not find service"), result(0)
        ]), patch.object(agent.time, "sleep"), patch.object(agent.time, "monotonic", side_effect=[0, 0, 61]):
            with self.assertRaisesRegex(RuntimeError, "timed out"):
                agent.restore(21)


if __name__ == "__main__":
    unittest.main()
