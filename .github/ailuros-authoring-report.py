"""Reconcile every authoring trial with its saved samples, including retries.

An Actions runner supplies a paired comparison. This does not award the
separate reference-machine trial, even when every operation passes.
"""
import argparse
import collections
import json
import math
import os
import re
import statistics
from pathlib import Path

EDIT = "ailuros.open-and-edit"
ASSEMBLY = "ailuros.board-and-assembly"
ACTIONS = {
    EDIT: ("grant_to_selection", "change_to_finding", "undo", "save_to_receipt"),
    ASSEMBLY: ("time_to_preview", "move", "exact_fit", "copper", "repair_preview",
               "publish_repair", "repaired_fit", "refresh_mesh", "verify_delivery"),
}
VERSIONS = ("candidate", "baseline")


def require(ok, why):
    if not ok:
        raise ValueError(why)


def program(path):
    lines = path.read_text().splitlines()
    revision, = (s.split()[1] for s in lines if s.startswith("revision "))
    digest, = (s.split()[0] for s in lines if s.endswith("  target/release/lince-interface"))
    require(re.fullmatch("[a-f0-9]{64}", digest), f"missing binary digest in {path}")
    return revision, digest


def operations(row, warm, measured, label):
    """Read the placements, edits and geometry before considering their cost."""
    observations = row["observations"]
    require([s["sample_for"] for s in observations] == [EDIT, ASSEMBLY],
            f"{label}: both project editing and assembly must be observed")
    costs, inputs = {}, []
    for series in observations:
        work = series["sample_for"]
        rows = series["observation"]["samples"]
        if work == EDIT:
            expected = [(rev if not n else f"{rev}-isolated-{n}", n)
                        for rev in ("bench-1", "card-2") for n in (0, 1, 10, 100)]
        else:
            expected = [("assembly-1", 1), ("assembly-100", 100)]
        require(len(rows) == len(expected), f"{label}: missing {work} size")
        for sample, (name, copies) in zip(rows, expected):
            context = f"{label}/{name}"
            require(re.fullmatch("[a-f0-9]{64}", sample["input_sha256"]), context)
            inputs.append([work, name, sample["input_sha256"]])
            require(sample["jobs"] == (0 if measured else None), f"{context}: worker jobs")
            if work == EDIT:
                require((sample["revision"], sample["isolated_occurrences"]) == (name, copies)
                        and sample["bytes_read"] > 0 and sample["bytes_written"] > 0
                        and re.fullmatch("[a-f0-9]{64}", sample["receipt_sha256"]),
                        f"{context}: missing archive, changed placement or missing receipt")
                require(sample["published_edits"] == sample["recomputed"] == 1
                        and sample["hits"] == max(1, copies)
                        and sample["checked_against_rebuild"] == max(1, copies) + 1
                        and sample["findings"] > 0, f"{context}: W1 invalidation or rebuild")
            else:
                require(sample["occurrences"] == copies and sample["affected"] == 1
                        and sample["query_evaluations"] == 1 and sample["query_hits"] == copies - 1
                        and sample["primed"] is warm and sample["refreshed_from_cache"] is warm
                        and sample["rebuilt"] == sample["initial_mesh_builds"] == int(not warm),
                        f"{context}: J1 invalidation or mesh reuse")
                require(sample["obstruction_mm"] == [1.5, -0.5]
                        and sample["repaired_mm"] == [0.5, 0.5],
                        f"{context}: incorrect obstruction or repaired clearance")
            for action in ACTIONS[work]:
                mark = sample[action]
                keys = ["cpu_ns", "elapsed_ns"]
                if measured:
                    require(0 <= mark["live_bytes"] <= mark["peak_bytes"],
                            f"{context}/{action}: invalid heap interval")
                    keys.append("peak_bytes")
                else:
                    require(mark["live_bytes"] is None and mark["peak_bytes"] is None,
                            f"{context}/{action}: expected counters off")
                for key in keys:
                    require(type(mark[key]) is int and mark[key] >= 0,
                            f"{context}/{action}/{key}: missing sample")
                    costs[f"{name}/{action}/{key}"] = mark[key]
    return inputs, costs


