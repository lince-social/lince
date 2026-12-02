#!/usr/bin/env python3
"""Summarises measure.sh's three runs: per event, the median of the runs' medians, their spread
(lowest and highest run median), the median run's p10–p90, and the computations (which must not
differ between runs). Prints a Markdown table.

    summarize.py <out-dir>
"""
import pathlib
import re
import statistics
import sys

LINE = re.compile(r"^(?P<name>.+?)\s+median\s+(?P<med>[\d.]+) µs\s+p10–p90\s+(?P<lo>[\d.]+)–\s*(?P<hi>[\d.]+) µs\s+computations (?P<runs>\d+)\s*$")

out = pathlib.Path(sys.argv[1])
runs = sorted(out.glob("run[0-9].txt"))
events: dict[str, list[tuple[float, float, float, int]]] = {}
for r in runs:
    for line in r.read_text().splitlines():
        m = LINE.match(line)
        if m:
            events.setdefault(m["name"].strip(), []).append((float(m["med"]), float(m["lo"]), float(m["hi"]), int(m["runs"])))
print(f"| Event | Content time, median of {len(runs)} runs | spread of the runs' medians | p10–p90 (median run) | computations |")
print("| --- | --- | --- | --- | --- |")
for name, xs in events.items():
    meds = sorted(x[0] for x in xs)
    mid = sorted(xs)[len(xs) // 2]
    comps = sorted({x[3] for x in xs})
    print(f"| {name} | {statistics.median(meds):.1f} µs | {meds[0]:.1f}–{meds[-1]:.1f} µs | {mid[1]:.1f}–{mid[2]:.1f} µs | {'/'.join(map(str, comps))} |")
