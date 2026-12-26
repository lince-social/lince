"""Reconcile completed Park trials without launching the desktop or repeating measurements."""
import argparse
from collections import defaultdict
import json
from pathlib import Path
import sys
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))
import run
import verify
from verify import require


def read(path):
    return json.loads(path.read_bytes())


def trial(folder, plan, machine):
    expected = dict(plan, host="park", short=False, revision=machine["revision"],
                    cpu=machine["cpu"], total_kib=machine["total_kib"])
    require(read(folder / "plan.json") == expected, f"Wrong trial settings in {folder}")
    usage = read(folder / "usage.json")
    require(usage["exit"] == 0, f"Driver failed in {folder}")
    result = read(folder / "result.json")
    metrics = verify.measure(expected, result, usage)
    if plan["mode"] == "requirements":
        metrics.update(run.requirements.readback(expected, result, None, folder))
    require(metrics["reference"] and metrics["measured"] and metrics == read(folder / "metrics.json"),
            f"Unverified measurement in {folder}")
    return metrics


def worst(pairs):
    rows = [row for pair in pairs for row in pair]
    result = {"pairs": len(pairs)}
    for key in ("on_time_ratio", "cpu_p50_ns", "p95_ns", "scene_flip_p95_ns", "scene_visible_p95_ns"):
        select = min if key == "on_time_ratio" else max
        row = select(rows, key=lambda item: item[key])
        result[key] = dict(value=row[key], case=row["case"])
    value, name = max((b["cpu_p50_ns"] - a["cpu_p50_ns"], b["case"]) for a, b in pairs)
    result["added_cpu_ns"] = dict(value=value, case=name)
    return result


def reconcile(plans, segments):
    groups = defaultdict(list)
    issues = []
    attempted = set()
    seen = set()
    for folder, rows, failures in segments:
        attempted.update(row["case"] for row in rows + failures)
        issues.extend(dict(segment=str(folder), **failure) for failure in failures)
        aggregate = verify.aggregate(rows)
        issues.extend(dict(segment=str(folder), error=error) for error in aggregate["misses"])
        for i, row in enumerate(rows):
            name = row["case"]
            if name in seen:
                issues.append(dict(segment=str(folder), case=name, error="Repeated completed trial"))
            if "side" not in row:
                seen.add(name)
            elif row["side"] == "enabled":
                passive = name.removesuffix("enabled") + "passive"
                if not i or rows[i-1]["case"] != passive:
                    issues.append(dict(segment=str(folder), case=name, error="No adjacent passive trial"))
                    continue
                if name in seen:
                    continue
                seen.update((passive, name))
                groups[name.rsplit("-", 2)[0]].append((rows[i-1], row))
    unattempted = [name for name in plans if name not in attempted]
    return dict(planned=len(plans), covered=len(seen), pending=[name for name in plans if name not in seen],
                unattempted=unattempted,
                complete_pairs=sum(map(len, groups.values())), issues=issues,
                worst_by_study_and_scale={name: worst(pairs) for name, pairs in groups.items()})


def collect(folders, bundle, revision):
    args = SimpleNamespace(suite="all", short=False, study=None, scale=None, repetition=None)
    plans = {p["name"]: p for p in run.plans(args)}
    require(len(plans) == 375, "Unexpected Park schedule")
    segments = []
    baseline = None
    end = 0
    for folder in folders:
        machine = read(folder / "machine.json")
        require(machine["host"] == "park" and not machine["short"] and not machine["headless"]
                and machine["revision"] == revision and machine["digests"] == (bundle / "SHA256SUMS").read_text()
                and machine["build"] == (bundle / "build").read_text(), f"Wrong host or release in {folder}")
        require(baseline is None or machine == baseline, "Machine settings differ between segments")
        baseline = machine
        summary = read(folder / "summary.json")
        require(end <= summary["started_ns"] < summary["finished_ns"], "Segments overlap or are out of order")
        end = summary["finished_ns"]
        rows = []
        for record in summary["cases"]:
            name = record["case"]
            require(name in plans, f"Unknown case {name}")
            metrics = trial(folder / name, plans[name], machine)
            require(record == dict(metrics, elapsed_ns=record["elapsed_ns"]), f"Stale summary for {name}")
            rows.append(metrics)
        require(summary["misses"] == verify.aggregate(rows)["misses"], f"Stale misses in {folder}")
        segments.append((folder, rows, summary["failures"]))
    return reconcile(plans, segments)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--audit", type=Path, required=True)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("segments", nargs="+", type=Path)
    args = parser.parse_args()
    audit = read(args.audit)
    require(audit["native_coverage_complete"] and audit["software_complete"] and not audit["gaps"],
            "Incomplete Geist audit")
    run.verify_bundle(args.bundle, audit["revision"])
    report = collect(args.segments, args.bundle, audit["revision"])
    report.update(revision=audit["revision"], audit_run=audit["run"], segments=list(map(str, args.segments)))
    print(json.dumps(report, indent=2, allow_nan=False))
    if report["issues"] or report["pending"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