def check_profile(row, machine, directories, label):
    directory = row["directory"]
    require(isinstance(directory, str) and directory.strip(), f"{label}: missing profile")
    directory = os.path.normpath(directory)
    require(directory not in (".", "/", "//") and directory not in directories,
            f"{label}: missing or reused profile")
    directories.add(directory)
    build = row["measurement"]
    recipe, = machine["inputs"]
    require(machine["scratch_profile"] and machine["build"] == "release"
            and machine["cache_state"] == row["cache_state"]
            and machine["temperature"] == row["temperature"]
            and machine["backend_threads"] == build["threads"]
            and machine["refresh"]["period_ns"] == build["period_ns"]
            and all(machine[k] == build[k] for k in (
                "host", "instrumented", "measure", "heap_audit", "test_clock",
                "jemalloc", "placement_test", "worker_limits")),
            f"{label}: installation and measured trial disagree")
    require(recipe["case"] == "ailuros_authoring_cost" and recipe["sha256"] == build["recipe"]
            and machine["assets"]["Divider.ailuros"] == build["divider"]
            and build["staged"] == [["Divider.ailuros", build["divider"]]]
            and all(re.fullmatch("[0-9a-f]{64}", build[key]) for key in ("recipe", "divider")),
            f"{label}: wrong recipe or staged Divider")


def check_intervals(workloads, phases, temperature, measured, label):
    previous_end = 0
    for work, phase in zip(workloads, phases, strict=True):
        start, end = work["t0_ns"], work["t1_ns"]
        require(work["case"] == phase["case"] == "ailuros_authoring_cost"
                and work["temperature"] == temperature
                and work["instrumentation"] == ("on" if measured else "off")
                and previous_end <= start < end
                and math.isclose(work["ms"], (end - start) / 1e6)
                and 0 < work["ms"] <= phase["elapsed_ms"]
                and 0 <= work["cpu_ms"] <= phase["cpu_ms"],
                f"{label}/{work['workload']}: invalid interval or enclosing phase")
        previous_end = end


def validate_trial(row, index, version, temperature, measured, attempt, start, *, control=False):
    label = f"{temperature}/{attempt}/{version}/{index}"
    warm = temperature == "warm"
    require(row["passed"] and row["failure"] is None and row["trial"] == index
            and row["position"] == (start + index + VERSIONS.index(version)) % 2
            and row["version"] == version, f"{label}: failed or out of order")
    features = row["measurement"]
    require(features["optimized"] and features["test_clock"] and features["host"] == "null"
            and features["instrumented"] is measured and features["heap_audit"] is measured
            and row["temperature"] == temperature
            and row["cache_state"] == ("populated" if warm else "empty"),
            f"{label}: wrong build or caches")
    require([w["workload"] for w in row["workloads"]] == [EDIT, ASSEMBLY],
            f"{label}: incomplete workloads")
    phases = [p for p in row["phases"] if not p["baseline"]]
    wall = [p["elapsed_ms"] for p in phases]
    require(len(wall) == 2 and min(wall) > 0 and row["latency_rank"] == 2
            and row["latency_ms"] == wall and row["latency_p95_ms"] == max(wall)
            and math.isclose(row["elapsed_ms"], sum(wall))
            and math.isclose(row["cpu_ms"], sum(p["cpu_ms"] for p in phases))
            and math.isclose(row["throughput"]["value"], 2000 / sum(wall)),
            f"{label}: phase totals, latency or throughput")
    check_intervals(row["workloads"], phases, temperature, measured, label)
    # The old cost baseline was published before direct-session owner
    # counters existed. Its raw generations, edits, jobs and inputs are
    # checked below. Only the new driver can supply this additional trace.
    if version == "candidate" or control:
        for work, series in zip(row["workloads"], row["observations"]):
            samples = series["observation"]["samples"]
            expected = 2 if measured else None
            require(all(s["events"] == expected for s in samples)
                    and work["events"] == (2 * len(samples) if measured else None)
                    and work["jobs"] == (0 if measured else None),
                    f"{label}/{work['workload']}: individual publications disagree with totals")
    return operations(row, warm, measured, label)


METRICS = ("cpu_ms", "elapsed_ms", "throughput", "peak_resident_kib", "rust_peak_bytes")


