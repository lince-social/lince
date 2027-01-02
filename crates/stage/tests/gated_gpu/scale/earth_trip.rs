use super::*;
use lince_wire::scale::{SurfaceAlignment, SurfacePose, Vertex, WorkspaceSurface};

#[cfg(feature = "measure")]
fn percentiles(values: impl Iterator<Item = u64>) -> [u64; 3] {
    let mut times: Vec<_> = values.collect();
    times.sort_unstable();
    [50, 95, 99].map(|p| times[((times.len() - 1) * p) / 100])
}

fn photo(data: &[u8]) -> Arc<[u32]> {
    let image = image::load_from_memory_with_format(data, image::ImageFormat::WebP).unwrap();
    image
        .resize_exact(256, 256, image::imageops::FilterType::Triangle)
        .into_rgba8()
        .pixels()
        .map(|p| u32::from_le_bytes(p.0))
        .collect()
}

fn patch(centre: [f32; 2], span: f32, height: f32, cells: u32) -> Arc<ScaleMesh> {
    let mut vertices = vec![];
    let mut indices = vec![];
    for j in 0..=cells {
        for i in 0..=cells {
            let [u, v] = [i, j].map(|v| v as f32 / cells as f32);
            let id = vertices.len() as u32;
            vertices.push(Vertex {
                pos: [
                    centre[0] + span * (u - 0.5),
                    centre[1] + span * (v - 0.5),
                    height,
                ],
                uv: [u, v],
                colour: u32::MAX,
                normal: 0,
            });
            if i > 0 && j > 0 {
                let a = id - cells - 2;
                let b = a + 1;
                let c = id - 1;
                indices.extend([a, b, id, a, id, c, id, b, a, c, id, a]);
            }
        }
    }
    Arc::new(ScaleMesh {
        vertices: vertices.into(),
        indices: indices.into(),
    })
}

#[test]
fn photo_floor_shares_depth_with_three_thousand_meshes_and_three_hundred_faces() {
    render_mixed(2);
}

#[cfg(feature = "measure")]
#[test]
#[ignore = "release playback on a physical GPU"]
fn moving_across_a_populated_photo_floor() {
    let steps = std::env::var("LINCE_MIXED_FRAMES")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(120)
        .clamp(120, 14_400);
    render_mixed(steps + 1);
}

