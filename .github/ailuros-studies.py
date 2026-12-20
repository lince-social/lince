"""Summarize solver observations, retaining each run and its integration grid."""

import json
import os
from pathlib import Path
from statistics import median
import sys

out = Path(sys.argv[1])
raw = []
for line in (out / "study.log").read_text().splitlines():
    if "AILUROS_STUDY {" in line:
        raw.append(json.loads(line.split("AILUROS_STUDY ", 1)[1]))

errors = []
studies = {}
for name in ("knob_sweep", "knob_step", "blink_circuit", "drive_rail"):
    samples = [s for s in raw if s["study"] == name]
    summary = {}
    studies[name] = {"samples": samples, "summary": summary}
    expected = [(i, enabled) for i in range(5) for enabled in (i % 2 == 0, i % 2 == 1)]
    if [(s["pair"], s["instrumented"]) for s in samples] != expected:
        errors.append(f"{name} has an incomplete or out-of-order set of pairs")
        continue
    for enabled, mode in ((True, "instrumented"), (False, "off")):
        rows = [s for s in samples if s["instrumented"] == enabled]
        summary[mode] = {}
        for key in ("wall_ns", "cpu_ns", "dc_per_wall_s", "cpu_s_per_sim_s", "sim_s_per_wall_s"):
            data = [r[key] for r in rows if r[key] is not None]
            if not data:
                continue
            if len(data) != 5 or min(data) <= 0:
                errors.append(f"{name} lacks {key} in one or more {mode} runs")
                continue
            worst = min if key in ("dc_per_wall_s", "sim_s_per_wall_s") else max
            summary[mode][key] = {"median": median(data), "worst": worst(data)}
        print(name, mode, json.dumps(summary[mode]))
report = {"revision": os.environ["GITHUB_SHA"], "workload": "ailuros.study",
          "studies": studies, "errors": errors}
(out / "study-report.json").write_text(json.dumps(report, indent=2) + "\n")
if errors:
    sys.exit("\n".join(errors))
