#!/usr/bin/env python3
"""H2's GPU spikes against the GPU's clock and its other clients (the 3D workstream's DW-22).

Joins a run's frame records (`stage-proof h2 --records`, CLOCK_MONOTONIC) with `gpu-clients.py`'s
samples of the same run, and says for each spike frame (world GPU time over --spike ms, or late):
- the clock it started at (requested just before its submission) and the clock samples inside it;
- whether the driver boosted the clock inside it (a requested clock at the boost frequency);
- the render-engine time of this process and of every other client inside the frame's
  submit-to-fence window (fdinfo, interpolated between samples);
and counts the spikes by cause. It also lists the boosts of the whole run and who ran around them.

  gpu-spikes.py <records.json> <clients.json> [--spike 9] [--quiet]
"""
import bisect
import json
import sys


def load_records(p):
    d = json.load(open(p))
    fr = d['frames']
    if fr and isinstance(fr[0], list):
        fr = fr[0]
    terms = {t['serial']: t for t in d.get('terms', [])}
    return fr, terms


class Series:
    """A cumulative counter sampled at times t (None where the client was not seen)."""

    def __init__(self, t, v):
        pts = [(a, b) for a, b in zip(t, v) if b is not None]
        self.t = [a for a, _ in pts]
        self.v = [b for _, b in pts]

    def at(self, x):
        t, v = self.t, self.v
        if not t:
            return 0.0
        i = bisect.bisect_left(t, x)
        if i <= 0:
            return float(v[0])
        if i >= len(t):
            return float(v[-1])
        t0, t1 = t[i - 1], t[i]
        return v[i - 1] + (v[i] - v[i - 1]) * (x - t0) / max(1, t1 - t0)

    def between(self, a, b):
        return max(0.0, self.at(b) - self.at(a))