fn render_mixed(steps: u64) {
    use lince_world::math::Vec3;
    const W: u32 = 1920;
    const H: u32 = 1080;
    let cam = Camera::from_yaw_pitch(
        DVec3::new(0., 0., 400.),
        0.,
        -std::f32::consts::FRAC_PI_2,
        1.,
        0.5,
        W as f32 / H as f32,
    );
    let Some((mut stage, mut content, (ws, faces))) = start_at(&["Earth"], [W, H], move |s| {
        let (ws, _) = canvas(s);
        let world = s.world_install(ws, WorkspaceRecords::default());
        s.set_workspace_spatial(ws, Some((world, cam)));
        let mut faces = Vec::new();
        for row in 0..12 {
            for col in 0..25 {
                let mut p = Pose::flat(f64::from(col - 12) * 28., (f64::from(row) - 5.5) * 31.);
                p.pos[2] = 10.;
                faces.push((
                    p.pos,
                    s.add_item(ws, p, [12., 12., 0.], 0xff000000, Authority::Authored)
                        .unwrap(),
                ));
            }
        }
        (ws, faces)
    }) else {
        return;
    };
    let tiles = [
        photo(include_bytes!(
            "../../../../map/data/earth/sat-12-1465-2406.webp"
        )),
        photo(include_bytes!(
            "../../../../map/data/earth/sat-12-1466-2406.webp"
        )),
    ];
    let mut instances = Vec::new();
    let (model, cell) = lince_world::world::Pose::IDENTITY.model();
    for (i, texels) in tiles.into_iter().enumerate() {
        instances.push(ScaleInstance {
            mesh: patch([i as f32 * 8. - 4., 0.], 8., 0., 16),
            index: i as u32,
            texels,
            model,
            cell,
            frame: 1,
            unlit: true,
            tint: u32::MAX,
        });
    }
    let data = lince_world::mesh::unit_box();
    let mesh = Arc::new(ScaleMesh {
        vertices: data.vertices.into(),
        indices: data.indices.into(),
    });
    let mut centres = vec![];
    for i in 0..3000 {
        let mut p = lince_world::world::Pose::IDENTITY;
        p.pos = DVec3::new(
            (f64::from(i % 75) - 37.) * 0.095,
            (f64::from(i / 75) - 19.5) * 0.1,
            0.03,
        );
        centres.push(p.pos * 100.);
        p.scale = Vec3::new(0.05, 0.05, 0.05);
        let (model, cell) = p.model();
        instances.push(ScaleInstance {
            mesh: mesh.clone(),
            index: i + 2,
            texels: Default::default(),
            model,
            cell,
            frame: 1,
            unlit: true,
            tint: 0xff0000ff,
        });
    }
    let mut eye = cam;
    eye.pos = cam.pos / 100.;
    let (cell, off) = eye.split();
    let mut frame = WorkspaceSurface {
        observer: None,
        view: Arc::new(ScaleView {
            instances: instances.into(),
            root: 1,
            metres_per_unit: 1.,
            near: cam.near / 100.,
            size: [W, H],
            atoms: None,
            tiles: Default::default(),
            projection: cam.rel_to_clip(),
            cell,
            off,
        }),
        pose: SurfacePose {
            position: cam.pos.to_array(),
            rotation: cam.orient.to_array(),
            fov: cam.fov_y,
            travel: lince_wire::screen::SpatialTravel::Fly,
            speed: 1.,
        },
        seek: true,
        revision: 1,
        pitch: 50.,
        samples: vec![0.; 1089].into(),
        volumes: Default::default(),
        sensitivity: 1.,
        alignment: SurfaceAlignment::Upright,
    };
    let mut updates: Vec<_> = faces
        .iter()
        .enumerate()
        .map(|(index, &(_, item))| {
            let node = slots::INNER + index as u32;
            let mut fill = Content::rect([5., 5., 14., 14.], 0xff00ff00);
            fill.node = node;
            content.chunk_at(item, &[fill], [24., 24.], 0, node)
        })
        .collect();
    for tick in 0..steps {
        if tick > 0 {
            updates.extend(faces.iter().enumerate().map(|(index, &(_, item))| {
                let offset = ((tick as f32 + index as f32) * 0.1).sin();
                ItemUpdate {
                    item,
                    props: vec![PropPatch::SetLocal {
                        slot: slots::INNER + index as u32,
                        xf: [1., 0., 0., 1., offset, 0.],
                    }],
                    ..Default::default()
                }
            }));
        }
        let x = 8. * (tick as f64 * 0.17).sin();
        frame.pose.position[0] = x;
        frame.revision = tick + 1;
        eye.pos.x = x / 100.;
        let (cell, off) = eye.split();
        let view = Arc::make_mut(&mut frame.view);
        view.cell = cell;
        view.off = off;
        if tick % 20 == 1 {
            let cells = if tick % 40 == 1 { 20 } else { 16 };
            Arc::make_mut(&mut view.instances)[0].mesh = patch([-4., 0.], 8., 0., cells);
        }
        let before = stage.status.frames[0].load(Ordering::Acquire);
        content.push(
            std::mem::take(&mut updates),
            vec![ShellRequest::WorkspaceSurface {
                workspace: ws,
                surface: Some(Arc::new(frame.clone())),
            }],
        );
        assert!(stage.wait_until(PATIENCE, |s| s.frames[0].load(Ordering::Acquire) > before));
        while content.ends.free_rx.recv().is_some() {}
        while content.ends.ui_rx.recv().is_some() {}
        if tick != 0 && tick + 1 < steps {
            continue;
        }
        assert!(stage.settle(Duration::from_millis(250), PATIENCE));
        let img = stage.snapshot(0).unwrap();
        assert_eq!(img.len(), (4 * W * H) as usize);
        let sample = |p: DVec3| {
            let [u, v, _] = cam
                .project((p - DVec3::from_array(frame.pose.position)).as_vec3())
                .unwrap();
            let col = ((1. + u) * 0.5 * W as f32) as usize;
            let row = ((1. + v) * 0.5 * H as f32) as usize;
            let i = (row * W as usize + col) * 4;
            [img[i + 2], img[i + 1], img[i]]
        };
        let live = faces
            .iter()
            .filter(|(p, _)| matches!(sample(DVec3::from_array(*p)), [0..=40, 210..=255, 0..=40]))
            .count();
        let visible = centres
            .iter()
            .filter(|p| matches!(sample(**p), [210..=255, 0..=40, 0..=40]))
            .count();
        let colours = img[..W as usize * 4 * 12]
            .chunks_exact(4)
            .map(|p| [p[0], p[1], p[2]])
            .collect::<std::collections::HashSet<_>>()
            .len();
        eprintln!(
            "Mixed {W}x{H} at {tick}, {visible} visible centres, {live} live faces, {colours} colours"
        );
        assert_eq!(live, 300);
        assert!(visible >= 900);
        assert!(colours > 500);
    }
    let _report = stage.stop().unwrap();
    #[cfg(feature = "measure")]
    if steps > 2 {
        let trace: Vec<_> = _report.frames[0]
            .iter()
            .filter(|f| f.covers_turn > 1 && f.t_flip > 0)
            .collect();
        let last = trace.iter().position(|f| f.covers_turn == steps).unwrap();
        let frames = &trace[..=last];
        let tail_ns = trace.last().unwrap().t_flip - trace[last].t_flip;
        let switches = frames.windows(2).filter(|p| p[0].tier != p[1].tier).count();
        let unique = 1 + frames
            .windows(2)
            .filter(|p| p[0].covers_turn != p[1].covers_turn)
            .count();
        eprintln!(
            "Moving turns={unique}/{} tier changes={switches} refinement frames={} tail ns={tail_ns}",
            steps - 1,
            trace.len() - frames.len()
        );
        assert!(unique > 60);
        let intervals = percentiles(frames.windows(2).map(|p| p[1].t_flip - p[0].t_flip));
        let cpu = percentiles(frames.iter().map(|f| u64::from(f.cpu_ns)));
        let gpu = percentiles(frames.iter().map(|f| u64::from(f.gpu_total_ns)));
        let reduced = frames
            .iter()
            .filter(|f| lince_stage::stage::spatial::SPATIAL_TIERS[f.tier as usize].0 < 1.)
            .count();
        let late = frames.iter().filter(|f| f.late).count();
        let peak = frames.iter().map(|f| f.n.upload_bytes).max().unwrap();
        let count = frames.len();
        let fps = (count - 1) as f64 * 1e9 / (frames[count - 1].t_flip - frames[0].t_flip) as f64;
        eprintln!(
            "Mixed {W}x{H}, frames={count} fps={fps:.2} late={late} reduced={reduced} peak upload={peak} p50/p95/p99 ns CPU={cpu:?} GPU={gpu:?} interval={intervals:?}"
        );
    }
}

