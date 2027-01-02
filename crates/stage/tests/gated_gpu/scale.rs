use super::*;
use lince_stage::stage::proto::ScaleProbe;
use lince_wire::scale::{AtomCloud, ScaleInstance, ScaleMesh, ScaleView};
use lince_world::scale::{atom_visibility, inspect, render::Layer};
use std::sync::{Arc, mpsc};

#[path = "scale/atoms.rs"]
mod atoms;
#[path = "scale/earth_trip.rs"]
mod earth_trip;
#[path = "routes.rs"]
mod routes;
#[path = "tiles.rs"]
mod tiles;

const FIRST: u32 = slots::SURFACE + 4;

fn layers(n: u32) -> Option<(DeviceStage, Content)> {
    sampled_layers(n).map(|(stage, content, _)| (stage, content))
}

fn sampled_layers(n: u32) -> Option<(DeviceStage, Content, u32)> {
    let (stage, mut content, (item, samples)) = start(&["scale"], |s| {
        let (ws, _) = canvas(s);
        let item = s
            .add_item(
                ws,
                Pose::flat(0., 0.),
                [220., 110., 0.],
                0xff202020,
                Authority::Authored,
            )
            .unwrap();
        (item, s.gpu().unwrap().info().world_msaa_samples)
    })?;
    let images = (0..n)
        .map(|i| {
            Prim::surface(
                Kind::Image,
                if n == 1 {
                    [0., 0., 440., 220.]
                } else {
                    [110. * (i % 4) as f32, 110. * (i / 4) as f32, 108., 108.]
                },
                FIRST + i,
                WHITE,
                0,
                slots::INNER,
                0,
            )
        })
        .collect::<Vec<_>>();
    let chunk = content.chunk(item, &images, [440., 220.], chunk_flags::HAS_IMAGE);
    content.push(vec![chunk], vec![]);
    Some((stage, content, samples))
}

fn submit(content: &mut Content, i: u32, view: Arc<ScaleView>) {
    content.push(
        vec![],
        vec![ShellRequest::ScaleView {
            slot: FIRST + i,
            view,
            timing: None,
        }],
    );
}

fn submitted(stage: &mut DeviceStage, count: usize) -> ScaleProbe {
    submitted_after(stage, count, 0)
}

