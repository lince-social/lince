#!/usr/bin/env python3
"""System calls per program frame, by thread, by call and by ioctl request (render's DR-60), from
two `strace -f -Y` logs of the same `program` run, one short and one long, and their JSON: the
difference cancels start-up and teardown, so what remains is the steady cost of a frame.

usage: python3 crates/stage/scripts/syscalls.py <short.strace> <short.json> <long.strace> <long.json> [thread...]

`syscalls.sh` takes the four files. Threads default to the Stage's ("stage"); name others
("present0", "prep-late", …) to see theirs.
"""
import json
import re
import sys
from collections import Counter
from pathlib import Path

# "1234<stage> ioctl(11, DRM_IOCTL_…, …" — a call's start; "<... ioctl resumed>" lines are the same
# call's end and are not counted again.
START = re.compile(r"^(\d+)<([^>]*)>\s+([a-z_0-9]+)\((.*)")


def load_json(path):
    t = Path(path).read_text()
    i = t.find("{")
    return json.loads(t[i:]) if i >= 0 else {}


def frames(d):
    r = d.get("result", {})
    return sum(p.get("frames_shown", 0) for p in r.get("programs", []))


def count(path, threads):
    calls, ioctls = Counter(), Counter()
    with open(path, errors="replace") as f:
        for line in f:
            m = START.match(line)
            if not m or m.group(2) not in threads:
                continue
            name = m.group(3)
            calls[name] += 1
            if name == "ioctl":
                args = m.group(4).split(",")
                ioctls[args[1].strip() if len(args) > 1 else "?"] += 1
    return calls, ioctls


def main():
    if len(sys.argv) < 5:
        sys.exit(__doc__)
    short_s, short_j, long_s, long_j = sys.argv[1:5]
    threads = set(sys.argv[5:]) or {"stage"}
    fa, fb = frames(load_json(short_j)), frames(load_json(long_j))
    df = fb - fa
    if df <= 0:
        sys.exit(f"the long run has no more program frames than the short one ({fa} → {fb})")
    ca, ia = count(short_s, threads)
    cb, ib = count(long_s, threads)
    per = lambda a, b, k: (b[k] - a[k]) / df
    total = (sum(cb.values()) - sum(ca.values())) / df
    print(f"threads {sorted(threads)}: {total:.2f} system calls per program frame ({df} frames between the runs: {fa} → {fb})")
    for k in sorted(set(ca) | set(cb), key=lambda k: -(cb[k] - ca[k])):
        v = per(ca, cb, k)
        if abs(v) >= 0.005:
            print(f"  {k:<24} {v:7.2f}")
    if ib or ia:
        print("  ioctl by request:")
        for k in sorted(set(ia) | set(ib), key=lambda k: -(ib[k] - ia[k])):
            v = per(ia, ib, k)
            if abs(v) >= 0.005:
                print(f"    {k:<40} {v:7.2f}")


if __name__ == "__main__":
    main()
