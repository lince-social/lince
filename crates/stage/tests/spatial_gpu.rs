use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::proof::h2;
use lince_stage::scene::types::premul_rgba8;
use lince_stage::shell::placements::{Authority, Pose as StagePose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::capture::ScreenshotKeys;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{CaptureDst, CaptureTarget, drm_format};
use lince_wire::Mods;
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Quat, Vec3};
use lince_world::mesh::Meshes;
use lince_world::world::{Material, Object, ObjectKind, Pose, World};
use std::sync::{Arc, mpsc};
use std::time::Duration;

const W: u32 = 480;
const H: u32 = 270;
const PRINT: u32 = 0xff61;
const TIMEOUT: Duration = Duration::from_secs(30);
const PANEL: [u8; 3] = [235, 190, 20];
const FACE: [u8; 3] = [230, 40, 200];
const SLAB: [u8; 3] = [40, 160, 60];
const OCCLUDER: [u8; 3] = [50, 90, 220];
const FACE_HALF: [f32; 2] = [60.0, 40.0];
const SLAB_SIZE: [f32; 3] = [200.0, 140.0, 8.0];

fn px(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i]]
}

fn dump(name: &str, img: &[u8]) {
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for px in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("spatial_gpu_{name}.ppm")),
        ppm,
    );
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

fn unlit(rgb: [u8; 3]) -> Material {
    Material {
        lit: false,
        colour: [
            rgb[0] as f32 / 255.0,
            rgb[1] as f32 / 255.0,
            rgb[2] as f32 / 255.0,
            1.0,
        ],
        cast: false,
        ..Material::default()
    }
}

fn camera(distance: f64) -> Camera {
    Camera::from_yaw_pitch(
        DVec3::new(0.0, -distance, 100.0),
        std::f32::consts::PI,
        0.0,
        h2::FOV_Y,
        0.5,
        W as f32 / H as f32,
    )
}

fn span(cam: &Camera, units: f32, distance: f32) -> f32 {
    units * cam.focal_px(H as f32) / distance
}

fn client_pixel(stage: &mut DeviceStage, frame: u64, output: usize, x: u32) -> [u8; 3] {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::Capture {
        frame,
        session: frame,
        target: CaptureTarget::Output {
            output,
            region: Some([x as i32, (H / 2) as i32, 1, 1]),
        },
        dst: CaptureDst::Shm {
            width: 1,
            height: 1,
            stride: 4,
            fourcc: drm_format::XRGB8888,
            write: Arc::new(move |_, bytes, _| tx.send(px(bytes, 0, 0)).is_ok()),
        },
        damage: Vec::new(),
        immediate: true,
    }));
    rx.recv_timeout(TIMEOUT).unwrap()
}

