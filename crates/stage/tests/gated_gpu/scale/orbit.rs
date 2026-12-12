//! Workspace 051. Isolate Stage's orbit of the imported specimen from the
//! interface. The initial static image has its own receipt, outside the run.
use super::*;
use lince_stage::time::now_ns;
use lince_wire::scale::{ScaleDeadline, ScaleOrbit, ScaleRun, atom_radius};
use lince_world::{
    camera::OrthoCamera,
    math::{Quat, Vec3},
};
use serde_json::json;

const FRAMES: u32 = 360;
const PERIOD: Duration = Duration::from_nanos(16_666_667);

fn grid() -> AtomCloud {
    // specimen_root::synthetic_grid, in the SiteId order produced by read_mmcif.
    // Residues are numerical, but their atom names sort C0, C1, C10, …, C2.
    let mut xs = (0..100).collect::<Vec<u32>>();
    xs.sort_by_cached_key(|x| format!("C{x}"));
    let q = |i: u32| (i as f32 / 99. * 65535.).round() as u32;
    let mut rows = Vec::with_capacity(1_000_000);
    for z in 0..100 {
        for y in 0..100 {
            for &x in &xs {
                rows.push([q(x) | q(y) << 16, q(z) | 6 << 16]);
            }
        }
    }
    assert_eq!(atom_radius(6), 0.42);
    AtomCloud {
        origin: [0.; 3],
        extent: [99.; 3],
        rows: rows.into(),
        selected: 0..0,
        positioned: 1_000_000,
        submitted: Arc::default(),
    }
}

fn picture(cloud: &AtomCloud, n: u32) -> Arc<ScaleView> {
    let size = Vec3::from_array(cloud.extent);
    let reach = size.length() * 0.5 + 0.6;
    let angle = std::f32::consts::TAU * n as f32 / FRAMES as f32;
    let orient = Quat::from_axis_angle(Vec3::Y, angle);
    let camera = OrthoCamera {
        centre: (size * 0.5).as_dvec3() + orient.rotate(Vec3::Z).as_dvec3() * (2. * reach as f64),
        orient,
        half: [2. * reach, reach],
        depth: [0.05, 4. * reach],
    };
    let (cell, off) = camera.split();
    Arc::new(ScaleView {
        root: 0,
        metres_per_unit: 1e-10,
        size: [960, 480],
        cell,
        off,
        projection: camera.rel_to_clip(),
        near: camera.depth[0],
        instances: Arc::default(),
        tiles: Arc::default(),
        atoms: Some(AtomCloud {
            submitted: Arc::default(),
            ..cloud.clone()
        }),
    })
}

