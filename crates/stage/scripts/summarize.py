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
        if isinstance(obj, list):
            i = int(key)
            obj = obj[i] if i < len(obj) else None
        elif isinstance(obj, dict):
            obj = obj.get(key)
        else:
            return None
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
    ("lead p95 ms", "result.busy_output.lead_latch_to_target_ms.p95_ms"),
    # The GPU's clock per frame (DR-53): requested before submission, on-time and late frames.
    ("GPU MHz requested p50, on-time frames", "result.busy_output.gpu_clock.on_time.requested_mhz.p50"),
    ("GPU MHz requested p50, late frames", "result.busy_output.gpu_clock.late.requested_mhz.p50"),
    ("GPU MHz actual p50 awake, on-time frames", "result.busy_output.gpu_clock.on_time.actual_mhz_awake.p50"),
    ("GPU MHz actual p50 awake, late frames", "result.busy_output.gpu_clock.late.actual_mhz_awake.p50"),
    ("frames throttled, on time", "result.busy_output.gpu_clock.on_time.throttled"),
    ("frames throttled, late", "result.busy_output.gpu_clock.late.throttled"),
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


# The workload suite (batches suite-2d, suite-mix, hz): the same figures for every scenario.
FRAMES = [
    ("frames on time / due", "share_on_time_of_due"),
    ("frames late", "late"),
    ("longest run of late frames", "longest_run_of_late_frames"),
    ("frameless vblanks", "frameless_vblanks"),
    ("longest run of misses (late or frameless)", "longest_run_of_misses"),
    ("frames shown per second", "frames_shown_per_second"),
    ("frame interval p50 ms", "frame_interval_ms.p50_ms"),
    ("frame interval p99 ms", "frame_interval_ms.p99_ms"),
    ("largest gap between shown frames ms", "largest_gap_between_shown_frames_ms"),
    ("GPU p50 ms", "gpu_ms.p50_ms"),
    ("GPU p95 ms", "gpu_ms.p95_ms"),
    ("GPU p99 ms", "gpu_ms.p99_ms"),
    ("GPU max ms", "gpu_ms.max_ms"),
    ("submit to complete p99 ms", "submit_to_complete_ms.p99_ms"),
    ("Stage compose wall p50 ms", "stage_compose_wall_ms.p50_ms"),
    ("Stage compose wall p99 ms", "stage_compose_wall_ms.p99_ms"),
    ("lead p50 ms", "lead_latch_to_target_ms.p50_ms"),
    ("lead p95 ms", "lead_latch_to_target_ms.p95_ms"),
    ("GPU MHz requested p50, on-time frames", "gpu_clock.on_time.requested_mhz.p50"),
    ("GPU MHz requested p50, late frames", "gpu_clock.late.requested_mhz.p50"),
    ("GPU MHz actual p50 awake, late frames", "gpu_clock.late.actual_mhz_awake.p50"),
    ("frames throttled, late", "gpu_clock.late.throttled"),
]
RESOURCES = [
    ("resident MiB at end", "resources.memory.resident_mib.end"),
    ("resident MiB, peak of the process", "resources.memory.resident_mib.peak_of_the_process"),
    ("GPU memory of the Stage's device MiB", "resources.memory.gpu_stage_device_mib.total_end"),
    ("pictures MiB", "resources.memory.pictures_mib_end"),
    ("Stage device render-engine share", "resources.gpu_busy.stage_device_render_engine_share"),
    ("whole-GPU busy share (RC6)", "resources.gpu_busy.whole_gpu_busy_share_from_rc6"),
]
LATENCY = [(f"{cls} {part} {q}", f"result.input_latency.{cls}.{part}_ms.{q}_ms") for cls in ("motion", "wheel", "key") for part, q in (("total", "p50"), ("total", "p95"), ("wait_for_latch", "p50"), ("compose", "p50"), ("submit_to_flip", "p50"))]


def suite_figures(name):
    if "idle" in name:
        return IDLE + [(label, "result." + path) for label, path in RESOURCES]
    if "-h2" in name:
        return [(label, "frames." + path) for label, path in FRAMES] + [(label, path) for label, path in RESOURCES] + [("Stage thread % of a core", "threads.stage")]
    figs = [(label, "result.busy_output." + path) for label, path in FRAMES] + [(label, "result." + path) for label, path in RESOURCES]
    figs += [("Stage thread % of a core", "result.threads.stage.cpu_percent_of_a_core"), ("Content % of a core", "result.threads.content.cpu_percent_of_a_core"), ("Dynamics % of a core", "result.threads.dynamics.cpu_percent_of_a_core")]
    if "typing" in name:
        figs = [(label, path) for label, path in TYPING] + figs
    return figs + LATENCY


