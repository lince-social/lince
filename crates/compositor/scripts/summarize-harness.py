#!/usr/bin/env python3
"""Summarizes programs-harness.py's results.json: per program and mode, the median and range over
runs of the program's pacing and the compositor's CPU per program frame (lince-interface's over its
own baseline without the program, in the same mode and run).

usage: summarize-harness.py <results.json>
       summarize-harness.py --classify <out-dir>     each refresh the probe missed, and why
"""
import json
import statistics
import sys


def med(v):
    v = [x for x in v if x is not None]
    if not v:
        return "-"
    return f"{statistics.median(v):.2f} [{min(v):.2f}–{max(v):.2f}]"


def main():
    rs = json.load(open(sys.argv[1]))
    base = {(r["mode"], r["run"]): r for r in rs if r.get("client") is None}
    rows = {}
    for r in rs:
        k = r.get("client")
        if k is None:
            continue
        m, run = r["mode"], r["run"]
        d = rows.setdefault((k, m), {})
        if k == "probe":
            p = r.get("probe") or {}
            fps = p.get("fps")
            d.setdefault("fps", []).append(fps)
            d.setdefault("interval p95 ms", []).append((p.get("interval_ms") or {}).get("p95"))
            d.setdefault("interval max ms", []).append((p.get("interval_ms") or {}).get("max"))
            d.setdefault("late intervals", []).append(p.get("late_intervals"))
            d.setdefault("latency p50 ms", []).append((p.get("latency_ms") or {}).get("p50"))
            d.setdefault("latency p95 ms", []).append((p.get("latency_ms") or {}).get("p95"))
        else:
            c = r.get("commits") or {}
            fps = c.get("fps")
            d.setdefault("fps", []).append(fps)
            d.setdefault("interval p95 ms", []).append(c.get("p95"))
            d.setdefault("interval max ms", []).append(c.get("max"))
            d.setdefault("late intervals", []).append(c.get("late"))
            d.setdefault("missed periods", []).append(c.get("missed_periods"))
            if k == "mpv":
                s = r.get("mpv") or {}
                d.setdefault("mpv drops", []).append(s.get("frame-drop-count"))
                d.setdefault("mpv mistimed", []).append(s.get("mistimed-frame-count"))
                d.setdefault("mpv vsync jitter", []).append(s.get("vsync-jitter"))
        comp = r.get("compositor") or {}
        if m == "niri":
            d.setdefault("compositor ms/frame", []).append(comp.get("ms_per_frame"))
        else:
            b = (base.get((m, run)) or {}).get("compositor") or {}
            if comp.get("cpu_ms_per_s") is not None and b.get("cpu_ms_per_s") is not None and fps:
                d.setdefault("compositor ms/frame", []).append((comp["cpu_ms_per_s"] - b["cpu_ms_per_s"]) / fps)
                d.setdefault("lince-interface ms/s", []).append(comp["cpu_ms_per_s"])
                d.setdefault("Stage thread ms/s", []).append(comp.get("stage_ms_per_s"))
    for (b_mode, run), b in sorted(base.items()):
        pass
    for mode in ("idle", "pan"):
        v = [((base.get((mode, run)) or {}).get("compositor") or {}).get("cpu_ms_per_s") for run in range(1, 10)]
        print(f"lince-interface alone, {mode}: CPU ms/s {med(v)}")
    for (k, m), d in sorted(rows.items()):
        print(f"{k} / {m}")
        for name, v in d.items():
            print(f"  {name:22s} {med(v)}")




def classify(csv_path, period_ms=16.667, latch_ms=3.0, callback_with_frame=True):
    """Each refresh the probe missed (an interval over 1.5 periods between presentations), by what
    the probe saw: its frame callback came late, its commit came after the latch (later than a
    refresh minus `latch_ms` after the previous presentation), or it committed in time and was
    still shown a refresh late (the compositor skipped the refresh or missed the latch). With
    render's DR-37 (`callback_with_frame`, from 26 November) a frame callback goes out with the
    frame that shows the commit, before that frame's vblank: it is late when it comes after the
    presentation of that frame. Before DR-37 it came after the presentation: late when over half a
    period after it. Returns counts and the per-frame list."""
    rows = []
    for line in open(csv_path).read().splitlines()[1:]:
        cb, c, p, seq, disc = (int(x) for x in line.split(","))
        rows.append((cb / 1e6, c / 1e6, p / 1e6, seq, disc))
    shown = [r for r in rows if r[2] > 0]
    out = {"callback late": 0, "commit after latch": 0, "in time, shown late": 0}
    detail = []
    for prev, cur in zip(shown, shown[1:]):
        gap = cur[2] - prev[2]
        if gap <= 1.5 * period_ms:
            continue
        cb_delay = cur[0] - prev[2]
        commit_after = cur[1] - prev[2]
        if cb_delay > (0.0 if callback_with_frame else period_ms / 2):
            why = "callback late"
        elif commit_after > period_ms - latch_ms:
            why = "commit after latch"
        else:
            why = "in time, shown late"
        out[why] += 1
        detail.append({"presented_ms": round(cur[2], 3), "gap_ms": round(gap, 3), "callback_after_prev_ms": round(cb_delay, 3),
                       "commit_after_prev_ms": round(commit_after, 3), "why": why})
    return out, detail


if __name__ == "__main__":
    if len(sys.argv) > 2 and sys.argv[1] == "--classify":
        import glob as _g
        # Runs before render's DR-37 (callbacks after the presentation): --callbacks-after.
        with_frame = "--callbacks-after" not in sys.argv[3:]
        for f in sorted(_g.glob(sys.argv[2] + "/probe-*.frames.csv")):
            # The compositor's real lead, from lince-interface's record of the run when there is one
            # (its phases' latch_to_flip_ms p50): a commit later than a period minus it missed
            # the latch. Under Niri, or without the record, 3 ms.
            lead = 3.0
            try:
                rec = json.load(open(f.replace(".frames.csv", ".interface.json")))
                leads = [(ph.get("latch_to_flip_ms") or {}).get("p50") for ph in rec.get("phases") or []]
                leads = [x for x in leads if x]
                if leads:
                    lead = statistics.median(leads)
            except (OSError, ValueError):
                pass
            counts, detail = classify(f, latch_ms=lead, callback_with_frame=with_frame and "-niri-" not in f)
            print(f"{f.rsplit('/', 1)[-1]} (lead {lead:.2f} ms)", counts)
            for d in detail:
                print("   ", d)
    else:
        main()
