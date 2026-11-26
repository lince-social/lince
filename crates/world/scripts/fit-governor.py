#!/usr/bin/env python3
"""The spatial governor's calibration on this GPU (the Stage's DW-21): a least-squares fit, with
every rate kept non-negative, of each flight frame's measured GPU time for its copies and world
passes (FrameRec.gpu_ns[0]: uploads, table copies, the shadow, opaque and `over` passes, before the
output pass) against the governor's terms of that frame (LINCE_STAGE_GOVERNOR_LOG=1, written by
h2-fly's --records), joined by serial.

  python3 crates/world/scripts/fit-governor.py <records.json>...

Prints each rate in ns per unit beside the Stage's current constant, the fit's R² and residuals,
and the prediction error by tier with the fitted rates."""
import json, sys

NAMES = ["triangles", "fill_4tap", "fill_1tap", "splats", "splat_px", "caster_triangles", "map_texels", "constant"]
CURRENT = {"triangles": 1e6 / 150_000, "fill_4tap": 1 / 0.5, "fill_1tap": 1 / 0.7, "splats": 1e6 / 125_000, "splat_px": 1 / 2.5, "caster_triangles": 1e6 / 150_000, "map_texels": 0.1, "constant": 0.0}

def rows(path):
    d = json.load(open(path))
    frames = {f["serial"]: f for f in d["frames"][0]}
    for t in d.get("terms", []):
        f = frames.get(t["serial"])
        if not f or not (t["layer"] and t["over"]) or f["gpu_ns"][0] <= 0:
            continue
        x = [t["triangles"], t["fill_px"] if t["taps"] >= 4 else 0.0, t["fill_px"] if t["taps"] < 4 else 0.0, t["splats"], t["splat_px"], t["caster_triangles"], t["map_texels"], 1.0]
        yield x, float(f["gpu_ns"][0]), t

def solve(a, b):
    n = len(b)
    m = [row[:] + [b[i]] for i, row in enumerate(a)]
    for c in range(n):
        p = max(range(c, n), key=lambda r: abs(m[r][c]))
        if abs(m[p][c]) < 1e-30:
            return None
        m[c], m[p] = m[p], m[c]
        for r in range(n):
            if r != c:
                f = m[r][c] / m[c][c]
                m[r] = [m[r][k] - f * m[c][k] for k in range(n + 1)]
    return [m[i][n] / m[i][i] for i in range(n)]

def nnls(xs, ys, active):
    while True:
        idx = [i for i in range(len(NAMES)) if active[i]]
        # Columns scaled to unit norm for conditioning.
        norm = [max(sum(x[i] ** 2 for x in xs) ** 0.5, 1e-30) for i in idx]
        ata = [[sum(x[i] * x[j] for x in xs) / (norm[a] * norm[b]) for b, j in enumerate(idx)] for a, i in enumerate(idx)]
        aty = [sum(x[i] * y for x, y in zip(xs, ys)) / norm[a] for a, i in enumerate(idx)]
        sol = solve(ata, aty)
        if sol is None:
            return None
        coef = [0.0] * len(NAMES)
        for a, i in enumerate(idx):
            coef[i] = sol[a] / norm[a]
        neg = [i for i in idx if coef[i] < 0]
        if not neg:
            return coef
        active[min(neg, key=lambda i: coef[i])] = False

def main():
    data = [r for p in sys.argv[1:] for r in rows(p)]
    if len(data) < 50:
        sys.exit(f"only {len(data)} flight frames with terms: run h2-fly with LINCE_STAGE_GOVERNOR_LOG=1 and --records")
    xs, ys, ts = [d[0] for d in data], [d[1] for d in data], [d[2] for d in data]
    # Drop columns that never vary from zero (no frame drew them).
    active = [any(x[i] != 0 for x in xs) for i in range(len(NAMES))]
    coef = nnls(xs, ys, active)
    pred = [sum(c * v for c, v in zip(coef, x)) for x in xs]
    mean = sum(ys) / len(ys)
    ss_res = sum((y - p) ** 2 for y, p in zip(ys, pred))
    ss_tot = sum((y - mean) ** 2 for y in ys)
    res = sorted(abs(y - p) for y, p in zip(ys, pred))
    print(f"{len(ys)} flight frames; copies-and-world GPU mean {mean / 1e6:.2f} ms; R² {1 - ss_res / ss_tot:.3f}; |residual| p50 {res[len(res) // 2] / 1e6:.2f} ms, p95 {res[int(len(res) * 0.95)] / 1e6:.2f} ms")
    for n, c in zip(NAMES, coef):
        cur = CURRENT[n]
        rate = f"{1e6 / c:,.0f} per ms" if c > 0 and n != "constant" else ""
        print(f"  {n:17s} {c:12.5f} ns/unit   (current {cur:.5f})  {rate}")
    by = {}
    for t, y, p in zip(ts, ys, pred):
        by.setdefault(t["tier"], []).append((y, p, t["predicted"] / max(t["kappa"], 1e-9)))
    for tier in sorted(by):
        v = by[tier]
        print(f"  tier {tier}: {len(v)} frames, measured {sum(a for a, _, _ in v) / len(v) / 1e6:.2f} ms, fitted {sum(b for _, b, _ in v) / len(v) / 1e6:.2f} ms, current model before κ {sum(c for _, _, c in v) / len(v) / 1e6:.2f} ms")

main()
