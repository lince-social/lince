"""Compare the *same* 25 foreground visits with and without Blink.

The CI console records one diagnostic pair. Only --qualify with a pair
of painted, paired-version reports can qualify a performance comparison.
Keep the two source reports, including every earlier attempt.
"""
import argparse
import json
import math
import statistics
import sys
from pathlib import Path

CASE = "ailuros_workspace_interaction"
WORKLOAD = "ailuros.workspace-interaction"
LIMIT = 1.25


def require(condition, message):
    if not condition:
        raise ValueError(message)


def read_version(report, temp, qualify):
    require(report["failed"] == 0 and not report["stopped"], f"{temp}: incomplete run")
    case, = report["cases"]
    require(case["case"] == CASE and case["passed"], f"{temp}: failed or wrong task")
    cost = report["cost"]
    machine = cost["installation"].copy()
    require(machine.pop("temperature") == temp, f"expected {temp}")
    require((machine.pop("background") != "none") == (temp == "mixed"), "wrong background")
    require(machine["build"] == "release" and machine["scratch_profile"], "need a scratch release")
    require(cost["binaries"]["candidate_sha256"], "missing executable identity")
    if qualify:
        require(report["host"] == "headless" and report["instrumentation"] == "on",
                "need instrumented presentations")
        require(cost["state"] == "measured" and machine["cache_state"] == "populated",
                f"{temp}: unqualified cost {cost['open']}")
        require(cost["binaries"]["baseline_sha256"], "missing baseline identity")
        paired = case["paired"]
        require(paired["trials"] == 5 and paired["comparison"]["state"] == "compared",
                f"{temp}: incomplete paired comparison")
        for attempt in paired["attempts"]:
            for name in ("candidate", "baseline"):
                series = attempt[name]
                require(len(series["runs"]) == 5 and not series["failures"],
                        f"{temp}: failed or missing trial in attempt {attempt['attempt']}")
        rows = paired["attempts"][-1]["candidate"]["runs"]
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
        if temp == "mixed" and entry["instrumentation"] == "on":
            require(entry["background"]["passed"] and entry["background"]["edges"] > 0,
                    f"{label}: no progressing room")
        if qualify:
            require(row["trial"] == i and row["position"] == i % 2,
                    f"{label}: missing or out of order")
            require(entry["frames"]["passed"] and entry["frames"]["complete"],
                    f"{label}: frame limits or trace failed")
        inputs = row["measurement"].copy()
        staged = inputs["staged"]
        inputs["staged"] = [s for s in staged if s[0] != "background-room"]
        require(len(staged) - len(inputs["staged"]) == int(temp == "mixed"),
                f"{label}: missing or unexpected Blink input")
        require(inputs["optimized"], f"{label}: debug build")
        samples.append((ms, inputs, entry["presses"]))
    return machine, cost["binaries"], samples


def compare(warm, mixed, qualify):
    w_host, w_build, w = read_version(warm, "warm", qualify)
    m_host, m_build, m = read_version(mixed, "mixed", qualify)
    require(w_host == m_host and w_build == m_build, "host, build, workload or cache state changed")
    require(all(r[1:] == w[0][1:] for r in w + m), "foreground inputs or press counts changed")
    a, b = [r[0] for r in w], [r[0] for r in m]
    ratios = [y / x for x, y in zip(a, b, strict=True)]
    ratio = statistics.median(b) / statistics.median(a)
    return {
        "workload": WORKLOAD, "binaries": w_build, "host": warm["host"],
        "instrumentation": warm["instrumentation"], "warm_ms": a, "mixed_ms": b,
        "ratios": ratios, "worst_ratio": max(ratios), "ratio_of_medians": ratio,
        "ceiling": LIMIT, "over_ceiling": [i + 1 for i, r in enumerate(ratios) if r > LIMIT],
        "state": ("compared" if max(ratios) <= LIMIT and ratio <= LIMIT else "review")
                 if qualify else "diagnostic",
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("warm", type=Path)
    parser.add_argument("mixed", type=Path)
    parser.add_argument("--qualify", action="store_true")
    args = parser.parse_args()
    try:
        out = compare(json.loads(args.warm.read_text()), json.loads(args.mixed.read_text()),
                      args.qualify)
    except (ValueError, KeyError, TypeError, IndexError, OSError) as error:
        out = {"workload": WORKLOAD, "state": "open", "error": str(error)}
    print(json.dumps(out, indent=2))
    sys.exit(0 if out["state"] in ("diagnostic", "compared") else 1)
