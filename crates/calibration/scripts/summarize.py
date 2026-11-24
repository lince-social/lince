#!/usr/bin/env python3
"""Turn the raw calibration JSON into the Markdown tables of calibration.md.

    summarize.py calibration-raw.json > tables.md
    summarize.py calibration-raw.json --template calibration.template.md > calibration.md

With a template, each `{{section:NAME}}` line is replaced by that section's tables (names: see `begin(...)` below).

Every number in the report is printed by this script from the raw file; nothing is transcribed by hand.
Unit costs are slopes of a size sweep (median of at least 30 repetitions per size) unless stated otherwise;
"p95" is the slope through the 95th percentiles of the same sizes.
"""
import io
import json
import statistics
import sys

DISTURBED_ABOVE = 0.15  # a figure whose spread over the repeats exceeds this is "disturbed"


def primary(r):
    """The directly measured figures of one result (one repeat), by label. Derived figures are left out."""
    g = r.get("group")
    out = {}
    if g in ("fill", "fill_4k", "world_fill"):
        out["ns_per_px"] = r.get("ns_per_px")
    elif g == "text" and r.get("mode") != "ratio":
        out["ns_per_page_layer"] = r.get("ns_per_page_layer")
    elif g == "vertex":
        out["ns_per_prim"] = r.get("ns_per_prim")
    elif g == "mdi":
        for k in ("ns_per_call_4000_subdraws", "ns_per_call_single_draw", "gpu_ns_per_4000_direct_draws"):
            if k in r:
                out[k] = r[k]
        if "points" in r and r["points"]:
            out["ns_per_call_at_most_subdraws"] = r["points"][-1].get("ns_per_call")
    elif g == "copy":
        if "gpu_ns_single_command_alone" in r:
            out["single_command_ns"] = r["gpu_ns_single_command_alone"]["median"]
            out["marginal_ns"] = r.get("gpu_ns_marginal_per_command")
        if "ns_640KiB" in r:
            out["memcpy_640KiB_ns"] = r["ns_640KiB"]["median"]
    elif g == "blur":
        out["ns"] = r.get("ns_per_blur", r.get("ns_per_tap_per_px"))
    elif g == "splat":
        out["ns_per_splat"] = r.get("ns_per_splat")
        if "ns_per_quad_fragment" in r:
            out["ns_per_quad_fragment"] = r["ns_per_quad_fragment"]
    elif g == "world_triangles":
        if "ns_per_triangle" in r:
            out["ns_per_triangle"] = r["ns_per_triangle"]
        if "first_layer_ns" in r:
            out["first_layer_ns"] = r["first_layer_ns"]
    elif g == "user" and "ns_per_px" in r:
        out["ns_per_px"] = r["ns_per_px"]
    elif g == "pacing":
        out["back_to_back_ns"] = r["back_to_back"]["gpu_ns"]["median"]
        if "paced_polling" in r:
            out["paced_ns"] = r["paced_polling"]["gpu_ns"]["median"]
    elif g == "cpu_shape":
        out["ns_per_glyph"] = r["ns_per_glyph"]["median"]
    elif g == "cpu_raster":
        for k in ("ns_per_glyph_per_bin_four_bins_incl_outline", "ns_per_glyph_outline", "ns_per_glyph_per_bin_mask_only", "ns_per_glyph_per_bin_four_bins", "ns_per_glyph_one_bin"):
            if k in r:
                out[k] = r[k]["median"]
    return {k: v for k, v in out.items() if isinstance(v, (int, float)) and v == v}


def med(values):
    """Median over repeats of same-shaped JSON values: numbers by median, containers recursively, the rest from the first."""
    v0 = values[0]
    if isinstance(v0, bool) or v0 is None or isinstance(v0, str):
        nums = [v for v in values if isinstance(v, (int, float)) and not isinstance(v, bool)]
        return statistics.median(nums) if (v0 is None and nums) else v0
    if isinstance(v0, (int, float)):
        nums = [v for v in values if isinstance(v, (int, float)) and not isinstance(v, bool)]
        return statistics.median(nums)
    if isinstance(v0, list):
        if all(isinstance(v, list) and len(v) == len(v0) for v in values):
            return [med([v[i] for v in values]) for i in range(len(v0))]
        return v0
    if isinstance(v0, dict):
        return {k: med([v[k] for v in values if isinstance(v, dict) and k in v]) for k in v0}
    return v0


def aggregate(repeats):
    """One result from its repeats: medians, plus the spread ((max - min) / median) of each primary figure."""
    r = med(repeats)
    spreads = {}
    keys = set()
    for x in repeats:
        keys |= set(primary(x))
    for k in keys:
        vals = [primary(x).get(k) for x in repeats]
        vals = [v for v in vals if v is not None]
        if len(vals) >= 2 and statistics.median(vals) != 0:
            spreads[k] = (max(vals) - min(vals)) / abs(statistics.median(vals))
    r["_repeats"] = len(repeats)
    r["_spreads"] = spreads
    r["_spread"] = max(spreads.values()) if spreads else None
    r["_values"] = {k: [primary(x).get(k) for x in repeats] for k in keys}
    r["_disturbed"] = bool(spreads) and max(spreads.values()) > DISTURBED_ABOVE
    return r


def aggregate_set(s):
    """{name: aggregated result} of one result set (one batch run)."""
    by_name = {}
    for r in s["results"]:
        by_name.setdefault(r["name"], []).append(r)
    return {n: aggregate(rs) for n, rs in by_name.items()}


def physics_scenarios(s):
    """{(binary, engine, lock, bodies, variant): (scenario, binary result)} of one result set."""
    out = {}
    for r in s["results"]:
        if r.get("group") == "physics" and "results" in r:
            for x in r["results"]:
                x = dict(x)
                sp = x.get("spread_between_windows")
                x["_spread"] = sp
                x["_disturbed"] = sp is not None and sp > DISTURBED_ABOVE
                out[(r["binary"], x["engine"], x["lock"], x["bodies"], x["variant"])] = (x, r)
    return out


if "--disturbed" in sys.argv:
    # summarize.py --disturbed batch.json : list the disturbed figures of one batch; exit 1 if there are any.
    d = json.load(open(sys.argv[sys.argv.index("--disturbed") + 1]))
    bad = []
    for s_ in d["result_sets"]:
        if s_.get("quick"):
            continue
        for n, r in aggregate_set(s_).items():
            if r["_disturbed"]:
                worst = max(r["_spreads"], key=r["_spreads"].get)
                bad.append(f"{n}: {worst} spread {r['_spreads'][worst] * 100:.0f} % over {r['_repeats']} repeats: {r['_values'][worst]}")
        for key, (x, _) in physics_scenarios(s_).items():
            if x["_disturbed"]:
                bad.append(f"physics {'/'.join(str(k) for k in key)}: spread between windows {x['_spread'] * 100:.0f} %")
    print("\n".join(bad))
    sys.exit(1 if bad else 0)

doc = json.load(open(sys.argv[1]))
SETS = [s_ for s_ in doc["result_sets"] if not s_.get("quick")]
SECTIONS = {}


def begin(name):
    """Everything printed from here on belongs to section `name`."""
    sys.stdout = SECTIONS.setdefault(name, io.StringIO())


def base_batch(s_):
    return (s_.get("batch_file") or "").replace("-rerun", "")


def choose(sets):
    """Per figure, the run (first or rerun) with the smaller spread. Returns {name: aggregated result}."""
    out = {}
    for s_ in sets:
        for n, r in aggregate_set(s_).items():
            r["_batch"] = s_.get("batch_file")
            r["_runs"] = 1
            if n in out:
                prev = out[n]
                keep, other = (r, prev) if (r["_spread"] or 0) < (prev["_spread"] or 0) else (prev, r)
                keep["_runs"] = 2
                keep["_other_spread"] = other["_spread"]
                out[n] = keep
            else:
                out[n] = r
    return out


def gpu_set(load, mem=0):
    """The GPU results taken with `load` CPU-heavy threads walking `mem` MiB each, as {name: aggregated result}."""
    return choose([s_ for s_ in SETS if s_.get("kind") == "gpu" and s_.get("load_threads") == load and s_.get("load_mem_mib_per_thread", 0) == mem])


def cpu_results():
    return choose([s_ for s_ in SETS if s_.get("kind") == "cpu"])


G0, G1, G4 = gpu_set(0), gpu_set(1), gpu_set(4)
GMEM = gpu_set(1, 16)
CPU = cpu_results()


def sp(r):
    """Spread of a result as text, with a dagger when the figure is disturbed."""
    if r is None or r.get("_spread") is None:
        return "–"
    return f"{r['_spread'] * 100:.0f} %" + (" †" if r["_disturbed"] else "")


def f(x, d=2):
    if x is None:
        return "–"
    if isinstance(x, str):
        return x
    if x != x:
        return "n/a"
    return f"{x:,.{d}f}"


def slope_p95(series):
    return series["fit_gpu_p95_ns_per_unit"]["slope"]


def gt_mhz(series):
    vals = [p["gt_act_mhz"]["median"] for p in series["points"] if p.get("gt_act_mhz")]
    return statistics.median(vals) if vals else None


def table(headers, rows):
    print("| " + " | ".join(headers) + " |")
    print("| " + " | ".join("---" for _ in headers) + " |")
    for r in rows:
        print("| " + " | ".join(str(c) for c in r) + " |")
    print()


