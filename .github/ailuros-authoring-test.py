"""Exercise the independent paired authoring checker without a performance run."""
import hashlib
import os
import runpy
import shutil
import subprocess
import unittest
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import Mock, patch

check = runpy.run_path(str(Path(__file__).with_name("ailuros-authoring-report.py")))
totals = check["totals"]
qualify = check["qualify"]
storage = runpy.run_path(str(Path(__file__).with_name("ailuros-authoring-storage.py")))
Sample = storage["Sample"]
waits = runpy.run_path(str(Path(__file__).with_name("ailuros-authoring-waits.py")))


class TrialEvidence(unittest.TestCase):
    def test_a_control_only_matches_repeated_operations_under_the_same_conditions(self):
        def report(machine, inputs, baseline):
            run = dict(candidate=dict(authoring=dict(inputs=inputs)))
            installation = dict(machine=machine, binaries=dict(baseline_sha256=baseline))
            return dict(cost=dict(installation=installation), cases=[dict(paired=dict(attempts=[run]))])

        original = report("runner", ["Divider"], "prior")
        compare = check["compare_control"]
        original_reviews = ["undo", "save"]
        with patch.dict(compare.__globals__, verify=lambda *a, control=False: dict(
                review=["undo", "open"] if control else original_reviews)):
            result = compare(original, report("runner", ["Divider"], "current"), None, "cold", True)
            self.assertEqual(result["repeated_in_both"], ["undo"])
            for altered in (report("other", ["Divider"], "current"), report("runner", [], "current")):
                with self.assertRaisesRegex(ValueError, "machine or workload changed"):
                    compare(original, altered, None, "cold", True)

    def test_a_control_requires_the_candidate_on_both_sides_and_cannot_pass_the_gate(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            for name, rev in [("program", "a"), ("baseline", "b")]:
                (root / f"{name}.log").write_text(f"revision {rev}\n{rev * 64}  target/release/lince-interface\n")
            binaries = dict(candidate_sha256="a" * 64, baseline_sha256="b" * 64)
            report = dict(cases=[{}], reproduce=[dict(build=dict(revision="a"))],
                          cost=dict(binaries=binaries, installation=dict(binaries=binaries)))
            with self.assertRaisesRegex(ValueError, "wrong binary"):
                check["verify"](report, root, "cold", True, control=True)
            binaries["baseline_sha256"] = binaries["candidate_sha256"]
            with self.assertRaisesRegex(ValueError, "wrong binary"):
                check["verify"](report, root, "cold", True)
            with self.assertRaisesRegex(ValueError, "cannot qualify"):
                qualify(report, dict(control=True))

    def test_profiles_must_be_distinct_and_match_the_recorded_installation(self):
        features = dict(host="null", instrumented=False, measure=False, heap_audit=False,
                        test_clock=True, jemalloc=False, placement_test=False, worker_limits={})
        divider, recipe = "a" * 64, "b" * 64
        machine = dict(features, scratch_profile=True, build="release", temperature="cold",
                       cache_state="empty", backend_threads=2, refresh=dict(period_ns=16_666_667),
                       inputs=[dict(case="ailuros_authoring_cost", sha256=recipe)],
                       assets={"Divider.ailuros": divider})
        row = dict(directory="one", temperature="cold", cache_state="empty",
                   measurement=dict(features, recipe=recipe, divider=divider, threads=2,
                                    period_ns=16_666_667, staged=[["Divider.ailuros", divider]]))
        directories = set()
        check["check_profile"](row, machine, directories, "candidate")
        for path in ("nested/../one", "./one/", ".", "/", " "):
            with self.subTest(path=path), self.assertRaises(ValueError):
                check["check_profile"](dict(row, directory=path), machine, directories, "baseline")
        with self.assertRaisesRegex(ValueError, "reused"):
            check["check_profile"](row, machine, directories, "baseline")
        for change in [dict(host="headless"), dict(build="debug"), dict(cache_state="populated"),
                       dict(backend_threads=3), dict(scratch_profile=False), dict(heap_audit=True)]:
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "installation"):
                check["check_profile"](row, dict(machine, **change), set(), "candidate")

    def test_interval_must_match_the_phase_and_raw_clock(self):
        work = dict(case="ailuros_authoring_cost", workload=check["EDIT"], temperature="warm",
                    instrumentation="on", t0_ns=1_000_000, t1_ns=3_000_000, ms=2, cpu_ms=1)
        phase = dict(case=work["case"], elapsed_ms=3, cpu_ms=2)
        validate = check["check_intervals"]
        validate([work], [phase], "warm", True, "original")
        for change in [dict(temperature="cold"), dict(t1_ns=0), dict(ms=0), dict(cpu_ms=-1),
                       dict(cpu_ms=3), dict(instrumentation="off"), dict(t1_ns=5_000_000, ms=4)]:
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "interval"):
                validate([dict(work, **change)], [phase], "warm", True, "changed")
        with self.assertRaisesRegex(ValueError, "interval"):
            validate([work, work], [phase, phase], "warm", True, "overlap")


