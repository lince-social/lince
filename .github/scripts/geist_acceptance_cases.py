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


class InterfaceIsolation(unittest.TestCase):
    def test_only_the_matching_actions_interface_gets_worker_controllers(self):
        path = Path(__file__).resolve().parents[2] / "crates/laboratory/tests/geist_product.py"
        product = runpy.run_path(str(path))
        command = product["stage_process"]
        args = ["/bundle path/lince", "drive", "--host", "null", "--suite", "all"]
        host = {"GITHUB_ACTIONS": "true", "LINCE_GEIST_SOURCE_AUDIT": "rev", "GH_TOKEN": "private"}
        with tempfile.TemporaryDirectory() as root:
            env = product["scratch"](Path(root))
            for name, runner in (("geist", host), ("interface", {}),
                                 ("interface", dict(host, LINCE_GEIST_SOURCE_AUDIT="other"))):
                self.assertEqual(command(name, args, env, "rev", runner), (args, env))
            wrapped, child = command("interface", args, env, "rev", host)
            self.assertEqual(wrapped, ["bash", ".github/ailuros-workers.sh", "env", "-u",
                                       "GITHUB_ACTIONS", *args])
            self.assertEqual(child, dict(env, GITHUB_ACTIONS="true"))
            self.assertNotIn("GH_TOKEN", child)
            self.assertNotIn("GITHUB_ACTIONS", env)


class MeasurementIsolation(unittest.TestCase):
    def test_run_one_reference_meter_at_a_time_and_keep_seed_comparison_in_actions(self):
        product = Path(__file__).resolve().parents[2] / "crates/laboratory/tests/geist_product.py"
        suite = runpy.run_path(str(product))
        select = suite["performance_program"]
        seed = "test-laboratory-geist_seeds"
        self.assertEqual(select([seed], None), seed)
        for program in suite["METERS"] | {suite["HOST"], suite["DISPATCH"]}:
            self.assertEqual(select([program], "1"), program)
            for only, marker in (([program], None), ([program], "0"), ([program, seed], "1"),
                                 ([program, program], "1"), ([], "1"), (["unknown"], "1")):
                with self.subTest(only=only, marker=marker), self.assertRaises(AssertionError):
                    select(only, marker)

    def test_host_relocation_checks_the_whole_unmodified_bundle(self):
        product = Path(__file__).resolve().parents[2] / "crates/laboratory/tests/geist_product.py"
        suite = runpy.run_path(str(product))
        host, other = suite["HOST"], suite["DISPATCH"]
        with tempfile.TemporaryDirectory() as tmp, patch("subprocess.run") as invoke:
            bundle = Path(tmp).resolve()
            loader = bundle / "lib/ld-linux-x86-64.so.2"
            loader.parent.mkdir()
            files = (host, other, "patchelf", str(loader.relative_to(bundle)))
            for name in files:
                (bundle / name).write_text(name)
            build = dict(programs={host: {}, other: {}},
                         sha256={name: suite["digest"](bundle / name) for name in files})
            prepare = suite["prepare"]
            (bundle / other).write_text("corrupt")
            with self.assertRaisesRegex(AssertionError, "Binary hash mismatch"):
                prepare(build, bundle, True, host_only=True)
            (bundle / other).write_text(other)
            self.assertEqual(prepare(build, bundle, False), ())
            invoke.assert_not_called()
            self.assertEqual(prepare(build, bundle, True, host_only=True), (host,))
            invoke.assert_called_once()
            command = invoke.call_args.args[0]
            self.assertEqual(command[0], str(loader))
            self.assertEqual(command[-1], str(bundle / host))
            invoke.reset_mock()
            self.assertEqual(prepare(build, bundle, True), (host, other))
            self.assertEqual([call.args[0][-1] for call in invoke.call_args_list],
                             [str(bundle / host), str(bundle / other)])


