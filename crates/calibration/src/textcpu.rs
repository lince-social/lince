//! Text on the CPU with the pinned stack: shaping cost per glyph (HarfRust directly, and Parley's layout on
//! top of it), and glyph raster cost per glyph per sub-pixel bin at 12, 16 and 20 pixels per em, hinted and
//! unhinted, with both rasterisers the stack offers (skrifa outline + zeno mask; swash scaler + renderer).
//! Also runs the rigid-body binaries.

use crate::font::{Bitmap, CORPUS, FontData, Hint, SkrifaZeno, SwashRaster};
use crate::report::Cfg;
use crate::stats::{fit_line, summarize};
use serde_json::{Value, json};
use std::hint::black_box;
use std::time::Instant;

/// Time `f` repeatedly: the inner count is chosen so that one sample takes about 5 ms; returns nanoseconds
/// per call of `f` for each sample.
fn bench(cfg: &Cfg, mut f: impl FnMut()) -> Vec<f64> {
    let mut inner = 1u64;
    loop {
        let t0 = Instant::now();
        for _ in 0..inner {
            f();
        }
        let dt = t0.elapsed().as_nanos() as f64;
        if dt >= 2e6 || inner >= 1 << 22 {
            inner = ((inner as f64) * (5e6 / dt.max(1.0))).ceil().max(1.0) as u64;
            break;
        }
        inner *= 4;
    }
    let mut out = Vec::with_capacity(cfg.reps);
    for i in 0..cfg.warmup + cfg.reps {
        let t0 = Instant::now();
        for _ in 0..inner {
            f();
        }
        let dt = t0.elapsed().as_nanos() as f64 / inner as f64;
        if i >= cfg.warmup {
            out.push(dt);
        }
    }
    out
}

/// Split the corpus into chunks of about `target` characters at word boundaries.
fn chunks(target: usize) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = CORPUS.as_bytes();
    while start < bytes.len() {
        let mut end = (start + target).min(bytes.len());
        while end < bytes.len() && bytes[end] != b' ' {
            end += 1;
        }
        let piece = CORPUS[start..end].trim();
        if !piece.is_empty() {
            out.push(piece);
        }
        start = end + 1;
    }
    out
}

