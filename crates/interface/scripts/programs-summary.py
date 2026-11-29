#!/usr/bin/env python3
"""Summarises a `programs.sh` output directory: for each run, the video's frames shown and dropped
over the measured seconds (from the page's getVideoPlaybackQuality() reports, after the first
report that shows playback; mpv's own counts between its two dumps), the program's CPU per second,
the ambient GPU share during playback, and for runs inside lince-interface its frames on time, Stage CPU
and GPU per frame, the Compositor's statistics (commits a second in all and per surface) and
lince-interface's CPU and wakeups while the program played. Median and spread over the runs of each
workload, then the table of each program natively and inside lince-interface side by side.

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


def mpv(run):
    """mpv's frames dropped between its warm-up dump (3 s in) and its last (1 s before the end)."""
    def load(suffix):
        try:
            return json.loads(open(os.path.join(out, run + suffix)).read() or "null")
        except (OSError, ValueError):
            return None
    end, start = load(".mpvstats.json"), load(".mpvstats-start.json")
    if not end or "frame-drop-count" not in end:
        return None
    start = start if start and "frame-drop-count" in start else {}
    dropped = lambda d: (d.get("frame-drop-count") or 0) + (d.get("decoder-frame-drop-count") or 0)
    frames = (end.get("estimated-frame-number") or 0) - (start.get("estimated-frame-number") or 0)
    secs = (end.get("playback-time") or 0) - (start.get("playback-time") or 0)
    d = dropped(end) - dropped(start)
    return {"seconds": round(secs, 1), "frames_per_s": round(frames / secs, 2) if secs else None, "dropped": d, "dropped_share": round(d / frames, 4) if frames else None,
            "delayed": end.get("vo-delayed-frame-count"), "mistimed": end.get("mistimed-frame-count"), "estimated_display_fps": end.get("estimated-display-fps"), "when": end.get("when")}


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
        # Each surface's commits and frame callbacks a second: Firefox's toplevel and subsurfaces.
        "surfaces_per_s": [{"role": b.get("role"), "commits": round(b.get("commits", 0) / cpu["seconds"], 1), "frames": round(b.get("frames", 0) / cpu["seconds"], 1), "buffers": round(b.get("buffers", 0) / cpu["seconds"], 1)} for b in ((r.get("programs") or {}).get("surfaces") or {}).get("busiest", [])] if cpu.get("seconds") else None,
        "void_phases": r.get("void_phases"),
    }


runs = sorted({os.path.basename(p)[:-5] for p in glob.glob(os.path.join(out, "*.json"))} | set(reports) | set(marks))
by_workload = collections.defaultdict(list)
for run in runs:
    if run.endswith(".launch") or ".ambient" in run or ".void" in run or ".mpvstats" in run:
        continue
    m = marks.get(run, {})
    row = {"run": run, "video": mpv(run) if run.startswith("mpv-") else video(run), "program_cpu_per_s": round(m["cpu_ticks"] / 100 / m["seconds"], 3) if m.get("cpu_ticks") is not None and m.get("seconds") else None, "gpu": gpu_busy(run), "lince": lince(run) if "lince" in run else None,
           # Niri's own CPU and wakeups over the same seconds (natively the program's compositor;
           # inside, it composites lince-interface's window).
           "niri_ms_per_s": round(m["niri_ticks"] * 10 / m["seconds"], 1) if m.get("niri_ticks") is not None and m.get("seconds") else None,
           "niri_wakeups_per_s": round(m["niri_wakeups"] / m["seconds"], 1) if m.get("niri_wakeups") is not None and m.get("seconds") else None}
    if run.startswith("vkcube-native"):
        try:
            v = json.load(open(os.path.join(out, run + ".json")))
            row["vkcube"] = v
            row["video"] = {"frames_per_s": round(v["frames"] / v["seconds"], 2), "dropped": None} if v.get("seconds") else None
        except (OSError, ValueError, KeyError):
            pass
    by_workload[run.rsplit("-", 1)[0]].append(row)
    print(json.dumps(row))


def spread(vals):
    vals = [v for v in vals if v is not None]
    if not vals:
        return None
    return {"median": statistics.median(vals), "min": min(vals), "max": max(vals), "n": len(vals)}


