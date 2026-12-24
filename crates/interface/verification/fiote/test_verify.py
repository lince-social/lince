"""The verifier must report partial driver output and continue the other suites."""

import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import attempt
import round_status
import verify


class DrawingTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "linux", "Linux MCP socket paths")
    def test_long_temporary_root_still_allows_a_private_pairing_socket(self):
        def bind_pairing(args, home):
            self.assertEqual(home.stat().st_mode & 0o077, 0)
            directory = home / "RUNTIME_DIR" / f"lince-ui-{os.geteuid()}"
            directory.mkdir(parents=True, mode=0o700)
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener:
                listener.bind(str(directory / ("mcp_" + "a" * 26 + ".sock")))
            return []

        with tempfile.TemporaryDirectory() as root:
            nested = Path(root) / ("long-" * 20)
            nested.mkdir()
            argv = ["verify.py", sys.executable, "--agent", sys.executable, "--out", root]
            with patch.object(tempfile, "tempdir", str(nested)), patch.object(sys, "argv", argv), \
                    patch.object(verify, "verify", side_effect=bind_pairing) as drive:
                self.assertEqual(verify.main(), 0)
                drive.assert_called_once()
                self.assertFalse(drive.call_args.args[1].exists())

    def test_generated_voice_checks_match_the_four_rendered_presets(self):
        # Use the mounted button measurements independently of the generator's
        # formula. Exercise the actual case generation before starting a driver.
        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder)
            subprocess.run([sys.executable, "-B", verify.HERE / "review.py", out], check=True)
            for preset, observed in (("dark", 30), ("light", 30), ("moss", 32.3), ("pink", 34.9)):
                case = (out / f"instructions-{preset}.case").read_text().splitlines()
                for name in ("Check microphone (3 seconds)", "Download Speech model"):
                    with self.subTest(preset=preset, button=name):
                        prefix = f'expect button "{name}" in "Fiote Castle" height '
                        checks = [line.removeprefix(prefix) for line in case if line.startswith(prefix)]
                        self.assertEqual(len(checks), 1)
                        height, tolerance = checks[0].split(" within ")
                        self.assertLessEqual(float(tolerance), 0.5)
                        self.assertAlmostEqual(float(height), observed, delta=float(tolerance))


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


@unittest.skipUnless(os.name == "posix", "Unix Command")
class RoundTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.config = self.root / "checks.json"
        self.sha = "a" * 40
        self.spec = dict(revision=self.sha, run=51, attempt=1, checkout="repo",
                         timeout_seconds=90, local=["desktop"], jobs=["Cell"],
                         repository="example/lince")
        self.config.write_text(json.dumps(self.spec))
        self.folder = self.root / "rounds" / self.sha / "51"

    def desktop(self, number, ok):
        folder = self.folder / str(number) / "desktop"
        folder.mkdir(parents=True, exist_ok=True)
        with attempt.recording(folder, f"{self.sha}/51/{number}/desktop") as errors:
            if not ok:
                errors.append("failed")

    def test_pending_waits_for_siblings_and_retries_retain_proof(self):
        with patch.object(round_status.subprocess, "check_output", return_value=self.sha), \
                patch.object(round_status, "actions") as jobs:
            jobs.return_value = {"Cell": round_status.terminal(-1, "cancelled")}
            self.assertEqual(round_status.observe(self.config), 0)
            self.desktop(1, True)
            self.assertEqual(round_status.observe(self.config), -1)
            self.assertEqual(round_status.observe(self.config), -1)
            jobs.assert_called_once()
            first = self.folder / "1" / "result.json"
            proof = first.read_bytes()
            self.spec["attempt"] = 2
            self.config.write_text(json.dumps(self.spec))
            self.desktop(2, True)
            jobs.return_value = {"Cell": round_status.terminal(1, "success", "https://example.org/job")}
            pause = self.root / "paused"
            pause.touch()
            self.assertEqual(round_status.observe(self.config), 0)
            pause.unlink()
            self.assertEqual(round_status.observe(self.config), 1)
            self.assertEqual(first.read_bytes(), proof)

    def test_stale_attempt_ambiguous_job_and_expiry_cannot_pass(self):
        row = dict(name="Cell", head_sha=self.sha, run_id=51, run_attempt=2, id=90,
                   status="completed", conclusion="success")
        with patch.object(round_status.subprocess, "run") as api:
            api.return_value.stdout = json.dumps(row)
            self.assertEqual(round_status.actions(self.spec, ["Cell"])["Cell"]["value"], -1)
            row["run_attempt"] = 1
            api.return_value.stdout = (json.dumps(row) + "\n") * 2
            self.assertEqual(round_status.actions(self.spec, ["Cell"])["Cell"]["value"], -1)
        with patch.object(round_status, "time", side_effect=[500, 600, 600]), \
                patch.object(round_status, "actions", return_value={}), \
                patch.object(round_status.subprocess, "check_output", return_value=self.sha):
            self.assertEqual(round_status.observe(self.config), 0)
            self.assertEqual(round_status.observe(self.config), -1)


if __name__ == "__main__":
    unittest.main()
