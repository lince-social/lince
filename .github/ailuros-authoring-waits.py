"""Attribute sync calls to edits in a separate diagnostic replay, never a timed pair."""
import json
import re
import runpy
import sys
from decimal import Decimal
from pathlib import Path

checker = runpy.run_path(str(Path(__file__).with_name("ailuros-authoring-report.py")))


def calls(lines):
    for line in lines:
        if not re.search(r"\b(?:fdatasync|fsync)\b", line):
            continue
        match = re.fullmatch(
            r"(\d+\.\d+)\s+(f(?:data)?sync)\(\d+\)\s+=\s+(-?\d+).*? <(\d+\.\d+)>", line)
        if not match:
            raise ValueError(f"unreadable sync record {line!r}")
        when, method, result, duration = match.groups()
        yield {"start_ns": int(Decimal(when) * 10**9), "method": method,
               "result": int(result), "duration_ns": int(Decimal(duration) * 10**9)}


def interval(mark, events):
    wait = mark["waits"]
    start, end = wait["start_ns"], wait["end_ns"]
    # strace -ttt truncates the realtime timestamp to microseconds.
    if end < start or abs((end - start) - mark["elapsed_ns"]) > 10_000_000:
        raise ValueError("realtime disagrees with the monotonic edit interval")
    selected = [event for event in events if start // 1000 <= event["start_ns"] // 1000 <= end // 1000]
    return {"elapsed_ns": mark["elapsed_ns"], "cpu_ns": mark["cpu_ns"],
            "runnable_ns": wait["runnable_ns"], "sync_calls": len(selected),
            "sync_ns": sum(event["duration_ns"] for event in selected),
            "sync_failures": sum(event["result"] != 0 for event in selected)}


def summarize(report, prefix):
    case, = report["cases"]
    if not case["passed"] or case.get("paired") or report["failed"]:
        raise ValueError("expected a successful unpaired diagnostic replay")
    observations = [s["detail"] for s in case["steps"] if s.get("detail", {}).get("observation")]
    warm = report["workloads"][0]["temperature"] == "warm"
    checker["operations"]({"observations": observations}, warm,
                          report["instrumentation"] == "on", "replay")
    threads, edits = {}, {}
    for group in observations:
        for sample in group["observation"]["samples"]:
            name = sample.get("revision") or f"assembly-{sample['occurrences']}"
            for action in checker["ACTIONS"][group["sample_for"]]:
                mark = sample[action]
                tid = int(mark["waits"]["tid"])
                if tid not in threads:
                    log = Path(f"{prefix}.{tid}")
                    threads[tid] = list(calls(log.read_text().splitlines()))
                edits[f"{name}/{action}"] = interval(mark, threads[tid])
    if not any(edit["sync_calls"] for edit in edits.values()):
        raise ValueError("no traced sync calls matched the edit intervals")
    # Sync wall time can include scheduling delay. These fields are not additive.
    return {"diagnostic_only": True, "edits": edits, "syncs_by_thread": threads}


if __name__ == "__main__":
    result = summarize(json.loads(Path(sys.argv[1]).read_text()), Path(sys.argv[2]))
    print(json.dumps(result, indent=2))