def gpx(r):
    """Giga-pixels per second (median slope, p95 slope) of a fill-type result."""
    s = r["series"]
    return 1.0 / s["fit_gpu_ns_per_unit"]["slope"], 1.0 / slope_p95(s)


def ratio(measured, assumed):
    return f"{measured / assumed:.2f}×"


REF = "bgra8_unorm"


def fill(name, fmt=REF, g=None):
    g = G0 if g is None else g
    return g.get(f"fill/{name}/{fmt}")


# ── 1. U1–U13 ───────────────────────────────────────────────────────────────────────────────────────────────

begin("u_table")

print("Conditions: ambient desktop load (see the top of this report), no CPU-heavy thread of our own, 1920×1080 target, 8-bit BGRA (values blended as stored), driver-chosen tiling, GPU clock as recorded. "
      "Rates are slopes of a size sweep (30 repetitions per size); every figure is the median of three such determinations inside its batch, and the spread is (max − min) ÷ median of the three. "
      "† marks a disturbed figure (spread above 15 % in the batch and in its one repetition). The p95 column is the slope through the p95 of each size. "
      "Ratio = measured ÷ assumed for rates (above 1 means faster than assumed) and assumed ÷ measured for costs.\n")
rows = []


def urow(row, r):
    """Append a row of the unit-cost table with the spread of its result after the measured value."""
    rows.append(row[:4] + [sp(r)] + row[4:])


def add_rate(u, what, assumed, assumed_txt, r, unit="Gpx/s", note=""):
    if r is None:
        rows.append([u, what, assumed_txt, "not measured", "", "", "", note])
        return
    m, p = gpx(r)
    urow([u, what, assumed_txt, f"{m:.2f} {unit}", f"{p:.2f}", ratio(m, assumed), note], r)


add_rate("U1", "Rect, solid (80 cards of 240×108)", 1.5, "1.5 Gpx/s", fill("rect_solid"))
add_rate("U1", "Rect, rounded with border", 1.5, "1.5 Gpx/s", fill("rect_rounded_border"))
add_rate("U1", "Rect, rounded with border, prim clip + placement clip", 1.5, "1.5 Gpx/s", fill("rect_rounded_border_two_clips"))
add_rate("U1", "Edge (arrow) prim, per quad pixel", 1.5, "1.5 Gpx/s", fill("edge"), note="the design prices arrows at U1")
r = fill("shadow_ring")
if r:
    m, p = gpx(r)
    quad = r["counts"]["quad_px_per_layer"]
    shaded = r["counts"]["shaded_px_per_layer"]
    urow(["U2", "Analytic shadow, per shaded (ring) pixel, box interior discarded", "0.8 Gpx/s", f"{m:.2f} Gpx/s", f"{p:.2f}", ratio(m, 0.8),
                 f"{(1 - shaded / quad) * 100:.0f} % of the quad is discarded; per quad pixel {m * quad / shaded:.2f} Gpx/s"], r)
add_rate("U2", "Analytic shadow, every quad pixel shaded (no discard)", 0.8, "0.8 Gpx/s", fill("shadow_no_discard"))
for ppem in (14,):
    for mode, label in (("atlas_exact", "Atlas glyph, exact path"), ("atlas_ladder", "Atlas glyph, ladder path")):
        r = G0.get(f"text/{mode}/{ppem}ppem/{REF}")
        if r:
            if r["gpx_per_s_quad_fragment_only"] is None:
                continue
            urow(["U3", f"{label}, {ppem} ppem page, fragment stage, per quad pixel", "2.5 Gpx/s", f"{r['gpx_per_s_quad_fragment_only']:.2f} Gpx/s", "",
                         ratio(r["gpx_per_s_quad_fragment_only"], 2.5), f"whole page incl. vertex stage: {r['quad_px'] / r['ns_per_page_layer']:.2f} Gpx/s"], r)
for ppem in (8, 14, 28, 56):
    r = G0.get(f"text/curve/{ppem}ppem/{REF}")
    if r and r["gpx_per_s_quad_fragment_only"] is not None:
        urow(["U4", f"Curve glyph, {ppem} ppem page, fragment stage, per quad pixel", "0.3 G/s", f"{r['gpx_per_s_quad_fragment_only']:.3f} G/s", "",
                     ratio(r["gpx_per_s_quad_fragment_only"], 0.3), f"per covered pixel {r['gpx_per_s_covered_fragment_only']:.3f} G/s"], r)
add_rate("U5", "Textured surface 1:1, opaque (blending off)", 2.5, "2.5 Gpx/s", fill("surface_opaque"))
add_rate("U5", "Textured surface 1:1, blended", 2.0, "2.0 Gpx/s", fill("surface_blended"))
add_rate("U5", "Half-size surface magnified 2×, blended", 2.0, "2.0 Gpx/s", fill("surface_half_res_magnified_blended"))
add_rate("U6", "Background grid, opaque full-view triangle", 3.0, "3 Gpx/s", fill("grid_opaque"))
for name, label in (("vertex/rect_inner_root_style", "UI vertex work: prim + inner + root + style"), ("vertex/rect_root_direct", "UI vertex work: ROOT_DIRECT (prim + root + style)"),
                    ("vertex/glyph_exact", "UI vertex work: glyph, exact path (7 loads)"), ("vertex/edge", "UI vertex work: Edge prim (2 roots)")):
    r = G0.get(name)
    if r:
        m = r["prims_per_ms"]
        p = 1e6 / slope_p95(r["series"])
        urow(["U7", label, "75,000 prims/ms", f"{m:,.0f} prims/ms", f"{p:,.0f}", ratio(m, 75000), ""], r)
r = G0.get("mdi/subdraw_count_sweep_64000_prims")
r2 = G0.get("mdi/4000_subdraws_of_16_prims")
if r and r2:
    urow(["U7", "Sub-draw in a multi-draw indirect", "≤ 0.5 µs", f"{r['ns_per_subdraw'] / 1e3:.4f} µs", "", ratio(0.5, r["ns_per_subdraw"] / 1e3),
                 f"slope over 500–8,000 sub-draws; 4,000 sub-draws against one draw of the same prims: {r2['ns_per_subdraw'] / 1e3:.4f} µs each"], r)
for ppem in (12, 16, 20):
    for hint, label in (("unhinted", "unhinted"), ("hinted_vertical_only", "hinted, vertical only")):
        r = CPU.get(f"cpu/raster/skrifa_zeno/{ppem}ppem/{hint}")
        if r:
            v = r["ns_per_glyph_per_bin_four_bins_incl_outline"]
            one = r["ns_per_glyph_one_bin_incl_outline"]
            urow(["U8", f"Glyph raster {ppem} ppem, {label} (skrifa + zeno)", "3–8 µs per glyph per bin", f"{v['median'] / 1e3:.2f} µs per glyph per bin (4 bins)", f"{v['p95'] / 1e3:.2f}",
                         ratio(5.5, v["median"] / 1e3), f"one bin incl. outline: {one['median'] / 1e3:.2f} µs; outline alone {r['ns_per_glyph_outline']['median'] / 1e3:.2f} µs; mask alone {r['ns_per_glyph_per_bin_mask_only']['median'] / 1e3:.2f} µs per bin"], r)
add_rate("U9", "World fragment, 4 lights, 1 comparison tap", 0.7, "0.7 Gpx/s", G0.get(f"world/fill/4_lights_1_tap/{REF}"))
add_rate("U9", "World fragment, 4 lights, 4 comparison taps", 0.5, "0.5 Gpx/s", G0.get(f"world/fill/4_lights_4_taps/{REF}"))
r = G0.get("world/triangles/vertex_only")
if r:
    urow(["U10", "World triangles, vertex side only (fragments scissored)", "150,000 per ms", f"{r['triangles_per_ms']:,.0f} per ms", f"{1e6 / slope_p95(r['series']):,.0f}", ratio(r["triangles_per_ms"], 150000), ""], r)
r = G0.get("world/triangles/visible_tessellation_sweep")
if r:
    urow(["U10", "World triangles of visible objects in the lit pass (slope over tessellation, same pixels)", "150,000 per ms", f"{r['triangles_per_ms']:,.0f} per ms", f"{1e6 / slope_p95(r['series']):,.0f}",
                 ratio(r["triangles_per_ms"], 150000), f"shading and fixed cost {r['ns_shading_and_fixed_per_pass'] / 1e6:.2f} ms per pass; worst residual {r['fit']['max_rel_residual'] * 100:.0f} %"], r)
r = G0.get("world/triangles/opaque_pass")
if r:
    urow(["U10", "World triangles, hidden behind nearer geometry (set-up + early depth)", "150,000 per ms", f"{r['hidden_triangles_per_ms']:,.0f} per ms", "", ratio(r["hidden_triangles_per_ms"], 150000),
                 f"first layer: {r['first_layer_triangles']:,.0f} triangles + {r['first_layer_shaded_px'] / 1e6:.2f} Mpx lit in {r['first_layer_ns'] / 1e6:.2f} ms"], r)
r = G0.get("splat/vertex")
if r:
    urow(["U11", "Splats, vertex stage (fragments scissored)", "125,000 per ms", f"{r['splats_per_ms']:,.0f} per ms", f"{1e6 / slope_p95(r['series']):,.0f}", ratio(r["splats_per_ms"], 125000), ""], r)