class ReplayChecks(unittest.TestCase):
    def test_replay_rejects_swapped_binaries_and_unprimed_profiles(self):
        with TemporaryDirectory() as directory:
            prefix = Path(directory) / "sync"
            log = prefix.with_name("program.log")
            log.write_text(f"revision abc\n{'a' * 64}  target/release/lince-interface\n")
            binaries = dict(candidate_sha256="a" * 64, baseline_sha256=None)
            machine = dict(binaries=binaries.copy(), scratch_profile=True, temperature="warm",
                           cache_state="empty", heap_audit=False)
            report = dict(reproduce=[dict(build=dict(revision="abc"))], host="null",
                          cost=dict(installation=machine, binaries=binaries), instrumentation="off",
                          workloads=[dict(temperature="warm")])
            with self.assertRaisesRegex(ValueError, "profile"):
                waits["replay"](report, prefix, log, "warm", "off")
            machine["cache_state"] = "populated"
            machine["binaries"]["candidate_sha256"] = "b" * 64
            with self.assertRaisesRegex(ValueError, "executable"):
                waits["replay"](report, prefix, log, "warm", "off")
            binaries.update(machine["binaries"])
            with self.assertRaisesRegex(ValueError, "executable"):
                waits["replay"](report, prefix, log, "warm", "off")

    def test_baseline_requires_one_complete_ordered_cpu_sequence_on_one_thread(self):
        def trace(readings):
            return "".join(f"10.{i:06d} clock_gettime(CLOCK_THREAD_CPUTIME_ID, "
                           f"{{tv_sec=0, tv_nsec={t}}}) = 0 <0.000002>\n"
                           for i, t in enumerate(readings))

        with TemporaryDirectory() as directory:
            prefix = Path(directory) / "sync"
            match = waits["clock_intervals"]
            marks = dict(move=dict(cpu_ns=19), repair=dict(cpu_ns=23))
            prefix.with_suffix(".1").write_text(trace([1, 20]))
            prefix.with_suffix(".2").write_text(trace([21, 44]))
            with self.assertRaisesRegex(ValueError, "found 0"):
                match(prefix, marks)
            good = trace([0, 1, 20, 21, 44, 90])
            prefix.with_suffix(".2").write_text(good)
            windows = match(prefix, marks)
            self.assertEqual(windows["move"], dict(tid=2, start_ns=10_000_001_000,
                                                   end_ns=10_000_002_000, runnable_ns=None))
            self.assertEqual(windows["repair"]["start_ns"], 10_000_003_000)
            with self.assertRaisesRegex(ValueError, "found 0"):
                match(prefix, dict(reversed(marks.items())))
            prefix.with_suffix(".3").write_text(good)
            with self.assertRaisesRegex(ValueError, "found 2"):
                match(prefix, marks)

    def test_attributes_only_this_edit_and_keeps_failed_calls_and_missing_scheduler_data(self):
        events = list(waits["calls"]([
            "10.123450 fsync(4) = 0 <0.001000>",
            "10.200000 fdatasync(3) = 0 <0.005600>",
            "10.210000 fsync(4) = -1 EIO (Input/output error) <0.000123>",
            "10.250000 fsync(4) = 0 <0.002000>",
            "10.300000 +++ exited with 0 +++",
        ]))
        mark = dict(elapsed_ns=20_000_000, cpu_ns=600_000,
                    waits=dict(start_ns=10_200_000_050, end_ns=10_220_000_050, runnable_ns=None))
        self.assertEqual(waits["interval"](mark, events),
                         dict(elapsed_ns=20_000_000, cpu_ns=600_000, runnable_ns=None,
                              sync_calls=2, sync_ns=5_723_000, sync_failures=1))
        mark["waits"].update(runnable_ns=1200)
        self.assertEqual(waits["interval"](mark, [])["runnable_ns"], 1200)
        with self.assertRaises(ValueError):
            list(waits["calls"](["10.0 fsync(4) = 0"]))
        with self.assertRaises(ValueError):
            waits["interval"](dict(mark, elapsed_ns=1), events)