print()
summary = {}
for w, rows in sorted(by_workload.items()):
    summary[w] = {
        "frames_per_s": spread([r["video"]["frames_per_s"] for r in rows if r["video"]]),
        "dropped": spread([r["video"]["dropped"] for r in rows if r["video"]]),
        "dropped_share": spread([r["video"].get("dropped_share") for r in rows if r["video"]]),
        "program_cpu_per_s": spread([r["program_cpu_per_s"] for r in rows]),
        "gpu_busy": spread([(r["gpu"] or {}).get("gpu_busy_share") for r in rows]),
        "lince_cpu_ms_per_s": spread([r["lince"]["cpu_ms_per_s"] for r in rows if r.get("lince")]),
        "lince_wakeups_per_s": spread([r["lince"]["wakeups_per_s"] for r in rows if r.get("lince")]),
        "commits_per_s": spread([r["lince"]["commits_per_s"] for r in rows if r.get("lince") and r["lince"].get("commits_per_s") is not None]),
        "lince_on_time": spread([r["lince"]["hold"]["on_time_share"] for r in rows if r.get("lince") and r["lince"]["hold"]]),
        "niri_ms_per_s": spread([r["niri_ms_per_s"] for r in rows]),
        "niri_wakeups_per_s": spread([r["niri_wakeups_per_s"] for r in rows]),
        # The compositors' cost inside: Niri's plus lince-interface's.
        "compositors_ms_per_s": spread([r["niri_ms_per_s"] + r["lince"]["cpu_ms_per_s"] for r in rows if r.get("lince") and r["niri_ms_per_s"] is not None and r["lince"].get("cpu_ms_per_s") is not None]),
        "compositors_wakeups_per_s": spread([r["niri_wakeups_per_s"] + r["lince"]["wakeups_per_s"] for r in rows if r.get("lince") and r["niri_wakeups_per_s"] is not None and r["lince"].get("wakeups_per_s") is not None]),
    }
    print(w, json.dumps(summary[w]))


def cell(s, fmt="{:.4g}"):
    if not s:
        return "—"
    m = fmt.format(s["median"])
    return m if s["n"] == 1 or s["min"] == s["max"] else f"{m} ({fmt.format(s['min'])}–{fmt.format(s['max'])})"


# Each program natively and inside lince-interface, side by side: the owner's figure.
print()
print("| | native: dropped (share) | in lince-interface: dropped (share) | commits/s | program cores native / lince | GPU busy native / lince | lince-interface ms/s, wakeups/s | lince frames on time | compositors ms/s, wakeups/s: Niri native / Niri + lince-interface inside |")
print("| --- | --- | --- | --- | --- | --- | --- | --- | --- |")
for prog in ("firefox", "firefox-fs", "vkcube", "mpv"):
    n, l = summary.get(prog.replace("-fs", "") + "-native" + ("-fs" if prog.endswith("-fs") else "")), summary.get(prog.replace("-fs", "") + "-lince" + ("-fs" if prog.endswith("-fs") else ""))
    if not n and not l:
        continue
    n, l = n or {}, l or {}
    drop = lambda s: f"{cell(s.get('dropped'), '{:.0f}')} ({cell(s.get('dropped_share'), '{:.2%}')})" if s.get("dropped") else (f"{cell(s.get('frames_per_s'))} fps" if s.get("frames_per_s") else "—")
    print(f"| {prog} | {drop(n)} | {drop(l)} | {cell(l.get('commits_per_s'), '{:.1f}')} | {cell(n.get('program_cpu_per_s'), '{:.2f}')} / {cell(l.get('program_cpu_per_s'), '{:.2f}')} | {cell(n.get('gpu_busy'), '{:.2f}')} / {cell(l.get('gpu_busy'), '{:.2f}')} | {cell(l.get('lince_cpu_ms_per_s'), '{:.1f}')}, {cell(l.get('lince_wakeups_per_s'), '{:.0f}')} | {cell(l.get('lince_on_time'), '{:.2%}')} | {cell(n.get('niri_ms_per_s'), '{:.1f}')}, {cell(n.get('niri_wakeups_per_s'), '{:.0f}')} / {cell(l.get('compositors_ms_per_s'), '{:.1f}')}, {cell(l.get('compositors_wakeups_per_s'), '{:.0f}')} |")

# lince-interface's threads during each run inside it: CPU ms and wakeups a second.
print()
for w, rows in sorted(by_workload.items()):
    for r in rows:
        if not r.get("lince"):
            continue
        try:
            by = (json.load(open(os.path.join(out, r["run"] + ".json"))).get("hold_cpu") or {}).get("by_thread") or {}
        except (OSError, ValueError):
            continue
        top = sorted(by.items(), key=lambda kv: -kv[1].get("cpu_ms_per_s", 0))
        print(r["run"], "threads:", ", ".join(f"{t} {v.get('cpu_ms_per_s', 0):.1f} ms/s {v.get('wakeups_per_s', 0):.0f}/s" for t, v in top if v.get("cpu_ms_per_s", 0) >= 0.05 or v.get("wakeups_per_s", 0) >= 1))
