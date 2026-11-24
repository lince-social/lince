#!/usr/bin/env python3
"""Summarizes the repeated runs that measure.sh stored: median and spread of each figure.

usage: summarize.py <measure dir>

Every scenario was run three times (files <name>-1.json, <name>-2.json, <name>-3.json). For
each figure this prints the median, the smallest and largest value, and the spread
(max − min) / median. A spread above 15 % marks the figure as disturbed.
"""
import glob
import json
import os
import statistics
import sys


def dig(obj, path):
    for key in path.split("."):
        if obj is None:
            return None
        obj = obj[int(key)] if isinstance(obj, list) else obj.get(key)
    return obj


WINDOW = [
    ("frames on time / due", "result.busy_output.share_on_time_of_due"),
    ("frames composed", "result.busy_output.frames_composed"),
    ("frames due", "result.busy_output.frames_due"),
    ("frames late", "result.busy_output.late"),
    ("longest run of late frames", "result.busy_output.longest_run_of_late_frames"),
    ("Stage compose wall mean ms", "result.busy_output.stage_compose_wall_ms.mean_ms"),
    ("Stage compose wall p50 ms", "result.busy_output.stage_compose_wall_ms.p50_ms"),
    ("Stage compose wall p95 ms", "result.busy_output.stage_compose_wall_ms.p95_ms"),
    ("Stage thread CPU ms per frame, all work", "result.stage_thread_cpu_ms_per_frame_all_work"),
    ("Stage thread % of a core", "result.threads.stage.cpu_percent_of_a_core"),
    ("GPU mean ms", "result.busy_output.gpu_ms.mean_ms"),
    ("GPU p50 ms", "result.busy_output.gpu_ms.p50_ms"),
    ("GPU p95 ms", "result.busy_output.gpu_ms.p95_ms"),
    ("submit to complete p50 ms", "result.busy_output.submit_to_complete_ms.p50_ms"),
    ("submit to complete p95 ms", "result.busy_output.submit_to_complete_ms.p95_ms"),
    ("lead p50 ms", "result.busy_output.lead_latch_to_target_ms.p50_ms"),
    ("bytes written per frame", "result.busy_output.bytes_written_per_frame.mean"),
    ("commands per frame", "result.busy_output.per_frame_mean.commands"),
    ("idle output frames", "result.idle_output_frames.0"),
    ("Content transactions", "result.content_transactions_in_window"),
    ("Content wake-ups", "result.threads.content.wakeups"),
    ("Dynamics % of a core", "result.threads.dynamics.cpu_percent_of_a_core"),
    ("shown 0 periods after target", "result.busy_output.shown_after_target_in_periods.0"),
    ("shown 1 period after target", "result.busy_output.shown_after_target_in_periods.1"),
    ("shown 2+ periods after target", "result.busy_output.shown_after_target_in_periods.2_or_more"),
]
TYPING = [
    ("keys sent", "result.keys_sent"),
    ("keys answered", "result.keys_answered"),
    ("input to scan-out p50, periods", "result.input_to_scanout_periods.p50"),
    ("input to scan-out p95, periods", "result.input_to_scanout_periods.p95"),
    ("input to scan-out max, periods", "result.input_to_scanout_periods.max"),
    ("input to completed frame p50 ms", "result.input_to_completed_frame_ms.p50_ms"),
    ("input to completed frame p95 ms", "result.input_to_completed_frame_ms.p95_ms"),
    ("Content turn mean ms", "result.content_turn_ms.mean_ms"),
    ("answering frames partial", "result.answering_frames.partial"),
    ("answering frames", "result.answering_frames.count"),
    ("answering frame GPU p50 ms", "result.answering_frames.gpu_ms.p50_ms"),
    ("answering frame Stage wall p50 ms", "result.answering_frames.stage_compose_wall_ms.p50_ms"),
    ("answering frame commands", "result.answering_frames.commands_mean"),
    ("answering frame damage px", "result.answering_frames.damage_px_mean"),
    ("list rebuilds", "result.answering_frames.list_rebuilds"),
    ("idle output frames", "result.idle_output_frames.0"),
]
IDLE = [
    ("wake-ups, all threads", "criteria.idle_zero_wakeups.measured_wakeups"),
    ("frames, busy output", "result.frames_produced_per_output.0"),
    ("frames, idle output", "result.frames_produced_per_output.1"),
    ("GPU submissions", "result.gpu_submissions"),
    ("Stage kernel voluntary switches", "result.threads.stage.kernel_voluntary_switches"),
    ("Content kernel voluntary switches", "result.threads.content.kernel_voluntary_switches"),
    ("Dynamics kernel voluntary switches", "result.threads.dynamics.kernel_voluntary_switches"),
    ("raster worker kernel voluntary switches", "result.threads.raster.kernel_voluntary_switches"),
]


def figures_for(name):
    if "idle" in name:
        return IDLE
    if "typing" in name:
        return TYPING
    return WINDOW


def main():
    directory = sys.argv[1]
    groups = {}
    for path in sorted(glob.glob(os.path.join(directory, "*-[0-9].json"))):
        base = os.path.basename(path)[:-len("-1.json")]
        try:
            with open(path) as f:
                groups.setdefault(base, []).append(json.load(f))
        except (OSError, ValueError):
            print(f"unreadable: {path}")
    summary = {}
    for name, runs in groups.items():
        print(f"\n== {name}  ({len(runs)} runs, host {runs[0].get('host')}, outputs {[(o['width'], o['height']) for o in runs[0].get('outputs', [])]})")
        rows = {}
        for label, path in figures_for(name):
            values = [v for v in (dig(r, path) for r in runs) if isinstance(v, (int, float))]
            if not values:
                continue
            med = statistics.median(values)
            spread = (max(values) - min(values)) / abs(med) if med else (0.0 if max(values) == min(values) else float("inf"))
            flag = "  DISTURBED" if spread > 0.15 else ""
            rows[label] = {"median": med, "min": min(values), "max": max(values), "spread": None if spread == float("inf") else round(spread, 4), "values": values}
            spread_text = "inf" if spread == float("inf") else f"{spread * 100:.1f} %"
            print(f"  {label:<42} median {med:>10.4g}   min {min(values):>10.4g}   max {max(values):>10.4g}   spread {spread_text}{flag}")
        criteria = [r.get("criteria", {}) for r in runs]
        passes = {key: [c.get(key, {}).get("pass") for c in criteria] for key in criteria[0]}
        for key, results in passes.items():
            print(f"  criterion {key}: {results}")
        summary[name] = {"figures": rows, "criteria": passes}
    with open(os.path.join(directory, "summary.json"), "w") as f:
        json.dump(summary, f, indent=1)


if __name__ == "__main__":
    main()