class FioteEvidence(unittest.TestCase):
    def test_each_service_verdict_is_required(self):
        product = Path(__file__).resolve().parents[2] / "crates/laboratory/tests/geist_product.py"
        runner = runpy.run_path(str(product))
        program = "test-cell-services-lince_cell_services"
        required = runner["FIOTE_CASES"]
        with tempfile.TemporaryDirectory() as folder:
            output = Path(folder)
            for omit in (None, *required):
                cases = [case for case in required if case != omit]
                with self.subTest(cases=cases):
                    (output / (program + ".log")).write_text(
                        "".join(f"test {case} ... ok\n" for case in cases)
                        + f"test result: ok. {len(cases)} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n")
                    status = dict(case=program, exit_code=0)
                    if omit is None:
                        runner["collect_tests"](status, output, {"full": True}, None)
                    else:
                        with self.assertRaisesRegex(AssertionError, "Missing Fiote service verdict"):
                            runner["collect_tests"](status, output, {"full": True}, None)


class PlacementEvidence(unittest.TestCase):
    def setUp(self):
        product = Path(__file__).resolve().parents[2] / "crates/laboratory/tests/geist_product.py"
        self.check = runpy.run_path(str(product))["recorded_placement"]
        self.series = dict(seed=23, candidate="a" * 64, cold_ns=250_000_000, warm_count=100,
                           warm_ns=[101_000_000] * 5 + [100_000_000] * 95,
                           p50_ns=100_000_000, p95_ns=100_000_000, p99_ns=101_000_000,
                           worst_ns=101_000_000, p95_limit_ns=100_000_000, budget_pass=True)
        self.data = dict(physical_display=False, proxy=self.series, first_clickable_proxy_us=40,
                         refined_geometry_us=90, verified_position_trial_us=110, adopted_us=200)
        self.assertEqual(self.check(self.data)["misses"], [])

    def test_six_slow_presses_fail_even_with_a_fast_median(self):
        self.series["warm_ns"][-1] += 1
        with self.assertRaisesRegex(AssertionError, "p95_ns"):
            self.check(self.data)
        self.series["p95_ns"] += 1
        with self.assertRaisesRegex(AssertionError, "verdict"):
            self.check(self.data)
        self.series["budget_pass"] = False
        self.assertEqual(self.check(self.data)["misses"], ["placement_p95"])

    def test_a_missing_press_or_reversed_adoption_cannot_pass(self):
        self.data["adopted_us"] = 95
        with self.assertRaisesRegex(AssertionError, "milestones"):
            self.check(self.data)
        self.data["adopted_us"] = 200
        self.series["warm_ns"].pop()
        with self.assertRaisesRegex(AssertionError, "observations"):
            self.check(self.data)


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

    def test_peak_cannot_forget_an_open_window_or_a_previous_cycle(self):
        first, second = self.data["cycles"][:2]
        first["peak_kib"] = first["open_kib"] - 52
        with self.assertRaisesRegex(AssertionError, "observations in cycle 1"):
            self.check(self.data)
        first["peak_kib"] = self.data["peak_kib"]
        second["peak_kib"] = second["open_kib"]
        with self.assertRaisesRegex(AssertionError, "observations in cycle 2"):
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


