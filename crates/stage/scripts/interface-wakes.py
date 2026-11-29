#!/usr/bin/env python3
"""Wake-ups per program frame inside lince-interface (render's round 12), from `measure.sh programs-interface`
runs (`interface-<program>-<old|new>-<rep>.json`, lince-interface's own records): the Stage's turns by cause
(its counters over the whole run, start-up included), and the wake-ups and CPU of the busiest
threads while the program played (the record's `hold_cpu`). Median [range] over the repetitions.

usage: python3 crates/stage/scripts/interface-wakes.py <out dir>
"""
import json
import re
import statistics
import sys
from collections import defaultdict
from pathlib import Path


def figures(d):
    c = d.get("stage", {}) or {}
    progs = d.get("programs", {}) or {}
    buffers = sum(r.get("buffers", 0) for r in (progs.get("surfaces", {}) or {}).get("by_role", {}).values()) or 1
    hold = d.get("hold_cpu", {}) or {}
    th = hold.get("by_thread", {}) or {}
    secs = next((p.get("seconds", 0) for p in d.get("phases", []) if p.get("phase") == "hold"), 0) or 1
    frames_hold = next((p.get("frames", 0) for p in d.get("phases", []) if p.get("phase") == "hold"), 0)
    # Program frames a second while it played: the timeline's buffers after the first second.
    tl = [r.get("buffers", 0) for r in d.get("timeline", [])[1:]]
    fps = statistics.median(tl) if tl else 0
    per = lambda n: n / buffers
    hs = c.get("woken_by_host_source") or [0, 0, 0, 0]
    rw = c.get("woken_rings_with") or [0] * 6
    f = {
        "program frames/s (median second)": fps,
        "Stage frames/s (hold)": frames_hold / secs,
        "Stage wake-ups/s (hold)": th.get("stage", {}).get("wakeups_per_s", 0),
        "Stage wake-ups per program frame (hold)": th.get("stage", {}).get("wakeups_per_s", 0) / fps if fps else 0,
        "Stage CPU ms/s (hold)": th.get("stage", {}).get("cpu_ms_per_s", 0),
        "pump_events mon wake-ups/s": th.get("pump_events mon", {}).get("wakeups_per_s", 0),
        "present0 wake-ups/s": th.get("present0", {}).get("wakeups_per_s", 0),
        "process wake-ups/s (hold)": hold.get("wakeups_per_s", 0),
        "process CPU ms/s (hold)": hold.get("cpu_ms_per_s", 0),
        "turns woken per buffer (run)": per(c.get("turns_woken", 0)),
        " by timer": per(c.get("woken_by_timer", 0)),
        " by host": per(c.get("woken_by_host", 0)),
        "  parent connection": per(hs[0]),
        "  latch timeout": per(hs[1]),
        "  present wake": per(hs[2]),
        "  host turns with no event": per(c.get("host_turns_empty", 0)),
        " by fence": per(c.get("woken_by_fence", 0)),
        " by buffer ready": per(c.get("woken_by_buffer_ready", 0)),
        " by programs": per(c.get("woken_by_programs", 0)),
        " by rings": per(c.get("woken_by_rings", 0)),
        "  control": per(rw[0]),
        "  transactions": per(rw[1]),
        "  dynamics": per(rw[2]),
        "  rasters": per(rw[3]),
        "  surface workers": per(rw[4]),
        "fast path replays per buffer": per(c.get("fast_replays", 0)),
        "commits per buffer": per(progs.get("commits", 0)),
    }
    return f


def main():
    out = Path(sys.argv[1])
    groups = defaultdict(list)
    for p in sorted(out.glob("interface-*.json")):
        m = re.match(r"(interface-.+)-(\d+)\.json$", p.name)
        if not m:
            continue
        try:
            d = json.loads(p.read_text())
        except ValueError:
            continue
        groups[m.group(1)].append(figures(d))
    for name, runs in sorted(groups.items()):
        print(f"{name} ({len(runs)} runs)")
        for k in runs[0]:
            vals = [r[k] for r in runs]
            med = statistics.median(vals)
            print(f"  {k:44} {med:9.3f} [{min(vals):.3f}–{max(vals):.3f}]")


if __name__ == "__main__":
    main()
