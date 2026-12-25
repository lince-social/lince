"""Refuse false positives in the comparison of painted Workspace visits."""
import copy
import runpy
import unittest
from pathlib import Path

checker = runpy.run_path(str(Path(__file__).with_name("ailuros-foreground.py")))
compare = checker["compare"]
CASE, WORK = checker["CASE"], checker["WORKLOAD"]
DIVIDER, RECIPE, ROOM = "d" * 64, "e" * 64, "f" * 64


def room():
    start = dict(copies=256, edges=512, least_edges=2, most_edges=2,
                 timer_events=512, simulated_ns=1_000_000_000, backlog=0, steps=1234,
                 timers=256, solvers=0, running=True, observed=True)
    end = dict(start, edges=13_312, timer_events=13_312, simulated_ns=26_000_000_000,
               least_edges=52, most_edges=52)
    return dict(passed=True, start=start, end=end, edges=12_800, timer_events=12_800,
                sim_ns=25_000_000_000)


def interval(temp, measured):
    ms = 25_000 if temp == "mixed" else 20_000
    entry = dict(case=CASE, workload=WORK, temperature=temp, t0_ns=0, t1_ns=ms * 1_000_000,
                 ms=ms, cpu_ms=5000, on_time=198, late=2, unknown=0,
                 instrumentation="on" if measured else "off", jobs=None, presses=None, events=None)
    if temp == "mixed":
        entry["background"] = room()
    if measured:
        presses = []
        misses = []
        for seq in range(200):
            start = seq * 100_000_000
            ms = 33 if seq < 190 else 42
            presented = start + ms * 1_000_000
            late = seq + 1 in (74, 144)
            target = presented - 16_666_667 if late else presented
            done = target + 100 if late else start + 100
            presses.append(dict(seq=seq, received_ns=start, routed_ns=start + 1,
                                answered_ns=start + 2, serial=seq + 1, covers_input=seq,
                                latch_ns=start + 1, inputs_ns=start + 3, built_ns=start + 4,
                                submitted_ns=start + 5, gpu_done_ns=done,
                                target_ns=target, ms=ms, presented_ns=presented))
            if late:
                misses.append(dict(serial=seq+1, late=True, covers_input=seq, target_vblank=target,
                                   cpu_ns=1_000_000, gpu_total_ns=42,
                                   t_latch=start+1, t_inputs=start+3, t_built=start+4,
                                   t_submitted=start+5, t_gpu_done=done, t_presented=presented))
        entry.update(events=175, jobs=0, presses=200, render=dict(
            complete=True, gpu_complete=True, stage_cpu_ns=[1_000_000] * 200, gpu_ns=[42] * 200))
        entry["frames"] = dict(passed=True, complete=True, open=[], refresh_hz=60,
                               continuous_at_rest=False, on_time_fraction=.99,
                               stage_cpu_ms=[1] * 200, stage_cpu_p50_ms=1, serials=list(range(1, 201)),
                               misses=misses,
                               presses=presses, press_p95_ms=33)
    return entry