r = G0.get("splat/fit")
if r:
    urow(["U11", "Splats, per splat in a whole pass (vertex + set-up)", "125,000 per ms", f"{r['splats_per_ms']:,.0f} per ms", "", ratio(r["splats_per_ms"], 125000), f"two-regressor fit, worst residual {r['worst_relative_residual'] * 100:.0f} %"], r)
    urow(["U11", "Splat fragments into the half-size target, per quad fragment", "2.5 G/s", f"{r['g_quad_fragments_per_s']:.2f} G/s", "", ratio(r["g_quad_fragments_per_s"], 2.5), ""], r)


def physics_rows():
    """{(binary, engine, lock, bodies, variant): (scenario, binary result)}; per scenario the run with the smaller spread."""
    out = {}
    for s_ in SETS:
        if s_.get("kind") != "cpu":
            continue
        for key, (x, r) in physics_scenarios(s_).items():
            x["_batch"] = s_.get("batch_file")
            x["_runs"] = 1
            if key in out:
                prev = out[key][0]
                keep = (x, r) if (x["_spread"] or 0) < (prev["_spread"] or 0) else out[key]
                keep[0]["_runs"] = 2
                out[key] = keep
            else:
                out[key] = (x, r)
    return out


PHYS = physics_rows()


def phys(binary, engine, lock, bodies, variant="all_awake"):
    v = PHYS.get((binary, engine, lock, bodies, variant))
    return v[0] if v else None


for lock, label in (("planar_no_rotation", "planar, rotation locked (design default)"), ("planar", "planar, rotation about the normal"), ("free", "free 3D")):
    x = phys("calibration-physics-default", "rapier3d-f64 0.36.1", lock, 1000)
    if x:
        m = x["us_per_awake_body_mean"]
        urow(["U12", f"Rigid-body step, rapier3d-f64 0.36.1, 1,000 bodies, {label}", "1–2 µs per awake body", f"{m:.2f} µs per awake body ({x['step_us']['mean'] / 1e3:.2f} ms per step)",
                     f"{x['us_per_awake_body_p95']:.2f}", ratio(1.5, m), f"worst step {x['step_us']['worst'] / 1e3:.2f} ms; {x['contact_pairs_per_body']:.1f} contact pairs per body"], x)
for binary, engine, label, assumed, assumed_txt in (
    ("calibration-physics-default", "rapier3d-f64 0.28.0", "rapier3d-f64 0.28.0 without SIMD (scalar solver), 1,000 bodies, planar", 6.0, "up to 6 µs without SIMD"),
    ("calibration-physics-wide", "rapier3d-f64 0.28.0", "rapier3d-f64 0.28.0 with `simd-stable`, 1,000 bodies, planar", 1.5, "1–2 µs per awake body"),
    ("calibration-physics-determinism", "rapier3d-f64 0.36.1", "rapier3d-f64 0.36.1 with `enhanced-determinism`, 1,000 bodies, planar", 6.0, "up to 6 µs (first design's configuration)"),
    ("calibration-physics-default", "rapier3d 0.36.1", "single precision: rapier3d 0.36.1, 1,000 bodies, planar", 1.5, "1–2 µs per awake body"),
    ("calibration-physics-wide", "rapier3d 0.36.1", "single precision, 8 lanes: rapier3d 0.36.1 `simd8`, 1,000 bodies, planar", 1.5, "1–2 µs per awake body"),
):
    x = phys(binary, engine, "planar", 1000)
    if x:
        m = x["us_per_awake_body_mean"]
        urow(["U12", f"Rigid-body step, {label}", assumed_txt, f"{m:.2f} µs per awake body ({x['step_us']['mean'] / 1e3:.2f} ms per step)", f"{x['us_per_awake_body_p95']:.2f}", ratio(assumed, m),
                     f"worst step {x['step_us']['worst'] / 1e3:.2f} ms"], x)
for mix, label in (("typical", "typical mix"), ("add_mul_only", "add/multiply only"), ("scalar_transcendental", "scalar transcendental only"), ("vec4_transcendental", "vec4 transcendental only (dearest)")):
    r = G0.get(f"user/{mix}/4096_expressions")
    if r:
        m = r["ns_per_expression_per_px"]
        p = slope_p95(r["series"]) / r["expressions"]
        urow(["U13", f"User shader at 4,096 expressions, {label}", "0.04 ns per expression per px", f"{m:.5f} ns ({r['ns_per_px']:.2f} ns per px)", f"{p:.5f}", ratio(0.04, m), ""], r)
table(["#", "Quantity", "Assumed", "Measured (median of 3)", "Spread", "p95", "Ratio", "Notes"], rows)

# ── 2. Fill rate per class, format and tiling ───────────────────────────────────────────────────────────────

begin("fill")

classes = ["flat_fill_baseline", "rect_solid", "rect_solid_fullscreen_quad", "rect_rounded_border", "rect_rounded_border_two_clips", "shadow_ring", "shadow_no_discard",
           "surface_opaque", "surface_opaque_source_blend_on", "surface_blended", "surface_half_res_magnified_blended", "edge", "grid_opaque", "grid_blended"]
targets = ["bgra8_unorm", "bgra8_unorm+mod_y_tiled", "bgra8_unorm+mod_y_tiled_ccs", "bgra8_unorm+mod_linear", "bgra8_srgb", "rgba16f", "rgba16f+mod_y_tiled"]
rows = []
for c in classes:
    row = [c]
    for t in targets:
        r = fill(c, t)
        row.append(f"{gpx(r)[0]:.2f}" if r else "–")
    rows.append(row)
print("Gpx/s, no CPU load, 1920×1080. `+mod_*` forces the DRM format modifier a scan-out buffer could have; no suffix is the driver's own choice for a private image.\n")
table(["Class"] + targets, rows)
rows = []
for c in classes:
    r = fill(c)
    if r:
        s = r["series"]
        pts = s["points"]
        fastest = 1.0 / s["fit_gpu_min_ns_per_unit"]["slope"] if s.get("fit_gpu_min_ns_per_unit") else None
        rows.append([c, f"{gpx(r)[0]:.2f}", f"{gpx(r)[1]:.2f}", f(fastest, 2), f"{r['ms_per_1080p_layer']:.3f}", f"{s['fit_gpu_ns_per_unit']['intercept'] / 1e3:.0f}", f"{s['fit_gpu_ns_per_unit']['max_rel_residual'] * 100:.1f} %",
                     f"{s['wall_over_gpu_slope']:.3f}", "/".join(f"{p['n']:.0f}" for p in pts), "/".join(f"{p['gpu_ns']['median'] / 1e6:.2f}" for p in pts), f(gt_mhz(s), 0)])
print("Reference target in detail (8-bit BGRA, driver tiling):\n")
table(["Class", "Gpx/s", "Gpx/s (p95)", "Gpx/s (fastest repetitions)", "ms per 1080p layer", "Intercept µs", "Worst residual", "Wall ÷ GPU slope", "Layers", "Pass ms (median)", "GT MHz"], rows)

big = [(n, r) for n, r in G0.items() if r.get("group") == "fill_4k"]
if big:
    print("The same classes on a 3840×2160 target (the 1080p layout magnified twice):\n")
    rows = []
    for n, r in sorted(big):
        small = fill(r["class"], r["format"])
        rows.append([r["class"], r["format"], f"{r['gpx_per_s']:.2f}", f"{gpx(small)[0]:.2f}" if small else "–", f"{r['gpx_per_s'] / gpx(small)[0]:.2f}×" if small else "–"])
    table(["Class", "Format", "Gpx/s at 3840×2160", "Gpx/s at 1920×1080", "Ratio"], rows)

# ── 3. Text ─────────────────────────────────────────────────────────────────────────────────────────────────

begin("text")

for t in ("bgra8_unorm", "bgra8_unorm+mod_y_tiled", "rgba16f"):
    rows = []
    for ppem in (8, 14, 28, 56):
        for mode in ("atlas_exact", "atlas_ladder", "curve"):
            r = G0.get(f"text/{mode}/{ppem}ppem/{t}")
            if not r:
                continue
            rows.append([ppem, mode, f"{r['glyphs']:,.0f}", f"{r['quad_px'] / r['glyphs']:.0f}", f"{r['covered_px'] / r['quad_px'] * 100:.0f} %",
                         f"{r['ns_per_page_layer'] / 1e6:.3f}", f"{r['ns_per_page_layer_vertex_only'] / 1e6:.3f}", f(r['ns_per_quad_px_fragment_only'], 3), f(r['ns_per_covered_px_fragment_only'], 3),
                         f(r['gpx_per_s_quad_fragment_only'], 2), f(r['ns_per_glyph_vertex_only'], 1)])
    if rows:
        print(f"Target `{t}`, no CPU load. One page = 1920×1080 of text.\n")
        table(["ppem", "Path", "Glyphs", "px per quad", "Covered", "Page ms", "Vertex-only ms", "ns per quad px (fragment)", "ns per covered px (fragment)", "G quad-px/s", "ns per glyph (vertex)"], rows)
rows = []
for t in ("bgra8_unorm", "bgra8_unorm+mod_y_tiled", "rgba16f"):
    for ppem in (8, 14, 28, 56):
        r = G0.get(f"text/ratio_curve_to_atlas/{ppem}ppem/{t}")
        if r:
            rows.append([t, ppem, f"{r['ratio_whole_page']:.1f}×", f"{r['ratio_fragment_stage']:.1f}×", f"{r['curve_quad_px'] / r['atlas_quad_px']:.2f}"])