fn shaping(cfg: &Cfg, font: &FontData, out: &mut Vec<Value>) {
    let fref = harfrust::FontRef::new(&font.bytes).expect("font");
    let data = harfrust::ShaperData::new(&fref);
    let shaper = data.shaper(&fref).instance(None).build();
    let plan = harfrust::ShapePlan::new(&shaper, harfrust::Direction::LeftToRight, Some(harfrust::script::LATIN), None, &[]);

    // (label, chunk length in characters): a word, a title, a line, a paragraph, the whole corpus.
    let grains: [(&str, usize); 5] = [("word", 1), ("title_20_chars", 20), ("line_80_chars", 80), ("paragraph_1000_chars", 1000), ("corpus", usize::MAX / 2)];
    for (variant, use_plan) in [("harfrust", false), ("harfrust_cached_plan", true)] {
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for (label, len) in grains {
            let name = format!("cpu/shape/{variant}/{label}");
            if !cfg.wants(&name) {
                continue;
            }
            let pieces = chunks(len);
            let mut buffer = Some(harfrust::UnicodeBuffer::new());
            let mut glyphs = 0usize;
            // One call of the closure shapes every piece once.
            let mut pass = || {
                let mut n = 0;
                for piece in &pieces {
                    let mut b = buffer.take().unwrap();
                    b.push_str(piece);
                    b.set_direction(harfrust::Direction::LeftToRight);
                    b.set_script(harfrust::script::LATIN);
                    let options = if use_plan { harfrust::ShapeOptions::new().plan(Some(&plan)) } else { harfrust::ShapeOptions::new() };
                    let shaped = shaper.shape(b, options);
                    n += shaped.glyph_infos().len();
                    black_box(shaped.glyph_positions().len());
                    buffer = Some(shaped.clear());
                }
                glyphs = n;
            };
            pass();
            let samples = bench(cfg, &mut pass);
            let s = summarize(&samples);
            let calls = pieces.len() as f64;
            let per_call = s.median / calls;
            let glyphs_per_call = glyphs as f64 / calls;
            xs.push(glyphs_per_call);
            ys.push(per_call);
            println!(
                "  {name:<52} {:8.1} ns per glyph (p95 {:8.1}); {:8.2} us per call of {:6.1} glyphs",
                s.median / glyphs as f64, s.p95 / glyphs as f64, per_call / 1e3, glyphs_per_call
            );
            out.push(json!({
                "name": name, "group": "cpu_shape", "variant": variant, "grain": label,
                "calls": calls, "glyphs": glyphs, "glyphs_per_call": glyphs_per_call,
                "ns_per_glyph": { "median": s.median / glyphs as f64, "p95": s.p95 / glyphs as f64, "min": s.min / glyphs as f64 },
                "ns_per_call": { "median": per_call, "p95": s.p95 / calls },
                "samples_ns_per_pass": samples,
            }));
        }
        if xs.len() >= 3 {
            let fit = fit_line(&xs, &ys);
            println!("  cpu/shape/{variant}/fit                              {:.1} ns per glyph + {:.2} us per call (r2 {:.4})", fit.slope, fit.intercept / 1e3, fit.r2);
            out.push(json!({
                "name": format!("cpu/shape/{variant}/fit"), "group": "cpu_shape_fit", "variant": variant,
                "note": "least squares over the grains: time per call = per_call + per_glyph * glyphs",
                "ns_per_glyph": fit.slope, "ns_per_call": fit.intercept, "fit": fit.to_json(),
            }));
        }
    }

    // Parley: itemise + shape + line breaking + alignment, as the paragraph and editor layer will use it.
    use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
    use parley::{Alignment, AlignmentOptions, FontContext, FontFamily, Layout, LayoutContext, PositionedLayoutItem, StyleProperty};
    let mut fcx = FontContext { collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }), source_cache: SourceCache::default() };
    let registered = fcx.collection.register_fonts(Blob::new(std::sync::Arc::new(font.bytes.clone())), None);
    let family = registered.first().and_then(|(id, _)| fcx.collection.family_name(*id).map(|s| s.to_string())).unwrap_or_else(|| "Lato".to_string());
    let mut lcx: LayoutContext<[u8; 4]> = LayoutContext::new();
    for (label, len) in [("title_20_chars", 20usize), ("line_80_chars", 80), ("paragraph_1000_chars", 1000)] {
        let name = format!("cpu/shape/parley_layout/{label}");
        if !cfg.wants(&name) {
            continue;
        }
        let pieces = chunks(len);
        let mut layout: Layout<[u8; 4]> = Layout::new();
        let mut pass = |build_only: bool| {
            let (mut g, mut l) = (0, 0);
            for piece in &pieces {
                let mut builder = lcx.ranged_builder(&mut fcx, piece, 1.0, true);
                builder.push_default(StyleProperty::FontFamily(FontFamily::Source(std::borrow::Cow::Borrowed(family.as_str()))));
                builder.push_default(StyleProperty::FontSize(14.0));
                builder.build_into(&mut layout, piece);
                if !build_only {
                    layout.break_all_lines(Some(480.0));
                    layout.align(Alignment::Start, AlignmentOptions::default());
                    l += layout.len();
                    for line in layout.lines() {
                        for item in line.items() {
                            if let PositionedLayoutItem::GlyphRun(run) = item {
                                g += run.glyphs().count();
                            }
                        }
                    }
                } else {
                    black_box(layout.is_empty());
                }
            }
            (g, l)
        };
        let (glyphs, lines) = pass(false);
        let full = bench(cfg, || {
            black_box(pass(false));
        });
        let build = bench(cfg, || {
            black_box(pass(true));
        });
        let (s, b) = (summarize(&full), summarize(&build));
        let calls = pieces.len() as f64;
        println!(
            "  {name:<52} {:8.1} ns per glyph (p95 {:8.1}); {:8.2} us per layout of {:6.1} glyphs; build only {:8.1} ns per glyph; {} lines",
            s.median / glyphs as f64, s.p95 / glyphs as f64, s.median / calls / 1e3, glyphs as f64 / calls, b.median / glyphs as f64, lines
        );
        out.push(json!({
            "name": name, "group": "cpu_shape", "variant": "parley_layout", "grain": label,
            "note": "RangedBuilder::build_into + break_all_lines(480) + align, 14 px, one family; glyph iteration included",
            "calls": calls, "glyphs": glyphs, "glyphs_per_call": glyphs as f64 / calls, "lines": lines,
            "ns_per_glyph": { "median": s.median / glyphs as f64, "p95": s.p95 / glyphs as f64 },
            "ns_per_call": { "median": s.median / calls, "p95": s.p95 / calls },
            "ns_per_glyph_build_only": { "median": b.median / glyphs as f64, "p95": b.p95 / glyphs as f64 },
            "samples_ns_per_pass": full,
        }));
    }
}

