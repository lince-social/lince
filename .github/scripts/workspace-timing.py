import os
from pathlib import Path
import re
from statistics import median

counts = [10, 100, 1000, 10000]
metrics = ["frame", "feedback", "receipt"]


def read(variant):
    result = {(metric, count, p): [] for metric in metrics for count in counts for p in [95, 99]}
    for sequence in range(1, 6):
        log = Path(f"target/workspace-{variant}/round-{sequence}.log").read_text()
        found = set()
        for label, count, p95, p99 in re.findall(r"WORKSPACE (\w+) (\d+) (\d+) (\d+)", log):
            for p, value in [(95, p95), (99, p99)]:
                key = label, int(count), p
                if key in found or int(value) <= 0:
                    raise ValueError(f"Invalid measurement for {key}")
                found.add(key)
                result[key].append(int(value))
        if found != set(result):
            raise ValueError(f"Missing measurements {set(result) - found}")
    return {key: median(values) for key, values in result.items()}


main = read("main")
branch = read("branch")
rows = ["| Stage or Canvas | Items | Percentile | Main | Branch | Change |",
        "|---|---|---|---|---|---|"]
failures = []
for key, baseline in main.items():
    metric, count, p = key
    value = branch[key]
    change = value / baseline - 1
    unit = "frames" if metric == "feedback" else "ns"
    rows.append(f"| {metric} | {count} | p{p} | {baseline} {unit} | {value} {unit} | {change:+.2%} |")
    if metric == "feedback":
        if p == 95 and value > 1:
            failures.append(key)
    elif (metric == "frame" or p == 95) and value * 100 > baseline * 105:
        failures.append(key)

table = "\n".join(rows)
print(table)
if summary := os.getenv("GITHUB_STEP_SUMMARY"):
    with open(summary, "a") as output:
        print(table, file=output)
if failures:
    raise SystemExit(f"Workspace performance gates failed for {failures}")