print("Curve text against exact-atlas text, same page, same size (the ratio that decides the text policy):\n")
table(["Target", "ppem", "Whole page (time ratio)", "Fragment stage only", "Curve quad px ÷ atlas quad px"], rows)
rows = []
for ppem in (8, 14, 28, 56):
    r = G0.get(f"text/curve/{ppem}ppem/{REF}")
    if r and r.get("verification"):
        v = r["verification"]
        d = v["gpu_vs_cpu_reference_alpha8"]
        m = v["fragment_mix"]
        rows.append([ppem, f"{v['mean_iterations_horizontal_ray']:.2f}", f"{v['mean_iterations_vertical_ray']:.2f}", f"{m['empty'] * 100:.0f} %", f"{m['edge'] * 100:.0f} %", f"{m['inside'] * 100:.0f} %",
                     f"{d['mean_abs_diff']:.3f}", d["pixels_differing_by_more_than_2"], d["max_abs_diff"]])
print("Curve path: loop iterations and fragment mix from the CPU reference of the same program, and agreement of the GPU image with that reference (8-bit alpha, 2,073,600 pixels):\n")
table(["ppem", "Iterations, horizontal ray", "Iterations, vertical ray", "Empty fragments", "Edge", "Inside", "Mean abs diff (of 255)", "Pixels off by > 2", "Max diff"], rows)
rows = []
for mode in ("atlas_exact", "atlas_ladder", "curve"):
    for t in ("bgra8_unorm", "bgra8_unorm+mod_y_tiled", "rgba16f"):
        pages = [G0.get(f"text/{mode}/{ppem}ppem/{t}") for ppem in (8, 14, 28, 56)]
        if any(p_ is None for p_ in pages):
            continue
        # least squares without a constant: page time = glyphs * a + quad px * b (the page time is already a slope)
        g = [p_["glyphs"] for p_ in pages]
        q = [p_["quad_px"] for p_ in pages]
        y = [p_["ns_per_page_layer"] for p_ in pages]
        sgg, sgq, sqq = sum(x * x for x in g), sum(x * z for x, z in zip(g, q)), sum(x * x for x in q)
        sgy, sqy = sum(x * z for x, z in zip(g, y)), sum(x * z for x, z in zip(q, y))
        det = sgg * sqq - sgq * sgq
        a = (sgy * sqq - sqy * sgq) / det
        b_ = (sqy * sgg - sgy * sgq) / det
        worst = max(abs((a * gi + b_ * qi - yi) / yi) for gi, qi, yi in zip(g, q, y))
        rows.append([mode, t, f"{a:.1f}", f"{b_:.4f}", f"{1 / b_:.2f}" if b_ > 0 else "–", f"{worst * 100:.0f} %"])
if rows:
    print("Page time split into a per-glyph and a per-pixel part (least squares over the four sizes, no constant: page time = glyphs·a + quad px·b):\n")
    table(["Path", "Target", "ns per glyph quad", "ns per quad px", "Gpx/s", "Worst residual"], rows)

# ── 4. Vertex side, multi-draw, copies ──────────────────────────────────────────────────────────────────────

begin("vertex")

rows = []
for n, r in G0.items():
    if r.get("group") == "vertex":
        rows.append([n, f"{r['prims_per_ms']:,.0f}", f"{r['ns_per_prim']:.2f}", f"{slope_p95(r['series']):.2f}", f"{r['series']['fit_gpu_ns_per_unit']['intercept'] / 1e3:.0f}", f"{r['series']['wall_over_gpu_slope']:.3f}", r["note"]])
table(["Test", "Prims per ms", "ns per prim", "ns per prim (p95)", "Intercept µs", "Wall ÷ GPU", "What"], rows)
rows = []
for name in ("mdi/4000_subdraws_of_16_prims", "mdi/4000_subdraws_visible"):
    r = G0.get(name)
    if r:
        extra = ""
        if "samples_passed_multi_draw" in r:
            extra = f"samples passed: multi-draw {r['samples_passed_multi_draw']:,}, single draw {r['samples_passed_single_draw']:,}"
        rows.append([name, f"{r['ns_per_call_4000_subdraws'] / 1e6:.3f} ms", f"{r['ns_per_call_single_draw'] / 1e6:.3f} ms", f"{r['ns_per_subdraw']:.1f} ns", extra])
r = G0.get("mdi/subdraw_count_sweep_64000_prims")
if r:
    pts = ", ".join(f"{p['draw_count']}: {p['ns_per_call'] / 1e6:.3f} ms" for p in r["points"])
    rows.append([r["name"], "", "", f"{r['ns_per_subdraw']:.1f} ns", f"r² {r['fit']['r2']:.3f}; per call at 64,000 prims — {pts}"])
table(["Test", "One call of 4,000 sub-draws", "One draw of the same prims", "Per sub-draw", "Notes"], rows)
r = G0.get("mdi/record_cpu_and_direct_draws")
if r:
    print(f"Recording on the CPU: one `vkCmdDrawIndirect` of 4,000 sub-draws {r['record_ns_multi_draw_4000']['median'] / 1e3:.2f} µs (p95 {r['record_ns_multi_draw_4000']['p95'] / 1e3:.2f}); "
          f"4,000 `vkCmdDraw` calls {r['record_ns_4000_direct_draws']['median'] / 1e3:.1f} µs = {r['record_ns_per_direct_draw']:.0f} ns each. "
          f"GPU time of 4,000 direct draws: {r['gpu_ns_per_4000_direct_draws'] / 1e6:.3f} ms, {r['gpu_ns_per_direct_draw_over_single']:.1f} ns per draw more than one draw of the same prims.\n")
rows = []
for n, r in G0.items():
    if r.get("group") == "copy" and "regions" in r:
        rows.append([n.split("/")[1], r["regions"], f"{r['total_bytes'] / 1024:.1f}", f"{r['gpu_ns_single_command_alone']['median'] / 1e3:.1f}", f"{r['gpu_ns_single_command_alone']['p95'] / 1e3:.1f}",
                     f"{r['gpu_ns_marginal_per_command'] / 1e3:.1f}", f"{r['gpu_ns_added_to_frame_by_one_copy'] / 1e3:.1f}", f"{r['gpu_ns_added_to_frame_by_seven_copies'] / 1e3:.1f}",
                     f"{r['wall_ns_added_to_frame_by_one_copy'] / 1e3:.1f}", f"{r['record_cpu_ns']['median'] / 1e3:.2f}"])
print("`vkCmdCopyBuffer` from a host-visible staging buffer into a storage buffer (µs of GPU time unless stated):\n")
table(["Shape", "Regions", "KiB total", "One command alone", "p95", "Marginal per command (64–256 back to back)", "Added to a frame by 1 copy", "Added by 7 copies", "Wall-clock added by 1 copy", "Record CPU µs"], rows)
r = G0.get("copy/memcpy_to_staging")
if r:
    print(f"`memcpy` into the mapped staging buffer: 80 KiB {r['ns_80KiB']['median'] / 1e3:.2f} µs, 640 KiB {r['ns_640KiB']['median'] / 1e3:.2f} µs ({r['gigabytes_per_s_640KiB']:.0f} GB/s).\n")

# ── 5. Blur ─────────────────────────────────────────────────────────────────────────────────────────────────

begin("blur")

rows = []
for n, r in G0.items():
    if r.get("group") == "blur" and "gtaps_per_s" in r:
        rows.append([r["format"], f"{r['ns_per_tap_per_px']:.4f}", f"{r['gtaps_per_s']:.1f}", f"{r['ns_per_px_pass_overhead']:.3f}", f"{r['fit']['r2']:.4f}",
                     ", ".join(f"{p['taps']} taps {p['ns_per_px']:.3f}" for p in r["points"])])
table(["Format", "ns per tap per px", "G taps/s", "Pass overhead ns per px", "r²", "ns per px by tap count"], rows)
rows = []
for n, r in sorted(G0.items()):
    if r.get("group") == "blur" and "radius" in r:
        rows.append([n.split("/")[1], r["radius"], r["format"], r["fetches_per_pass"], f"{r['ms_per_1080p_layer']:.3f}", f"{slope_p95(r['series']) / 1e6:.3f}"])
table(["Variant", "Radius", "Format", "Fetches per pass", "ms per 1080p layer", "ms (p95)"], rows)

# ── 6. Splats, world ────────────────────────────────────────────────────────────────────────────────────────

begin("splats_world")

r = G0.get("splat/fit")
if r:
    rows = [[p["splats"], p["size_scale"], f"{p['quad_fragments'] / 1e6:.2f}", f"{p['quad_fragments'] / p['splats']:.1f}", f"{p['kept_fragments'] / 1e6:.2f}",
             f"{p['gpu_ns']['median'] / 1e6:.3f}", f"{p['gpu_ns']['p95'] / 1e6:.3f}", f"{p['wall_ns']['median'] / 1e6:.3f}"] for p in r["points"]]
    table(["Splats", "Size scale", "Quad fragments (M)", "Fragments per splat", "Kept fragments (M)", "Pass ms", "p95", "Wall ms"], rows)
    print(f"Fit: {r['ns_per_splat']:.2f} ns per splat + {r['ns_per_quad_fragment']:.4f} ns per quad fragment + {r['constant_ns'] / 1e3:.0f} µs; worst residual {r['worst_relative_residual'] * 100:.1f} %.\n")