class StorageChecks(unittest.TestCase):
    def test_only_a_blocked_first_launch_can_request_a_new_runner(self):
        script = Path(__file__).resolve().with_name("ailuros-pairs.sh")
        with TemporaryDirectory() as directory:
            root = Path(directory)
            group = "scale-audit"
            work = root / group
            out = work / "out"
            out.mkdir(parents=True)
            (work / "authoring-baseline").mkdir()
            binary = Path(shutil.which("bash")).resolve()
            digest = hashlib.sha256(binary.read_bytes()).hexdigest()
            candidate = "b" * 40
            for name, path, revision in [("program", "candidate", candidate),
                                         ("baseline", "authoring-baseline/program", "c" * 40)]:
                (work / path).symlink_to(binary)
                (out / f"{name}.log").write_text(
                    f"revision {revision}\n{digest}  target/release/lince-interface\n")
            launch = root / ".github/ailuros-authoring.sh"
            launch.parent.mkdir()
            launch.write_text('printf "%s\\n" "$LINCE_REVISION" "$@" > "$RUNNER_TEMP/launch"\n'
                              'if [[ $BLOCKED == yes ]]; then touch "$RUNNER_TEMP/out/storage-blocked"; fi\nexit 75\n')
            output = root / "output"
            report = out / "drive-pairs-warm-report.json"
            env = dict(os.environ, RUNNER_TEMP=directory, TEMPERATURE="warm", GROUP=group,
                       GITHUB_REF="refs/heads/main", GITHUB_SHA="a" * 40, GITHUB_ACTIONS="true",
                       GITHUB_RUN_ID="local", CANDIDATE_RUN="123", GITHUB_RUN_ATTEMPT="1", GH_TOKEN="", GITHUB_TOKEN="",
                       GITHUB_OUTPUT=str(output), GITHUB_STEP_SUMMARY=str(root / "summary"))
            for allowed, blocked, started, retry in [("true", "yes", False, True),
                                                      ("true", "no", False, False),
                                                      ("false", "yes", False, False),
                                                      ("true", "yes", True, False)]:
                with self.subTest(allowed=allowed, blocked=blocked, started=started):
                    output.write_text("")
                    if started:
                        report.touch()
                    result = subprocess.run(["bash", str(script), "compare"], cwd=root,
                                            env=dict(env, BLOCKED=blocked, ALLOW_STORAGE_RETRY=allowed),
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0 if retry else 1, result.stderr)
                    revision, *arguments = (work / "launch").read_text().splitlines()
                    self.assertEqual(revision, candidate)
                    self.assertEqual(arguments[arguments.index("--revision") + 1], candidate)
                    (work / "launch").unlink()
                    self.assertEqual(output.read_text(), f"retry={group}\n" if retry else "")
                    self.assertEqual((out / "status.txt").read_text(),
                                     f"drive-pairs-warm {'blocked' if retry else '1'}\n")

    def test_reads_some_pressure_and_active_writeback(self):
        pressure = ("some avg10=51.41 avg60=25.64 avg300=8.31 total=41206274\n"
                    "full avg10=49.13 avg60=24.27 avg300=7.80 total=40000000\n")
        memory = "Dirty: 8 kB\nWriteback: 4 kB\nWritebackTmp: 0 kB\n"
        with patch.object(Path, "read_text", side_effect=[pressure, memory]):
            sample = storage["snapshot"]()
        self.assertEqual(sample[1:], (41206274, 51.41, 4))
        for invalid in ("", pressure.replace("51.41", "nan"), pressure.replace("avg10=", "missing=")):
            with patch.object(Path, "read_text", side_effect=[invalid, memory]):
                with self.assertRaises((ValueError, KeyError)):
                    storage["snapshot"]()

    def test_requires_a_full_quiet_window_after_each_interruption(self):
        for stalled, avg10, writeback in ((10_000, 0, 0), (0, 1, 0), (0, 0, 4)):
            with self.subTest(stalled=stalled, avg10=avg10, writeback=writeback):
                # Nine quiet intervals, a busy interval, then ten quiet ones.
                series = [Sample(i * 10**9, 0, 0, 0) for i in range(10)]
                series.append(Sample(10 * 10**9, stalled, avg10, writeback))
                series.extend(Sample(i * 10**9, stalled, 0.99, 0) for i in range(11, 21))
                pause = Mock()
                with redirect_stdout(StringIO()):
                    self.assertTrue(storage["settled"](30, Mock(side_effect=series), pause))
                self.assertEqual(pause.call_count, 20)

    def test_quiet_intervals_cannot_mask_recent_pressure(self):
        series = [Sample(i * 10**9, 41_206_274, 51.41, 0) for i in range(121)]
        with redirect_stdout(StringIO()):
            self.assertFalse(storage["settled"](120, Mock(side_effect=series), Mock()))

    def test_busy_or_unverifiable_host_blocks_pairs_and_keeps_correctness(self):
        for problem in (None, FileNotFoundError(), ValueError("counter reset")):
            with redirect_stdout(StringIO()):
                wait = Mock(return_value=False, side_effect=problem)
                self.assertFalse(storage["ready"]("paired", wait))
                wait.assert_called_once_with(120)
                self.assertTrue(storage["ready"]("diagnostic", wait))
                wait.assert_called_with(30)
        self.assertTrue(storage["ready"]("paired", Mock(return_value=True)))


