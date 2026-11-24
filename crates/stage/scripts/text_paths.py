#!/usr/bin/env python3
"""Summarizes the `text` batch of measure.sh: the three text paths against each other.

usage: text_paths.py <measure dir>

For each pacing (back to back at 1000 Hz, paced at 60 Hz) and each forced path, the median over
the three runs of the busy output's GPU time per frame and fragment invocations per frame. The
text's own cost is the path's figure minus that of the run with no text; the cost per text
fragment is that time over those fragments. P0's decision rule (04d §7): if the atlas is at least
five times cheaper per fragment than the curves, the C6 policy stands as written.
"""
import glob
import json
import os
import statistics
import sys


def load(path):
    with open(path) as f:
        return json.load(f)


def figure(d, key):
    out = d["result"]["busy_output"]
    if key == "gpu_mean_ms":
        return out["gpu_ms"]["mean_ms"]
    if key == "gpu_p95_ms":
        return out["gpu_ms"]["p95_ms"]
    if key == "fragments":
        return out["fragments_per_frame_mean"]
    if key == "on_time":
        return out["share_on_time_of_due"]
    raise KeyError(key)


def main():
    root = sys.argv[1]
    table = {}
    for pacing in ("b2b", "60"):
        for mode in ("none", "exact", "ladder", "curve"):
            runs = sorted(glob.glob(os.path.join(root, f"text-{pacing}-{mode}-[0-9].json")))
            vals = {}
            for key in ("gpu_mean_ms", "gpu_p95_ms", "fragments", "on_time"):
                xs = [figure(load(p), key) for p in runs]
                if xs:
                    med = statistics.median(xs)
                    vals[key] = {"median": med, "min": min(xs), "max": max(xs), "spread": (max(xs) - min(xs)) / med if med else 0.0, "n": len(xs)}
            table[(pacing, mode)] = vals
    result = {"runs": {f"{p}/{m}": v for (p, m), v in table.items()}, "per_fragment": {}}
    for pacing in ("b2b", "60"):
        base = table.get((pacing, "none"), {})
        if "gpu_mean_ms" not in base:
            continue
        costs = {}
        for mode in ("exact", "ladder", "curve"):
            v = table.get((pacing, mode), {})
            if "gpu_mean_ms" not in v:
                continue
            dt_ms = v["gpu_mean_ms"]["median"] - base["gpu_mean_ms"]["median"]
            dfrag = v["fragments"]["median"] - base["fragments"]["median"]
            costs[mode] = {
                "text_gpu_ms": round(dt_ms, 4),
                "text_fragments": round(dfrag),
                "ns_per_fragment": round(dt_ms * 1e6 / dfrag, 4) if dfrag > 0 else None,
                "gfragments_per_s": round(dfrag / (dt_ms * 1e6), 3) if dt_ms > 0 else None,
            }
        if "exact" in costs and costs["exact"]["ns_per_fragment"]:
            e = costs["exact"]["ns_per_fragment"]
            for mode in ("ladder", "curve"):
                if mode in costs and costs[mode]["ns_per_fragment"]:
                    costs[mode]["per_fragment_vs_exact"] = round(costs[mode]["ns_per_fragment"] / e, 2)
                    costs[mode]["per_frame_vs_exact"] = round(costs[mode]["text_gpu_ms"] / costs["exact"]["text_gpu_ms"], 2) if costs["exact"]["text_gpu_ms"] > 0 else None
        result["per_fragment"][pacing] = costs
    h1 = sorted(glob.glob(os.path.join(root, "h1-auto-[0-9].json")))
    if h1:
        result["h1_auto"] = {
            "on_time": [figure(load(p), "on_time") for p in h1],
            "gpu_mean_ms": [figure(load(p), "gpu_mean_ms") for p in h1],
            "gpu_p95_ms": [figure(load(p), "gpu_p95_ms") for p in h1],
            "stage_p95_ms": [load(p)["result"]["busy_output"]["stage_compose_wall_ms"]["p95_ms"] for p in h1],
        }
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
