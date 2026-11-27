#!/usr/bin/env python3
"""Summarizes measure-memory.sh's runs (DW-26): per variant, the median [range] of the first 3D
frame's figures after a switch (latched and presented after the switch, compose CPU, submit, GPU,
late or not), the late frames and longest run in the 4 s after it, the heavy room's first frame
(the session's first) and late frames, and the 3D worker's figures.

    python3 crates/world/scripts/summarize-memory.py <out dir>
"""
import re
import statistics
import sys
from collections import defaultdict
from pathlib import Path

out = Path(sys.argv[1])
first_re = re.compile(r"first 3D frame latched ([\d.]+) ms after the switch and was presented ([\d.]+) ms after it \((on time|late)\); compose CPU ([\d.]+) ms \(build ([\d.]+), record ([\d.]+), submit ([\d.]+)\), GPU ([\d.]+) ms")
switch_re = re.compile(r"^switch: (\d+) frames in the 4 s after it, (\d+) late, longest run (\d+); compose CPU p50 ([\d.]+) / p99 ([\d.]+) / max ([\d.]+) ms; GPU p50 ([\d.]+) / p99 ([\d.]+) / max ([\d.]+) ms", re.M)
room_re = re.compile(r"heavy room: (\d+) frames .*?, (\d+) late, longest run (\d+); compose CPU p50 ([\d.]+) / p99 ([\d.]+) / max ([\d.]+) ms; GPU p50 ([\d.]+) / p99 ([\d.]+) / max ([\d.]+) ms")
frame_re = re.compile(r"^  (late|heavy) at ([\d.]+) s: compose CPU ([\d.]+) ms \(build ([\d.]+), record ([\d.]+), submit ([\d.]+)\), ([\d.]+) MB uploaded, GPU ([\d.]+) ms", re.M)
worker_re = re.compile(r"the 3D worker \(DW-26\): (\d+) jobs, ([\d.]+) MB, the longest ([\d.]+) ms; outputs held back (\d+) times, the longest wait ([\d.]+) ms; (\d+) made on the Stage thread")


def med(xs):
    xs = [float(x) for x in xs]
    if not xs:
        return "—"
    return f"{statistics.median(xs):.2f} [{min(xs):.2f}–{max(xs):.2f}]"


data = defaultdict(lambda: defaultdict(list))
for f in sorted(out.glob("*-*-*.txt")):
    test, variant, _ = f.stem.split("-", 2)
    text = f.read_text(errors="replace")
    d = data[(test, variant)]
    if test == "switch":
        m = first_re.search(text)
        if m:
            for k, v in zip(["latched", "presented", "state", "cpu", "build", "record", "submit", "gpu"], m.groups()):
                d[k].append(v)
        m = switch_re.search(text)
        if m:
            d["late4s"].append(m.group(2))
            d["run"].append(m.group(3))
            d["gpu_p99"].append(m.group(8))
    else:
        m = room_re.search(text)
        if m:
            d["late"].append(m.group(2))
            d["run"].append(m.group(3))
            d["cpu_max"].append(m.group(6))
        # The session's first frame: the first frame line under 0.2 s, if it was late or heavy.
        firsts = [g for g in frame_re.findall(text) if float(g[1]) < 0.2]
        if firsts:
            g = firsts[0]
            d["first"].append(g[0])
            d["first_cpu"].append(g[2])
            d["first_submit"].append(g[5])
            d["first_gpu"].append(g[7])
    m = worker_re.search(text)
    if m:
        d["jobs"].append(m.group(1))
        d["worker_longest"].append(m.group(3))
        d["held"].append(m.group(4))
        d["wait"].append(m.group(5))
        d["fallbacks"].append(m.group(6))

for (test, variant), d in sorted(data.items()):
    print(f"== {test} / {variant}: {len(d.get('jobs', []))} runs")
    if test == "switch":
        print(f"  first 3D frame: {d['state']} | latched {med(d['latched'])} ms, presented {med(d['presented'])} ms after the switch")
        print(f"  its compose CPU {med(d['cpu'])} ms (build {med(d['build'])}, record {med(d['record'])}, submit {med(d['submit'])}), GPU {med(d['gpu'])} ms")
        print(f"  late in the 4 s {med(d['late4s'])}, longest run {med(d['run'])}, GPU p99 {med(d['gpu_p99'])} ms")
    else:
        print(f"  late {med(d['late'])}, longest run {med(d['run'])}, compose CPU max {med(d['cpu_max'])} ms")
        print(f"  the session's first frame: {d['first']} | compose CPU {med(d['first_cpu'])} ms, submit {med(d['first_submit'])} ms, GPU {med(d['first_gpu'])} ms")
    print(f"  worker: jobs {med(d['jobs'])}, longest {med(d['worker_longest'])} ms, held back {med(d['held'])}, longest wait {med(d['wait'])} ms, Stage-thread fallbacks {med(d['fallbacks'])}")