def comparison(measured):
    case = dict(measurement_complete=True, noise_only=False, repeat=[], review=[], state="compared")
    for key in ("cpu_ms", "elapsed_ms", "throughput", "peak_resident_kib", "rust_peak_bytes"):
        case[key + "_median_ratio"] = None if key == "rust_peak_bytes" and not measured else 1
    result = {"comparison": case}
    for side in ("candidate", "baseline"):
        peak = 120 if measured else None
        unit = "measured phases per wall s"
        rows = []
        for _ in range(5):
            phases = [dict(elapsed_ms=10, cpu_ms=3, baseline=False, peak_kib=42,
                           rust_peak_bytes=peak, rust_live_bytes=80 if measured else None)
                      for _ in range(2)]
            rows.append(dict(cpu_ms=6, elapsed_ms=20, latency_p95_ms=10, phases=phases,
                             throughput=dict(value=100, unit=unit), peak_resident_kib=42,
                             rust_peak_bytes=peak))

        def group(value):
            return dict(samples=[value] * 5 if value else [], median=value, worst=value)

        result[side] = dict(runs=rows, failures=[], cpu_ms=group(6), elapsed_ms=group(20),
                            throughput=dict(group(100), unit=unit), peak_resident_kib=group(42),
                            latency_p95_ms=dict(per_run=[10] * 5, median=10, worst=10),
                            rust_peak_bytes=group(peak))
    return result


