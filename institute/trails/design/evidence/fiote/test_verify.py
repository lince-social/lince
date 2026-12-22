"""The verifier must report partial driver output and continue the other suites."""

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import attempt
import verify


class ReportTests(unittest.TestCase):
    def check_cases(self, cases):
        errors = []
        with tempfile.TemporaryDirectory() as folder:
            report = Path(folder) / "desktop.json"
            report.write_text(json.dumps(dict(
                host="headless", stopped=False, total=len(cases),
                passed=sum(row["passed"] for row in cases), cases=cases,
            )))
            verify.check(report, {row["case"] for row in cases}, "headless", errors)
        return errors

    def test_interrupted_producer_and_blocked_child_keep_their_reasons(self):
        errors = self.check_cases([
            dict(case="create", passed=False, failure={"reason": "process exited"}),
            dict(case="reopen", passed=False, failure={"reason": "input was not verified"}),
            dict(case="later", passed=True, failed_steps=0, steps_total=1, steps_run=1,
                 steps=[dict(step='snapshot "later"', line=7)]),
        ])
        self.assertEqual(len(errors), 3)
        self.assertIn("process exited", errors[0])
        self.assertIn("input was not verified", errors[1])
        self.assertIn("later line 7", errors[2])

    def test_success_requires_complete_step_evidence(self):
        case = dict(case="chat", passed=True, failed_steps=0, steps_total=1,
                    steps=[dict(step="key Enter")])
        self.assertIn("unfinished", self.check_cases([case])[0])
        self.assertEqual(self.check_cases([dict(case, steps_run=1)]), [])


class AttemptTests(unittest.TestCase):
    def test_only_a_fresh_completed_matching_attempt_is_green(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(attempt, "time") as now:
            now.return_value = 500
            path = Path(folder) / "fiote-status.json"
            def read():
                return attempt.reading(path, "round-17", 60)
            self.assertEqual(read(), -1)
            with attempt.recording(path.parent, "round-17"):
                self.assertEqual(read(), 0)
                now.return_value = 565
                self.assertEqual(read(), -1)
            self.assertEqual(read(), 1)
            self.assertEqual(attempt.reading(path, "round-18", 60), -1)
            now.return_value = 630
            self.assertEqual(read(), -1)
            with attempt.recording(path.parent, "round-17") as errors:
                errors.append("missing snapshot")
            self.assertEqual(read(), -1)
            path.write_text("{")
            self.assertEqual(read(), -1)

    def test_interruption_is_a_failure(self):
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaises(KeyboardInterrupt), attempt.recording(Path(folder), "local"):
                raise KeyboardInterrupt()
            path = Path(folder) / "fiote-status.json"
            self.assertEqual(json.loads(path.read_text())["status"], "failed")
            self.assertEqual(attempt.reading(path, "local", 60), -1)


if __name__ == "__main__":
    unittest.main()