PROGRAM = [
    ("program frames shown per second", "result.programs.0.frames_shown_per_second"),
    ("program shown interval p50 ms", "result.programs.0.shown_interval_ms.p50_ms"),
    ("program shown interval p99 ms", "result.programs.0.shown_interval_ms.p99_ms"),
    ("program intervals over 1.5 periods", "result.programs.0.intervals_over_one_and_a_half_periods"),
    ("program commit to shown p50 ms", "result.programs.0.commit_to_shown_ms.p50_ms"),
    ("program commit to shown p95 ms", "result.programs.0.commit_to_shown_ms.p95_ms"),
    ("program commits discarded", "result.programs.0.commits_discarded"),
    ("Stage CPU ms per program frame", "result.stage_cpu_ms_per_program_frame"),
    ("Stage compose CPU p50 ms", "result.busy_output.stage_compose_cpu_ms.p50_ms"),
    ("compose: build ms", "result.busy_output.stage_compose_parts_mean_ms.build"),
    ("compose: stage and record ms", "result.busy_output.stage_compose_parts_mean_ms.stage_and_record"),
    ("compose: submit ms", "result.busy_output.stage_compose_parts_mean_ms.submit"),
    ("Stage turns woken", "totals.stage_counters.turns_woken"),
    ("woken by timer", "totals.stage_counters.woken_by_timer"),
    ("woken by host", "totals.stage_counters.woken_by_host"),
    ("woken by fence", "totals.stage_counters.woken_by_fence"),
    ("woken by buffer ready", "totals.stage_counters.woken_by_buffer_ready"),
    ("woken by rings", "totals.stage_counters.woken_by_rings"),
    ("fast path: frames replayed", "totals.stage_counters.fast_replays"),
    ("fast path: frames recorded for it", "totals.stage_counters.fast_records"),
    ("Stage wake-ups", "result.threads.stage.wakeups"),
    ("Stage thread % of a core", "result.threads.stage.cpu_percent_of_a_core"),
    ("canvas frames on time / due", "result.busy_output.share_on_time_of_due"),
    ("canvas GPU p50 ms", "result.busy_output.gpu_ms.p50_ms"),
    ("canvas GPU p95 ms", "result.busy_output.gpu_ms.p95_ms"),
    ("whole-GPU busy share (RC6)", "result.resources.gpu_busy.whole_gpu_busy_share_from_rc6"),
    ("Stage device render-engine share", "result.resources.gpu_busy.stage_device_render_engine_share"),
]


PROGRAM_TIMING = [
    ("program commit after vblank p50 ms, shown next refresh", "result.programs.0.commit_after_vblank_ms_shown_next_refresh.p50_ms"),
    ("program commit after vblank p50 ms, shown later", "result.programs.0.commit_after_vblank_ms_shown_later.p50_ms"),
    ("program callback after vblank p50 ms", "result.programs.0.callback_after_vblank_ms.p50_ms"),
    ("program callback after vblank p99 ms", "result.programs.0.callback_after_vblank_ms.p99_ms"),
]


def figures_for(name):
    if name.startswith(("pg-", "st-", "pf-")) or name == "pp":
        return PROGRAM + PROGRAM_TIMING
    if name.startswith("s-") or name.startswith("hz-"):
        return suite_figures(name)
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
        outputs = [(o.get('width'), o.get('height')) for o in runs[0].get('outputs', [])] or runs[0].get('output')
        print(f"\n== {name}  ({len(runs)} runs, host {runs[0].get('host')}, outputs {outputs})")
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
        # Clocks sampled four times a second while each run lasted (measure.sh): GPU and mean CPU
        # MHz, package temperature.
        clocks = []
        for rep in range(1, len(runs) + 1):
            try:
                with open(os.path.join(directory, f"{name}-{rep}.clocks")) as f:
                    rows = [line.split() for line in f if len(line.split()) == 3]
                g = sorted(int(r[0]) for r in rows if r[0].isdigit())
                c = sorted(int(r[1]) for r in rows if r[1].isdigit())
                t = sorted(int(r[2]) for r in rows if r[2].isdigit())
                # A sample of 0 MHz is the GPU in its idle state (RC6): the clock is the median of the
                # others, with the share of samples that found it awake.
                active = [x for x in g if x > 0]
                if g:
                    clocks.append({"gpu_mhz_median_awake": active[len(active) // 2] if active else 0, "gpu_awake_share": round(len(active) / len(g), 2), "cpu_mhz_median": c[len(c) // 2] if c else None, "package_c_median": t[len(t) // 2] / 1000 if t else None, "package_c_max": t[-1] / 1000 if t else None})
            except OSError:
                pass
        if clocks:
            print("  clocks per run: " + "; ".join(f"GPU {k['gpu_mhz_median_awake']} MHz awake {k['gpu_awake_share']:.0%}, CPU {k['cpu_mhz_median']} MHz, package {k['package_c_median']}–{k['package_c_max']} °C" for k in clocks))
        criteria = [r.get("criteria", {}) or {} for r in runs]
        passes = {key: [c.get(key, {}).get("pass") for c in criteria] for key in criteria[0]}
        for key, results in passes.items():
            print(f"  criterion {key}: {results}")
        summary[name] = {"figures": rows, "criteria": passes, "clocks": clocks}
    with open(os.path.join(directory, "summary.json"), "w") as f:
        json.dump(summary, f, indent=1)


if __name__ == "__main__":
    main()
