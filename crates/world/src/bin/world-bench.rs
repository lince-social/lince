//! Measurements of the world's jobs on the H2 fixture (`04d` §2): the world list (target ≤ 60 µs for
//! 10,000 spheres, C9.2), the splat cut and sort (1.5–2.3 ms for 150,000 splats of a 1.5-million
//! cloud on one worker, `04d` §2.1), terrain tiles, model import with detail chains, the cloud's
//! import, and the camera's slide. Single-threaded, as a job on one worker lane.
//!
//!   world-bench [--quick] [--json]
//!
//! Built only with `--features measure`.

use lince_world::collide::CAMERA_RADIUS;
use lince_world::cull::{Culled, Scratch, cull_view};
use lince_world::fixture::{H2Options, grove, h2};
use lince_world::math::{DVec3, Quat, Rng, Vec3};
use lince_world::mesh::Meshes;
use lince_world::model::ModelAsset;
use lince_world::splat::build::{BuildOptions, build};
use lince_world::splat::cut::{CutParams, SortTrigger, cut};
use lince_world::splat::sort::{SortScratch, sort};
use lince_world::terrain::build_tile;
use lince_world::world::{Material, Object, ObjectKind, Pose, World};
use std::time::Instant;

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * p).round() as usize]
}

struct Stats {
    median: f64,
    p95: f64,
    max: f64,
    n: usize,
}

fn stats(mut v: Vec<f64>) -> Stats {
    let n = v.len();
    Stats {
        median: pct(&mut v, 0.5),
        p95: pct(&mut v, 0.95),
        max: pct(&mut v, 1.0),
        n,
    }
}