def report(temp, measured=True):
    mixed = temp == "mixed"
    staged = [["Divider.ailuros", DIVIDER]]
    if mixed:
        staged.append(["background-room", ROOM])
    features = dict(measure=measured, heap_audit=measured, test_clock=True, jemalloc=False,
                    placement_test=False, worker_limits={"job.test": dict(
                        cores=2, memory_bytes=1 << 30, wall_ms=10000, max_inputs=32)}, instrumented=measured,
                    host="headless")
    machine = dict(features, temperature=temp, background=checker["BACKGROUND"] if mixed else "none",
                   binaries=dict(candidate_sha256="a"*64, baseline_sha256="b"*64),
                   version="0.1.0", machine="fixture", os="Linux", kernel="6.12", cpu="x86_64",
                   gpu=["0x1234:0x5678"], logical_cpus=8, memory_kib=1 << 24,
                   memory_allowance="max", power_mode="balanced", random_seed="none used",
                   build="release", scratch_profile=True, cache_state="populated",
                   refresh=dict(period_ns=16_666_667, offscreen=True), backend_threads=2,
                   inputs=[dict(case=CASE, sha256=RECIPE, display="1600x900", scale=1., providers=[])],
                   assets={"Divider.ailuros": DIVIDER})
    inputs = dict(features, threads=2, period_ns=16_666_667, divider=DIVIDER, recipe=RECIPE,
                  optimized=True, staged=staged)
    versions = ["candidate", "baseline"]
    attempt = dict(attempt=0, order=[versions[::(-1)**i] for i in range(5)],
                   comparison=dict(state="compared"))
    for side, name in enumerate(versions):
        rows = []
        for i in range(5):
            entry = interval(temp, measured)
            latencies = [p["ms"] for p in entry["frames"]["presses"]] if measured else []
            rows.append(dict(version=name, trial=i, position=(i+side) % 2, passed=True,
                             latency_source="Stage press to presented feedback",
                             latency_ms=latencies, latency_rank=190 if measured else None,
                             latency_p95_ms=33 if measured else None,
                             measurement=copy.deepcopy(inputs), temperature=temp, workloads=[entry],
                             cache_state="populated", directory=f"{temp}-{i}-{name}",
                             elapsed_ms=entry["ms"], cpu_ms=entry["cpu_ms"], peak_resident_kib=200,
                             rust_peak_bytes=4096 if measured else None,
                             throughput=dict(value=1000 / entry["ms"])))
        attempt[name] = dict(runs=rows, failures=[])
        for key in ("elapsed_ms", "cpu_ms", "throughput", "peak_resident_kib", "rust_peak_bytes"):
            value = rows[0][key]
            if value is None:
                continue
            if key == "throughput":
                value = value["value"]
            attempt[name][key] = dict(samples=[value] * 5, median=value, worst=value)
            attempt["comparison"][f"{key}_median_ratio"] = 1
    case = dict(case=CASE, passed=True, paired=dict(
        trials=5, attempts=[attempt], comparison=attempt["comparison"].copy()))
    return dict(failed=0, stopped=False, cases=[case], host="headless",
                instrumentation="on" if measured else "off", cost=dict(
                    state="measured", open=[], installation=machine,
                    binaries=machine["binaries"].copy()))


