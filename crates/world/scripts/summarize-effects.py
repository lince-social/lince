#!/usr/bin/env python3
"""F5's measurements (DW-28): per variant of measure-effects.sh / measure-h2.sh, the median [range]
over its runs of the frames (on time, late, the longest run of misses, GPU p50/p99) and the effects
(slices a second, GPU a slice and its largest against the largest worst case, slices past their
worst case, images a second per effect, slice decisions held back by the budget or the room).

    python3 crates/world/scripts/summarize-effects.py <out dir>
"""
import glob
import json
import os
import re
import statistics
import sys

out = sys.argv[1]
runs = {}
for path in sorted(glob.glob(os.path.join(out, "*-paced-*.json"))):
    m = re.match(r"(.+)-paced-(\d+)\.json$", os.path.basename(path))
    if not m:
        continue
    try:
        runs.setdefault(m.group(1), []).append(json.load(open(path)))
    except ValueError:
        print(f"{path}: no result")


def med(xs):
    xs = [x for x in xs if x is not None]
    if not xs:
        return "—"
    m = statistics.median(xs)
    fmt = (lambda v: f"{v:.2f}") if any(isinstance(x, float) for x in xs) else str
    return f"{fmt(m)} [{fmt(min(xs))}–{fmt(max(xs))}]"


def phase(results, key):
    fr = [r[key]["frames"] for r in results if key in r]
    fx = [r[key].get("effects") for r in results if key in r]
    secs = [r[key].get("measured_s", 0) for r in results if key in r]
    line = (
        f"  {key}: on time {med([f.get('share_on_time_of_due', 0) * 100 for f in fr])} %, late {med([f.get('late') for f in fr])}, "
        f"longest run of misses {med([f.get('longest_run_of_misses') for f in fr])}, GPU p50 {med([f.get('gpu_ms', {}).get('p50_ms') for f in fr])} "
        f"p99 {med([f.get('gpu_ms', {}).get('p99_ms') for f in fr])} ms"
    )
    print(line)
    fx = [e for e in fx if e]
    if fx:
        per_s = [e["slices"] / s for e, s in zip(fx, secs) if s]
        imgs = [statistics.mean(e["images_per_s"]) for e in fx if e.get("images_per_s")]
        print(
            f"    effects: {fx[0].get('count', '')} of {fx[0].get('ops_bound', '')} ops; slices/s {med(per_s)} (after a frame {med([e['after_frame'] for e in fx])}, alone {med([e['alone'] for e in fx])}); "
            f"GPU a slice {med([e['gpu_ms_per_slice'] for e in fx])} ms, largest {med([e['gpu_ms_max'] for e in fx])} ms against a worst case of at most {med([e['worst_ms_max'] for e in fx])} ms; "
            f"past their worst case {med([e.get('over_worst', 0) for e in fx])}; GPU {med([e['gpu_ms_per_s'] for e in fx])} ms/s; images/s each {med(imgs)}; "
            f"held back: budget {med([e['skipped_budget'] for e in fx])}, room {med([e['skipped_room'] for e in fx])}, slot {med([e['skipped_slot'] for e in fx])}; res {fx[0].get('res_pct')}"
        )


for name, results in runs.items():
    print(f"{name} ({len(results)} runs, {results[0].get('scenario')}):")
    for key in ("fly", "look", "still", "pan"):
        if key in results[0]:
            phase(results, key)
