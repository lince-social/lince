# summary.py report.json [...]: one line per speed case.
# summary.py --steps report.json [...]: one line per sleep of a second or more, any case (the
# cases of speed/gate/, which have no "place" step).
import json, sys
def top(d, n=3):
    bt = (d or {}).get("process", {}).get("by_thread", {})
    items = sorted(bt.items(), key=lambda kv: -kv[1]["cpu_ms_per_s"])[:n]
    return " ".join(f"{k}:{v['cpu_ms_per_s']:.0f}ms/{v['wakeups_per_s']:.0f}w" for k, v in items)
if sys.argv[1:2] == ["--steps"]:
    print(f"{'report':28} {'case':16} {'line':>4} {'step':10} {'frames':>6} {'f/s':>6} {'cpu ms/s':>8} {'wk/s':>6} {'rss MiB':>7}  top threads")
    for path in sys.argv[2:]:
        for c in json.load(open(path)).get("cases", []):
            for s in c.get("steps", []):
                p = s.get("detail", {}).get("process")
                if not s.get("step", "").startswith("sleep ") or p is None:
                    continue
                secs = max(p.get("seconds", 0), 1e-9)
                print(f"{path.rsplit('/', 1)[-1]:28} {c['case'][6:]:16} {s['line']:>4} {s['step']:10} {s['frames']:>6} {s['frames'] / secs:>6.1f} {p['cpu_ms_per_s']:>8.1f} {p['wakeups_per_s']:>6.0f} {s['detail'].get('rss_kib', 0) / 1024:>7.0f}  {top(s['detail'], 5)}")
            if c.get("failures"):
                print(f"{path.rsplit('/', 1)[-1]:28} {c['case'][6:]:16} failures: {c['failures']}")
    sys.exit(0)
rows = []
for path in sys.argv[1:]:
    r = json.load(open(path))
    for c in r.get("cases", []):
        st = c.get("steps", [])
        sleeps = [s for s in st if s.get("step") == "sleep 5"]
        pi = next((i for i, s in enumerate(st) if s.get("step", "").startswith("place ")), None)
        if pi is None or len(sleeps) < 3:
            rows.append((c["case"], "INCOMPLETE", c.get("failures"))); continue
        place, wait, settle = st[pi], st[pi + 1], st[pi + 2]
        pan = [s for s in st if s.get("step", "").startswith("camera ") and s["step"] != "camera 0 0" or s.get("step") == "sleep 0.016"]
        pf = sum(s.get("frames", 0) for s in pan); pc = sum(s.get("cpu_ms", 0) for s in pan); pw = sum(s.get("ms", 0) for s in pan)
        of = place["frames"] + wait["frames"] + settle["frames"]; oc = place.get("cpu_ms",0) + wait.get("cpu_ms",0) + settle.get("cpu_ms",0)
        def rest(s):
            p = s.get("detail", {}).get("process", {})
            return s["frames"], p.get("cpu_ms_per_s", 0), p.get("wakeups_per_s", 0), s.get("detail", {}).get("rss_kib", 0)
        b, a, z = rest(sleeps[0]), rest(sleeps[1]), rest(sleeps[2])
        rows.append(dict(case=c["case"][6:], base=b, rest=a, after=z, open_ms=place["ms"] + wait["ms"] + settle["ms"], open_frames=of, open_cpu=oc,
                         settled=settle.get("detail", {}).get("rest"), pan_frames=pf, pan_cpu=pc, pan_wall=pw,
                         rest_top=top(sleeps[1].get("detail")), after_top=top(sleeps[2].get("detail")), failures=len(c.get("failures") or [])))
print(f"{'case':24} {'rest f':>6} {'cpu ms/s':>8} {'wk/s':>6} {'d-cpu':>6} {'afterpan f':>10} {'open ms':>8} {'open f':>6} {'cpu/f':>6} {'pan f':>5} {'cpu/f':>6} {'rss MiB':>7} {'+MiB':>5}  top threads at rest")
for x in rows:
    if isinstance(x, tuple):
        print(x); continue
    print(f"{x['case']:24} {x['rest'][0]:>6} {x['rest'][1]:>8.1f} {x['rest'][2]:>6.0f} {x['rest'][1]-x['base'][1]:>6.1f} {x['after'][0]:>10} {x['open_ms']:>8.0f} {x['open_frames']:>6} {x['open_cpu']/max(1,x['open_frames']):>6.1f} {x['pan_frames']:>5} {x['pan_cpu']/max(1,x['pan_frames']):>6.1f} {x['rest'][3]/1024:>7.0f} {(x['rest'][3]-x['base'][3])/1024:>5.0f}  {x['rest_top']}{'' if x['settled'] else '  [not settled]'}{'  fails=%d'%x['failures'] if x['failures'] else ''}")
