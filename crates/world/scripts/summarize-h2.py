#!/usr/bin/env python3
"""Per variant of a measure-h2.sh output: median [range] of the on-time share, late frames,
frameless vblanks, the longest runs (late; late or frameless), GPU, lead and Stage CPU, and the
world part's spikes by start clock. H2 runs use `frames`, h2-fly runs `fly.frames` (and `look`),
flat-splats runs `pan.frames`.

  summarize-h2.py <out dir>
"""
import json
import os
import re
import statistics
import sys


def med(xs):
    xs = [x for x in xs if x is not None]
    if not xs:
        return '—'
    m = statistics.median(xs)
    return f"{m:g} [{min(xs):g}–{max(xs):g}]"


def frames_of(d):
    if 'frames' in d and isinstance(d['frames'], dict) and 'frames_due' in d['frames']:
        return [('', d['frames'])]
    out = []
    for phase in ('fly', 'look', 'pan'):
        if phase in d and 'frames' in d[phase]:
            out.append((phase, d[phase]['frames']))
    return out


def main():
    out = sys.argv[1]
    runs = {}
    for f in sorted(os.listdir(out)):
        m = re.match(r'(.+)-paced-(\d+)\.json$', f)
        if not m:
            continue
        try:
            d = json.load(open(os.path.join(out, f)))
        except (OSError, ValueError) as e:
            print(f, 'unreadable', e)
            continue
        runs.setdefault(m.group(1), []).append(d)
    for name, ds in runs.items():
        phases = {}
        for d in ds:
            for phase, fr in frames_of(d):
                phases.setdefault(phase, []).append(fr)
        for phase, fr in phases.items():
            g = lambda k: [x.get(k) for x in fr]
            print(f"== {name}{' ' + phase if phase else ''} ({len(fr)} runs)")
            print("  on time %       ", med([round(x['share_on_time_of_due'] * 100, 2) for x in fr]))
            print("  late            ", med(g('late')))
            print("  frameless       ", med(g('frameless_vblanks')))
            print("  run late        ", med(g('longest_run_of_late_frames')))
            print("  run misses      ", med(g('longest_run_of_misses')))
            print("  gpu p50/p95/p99 ", med([x['gpu_ms']['p50_ms'] for x in fr]), '/', med([x['gpu_ms']['p95_ms'] for x in fr]), '/', med([x['gpu_ms']['p99_ms'] for x in fr]))
            print("  gpu max         ", med([x['gpu_ms'].get('max_ms') for x in fr]))
            print("  lead p50 ms     ", med([x['lead_latch_to_target_ms']['p50_ms'] for x in fr]))
            print("  stage cpu p50 ms", med([x['stage_compose_cpu_ms']['p50_ms'] for x in fr]))
            lates = []
            for x in fr:
                gc = x.get('gpu_clock') or {}
                for lf in gc.get('late_frames', []):
                    lates.append((lf['serial'], lf['requested_mhz'], lf['actual_mhz'], lf['gpu_ms'], lf['lead_ms']))
            if lates:
                print("  late frames (serial, req MHz, act MHz, gpu ms, lead ms):", lates[:12])
    p = os.path.join(out, 'busy.txt')
    if os.path.exists(p):
        print(open(p).read())


if __name__ == '__main__':
    main()