#[cfg(feature = "measure")]
#[test]
#[ignore = "release frame trace for the reference host"]
fn repeated_earth_floor_submissions_settle_with_and_without_preview_meshes() {
    let tiles = [
        photo(include_bytes!(
            "../../../../map/data/earth/sat-12-1465-2406.webp"
        )),
        photo(include_bytes!(
            "../../../../map/data/earth/sat-12-1466-2406.webp"
        )),
        photo(include_bytes!(
            "../../../../map/data/earth/sat-12-2027-1367.webp"
        )),
    ];
    for previews in [false, true] {
        let cam = Camera::from_yaw_pitch(
            DVec3::new(0., 0., 400.),
            0.,
            -std::f32::consts::FRAC_PI_2,
            1.,
            0.5,
            W as f32 / H as f32,
        );
        let Some((mut stage, mut content, ws)) = start(&["Earth"], move |s| {
            let (ws, _) = canvas(s);
            let world = s.world_install(ws, WorkspaceRecords::default());
            s.set_workspace_spatial(ws, Some((world, cam)));
            ws
        }) else {
            return;
        };
        let (model, cell) = lince_world::world::Pose::IDENTITY.model();
        let mut instances = vec![];
        let mut add = |mesh, index: u32, texels| {
            instances.push(ScaleInstance {
                texels,
                mesh,
                model,
                cell,
                index,
                frame: 1,
                unlit: true,
                tint: u32::MAX,
            })
        };
        add(patch([-4., 0.], 8., 0., 32), 0, tiles[0].clone());
        add(patch([4., 0.], 8., 0., 32), 1, tiles[1].clone());
        if previews {
            for i in 0..4 {
                let x = (i % 2) as f32 * 2. - 1.;
                let y = (i / 2) as f32 * 1.4 - 0.7;
                add(patch([x, y], 1.1, 0.5, 16), i + 2, tiles[2].clone());
            }
        }
        let instances: Arc<[_]> = instances.into();
        let mut submitted = vec![0u64];
        let mut memory = vec![];
        for revision in 1..=121 {
            let mut eye = cam;
            let t = (revision as f64 - 1.) * std::f64::consts::TAU / 40.;
            eye.pos = DVec3::new(1.5 * t.sin(), 0., 4. + t.cos());
            let (grid, off) = eye.split();
            let view = ScaleView {
                instances: instances.clone(),
                root: 1,
                metres_per_unit: 1.,
                near: cam.near / 100.,
                size: [W, H],
                atoms: None,
                tiles: Default::default(),
                projection: cam.rel_to_clip(),
                cell: grid,
                off,
            };
            let frame = WorkspaceSurface {
                observer: None,
                view: Arc::new(view),
                pose: SurfacePose {
                    position: (eye.pos * 100.).to_array(),
                    rotation: cam.orient.to_array(),
                    fov: cam.fov_y,
                    travel: lince_wire::screen::SpatialTravel::Fly,
                    speed: 1.,
                },
                seek: true,
                revision,
                pitch: 50.,
                samples: vec![0.; 1089].into(),
                volumes: Default::default(),
                sensitivity: 1.,
                alignment: SurfaceAlignment::Upright,
            };
            let before = stage.status.frames[0].load(Ordering::Acquire);
            submitted.push(lince_wire::now_ns());
            content.push(
                vec![],
                vec![ShellRequest::WorkspaceSurface {
                    workspace: ws,
                    surface: Some(Arc::new(frame)),
                }],
            );
            assert!(stage.wait_until(PATIENCE, |s| s.frames[0].load(Ordering::Acquire) > before));
            if revision == 1 {
                assert!(stage.settle(Duration::from_millis(90), PATIENCE));
            }
            if revision % 40 == 1 {
                let (reply, rx) = mpsc::channel();
                stage.send(StageCtl::ProbeScale { reply });
                memory.push(rx.recv_timeout(PATIENCE).unwrap().memory);
            }
        }
        assert!(stage.settle(Duration::from_millis(300), Duration::from_secs(10)));
        let report = stage.stop().unwrap();
        let frames: Vec<_> = report.frames[0]
            .iter()
            .filter(|f| f.covers_turn > 1 && f.t_flip > 0)
            .collect();
        assert!(frames.len() > 60);
        let cpu = percentiles(frames.iter().map(|f| u64::from(f.cpu_ns)));
        let gpu = percentiles(frames.iter().map(|f| u64::from(f.gpu_total_ns)));
        let visible = percentiles(
            frames
                .iter()
                .map(|f| f.t_flip.saturating_sub(submitted[f.covers_turn as usize])),
        );
        let missed = frames.iter().filter(|f| f.late).count();
        let peak = frames.iter().map(|f| f.n.upload_bytes).max().unwrap();
        eprintln!(
            "Earth Stage {W}x{H} preview meshes={previews} frames={} late={missed} peak upload={peak} memory={memory:?} p50/p95/p99 ns CPU={cpu:?} GPU={gpu:?} submission-to-flip={visible:?}",
            frames.len()
        );
    }
}
