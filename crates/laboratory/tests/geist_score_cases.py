"""Run with a real matrix.json or a focused studies execution.log as the sole argument."""
from collections import Counter
from copy import deepcopy
import json
from pathlib import Path
import runpy
import sys
import unittest


assess = runpy.run_path(str(Path(__file__).with_name("geist_scores.py")))["assess"]


class ScoreCases(unittest.TestCase):
    def setUp(self):
        self.matrix = deepcopy(MATRIX)
        self.trials = self.matrix["trials"]

    def change(self, index, name, value, verdict):
        # Keep both executions and the stage counters consistent, so a
        # rejection here requires checking the actual scoring semantics.
        fields = {"Pass":"passing_measurements", "Fail":"failing_measurements", "Unmeasured":"unmeasured"}
        for t in self.trials[index:index+2]:
            row = next(m for m in t["measurements"] if m["reference"] == name)
            coverage = self.matrix["coverage"][row["stage"] - 1]
            coverage[fields[row["verdict"]]] -= 1
            coverage[fields[verdict]] += 1
            row.update(observed=value, verdict=verdict)

    def verdict(self, expected):
        report = assess(self.matrix)
        self.assertEqual(report["complete"], expected, report)
        self.assertEqual(bool(report["gaps"]), not expected)
        return report

    def test_candidates_keep_their_actual_verdicts(self):
        report = self.verdict(True)
        raw = Counter(m["verdict"] for t in self.trials for m in t["measurements"])
        self.assertEqual(report["comparisons"], raw)
        self.assertEqual(len(report["candidates"]), 6)

    def test_missing_replay_and_missing_horizon(self):
        for t in self.trials[46:48]:
            del t["measurements"][-2]
        self.verdict(False)
        self.matrix = deepcopy(MATRIX)
        del self.matrix["trials"][28:30]
        self.verdict(False)

    def test_falsely_labelled_winning_forecast(self):
        self.change(46, "decoded vs linear at horizon 1", 0.01, "Pass")
        self.verdict(False)

    def test_unrelated_loss_or_missing_baseline(self):
        self.change(46, "validation choice vs stronger baseline at horizon 1", 0.01, "Fail")
        self.verdict(False)
        self.change(46, "validation choice vs stronger baseline at horizon 1", None, "Unmeasured")
        self.verdict(False)

    def test_loss_of_trained_control_is_not_an_import(self):
        for t in self.trials[32:34]:
            t["reported_feasible"] = False
        self.change(32, "late swing reversals", 0, "Fail")
        self.change(32, "maximum late peak error", None, "Unmeasured")
        self.change(32, "maximum swing", 0, "Pass")
        self.change(32, "deployed score feasible", 0, "Fail")
        self.verdict(False)

    def test_improvement_needs_movement(self):
        self.change(46, "decoded vs linear at horizon 1", -0.01, "Pass")
        self.change(26, "unassisted control", 1, "Pass")
        for t in self.trials[26:30]:
            t["reported_feasible"] = True
        self.change(28, "deployed score feasible", 1, "Pass")
        self.change(28, "late swing reversals", 8, "Pass")
        self.change(28, "maximum late peak error", None, "Unmeasured")
        self.verdict(False)
        self.change(28, "maximum late peak error", 0.1, "Pass")
        self.change(28, "maximum swing", 20.1, "Pass")
        self.verdict(True)

    def test_a_trained_replay_must_match_its_source(self):
        error = next(row["observed"] for row in self.trials[30]["measurements"]
                     if row["reference"] == "maximum late peak error")
        self.change(32, "maximum late peak error", 1.8 if error != 1.8 else 1.9, "Pass")
        self.verdict(False)

    def test_missing_costs_or_unbound_authority(self):
        for key in ("elapsed_ms", "steps", "ticket", "roles", "authority", "enforcement"):
            with self.subTest(field=key):
                for t in self.trials[28:30]:
                    del t[key]
                self.verdict(False)
                self.setUp()
        for t in self.trials[28:30]:
            t["authority"][0]["action"] = "move"
        self.verdict(False)

    def test_changed_trace_duplicate_and_missing_identity(self):
        for key in ("trace_digest", "input_digest"):
            for t in self.trials[28:30]:
                t[key] = self.trials[44][key]
            self.verdict(False)
            self.setUp()
        self.trials[1]["source"][0] ^= 1
        self.verdict(False)
        self.setUp()
        for t in self.trials[0:2]:
            del t["evaluator"]
        self.verdict(False)


if __name__ == "__main__":
    path = Path(sys.argv.pop(1))
    if path.suffix == ".log":
        with path.open() as log:
            line, = (line for line in log if line.startswith('{"schema":') and '"trials":' in line)
        MATRIX = json.loads(line)
    else:
        MATRIX = json.loads(path.read_bytes())
    unittest.main()
