"""Evidence validator tests. These synthetic counters never enter a product report."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch


VALIDATOR = runpy.run_path(str(Path(__file__).with_name("geist_acceptance.py")))
VERIFY = VALIDATOR["verify_stress"]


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


class MediaEvidence(unittest.TestCase):
    def setUp(self):
        product = Path(__file__).resolve().parents[2] / "crates/laboratory/tests/geist_product.py"
        self.check = runpy.run_path(str(product))["recorded_media_memory"]
        images = [str(i) * 64 for i in range(4)]
        file_ids = {k: dict(bytes=10, blake3=v * 64) for k, v in zip(("gif", "png", "wav"), "abc")}
        source = dict(gif_size=[1920, 1080], gif_frames=4, gif_frame_ms=100, photo_size=[1024, 1024],
                      audio_rate=48000, audio_frames=19200, audio_channels=2, audio_sample_bytes=2,
                      gif_decoded_bytes=33177600, photo_decoded_bytes=4194304, audio_decoded_bytes=76800,
                      decoded_bytes=37448704, encoded=file_ids, expected_video_blake3=images)
        self.data = dict(version=1, case="recorded-media-memory", exclusive=True, warm_opens=4,
                         worker_processes=0, gpu_bytes=0, source=source, baseline_kib=1000,
                         startup_peak_kib=1000, peak_kib=50000, final_kib=4000,
                         growth_bytes=49000 * 1024, limit_bytes=149794816, source_pass=True,
                         application_pass=True, plateau_pass=True, budget_pass=True,
                         cycles=[dict(generation=i, windows=24, pulses=2, pcm_frames=19200,
                                      verified_video_bytes=199065600, video_blake3=list(images),
                                      photo_blake3="b" * 64, reserved_bytes=53979904, released=True,
                                      open_kib=45000, closed_kib=4000, peak_kib=50000)
                                 for i in range(1, 11)])
        self.assertEqual(self.check(self.data)["misses"], [])

    def test_repeated_windows_do_not_multiply_the_source_budget(self):
        self.data["source"]["decoded_bytes"] *= 6
        with self.assertRaisesRegex(AssertionError, "decoded source"):
            self.check(self.data)

    def test_wrong_video_in_one_cycle(self):
        self.data["cycles"][-1]["video_blake3"].reverse()
        with self.assertRaisesRegex(AssertionError, "cycle 10"):
            self.check(self.data)

    def test_warm_and_mixed_are_independent(self):
        self.data["cycles"][4]["closed_kib"] = 5000
        self.assertEqual(self.check(self.data)["misses"], [])
        self.data["cycles"][4]["closed_kib"] = 5001
        with self.assertRaisesRegex(AssertionError, "verdicts"):
            self.check(self.data)
        self.data.update(plateau_pass=False, budget_pass=False)
        self.assertEqual(self.check(self.data)["misses"], ["plateau_pass"])

    def test_a_peak_above_limit_survives_recovery(self):
        self.data.update(peak_kib=200000, growth_bytes=199000 * 1024, source_pass=False,
                         budget_pass=False)
        self.assertEqual(self.check(self.data)["misses"], ["source_pass"])


class PartialEvidence(unittest.TestCase):
    def test_an_owner_gap_rejects_the_run_without_erasing_the_reference_matrix(self):
        # A missing owner receipt used to erase a valid reference matrix and
        # report two unrelated failures in the optimized and desktop workers.
        aggregate = VALIDATOR["aggregate"]
        revision = "a" * 40
        meta = dict(runner="failure", manifest_sha256="bundle", attempt=1)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            regular = root / "in" / ("geist-evidence-" + revision)
            regular.mkdir(parents=True)
            (regular / "evidence.json").write_text("{}")
            (regular / "implementation.json").write_text(json.dumps(dict(
                revision=revision, operations=2, gaps=["missing case"],
                unexercised=["unbound"], unreviewed_candidates=[],
                native_gaps={"missing": 1}, native_coverage_complete=False)))
            (regular / "matrix.json").write_text(json.dumps(dict(
                implementation_revision=revision, coverage=[dict(stage=i) for i in range(1, 17)],
                trials=[dict(measurements=[dict(verdict="Pass")])])))
            with patch.dict(aggregate.__globals__, ROOT=root, LANES=("regular",),
                            identity=lambda: dict(revision=revision, run="fixture"),
                            read_evidence=lambda *_: (meta, dict(runs=[])), summary=lambda _: None):
                with self.assertRaisesRegex(ValueError, "Incomplete source inventory"):
                    aggregate(root / "in", root / "out")
            report = json.loads((root / "out" / "acceptance.json").read_bytes())
            self.assertFalse(report["ci_complete"])
            self.assertFalse(report["native_coverage_complete"])
            record = report["reports"]["regular"]
            self.assertEqual(record["source_review"]["case_gaps"], ["missing case"])
            self.assertEqual(record["matrix"]["verdicts"], {"Pass": 1})
            self.assertEqual(record["matrix"]["sha256"], VALIDATOR["digest"](regular / "matrix.json"))


if __name__ == "__main__":
    unittest.main()
