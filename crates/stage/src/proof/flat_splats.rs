//! `flat-splats`: a splat cloud in the flat view (C9.5, the workload suite's scenario; the 3D
//! workstream's DW-3). The H2 fixture's grove of 1.5 million splats in a flat view on the reference
//! output E: the cached image's first refresh, a pan at 500 device px per second over it (nothing
//! is re-rendered while the view stays inside the image's region), then one zoom step and the
//! refresh that replaces the stale image, tile by tile.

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
    use crate::proof::device::spawn_headless;
    let hz = opts.headless_hz.unwrap_or(if opts.unpaced { 1000.0 } else { 60.0 });
    let period = (1e9 / hz).round() as u64;
    let mut out = crate::host::headless::HeadlessOutput::reference_e();
    out.period_ns = period;
    let (stage_ends, content, _dynamics) = lince_wire::channels().map_err(|e| e.to_string())?;
    std::mem::forget(content);
    let t_build = std::time::Instant::now();
    let mut rng = Rng::new(0x4832);
    let cloud = SplatCloud::from_bytes(&build(grove(1_500_000, 3, &mut rng), &BuildOptions::default())).map_err(|e| e.to_string())?;
    let build_s = t_build.elapsed().as_secs_f64();
    let mut world = World::new();
    let meshes = Meshes::default();
    let frame = world.add(Object { kind: ObjectKind::Splats, pose: Pose::at(CLOUD_CENTRE), mesh: MeshId::NONE, material: 0, tint: u32::MAX, flags: 0, hidden: false }, &meshes);
    let centre = [CLOUD_CENTRE.x, CLOUD_CENTRE.y];
    let (mut stage, _grants, (view, stats)) = spawn_headless(vec![out], crate::stage::StageConfig { unpaced: opts.unpaced, ..Default::default() }, stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let w = s.add_world(world, meshes);
        // The cloud's placement: its stacking rank among the view's items (DW-11).
        let item = s.add_item(ws, crate::shell::placements::Pose::flat(centre[0], centre[1]), [32.0, 32.0, 0.0], 0, crate::shell::placements::Authority::Authored);
        let stats = s.add_splats(w, cloud, frame).zip(item).and_then(|(k, item)| s.show_splats_flat(view, w, k, item));
        s.set_camera(view, centre, ZOOM);
        (view, stats)
    })?;
    let stats = stats.ok_or("splats are off (LINCE_STAGE_SPLATS=off) or the cloud was not shown")?;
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
    // The first image: its chunks arrive, its tiles are drawn, it swaps in.
    let t_first = now_ns();
    let first = wait_refresh(1, Duration::from_secs(60)).ok_or("the first flat image never arrived")?;
    let first_ms = (first - t_first) as f64 * 1e-6;
    std::thread::sleep(Duration::from_millis(500));
    // A pan at 500 device px per second, back and forth inside the image's region (its margin is
    // an eighth of the view each side: about 570 units here), so nothing is re-rendered.
    let refreshes_before_pan = stats.refreshes.load(Ordering::Relaxed);
    stage.send(StageCtl::Sweep { view, x0: centre[0] - 400.0, x1: centre[0] + 400.0, speed: 500.0 / ZOOM });
    std::thread::sleep(Duration::from_millis(500));
    let t0 = now_ns();
    std::thread::sleep(Duration::from_secs_f64(opts.seconds.max(1.0)));
    let t1 = now_ns();
    stage.send(StageCtl::SweepStop { view });
    std::thread::sleep(Duration::from_millis(500));
    let refreshes_before_zoom = stats.refreshes.load(Ordering::Relaxed);
    // One zoom step: the image is drawn scaled until the refresh at the new scale replaces it.
    let tz = now_ns();
    stage.send(StageCtl::Camera { view, centre, zoom: ZOOM * 1.5 });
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
        std::fs::write(path, serde_json::to_vec(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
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