fn raster(cfg: &Cfg, font: &FontData, out: &mut Vec<Value>) {
    let fref = font.font();
    // The distinct glyphs of the corpus that have an outline.
    let mut gids: Vec<u32> = crate::font::shape(font, CORPUS).iter().map(|g| g.gid).collect();
    gids.sort_unstable();
    gids.dedup();
    {
        let mut probe = SkrifaZeno::new(&fref, 16.0, Hint::None);
        gids.retain(|g| probe.outline(*g));
    }
    let n = gids.len() as f64;
    let mut bm = Bitmap::default();
    for ppem in [12.0f32, 16.0, 20.0] {
        let p = ppem as u32;
        for hint in [Hint::None, Hint::Full, Hint::Vertical] {
            let base = format!("cpu/raster/skrifa_zeno/{}ppem/{}", p, hint.label());
            if !cfg.wants(&base) {
                continue;
            }
            let mut r = SkrifaZeno::new(&fref, ppem, hint);
            // Outline scaling (and hinting) alone.
            let outline = bench(cfg, || {
                for &g in &gids {
                    black_box(r.outline(g));
                }
            });
            // Coverage mask alone, from outlines prepared once: one bin, then each of four bins.
            let paths: Vec<Vec<zeno::Command>> = gids.iter().map(|&g| { r.outline(g); r.path.clone() }).collect();
            let mut area = 0u64;
            for path in &paths {
                r.path.clone_from(path);
                r.raster(0.0, &mut bm);
                area += (bm.width * bm.height) as u64;
            }
            let mask_one = bench(cfg, || {
                for path in &paths {
                    r.path.clone_from(path);
                    r.raster(0.0, &mut bm);
                    black_box(bm.data.len());
                }
            });
            let mask_four = bench(cfg, || {
                for path in &paths {
                    r.path.clone_from(path);
                    for bin in 0..4 {
                        r.raster(bin as f32 * 0.25, &mut bm);
                        black_box(bm.data.len());
                    }
                }
            });
            // As the atlas job does it: one outline, then the bins.
            let exact_set = bench(cfg, || {
                for &g in &gids {
                    if r.outline(g) {
                        for bin in 0..4 {
                            r.raster(bin as f32 * 0.25, &mut bm);
                            black_box(bm.data.len());
                        }
                    }
                }
            });
            let one_bin = bench(cfg, || {
                for &g in &gids {
                    if r.outline(g) {
                        r.raster(0.0, &mut bm);
                        black_box(bm.data.len());
                    }
                }
            });
            // One-off cost of a hinting instance for this (font, size).
            let instance = if hint != Hint::None {
                Some(summarize(&bench(cfg, || {
                    black_box(SkrifaZeno::new(&fref, ppem, hint).path.capacity());
                })))
            } else {
                None
            };
            let (o, m1, m4, e, b1) = (summarize(&outline), summarize(&mask_one), summarize(&mask_four), summarize(&exact_set), summarize(&one_bin));
            println!(
                "  {base:<52} outline {:6.2} us/glyph | mask {:6.2} us/glyph/bin | 4 bins incl. outline {:6.2} us/glyph/bin (p95 {:6.2}) | 1 bin incl. outline {:6.2} us/glyph | mean bitmap {:.0} px",
                o.median / n / 1e3, m4.median / n / 4.0 / 1e3, e.median / n / 4.0 / 1e3, e.p95 / n / 4.0 / 1e3, b1.median / n / 1e3, area as f64 / n
            );
            out.push(json!({
                "name": base, "group": "cpu_raster", "rasteriser": "skrifa outline + zeno mask", "ppem": ppem, "hinting": hint.label(), "glyphs": n,
                "mean_bitmap_px": area as f64 / n,
                "ns_per_glyph_outline": { "median": o.median / n, "p95": o.p95 / n },
                "ns_per_glyph_per_bin_mask_only": { "median": m4.median / n / 4.0, "p95": m4.p95 / n / 4.0 },
                "ns_per_glyph_mask_only_bin0": { "median": m1.median / n, "p95": m1.p95 / n },
                "ns_per_glyph_per_bin_four_bins_incl_outline": { "median": e.median / n / 4.0, "p95": e.p95 / n / 4.0 },
                "ns_per_glyph_one_bin_incl_outline": { "median": b1.median / n, "p95": b1.p95 / n },
                "ns_hinting_instance_creation": instance.map(|s| s.to_json()),
            }));
        }
        for hint in [false, true] {
            let base = format!("cpu/raster/swash/{}ppem/{}", p, if hint { "hinted" } else { "unhinted" });
            if !cfg.wants(&base) {
                continue;
            }
            let mut ctx = swash::scale::ScaleContext::new();
            let sfont = swash::FontRef::from_index(&font.bytes, 0).expect("swash font");
            let mut r = SwashRaster::new(&mut ctx, sfont, ppem, hint);
            let one_bin = bench(cfg, || {
                for &g in &gids {
                    black_box(r.raster(g, 0.0, &mut bm));
                }
            });
            let four = bench(cfg, || {
                for &g in &gids {
                    for bin in 0..4 {
                        black_box(r.raster(g, bin as f32 * 0.25, &mut bm));
                    }
                }
            });
            let (b1, f4) = (summarize(&one_bin), summarize(&four));
            println!(
                "  {base:<52} {:6.2} us/glyph/bin over 4 bins (p95 {:6.2}); 1 bin {:6.2} us/glyph   (swash scales the outline for every bin)",
                f4.median / n / 4.0 / 1e3, f4.p95 / n / 4.0 / 1e3, b1.median / n / 1e3
            );
            out.push(json!({
                "name": base, "group": "cpu_raster", "rasteriser": "swash scaler + render", "ppem": ppem, "hinting": if hint { "hinted" } else { "unhinted" }, "glyphs": n,
                "ns_per_glyph_per_bin_four_bins": { "median": f4.median / n / 4.0, "p95": f4.p95 / n / 4.0 },
                "ns_per_glyph_one_bin": { "median": b1.median / n, "p95": b1.p95 / n },
            }));
        }
    }
}

