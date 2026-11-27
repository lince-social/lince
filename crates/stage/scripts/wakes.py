#!/usr/bin/env python3
"""Wake-ups by cause per program frame and per parent event (render's DR-59), from the `program`
runs of `measure.sh programs-wakes` (or any `program` runs): median [range] over the repetitions
of each run name (`<name>-<rep>.json`).

usage: python3 crates/stage/scripts/wakes.py <out dir> [name prefix...]
"""
import json
import re
import statistics
import sys
from collections import defaultdict
from pathlib import Path


def load(path):
    t = path.read_text()
    i = t.find("{")
    return json.loads(t[i:]) if i >= 0 else None


def get(d, dotted, default=None):
    for k in dotted.split("."):
        if isinstance(d, list):
            try:
                d = d[int(k)]
            except (ValueError, IndexError):
                return default
        elif isinstance(d, dict) and k in d:
            d = d[k]
        else:
            return default
    return d


def figures(d):
    r = d.get("result", {})
    frames = sum(p.get("frames_shown", 0) for p in r.get("programs", [])) or 1
    secs = r.get("window_s", 0) or 1
    c = get(d, "totals.stage_counters", {}) or {}
    th = r.get("threads", {})
    others = {o.get("name"): o for o in r.get("other_threads_of_the_process", [])}
    host = get(d, "totals.host", {}) or {}
    if isinstance(host, list):  # before DR-59: the outputs' counts alone
        host = {"outputs": host}
    f = {
        "program frames/s": frames / secs,
        "Stage CPU ms/frame": r.get("stage_cpu_ms_per_program_frame", 0),
        "Stage wake-ups/frame": get(th, "stage.wakeups", 0) / frames,
        "turns woken/frame": c.get("turns_woken", 0) / frames,
        " by timer": c.get("woken_by_timer", 0) / frames,
        " by host": c.get("woken_by_host", 0) / frames,
        " by fence": c.get("woken_by_fence", 0) / frames,
        " by buffer ready": c.get("woken_by_buffer_ready", 0) / frames,
        " by programs": c.get("woken_by_programs", 0) / frames,
        " by rings": c.get("woken_by_rings", 0) / frames,
        # Round 12: the host's sources (nested: the parent connection, the latch timeout, the
        # present threads' wake), host turns with no host event, and which ring held mail.
        "  host: parent connection": (c.get("woken_by_host_source") or [0] * 4)[0] / frames,
        "  host: latch timeout": (c.get("woken_by_host_source") or [0] * 4)[1] / frames,
        "  host: present wake": (c.get("woken_by_host_source") or [0] * 4)[2] / frames,
        "  host turns with no event": c.get("host_turns_empty", 0) / frames,
        "  rings: control": (c.get("woken_rings_with") or [0] * 6)[0] / frames,
        "  rings: transactions": (c.get("woken_rings_with") or [0] * 6)[1] / frames,
        "  rings: dynamics": (c.get("woken_rings_with") or [0] * 6)[2] / frames,
        "  rings: rasters": (c.get("woken_rings_with") or [0] * 6)[3] / frames,
        "  rings: surface workers": (c.get("woken_rings_with") or [0] * 6)[4] / frames,
        "  rings: spatial workers": (c.get("woken_rings_with") or [0] * 6)[5] / frames,
        "present0 wake-ups/frame": get(th, "present0.wakeups", 0) / frames,
        "wl-tap wake-ups/frame": get(th, "wl-tap.wakeups", 0) / frames,
        "wl-seat wake-ups/frame": get(th, "wl-seat.wakeups", 0) / frames,
        "watchdog switches/frame": get(others, "watchdog.kernel_voluntary_switches", 0) / frames,
        "all host-side CPU ms/frame": sum(get(th, f"{t}.cpu_ms", 0) for t in ("stage", "present0", "wl-tap", "wl-seat")) / frames,
        "fast path replays": c.get("fast_replays", 0),
        "canvas on time / due": get(r, "busy_output.share_on_time_of_due", 0),
        "longest run of misses": get(r, "busy_output.longest_run_of_misses", get(r, "busy_output.longest_run_of_late_frames", 0)),
        "acquire p50 us": get(host, "outputs.0.acquire.p50_us", 0),
        "acquire p99 us": get(host, "outputs.0.acquire.p99_us", 0),
        "acquire max us": get(host, "outputs.0.acquire.max_us", 0),
        "parent reads/frame": get(host, "parent.reads", 0) / frames,
    }
    # Parent events: the host compositor's word on each frame (frame callback, feedback) and the
    # noise asked for; per parent event, the wake-ups of every thread that reads the connection.
    noise = (host.get("parent_noise_hz", 0) or 0) * secs
    tap = get(host, "outputs.0.latched", 0) + get(host, "outputs.0.shown", 0) + get(host, "outputs.0.discarded", 0)
    events = noise + tap
    readers = get(th, "wl-tap.wakeups", 0) + get(th, "wl-seat.wakeups", 0) + c.get("woken_by_host", 0)
    if events:
        f["parent events/s"] = events / secs
        f["reader wake-ups per parent event"] = readers / events
    return f


def main():
    out = Path(sys.argv[1])
    prefixes = sys.argv[2:]
    runs = defaultdict(list)
    for p in sorted(out.glob("*.json")):
        m = re.match(r"(.+)-(\d+)$", p.stem)
        if not m or (prefixes and not any(m.group(1).startswith(x) for x in prefixes)):
            continue
        try:
            d = load(p)
        except (json.JSONDecodeError, OSError):
            continue
        if d and d.get("result", {}).get("programs") is not None:
            runs[m.group(1)].append(figures(d))
    for name, reps in runs.items():
        print(f"== {name} ({len(reps)} runs)")
        for k in reps[0]:
            vals = [r[k] for r in reps if k in r]
            if not vals:
                continue
            med = statistics.median(vals)
            print(f"  {k:36s} {med:10.3f}  [{min(vals):.3f} – {max(vals):.3f}]")


if __name__ == "__main__":
    main()
