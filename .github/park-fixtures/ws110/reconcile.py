"""Reconcile generated plans, recorded rows, driver controls and current-process trace keys.
Usage: python3 -IB reconcile.py PLAN.json RESULT.json EXPORT_DIR [--host null] [--require-markers].
Exit zero establishes correspondence only. Never certifies hardware or the workflow limits.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path


def require(ok, why):
    if not ok:
        raise ValueError(str(why))


def load(path):
    return json.loads(path.read_bytes())


def sha(lines):
    return hashlib.sha256(("\n".join(lines)+"\n").encode()).hexdigest()


def saved_row(plan, row, need_markers):
    idx = plan["ordinal"]
    for key in ("scope", "phase", "observations", "failures"):
        require(row[key] == plan[key], f"row {idx} changed {key}")
    require(row["observed_limits"] == dict.fromkeys(("refresh_hz", "stage_cpu_p50_ms",
                                                     "input_p95_ms", "continuous_rest_sources")),
            f"row {idx} contains unplanned manual readings")
    require(math.isfinite(row["ms"]) and row["ms"] > 0, f"invalid interval {idx}")
    if need_markers or "t0_ns" in row or "t1_ns" in row:
        a, b = row["t0_ns"], row["t1_ns"]
        require(0 < a < b and math.isclose((b-a)/1e6, row["ms"], abs_tol=1e-6),
                f"bounds mismatch {idx}")


def marker(row):
    s = row["scope"]
    return dict(id=s["id"], scale=s["scale"], phase=row["phase"],
                input_digest=s["input_digest"], contract_digest=s["contract_digest"],
                t0_ns=row["t0_ns"], t1_ns=row["t1_ns"])


def inspect_outputs(drive, expected):
    trace = drive["output_traces"]
    require(trace and trace["outputs"], "missing output traces")
    outputs = []
    for out in trace["outputs"]:
        matched = [x for x in out["phases"] if x["phase"] == "workflow"]
        require([(p["start_ns"],p["end_ns"]) for p in matched] ==
                [(m["t0_ns"],m["t1_ns"]) for m in expected],
                f"wrong workflow bounds for output {out['index']}")
        incomplete = []
        for p,m in zip(matched,expected):
            if (not trace["uninterrupted"] or not p["frame_history_complete"] or not p["latched"]
                    or not p["distinct_targets"] or p["targets_without_presentation"]
                    or p["stage_cpu_p50_ns"] in (None, 0) or p["skipped_during_motion"] is None):
                incomplete.append([m["id"],m["scale"],m["phase"]])
        outputs.append(dict(index=out["index"], period_ns=out["period_ns"],
                            incomplete_traces=incomplete))
    return outputs


def reconcile(args):
    plan, drive = load(args.plan), load(args.result)
    require(drive.get("ws110_host") == args.host, "wrong or missing runner host")
    require(drive["case"] == plan["case"], "wrong case")
    require(drive["passed"] is True and drive["failed_steps"] == 0 and not drive["failures"],
            drive.get("failure") or "incomplete execution")
    require(drive["steps_run"] == drive["steps_total"] == len(drive["steps"]) == plan["script_steps"],
            "wrong script length")
    script = ["case "+plan["case"], 'data "shared-scene"', "output 1920x1080 scale 1",
              "timeout 30", "patience 10"]
    for step in drive["steps"]:
        require(step["line"] == len(script)+1 and not step.get("failed") and not step.get("skipped"),
                f'missing or failed step {step["line"]}')
        script.append(step["step"])
    require(sha(script) == plan["case_sha256"], "controls or assertions differ from plan")
    prefixes = plan["w10_prefixes"]
    if prefixes:
        verified = drive.get("verified_fragment") or drive.get("verified_fragments")
        if isinstance(verified, str):
            verified = verified.split(",")
        require(verified == prefixes, "W10 offline verification missing or inconsistent")
    measured = args.require_markers or args.host != "null" or "workflow_intervals" in drive
    rows = []
    for spec in plan["exports"]:
        filename = spec["filename"]
        report = load(args.exports / filename)
        require(isinstance(report,list) and len(report) == spec["rows"], f"wrong row count {filename}")
        require(report[:len(rows)] == rows, f"earlier rows changed in {filename}")
        rows = report
    require(len(rows) == len(plan["rows"]), "final row count")
    probes = []
    for idx,(row,planned) in enumerate(zip(rows,plan["rows"]),1):
        require(idx == planned["ordinal"], f"plan order differs at {idx}")
        saved_row(planned,row,measured)
        if idx > plan["startup_rows"]:
            if plan.get("rest_probe_seconds"):
                expected = [("settle_line", planned["segment_end_line"])]
                if idx == plan["startup_rows"]+1 and row["phase"]=="Cold":
                    expected.insert(0,("initial_settle_line",planned["start_action_line"]-1))
                for key,line in expected:
                    require(planned[key] == line and script[line-1] == "settle 5" and
                            (line < planned["start_action_line"] or line > planned["stop_action_line"]),
                            f"misplaced {key} for row {idx}")
                    step = drive["steps"][line-plan["first_step_line"]]
                    detail = step.get("detail",{})
                    require(isinstance(detail.get("rest"),bool),f"missing rest signal at {line}")
                    probes.append(dict(row=idx, line=line, rest=detail["rest"], why=detail.get("why")))
            payload = script[planned["workflow_start_line"]-1:planned["workflow_end_line"]]
            require(sha(payload) == planned["payload_sha256"], f"changed payload {idx}")
            require(sum(s.startswith("click ") for s in payload) == planned["workflow_clicks"],
                    f"changed click count {idx}")
    fresh = rows[plan["startup_rows"]:]
    outputs = []
    if measured:
        expected = [marker(r) for r in fresh]
        require(all(a["t1_ns"] <= b["t0_ns"] for a,b in zip(expected,expected[1:])),
                "overlapping measured windows")
        require(expected == drive.get("workflow_intervals"), "missing, stale or mismatched marker")
        outputs = inspect_outputs(drive,expected)
    print(json.dumps(dict(case=plan["case"], host=args.host, controls=len(drive["steps"]),
                          matched_exports=len(plan["exports"]), rows=len(rows), new_rows=len(fresh),
                          matched_markers=len(fresh) if measured else None, outputs=outputs,
                          rest_probes=probes if probes else None,
                          limits="Unassessed. Reconcile traced inputs, display deadlines, CPU, memory, "
                                 "real interference, idle sources and slowdowns separately.")))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("plan", type=Path)
    p.add_argument("result", type=Path)
    p.add_argument("exports", type=Path)
    p.add_argument("--host", choices=("null","headless","nested"), default="null")
    p.add_argument("--require-markers", action="store_true")
    reconcile(p.parse_args())