/// Run every `calibration-physics-*` binary found next to this one (or in `--physics-bins`) and collect its JSON.
fn physics(cfg: &Cfg, out: &mut Vec<Value>) {
    let dir = cfg
        .physics_bin_dir
        .clone()
        .or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())))
        .unwrap_or_else(|| ".".into());
    let mut bins: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).map(|n| n.starts_with("calibration-physics") && !n.ends_with(".d")).unwrap_or(false)).collect())
        .unwrap_or_default();
    bins.sort();
    if bins.is_empty() {
        println!("  physics: no calibration-physics binaries in {} (build them with scripts/build.sh physics)", dir.display());
        out.push(json!({ "name": "physics", "group": "physics", "error": format!("no calibration-physics binaries in {}", dir.display()) }));
        return;
    }
    for bin in bins {
        let label = bin.file_name().unwrap().to_string_lossy().into_owned();
        if !cfg.wants(&format!("physics/{label}")) {
            continue;
        }
        println!("  physics: running {label}");
        let mut cmd = std::process::Command::new(&bin);
        if cfg.quick {
            cmd.arg("--quick");
        }
        if let Some(only) = &cfg.physics_only {
            cmd.arg("--only").arg(only);
        }
        match cmd.stderr(std::process::Stdio::inherit()).output() {
            Ok(o) if o.status.success() => match serde_json::from_slice::<Value>(&o.stdout) {
                Ok(mut v) => {
                    v["name"] = json!(format!("physics/{label}"));
                    v["group"] = json!("physics");
                    v["binary"] = json!(label);
                    out.push(v);
                }
                Err(e) => out.push(json!({ "name": format!("physics/{label}"), "group": "physics", "error": format!("unparsable output: {e}") })),
            },
            Ok(o) => out.push(json!({ "name": format!("physics/{label}"), "group": "physics", "error": format!("exit status {}", o.status) })),
            Err(e) => out.push(json!({ "name": format!("physics/{label}"), "group": "physics", "error": format!("cannot run: {e}") })),
        }
    }
}

/// `with_physics`: the rigid-body binaries run only in the first repeat (they repeat inside themselves).
pub fn run_all(cfg: &Cfg, out: &mut Vec<Value>, with_physics: bool) {
    let (shape, rast) = (cfg.wants_group("cpu/shape"), cfg.wants_group("cpu/raster"));
    if shape || rast {
        match FontData::load(&cfg.font_path) {
            Ok(font) => {
                if shape {
                    shaping(cfg, &font, out);
                }
                if rast {
                    raster(cfg, &font, out);
                }
            }
            Err(e) => eprintln!("text benchmarks skipped: {e}"),
        }
    }
    if with_physics && cfg.wants_group("physics") {
        physics(cfg, out);
    }
}