def main():
    args = sys.argv[1:]
    if len(args) < 2:
        sys.exit(__doc__)
    spike_ms = 9.0
    quiet = '--quiet' in args
    if '--spike' in args:
        spike_ms = float(args[args.index('--spike') + 1])
    fr, terms = load_records(args[0])
    cl = json.load(open(args[1]))
    s = cl['samples']
    t = s['t']
    req = s['req_mhz']
    act = s['act_mhz']
    series = {k: Series(t, col) for k, col in s['render_ns'].items()}
    # One client may show under two ids with the same counters (two files of one process): keep one.
    seen = {}
    for k in list(series):
        v = series[k].v
        sig = (cl['clients'][k]['pid'], v[-1] if v else None)
        if sig in seen:
            del series[k]
        else:
            seen[sig] = k
    ours = [k for k, v in cl['clients'].items() if k in series and ('stage-proof' in v['comm'] or 'stage-pro' in v['comm'])]
    names = {k: '%s(%s)' % (v['comm'].lstrip('.').replace('-wrapp', '').replace('-wrappe', ''), k.split('/')[-1]) for k, v in cl['clients'].items()}
    boost = max(req) if req else 0
    print('clients: %s; ours: %s; boost clock %d MHz' % (', '.join(names[k] for k in series), ', '.join(names[k] for k in ours), boost))

    def ours_in(a, b):
        return sum(series[k].between(a, b) for k in ours) / 1e6

    def others_in(a, b):
        return {k: series[k].between(a, b) / 1e6 for k in series if k not in ours}

    def req_samples(a, b):
        i, j = bisect.bisect_left(t, a), bisect.bisect_right(t, b)
        return req[i:j], act[i:j]

    # Boosts: the requested clock reaching the boost clock from below 1000 MHz.
    boosts = [i for i in range(1, len(req)) if req[i] >= boost - 50 and req[i - 1] < 1000]
    dur = (t[-1] - t[0]) / 1e9 if t else 0
    print('run %.1f s sampled (%d samples); %d boosts (%.2f/s)' % (dur, len(t), len(boosts), len(boosts) / max(dur, 1e-9)))
    frame_at = sorted((f['t_submitted'], f['t_gpu_done'], f['serial']) for f in fr)
    starts = [x[0] for x in frame_at]
    in_frame = 0
    who = {}
    for i in boosts:
        tb = t[i]
        k = bisect.bisect_right(starts, tb) - 1
        if k >= 0 and frame_at[k][0] <= tb <= frame_at[k][1]:
            in_frame += 1
        o = others_in(tb - 20_000_000, tb + 5_000_000)
        top = max(o, key=o.get) if o else None
        if top and o[top] > 0.05:
            who[names[top]] = who.get(names[top], 0) + 1
    print('boosts while one of our frames ran: %d of %d; the other client most busy from 20 ms before to 5 ms after: %s' % (
        in_frame, len(boosts), ', '.join('%s %d' % kv for kv in sorted(who.items(), key=lambda kv: -kv[1]))))

    # Spikes.
    rows = []
    for idx, f in enumerate(fr):
        if idx < 30:
            continue
        g = f['gpu_ns'][0] / 1e6
        if not (g > spike_ms or f['late']):
            continue
        a, b = f['t_submitted'], f['t_gpu_done']
        rq, ac = req_samples(a, b)
        o = others_in(a, b)
        others = sum(o.values())
        top = max(o, key=o.get) if o else None
        boosted = any(x >= boost - 50 for x in rq) and f['gpu_req_mhz'] < 1000
        low = f['gpu_req_mhz'] <= 300
        fell = not low and bool(rq) and min(rq) <= 300
        tm = terms.get(f['serial'], {})
        cause = []
        if low:
            cause.append('low clock')
        if fell:
            cause.append('clock fell inside')
        if others >= 1.0:
            cause.append('others %.1f ms' % others)
        if boosted:
            cause.append('boost in frame')
        rows.append((f, g, rq, ac, o, others, top, boosted, low, tm, cause, ours_in(a, b)))
    n = len(rows)
    by = {'low clock': 0, 'fell': 0, 'others': 0, 'boost': 0, 'none': 0}
    for r in rows:
        c = r[10]
        if any(x == 'low clock' for x in c):
            by['low clock'] += 1
        if any(x == 'clock fell inside' for x in c):
            by['fell'] += 1
        if any(x.startswith('others') for x in c):
            by['others'] += 1
        if any(x == 'boost in frame' for x in c):
            by['boost'] += 1
        if not c:
            by['none'] += 1
    print('spikes (world GPU > %.1f ms or late, past the first 30 frames): %d — low start clock (<= 300 MHz) %d, the clock fell to <= 300 MHz inside %d, other clients >= 1 ms inside %d, boosted inside %d, none of these %d' % (
        spike_ms, n, by['low clock'], by['fell'], by['others'], by['boost'], by['none']))
    if not quiet:
        for f, g, rq, ac, o, others, top, boosted, low, tm, cause, mine in rows:
            print('  #%-5d tier %s late %d gpu %5.2f+%4.2f s2f %5.2f | ours %5.2f others %5.2f (%s %.2f) | req %4d→[%s] act@fence %4d | pred %5.2f maps %s over %s layer %s up %d | %s' % (
                f['serial'], f.get('tier'), f['late'], g, f['gpu_ns'][1] / 1e6, (f['t_gpu_done'] - f['t_submitted']) / 1e6,
                mine, others, names.get(top, '-'), o.get(top, 0) if top else 0,
                f['gpu_req_mhz'], ','.join(str(x) for x in sorted(set(rq))[:6]), f['gpu_act_mhz'],
                tm.get('predicted', 0) / 1e6, tm.get('maps', '-'), tm.get('over', '-'), tm.get('layer', '-'), f['n']['upload_bytes'],
                '; '.join(cause) or '-'))
    # All frames: our own engine time against the frame's measured time (preemption shows as less).
    ratio = []
    for f in fr[30:]:
        a, b = f['t_submitted'], f['t_gpu_done']
        if f['gpu_total_ns'] > 0:
            ratio.append(ours_in(a, b) / (f['gpu_total_ns'] / 1e6))
    ratio.sort()
    if ratio:
        print('our engine time inside submit-to-fence / measured GPU time: p5 %.2f p50 %.2f p95 %.2f' % (
            ratio[len(ratio) // 20], ratio[len(ratio) // 2], ratio[len(ratio) * 19 // 20]))
    tot = {names[k]: series[k].between(t[0], t[-1]) / 1e6 for k in series} if t else {}
    print('engine time over the run (ms): %s' % ', '.join('%s %.0f' % kv for kv in sorted(tot.items(), key=lambda kv: -kv[1])))


if __name__ == '__main__':
    main()