def totals(attempt, number, measured):
    """Rebuild medians, worst runs, noise and review from each of the ten observations."""
    noise, review, medians = [], [], {}
    for side in VERSIONS:
        group = attempt[side]
        runs = group["runs"]
        label = f"{number}/{side}"
        require(len(runs) == 5 and not group["failures"], f"{label}: lost trial")
        for row in runs:
            phases = [p for p in row["phases"] if not p["baseline"]]
            require(len(phases) == 2 and all(
                p["elapsed_ms"] > 0 and p["cpu_ms"] >= 0 and p["peak_kib"] > 0
                and (p["rust_peak_bytes"] >= p["rust_live_bytes"] >= 0 if measured
                     else p["rust_peak_bytes"] is None and p["rust_live_bytes"] is None)
                for p in phases), f"{label}: missing phase peak or time")
            require(row["peak_resident_kib"] == max(p["peak_kib"] for p in phases)
                    and row["rust_peak_bytes"] == (max(p["rust_peak_bytes"] for p in phases)
                                                  if measured else None),
                    f"{label}: wrong memory high water")
        medians[side] = {}
        for key in (*METRICS, "latency_p95_ms"):
            if key == "throughput":
                unit = "measured phases per wall s"
                require(group[key]["unit"] == unit and all(r[key]["unit"] == unit for r in runs),
                        f"{label}: changed throughput units")
                values = [r[key]["value"] for r in runs]
            else:
                values = [r[key] for r in runs]
            if key == "rust_peak_bytes" and not measured:
                require(values == [None] * 5
                        and group[key] == dict(samples=[], median=None, worst=None),
                        f"{label}: heap claimed with counters off")
                medians[side][key] = None
                continue
            require(all(math.isfinite(v) and v > 0 for v in values),
                    f"{label}/{key}: missing or nonpositive value")
            median = statistics.median(values)
            samples = "per_run" if key == "latency_p95_ms" else "samples"
            worst = min(values) if key == "throughput" else max(values)
            require(group[key][samples] == values and group[key]["median"] == median
                    and group[key]["worst"] == worst, f"{label}/{key}: inconsistent summary")
            medians[side][key] = median
            if key in METRICS and (max(values) - min(values)) / median > 0.10:
                noise.append(f"{side}: {key} noisy (spread past 10% of its median)")
    comparison = attempt["comparison"]
    for key in ("cpu_ms", "elapsed_ms", "rust_peak_bytes", "throughput", "peak_resident_kib"):
        present = medians["baseline"][key] is not None
        ratio = medians["candidate"][key] / medians["baseline"][key] if present else None
        actual = comparison[f"{key}_median_ratio"]
        require(math.isclose(actual, ratio) if present else actual is None,
                f"{number}: {key} ratio")
        if key in ("cpu_ms", "elapsed_ms", "rust_peak_bytes") and present and ratio > 1.10:
            review.append(f"{key} rose by more than 10%")
        if key == "throughput" and ratio < 0.90:
            review.append("throughput fell by more than 10%")
    state = "repeat" if noise else "review" if review else "compared"
    require(comparison["measurement_complete"] is True
            and comparison["repeat"] == noise and comparison["review"] == review
            and comparison["noise_only"] == (bool(noise) and not review)
            and comparison["state"] == state, f"{number}: concealed noise or unresolved review")
    return review


def thread_timing(attempt, operation):
    """Subtract within each run. Time outside this thread does not identify a cause."""
    readings = {}
    for side in VERSIONS:
        costs = attempt[side]["authoring"]["costs"]
        elapsed = costs[f"{operation}/elapsed_ns"]["samples"]
        cpu = costs[f"{operation}/cpu_ns"]["samples"]
        gaps = [wall - active for wall, active in zip(elapsed, cpu, strict=True)]
        readings[side] = dict(elapsed_minus_cpu_ns=gaps, median_ns=statistics.median(gaps),
                              worst_ns=max(gaps))
    return readings