class OccupiedEvidence(unittest.TestCase):
    def setUp(self):
        root = Path(__file__).resolve().parents[2] / "crates/laboratory/tests"
        self.join = runpy.run_path(str(root / "geist_routes.py"))["mounted_handoff"]
        self.compare = runpy.run_path(str(root / "geist_product.py"))["compare_matrices"]
        proof = dict(study=[1]*32, source=[2]*32, capture=[3]*32, grant=7,
                     calibration=1, index=1, choice=[4]*32, ledger=[5]*32)
        evidence = dict(continuation=proof, calibration=1, survey_grant=7, index=1,
                        alternatives=2, task=[6]*32, source=[7]*32, owner=[8]*32)
        users, receipts = [], []
        for n, route in enumerate(("fiote", "direct", "expert")):
            users.append(dict(route=route, synthetic_operator=str(n), provider_requests=int(n == 0),
                              head=[n+9]*32, evidence=evidence))
            receipts.append(dict(route=route, actor=evidence["owner"], head=users[-1]["head"],
                                 task=evidence["task"], source=evidence["source"]))
        export = dict(head=[14]*32, reply=[15]*32, places=11)
        trial = dict(source_digest=proof["capture"], calibration=1, idle=True,
                     mounted=dict(receipts=receipts, continuation=proof),
                     schedules=[dict(workers=workers, owner=dict(export, continuation=proof),
                                     exported=export) for workers in (1, 2)])
        # Break object aliases just as the two separately archived reports do.
        self.users, self.trial = json.loads(json.dumps((users, trial)))
        self.assertTrue(self.join(self.users, self.trial))

    def test_each_editor_must_have_its_own_publication(self):
        for user in self.users:
            key = user.pop("head")
            self.assertFalse(self.join(self.users, self.trial))
            user["head"] = key
        self.trial["mounted"]["receipts"][1]["actor"] = [22]*32
        self.assertFalse(self.join(self.users, self.trial))

    def test_wrong_choice_grant_or_capture_fails_in_either_recovery(self):
        for schedule in self.trial["schedules"]:
            proof = schedule["owner"]["continuation"]
            for key in tuple(proof):
                old = proof[key]
                proof[key] = old + 1 if type(old) is int else [25]*32
                self.assertFalse(self.join(self.users, self.trial), key)
                proof[key] = old
        self.trial["schedules"][0]["exported"]["reply"] = [23]*32
        self.assertFalse(self.join(self.users, self.trial))

    def test_cross_build_identity_includes_authority_and_inputs(self):
        keys = ("fixture mode operation ticket source input_digest observations evaluator suite "
                "authority roles enforcement seed steps trace_bytes trace_digest reported_feasible "
                "measurements repeated_trace").split()
        trial = {k: k for k in keys}
        matrix = dict(implementation_revision="same", trials=[trial])
        with tempfile.TemporaryDirectory() as root:
            first, second = Path(root) / "a", Path(root) / "b"
            first.write_text(json.dumps(matrix))
            trial["elapsed_ms"] = 100
            second.write_text(json.dumps(matrix))
            self.assertFalse(self.compare(first, second)["differences"])
            for key in keys:
                trial[key] = "changed"
                second.write_text(json.dumps(matrix))
                self.assertEqual(self.compare(first, second)["differences"][0]["fields"], [key])
                trial[key] = key