rows = []
for n, r in G0.items():
    if r.get("group") == "world_fill":
        rows.append([r["variant"], r["format"], r["lights"], r["comparison_taps_per_fragment"], f"{r['gpx_per_s']:.3f}", f"{1 / slope_p95(r['series']):.3f}", f"{r['ns_per_px']:.3f}", f"{r['ms_per_1080p_layer']:.3f}", f"{r['series']['wall_over_gpu_slope']:.3f}"])
table(["Variant", "Target", "Lights", "Comparison taps per fragment", "Gpx/s", "Gpx/s (p95)", "ns per px", "ms per 1080p layer", "Wall ÷ GPU"], rows)
wf = [r for r in G0.values() if r.get("group") == "world_fill" and r["format"] == REF and r["lights"] >= 2]
if len(wf) >= 4:
    # least squares: ns per px = base + a * lights + b * taps, over the variants the governor's tiers use (2 to 4 lights)
    import itertools
    def lstsq3(rows):
        n = len(rows)
        A = [[r["lights"], r["comparison_taps_per_fragment"], 1.0] for r in rows]
        y = [r["ns_per_px"] for r in rows]
        ata = [[sum(A[k][i] * A[k][j] for k in range(n)) for j in range(3)] for i in range(3)]
        aty = [sum(A[k][i] * y[k] for k in range(n)) for i in range(3)]
        for c in range(3):
            piv = max(range(c, 3), key=lambda r_: abs(ata[r_][c]))
            ata[c], ata[piv] = ata[piv], ata[c]
            aty[c], aty[piv] = aty[piv], aty[c]
            for r_ in range(3):
                if r_ != c:
                    fct = ata[r_][c] / ata[c][c]
                    ata[r_] = [x - fct * z for x, z in zip(ata[r_], ata[c])]
                    aty[r_] -= fct * aty[c]
        return [aty[i] / ata[i][i] for i in range(3)]
    a, b, c = lstsq3(wf)
    worst = max(abs((a * r["lights"] + b * r["comparison_taps_per_fragment"] + c - r["ns_per_px"]) / r["ns_per_px"]) for r in wf)
    print(f"Cost model for the governor's tiers (8-bit target, variants with 2 to 4 lights): ns per shaded pixel = {c:.3f} + {a:.3f} × lights + {b:.3f} × comparison taps (worst residual {worst * 100:.0f} %). "
          "Below two lights the pass is bound by memory, not arithmetic, and the line does not hold.\n")
r = None
if r:
    print(f"Cost model for the governor (8-bit target): ns per shaded pixel = {r['ns_per_px_base']:.3f} + {r['ns_per_px_per_light']:.3f} × lights + {r['ns_per_px_per_comparison_tap']:.3f} × comparison taps "
          f"(worst residual {r['worst_relative_residual'] * 100:.1f} %).\n")
rows = []
for n, r in G0.items():
    if r.get("group") == "world_triangles":
        if "triangles_per_ms" in r:
            extra = ""
            if "levels" in r:
                extra = " Levels: " + "; ".join(f"{l['triangles']:,.0f} triangles, {l['px_per_front_facing_triangle']:.1f} px per front-facing triangle, {l['ns_per_pass'] / 1e6:.3f} ms" for l in r["levels"])
            rows.append([n.split("/")[-1], f"{r['triangles_per_ms']:,.0f}", f"{r['ns_per_triangle']:.2f}", r["note"] + extra])
        else:
            rows.append([n.split("/")[-1], f"{r['hidden_triangles_per_ms']:,.0f} (hidden)", f"{r['ns_per_hidden_triangle']:.2f}", r["note"]])
table(["Test", "Triangles per ms", "ns per triangle", "What"], rows)

# ── 7. User shaders ─────────────────────────────────────────────────────────────────────────────────────────

begin("user")

rows = []
for n, r in G0.items():
    if r.get("group") == "user" and "steps" not in r:
        k = r["expression_kinds"]
        rows.append([r["mix"], r["expressions"], f"{r['ns_per_px']:.3f}", f"{r['ns_per_expression_per_px']:.5f}", f"{r['ms_per_256x256_tile']:.3f}", r["statements"], k["binary"], k["math"], r["measured_tile_px"]])
table(["Mix", "Expressions (naga)", "ns per px", "ns per expression per px", "ms per 256×256 tile", "Statements", "Binary ops", "Math calls", "Tile px measured"], rows)
rows = []
for n, r in G0.items():
    if r.get("group") == "user_slope":
        rows.append([r["mix"], f"{r['ns_per_expression_per_px_marginal']:.5f}", f"{r['ns_per_px_intercept']:.3f}", f"{r['fit']['r2']:.4f}"])
table(["Mix", "Marginal ns per expression per px (1,024–4,096)", "Intercept ns per px", "r²"], rows)
r = G0.get("user/typical/volume_16_steps_4096_expressions")
if r:
    print(f"Volume form, 16 march steps calling the 4,096-expression function: {r['ns_per_px']:.1f} ns per px = {r['ns_per_expression_per_px_per_step']:.5f} ns per expression per px per step.\n")

# ── 8. Pacing ───────────────────────────────────────────────────────────────────────────────────────────────

begin("pacing")

rows = []
for label, g in (("alone", G0), ("1 CPU thread", G1), ("4 CPU threads", G4)):
    for n, r in g.items():
        if r.get("group") == "pacing":
            b, w, p = r["back_to_back"], r["paced_blocking_wait"], r["paced_polling"]
            rows.append([label, "synthetic frame" if r.get("synthetic") else f"{r['layers']} layers of cards", f"{b['gpu_ns']['median'] / 1e6:.3f}", f(b["gt_act_mhz"]["median"], 0),
                         f"{w['gpu_ns']['median'] / 1e6:.3f}", f"{w['gpu_ns']['p95'] / 1e6:.3f}", f(w["gt_act_mhz"]["median"], 0), f"{w['ratio_to_back_to_back']:.2f}×",
                         f"{p['gpu_ns']['median'] / 1e6:.3f}", f"{p['gpu_ns']['p95'] / 1e6:.3f}", f(p["gt_act_mhz"]["median"], 0), f"{p['ratio_to_back_to_back']:.2f}×"])
table(["CPU load", "Frame", "Back to back ms", "GT MHz", "60 Hz, blocking wait ms", "p95", "GT MHz", "Ratio", "60 Hz, polling ms", "p95", "GT MHz", "Ratio"], rows)
r = G0.get("pacing/synthetic_frame")
if r:
    parts = []
    total = 0.0
    def part(label, ns):
        global total
        if ns is not None:
            total += ns
            parts.append(f"{label} {ns / 1e6:.3f}")
    g = fill("grid_opaque"); part("grid", g["ns_per_px"] * 2073600 if g else None)
    g = fill("surface_opaque"); part("opaque surface", g["ns_per_px"] * 2073600 if g else None)
    g = fill("shadow_ring"); part("shadows", g["ns_per_px"] * g["counts"]["shaded_px_per_layer"] if g else None)
    g = fill("rect_rounded_border"); part("cards", g["ns_per_px"] * 2073600 if g else None)
    g = G0.get(f"text/atlas_exact/14ppem/{REF}"); part("text page", g["ns_per_page_layer"] if g else None)
    measured = r["back_to_back"]["gpu_ns"]["median"]
    print(f"Do unit costs add up? The synthetic frame ({r['content']}) is predicted from the unit costs as " + " + ".join(parts) + f" = {total / 1e6:.3f} ms; "
          f"measured back to back: {measured / 1e6:.3f} ms (measured ÷ predicted = {measured / total:.2f}; the measured pass also contains its fixed overhead).\n")

# ── 9. Power sharing ────────────────────────────────────────────────────────────────────────────────────────

begin("power")



def unit_cost(r):
    """A comparable cost (ns per unit) of a result, or None."""
    if r is None:
        return None
    g = r.get("group")
    if g in ("fill", "fill_4k", "world_fill"):
        return r["ns_per_px"]
    if g == "text":
        return r.get("ns_per_page_layer")
    if g == "vertex":
        return r["ns_per_prim"]
    if g == "user" and "steps" not in r:
        return r["ns_per_px"]
    if g == "blur" and "ns_per_blur" in r:
        return r["ns_per_blur"]
    if g == "blur" and "ns_per_tap_per_px" in r:
        return r["ns_per_tap_per_px"]
    if g == "splat" and "ns_per_splat" in r and "series" in r:
        return r["ns_per_splat"]
    if g == "world_triangles" and "ns_per_triangle" in r:
        return r["ns_per_triangle"]
    return None


def mhz_of(r):
    for key in ("series", "series_full"):
        if key in r:
            return gt_mhz(r[key])
    return None


groups = {}
rows = []
picked = [f"fill/rect_solid/{REF}", f"fill/rect_rounded_border/{REF}", f"fill/shadow_ring/{REF}", f"fill/surface_blended/{REF}", f"fill/grid_opaque/{REF}", "fill/rect_solid/rgba16f",
          f"text/atlas_exact/14ppem/{REF}", f"text/curve/14ppem/{REF}", "vertex/rect_inner_root_style", "blur/separable_full_res/radius12/bgra8_unorm", "splat/vertex",
          f"world/fill/4_lights_1_tap/{REF}", "world/triangles/vertex_only", "user/typical/4096_expressions"]
for n in picked:
    c0 = unit_cost(G0.get(n))
    if c0 is None:
        continue
    row = [n, f(mhz_of(G0[n]), 0)]
    for g in (G1, G4, GMEM):
        c = unit_cost(g.get(n))
        row.append(f"{c / c0:.2f}×" if c else "–")
        row.append(f(mhz_of(g[n]), 0) if g.get(n) else "–")
    rows.append(row)