#[test]
#[ignore = "isolated release measurement on a Vulkan device, six seconds at 60 Hz"]
fn million_site_orbit() {
    gate();
    let cloud = grid();
    let output = HeadlessOutput::reference_e();
    assert_eq!(output.period_ns, PERIOD.as_nanos() as u64);
    let (stage_ends, ends, _dynamics) = lince_wire::channels().unwrap();
    let (mut stage, grants, item) =
        spawn_headless(vec![output], StageConfig::default(), stage_ends, |s| {
            let (ws, _) = canvas(s);
            s.add_item(
                ws,
                Pose::flat(0., 0.),
                [480., 240., 0.],
                0xff202020,
                Authority::Authored,
            )
            .unwrap()
        })
        .expect("orbit timing requires Vulkan");
    let mut content = Content {
        ends,
        grants,
        next: 0,
        turn: 0,
    };
    let image = Prim::surface(
        Kind::Image,
        [0., 0., 960., 480.],
        FIRST,
        WHITE,
        0,
        slots::INNER,
        0,
    );
    let chunk = content.chunk(item, &[image], [960., 480.], chunk_flags::HAS_IMAGE);
    content.push(vec![chunk], vec![]);
    submit(&mut content, 0, picture(&cloud, 0));
    let warm = submitted(&mut stage, 1);
    let (slot, sites, indices, bytes) = warm.atoms[0];
    assert_eq!((slot, sites, indices), (FIRST, 1_000_000, 6_000_000));
    assert!(stage.settle(Duration::from_millis(100), PATIENCE));

    // As in the driver, start before preparing cameras. Do not align the
    // click with a vblank, move deadlines, or send more requests during play.
    let start = Instant::now();
    let start_ns = now_ns();
    let run = Arc::new(ScaleRun {
        frames: FRAMES,
        budget_ns: PERIOD.as_nanos() as u64,
        orbit: Some(ScaleOrbit {
            start,
            cameras: (1..=FRAMES).map(|n| picture(&cloud, n)).collect(),
            current: Default::default(),
            cancelled: Default::default(),
        }),
        ..Default::default()
    });
    let cameras = &run.orbit.as_ref().unwrap().cameras;
    let timing = Arc::new(ScaleDeadline {
        run: Some(run.clone()),
        deadline: start + PERIOD,
        on_time: Arc::default(),
        counted: Default::default(),
    });
    content.push(
        vec![],
        vec![ShellRequest::ScaleView {
            slot: FIRST,
            view: cameras[0].clone(),
            timing: Some(timing.clone()),
        }],
    );
    std::thread::sleep((PERIOD * FRAMES).saturating_sub(start.elapsed()));
    assert!(stage.settle(Duration::from_millis(100), PATIENCE));
    let report = stage.stop().unwrap();

    // Keep every camera in order, including expired slots. A held texture
    // can produce an output frame with no camera receipt.
    let serials = cameras
        .iter()
        .map(|v| v.atoms.as_ref().unwrap().submitted.get().copied())
        .collect::<Vec<_>>();
    let frames = report.frames[0]
        .iter()
        .filter(|r| r.t_latch >= start_ns)
        .collect::<Vec<_>>();
    let count = |n: &std::sync::atomic::AtomicU64| n.load(Ordering::Acquire);
    let submitted = count(&run.submitted);
    let presented = count(&run.presented);
    let timely = count(&timing.on_time);
    // The host scores lateness against each chosen vblank. A timely flip
    // may still miss the requested camera's original absolute deadline.
    let host_on_time = (count(&run.unknown) == 0).then(|| presented - count(&run.late));
    let mut by_deadline = 0u64;
    for (k, serial) in serials.iter().enumerate() {
        let Some(serial) = serial else { continue };
        let r = frames
            .iter()
            .find(|r| r.serial == *serial)
            .expect("submitted camera frame");
        let due = start_ns + (k as u64 + 1) * run.budget_ns;
        if r.t_presented != 0 && r.t_presented <= due {
            by_deadline += 1;
        }
    }
    eprintln!(
        "orbit {}",
        json!({
            "start_ns": start_ns, "period_ns": run.budget_ns, "scheduled": FRAMES,
            "submitted": submitted, "submitted_on_time": timely, "presented": presented,
            "presented_on_time": host_on_time, "late": count(&run.late), "unknown": count(&run.unknown),
            "presented_by_camera_deadline": by_deadline,
            "discarded": count(&run.discarded), "missing_cameras": serials.iter().filter(|s| s.is_none()).count(),
            "missed_intervals": count(&run.missed_intervals), "max_interval_ns": count(&run.max_interval_ns),
            "max_frame_ns": count(&run.max_frame_ns), "over_budget": count(&run.over_budget),
            "gpu_frames": count(&run.gpu_frames), "gpu_over_budget": count(&run.gpu_over_budget),
            "max_gpu_ns": count(&run.max_gpu_ns), "gpu_buffer_bytes": bytes,
            "submission_goal_met": timely * 100 >= u64::from(FRAMES) * 99,
            "presentation_goal_met": host_on_time.map(|n| n * 100 >= u64::from(FRAMES) * 99),
            "camera_serials": serials,
        })
    );
    for frame in &frames {
        eprintln!("orbit frame {}", serde_json::to_string(frame).unwrap());
    }
    assert_eq!(count(&run.incomplete_draws), 0);
    assert_eq!(count(&run.drawn_instances), submitted * 1_000_000);
    assert_eq!(serials.iter().flatten().count() as u64, submitted);
    assert!(serials.last().unwrap().is_some());
    assert!((8_000_000..=16_000_000).contains(&bytes));
}
