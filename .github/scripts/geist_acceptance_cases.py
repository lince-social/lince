"""Evidence validator tests. These synthetic counters never enter a product report."""
from pathlib import Path
import runpy
import unittest


VERIFY = runpy.run_path(str(Path(__file__).with_name("geist_acceptance.py")))["verify_stress"]


def cohort(offset, split):
    return [dict(seed=i, motion=dict(angle=i, rate=0), split=split,
                 target_degrees=(10, 20, 30)[i % 48 // 16]) for i in range(offset, offset + 48)]


def replay():
    return dict(scores=[dict(terminal_failure=False, feasible=True, steps=20000, decisions=1000)
                        for _ in range(48)], trials=48, passed=48, successes=[16, 16, 16],
                solver_steps=960000, step_limit=960000)


class SwingEvidence(unittest.TestCase):
    def setUp(self):
        order = ["Delayed", "Heavy", "Gust", "Damped"]
        self.exams = [s for i in range(4) for s in cohort(i * 48, "Final")]
        self.model = dict(passed=48, learned=dict(successes=[16]*3, steps=960000),
                          fresh_regression=dict(replay(), onnx_matches=48000),
                          stress=[[key, dict(trials=48, successes=[16]*3, steps=960000)]
                                  for key in order])
        self.data = dict(stress_starts=cohort(192, "Stress"), runs=[self.model],
                         stress_baselines=[dict(condition=key, passive=replay(), reference=replay())
                                           for key in order])
        VERIFY(self.data, self.exams)

    def reject(self):
        with self.assertRaises(ValueError):
            VERIFY(self.data, self.exams)

    def test_reused_motion(self):
        self.data["stress_starts"][1]["motion"] = self.exams[18]["motion"]
        self.reject()

    def test_missing_stress_case(self):
        self.data["stress_baselines"][0]["reference"]["scores"].pop()
        self.reject()

    def test_ordered_comparison(self):
        self.model["stress"].reverse()
        self.reject()

    def test_stale_export(self):
        self.model["fresh_regression"]["onnx_matches"] -= 1
        self.reject()

    def test_different_training_outcome(self):
        self.model["learned"]["successes"][1] -= 1
        self.reject()

    def test_budget_charge(self):
        self.data["stress_baselines"][1]["passive"]["solver_steps"] -= 1
        self.reject()


if __name__ == "__main__":
    unittest.main()