class Checks(unittest.TestCase):
    def test_retries_must_cover_both_starting_orders_and_record_the_storage_interval(self):
        versions = ["candidate", "baseline"]
        series = dict(attempt=2, order=[versions[::-1] if i % 2 == 0 else versions for i in range(5)],
                      io_pressure=dict(before_us=50, after_us=59, stalled_us=9, elapsed_us=80))
        validate = check["check_round"]
        self.assertEqual(validate(series, 2, {0}), 1)
        for earlier in ({1}, set(), {0, 1}):
            with self.assertRaisesRegex(ValueError, "pairing"):
                validate(series, 2, earlier)
        for broken in (dict(stalled_us=10), dict(before_us=60), dict(elapsed_us=0)):
            with self.assertRaisesRegex(ValueError, "pressure"):
                validate(dict(series, io_pressure=dict(series["io_pressure"], **broken)), 2, {0})

    def test_only_a_noisy_metric_in_a_noisy_round_needs_remeasurement(self):
        key = "bench-1/save_to_receipt/elapsed_ns"
        def side(samples):
            return dict(authoring=dict(costs={key: dict(samples=samples, median=samples[2])}))
        detail = dict(noisy_increases=[key])
        trial = dict(candidate=side([111, 111, 111, 111, 950]), baseline=side([100] * 5),
                     comparison=dict(state="repeat", authoring=detail))
        confirm = check["confirmation_keys"]
        self.assertEqual(confirm(trial, [key]), set())
        trial["comparison"]["state"] = "compared"
        self.assertEqual(confirm(trial, [key]), {key})
        trial["comparison"]["state"] = "repeat"
        trial["candidate"] = side([111] * 5)
        with self.assertRaisesRegex(ValueError, "classification"):
            confirm(trial, [key])
        detail["noisy_increases"] = []
        self.assertEqual(confirm(trial, [key]), {key})

    def test_every_run_and_peak_is_required_in_its_mode(self):
        for measured in (True, False):
            self.assertEqual(totals(comparison(measured), 0, measured), [])
            for broken in (
                lambda g: g["runs"].pop(),
                lambda g: g["failures"].append(2),
                lambda g: g["peak_resident_kib"].update(worst=40),
                lambda g: g["latency_p95_ms"]["per_run"].pop(),
                lambda g: g["elapsed_ms"].update(median=19),
                lambda g: g["runs"][2]["phases"][1].update(peak_kib=100),
                lambda g: g["runs"][1].update(rust_peak_bytes=0),
                lambda g: g["throughput"].update(unit="frames/s"),
            ):
                data = comparison(measured)
                broken(data["baseline"])
                with self.assertRaises(ValueError):
                    totals(data, 1, measured)

    def test_spread_and_review_must_agree_with_the_raw_samples(self):
        data = comparison(True)
        data["candidate"]["runs"][1].update(cpu_ms=7)
        data["candidate"]["cpu_ms"].update(samples=[6, 7, 6, 6, 6], worst=7)
        with self.assertRaises(ValueError):
            totals(data, 1, True)
        data["comparison"].update(state="repeat", noise_only=True,
                                  repeat=["candidate: cpu_ms noisy (spread past 10% of its median)"])
        self.assertEqual(totals(data, 1, True), [])
        data = comparison(True)
        for row in data["candidate"]["runs"]:
            row.update(cpu_ms=7)
        data["candidate"]["cpu_ms"].update(samples=[7]*5, median=7, worst=7)
        data["comparison"].update(cpu_ms_median_ratio=7/6)
        with self.assertRaises(ValueError):
            totals(data, 1, True)
        alert = ["cpu_ms rose by more than 10%"]
        data["comparison"].update(state="review", review=alert)
        self.assertEqual(totals(data, 1, True), alert)

    def test_retry_keeps_the_flagged_operations_and_matching_cpu_costs(self):
        elapsed = "assembly-1/publish_repair/elapsed_ns"
        cpu = "assembly-1/publish_repair/cpu_ns"

        def side(time):
            costs = {elapsed: dict(median=time, samples=[time + 1, time, time - 1]),
                     cpu: dict(median=7, samples=[5, 8, 7]),
                     "assembly-1/move/cpu_ns": dict(median=3)}
            return dict(authoring=dict(costs=costs))

        attempts = [dict(attempt=i, candidate=side(time), baseline=side(10),
                         order=[["candidate", "baseline"], ["baseline", "candidate"],
                                ["candidate", "baseline"]],
                         comparison=dict(state="compared", repeat=[], review=[],
                                         authoring=dict(above_ten_percent=[elapsed] if i < 2 else [])))
                    for i, time in enumerate((13, 12, 9))]
        series = check["review_series"](attempts, [elapsed])
        self.assertEqual([row["medians"][elapsed]["candidate"] for row in series], [13, 12, 9])
        self.assertEqual(series[-1]["medians"][cpu], dict(candidate=7, baseline=7))
        self.assertEqual(set(series[0]["medians"]), {elapsed, cpu})
        self.assertEqual(series[0]["order"], attempts[0]["order"])
        timing = series[0]["timing"]["assembly-1/publish_repair"]
        self.assertEqual(timing["candidate"],
                         dict(elapsed_minus_cpu_ns=[9, 5, 5], median_ns=5, worst_ns=9))
        self.assertEqual(timing["baseline"]["median_ns"], 2)
        self.assertEqual(series[-1]["above_ten_percent"], [])
        result = dict(temperature="warm", comparison="compared", balanced=True, review=[elapsed],
                      repeated_alerts=[], outstanding=[], series=series)
        report = dict(cases=[dict(passed=False)], passed=0, failed=1)
        with self.assertRaisesRegex(ValueError, "repeated increase in assembly-1/publish_repair"):
            qualify(report, result)

    def test_reconciliation_does_not_approve_recurring_flags_or_a_failed_attempt(self):
        report = dict(cases=[dict(passed=True)], passed=1, failed=0)
        result = dict(temperature="warm", comparison="compared", balanced=True, review=[], repeated_alerts=[], outstanding=[])
        qualify(report, result)
        for change in (dict(comparison="repeat"), dict(balanced=False), dict(review=["operation"]),
                       dict(repeated_alerts=["cpu_ms"]), dict(outstanding=["new operation"])):
            with self.assertRaises(ValueError):
                qualify(report, dict(result, **change))
        with self.assertRaises(ValueError):
            qualify(dict(report, failed=1), result)


if __name__ == "__main__":
    unittest.main()