fn submitted_after(stage: &mut DeviceStage, count: usize, previous_serial: u64) -> ScaleProbe {
    let until = Instant::now() + PATIENCE;
    let mut next_log = Instant::now() + Duration::from_secs(2);
    loop {
        let (reply, rx) = mpsc::channel();
        stage.send(StageCtl::ProbeScale { reply });
        let mut p = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("Stage responds to the scale probe");
        if p.views.len() == count && p.views.iter().all(|v| v.1 > previous_serial) {
            p.views.sort_by_key(|v| v.0);
            return p;
        }
        if Instant::now() >= next_log {
            eprintln!(
                "scale: {} of {count} submitted, memory {:?}, output frames {}, idle {}",
                p.views.len(),
                p.memory,
                stage.status.frames[0].load(Ordering::Relaxed),
                stage.status.idle[0].load(Ordering::Relaxed),
            );
            next_log = Instant::now() + Duration::from_secs(10);
        }
        assert!(
            Instant::now() < until,
            "submitted {} of {count} layers after serial {previous_serial}, memory {:?}",
            p.views.len(),
            p.memory
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn specimen_cameras_submit_the_same_occurrences_at_nanometre_scale() {
    let Some((mut stage, mut content)) = layers(2) else {
        return;
    };
    let (doc, ids) = lince_scene::doc::specimen();
    let inspection = inspect::inspect(
        &doc,
        &ids,
        &inspect::specimen_views(&doc, &ids, DVec3::ZERO),
    );
    let views = inspection
        .shots
        .iter()
        .map(|shot| {
            Layer::default().snapshot(&shot.picture, &inspection.frames.frames, shot.lens, |_| {
                false
            })
        })
        .collect::<Vec<_>>();
    for (i, view) in views.iter().enumerate() {
        submit(&mut content, i as u32, view.clone());
    }
    let p = submitted(&mut stage, 2);
    let point = inspection.point.unwrap();
    for (i, (slot, _, frames, view)) in p.views.iter().enumerate() {
        assert_eq!(*slot, FIRST + i as u32);
        assert_eq!(*frames, 1);
        assert_eq!(view, views[i].as_ref());
        assert_eq!(view.metres_per_unit, 1e-9);
        assert_eq!(view.metres_per_unit * lince_world::coords::CELL, 64e-9);
        assert_eq!(view.metres_per_unit * f64::from(view.near), 0.5e-9);
        let sphere = view
            .instances
            .iter()
            .find(|v| (v.frame, v.index) == (point.frame.0, point.index))
            .unwrap();
        let diameter = 2. * f64::from(sphere.model[0]) * view.metres_per_unit;
        assert!((diameter - 1e-9).abs() <= 1e-12);
        let pixel = inspection.pixel_of(i, ids.probes[1]).unwrap();
        let at = std::array::from_fn(|k| 0.5 + pixel[k] / view.size[k] as f32);
        assert_eq!(inspection.pick_ray(i, at), Some(ids.probes[1]));
    }
    assert_eq!(p.views[0].3.instances.len(), 3);
    assert_eq!(p.views[0].3.instances, p.views[1].3.instances);
    assert_ne!(p.views[0].3.projection, p.views[1].3.projection);
    stop(stage);
}

#[test]
fn workspace_floor_repaints_at_rest_and_keeps_the_world_depth_buffer() {
    use lince_wire::scale::{SurfaceAlignment, SurfacePose, Vertex, WorkspaceSurface};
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
    let mesh = Arc::new(ScaleMesh {
        vertices: [[-8., -8., 0.], [8., -8., 0.], [8., 8., 0.], [-8., 8., 0.]]
            .map(|pos| Vertex {
                pos,
                normal: 0,
                colour: 0xffffffff,
                uv: [0.5; 2],
            })
            .to_vec()
            .into(),
        indices: vec![0, 1, 2, 0, 2, 3, 2, 1, 0, 3, 2, 0].into(),
    });
    let mut eye = cam;
    eye.pos = cam.pos / 100.;
    let (grid, off) = eye.split();
    let green: Arc<[u32]> = vec![0xff00ff00; 65536].into();
    let red = vec![0xff0000ff; 65536].into();
    let small = vec![0xff0000ff; 1024].into();
    let mut previous = 0;
    for (revision, texels) in [(1, green.clone()), (2, green), (3, red), (4, small)] {
        let bytes = size_of_val(&*texels);
        let view = ScaleView {
            instances: vec![ScaleInstance {
                texels,
                unlit: true,
                frame: revision,
                index: 0,
                cell,
                model,
                tint: u32::MAX,
                mesh: mesh.clone(),
            }]
            .into(),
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
                position: cam.pos.to_array(),
                rotation: cam.orient.to_array(),
                fov: cam.fov_y,
                travel: lince_wire::screen::SpatialTravel::Fly,
                speed: 1.,
            },
            seek: revision == 1,
            revision,
            pitch: 50.,
            samples: vec![0.; 9].into(),
            volumes: Default::default(),
            sensitivity: 1.,
            alignment: SurfaceAlignment::Upright,
        };
        content.push(
            vec![],
            vec![ShellRequest::WorkspaceSurface {
                workspace: ws,
                surface: Some(Arc::new(frame)),
            }],
        );
        let img = settled(&mut stage, "earth-floor");
        let [r, g, b] = px(&img, W / 2, H / 2);
        assert!(
            if revision <= 2 {
                g > r && g > b
            } else {
                r > g && r > b
            },
            "revision {revision} · {r} {g} {b}"
        );
        let uploads = submitted(&mut stage, 0).tile_uploads;
        let changed = &uploads[previous..];
        assert!(!changed.is_empty());
        assert_eq!(
            changed.iter().any(|&(_, len)| len >= bytes),
            revision != 2,
            "revision {revision} uploads {changed:?}"
        );
        previous = uploads.len();
    }
    stop(stage);
}

#[test]
fn a_slanted_edge_has_subpixel_coverage_without_widening() {
    use lince_wire::scale::Vertex;
    let Some((mut stage, mut content, samples)) = sampled_layers(1) else {
        return;
    };
    let camera = Camera::from_yaw_pitch(DVec3::new(0., 4., 0.), 0., 0., 1., 0.02, 2.);
    let (cell, off) = camera.split();
    let (model, origin) = lince_world::world::Pose::IDENTITY.model();
    let mesh = Arc::new(ScaleMesh {
        vertices: [
            [-0.15, 0., -1.95],
            [3., 0., -1.95],
            [3., 0., 1.95],
            [0.15, 0., 1.95],
        ]
        .map(|pos| Vertex {
            pos,
            normal: 0,
            colour: u32::MAX,
            uv: [0.5; 2],
        })
        .to_vec()
        .into(),
        indices: vec![0, 1, 2, 0, 2, 3, 2, 1, 0, 3, 2, 0].into(),
    });
    let view = ScaleView {
        root: 1,
        metres_per_unit: 1.,
        cell,
        off,
        projection: camera.rel_to_clip(),
        near: camera.near,
        size: [440, 220],
        atoms: None,
        tiles: Default::default(),
        instances: vec![ScaleInstance {
            texels: Default::default(),
            unlit: true,
            frame: 1,
            index: 0,
            cell: origin,
            model,
            tint: u32::MAX,
            mesh,
        }]
        .into(),
    };
    submit(&mut content, 0, Arc::new(view));
    submitted(&mut stage, 1);
    let img = settled(&mut stage, "slanted");
    let (rms, p95) = edge_error(&img, 224..256, 50..220, 1. / 13.);
    eprintln!("World coverage {samples}x, edge RMS {rms:.4} px, p95 {p95:.4} px");
    if samples > 1 {
        assert!(rms <= 0.20 && p95 <= 0.35);
    } else {
        assert!(rms > 0.20 && rms < 0.35);
    }
    stop(stage);
}

#[test]
fn a_tilted_door_blends_the_aperture_in_screen_pixels() {
    use lince_stage::shell::Background;
    use lince_stage::stage::spatial::Doorway;
    use lince_world::math::{Quat, Vec3};
    let Some((mut stage, _content, ())) = start(&["door"], |s| {
        let (a, _) = canvas(s);
        let b = s.add_workspace();
        for (workspace, v) in [(a, 0.02), (b, 0.95)] {
            s.set_background(
                workspace,
                Background {
                    bg: [v, v, v, 1.],
                    strength: 0.,
                    ..Default::default()
                },
            );
        }
        let world = s.world_install(a, Default::default());
        s.world_install(b, Default::default());
        let mut camera = Camera::from_yaw_pitch(
            DVec3::new(0., 450., 150.),
            0.,
            0.,
            1.,
            0.1,
            W as f32 / H as f32,
        );
        camera.orient = camera.orient * Quat::from_axis_angle(Vec3::Z, 0.077);
        s.set_workspace_spatial(a, Some((world, camera)));
        s.set_doorways(vec![Doorway {
            owner: a,
            index: 0,
            reverse: false,
            from: a,
            to: b,
            entrance: [0.; 3],
            exit: [0.; 3],
            yaw: 0.,
            exit_yaw: 0.,
            width: 200.,
            height: 300.,
            reveal: 1200.,
            range: 900.,
            depth: 1,
            manual: false,
            two_sided: false,
            globe: false,
        }]);
    }) else {
        return;
    };
    let img = settled(&mut stage, "sloped-portal");
    let slope = 0.077_f32.tan();
    for (strip, direction) in [(165..209, -1.), (271..315, 1.)] {
        let (rms, p95) = edge_error(&img, strip, 70..200, slope * direction);
        eprintln!("Door edge RMS {rms:.4} px, p95 {p95:.4} px");
        assert!(rms <= 0.1 && p95 <= 0.15);
    }
    stop(stage);
}

fn edge_error(
    img: &[u8],
    cols: std::ops::Range<u32>,
    rows: std::ops::Range<u32>,
    slope: f32,
) -> (f32, f32) {
    let mut offsets = Vec::new();
    for y in rows {
        let left = f32::from(px(img, cols.start, y)[1]);
        let right = f32::from(px(img, cols.end - 1, y)[1]);
        let dark = left.min(right);
        let light = left.max(right);
        assert!(dark < 50. && light > 230.);
        let mut partial = 0;
        let mut area = 0.;
        for x in cols.clone() {
            let green = f32::from(px(img, x, y)[1]);
            let coverage = (green - dark) / (light - dark);
            partial += usize::from((0.025..0.975).contains(&coverage));
            area += coverage;
        }
        assert!(partial <= 2, "edge spread over {partial} pixels at row {y}");
        offsets.push(area - y as f32 * slope);
    }
    let n = offsets.len();
    let centre = offsets.iter().sum::<f32>() / n as f32;
    let mut errors = offsets
        .into_iter()
        .map(|x| (x - centre).abs())
        .collect::<Vec<_>>();
    errors.sort_unstable_by(f32::total_cmp);
    let rms = (errors.iter().map(|x| x * x).sum::<f32>() / n as f32).sqrt();
    let p95 = errors[(n * 95).div_ceil(100) - 1];
    (rms, p95)
}

#[test]
fn opaque_scale_pixels_match_the_general_world_pass() {
    let Some((mut stage, mut content)) = layers(1) else {
        return;
    };
    let cube = lince_world::mesh::unit_box();
    let mesh = Arc::new(ScaleMesh {
        vertices: cube.vertices.into(),
        indices: cube.indices.into(),
    });
    let block = |index, x, y, tint| {
        let mut pose = lince_world::world::Pose::IDENTITY;
        pose.pos = DVec3::new(x, y, 0.);
        let (model, cell) = pose.model();
        ScaleInstance {
            texels: Default::default(),
            unlit: false,
            frame: 1,
            index,
            cell,
            model,
            tint,
            mesh: mesh.clone(),
        }
    };
    let camera = Camera::from_yaw_pitch(DVec3::new(0., 4., 0.), 0., 0., 1., 0.02, 2.);
    let (cell, off) = camera.split();
    let mut instances = vec![
        block(0, 0., 1., 0xff0000ff),
        block(1, 0.45, 0., 0xff00ff00),
        block(2, 4., 0., 0xffff0000),
    ];
    instances[1].unlit = true;
    instances[1].texels = vec![0xff34d877; 256 * 256].into();
    let mut view = ScaleView {
        root: 1,
        metres_per_unit: 1.,
        cell,
        off,
        projection: camera.rel_to_clip(),
        near: camera.near,
        size: [440, 220],
        atoms: None,
        tiles: Default::default(),
        instances: instances.clone().into(),
    };
    submit(&mut content, 0, Arc::new(view.clone()));
    let serial = submitted(&mut stage, 1).views[0].1;
    let opaque = settled(&mut stage, "scale-opaque");

    instances.push(block(3, 0., -2., 0x80ffffff));
    view.instances = instances.into();
    submit(&mut content, 0, Arc::new(view));
    submitted_after(&mut stage, 1, serial);
    let general = settled(&mut stage, "scale-general");
    let [r, g, b] = px(&general, W / 2, H / 2);
    assert!(r > g && r > b, "near box at centre: {r} {g} {b}");
    for y in (H - 220) / 2..(H + 220) / 2 {
        for x in (W - 440) / 2..(W + 440) / 2 {
            let alpha = ((y * W + x) * 4 + 3) as usize;
            assert_eq!(opaque[alpha], general[alpha], "alpha at {x}, {y}");
            assert!(
                near(px(&opaque, x, y), px(&general, x, y), 1),
                "RGB at {x}, {y}"
            );
        }
    }
    stop(stage);
}

#[test]
fn ten_thousand_occurrences_share_one_geometry_allocation_across_eight_views() {
    let Some((mut stage, mut content)) = layers(8) else {
        return;
    };
    let cube = lince_world::mesh::unit_box();
    let mesh = Arc::new(ScaleMesh {
        vertices: cube.vertices.into(),
        indices: cube.indices.into(),
    });
    let instances: Arc<[_]> = (0..10_000)
        .map(|index| {
            let mut pose = lince_world::world::Pose::IDENTITY;
            pose.pos = DVec3::new(
                f64::from(index % 100) - 49.5,
                0.,
                f64::from(index / 100) - 49.5,
            );
            let (model, cell) = pose.model();
            ScaleInstance {
                texels: Default::default(),
                unlit: false,
                frame: 1,
                index,
                cell,
                model,
                tint: WHITE,
                mesh: mesh.clone(),
            }
        })
        .collect();
    let mut baseline = None;
    for i in 0..8 {
        let camera = Camera::from_yaw_pitch(DVec3::new(i as f64, 120., 0.), 0., 0., 0.52, 0.02, 1.);
        let (cell, off) = camera.split();
        submit(
            &mut content,
            i,
            Arc::new(ScaleView {
                root: 1,
                metres_per_unit: 1.,
                cell,
                off,
                projection: camera.rel_to_clip(),
                near: camera.near,
                size: [108, 108],
                atoms: None,
                tiles: Default::default(),
                instances: instances.clone(),
            }),
        );
        let count = (i + 1) as usize;
        if matches!(count, 1 | 2 | 8) {
            let p = submitted(&mut stage, count);
            let (allocations, shared, cameras, targets) = p.memory;
            let (bytes, per_target) = *baseline.get_or_insert((shared, targets));
            assert!(bytes > 0 && per_target > 0);
            assert_eq!((allocations, shared, cameras), (1, bytes, count));
            assert_eq!(targets, per_target * count as u64);
            assert!(
                p.views
                    .iter()
                    .all(|(_, _, _, v)| v.instances.len() == 10_000)
            );
            eprintln!(
                "{count} views, {shared} shared geometry bytes, {targets} camera target bytes"
            );
        }
    }
    stop(stage);
}

#[test]
fn a_million_atom_submission_charges_all_aligned_world_buffers() {
    let Some((mut stage, mut content)) = layers(1) else {
        return;
    };
    let rows = (0..1_000_000u32)
        .map(|i| {
            let q = |v: u32| v * 65535 / 999;
            [q(i % 1000) | q(i / 1000) << 16, 6 << 16]
        })
        .collect();
    let atoms = AtomCloud {
        rows,
        positioned: 1_000_000,
        origin: [-500., -500., 0.],
        extent: [1000., 1000., 0.],
        selected: 0..0,
        submitted: Default::default(),
    };
    let view = Arc::new(ScaleView {
        atoms: Some(atoms),
        root: 1,
        metres_per_unit: 1e-10,
        cell: [0; 3],
        off: [0.; 3],
        projection: [
            [0.001, 0., 0., 0.],
            [0., 0.002, 0., 0.],
            [0., 0., 0.001, 0.],
            [0., 0., 0.5, 1.],
        ],
        near: 0.05,
        size: [960, 480],
        tiles: Default::default(),
        instances: Default::default(),
    });
    submit(&mut content, 0, view);
    let p = submitted(&mut stage, 1);
    assert_eq!(p.atoms.len(), 1);
    let (slot, sites, references, bytes) = p.atoms[0];
    assert_eq!((slot, sites, references), (FIRST, 1_000_000, 6_000_000));
    assert!(
        (8_000_000..=16_000_000).contains(&bytes),
        "{bytes} aligned buffer bytes"
    );
    let (_, serial, _, view) = &p.views[0];
    let result = atom_visibility::measure(view).unwrap();
    assert_eq!(result.serial, *serial);
    assert_eq!(result.positioned, sites);
    assert!(result.visible > 0 && result.unsampled > 0);
    assert_eq!((result.missing, result.clipped, result.occluded), (0, 0, 0));
    assert_eq!(result.visible, result.pixels);
    let (lo, hi) = atoms::grid_sample_bounds();
    assert!(
        (lo..=hi).contains(&result.visible),
        "independent grid bounds {lo}..={hi}, {result:?}"
    );
    assert_eq!(
        result.visible + result.unsampled + result.occluded + result.clipped,
        sites
    );
    eprintln!("{bytes} aligned buffer bytes, {result:?}");
    stop(stage);
}
