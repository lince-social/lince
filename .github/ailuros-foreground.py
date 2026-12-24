"""Compare the *same* 25 foreground visits with and without Blink.

The CI console records one diagnostic pair. Only --qualify with a pair
of painted, paired-version reports can qualify a performance comparison.
Use --cross-check for the same pairs with counters off. Keep both source
reports, including every earlier attempt.
"""
import argparse
import json
import math
import re
import statistics
import sys
from pathlib import Path

CASE = "ailuros_workspace_interaction"
WORKLOAD = "ailuros.workspace-interaction"
LIMIT = 1.25
PERIOD_NS = 16_666_667


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value) is not None


def check_room(room, label):
    """Reconcile both endpoints, including a snapshot between timer batches."""
    start, end = room["start"], room["end"]
    for point in (start, end):
        require(point["running"] and point["observed"] and point["solvers"] == 0
                and point["copies"] == point["timers"] == 256,
                f"{label}: not an observed 256-timer room")
        cycles, part = divmod(point["edges"], 256)
        require(cycles >= 0 and point["edges"] == point["timer_events"]
                and point["least_edges"] == cycles
                and point["most_edges"] == cycles + bool(part)
                and part % 64 == 0 and point["backlog"] in (256, (-part) % 256),
                f"{label}: missing, staggered or unexplained lamp transitions")
    ns = end["simulated_ns"] - start["simulated_ns"]
    period = 500_000_000
    require(room["passed"] and start["steps"] == end["steps"]
            and room["edges"] == room["timer_events"] == end["edges"] - start["edges"] > 0
            and room["sim_ns"] == ns > 0
            and end["least_edges"] >= start["least_edges"]
            and end["most_edges"] >= start["most_edges"]
            and max(0, end["least_edges"] - start["most_edges"]) >= ns // period - 1
            and end["most_edges"] - start["least_edges"] <= (ns + period - 1) // period + 1,
            f"{label}: timed room did not progress with the foreground")


