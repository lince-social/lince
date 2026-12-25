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


def clock_intervals(prefix, marks):
    """Match the historical build's complete sequence of thread CPU deltas."""
    clock = re.compile(r"^(\d+\.\d+)\s+clock_gettime\(CLOCK_THREAD_CPUTIME_ID, "
                       r"\{tv_sec=(\d+), tv_nsec=(\d+)\}\)\s+=\s+0 ", re.MULTILINE)
    matches = []
    expected = [mark["cpu_ns"] for mark in marks.values()]
    width = 2 * len(expected)
    for log in prefix.parent.glob(f"{prefix.name}.*"):
        if not log.suffix[1:].isdigit():
            continue
        readings = [(int(Decimal(t) * 10**9), int(s) * 10**9 + int(ns))
                    for t, s, ns in clock.findall(log.read_text())]
        for offset in range(len(readings) - width + 1):
            pairs = list(zip(readings[offset:offset + width:2], readings[offset + 1:offset + width:2]))
            if [end[1] - start[1] for start, end in pairs] == expected:
                matches.append({key: dict(tid=int(log.suffix[1:]), start_ns=start[0],
                                          end_ns=end[0], runnable_ns=None)
                                for key, (start, end) in zip(marks, pairs, strict=True)})
    if len(matches) != 1:
        raise ValueError(f"expected one exact thread CPU sequence, found {len(matches)}")
    return matches[0]


def summarize(report, prefix, baseline=False):
    case, = report["cases"]
    if not case["passed"] or case.get("paired") or report["failed"]:
        raise ValueError("expected a successful unpaired diagnostic replay")
    observations = [s["detail"] for s in case["steps"] if s.get("detail", {}).get("observation")]
    warm = report["workloads"][0]["temperature"] == "warm"
    inputs, _ = checker["operations"]({"observations": observations}, warm,
                                      report["instrumentation"] == "on", "replay")
    marks = {}
    for group in observations:
        for sample in group["observation"]["samples"]:
            name = sample.get("revision") or f"assembly-{sample['occurrences']}"
            for action in checker["ACTIONS"][group["sample_for"]]:
                marks[f"{name}/{action}"] = sample[action]
    legacy = baseline and not any("waits" in mark for mark in marks.values())
    windows = clock_intervals(prefix, marks) if legacy else {k: v["waits"] for k, v in marks.items()}
    threads, edits = {}, {}
    for key, wait in windows.items():
        tid = int(wait["tid"])
        if tid not in threads:
            log = Path(f"{prefix}.{tid}")
            threads[tid] = list(calls(log.read_text().splitlines()))
        edits[key] = interval(dict(marks[key], waits=wait), threads[tid])
    if not any(edit["sync_calls"] for edit in edits.values()):
        raise ValueError("no traced sync calls matched the edit intervals")
    # Sync wall time can include scheduling delay. These fields are not additive.
    return {"diagnostic_only": True, "inputs": inputs,
            "interval_source": "thread_cpu_trace" if legacy else "program",
            "windows": windows, "edits": edits, "syncs_by_thread": threads}


def replay(report, prefix, build, temperature, instrumentation):
    revision, digest = checker["program"](build)
    baseline = build.name == "baseline.log"
    machine = report["cost"]["installation"]
    binaries = dict(candidate_sha256=digest, baseline_sha256=None)
    if (report["reproduce"][0]["build"]["revision"] != revision
            or report["cost"]["binaries"] != binaries
            or machine.get("binaries", binaries if baseline else None) != binaries):
        raise ValueError("replay executable does not match its build log")
    if (report["host"] != "null" or not machine["scratch_profile"]
            or machine["temperature"] != temperature
            or machine["cache_state"] != ("populated" if temperature == "warm" else "empty")
            or report["instrumentation"] != instrumentation
            or machine["heap_audit"] != (instrumentation == "on")
            or not all(work["temperature"] == temperature for work in report["workloads"])):
        raise ValueError("wrong replay profile, temperature or counters")
    return dict(summarize(report, prefix, baseline), revision=revision, sha256=digest,
                temperature=temperature, instrumentation=instrumentation)


if __name__ == "__main__":
    _, path, trace, log, state, mode = sys.argv
    result = replay(json.loads(Path(path).read_text()), Path(trace), Path(log), state, mode)
    print(json.dumps(result, indent=2))
