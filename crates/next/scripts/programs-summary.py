#!/usr/bin/env python3
"""Summarises a `programs.sh` output directory: for each run, the video's frames shown and dropped
over the measured seconds (from the page's getVideoPlaybackQuality() reports, after the first
report that shows playback), the program's CPU per second, the ambient GPU share during playback,
and for runs inside lince-next its frames on time, Stage CPU and GPU per frame, the Compositor's
statistics and lince-next's CPU while the program played. Median and spread over the runs of each
workload.

usage: programs-summary.py <output dir>
"""
import collections
import glob
import json
import os
import statistics
import sys

out = sys.argv[1]
reports = collections.defaultdict(list)
marks = collections.defaultdict(dict)
for line in open(os.path.join(out, "quality.jsonl")):
    try:
        r = json.loads(line)
    except ValueError:
        continue
    if "total" in r and r.get("run"):
        reports[r["run"]].append(r)
    elif "run" in r:
        marks[r["run"]].update(r)


def video(run):
    rs = [r for r in reports.get(run, []) if r.get("playing") and r.get("total", 0) > 0]
    if len(rs) < 3:
        return None
    a, b = rs[1], rs[-1]
    secs = (b["t_ms"] - a["t_ms"]) / 1000
    shown = b["total"] - a["total"]
    dropped = b["dropped"] - a["dropped"]
    return {"seconds": round(secs, 1), "frames_per_s": round(shown / secs, 2) if secs else None, "dropped": dropped, "dropped_share": round(dropped / shown, 4) if shown else None, "fullscreen": b.get("fullscreen"), "size": [b.get("width"), b.get("height")], "inner": b.get("inner")}


def gpu_busy(run):
    try:
        a = json.load(open(os.path.join(out, run + ".ambient-during.json")))
    except (OSError, ValueError):
        return None
    return {k: a.get(k) for k in ("gpu_busy", "gpu_busy_share", "gpu_clients", "load", "package_c") if k in a}


def lince(run):
    try:
        r = json.load(open(os.path.join(out, run + ".json")))
    except (OSError, ValueError):
        return None
    hold = next((p for p in r.get("phases", []) if p.get("phase") == "hold"), None)
    cpu = r.get("hold_cpu") or {}
    return {
        "hold": {k: hold.get(k) for k in ("frames", "presented", "late", "on_time_share", "longest_late_run", "stage_cpu_ms", "gpu_ms", "frame_interval_ms")} if hold else None,
        "programs": r.get("programs"),
        "cpu_ms_per_s": cpu.get("cpu_ms_per_s"),
        "wakeups_per_s": cpu.get("wakeups_per_s"),
        # The figure that shows a program painting: getVideoPlaybackQuality() counts frames decoded,
        # not frames shown, so a program that stalls on its frame callbacks reports nothing dropped.
        "commits_per_s": round((r.get("programs") or {}).get("commits", 0) / cpu["seconds"], 1) if cpu.get("seconds") else None,
        "void_phases": r.get("void_phases"),
    }


runs = sorted({os.path.basename(p)[:-5] for p in glob.glob(os.path.join(out, "*.json"))} | set(reports) | set(marks))
by_workload = collections.defaultdict(list)
for run in runs:
    if run.endswith(".launch") or ".ambient" in run or ".void" in run:
        continue
    m = marks.get(run, {})
    row = {"run": run, "video": video(run), "program_cpu_per_s": round(m["cpu_ticks"] / 100 / m["seconds"], 3) if m.get("cpu_ticks") is not None and m.get("seconds") else None, "gpu": gpu_busy(run), "lince": lince(run) if "lince" in run else None}
    if run.startswith("vkcube-native"):
        try:
            row["vkcube"] = json.load(open(os.path.join(out, run + ".json")))
        except (OSError, ValueError):
            pass
    by_workload[run.rsplit("-", 1)[0]].append(row)
    print(json.dumps(row))


def spread(vals):
    vals = [v for v in vals if v is not None]
    if not vals:
        return None
    return {"median": statistics.median(vals), "min": min(vals), "max": max(vals), "n": len(vals)}


print()
for w, rows in sorted(by_workload.items()):
    print(w, json.dumps({
        "frames_per_s": spread([r["video"]["frames_per_s"] for r in rows if r["video"]]),
        "dropped": spread([r["video"]["dropped"] for r in rows if r["video"]]),
        "program_cpu_per_s": spread([r["program_cpu_per_s"] for r in rows]),
        "lince_cpu_ms_per_s": spread([r["lince"]["cpu_ms_per_s"] for r in rows if r.get("lince")]),
        "commits_per_s": spread([r["lince"]["commits_per_s"] for r in rows if r.get("lince") and r["lince"].get("commits_per_s") is not None]),
        "lince_on_time": spread([r["lince"]["hold"]["on_time_share"] for r in rows if r.get("lince") and r["lince"]["hold"]]),
    }))
