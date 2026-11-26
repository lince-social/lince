#!/usr/bin/env python3
"""Summarises a `measure-window.sh` output directory: for each variant, the median and the spread
(lowest–highest run) over its runs of the start-up steps, the time to rest, each phase's frames
(on time, late, longest late run, Stage CPU, GPU, frame interval), each phase's input latency by
class (device to flip), local echo, idle CPU and wakeups, the terminal's echo and flood, and which
runs were void. Runs kept as `.void<k>.json` are left out.

usage: summarize-window.py <output dir> [variant...]
"""
import collections
import glob
import json
import os
import re
import statistics
import sys

out = sys.argv[1]
only = set(sys.argv[2:])
runs = collections.defaultdict(list)
for path in sorted(glob.glob(os.path.join(out, "*.json"))):
    name = os.path.basename(path)[:-5]
    m = re.fullmatch(r"(.+)-(\d+)", name)
    if not m or ".void" in name or name.endswith(".launch"):
        continue
    if only and m.group(1) not in only:
        continue
    try:
        runs[m.group(1)].append(json.load(open(path)))
    except ValueError:
        pass


def num(v):
    return v if isinstance(v, (int, float)) and not isinstance(v, bool) else None


def spread(vals, digits=1):
    vals = [v for v in map(num, vals) if v is not None]
    if not vals:
        return "—"
    med = statistics.median(vals)
    if len(vals) == 1:
        return f"{med:.{digits}f}"
    return f"{med:.{digits}f} ({min(vals):.{digits}f}–{max(vals):.{digits}f})"


def get(d, *path):
    for p in path:
        if isinstance(d, dict):
            d = d.get(p)
        elif isinstance(d, list) and isinstance(p, int) and p < len(d):
            d = d[p]
        else:
            return None
    return d


for variant, rs in sorted(runs.items()):
    print(f"## {variant} ({len(rs)} runs)")
    for key in ("first_frame_ms", "first_presented_ms", "scene_shown_ms", "content_started_ms", "elements_live_ms", "cell_open_ms", "cards_shown_ms", "first_live_content_ms"):
        if any(get(r, "startup", key) is not None for r in rs):
            print(f"  startup {key}: {spread([get(r, 'startup', key) for r in rs], 0)}")
    if any(get(r, "rest", "after_shown_ms") is not None for r in rs):
        print(f"  rest after shown ms: {spread([get(r, 'rest', 'after_shown_ms') for r in rs], 0)}")
        for i in range(max(len(get(r, 'rest', 'after_release_ms') or []) for r in rs)):
            print(f"  rest after {get(rs[0], 'rest', 'after_release_ms', i, 'after')} ms: {spread([get(r, 'rest', 'after_release_ms', i, 'ms') for r in rs], 0)}")
    phases = []
    for r in rs:
        for p in r.get("phases", []):
            if p["phase"] not in phases:
                phases.append(p["phase"])
    for ph in phases:
        ps = [next((p for p in r.get("phases", []) if p["phase"] == ph), None) for r in rs]
        ps = [p for p in ps if p]
        print(f"  phase {ph}: frames {spread([p['frames'] for p in ps], 0)}, on time {spread([p['on_time_share'] for p in ps], 4)}, "
              f"over vblanks {spread([p['on_time_over_vblanks'] for p in ps], 3)}, late {spread([p['late'] for p in ps], 0)}, longest late run {spread([p['longest_late_run'] for p in ps], 0)}, "
              f"Stage CPU p50 {spread([get(p, 'stage_cpu_ms', 'p50') for p in ps], 2)} ms, GPU p50 {spread([get(p, 'gpu_ms', 'p50') for p in ps], 2)} p99 {spread([get(p, 'gpu_ms', 'p99') for p in ps], 2)} ms, "
              f"interval p99 {spread([get(p, 'frame_interval_ms', 'p99') for p in ps], 1)} ms, void {sum(1 for p in ps if p.get('void'))}")
        lat = [next((l for l in r.get("input_latency", []) if l["phase"] == ph), None) for r in rs]
        lat = [l for l in lat if l]
        classes = sorted({c for l in lat for c in (l.get("classes") or {})})
        for c in classes:
            cs = [get(l, "classes", c) for l in lat]
            print(f"    input {c}: n {spread([get(x, 'inputs') for x in cs], 0)}, device→flip p50 {spread([get(x, 'total_ms', 'p50') for x in cs], 1)} p95 {spread([get(x, 'total_ms', 'p95') for x in cs], 1)} ms, lost a period {spread([get(x, 'lost_period') for x in cs], 0)}")
    if any(get(r, "local_echo", "latency_ms") for r in rs):
        print(f"  local echo p50 {spread([get(r, 'local_echo', 'latency_ms', 'p50') for r in rs])} p95 {spread([get(r, 'local_echo', 'latency_ms', 'p95') for r in rs])} ms")
    if any(r.get("idle") for r in rs):
        print(f"  idle: CPU {spread([get(r, 'idle', 'cpu_ms_per_s') for r in rs], 2)} ms/s, wakeups {spread([get(r, 'idle', 'wakeups_per_s') for r in rs], 0)}/s")
        by = collections.defaultdict(list)
        for r in rs:
            for t, v in (get(r, "idle", "by_thread") or {}).items():
                by[t].append(v.get("wakeups_per_s"))
        top = sorted(by.items(), key=lambda kv: -statistics.median(kv[1]))[:8]
        print("    wakeups by thread: " + ", ".join(f"{t} {statistics.median(v):.0f}" for t, v in top))
    if any(r.get("terminal") for r in rs):
        echo = [x for r in rs for x in (get(r, "terminal", "echo_ms") or []) if x is not None]
        if echo:
            echo.sort()
            print(f"  terminal key→echo on screen: n {len(echo)}, p50 {statistics.median(echo):.1f} ms, p95 {echo[int(0.95 * (len(echo) - 1))]:.1f} ms, max {echo[-1]:.1f} ms; missing {sum(1 for r in rs for x in (get(r, 'terminal', 'echo_ms') or []) if x is None)}")
        print(f"  terminal flood (seq 1 100000): {spread([get(r, 'terminal', 'flood_ms') for r in rs], 0)} ms, CPU {spread([get(r, 'terminal', 'flood_cpu', 'cpu_ms_per_s') for r in rs], 0)} ms/s")
    if any(r.get("images") for r in rs):
        print(f"  images: landed {spread([get(r, 'images', 'landed') for r in rs], 0)} of {spread([get(r, 'images', 'pictures') for r in rs], 0)} "
              f"in {spread([get(r, 'images', 'landed_ms') for r in rs], 0)} ms, failed {spread([get(r, 'images', 'failed') for r in rs], 0)}")
    for key in ("hold_cpu", "pan_cpu"):
        if any(r.get(key) for r in rs):
            print(f"  {key}: CPU {spread([get(r, key, 'cpu_ms_per_s') for r in rs], 1)} ms/s, wakeups {spread([get(r, key, 'wakeups_per_s') for r in rs], 0)}/s")
    voids = [r.get("void_phases") for r in rs if r.get("void_phases")]
    if voids:
        print(f"  void phases: {voids}")
    print(f"  overruns {spread([get(r, 'overruns', 'count') for r in rs], 0)}, long {spread([get(r, 'overruns', 'long') for r in rs], 0)}")