def review_series(attempts, flagged):
    operations = {key.rsplit("/", 1)[0] for key in flagged}
    series = []
    for attempt in attempts:
        comparison = attempt["comparison"]
        costs = {key: {side: attempt[side]["authoring"]["costs"][key]["median"]
                       for side in VERSIONS}
                 for key in sorted(attempt["candidate"]["authoring"]["costs"])
                 if key.rsplit("/", 1)[0] in operations}
        series.append(dict(attempt=attempt["attempt"], state=comparison["state"],
                           noise=comparison["repeat"], alerts=comparison["review"],
                           above_ten_percent=comparison["authoring"]["above_ten_percent"],
                           noisy_increases=comparison["authoring"].get("noisy_increases", []),
                           io_pressure=attempt.get("io_pressure"),
                           medians=costs, order=attempt["order"],
                           timing={key: thread_timing(attempt, key) for key in sorted(operations)}))
    return series


def check_round(attempt, number, compared):
    start = (1 - next(iter(compared))) if len(compared) == 1 else number % 2
    expected = [list(VERSIONS[::(-1)**(i + start)]) for i in range(5)]
    require(attempt["attempt"] == number and attempt["order"] == expected,
            f"incorrect pairing in attempt {number}")
    pressure = attempt.get("io_pressure")
    require(isinstance(pressure, dict)
            and all(type(pressure.get(k)) is int and pressure[k] >= 0
                    for k in ("elapsed_us", "before_us", "after_us", "stalled_us"))
            and pressure["elapsed_us"] > 0
            and pressure["stalled_us"] == pressure["after_us"] - pressure["before_us"],
            f"invalid I/O pressure in attempt {number}")
    return start


def confirmation_keys(attempt, flags):
    def noisy(cost):
        samples = cost["samples"]
        return cost["median"] > 0 and (max(samples) - min(samples)) * 10 > cost["median"]

    unstable = [key for key in flags if any(
        noisy(attempt[side]["authoring"]["costs"][key]) for side in VERSIONS)]
    comparison = attempt["comparison"]
    require(comparison["authoring"]["noisy_increases"] == unstable,
            "incorrect classification of noisy increases")
    return set(flags) - set(unstable) if comparison["state"] == "repeat" else set(flags)


def verify(report, root, temperature, instrumented, *, control=False):
    revision, candidate = program(root / "program.log")
    if control:
        previous, baseline = revision, candidate
    else:
        previous, baseline = program(root / "baseline.log")
        require(previous != revision and candidate != baseline, "identical builds")
    case, = report["cases"]
    reproduction, = report["reproduce"]
    require(reproduction["build"]["revision"] == revision
            and report["cost"]["installation"].get("binaries") == report["cost"]["binaries"]
            and report["cost"]["binaries"] == dict(candidate_sha256=candidate,
                                                     baseline_sha256=baseline),
            "wrong binary or report revision")
    require(case["case"] == "ailuros_authoring_cost" and not report["stopped"]
            and report["host"] == "null"
            and report["instrumentation"] == ("on" if instrumented else "off"),
            f"{temperature}: incomplete authoring report")
    paired = case["paired"]
    require(paired["trials"] == 5 and 1 <= len(paired["attempts"]) <= 8, "expected five pairs")
    repeated = collections.Counter()
    alerts = collections.Counter()
    compared = set()
    fixture, features = None, None
    directories = set()
    for number, attempt in enumerate(paired["attempts"]):
        start = check_round(attempt, number, compared)
        medians = {}
        for version in VERSIONS:
            rows = attempt[version]["runs"]
            require(len(rows) == 5 and not attempt[version]["failures"],
                    f"{temperature}/{number}/{version}: incomplete trials")
            collected = collections.defaultdict(list)
            for i, row in enumerate(rows):
                inputs, costs = validate_trial(row, i, version, temperature, instrumented, number, start,
                                               control=control)
                check_profile(row, report["cost"]["installation"], directories,
                              f"{temperature}/{number}/{version}/{i}")
                if fixture is None:
                    fixture, features = inputs, row["measurement"]
                require(fixture == inputs and features == row["measurement"],
                        f"{temperature}/{number}/{version}/{i}: different build settings or inputs")
                for key, value in costs.items():
                    collected[key].append(value)
            detail = attempt[version]["authoring"]
            require(not detail["missing"] and detail["inputs"] == fixture
                    and set(detail["costs"]) == set(collected),
                    f"{temperature}/{number}/{version}: missing costs or changed inputs")
            medians[version] = {}
            for key, samples in collected.items():
                median = statistics.median(samples)
                require(detail["costs"][key] == dict(samples=samples, median=median, worst=max(samples)),
                        f"{temperature}/{number}/{version}/{key}: raw measurements disagree")
                medians[version][key] = median
        alerts.update(totals(attempt, number, instrumented))
        current, prior = medians["candidate"], medians["baseline"]
        comparison = attempt["comparison"]["authoring"]
        flags = sorted(k for k in current if current[k] * 10 > prior[k] * 11)
        require(flags == comparison["above_ten_percent"],
                f"{temperature}/{number}: inconsistent ten percent review")
        for key, value in current.items():
            ratio = comparison["median_ratios"][key]
            require(math.isclose(ratio, value / prior[key]) if prior[key] else ratio is None,
                    f"{temperature}/{number}/{key}: inconsistent ratio")
        repeated.update(confirmation_keys(attempt, flags))
        if attempt["comparison"]["state"] == "compared":
            compared.add(start)
    issues = sorted(k for k, count in repeated.items() if count > 1)
    last = paired["comparison"]
    balanced = compared == {0, 1}
    require(last["authoring"]["balanced"] is balanced, "incorrect balance of stable comparisons")
    require(issues == last["authoring"].get("repeated_increases", []),
            f"{temperature}: incorrect recurring flags")
    final = dict(last, authoring={k: v for k, v in last["authoring"].items()
                                  if k not in ("repeated_increases", "balanced")})
    require(final == paired["attempts"][-1]["comparison"], f"{temperature}: stale comparison")
    return dict(revision=revision, baseline=previous, temperature=temperature, control=control,
                instrumented=instrumented, runs=10 * len(paired["attempts"]),
                costs_per_run=len(current), comparison=last["state"], review=issues, balanced=balanced,
                repeated_alerts=sorted(k for k, count in alerts.items() if count > 1),
                outstanding=last["authoring"]["above_ten_percent"],
                series=review_series(paired["attempts"], issues + last["authoring"]["above_ten_percent"]),
                reference=report["cost"]["state"])