print("Cost of the same work relative to the run without CPU load (above 1 = slower), with the GPU clock read while each test ran. "
      "The last pair is one CPU thread that also walks 16 MiB of memory, i.e. competes for the last-level cache the GPU shares.\n")
table(["Test", "GT MHz alone", "1 thread", "GT MHz", "4 threads", "GT MHz", "1 thread + 16 MiB", "GT MHz"], rows)
for g_name, g in (("1 thread", G1), ("4 threads", G4), ("1 thread + 16 MiB", GMEM)):
    by_group = {}
    for n, r in g.items():
        c, c0 = unit_cost(r), unit_cost(G0.get(n))
        if c and c0 and c0 > 0 and c > 0:
            by_group.setdefault(r.get("group"), []).append(c / c0)
    if by_group:
        parts = [f"{k}: median {statistics.median(v):.2f}× (min {min(v):.2f}, max {max(v):.2f}, n={len(v)})" for k, v in sorted(by_group.items())]
        allv = [x for v in by_group.values() for x in v]
        print(f"- **{g_name}**: all tests median {statistics.median(allv):.2f}×, 10th–90th percentile {sorted(allv)[len(allv) // 10]:.2f}–{sorted(allv)[len(allv) * 9 // 10]:.2f}×. " + "; ".join(parts))
print()
rows = []
for s in SETS:
    if s.get("kind") != "gpu" or s.get("quick") or "compile-cold" in (s.get("batch_file") or ""):
        continue
    mhz = []
    for r in s["results"]:
        for key in ("series", "series_full"):
            if key in r:
                v = gt_mhz(r[key])
                if v:
                    mhz.append(v)
    eb, ea = s["env_before"], s["env_after"]
    temp = lambda e: next((z["temp_c"] for z in e["thermal"] if z["type"] == "x86_pkg_temp"), None)
    rows.append([s.get("batch_file", ""), s["load_threads"], s.get("load_mem_mib_per_thread", 0), f"{s['duration_s']:.0f}", len(s["results"]),
                 f(statistics.median(mhz), 0) if mhz else "–", f(min(mhz), 0) if mhz else "–", f(max(mhz), 0) if mhz else "–",
                 f"{eb['loadavg_1']:.2f} → {ea['loadavg_1']:.2f}", f"{eb['cargo_processes']}+{eb['rustc_processes']} → {ea['cargo_processes']}+{ea['rustc_processes']}",
                 f"{f(temp(eb), 0)} → {f(temp(ea), 0)}", ",".join(eb["cpu"]["governor"]), eb["power"]["ac_online"],
                 f"{f(s.get('gpu_rc6_fraction_before'), 2)} / {f(s.get('gpu_rc6_fraction_after'), 2)}",
                 f"{ea['gt']['throttle'].get('status')}/{ea['gt']['throttle'].get('pl1')}/{ea['gt']['throttle'].get('thermal')}"])
print("Result sets and their environment records:\n")
table(["Batch", "CPU threads", "MiB per thread", "Seconds", "Results", "GT MHz median", "min", "max", "Load avg (1 min) before → after", "cargo+rustc before → after", "Package °C before → after", "Governor", "AC", "GPU idle (RC6) fraction before / after", "GT throttle status/PL1/thermal after"], rows)
for s in SETS:
    if s.get("kind") == "cpu":
        eb, ea = s["env_before"], s["env_after"]
        temp = lambda e: next((z["temp_c"] for z in e["thermal"] if z["type"] == "x86_pkg_temp"), None)
        print(f"- CPU set `{s.get('batch_file', '')}`: {s['duration_s']:.0f} s, {len(s['results'])} results, load average {eb['loadavg_1']:.2f} → {ea['loadavg_1']:.2f}, "
              f"cargo+rustc {eb['cargo_processes']}+{eb['rustc_processes']} → {ea['cargo_processes']}+{ea['rustc_processes']}, package {f(temp(eb), 0)} → {f(temp(ea), 0)} °C, "
              f"governor {','.join(eb['cpu']['governor'])}, AC {eb['power']['ac_online']}")
print()

# ── 10. Text on the CPU ─────────────────────────────────────────────────────────────────────────────────────

begin("cpu_text")

rows = []
for n, r in CPU.items():
    if r.get("group") == "cpu_shape":
        rows.append([r["variant"], r["grain"], f"{r['glyphs_per_call']:.1f}", f"{r['ns_per_glyph']['median']:.0f}", f"{r['ns_per_glyph']['p95']:.0f}", f"{r['ns_per_call']['median'] / 1e3:.2f}", f"{r['ns_per_call']['p95'] / 1e3:.2f}"])
table(["Shaper", "Grain", "Glyphs per call", "ns per glyph", "p95", "µs per call", "p95"], rows)
for n, r in CPU.items():
    if r.get("group") == "cpu_shape_fit":
        print(f"- `{r['variant']}`: {r['ns_per_glyph']:.0f} ns per glyph + {r['ns_per_call'] / 1e3:.2f} µs per call (r² {r['fit']['r2']:.4f})")
print()
rows = []
for n, r in CPU.items():
    if r.get("group") == "cpu_raster" and "ns_per_glyph_outline" in r:
        inst = r.get("ns_hinting_instance_creation")
        rows.append([f"{r['ppem']:.0f}", r["hinting"], f"{r['mean_bitmap_px']:.0f}", f"{r['ns_per_glyph_outline']['median'] / 1e3:.2f}", f"{r['ns_per_glyph_per_bin_mask_only']['median'] / 1e3:.2f}",
                     f"{r['ns_per_glyph_per_bin_four_bins_incl_outline']['median'] / 1e3:.2f}", f"{r['ns_per_glyph_per_bin_four_bins_incl_outline']['p95'] / 1e3:.2f}",
                     f"{r['ns_per_glyph_one_bin_incl_outline']['median'] / 1e3:.2f}", f"{inst['median'] / 1e3:.1f}" if inst else "–"])
print("skrifa outline + zeno coverage mask (µs; the atlas job scales and hints the outline once, then rasterises the bins):\n")
table(["ppem", "Hinting", "Mean bitmap px", "Outline per glyph", "Mask per glyph per bin", "Per glyph per bin, 4 bins incl. outline", "p95", "Per glyph, 1 bin incl. outline", "Hinting instance creation"], rows)
rows = []
for n, r in CPU.items():
    if r.get("group") == "cpu_raster" and "ns_per_glyph_per_bin_four_bins" in r:
        rows.append([f"{r['ppem']:.0f}", r["hinting"], f"{r['ns_per_glyph_per_bin_four_bins']['median'] / 1e3:.2f}", f"{r['ns_per_glyph_per_bin_four_bins']['p95'] / 1e3:.2f}", f"{r['ns_per_glyph_one_bin']['median'] / 1e3:.2f}"])
print("swash scaler + renderer (µs; it scales the outline again for every bin):\n")
table(["ppem", "Hinting", "Per glyph per bin (4 bins)", "p95", "Per glyph, 1 bin"], rows)

# ── 11. Physics ─────────────────────────────────────────────────────────────────────────────────────────────

begin("physics")

rows = []
for (binary, engine, lock, bodies, variant), (x, r) in sorted(PHYS.items(), key=lambda kv: (kv[0][1], kv[0][0], kv[0][2], kv[0][3])):
    if variant != "all_awake":
        continue
    tf = r["build"]["target_features"]
    isa = "AVX-512" if tf["avx512f"] else ("AVX2" if tf["avx2"] else "SSE2")
    rows.append([engine, binary.replace("calibration-physics-", ""), isa, x["solver"], lock, bodies, f"{x['step_us']['mean'] / 1e3:.3f}", f"{x['step_us']['p95'] / 1e3:.3f}", f"{x['step_us']['worst'] / 1e3:.3f}",
                 f"{x['us_per_awake_body_mean']:.2f}", f"{x['contact_pairs_per_body']:.1f}", x["formation_steps"], f"{x['mean_speed_at_end']:.2f}"])
table(["Engine", "Build", "Code", "Solver", "Lock", "Bodies", "Step mean ms", "p95 ms", "Worst ms", "µs per awake body", "Contact pairs per body", "Formation steps", "Mean speed at end"], rows)
rows = []
for (binary, engine, lock, bodies, variant), (x, r) in sorted(PHYS.items()):
    if variant == "spread_no_contacts":
        rows.append([engine, binary.replace("calibration-physics-", ""), lock, bodies, f"{x['step_us']['mean'] / 1e3:.3f}", f"{x['step_us']['p95'] / 1e3:.3f}", f"{x['step_us']['worst'] / 1e3:.3f}",
                     f"{x['us_per_awake_body_mean']:.3f}", x["contact_pairs_active"]])
if rows:
    print("The floor: the same bodies awake on a loose grid, no pull, nothing touching:\n")
    table(["Engine", "Build", "Lock", "Bodies", "Step mean ms", "p95 ms", "Worst ms", "µs per awake body", "Contact pairs"], rows)
rows = []
for (binary, engine, lock, bodies, variant), (x, r) in sorted(PHYS.items()):
    if variant == "drag_through_sleeping_cluster":
        rows.append([engine, binary.replace("calibration-physics-", ""), f"{x['step_us']['mean'] / 1e3:.3f}", f"{x['step_us']['p95'] / 1e3:.3f}", f"{x['step_us']['worst'] / 1e3:.3f}",
                     f"{x['awake_bodies_mean']:.0f}", x["awake_bodies_max"], f"{x['us_per_awake_body_step']:.2f}"])
