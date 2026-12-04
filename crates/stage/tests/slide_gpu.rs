//! A workspace slide from a canvas in 3D on the GPU (DS-63): the canvas keeps its size and its 3D
//! camera and its whole rectangle moves with the fingers, past the output's edge, so its world
//! layer is shown again where it moved; the neighbour comes in flat in the part it uncovered. A
//! cancelled slide springs back; a committed one shows the neighbour flat, and the slide back
//! shows the workspace in 3D again.
//!
//! One output of 480 × 270 at 60 Hz; three workspaces in the order A, C, B: A and B flat and
//! empty, C spatial over a World with one unlit slab straight ahead of its camera, shown by the
//! canvas in 3D. Needs a Vulkan device; without one the test reports that and passes. Run it on
//! lavapipe with GPU-assisted validation first, then on the
//! real GPU.

use lince_stage::geom::IRect;
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::shell::workspaces::{WorkspacesCtl, WorkspacesProbe};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PadGesture, PointerCtl, StageConfig};
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Quat, Vec3};
use lince_world::mesh::Meshes;
use lince_world::world::{Material, Object, ObjectKind, Pose, World};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const W: u32 = 480;
const H: u32 = 270;
const SLAB: [u8; 3] = [230, 40, 200];
/// The slab's size: 120 × 80 units, 8 deep, 150 units ahead of the camera.
const SLAB_SIZE: [f32; 3] = [120.0, 80.0, 8.0];
const DISTANCE: f64 = 150.0;
const PATIENCE: Duration = Duration::from_secs(60);

fn px(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

/// Writes an output's image as a PPM beside the test's other outputs, for a look when it fails.
fn dump(name: &str, img: &[u8]) {
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for px in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("slide_gpu_{name}.ppm")),
        ppm,
    );
}

/// The camera `DISTANCE` units north of the slab's centre (0, 0, 100), looking south at it.
fn camera() -> Camera {
    Camera::from_yaw_pitch(
        DVec3::new(0.0, -DISTANCE, 100.0),
        std::f32::consts::PI,
        0.0,
        1.05,
        0.5,
        W as f32 / H as f32,
    )
}

fn ws_probe(stage: &mut DeviceStage) -> WorkspacesProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Probe { reply: tx }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

fn gesture(stage: &mut DeviceStage, g: PadGesture) {
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [240.0, 135.0],
        kind: PointerCtl::Gesture(g),
    });
}

/// Three fingers moved `dy` logical px (in steps of 30), held there.
fn slide(stage: &mut DeviceStage, dy: f32) {
    gesture(stage, PadGesture::SwipeBegin { fingers: 3 });
    let steps = (dy.abs() / 30.0).round() as usize;
    for _ in 0..steps {
        gesture(
            stage,
            PadGesture::SwipeUpdate {
                delta: [0.0, 30.0 * dy.signum()],
            },
        );
    }
}