def qualify(report, result):
    require(not result.get("control"), "a same-binary control cannot qualify a comparison")
    temperature = result["temperature"]
    reasons = []
    if not result["balanced"]:
        reasons.append("need stable comparisons with opposite starting versions")
    if result["comparison"] != "compared":
        if result.get("series"):
            reasons.extend(result["series"][-1]["noise"])
        reasons.append(f"comparison state {result['comparison']}")
    for label, keys in (("repeated increase", result["review"]),
                        ("repeated alert", result["repeated_alerts"]),
                        ("final increase", result["outstanding"])):
        reasons.extend(f"{label} in {key}" for key in keys)
    if not report["cases"][0]["passed"] or report["passed"] != 1 or report["failed"] != 0:
        reasons.append("failed authoring case")
    require(not reasons, f"{temperature}: " + ", ".join(reasons))


def compare_control(original, control, root, temperature, instrumented):
    def conditions(report):
        machine = report["cost"]["installation"].copy()
        machine.pop("binaries")
        inputs = report["cases"][0]["paired"]["attempts"][0]["candidate"]["authoring"]["inputs"]
        return machine, inputs

    previous = verify(original, root, temperature, instrumented)
    result = verify(control, root, temperature, instrumented, control=True)
    require(conditions(original) == conditions(control), "control machine or workload changed")
    result["repeated_in_both"] = sorted(set(result["review"]) & set(previous["review"]))
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("report", type=Path)
    parser.add_argument("temperature", choices=["warm", "cold"])
    parser.add_argument("instrumentation", choices=["on", "off"])
    parser.add_argument("--control", action="store_true", help="diagnose variation within one build")
    args = parser.parse_args()
    report = json.loads(args.report.read_bytes())
    config = args.report.parent, args.temperature, args.instrumentation == "on"
    if args.control:
        path = args.report.with_name(f"drive-pairs-{args.temperature}-report.json")
        result = compare_control(json.loads(path.read_bytes()), report, *config)
    else:
        result = verify(report, *config)
    print(json.dumps(result, indent=2), flush=True)
    # Preserve the raw checks on a noisy series as well. A successful
    # reconciliation alone cannot pass a failed or unresolved comparison.
    if not args.control:
        qualify(report, result)