if rows:
    print("A held card dragged through the settled, sleeping cluster of 1,000 planar cards (sleeping enabled):\n")
    table(["Engine", "Build", "Step mean ms", "p95 ms", "Worst ms", "Awake bodies (mean)", "Awake (max)", "µs per awake body-step"], rows)

# ── 12. Shader compile times ────────────────────────────────────────────────────────────────────────────────

begin("compile")

for b in doc.get("batches", []):
    pc = b.get("pipeline_creation_ms")
    if not pc:
        continue
    cold = (b.get("config") or {}).get("mesa_shader_cache_disable")
    parts = [f"{k}: first {v[0]:.0f} ms, median {statistics.median(v):.1f} ms, max {max(v):.0f} ms over {len(v)}" for k, v in sorted(pc.items())]
    print(f"- `{b['file']}` (driver shader cache disabled: {cold}): " + "; ".join(parts))
print()
rows = []
for s in SETS:
    if s.get("kind") != "gpu":
        continue
    for r in s["results"]:
        if r.get("group") == "user" and "cpu_ms" in r and "naga_parse_and_validate" in r["cpu_ms"]:
            c = r["cpu_ms"]
            rows.append([s.get("batch_file", ""), r["mix"], r["expressions"], f"{c['naga_parse_and_validate']:.1f}", f"{c['naga_spirv']:.1f}", f"{c['vk_create_modules_and_pipeline']:.0f}"])
if rows:
    table(["Batch", "Mix", "Expressions", "naga parse + validate ms", "naga SPIR-V ms", "vkCreateGraphicsPipelines ms"], rows)

# ── 13. Submission cost ─────────────────────────────────────────────────────────────────────────────────────

begin("submit")

subs = []
for r in G0.values():
    for key in ("series", "series_full"):
        if key in r:
            for p in r[key]["points"]:
                subs.append(p["submit_ns"]["median"])
if subs:
    subs.sort()
    print(f"`vkQueueSubmit` CPU time over {len(subs)} data points (median of each): median {statistics.median(subs) / 1e3:.1f} µs, 10th–90th percentile {subs[len(subs) // 10] / 1e3:.1f}–{subs[len(subs) * 9 // 10] / 1e3:.1f} µs.\n")
    dist = sorted(r[key]["fit_gpu_ns_per_unit"]["slope"] / r[key]["fit_gpu_min_ns_per_unit"]["slope"] for r in G0.values() for key in ("series", "series_full")
                  if key in r and r[key].get("fit_gpu_min_ns_per_unit") and r[key]["fit_gpu_min_ns_per_unit"]["slope"] > 0)
    if dist:
        print(f"Median slope ÷ slope through the fastest repetitions, over {len(dist)} sweeps: median {statistics.median(dist):.3f}, 10th–90th percentile {dist[len(dist) // 10]:.3f}–{dist[len(dist) * 9 // 10]:.3f} "
              "(how much disturbance by other GPU clients and clock dips the medians carry).\n")
    ratios = sorted(r[key]["wall_over_gpu_slope"] for r in G0.values() for key in ("series", "series_full") if key in r)
    print(f"Wall-clock slope ÷ timestamp slope over {len(ratios)} sweeps: median {statistics.median(ratios):.3f}, 10th–90th percentile {ratios[len(ratios) // 10]:.3f}–{ratios[len(ratios) * 9 // 10]:.3f}.\n")

# ── 14. The design's frame estimates (04d §1–4) recomputed with measured unit costs ─────────────────────────

begin("estimates")



def rate(name, fmt=REF):
    r = fill(name, fmt)
    return gpx(r)[0] if r else None


def text_rate(mode, ppem=14):
    r = G0.get(f"text/{mode}/{ppem}ppem/{REF}")
    return r["gpx_per_s_quad_fragment_only"] if r else None


M = {
    "grid": rate("grid_opaque"),
    "rect": rate("rect_rounded_border"),
    "shadow": rate("shadow_ring"),
    "atlas": text_rate("atlas_exact"),
    "ladder": text_rate("atlas_ladder"),
    "surface_opaque": rate("surface_opaque"),
    "surface_blended": rate("surface_blended"),
    "surface_half": rate("surface_half_res_magnified_blended"),
    "edge": rate("edge"),
    "curve": text_rate("curve"),
}
v = G0.get("vertex/rect_inner_root_style")
M["prims_per_ms"] = v["prims_per_ms"] if v else None
v = G0.get("mdi/subdraw_count_sweep_64000_prims")
M["subdraw_us"] = max(v["ns_per_subdraw"], 0.0) / 1e3 if v else None
v = G0.get(f"world/fill/4_lights_2_shadowed_1_tap_each/{REF}")
M["world"] = v["gpx_per_s"] if v else None
v = G0.get("world/triangles/visible_tessellation_sweep")
M["tri_per_ms"] = v["triangles_per_ms"] if v else None
v = G0.get("splat/fit")
M["splat_per_ms"] = v["splats_per_ms"] if v else None
M["splat_frag"] = v["g_quad_fragments_per_s"] if v else None
v = G0.get("blur/separable_full_res/radius12/bgra8_unorm")
M["blur12_ms_per_mpx"] = v["ms_per_1080p_layer"] / 2.0736 if v else None


def ms(kind, qty):
    """Milliseconds for `qty` (Mpx, or count) of `kind` at the measured rate."""
    if kind in ("grid", "rect", "shadow", "atlas", "ladder", "surface_opaque", "surface_blended", "surface_half", "edge", "curve", "world", "splat_frag"):
        return None if not M.get(kind) else qty / M[kind]  # Mpx / (Gpx/s) = ms
    if kind == "prims":
        return None if not M["prims_per_ms"] else qty / M["prims_per_ms"]
    if kind == "subdraws":
        return None if M["subdraw_us"] is None else qty * M["subdraw_us"] / 1e3
    if kind == "tri":
        return None if not M["tri_per_ms"] else qty / M["tri_per_ms"]
    if kind == "splats":
        return None if not M["splat_per_ms"] else qty / M["splat_per_ms"]
    if kind == "blur12":
        return None if not M["blur12_ms_per_mpx"] else qty * M["blur12_ms_per_mpx"]
    return None


# (workload, design total ms, [(item, kind, quantity, design ms)]) — quantities and design times as written in 04d.
WORKLOADS = [
    ("H1 overview frame (04d §1.1)", 2.8, [("grid", "grid", 2.07, 0.69), ("card frames", "rect", 0.83, 0.55), ("labels (atlas)", "atlas", 0.4, 0.16), ("arrows", "edge", 0.9, 0.60),
                                            ("vertex work, 20 k prims", "prims", 20000, 0.27), ("1,000 sub-draws", "subdraws", 1000, 0.5)]),
    ("H1 working zoom (04d §1.2)", 2.6, [("grid", "grid", 2.07, 0.69), ("cards and field boxes", "rect", 1.15, 0.77), ("shadows, ring only", "shadow", 0.55, 0.69), ("5,550 glyphs (ladder)", "ladder", 0.25, 0.10),
                                          ("visible arrows", "edge", 0.27, 0.18), ("vertices (≈ 8,250 prims)", "prims", 8250, 0.11), ("sub-draws (≈ 80)", "subdraws", 80, 0.04)]),
    ("H2 flying frame, tier 2 (04d §2.1)", 9.3, [("260 k triangles", "tri", 260000, 1.7), ("1.42 Mpx shaded", "world", 1.42, 2.0), ("150 k splats, vertex", "splats", 150000, 1.2), ("3 M splat fragments", "splat_frag", 3.0, 1.2),
                                                  ("WorldBlit", "surface_opaque", 2.07, 0.83), ("face boxes", "rect", 0.98, 0.65), ("8 k face glyphs (ladder)", "ladder", 0.48, 0.19), ("OverBlit", "surface_half", 2.07, 1.04),
                                                  ("HUD and vertices (≈ 30 k prims)", "prims", 30000, 0.4)]),
    ("H3 pan, overview (04d §3)", 2.1, [("grid", "grid", 2.07, 0.69), ("frames", "rect", 0.83, 0.55), ("labels", "atlas", 0.4, 0.16), ("vertices (≈ 17 k prims)", "prims", 17000, 0.23), ("sub-draws", "subdraws", 1000, 0.5)]),
    ("H3 pan, text-dense (04d §3)", 3.2, [("grid", "grid", 2.07, 0.69), ("boxes", "rect", 1.58, 1.05), ("shadows", "shadow", 0.84, 1.05), ("11,000 glyphs (exact)", "atlas", 0.33, 0.13), ("vertices and sub-draws (≈ 15 k prims)", "prims", 15000, 0.24)]),
    ("Daily pan on the 1080p output (04d §4.2)", 4.3, [("grid", "grid", 2.07, 0.69), ("item boxes", "rect", 1.55, 1.03), ("shadows", "shadow", 0.5, 0.63), ("browser", "surface_opaque", 1.15, 0.46),
                                                        ("translucent terminal", "surface_blended", 0.48, 0.24), ("its backdrop blur (≈ 0.48 Mpx, radius 12)", "blur12", 0.48, 0.4), ("15,000 glyphs", "atlas", 1.5, 0.6),
                                                        ("vertices (20 k prims)", "prims", 20000, 0.27)]),
    ("Stress, 32,768 proxies (04d §4.1)", 2.5, [("32,768 prims", "prims", 32768, 0.44), ("fill", "rect", 2.07, 1.4), ("grid", "grid", 2.07, 0.69)]),
    ("Stress, 3,700 labelled items (04d §4.1)", 5.3, [("3,700 sub-draws", "subdraws", 3700, 1.85), ("frames", "rect", 2.07, 1.4), ("labels", "atlas", 1.25, 0.5), ("vertices (≈ 67 k prims)", "prims", 67000, 0.9), ("grid", "grid", 2.07, 0.69)]),
]
summary_rows = []
for name, design_total, items in WORKLOADS:
    rows = []
    total = 0.0
    ok = True
    for label, kind, qty, design_ms in items:
        m = ms(kind, qty)
        if m is None:
            ok = False
            rows.append([label, f"{qty:,}", f"{design_ms:.2f}", "–"])
        else:
            total += m
            rows.append([label, f"{qty:,}", f"{design_ms:.2f}", f"{m:.3f}"])
    if not ok:
        continue
    rows.append(["**total**", "", f"**{design_total:.1f}**", f"**{total:.2f}**"])
    print(f"**{name}** — design {design_total:.1f} ms, with measured unit costs {total:.2f} ms ({design_total / total:.1f}× lower)\n")
    table(["Item", "Quantity (Mpx or count)", "Design ms", "Measured-cost ms"], rows)
    summary_rows.append([name, f"{design_total:.1f}", f"{total:.2f}", f"{design_total / total:.1f}×"])
