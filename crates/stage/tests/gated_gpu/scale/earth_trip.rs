use super::*;
use lince_wire::scale::{SurfaceAlignment, SurfacePose, Vertex, WorkspaceSurface};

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
