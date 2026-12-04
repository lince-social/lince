//! `flat-splats`: a splat cloud in the flat view (C9.5, the workload suite's scenario; the 3D
//! workstream's DW-3). The H2 fixture's grove of 1.5 million splats in a flat view on the reference
//! output E: the cached image's first refresh, a pan at 500 device px per second over it (nothing
//! is re-rendered while the view stays inside the image's region), then one zoom step and the
//! refresh that replaces the stale image, tile by tile.
//!
//! With `LINCE_PROOF_SCENE=effects`: cards with animated effects instead (F5, DW-28; `run_effects`).

use super::scenarios::{Options, frame_stats, round};
use crate::stage::proto::StageCtl;
use crate::time::{Ns, now_ns};
use lince_world::fixture::{CLOUD_CENTRE, grove};
use lince_world::math::Rng;
use lince_world::mesh::{MeshId, Meshes};
use lince_world::splat::build::{BuildOptions, build};
use lince_world::splat::format::SplatCloud;
use lince_world::world::{Object, ObjectKind, Pose, World};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Device px per unit at which the grove (about 4,400 × 3,400 units) fills the 1920 px output.
const ZOOM: f64 = 0.42;

pub fn run(opts: &Options) -> Result<Value, String> {
    if std::env::var("LINCE_PROOF_SCENE").is_ok_and(|v| v == "effects") {
        return run_effects(opts);
    }
    use crate::proof::device::spawn_headless;
    let hz = opts
        .headless_hz
        .unwrap_or(if opts.unpaced { 1000.0 } else { 60.0 });
    let period = (1e9 / hz).round() as u64;
    let mut out = crate::host::headless::HeadlessOutput::reference_e();
    out.period_ns = period;
    let (stage_ends, content, _dynamics) = lince_wire::channels().map_err(|e| e.to_string())?;
    std::mem::forget(content);
    let t_build = std::time::Instant::now();
    let mut rng = Rng::new(0x4832);
    let cloud = SplatCloud::from_bytes(&build(
        grove(1_500_000, 3, &mut rng),
        &BuildOptions::default(),
    ))
    .map_err(|e| e.to_string())?;
    let build_s = t_build.elapsed().as_secs_f64();
    let mut world = World::new();
    let meshes = Meshes::default();
    let frame = world.add(
        Object {
            kind: ObjectKind::Splats,
            pose: Pose::at(CLOUD_CENTRE),
            mesh: MeshId::NONE,
            material: 0,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        },
        &meshes,
    );
    let centre = [CLOUD_CENTRE.x, CLOUD_CENTRE.y];
    let (mut stage, _grants, (view, stats)) = spawn_headless(
        vec![out],
        crate::stage::StageConfig {
            unpaced: opts.unpaced,
            ..Default::default()
        },
        stage_ends,
        move |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let w = s.add_world(world, meshes);
            let item = s.add_item(
                ws,
                crate::shell::placements::Pose::flat(centre[0], centre[1]),
                [32.0, 32.0, 0.0],
                0,
                crate::shell::placements::Authority::Authored,
            );
            let stats = s
                .add_splats(w, cloud, frame)
                .zip(item)
                .and_then(|(k, item)| s.show_splats_flat(view, w, k, item));
            s.set_camera(view, centre, ZOOM);
            (view, stats)
        },
    )?;
    let stats =
        stats.ok_or("splats are off (LINCE_STAGE_SPLATS=off) or the cloud was not shown")?;
    let wait_refresh = |n: u64, timeout: Duration| -> Option<Ns> {
        let t0 = std::time::Instant::now();
        while t0.elapsed() < timeout {
            if stats.refreshes.load(Ordering::Relaxed) >= n {
                return Some(now_ns());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        None
    };
    let t_first = now_ns();
    let first =
        wait_refresh(1, Duration::from_secs(60)).ok_or("the first flat image never arrived")?;
    let first_ms = (first - t_first) as f64 * 1e-6;
    std::thread::sleep(Duration::from_millis(500));
    let refreshes_before_pan = stats.refreshes.load(Ordering::Relaxed);
    stage.send(StageCtl::Sweep {
        view,
        x0: centre[0] - 400.0,
        x1: centre[0] + 400.0,
        speed: 500.0 / ZOOM,
    });
    std::thread::sleep(Duration::from_millis(500));
    let t0 = now_ns();
    std::thread::sleep(Duration::from_secs_f64(opts.seconds.max(1.0)));
    let t1 = now_ns();
    stage.send(StageCtl::SweepStop { view });
    std::thread::sleep(Duration::from_millis(500));
    let refreshes_before_zoom = stats.refreshes.load(Ordering::Relaxed);
    let tz = now_ns();
    stage.send(StageCtl::Camera {
        view,
        centre,
        zoom: ZOOM * 1.5,
    });
    let swapped = wait_refresh(refreshes_before_zoom + 1, Duration::from_secs(20));
    let tz_end = swapped.unwrap_or(tz) + 300_000_000;
    std::thread::sleep(Duration::from_nanos(tz_end.saturating_sub(now_ns())));
    if let Some(path) = &opts.dump {
        let bgra = stage.snapshot(0).ok_or("no snapshot")?;
        let mut ppm = b"P6\n1920 1080\n255\n".to_vec();
        for px in bgra.as_chunks::<4>().0 {
            ppm.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        std::fs::write(path, ppm).map_err(|e| e.to_string())?;
    }
    let report = stage.stop()?;
    if let Some(path) = &opts.records {
        let v = json!({ "frames": report.frames, "inputs": report.inputs });
        std::fs::write(path, serde_json::to_vec(&v).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    let frames = &report.frames[0];
    Ok(json!({
        "scenario": "flat-splats",
        "host": "headless",
        "output": { "width": 1920, "height": 1080, "hz": hz },
        "cloud": { "splats": 1_500_000, "build_s": round(build_s, 2) },
        "first_image_ms": round(first_ms, 1),
        "pan": { "speed_px_per_s": 500, "measured_s": round((t1 - t0) as f64 / 1e9, 2), "frames": frame_stats(frames, t0, t1, period), "refreshes_during": refreshes_before_zoom - refreshes_before_pan },
        "zoom_step": {
            "factor": 1.5,
            "image_replaced": swapped.is_some(),
            "zoom_to_new_image_ms": swapped.map(|s| round((s - tz) as f64 * 1e-6, 1)),
            "stale_to_new_image_ms": round(stats.last_refresh_ns.load(Ordering::Relaxed) as f64 * 1e-6, 1),
            "tile_frames": stats.last_tile_frames.load(Ordering::Relaxed),
            "tiles": stats.last_tiles.load(Ordering::Relaxed),
            "frames": frame_stats(frames, tz, tz_end, period),
        },
        "refreshes": stats.refreshes.load(Ordering::Relaxed),
        "counters": report.counters,
    }))
}

/// A number from the environment, or `default`.
fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// An animated effect of about `ops` operations a pixel (F5's measurements, DW-28): a chain of
/// steps on a running colour, each about eight expressions, moving with the time.
pub(crate) fn effect_source(ops: u32) -> String {
    let mut s = String::from(
        "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    var c = vec4<f32>(uv, fract(t * 0.25), 1.0);\n",
    );
    for k in 0..(ops / 8).max(1) {
        s.push_str(&format!(
            "    c = fract(c * 1.{:03} + vec4<f32>(0.{:03}, 0.{:03}, t * 0.01, 0.0));\n",
            k % 1000,
            (k * 7) % 1000,
            (k * 13) % 1000
        ));
    }
    s.push_str("    return vec4<f32>(c.rgb, 1.0);\n}\n");
    s
}

/// What the effects did between two probes, and what each showed (F5's measurements).
pub(crate) fn effects_delta(
    a: &crate::stage::spatial::EffectsProbe,
    b: &crate::stage::spatial::EffectsProbe,
    images: &[u64],
    secs: f64,
) -> Value {
    let slices = (b.after_frame + b.alone).saturating_sub(a.after_frame + a.alone);
    let gpu = b.gpu_ns_sum.saturating_sub(a.gpu_ns_sum);
    json!({
        "slices": slices,
        "after_frame": b.after_frame - a.after_frame,
        "alone": b.alone - a.alone,
        "skipped_budget": b.skipped_budget - a.skipped_budget,
        "skipped_room": b.skipped_room - a.skipped_room,
        "skipped_slot": b.skipped_slot - a.skipped_slot,
        "gpu_ms_per_slice": round(gpu as f64 * 1e-6 / slices.max(1) as f64, 3),
        "gpu_ms_per_s": round(gpu as f64 * 1e-6 / secs.max(1e-9), 2),
        "est_ms_per_slice": round(b.est_ns_sum.saturating_sub(a.est_ns_sum) as f64 * 1e-6 / slices.max(1) as f64, 3),
        "gpu_ms_max": round(b.gpu_ns_max as f64 * 1e-6, 3),
        "worst_ms_max": round(b.worst_ns_max as f64 * 1e-6, 3),
        "over_worst": b.over_worst - a.over_worst,
        "images_per_s": images.iter().map(|n| round(*n as f64 / secs.max(1e-9), 1)).collect::<Vec<_>>(),
        "unavailable": b.unavailable,
        "cost": { "ns_per_op": b.ns_per_op, "ns_per_px": b.ns_per_px, "ns_per_tile": b.ns_per_tile, "ns_per_draw": b.ns_per_draw, "min_px": b.min_px },
    })
}

/// `flat-splats` with `LINCE_PROOF_SCENE=effects` (F5 in a flat view, DW-28): `LINCE_PROOF_EFFECTS`
/// cards (4) of 480 × 270 units at zoom 1 on the reference output E, each showing an animated effect
/// of about `LINCE_PROOF_EFFECT_OPS` operations a pixel (200); the view still for `--seconds`, then
/// panned at 500 px/s as long. Reports the frames of each phase (on time, late, the longest run of
/// misses), the effects' slices, their GPU time against their worst case, the images each drew.
fn run_effects(opts: &Options) -> Result<Value, String> {
    use crate::proof::device::spawn_headless;
    use crate::shell::placements::{Authority, Pose};
    use crate::stage::spatial::{Cadence, WorldCtl};
    let hz = opts
        .headless_hz
        .unwrap_or(if opts.unpaced { 1000.0 } else { 60.0 });
    let period = (1e9 / hz).round() as u64;
    let mut out = crate::host::headless::HeadlessOutput::reference_e();
    out.period_ns = period;
    let (n, ops): (usize, u32) = (
        env_or("LINCE_PROOF_EFFECTS", 4),
        env_or("LINCE_PROOF_EFFECT_OPS", 200),
    );
    let source = effect_source(ops);
    let (stage_ends, content, _dynamics) = lince_wire::channels().map_err(|e| e.to_string())?;
    std::mem::forget(content);
    let (mut stage, _grants, (view, stats)) = spawn_headless(
        vec![out],
        crate::stage::StageConfig {
            unpaced: opts.unpaced,
            ..Default::default()
        },
        stage_ends,
        move |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let mut stats = Vec::new();
            for k in 0..n {
                let (col, row) = ((k % 3) as f64, (k / 3) as f64);
                if let Some(item) = s.add_item(
                    ws,
                    Pose::flat(-600.0 + col * 600.0, -300.0 + row * 340.0),
                    [240.0, 135.0, 0.0],
                    0xFF40_4040,
                    Authority::Authored,
                ) {
                    stats.extend(s.show_effect(view, item, &source, Cadence::EveryFrame, None));
                }
            }
            s.set_camera(view, [0.0, 0.0], 1.0);
            (view, stats)
        },
    )?;
    let probe = |stage: &mut crate::proof::device::DeviceStage| {
        let (tx, rx) = std::sync::mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Effects { reply: tx }));
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
    };
    let images = |stats: &[std::sync::Arc<crate::stage::spatial::EffectStats>]| {
        stats
            .iter()
            .map(|s| s.images.load(Ordering::Relaxed))
            .collect::<Vec<u64>>()
    };
    let t_first = std::time::Instant::now();
    while images(&stats).contains(&0) {
        if t_first.elapsed() > Duration::from_secs(60) {
            return Err(format!(
                "the effects' first images never came: {:?}",
                probe(&mut stage)
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let first_ms = t_first.elapsed().as_secs_f64() * 1e3;
    std::thread::sleep(Duration::from_secs(1));
    let secs = opts.seconds.max(1.0);
    let (p0, i0, t0) = (probe(&mut stage), images(&stats), now_ns());
    std::thread::sleep(Duration::from_secs_f64(secs));
    let (p1, i1, t1) = (probe(&mut stage), images(&stats), now_ns());
    stage.send(StageCtl::Sweep {
        view,
        x0: -400.0,
        x1: 400.0,
        speed: 500.0,
    });
    std::thread::sleep(Duration::from_millis(500));
    let (p2, i2, t2) = (probe(&mut stage), images(&stats), now_ns());
    std::thread::sleep(Duration::from_secs_f64(secs));
    let (p3, i3, t3) = (probe(&mut stage), images(&stats), now_ns());
    stage.send(StageCtl::SweepStop { view });
    let ops_bound = stats
        .first()
        .map_or(0, |s| s.ops_bound.load(Ordering::Relaxed));
    let size = stats.first().map_or(0, |s| s.size.load(Ordering::Relaxed));
    let res_pct: Vec<u32> = stats
        .iter()
        .map(|s| s.res_pct.load(Ordering::Relaxed))
        .collect();
    let report = stage.stop()?;
    if let Some(path) = &opts.records {
        let v = json!({ "frames": report.frames, "inputs": report.inputs });
        std::fs::write(path, serde_json::to_vec(&v).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    let frames = &report.frames[0];
    let d = |a: &[u64], b: &[u64]| a.iter().zip(b).map(|(x, y)| y - x).collect::<Vec<u64>>();
    Ok(json!({
        "scenario": "flat-effects",
        "host": "headless",
        "output": { "width": 1920, "height": 1080, "hz": hz },
        "effects": { "count": n, "ops_bound": ops_bound, "image": [size & 0xFFFF_FFFF, size >> 32], "res_pct": res_pct, "first_images_ms": round(first_ms, 1) },
        "still": { "measured_s": round((t1 - t0) as f64 / 1e9, 2), "frames": frame_stats(frames, t0, t1, period), "effects": effects_delta(&p0, &p1, &d(&i0, &i1), (t1 - t0) as f64 / 1e9) },
        "pan": { "measured_s": round((t3 - t2) as f64 / 1e9, 2), "frames": frame_stats(frames, t2, t3, period), "effects": effects_delta(&p2, &p3, &d(&i2, &i3), (t3 - t2) as f64 / 1e9) },
        "counters": report.counters,
    }))
}