class SoftwareAudit(unittest.TestCase):
    def setUp(self):
        self.downloader = runpy.run_path(str(Path(__file__).with_name("geist_download.py")))
        self.review = VALIDATOR["contract_review"]
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.identity = dict(run="23", revision="a" * 40, attempt="2")
        stages = VALIDATOR["STAGES"]
        tests = {f"g{stages[i % 16]}::example_{i}": "ok" for i in range(27)}
        contract = dict(case="test-laboratory-geist_contracts", cases=tests, outcome="pass",
                        tests=dict(passed=27, failed=0, ignored=0, measured=0, filtered=0),
                        log_sha256="fixture")
        owner = dict(case="owner", outcome="pass", cases={"suite::clicked": "ok"}, log_sha256="owner")
        row = dict(program="owner", case="suite::clicked", suite="pass", verdict="ok", log_sha256="owner")
        self.report = dict(self.identity, runs=[contract, owner], full=True, unconfirmed_cases=[],
                           stage_cases={stage: {"clicked": [row.copy()]} for stage in stages})

    def test_filtered_or_skipped_contracts_cannot_receive_credit(self):
        self.assertEqual(len(self.review(self.report)["stages"]), 16)
        contract = self.report["runs"][0]
        for key in ("ignored", "measured", "failed", "filtered"):
            with self.subTest(key=key), patch.dict(contract["tests"], {key: 1}), self.assertRaises(ValueError):
                self.review(self.report)
        contract["cases"].popitem()
        contract["tests"]["passed"] -= 1
        with self.assertRaises(ValueError):
            self.review(self.report)

    def test_all_groups_need_unambiguous_success_in_the_corresponding_log(self):
        group = self.report["stage_cases"]["13"]
        row = group["clicked"][0]
        for attempts in ([], [row, row], [dict(row, log_sha256="other")], [dict(row, verdict="FAILED")]):
            with patch.dict(group, clicked=attempts), self.assertRaises(ValueError):
                self.review(self.report)
        del self.report["stage_cases"]["13"]
        with self.assertRaises(ValueError):
            self.review(self.report)

    def test_receipt_rejects_changed_files_and_mixed_lanes_attempts_or_revisions(self):
        verify = self.downloader["verify_report"]
        index = dict(self.identity, lane="regular", sha256={})
        (self.root / "evidence.json").write_text(json.dumps(index))
        verify(self.identity.copy(), "evidence", self.root)
        for field in self.identity:
            with self.assertRaises(ValueError):
                verify(dict(self.identity, **{field: "wrong"}), "evidence", self.root)
        with self.assertRaises(ValueError):
            verify(self.identity.copy(), "evidence-optimized", self.root)
        (self.root / "unindexed.log").write_text("unexpected")
        with self.assertRaises(ValueError):
            verify(self.identity.copy(), "evidence", self.root)

    def test_join_checks_four_archives_source_gaps_and_both_workers(self):
        digest = VALIDATOR["digest"]
        status = dict(self.identity, ci_complete=True, software_complete=True,
                      native_coverage_complete=True, gaps=[], reports={})
        folders = {}
        for lane in ("regular", "optimized", "desktop", "acceptance"):
            name = "evidence" if lane == "regular" else "evidence-" + lane
            if lane == "acceptance":
                name = lane
            folders[name] = folder = self.root / name
            payload = folder / "payload"
            payload.mkdir(parents=True)
            if lane != "acceptance":
                matrix = payload / "matrix.json"
                matrix.write_text(lane)
                record = dict(attempt="2", result="success", missing_or_failed=[],
                              matrix=dict(sha256=digest(matrix)))
                if lane == "regular":
                    report = self.report
                    log = payload / "test-laboratory-geist_contracts.log"
                    log.write_text("test")
                    report["runs"][0]["log_sha256"] = digest(log)
                    source = payload / "implementation.json"
                    source.write_text("{}")
                    record.update(contracts=self.review(report), source_review=dict(sha256=digest(source),
                                  verified=True, case_gaps=[], gaps={}, pending_classification=0, unexercised=0))
                else:
                    record["comparison"] = dict(reference_sha256=status["reports"]["regular"]["matrix"]["sha256"],
                                                actual_sha256=digest(matrix), differences=[])
                    report = dict(self.identity, full=True, comparison=record["comparison"])
                (payload / "report.json").write_text(json.dumps(report))
                index = dict(self.identity, lane=lane, sha256=VALIDATOR["files"](payload))
                (payload / "evidence.json").write_text(json.dumps(index))
                record["index"] = digest(payload / "evidence.json")
                status["reports"][lane] = record
            else:
                acceptance = payload / "acceptance.json"
                acceptance.write_text(json.dumps(status))
            info = dict(self.identity, id=lane, digest="fixture")
            self.downloader["verify_report"](info, name, payload)
            (folder / "verified.json").write_text(json.dumps(info))
        audit = self.downloader["audit"]
        self.assertEqual(len(audit(folders)["receipts"]), 4)
        for target, change in [(status["reports"]["regular"]["source_review"], {"unexercised": 1}),
                               (status["reports"]["optimized"], {"index": "wrong"}),
                               (status["reports"]["desktop"]["comparison"], {"differences": ["changed"]})]:
            with patch.dict(target, change), self.assertRaises(ValueError):
                acceptance.write_text(json.dumps(status))
                receipt = folders["acceptance"] / "verified.json"
                info = json.loads(receipt.read_bytes())
                info.update(index=digest(acceptance))
                receipt.write_text(json.dumps(info))
                audit(folders)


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
                            identity=lambda: dict(revision=revision, run="fixture", attempt="1"),
                            read_evidence=lambda *_: (meta, dict(runs=[])), summary=lambda _: None), patch("builtins.print"):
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
