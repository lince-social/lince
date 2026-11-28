#!/usr/bin/env python3
"""Lists every late frame of the runs h1-before-after.sh stored with their records.

usage: h1-late.py <out dir>

For each run (before-60-N, after-60-N): the summary's count of late frames and their reasons,
then one line per late frame of the busy output from the records: its place among the frames
composed, the time since the first frame, the reason, how long after its target the GPU was done
and the frame was shown, the GPU's time, the compose time and the GPU's clock.
"""
import glob
import json
import os
import statistics
import sys

d = sys.argv[1]
ms = lambda ns: ns / 1e6
rows = {"before": [], "after": []}
for which in ("before", "after"):
    for path in sorted(glob.glob(os.path.join(d, f"{which}-60-*.json"))):
        if path.endswith(".records.json"):
            continue
        name = os.path.basename(path)[:-5]
        try:
            b = json.load(open(path))["result"]["busy_output"]
        except Exception as e:  # a run that did not finish
            print(f"{name}: unreadable ({e})")
            continue
        rows[which].append((b["late"], b["stage_compose_wall_ms"]["mean_ms"], b["share_on_time_of_due"]))
        print(f"{name}: late {b['late']} of {b['frames_due']} due, by reason {b['late_by_reason']}, longest run {b['longest_run_of_late_frames']}, compose mean {b['stage_compose_wall_ms']['mean_ms']:.4f} ms, on time {b['share_on_time_of_due']:.4f}")
        rec = os.path.join(d, name + ".records.json")
        if not os.path.exists(rec):
            continue
        frames = json.load(open(rec))["frames"]
        frames = frames[0] if frames and isinstance(frames[0], list) else frames
        if not frames:
            continue
        t0 = frames[0]["target_vblank"]
        for i, f in enumerate(frames):
            if not f.get("late"):
                continue
            target = f["target_vblank"]
            print(
                f"    frame {i:4} of {len(frames)} at {(target - t0) / 1e9:6.2f} s: {f.get('why')}; "
                f"GPU done {ms(f['t_gpu_done'] - target):+.2f} ms from its target, shown {ms(f['t_presented'] - target):+.2f} ms; "
                f"GPU {ms(f['gpu_total_ns']):.2f} ms, compose {ms(f['cpu_ns']):.3f} ms, latch to target {ms(target - f['t_latch']):.2f} ms; "
                f"GPU clock asked {f.get('gpu_req_mhz')} MHz, actual {f.get('gpu_act_mhz')} MHz, throttled {f.get('gpu_throttled')}"
            )
for which in ("before", "after"):
    if rows[which]:
        late = [r[0] for r in rows[which]]
        comp = [r[1] for r in rows[which]]
        print(f"{which}: late frames per run {late} (median {statistics.median(late)}), compose mean ms {[round(c, 4) for c in comp]} (median {statistics.median(comp):.4f})")