/// Waits until `pred` holds of what the views show, then for rest.
fn until(
    stage: &mut DeviceStage,
    what: &str,
    pred: impl Fn(&WorkspacesProbe) -> bool,
) -> WorkspacesProbe {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let p = ws_probe(stage);
        if pred(&p) {
            assert!(
                stage.settle(Duration::from_millis(250), PATIENCE),
                "{what}: comes to rest"
            );
            return p;
        }
        assert!(Instant::now() < deadline, "{what}: {:?}", p.views);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_canvas_in_3d_slides_whole_and_springs_back_or_switches() {
    let right = Vec3::new(-1.0, 0.0, 0.0);
    let down = Vec3::new(0.0, 0.0, -1.0);
    let rot = Quat::from_basis(right, down, right.cross(down));
    let mut world = World::new();
    let mut meshes = Meshes::default();
    let unit = meshes.add_unit_box();
    let mat = world.add_material(Material {
        lit: false,
        colour: [
            SLAB[0] as f32 / 255.0,
            SLAB[1] as f32 / 255.0,
            SLAB[2] as f32 / 255.0,
            1.0,
        ],
        cast: false,
        ..Material::default()
    });
    let pose = Pose {
        pos: DVec3::new(0.0, SLAB_SIZE[2] as f64 * 0.5, 100.0),
        rot,
        scale: Vec3::new(SLAB_SIZE[0], SLAB_SIZE[1], SLAB_SIZE[2]),
    };
    world.add(
        Object {
            kind: ObjectKind::Slab,
            pose,
            mesh: unit,
            material: mat,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        },
        &meshes,
    );

    let (ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "slide".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), ends, move |s| {
        let ws_a = s.add_workspace();
        let ws_c = s.add_workspace();
        let ws_b = s.add_workspace();
        s.add_view(0, ws_c);
        let w = s.add_world(world, meshes);
        s.set_workspace_spatial(ws_c, Some((w, camera())));
        s.set_workspace_order(&[ws_a, ws_c, ws_b]);
        (ws_a, ws_c, ws_b)
    });
    let (mut stage, _grants, (ws_a, ws_c, ws_b)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let full = IRect::from_size(W, H);
    let (cx, cy) = (W / 2, H / 2);
    until(&mut stage, "C in 3D", |p| {
        p.views[0].0 == ws_c && p.views[0].2.is_some()
    });
    let img = stage.snapshot(0).unwrap();
    dump("still", &img);
    assert!(
        near(px(&img, cx, cy), SLAB, 2),
        "the slab ahead: {:?}",
        px(&img, cx, cy)
    );

    slide(&mut stage, -60.0);
    until(&mut stage, "60 px up", |p| {
        p.views[0].1 == IRect::new(0, -60, W as i32, H as i32 - 60)
    });
    let img = stage.snapshot(0).unwrap();
    dump("up", &img);
    assert!(
        near(px(&img, cx, cy - 60), SLAB, 2),
        "the slab moved with the canvas: {:?}",
        px(&img, cx, cy - 60)
    );
    assert!(
        !near(px(&img, cx, H - 20), SLAB, 40),
        "A comes in below: {:?}",
        px(&img, cx, H - 20)
    );
    gesture(&mut stage, PadGesture::SwipeEnd { cancelled: true });
    let p = until(&mut stage, "sprung back", |p| {
        p.views[0].1 == full && p.outputs[0] == [0]
    });
    assert!(p.views[0].2.is_some(), "still in 3D");
    let img = stage.snapshot(0).unwrap();
    assert!(
        near(px(&img, cx, cy), SLAB, 2),
        "the slab ahead again: {:?}",
        px(&img, cx, cy)
    );

    slide(&mut stage, 60.0);
    until(&mut stage, "60 px down", |p| {
        p.views[0].1 == IRect::new(0, 60, W as i32, H as i32 + 60)
    });
    let img = stage.snapshot(0).unwrap();
    dump("down", &img);
    assert!(
        near(px(&img, cx, cy + 60), SLAB, 2),
        "the slab moved with the canvas: {:?}",
        px(&img, cx, cy + 60)
    );
    assert!(
        !near(px(&img, cx, 20), SLAB, 40),
        "B comes in above: {:?}",
        px(&img, cx, 20)
    );
    for _ in 0..2 {
        gesture(&mut stage, PadGesture::SwipeUpdate { delta: [0.0, 30.0] });
    }
    gesture(&mut stage, PadGesture::SwipeEnd { cancelled: false });
    let p = until(&mut stage, "B shown", |p| {
        p.views[0].0 == ws_b && p.views[0].1 == full && p.outputs[0] == [0]
    });
    assert!(p.views[0].2.is_none(), "B is flat");
    let img = stage.snapshot(0).unwrap();
    dump("b", &img);
    assert!(
        !near(px(&img, cx, cy), SLAB, 40),
        "B shows no slab: {:?}",
        px(&img, cx, cy)
    );

    slide(&mut stage, -150.0);
    gesture(&mut stage, PadGesture::SwipeEnd { cancelled: false });
    let p = until(&mut stage, "C again", |p| {
        p.views[0].0 == ws_c
            && p.views[0].1 == full
            && p.views[0].2.is_some()
            && p.outputs[0] == [0]
    });
    assert_eq!(p.views[0].2.map(|(_, c)| c.pos), Some(camera().pos));
    let img = stage.snapshot(0).unwrap();
    dump("c", &img);
    assert!(
        near(px(&img, cx, cy), SLAB, 2),
        "the slab ahead: {:?}",
        px(&img, cx, cy)
    );
    let _ = ws_a;
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

/// The frames of one phase: how many, how many late (and the longest run of late frames), and the
/// Stage's compose CPU and the GPU per frame (p50 / p95 / max, ms).
#[cfg(feature = "measure")]
fn summary(name: &str, frames: &[&lince_stage::measure::FrameRec]) -> String {
    let pct = |v: &mut Vec<f64>, q: f64| {
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        v[((v.len() - 1) as f64 * q).round() as usize]
    };
    let mut cpu: Vec<f64> = frames.iter().map(|f| f.cpu_ns as f64 * 1e-6).collect();
    let mut gpu: Vec<f64> = frames
        .iter()
        .map(|f| f.gpu_total_ns as f64 * 1e-6)
        .collect();
    let late = frames.iter().filter(|f| f.late).count();
    let (mut run, mut longest) = (0, 0);
    for f in frames {
        run = if f.late { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let mut whys: Vec<(String, usize)> = Vec::new();
    for f in frames.iter().filter(|f| f.late) {
        let w = format!("{:?}", f.why);
        match whys.iter_mut().find(|(k, _)| *k == w) {
            Some(e) => e.1 += 1,
            None => whys.push((w, 1)),
        }
    }
    let whys = whys
        .iter()
        .map(|(k, n)| format!("\"{k}\": {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{{\"phase\": \"{name}\", \"frames\": {}, \"late\": {late}, \"longest_late_run\": {longest}, \"cpu_ms\": [{:.3}, {:.3}, {:.3}], \"gpu_ms\": [{:.3}, {:.3}, {:.3}], \"late_why\": {{{whys}}}}}",
        frames.len(),
        pct(&mut cpu, 0.5),
        pct(&mut cpu, 0.95),
        pct(&mut cpu, 1.0),
        pct(&mut gpu, 0.5),
        pct(&mut gpu, 0.95),
        pct(&mut gpu, 1.0),
    )
}

/// Workspace switches and three-finger slides between two heavy workspaces, on the GPU: the frame
/// that shows a switch (its streams kept, switched back within 2 s; or released, after 3 s, and
/// encoded again: DS-66), the frames on time around it, and every frame of a slide down and up
/// (the fingers at 125 Hz, then the spring). One output of 1920 × 1080 at 60 Hz; each workspace 1,000
/// cards drawn as their proxies (no Content) in a grid of 40 columns and 2,000 links, the canvas at
/// zoom 0.2 so most of them show. Prints one JSON line per phase.
#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement on the GPU: build with --features measure"]
fn measure_a_workspace_switch_and_a_slide() {
    use lince_stage::host::HostEvent;
    use lince_stage::scene::types::StyleId;
    use lince_stage::shell::EdgeRec;
    use lince_stage::shell::placements::{Authority, Pose as StagePose};
    let (ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "measure".into(),
        width: 1920,
        height: 1080,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), ends, |s| {
        let a = s.add_workspace();
        let b = s.add_workspace();
        let v = s.add_view(0, a);
        for (ws, colour) in [(a, 0xFF30_4060u32), (b, 0xFF60_4030)] {
            let rows: Vec<u32> = (0..1000)
                .map(|k| {
                    let item = s
                        .add_item(
                            ws,
                            StagePose::flat(
                                (k % 40) as f64 * 240.0 - 4_800.0,
                                (k / 40) as f64 * 150.0 - 1_900.0,
                            ),
                            [100.0, 50.0, 0.0],
                            colour,
                            Authority::Authored,
                        )
                        .expect("card");
                    s.item_row(item).expect("row")
                })
                .collect();
            let link = |x: usize, y: usize| EdgeRec {
                a: rows[x],
                b: rows[y],
                style: StyleId(0),
                colour: 0xFF90_9090,
                flags: 0,
            };
            let mut edges: Vec<EdgeRec> = (0..1000)
                .filter(|k| k % 40 != 39)
                .map(|k| link(k, k + 1))
                .collect();
            edges.extend((0..960).map(|k| link(k, k + 40)));
            edges.extend((0..2000 - edges.len()).map(|k| link(k, k + 41)));
            s.set_edges(ws, edges);
        }
        s.set_workspace_camera(a, [0.0, 0.0], 0.2);
        s.set_workspace_camera(b, [0.0, 0.0], 0.2);
        s.set_camera(v, [0.0, 0.0], 0.2);
        s.set_workspace_order(&[a, b]);
        (a, b)
    });
    let (mut stage, _grants, (ws_a, ws_b)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let rest = |stage: &mut DeviceStage| {
        assert!(
            stage.settle(Duration::from_millis(250), PATIENCE),
            "at rest"
        )
    };
    let shows = |stage: &mut DeviceStage, ws: u8| {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let p = ws_probe(stage);
            if p.views[0].0 == ws
                && p.outputs[0] == [0]
                && p.views[0].1 == IRect::from_size(1920, 1080)
            {
                return;
            }
            assert!(Instant::now() < deadline, "shows workspace {ws}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    rest(&mut stage);
    let mut kept: Vec<u64> = Vec::new();
    let mut released: Vec<u64> = Vec::new();
    let mut to = ws_b;
    for round in 0..26 {
        let wait = if round < 20 {
            Duration::from_millis(1_000)
        } else {
            Duration::from_millis(3_000)
        };
        std::thread::sleep(wait);
        let t = lince_wire::now_ns();
        stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
            view: 0,
            workspace: to,
        }));
        shows(&mut stage, to);
        rest(&mut stage);
        if round < 20 {
            kept.push(t)
        } else {
            released.push(t)
        }
        to = if to == ws_b { ws_a } else { ws_b };
    }
    let mut slides: Vec<(u64, u64)> = Vec::new();
    for k in 0..10 {
        std::thread::sleep(Duration::from_millis(500));
        let (dy, end) = if k % 2 == 0 {
            (10.0, ws_b)
        } else {
            (-10.0, ws_a)
        };
        let t0 = lince_wire::now_ns();
        let g = |stage: &mut DeviceStage, g: PadGesture| {
            stage.send(StageCtl::Host(HostEvent::Pointer {
                output: 0,
                pos: [960.0, 540.0],
                kind: PointerCtl::Gesture(g),
                t_dev: lince_wire::now_ns(),
            }))
        };
        g(&mut stage, PadGesture::SwipeBegin { fingers: 3 });
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(8));
            g(&mut stage, PadGesture::SwipeUpdate { delta: [0.0, dy] });
        }
        g(&mut stage, PadGesture::SwipeEnd { cancelled: false });
        shows(&mut stage, end);
        let t1 = lince_wire::now_ns();
        rest(&mut stage);
        slides.push((t0, t1));
    }
    let report = stage.stop().unwrap();
    let frames = &report.frames[0];
    let first_after = |t: u64| frames.iter().find(|f| f.t_latch > t);
    let window = |t0: u64, t1: u64| {
        frames
            .iter()
            .filter(move |f| f.t_latch > t0 && f.t_latch <= t1)
            .collect::<Vec<_>>()
    };
    let switch_kept: Vec<_> = kept.iter().filter_map(|&t| first_after(t)).collect();
    let switch_released: Vec<_> = released.iter().filter_map(|&t| first_after(t)).collect();
    let around: Vec<_> = kept
        .iter()
        .chain(&released)
        .flat_map(|&t| window(t, t + 500_000_000))
        .collect();
    let slide_frames: Vec<_> = slides.iter().flat_map(|&(t0, t1)| window(t0, t1)).collect();
    println!("{}", summary("switch frame, streams kept", &switch_kept));
    println!(
        "{}",
        summary(
            "switch frame, streams released and encoded again",
            &switch_released
        )
    );
    println!(
        "{}",
        summary("every frame within 0.5 s of a switch", &around)
    );
    println!(
        "{}",
        summary(
            "every frame of 10 slides (fingers, then the spring)",
            &slide_frames
        )
    );
    println!(
        "{{\"slides\": {}, \"frames_per_slide\": {:.1}, \"frames_total\": {}, \"skipped\": {}}}",
        slides.len(),
        slide_frames.len() as f64 / slides.len() as f64,
        frames.len(),
        report.counters.frames_skipped
    );
}