class PaintedWorkspace(unittest.TestCase):
    def setUp(self):
        self.warm = report("warm")
        self.mixed = report("mixed")
        self.attempt = self.mixed["cases"][0]["paired"]["attempts"][0]
        self.row = self.attempt["baseline"]["runs"][-1]
        self.entry = self.row["workloads"][0]

    def reject(self, text):
        with self.assertRaisesRegex(ValueError, text):
            compare(self.warm, self.mixed, True)

    def test_exact_limits_and_separate_cross_check(self):
        result = compare(self.warm, self.mixed, True)
        self.assertEqual((result["state"], result["worst_ratio"]), ("compared", 1.25))
        warm, mixed = report("warm", False), report("mixed", False)
        self.assertEqual(compare(warm, mixed, False, True)["state"], "cross-checked")
        with self.assertRaisesRegex(ValueError, "instrumentation"):
            compare(warm, mixed, True)
        with self.assertRaisesRegex(ValueError, "instrumentation"):
            compare(self.warm, self.mixed, False, True)

    def test_cannot_replace_a_failed_attempt_with_a_clean_one(self):
        second = copy.deepcopy(self.attempt)
        second["attempt"] = 1
        for name in ("candidate", "baseline"):
            for row in second[name]["runs"]:
                row["directory"] += "-retry"
        self.mixed["cases"][0]["paired"]["attempts"].append(second)
        self.assertEqual(compare(self.warm, self.mixed, True)["state"], "compared")
        self.entry["unknown"] = 1
        self.reject("callbacks")

    def test_trial_summary_must_match_raw_baseline_presses(self):
        for key, value in (("latency_rank", 191), ("latency_p95_ms", 30), ("latency_ms", []),
                           ("latency_source", "phase")):
            with self.subTest(key=key):
                old, self.row[key] = self.row[key], value
                self.reject("latency summary")
                self.row[key] = old
        self.row["failure"] = "timeout"
        self.reject("failed")

    def test_counter_free_reports_cannot_invent_timing_or_omit_feature_identity(self):
        warm, mixed = report("warm", False), report("mixed", False)
        row = mixed["cases"][0]["paired"]["attempts"][0]["candidate"]["runs"][0]
        row["latency_ms"] = [0.5]
        with self.assertRaisesRegex(ValueError, "latency summary"):
            compare(warm, mixed, False, True)
        for entry in (self.warm, self.mixed):
            entry["cost"]["installation"]["jemalloc"] = None
        self.reject("machine")

    def test_baseline_presses_need_distinct_matching_presentations(self):
        frames = self.entry["frames"]
        frames["presses"][-1]["covers_input"] = 198
        self.reject("unmatched")
        frames["presses"][-1]["covers_input"] = 199
        frames["presses"][-1]["seq"] = 198
        self.reject("duplicated presses")

    def test_raw_p95_median_and_rest_override_a_green_summary(self):
        frames = self.entry["frames"]
        press = frames["presses"][189]
        press["presented_ns"] += 1
        press["ms"] += 1e-6
        self.reject("press p95")
        press["presented_ns"] -= 1
        press["ms"] -= 1e-6
        frames["continuous_at_rest"] = True
        self.reject("rest")
        frames["continuous_at_rest"] = False
        self.entry["render"]["stage_cpu_ns"] = [1_000_001] * 200
        frames["stage_cpu_ms"] = [1.000001] * 200
        self.reject("Stage median")

    def test_batch_needs_the_due_remainder(self):
        b = self.entry["background"]
        b["start"]["simulated_ns"] = 1_499_999_999
        b["sim_ns"] = b["end"]["simulated_ns"] - b["start"]["simulated_ns"]
        for part, backlog in ((3, 0), (4, 0), (64, 0), (64, 192)):
            b["start"].update(edges=512+part, timer_events=512+part, most_edges=3, backlog=backlog)
            b.update(edges=12_800-part, timer_events=12_800-part)
            if backlog == 192:
                self.assertEqual(compare(self.warm, self.mixed, True)["state"], "compared")
            else:
                self.reject("lamp transitions")

    def test_profiles_and_machine_must_be_complete_across_both_temperatures(self):
        for measured in (True, False):
            warm, mixed = report("warm", measured), report("mixed", measured)
            base = warm["cases"][0]["paired"]["attempts"][0]["baseline"]["runs"][-1]
            candidate = mixed["cases"][0]["paired"]["attempts"][0]["candidate"]["runs"][0]
            original = candidate["directory"]
            candidate["directory"] = "nested/../" + base["directory"]
            with self.assertRaisesRegex(ValueError, "reused"):
                compare(warm, mixed, measured, not measured)
            candidate["directory"] = original
            machines = [r["cost"]["installation"] for r in (warm, mixed)]
            for key in ("cpu", "os", "kernel", "machine", "gpu", "logical_cpus", "random_seed",
                        "power_mode", "memory_kib", "memory_allowance", "worker_limits"):
                values = [m.pop(key) for m in machines]
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, "machine"):
                    compare(warm, mixed, measured, not measured)
                for machine, value in zip(machines, values):
                    machine[key] = value
            for machine in machines:
                machine["test_clock"] = False
            with self.assertRaisesRegex(ValueError, "scale build"):
                compare(warm, mixed, measured, not measured)
            for machine in machines:
                machine["test_clock"] = True
            machines[1]["background"] = "another room"
            with self.assertRaisesRegex(ValueError, "background"):
                compare(warm, mixed, measured, not measured)

    def test_callback_minimum_and_wall_progress_also_apply_with_counters_off(self):
        for measured in (True, False):
            warm, mixed = report("warm", measured), report("mixed", measured)
            run = mixed["cases"][0]["paired"]["attempts"][0]["candidate"]["runs"][0]
            entry = run["workloads"][0]
            entry.update(on_time=1, late=0)
            with self.assertRaisesRegex(ValueError, "callbacks"):
                compare(warm, mixed, measured, not measured)
            entry.update(on_time=198, late=2)
            bg = entry["background"]
            bg["end"].update(edges=768, timer_events=768, least_edges=3, most_edges=3,
                             simulated_ns=1_500_000_000)
            bg.update(edges=256, timer_events=256, sim_ns=500_000_000)
            with self.assertRaisesRegex(ValueError, "foreground elapsed"):
                compare(warm, mixed, measured, not measured)

    def test_room_boundaries_must_be_possible_even_with_a_valid_delta(self):
        bg = self.entry["background"]
        for point in (bg["start"], bg["end"]):
            point["simulated_ns"] += 3_600_000_000_000
        self.reject("lamp transitions")
        self.entry["background"] = room()
        self.entry["background"]["end"]["backlog"] = 256
        self.reject("lamp transitions")
        self.entry["background"] = room()
        for point in ("start", "end"):
            self.entry["background"][point]["steps"] = -1
        self.reject("invalid lamp")

    def test_press_order_clocks_and_gpu_costs_on_timely_frames(self):
        frames = self.entry["frames"]
        p = frames["presses"][2]
        for key, value in (("latch_ns", -1), ("seq", -1), ("covers_input", -1),
                           ("serial", 1), ("serial", 6)):
            old, p[key] = p[key], value
            with self.subTest(key=key):
                self.reject("unmatched|out of order")
            p[key] = old
        self.entry["render"]["gpu_ns"][2] = 5_000_000_000
        self.reject("unmatched")

    def test_baseline_needs_the_same_inputs_and_alternation(self):
        self.row["position"] = 0
        self.reject("out of order")
        self.row["position"] = 1
        self.row["measurement"]["divider"] = "0" * 64
        self.reject("input, host or build changed")

    def test_noisy_samples_cannot_hide_in_a_passing_median(self):
        self.row["peak_resident_kib"] = 221
        self.reject("inconsistent baseline peak_resident_kib")
        summary = self.attempt["baseline"]["peak_resident_kib"]
        summary["worst"] = summary["samples"][-1] = 221
        self.reject("noisy baseline peak_resident_kib")

    def test_extra_jobs_and_missing_frame_samples_fail(self):
        self.entry["jobs"] = 1
        self.reject("no jobs")
        self.entry["jobs"] = 0
        self.entry["render"]["stage_cpu_ns"].pop()
        self.reject("Stage samples")

    def test_frame_clocks_and_raw_counts_override_completion_flags(self):
        for key in ("gpu_ns", "stage_cpu_ns"):
            samples = self.entry["render"][key]
            original, samples[0] = samples[0], 0
            self.reject("Stage samples")
            samples[0] = original
        frames = self.entry["frames"]
        frames["serials"].reverse()
        self.reject("callback serials")
        frames["serials"].reverse()
        p = frames["presses"][0]
        self.entry["t0_ns"] += 1
        self.reject("unmatched")
        self.entry["t0_ns"] -= 1
        p["inputs_ns"] = p["answered_ns"] - 1
        self.reject("unmatched")

    def test_coalesced_presses_must_agree_on_the_frame(self):
        first, second = self.entry["frames"]["presses"][:2]
        first["serial"] = second["serial"]
        self.reject("unmatched")
        first.update(dict(second, seq=first["seq"]))
        self.assertEqual(compare(self.warm, self.mixed, True)["state"], "compared")

    def test_gpu_completion_and_miss_evidence_must_match_the_press(self):
        frames = self.entry["frames"]
        press = frames["presses"][0]
        for key, bad in (("gpu_done_ns", [None, 0, press["presented_ns"] + 1]),
                         ("target_ns", [press["presented_ns"] + 1, press["presented_ns"] - 16_666_667])):
            old = press[key]
            for value in bad:
                press[key] = value
                self.reject("unmatched")
            press[key] = old
        frames["misses"][0]["t_gpu_done"] += 1
        self.reject("unmatched")

    def test_late_frame_without_a_press_still_needs_its_own_clocks_and_costs(self):
        frames = self.entry["frames"]
        miss = frames["misses"][0]
        i = miss["serial"] - 1
        # Both button replies landed in the next frame. This late redraw
        # has no press whose timestamps could expose a corrupt record.
        frames["presses"][i].update(dict(frames["presses"][i+1], seq=i))
        self.assertEqual(compare(self.warm, self.mixed, True)["state"], "compared")
        for key, value in (("t_latch", miss["t_inputs"] + 1),
                           ("t_built", miss["t_submitted"] + 1),
                           ("cpu_ns", miss["cpu_ns"] + 1),
                           ("gpu_total_ns", miss["gpu_total_ns"] + 1)):
            with self.subTest(key=key):
                old, miss[key] = miss[key], value
                self.reject("late frame")
                miss[key] = old

    def test_consistently_malformed_identities_and_open_issues_cannot_qualify(self):
        for item in (self.warm, self.mixed):
            item["cost"]["installation"].pop("binaries")
        self.reject("executable identity")
        for item in (self.warm, self.mixed):
            item["cost"]["installation"]["binaries"] = item["cost"]["binaries"].copy()
        for key in ("candidate_sha256", "baseline_sha256"):
            for report in (self.warm, self.mixed):
                report["cost"]["binaries"][key] = "c" * 64
            self.reject("executable identity")
            for report in (self.warm, self.mixed):
                report["cost"]["binaries"][key] = "z" * 64
            self.reject("executable identity")
            for report in (self.warm, self.mixed):
                report["cost"]["binaries"][key] = ("a" if key == "candidate_sha256" else "b") * 64
        self.mixed["cost"]["open"].append("missing comparison")
        self.reject("unqualified")


if __name__ == "__main__":
    unittest.main()