fn json(name: &str, s: &Stats, unit: &str) -> String {
    format!(
        "\"{name}\":{{\"median_{unit}\":{:.3},\"p95_{unit}\":{:.3},\"max_{unit}\":{:.3},\"n\":{}}}",
        s.median, s.p95, s.max, s.n
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let quick = args.iter().any(|a| a == "--quick");
    let as_json = args.iter().any(|a| a == "--json");
    let opts = if quick {
        H2Options::small()
    } else {
        H2Options::default()
    };
    let (aspect, height) = (16.0 / 9.0, 1080.0f32);

    let t = Instant::now();
    let mut scene = h2(&opts);
    let fixture_s = t.elapsed().as_secs_f64();
    let _ = scene.meshes.take_uploads(usize::MAX);
    let path = scene.path.clone();
    let frames: Vec<f32> = (0..=3600).map(|f| f as f32 / 60.0).collect();

    let mut culled = Culled::default();
    let mut scratch = Scratch::default();
    let mut cmds = Vec::new();
    let mut list_h2 = Vec::new();
    let (mut vis, mut tri0, mut tri2) = (Vec::new(), Vec::new(), Vec::new());
    for &t in &frames {
        let cam = path.camera(t, 1.0, aspect);
        let s = Instant::now();
        cull_view(
            &scene.world,
            &scene.meshes,
            &cam,
            height,
            &mut scratch,
            &mut culled,
        );
        culled.commands(2, &scene.meshes, &mut cmds);
        list_h2.push(s.elapsed().as_secs_f64() * 1e6);
        vis.push(culled.visible as f64);
        tri0.push(culled.triangles[0] as f64);
        tri2.push(culled.triangles[2] as f64);
    }

    let mut world = World::new();
    let mut meshes = Meshes::default();
    let rock = scene.models[2].0.clone();
    let mesh = meshes.add(&rock.meshes[0].data);
    let _ = meshes.take_uploads(usize::MAX);
    let mat = world.add_material(Material::lit([0.5, 0.5, 0.5], 0.5));
    let mut rng = Rng::new(10_000);
    for _ in 0..10_000 {
        let pos = DVec3::new(
            rng.range(-6000.0, 12_000.0) as f64,
            rng.range(-8000.0, 8000.0) as f64,
            rng.range(0.0, 600.0) as f64,
        );
        world.add(
            Object {
                kind: ObjectKind::Model,
                pose: Pose {
                    pos,
                    rot: rng.quat(),
                    scale: Vec3::splat(rng.range(0.05, 0.4)),
                },
                mesh,
                material: mat,
                tint: u32::MAX,
                flags: 0,
                hidden: false,
            },
            &meshes,
        );
    }
    let mut list_10k = Vec::new();
    let mut vis_10k = Vec::new();
    for &t in frames.iter().step_by(4) {
        let cam = path.camera(t, 1.0, aspect);
        let s = Instant::now();
        cull_view(&world, &meshes, &cam, height, &mut scratch, &mut culled);
        culled.commands(2, &meshes, &mut cmds);
        list_10k.push(s.elapsed().as_secs_f64() * 1e6);
        vis_10k.push(culled.visible as f64);
    }

    let mut list_scan = Vec::new();
    for k in 0..900 {
        let mut cam = path.camera(frames[k * 4], 1.0, aspect);
        cam.orient = lince_world::camera::yaw_pitch_orient(k as f32 * 0.01, 1.45);
        cam.pos.z += 5000.0;
        let s = Instant::now();
        cull_view(&world, &meshes, &cam, height, &mut scratch, &mut culled);
        list_scan.push(s.elapsed().as_secs_f64() * 1e6);
    }
    let mut list_500 = Vec::new();
    let mut vis_500 = Vec::new();
    let mut cmd_500 = Vec::new();
    for &t in frames.iter().step_by(4) {
        let cam = path.camera(t, 0.35, aspect);
        let s = Instant::now();
        cull_view(&world, &meshes, &cam, height, &mut scratch, &mut culled);
        let s2 = Instant::now();
        culled.commands(2, &meshes, &mut cmds);
        cmd_500.push(s2.elapsed().as_secs_f64() * 1e6);
        list_500.push(s.elapsed().as_secs_f64() * 1e6);
        vis_500.push(culled.visible as f64);
    }
    eprintln!(
        "commands alone, 500 visible: {:.1} µs median",
        stats(cmd_500).median
    );

    let budget = if quick { 20_000 } else { 150_000 };
    let slot_of = |c: u32| c;
    let mut trigger = SortTrigger::default();
    let mut sort_scratch = SortScratch::default();
    let mut order = Vec::new();
    let (mut t_cut, mut t_sort, mut t_total, mut n_cut, mut frags) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut last_depth = 1000.0f32;
    for &t in &frames {
        let cam = path.camera(t, 1.0, aspect);
        if !trigger.due(&cam) {
            continue;
        }
        trigger.started(&cam, last_depth);
        let s = Instant::now();
        let mut params = CutParams::new(cam, height, budget, 0);
        params.budgets = [budget; 5];
        let k = cut(&scene.cloud, &scene.cloud_pose, &params, |_| true);
        let c = s.elapsed().as_secs_f64() * 1e3;
        let s2 = Instant::now();
        let st = sort(
            &scene.cloud,
            &scene.cloud_pose,
            &k.chunks,
            slot_of,
            &cam,
            &mut order,
            &mut sort_scratch,
        );
        let so = s2.elapsed().as_secs_f64() * 1e3;
        if k.n == 0 {
            continue;
        }
        last_depth = k.depth_ref.max(50.0);
        t_cut.push(c);
        t_sort.push(so);
        t_total.push(c + so);
        n_cut.push(st.n as f64);
        frags.push(k.pred_fragments as f64);
    }

    let field = scene.terrain.field.clone();
    let mut tiles = Vec::new();
    for k in 0..25 {
        let key = (2 + k % 5, -2 + k / 5);
        let s = Instant::now();
        let tile = build_tile(&field, key);
        tiles.push(s.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(tile);
    }

    let mut import_s = Vec::new();
    for (asset, _) in &scene.models {
        let parts: Vec<_> = asset
            .meshes
            .iter()
            .map(|m| {
                (
                    m.data.vertices.clone(),
                    m.data.indices[..m.data.levels[0].indices.1 as usize].to_vec(),
                    0,
                )
            })
            .collect();
        let s = Instant::now();
        let a = ModelAsset::from_parts(parts, asset.materials.clone());
        import_s.push(s.elapsed().as_secs_f64());
        std::hint::black_box(a);
    }

    let mut rng = Rng::new(opts.seed);
    let g = grove(opts.splats, opts.sh_degree, &mut rng);
    let s = Instant::now();
    let bytes = build(g, &BuildOptions::default());
    let cloud_s = s.elapsed().as_secs_f64();
    let cloud_mb = bytes.len() as f64 / (1 << 20) as f64;
    drop(bytes);

    let mut slide = Vec::new();
    let mut prev = path.at(0.0).0;
    for &t in &frames[1..] {
        let target = path.at(t).0;
        let s = Instant::now();
        let p = scene.colliders.slide(prev, target - prev, CAMERA_RADIUS);
        slide.push(s.elapsed().as_secs_f64() * 1e6);
        std::hint::black_box(p);
        prev = target;
    }
    let _ = Quat::IDENTITY;

    let (lh, l10, cu, so, to, ti, sl) = (
        stats(list_h2),
        stats(list_10k),
        stats(t_cut),
        stats(t_sort),
        stats(t_total),
        stats(tiles),
        stats(slide),
    );
    let n_med = stats(n_cut.clone()).median;
    let f = stats(frags.clone());
    let f_med = f.median;
    let px_per_splat = stats(
        frags
            .iter()
            .zip(&n_cut)
            .map(|(f, n)| f / n.max(1.0))
            .collect(),
    )
    .median;
    let t2_frags = f.median * (0.7f64 * 0.5).powi(2);
    let tri2s = stats(tri2.clone());
    let (vis_h2, t0, t2, vis10) = (
        stats(vis).median,
        stats(tri0).median,
        tri2s.median,
        stats(vis_10k).median,
    );
    let (scan, l500, vis500) = (stats(list_scan), stats(list_500), stats(vis_500).median);
    let models = format!(
        "[{}]",
        import_s
            .iter()
            .map(|s| format!("{s:.3}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    if as_json {
        let fields = [
            format!(
                "\"quick\":{quick},\"splats\":{},\"model_triangles\":{},\"fixture_s\":{fixture_s:.3}",
                opts.splats, opts.model_triangles
            ),
            json("list_h2", &lh, "us"),
            format!(
                "\"list_h2_visible_median\":{vis_h2:.0},\"list_h2_triangles_t0_median\":{t0:.0},\"list_h2_triangles_t2_median\":{t2:.0}"
            ),
            json("list_10k", &l10, "us"),
            format!("\"list_10k_visible_median\":{vis10:.0}"),
            json("list_10k_scan_only", &scan, "us"),
            json("list_10k_500_visible", &l500, "us"),
            format!("\"list_10k_500_visible_median\":{vis500:.0}"),
            json("splat_cut", &cu, "ms"),
            json("splat_sort", &so, "ms"),
            json("splat_cut_sort", &to, "ms"),
            format!(
                "\"splat_n_median\":{n_med:.0},\"splat_pred_fragments_median\":{f_med:.0},\"splat_pred_fragments_p95\":{:.0},\"splat_px_per_splat_median\":{px_per_splat:.1},\"splat_tier2_fragments_median\":{t2_frags:.0},\"list_h2_triangles_t2_p95\":{:.0},\"list_h2_triangles_t2_max\":{:.0}",
                f.p95, tri2s.p95, tri2s.max
            ),
            json("terrain_tile", &ti, "ms"),
            format!(
                "\"models_import_s\":{models},\"cloud_build_s\":{cloud_s:.3},\"cloud_file_mib\":{cloud_mb:.1}"
            ),
            json("slide", &sl, "us"),
        ];
        println!("{{{}}}", fields.join(","));
    }
    eprintln!(
        "fixture {fixture_s:.2} s | list H2 {:.1} µs median, {:.1} p95 ({vis_h2:.0} visible, {t2:.0} triangles at tier 2) | list 10k {:.1} µs median, {:.1} p95 ({vis10:.0} visible); scan only {:.1} µs; {vis500:.0} visible {:.1} µs | cut+sort {:.2} ms median, {:.2} p95, {:.2} max over {} sorts ({n_med:.0} splats; cut {:.2}, sort {:.2}; {px_per_splat:.0} px per splat, {t2_frags:.0} fragments at tier 2) | tile {:.2} ms | models {models} s | cloud {cloud_s:.2} s ({cloud_mb:.0} MiB) | slide {:.1} µs",
        lh.median,
        lh.p95,
        l10.median,
        l10.p95,
        scan.median,
        l500.median,
        to.median,
        to.p95,
        to.max,
        to.n,
        cu.median,
        so.median,
        ti.median,
        sl.median,
    );
}