def check_frames(entry, label, instrumented):
    on, late, unknown = (entry[key] for key in ("on_time", "late", "unknown"))
    count = on + late
    require(all(type(n) is int for n in (on, late, unknown))
            and on > 0 and late >= 0 and unknown == 0 and on * 100 >= 99 * count,
            f"{label}: missing or late callbacks ({on} on time, {late} late, {unknown} unknown)")
    if not instrumented:
        require(all(entry.get(k) is None for k in ("events", "jobs", "presses", "frames")),
                f"{label}: counters present in the uninstrumented cross-check")
        return
    require(entry["events"] == 175 and entry["jobs"] == 0 and entry["presses"] == 200,
            f"{label}: expected 25 visits, 175 events, 200 presses and no jobs")
    f, render = entry["frames"], entry["render"]
    require(f["passed"] and f["complete"] and not f["open"]
            and not f["continuous_at_rest"] and abs(f["refresh_hz"] - 60) < 0.001
            and math.isclose(f["on_time_fraction"], on / count),
            f"{label}: frame limits, rest or callback trace failed")
    serials = set(f["serials"])
    misses = {m["serial"]: m for m in f["misses"]}
    require(len(f["serials"]) == len(serials) == count and f["serials"] == sorted(serials)
            and len(f["misses"]) == len(misses) == late
            and all(m["late"] and m["serial"] in serials
                    and entry["t0_ns"] <= m["t_presented"] < entry["t1_ns"]
                    and m["t_submitted"] <= m["t_gpu_done"] <= m["t_presented"]
                    and 0 < m["target_vblank"] < m["t_presented"] - PERIOD_NS // 2
                    for m in f["misses"]),
            f"{label}: incomplete callback serials or misses")
    cpu = f["stage_cpu_ms"]
    require(render["complete"] and render["gpu_complete"]
            and len(cpu) == len(render["stage_cpu_ns"]) == len(render["gpu_ns"]) == count
            and all(type(ns) is int and ns > 0 for ns in render["gpu_ns"])
            and all(type(ns) is int and ns > 0 and math.isclose(t, ns / 1e6)
                    for t, ns in zip(cpu, render["stage_cpu_ns"], strict=True)),
            f"{label}: missing or inconsistent Stage samples")
    median = statistics.median(cpu)
    require(median <= 1 and math.isclose(median, f["stage_cpu_p50_ms"]),
            f"{label}: Stage median is {median} ms")
    # A late repaint need not answer a button. Match its clocks and costs
    # against the same frame in the ordered samples even if no press names it.
    for i, serial in enumerate(f["serials"]):
        if serial in misses:
            m = misses[serial]
            require(0 < m["t_latch"] <= m["t_inputs"] <= m["t_built"] <= m["t_submitted"]
                    and m["cpu_ns"] == render["stage_cpu_ns"][i]
                    and m["gpu_total_ns"] == render["gpu_ns"][i],
                    f"{label}: inconsistent clocks or costs for late frame {serial}")
    presses = f["presses"]
    require(len(presses) == len({p["seq"] for p in presses}) == 200,
            f"{label}: missing or duplicated presses")
    durations = []
    presentations = {serial: tuple(m[k] for k in (
        "t_latch", "t_inputs", "t_built", "t_submitted", "t_gpu_done", "t_presented",
        "covers_input", "target_vblank")) for serial, m in misses.items()}
    for p in presses:
        ns = p["presented_ns"] - p["received_ns"]
        # Several replies can reach a single frame during the last input drain.
        # They must agree on that frame's frozen coverage, clocks and presentation.
        stamp = tuple(p[k] for k in ("latch_ns", "inputs_ns", "built_ns", "submitted_ns",
                                     "gpu_done_ns", "presented_ns", "covers_input", "target_ns"))
        require(p["serial"] in serials and p["seq"] <= p["covers_input"]
                and entry["t0_ns"] <= p["received_ns"] <= p["routed_ns"] <= p["answered_ns"]
                <= p["inputs_ns"] <= p["built_ns"] <= p["submitted_ns"]
                and type(p["gpu_done_ns"]) is int
                and p["submitted_ns"] <= p["gpu_done_ns"] <= p["presented_ns"] < entry["t1_ns"]
                and 0 < p["target_ns"] <= p["presented_ns"]
                and (p["serial"] in misses) == (p["presented_ns"] - p["target_ns"] > PERIOD_NS // 2)
                and p["latch_ns"] <= p["inputs_ns"]
                and presentations.setdefault(p["serial"], stamp) == stamp
                and math.isclose(p["ms"], ns / 1e6, abs_tol=0.000001),
                f"{label}: unmatched or inconsistent press {p['seq']}")
        durations.append(ns)
    p95 = sorted(durations)[math.ceil(len(durations) * 0.95) - 1]
    require(p95 <= 33_000_000 and math.isclose(p95 / 1e6, f["press_p95_ms"]),
            f"{label}: press p95 is {p95 / 1e6} ms")


def check_totals(attempt, measured, label, accepted):
    """Rebuild summaries from both sets of raw samples, including retries."""
    metrics = ["elapsed_ms", "cpu_ms", "throughput", "peak_resident_kib"]
    if measured:
        metrics.append("rust_peak_bytes")
    for key in metrics:
        medians = []
        for side in ("candidate", "baseline"):
            series = attempt[side]
            values = [r[key]["value"] if key == "throughput" else r[key] for r in series["runs"]]
            median = statistics.median(values)
            worst = min(values) if key == "throughput" else max(values)
            summary = series[key]
            require(min(values) > 0 and all(map(math.isfinite, values))
                    and values == summary["samples"]
                    and math.isclose(median, summary["median"])
                    and math.isclose(worst, summary["worst"]),
                    f"{label}: inconsistent {side} {key} summary")
            if accepted:
                require((max(values) - min(values)) / median <= 0.10,
                        f"{label}: noisy {side} {key}")
            medians.append(median)
        ratio = medians[0] / medians[1]
        require(math.isclose(attempt["comparison"][f"{key}_median_ratio"], ratio),
                f"{label}: inconsistent {key} ratio")
        if accepted and key != "peak_resident_kib":
            require(ratio >= 0.90 if key == "throughput" else ratio <= 1.10,
                    f"{label}: {key} requires review")


def paired_rows(case, machine, temp, instrumented):
    paired = case["paired"]
    attempts = paired["attempts"]
    require(paired["trials"] == 5 and attempts and paired["comparison"]["state"] == "compared"
            and attempts[-1]["comparison"] == paired["comparison"],
            f"{temp}: incomplete paired comparison")
    expected = None
    directories = set()
    for n, attempt in enumerate(attempts):
        require(attempt["attempt"] == n, f"{temp}: missing attempt")
        for side, name in enumerate(("candidate", "baseline")):
            series = attempt[name]
            require(len(series["runs"]) == len(attempt["order"]) == 5 and not series["failures"],
                    f"{temp}: failed or missing trial in attempt {n}")
            for i, row in enumerate(series["runs"]):
                label = f"{temp} attempt {n} {name} trial {i + 1}"
                require(row["trial"] == i and row["version"] == name
                        and row["position"] == (i + side) % 2
                        and attempt["order"][i][row["position"]] == name,
                        f"{label}: missing or out of order")
                require(row["directory"] and row["directory"] not in directories
                        and row["cache_state"] == "populated", f"{label}: reused or cold profile")
                directories.add(row["directory"])
                m = row["measurement"]
                if expected is None:
                    expected = m
                require(m == expected and m["host"] == machine["host"] == "headless"
                        and m["period_ns"] == machine["refresh"]["period_ns"] == PERIOD_NS
                        and m["instrumented"] == machine["instrumented"] == instrumented
                        and m["threads"] == machine["backend_threads"]
                        and all(m[k] == machine[k] for k in (
                            "measure", "heap_audit", "test_clock", "jemalloc", "worker_limits",
                            "placement_test")), f"{label}: input, host or build changed")
                recipe, = machine["inputs"]
                require(recipe["case"] == CASE and digest(recipe["sha256"]) and recipe["sha256"] == m["recipe"]
                        and machine["assets"]["Divider.ailuros"] == m["divider"]
                        and all(digest(value) for _, value in m["staged"])
                        and ["Divider.ailuros", m["divider"]] in m["staged"],
                        f"{label}: recipe or divider changed")
                entry, = row["workloads"]
                require(row["passed"] and row["temperature"] == temp
                        and entry["case"] == CASE and entry["workload"] == WORKLOAD
                        and entry["temperature"] == temp
                        and entry["instrumentation"] == ("on" if instrumented else "off"),
                        f"{label}: failed or wrong foreground")
                require(math.isclose(row["elapsed_ms"], entry["ms"]) and entry["ms"] > 0
                        and math.isclose(entry["ms"], (entry["t1_ns"] - entry["t0_ns"]) / 1e6)
                        and math.isclose(row["cpu_ms"], entry["cpu_ms"]) and entry["cpu_ms"] > 0
                        and math.isclose(row["throughput"]["value"], 1000 / entry["ms"]),
                        f"{label}: inconsistent time or throughput")
                if temp == "mixed":
                    check_room(entry["background"], label)
                else:
                    require(not entry.get("background"), f"{label}: unexpected background")
                check_frames(entry, label, instrumented)
        check_totals(attempt, machine["heap_audit"], f"{temp} attempt {n}", n == len(attempts)-1)
    return attempts[-1]["candidate"]["runs"], attempts[-1]["baseline"]["runs"]


def read_version(report, temp, qualify, cross_check=False):
    require(report["failed"] == 0 and not report["stopped"], f"{temp}: incomplete run")
    case, = report["cases"]
    require(case["case"] == CASE and case["passed"], f"{temp}: failed or wrong task")
    cost = report["cost"]
    machine = cost["installation"].copy()
    require(machine.pop("temperature") == temp, f"expected {temp}")
    require((machine.pop("background") != "none") == (temp == "mixed"), "wrong background")
    require(machine["build"] == "release" and machine["scratch_profile"], "need a scratch release")
    require(digest(cost["binaries"]["candidate_sha256"]), "invalid candidate executable identity")
    baseline = []
    if qualify or cross_check:
        require(report["host"] == "headless" and report["instrumentation"] == (
            "on" if qualify else "off"), "wrong presentation or instrumentation mode")
        require(cost["state"] == "measured" and not cost["open"] and machine["cache_state"] == "populated",
                f"{temp}: unqualified cost {cost['open']}")
        require(digest(cost["binaries"]["baseline_sha256"])
                and cost["binaries"]["candidate_sha256"] != cost["binaries"]["baseline_sha256"],
                "invalid or repeated baseline executable identity")
        rows, baseline = paired_rows(case, machine, temp, qualify)
    else:
        rows = [dict(case, workloads=report["workloads"])]
    samples = []
    for i, row in enumerate(rows):
        label = f"{temp} trial {i + 1}"
        require(row["passed"] and row["temperature"] == temp, f"{label}: failed")
        entry, = row["workloads"]
        require(entry["workload"] == WORKLOAD and entry["case"] == CASE
                and entry["temperature"] == temp, f"{label}: wrong interval")
        ms = entry["ms"]
        require(ms > 0 and math.isfinite(ms) and math.isclose(
            ms, (entry["t1_ns"] - entry["t0_ns"]) / 1e6, abs_tol=0.001),
            f"{label}: invalid duration")
        require(entry["instrumentation"] == report["instrumentation"],
                f"{label}: inconsistent counters")
        if temp == "mixed":
            require(entry["background"]["passed"] and entry["background"]["edges"] > 0,
                    f"{label}: no progressing room")
        inputs = row["measurement"].copy()
        staged = inputs["staged"]
        inputs["staged"] = [s for s in staged if s[0] != "background-room"]
        require(len(staged) - len(inputs["staged"]) == int(temp == "mixed"),
                f"{label}: missing or unexpected Blink input")
        require(inputs["optimized"], f"{label}: debug build")
        samples.append((ms, inputs, entry["presses"]))
    return machine, cost["binaries"], samples, [r["elapsed_ms"] for r in baseline]


def compare(warm, mixed, qualify, cross_check=False):
    require(not (qualify and cross_check), "choose one instrumentation mode")
    w_host, w_build, w, base_w = read_version(warm, "warm", qualify, cross_check)
    m_host, m_build, m, base_m = read_version(mixed, "mixed", qualify, cross_check)
    require(w_host == m_host and w_build == m_build, "host, build, workload or cache state changed")
    require(all(r[1:] == w[0][1:] for r in w + m), "foreground inputs or press counts changed")
    a, b = [r[0] for r in w], [r[0] for r in m]
    ratios = [y / x for x, y in zip(a, b, strict=True)]
    ratio = statistics.median(b) / statistics.median(a)
    reference = [y / x for x, y in zip(base_w, base_m, strict=True)]
    reference_ratio = statistics.median(base_m) / statistics.median(base_w) if reference else None
    state = "diagnostic"
    if qualify or cross_check:
        state = "compared" if qualify else "cross-checked"
        if max(ratios + reference + [ratio, reference_ratio]) > LIMIT:
            state = "review"
    return {
        "workload": WORKLOAD, "binaries": w_build, "host": warm["host"],
        "instrumentation": warm["instrumentation"], "warm_ms": a, "mixed_ms": b,
        "ratios": ratios, "worst_ratio": max(ratios), "ratio_of_medians": ratio,
        "ceiling": LIMIT, "over_ceiling": [i + 1 for i, r in enumerate(ratios) if r > LIMIT],
        "baseline_ratios": reference, "baseline_ratio_of_medians": reference_ratio,
        "state": state,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("warm", type=Path)
    parser.add_argument("mixed", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--qualify", action="store_true")
    mode.add_argument("--cross-check", action="store_true")
    args = parser.parse_args()
    try:
        out = compare(json.loads(args.warm.read_text()), json.loads(args.mixed.read_text()),
                      args.qualify, args.cross_check)
    except (ValueError, KeyError, TypeError, IndexError, OSError, ArithmeticError) as error:
        out = {"workload": WORKLOAD, "state": "open", "error": str(error)}
    print(json.dumps(out, indent=2))
    sys.exit(0 if out["state"] in ("diagnostic", "compared", "cross-checked") else 1)