#[test]
fn spatial_faces_and_occluders_agree_on_screen_and_in_print_and_ctrl_print_frames() {
    let out = Vec3::new(0.0, -1.0, 0.0);
    let right = Vec3::new(-1.0, 0.0, 0.0);
    let down = Vec3::new(0.0, 0.0, -1.0);
    let rot = Quat::from_basis(right, down, right.cross(down));
    assert!((rot.rotate(Vec3::Z) - out).length() < 1e-5);
    let mut world = World::new();
    let mut meshes = Meshes::default();
    let unit = meshes.add_unit_box();
    let slab_mat = world.add_material(unlit(SLAB));
    let box_mat = world.add_material(unlit(OCCLUDER));
    let depth = SLAB_SIZE[2] as f64;
    let slab = Pose {
        pos: DVec3::new(0.0, depth * 0.5, 100.0),
        rot,
        scale: Vec3::new(SLAB_SIZE[0], SLAB_SIZE[1], SLAB_SIZE[2]),
    };
    world.add(
        Object {
            kind: ObjectKind::Slab,
            pose: slab,
            mesh: unit,
            material: slab_mat,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        },
        &meshes,
    );
    let occluder = Pose {
        pos: DVec3::new(0.0, -300.0, 100.0),
        rot: Quat::IDENTITY,
        scale: Vec3::new(24.0, 20.0, 300.0),
    };
    world.add(
        Object {
            kind: ObjectKind::RoomProxy,
            pose: occluder,
            mesh: unit,
            material: box_mat,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        },
        &meshes,
    );

    let (near_cam, far_cam) = (camera(150.0), camera(600.0));
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let output = |name: &str| HeadlessOutput {
        name: name.into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    };
    let outputs = vec![output("near"), output("far"), output("h2")];
    let (tx, shots) = mpsc::channel();
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let views = [s.add_view(0, ws), s.add_view(1, ws)];
        let pose = StagePose {
            pos: [0.0, 0.0, 100.0],
            rot: [rot.x, rot.y, rot.z, rot.w],
            scale: 1.0,
        };
        let face = s
            .add_item(
                ws,
                pose,
                [FACE_HALF[0], FACE_HALF[1], 0.0],
                premul_rgba8(FACE[0], FACE[1], FACE[2], 255),
                Authority::Authored,
            )
            .unwrap();
        s.set_capture_allowed(s.item_row(face).unwrap(), true);
        let w = s.add_world(world, meshes);
        s.set_spatial(views[0], w, near_cam);
        s.set_spatial(views[1], w, far_cam);
        let built = h2::build(s, 2, &lince_world::fixture::H2Options::small());
        s.set_spatial_camera(
            built.view,
            h2::facing(built.fronts[0], 500.0, W as f32 / H as f32),
        );
        let panel = s.panel_workspace(0).unwrap();
        s.add_item(
            panel,
            StagePose::flat(40.0, H as f64 / 2.0),
            [20.0, 20.0, 0.0],
            premul_rgba8(PANEL[0], PANEL[1], PANEL[2], 255),
            Authority::Authored,
        )
        .unwrap();
        s.set_screenshot_keys(ScreenshotKeys {
            screen: Some(1901),
            region: Some(1902),
            start: Box::new(move |select, outputs, cancel| {
                tx.send((select, outputs, cancel)).unwrap();
            }),
        });
        s.set_binding(Mods(0), PRINT, Some(1901));
        s.set_binding(Mods(Mods::CTRL), PRINT, Some(1902));
        built
    });
    let (mut stage, _grants, built) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    assert!(
        stage.settle(Duration::from_millis(250), TIMEOUT),
        "comes to rest"
    );
    let (cx, cy) = (W as f32 / 2.0, H as f32 / 2.0);

    let [img, far, h2] = [0, 1, 2].map(|o| stage.snapshot(o).unwrap());
    let images = [("near", &img), ("far", &far), ("h2", &h2)];
    for (name, image) in images {
        dump(name, image);
    }
    assert!(near(px(&img, 40, H / 2), PANEL, 2));
    for select in [false, true] {
        for pressed in [true, false] {
            stage.send(StageCtl::KeyEvent {
                keysym: PRINT,
                code: 99,
                pressed,
                repeat: false,
                mods: Mods(if select { Mods::CTRL } else { 0 }),
                text: None,
                t_dev: lince_wire::now_ns(),
            });
        }
        let (region, outputs, _cancel) = shots.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(region, select);
        assert_eq!(outputs.len(), if select { images.len() } else { 1 });
        for (output, (name, image)) in outputs.into_iter().zip(images) {
            assert_eq!(output.desc.name, name);
            let frozen = output.bgra.recv_timeout(TIMEOUT).unwrap();
            for x in 0..W {
                let expected = px(image, x, H / 2);
                let got = px(&frozen, x, H / 2);
                assert!(
                    near(got, expected, 2),
                    "{name} at x={x}: {got:?} vs {expected:?}"
                );
            }
        }
    }
    let (fx, fy) = (
        span(&near_cam, FACE_HALF[0], 150.0),
        span(&near_cam, FACE_HALF[1], 150.0),
    );
    let mut wrong = Vec::new();
    for i in 0..=8 {
        for j in 0..=6 {
            let x = (cx - fx + 4.0 + (2.0 * fx - 8.0) * i as f32 / 8.0) as u32;
            let y = (cy - fy + 4.0 + (2.0 * fy - 8.0) * j as f32 / 6.0) as u32;
            if !near(px(&img, x, y), FACE, 2) {
                wrong.push((x, y, px(&img, x, y)));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the face shows over its coplanar slab everywhere; not at {wrong:?}"
    );
    let sx = span(&near_cam, SLAB_SIZE[0] * 0.5, 150.0);
    for x in [cx - (fx + sx) * 0.5, cx + (fx + sx) * 0.5] {
        assert!(
            near(px(&img, x as u32, cy as u32), SLAB, 3),
            "the slab's front around the face at x {x}: {:?}",
            px(&img, x as u32, cy as u32)
        );
    }

    let img = far;
    let ox = span(&far_cam, 12.0, 300.0);
    let fx = span(&far_cam, FACE_HALF[0], 600.0);
    let sx = span(&far_cam, SLAB_SIZE[0] * 0.5, 600.0);
    assert!(
        near(px(&img, cx as u32, cy as u32), OCCLUDER, 3),
        "the box hides the face: {:?}",
        px(&img, cx as u32, cy as u32)
    );
    for x in [cx - (ox + fx) * 0.5, cx + (ox + fx) * 0.5] {
        assert!(
            near(px(&img, x as u32, cy as u32), FACE, 2),
            "the face beside the box at x {x}: {:?}",
            px(&img, x as u32, cy as u32)
        );
    }
    for x in [cx - (fx + sx) * 0.5, cx + (fx + sx) * 0.5] {
        assert!(
            near(px(&img, x as u32, cy as u32), SLAB, 3),
            "the slab beyond the face at x {x}: {:?}",
            px(&img, x as u32, cy as u32)
        );
    }

    assert_eq!(built.faces.len(), 30);
    let centre = px(&h2, cx as u32, cy as u32);
    assert!(
        near(centre, built.colours[0], 2),
        "H2's first face: {centre:?}, its colour {:?}",
        built.colours[0]
    );
    let face_x = (cx + (ox + fx) * 0.5) as u32;
    assert!(near(client_pixel(&mut stage, 1, 1, face_x), FACE, 2));
    assert_eq!(client_pixel(&mut stage, 2, 1, W / 2), [0; 3], "occluded");
    assert_eq!(client_pixel(&mut stage, 3, 2, W / 2), [0; 3], "private");
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}
