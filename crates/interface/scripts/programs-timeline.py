#!/usr/bin/env python3
"""The Firefox runs of a `programs.sh` output directory second by second: the page's frames decoded
and dropped each second (getVideoPlaybackQuality() once a second), and for a run inside lince-interface
its own record beside each second (the run record's `timeline`): frames, late ones and their
causes, the watchdog's overruns, the Stage thread's compose CPU, and the glue's commits, new
buffers, releases and frame callbacks, the buffers lince-interface held at the second's end, the longest
it held one, and a new buffer's commit to the presentation of the first frame latched after it.
Then each run's bursts (seconds with at least BURST drops, the page's first second left out).

usage: programs-timeline.py <output dir> [run name prefix ...]   (default: every firefox run)
"""
import collections
import json
import os
import sys

BURST = 5
out = sys.argv[1]
prefixes = sys.argv[2:] or ["firefox-"]
reports = collections.defaultdict(list)
for line in open(os.path.join(out, "quality.jsonl")):
    try:
        r = json.loads(line)
    except ValueError:
        continue
    if "total" in r and r.get("run"):
        reports[r["run"]].append(r)


def page_seconds(run, start_unix_s=None):
    """(second, decoded, dropped) between consecutive reports, by the server's receive time: from
    the run's first report, or from lince-interface's start when given."""
    rs = sorted(reports.get(run, []), key=lambda r: r["received"])
    if not rs:
        return []
    base = start_unix_s if start_unix_s is not None else rs[0]["received"]
    return [(int(b["received"] - base), b["total"] - a["total"], b["dropped"] - a["dropped"]) for a, b in zip(rs, rs[1:]) if b.get("playing")]


def fmt(v, w=6):
    if v is None:
        return "—".rjust(w)
    if isinstance(v, float):
        return f"{v:.2f}".rjust(w)
    return str(v).rjust(w)


runs = sorted(r for r in reports if any(r.startswith(p) for p in prefixes))
bursts = {}
for run in runs:
    rec = None
    path = os.path.join(out, run + ".json")
    if "lince" in run and os.path.exists(path):
        try:
            rec = json.load(open(path))
        except ValueError:
            rec = None
    start = rec["start_unix_ms"] / 1000 if rec and rec.get("start_unix_ms") else None
    page = page_seconds(run, start)
    tl = {row["s"]: row for row in (rec or {}).get("timeline", [])}
    print(f"\n{run}" + (" (seconds from lince-interface's start)" if start else " (seconds from the first report)"))
    head = "     s decod  drop"
    if tl:
        head += " | frames late why            cpu_ms overr commit bufs  rel dones held holdmax c2p50 c2pmax"
    print(head)
    for s, decoded, dropped in page:
        line = f"{s:6d}{decoded:6d}{dropped:6d}"
        row = tl.get(s)
        if row:
            why = ",".join(f"{k}:{v}" for k, v in row.get("why", {}).items()) or "-"
            line += f" | {row['frames']:6d}{row['late']:5d} {why:14s}{fmt(row.get('stage_cpu_ms'), 7)}{row.get('overruns', 0):6d}{fmt(row.get('commits'), 7)}{fmt(row.get('buffers'), 5)}{fmt(row.get('releases'), 5)}{fmt(row.get('dones'), 6)}{fmt(row.get('held_at_end'), 5)}{fmt(row.get('hold_max_ms'), 8)}{fmt(row.get('commit_to_presented_p50_ms'), 6)}{fmt(row.get('commit_to_presented_max_ms'), 7)}"
        if dropped >= BURST:
            line += "   <- burst"
        print(line)
    # The first interval is the page's start (programs-summary.py leaves it out too).
    bursts[run] = [(s, d) for s, _, d in page[1:] if d >= BURST]

print("\nbursts (seconds with at least %d drops):" % BURST)
for run in runs:
    b = bursts[run]
    print(f"  {run}: {len(b)} seconds, {sum(d for _, d in b)} drops" + (f" at {', '.join(f'{s}s:{d}' for s, d in b)}" if b else ""))

# Inside lince-interface: the video surface frame by frame (the record's `video_trace`), inside the
# page's bursts and outside them — the gap from each frame callback answered to the next new
# buffer, the share of buffers that missed the latch after the callback, and the timeline's
# dones and new buffers a second and the buffers held — to tell late releases (held at its most,
# dones near 60 a second) from callbacks out of phase (dones or buffers near 30 a second).
def q(v, p):
    v = sorted(x for x in v if x is not None)
    return round(v[min(len(v) - 1, int(p * (len(v) - 1) + 0.5))], 2) if v else None


print("\nvideo surface inside lince-interface, bursts against the rest:")
for run in runs:
    path = os.path.join(out, run + ".json")
    if "lince" not in run or not os.path.exists(path):
        continue
    rec = json.load(open(path))
    tr = rec.get("video_trace") or {}
    if not tr.get("rows") or not rec.get("start_unix_ms"):
        print(f"  {run}: no trace")
        continue
    start = rec["start_unix_ms"] / 1000
    burst_s = {s for s, _, d in page_seconds(run, start)[1:] if d >= BURST}
    played = {s for s, _, _ in page_seconds(run, start)[1:]}
    tl = {row["s"]: row for row in rec.get("timeline", [])}
    for label, keep in (("bursts", lambda s: s in burst_s), ("rest", lambda s: s in played and s not in burst_s)):
        rows = [r for r in tr["rows"] if keep(int(r[0] // 1000))]
        secs = [tl[s] for s in sorted(tl) if keep(s)]
        if not rows:
            print(f"  {run} {label}: none")
            continue
        missed = [r for r in rows if r[3] is not None and r[3] < 0]
        late_release = [r for r in rows if r[5] is not None and r[5] > 0]
        # Vblanks with no Stage frame (not counted late): the display's rate less the frames.
        hz = 60.06
        hold = next((p for p in rec.get("phases", []) if p.get("phase") == "hold"), None)
        if hold and hold.get("seconds"):
            hz = hold["vblanks"] / hold["seconds"]
        no_frame = [max(0.0, hz - s.get("frames", 0)) for s in secs]
        # Callbacks answered more than one vblank after the one before.
        answered = [r[1] for r in rows if r[1] is not None]
        skipped = sum(1 for a, b in zip(answered, answered[1:]) if b - a > 1)
        print(f"  {run} {label}: {len(secs)} s, {len(rows)} dones; done→buffer gap p50 {q([r[2] for r in rows], 0.5)} p95 {q([r[2] for r in rows], 0.95)} ms; "
              f"missed the next latch {len(missed) / len(rows):.0%}; predecessor released after the buffer came {len(late_release) / len(rows):.0%}; "
              f"dones/s {q([s.get('dones') for s in secs], 0.5)}, buffers/s {q([s.get('buffers') for s in secs], 0.5)}, held at most {max((s.get('held_at_end') or 0) for s in secs)}; "
              f"vblanks without a Stage frame {sum(no_frame) / max(1, len(secs)):.1f}/s; callbacks a vblank or more apart {skipped}")