if summary_rows:
    print("Summary (GPU time per frame at the GPU clock of a back-to-back run; see the pacing section for 60 Hz):\n")
    table(["Workload", "Design estimate ms", "With measured unit costs ms", "Design ÷ measured"], summary_rows)


# ── 15. Platform facts ──────────────────────────────────────────────────────────────────────────────────────

begin("platform")
P = doc.get("platform") or {}
if P:
    d = P["device"]
    ft, lim, ext = P["features"], P["limits"], P["extensions"]
    yes = lambda b: "yes" if b else "no"
    rows = [
        ["Device", f"{d['name']} ({d['vendor_id']}:{d['device_id']}, {d['type']})"],
        ["Driver", f"{d['driver_name']}, {d['driver_info']} ({d['driver_id']}), conformance {d['conformance_version']}"],
        ["Vulkan version (device / loader)", f"{d['api_version']} / {P['instance_version']}"],
        ["Queue families", "; ".join(f"#{q['index']}: {q['flags']}, {q['queue_count']} queue(s), timestampValidBits {q['timestamp_valid_bits']}" for q in P["queue_families"])],
        ["Global priorities offered per family", "; ".join(", ".join(x) if x else "none" for x in P["queue_family_global_priorities"])],
        ["Timestamp queries", f"period {P['timestamps']['timestamp_period_ns']:.3f} ns, {P['timestamps']['graphics_family_valid_bits']} valid bits (wraps every {P['timestamps']['wrap_seconds']:.0f} s), timestampComputeAndGraphics {yes(P['timestamps']['timestamp_compute_and_graphics'])}"],
        ["Descriptor indexing", f"descriptorIndexing {yes(ft['descriptor_indexing'])}; runtime arrays {yes(ft['runtime_descriptor_array'])}; partially bound {yes(ft['descriptor_binding_partially_bound'])}; "
                                f"update-after-bind: sampled images {yes(ft['descriptor_binding_sampled_image_update_after_bind'])}, storage buffers {yes(ft['descriptor_binding_storage_buffer_update_after_bind'])}, uniform buffers {yes(ft['descriptor_binding_uniform_buffer_update_after_bind'])}; "
                                f"non-uniform indexing: sampled images {yes(ft['shader_sampled_image_array_non_uniform_indexing'])}, storage buffers {yes(ft['shader_storage_buffer_array_non_uniform_indexing'])}"],
        ["Update-after-bind limits", f"sampled images per stage {lim['max_per_stage_descriptor_update_after_bind_sampled_images']:,}, per set {lim['max_descriptor_set_update_after_bind_sampled_images']:,}; "
                                     f"storage buffers per stage {lim['max_per_stage_descriptor_update_after_bind_storage_buffers']:,}; descriptors in all pools {lim['max_update_after_bind_descriptors_in_all_pools']:,}"],
        ["Multi-draw indirect, draw parameters", f"multiDrawIndirect {yes(ft['multi_draw_indirect'])}; drawIndirectFirstInstance {yes(ft['draw_indirect_first_instance'])}; shaderDrawParameters {yes(ft['shader_draw_parameters'])}; "
                                                 f"drawIndirectCount {yes(ft['draw_indirect_count'])}; maxDrawIndirectCount {lim['max_draw_indirect_count']:,}"],
        ["Buffers", f"maxStorageBufferRange {lim['max_storage_buffer_range']:,}; maxUniformBufferRange {lim['max_uniform_buffer_range']:,}; maxBufferSize {lim['max_buffer_size']:,}; "
                    f"min storage-buffer offset alignment {lim['min_storage_buffer_offset_alignment']}; storage buffers per stage {lim['max_per_stage_descriptor_storage_buffers']:,}"],
        ["dmabuf", f"VK_EXT_image_drm_format_modifier {yes(ext['VK_EXT_image_drm_format_modifier']['present'])}; VK_EXT_external_memory_dma_buf {yes(ext['VK_EXT_external_memory_dma_buf']['present'])}; "
                   f"VK_KHR_external_memory_fd {yes(ext['VK_KHR_external_memory_fd']['present'])}; VK_EXT_queue_family_foreign {yes(ext['VK_EXT_queue_family_foreign']['present'])}; VK_EXT_physical_device_drm {yes(ext['VK_EXT_physical_device_drm']['present'])}"],
        ["Sync files", f"semaphore SYNC_FD: export {yes(P['external_semaphore']['SYNC_FD']['exportable'])}, import {yes(P['external_semaphore']['SYNC_FD']['importable'])}; "
                       f"fence SYNC_FD: export {yes(P['external_fence']['SYNC_FD']['exportable'])}, import {yes(P['external_fence']['SYNC_FD']['importable'])}; "
                       f"VK_KHR_external_semaphore_fd {yes(ext['VK_KHR_external_semaphore_fd']['present'])}; VK_KHR_external_fence_fd {yes(ext['VK_KHR_external_fence_fd']['present'])}"],
        ["VK_KHR_global_priority", f"{yes(ext['VK_KHR_global_priority']['present'])} (query feature: {ft['global_priority_query']})"],
        ["Host image copy", f"VK_EXT_host_image_copy {yes(ext['VK_EXT_host_image_copy']['present'])}; feature hostImageCopy: {ft['host_image_copy']}"],
        ["Other", f"dynamic rendering {yes(ft['dynamic_rendering'])}; synchronization2 {yes(ft['synchronization2'])}; timeline semaphores {yes(ft['timeline_semaphore'])}; sampler YCbCr conversion {yes(ft['sampler_ycbcr_conversion'])}; "
                  f"dual-source blend {yes(ft['dual_src_blend'])}; max anisotropy {lim['max_sampler_anisotropy']}; max 2D image {lim['max_image_dimension_2d']:,}; "
                  f"VK_EXT_external_memory_host {yes(ext['VK_EXT_external_memory_host']['present'])}; VK_KHR_present_wait {yes(ext['VK_KHR_present_wait']['present'])}; VK_EXT_multi_draw {yes(ext['VK_EXT_multi_draw']['present'])}; "
                  f"VK_EXT_graphics_pipeline_library {yes(ext['VK_EXT_graphics_pipeline_library']['present'])}; VK_EXT_shader_object {yes(ext['VK_EXT_shader_object']['present'])}; device extensions in total {P['device_extension_count']}"],
        ["Memory", "; ".join(f"heap {i}: {h['size_mib']:,} MiB {h['flags']}" for i, h in enumerate(P["memory"]["heaps"])) + "; types: " + "; ".join(t["flags"] for t in P["memory"]["types"])],
    ]
    table(["Fact", "What the device reports"], rows)
    rows = []
    for fmt, mods in P["drm_format_modifiers"].items():
        rows.append([fmt, ", ".join(f"{m['name']}{'' if m['colour_attachment_blend'] else ' (no blend)'}{'' if m['sampled_linear_filter'] else ' (no linear filter)'}" for m in mods) or "none"])
    print("DRM format modifiers per format (all listed ones can be rendered to with blending and sampled with linear filtering unless noted):\n")
    table(["Format", "Modifiers"], rows)

# ── output ──────────────────────────────────────────────────────────────────────────────────────────────────

sys.stdout = sys.__stdout__
template = None
if "--template" in sys.argv:
    template = open(sys.argv[sys.argv.index("--template") + 1]).read()
if template is None:
    for name, buf in SECTIONS.items():
        print(f"<!-- section: {name} -->\n")
        print(buf.getvalue())
else:
    if "{{TODO" in template:
        sys.exit("the template still has unfilled {{TODO-...}} placeholders")
    out = []
    for line in template.splitlines():
        t = line.strip()
        if t.startswith("{{section:") and t.endswith("}}"):
            name = t[len("{{section:"):-2]
            if name not in SECTIONS:
                sys.exit(f"template names an unknown section: {name}")
            out.append(SECTIONS[name].getvalue().rstrip())
        else:
            out.append(line)
    print("\n".join(out))
