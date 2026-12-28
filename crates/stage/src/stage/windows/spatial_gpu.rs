use super::*;
use crate::host::headless::HeadlessOutput;
use crate::proof::device::spawn_headless;
use crate::stage::StageConfig;
use crate::stage::proto::{StageCtl, SurfaceCtl};
use lince_world::camera::Camera;
use lince_world::math::DVec3;
use lince_world::mesh::Meshes;
use lince_world::world::World;
use std::f32::consts::{FRAC_PI_3, FRAC_PI_4, PI};
use std::time::Duration;

const W: usize = 481;
const H: usize = 271;
const BASE: [u8; 4] = [170, 35, 211, 255];
const PATCH: [u8; 4] = [80, 252, 26, 255];
const TIMEOUT: Duration = Duration::from_secs(30);

fn buffer(patch: bool) -> ShmDesc {
    ShmDesc {
        width: 200,
        height: 120,
        stride: 800,
        fourcc: drm_format::ARGB8888,
        bytes_per_pixel: 4,
        copy: Arc::new(move |[x, y, w, h], dst, stride| {
            for j in 0..h {
                for i in 0..w {
                    let changed =
                        patch && (84..116).contains(&(x + i)) && (48..72).contains(&(y + j));
                    let at = j as usize * stride + i as usize * 4;
                    dst[at..at + 4].copy_from_slice(if changed { &PATCH } else { &BASE });
                }
            }
            true
        }),
    }
}

#[test]
fn a_window_on_the_oblique_ground_stays_visible_and_repaints_without_camera_motion() {
    let output = HeadlessOutput {
        width: W as u32,
        height: H as u32,
        ..HeadlessOutput::reference_e()
    };
    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let started = spawn_headless(vec![output], StageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        s.set_camera(view, [4000.0; 2], 1.0);
        let camera = Camera::from_yaw_pitch(
            DVec3::new(0.0, -150.0, 150.0),
            PI,
            -FRAC_PI_4,
            FRAC_PI_3,
            0.5,
            W as f32 / H as f32,
        );
        let world = s.add_world(World::new(), Meshes::default());
        s.set_spatial(view, world, camera);
        s.spatial.view_mut(view).unwrap().governor.target_ns = 1.0;
        s.import_shm(1, buffer(false)).unwrap();
        s.import_shm(2, buffer(true)).unwrap();
        let size = [200.0, 120.0];
        let tree = [TreeSurface {
            surface: 1,
            offset: [0.0; 2],
            size,
        }];
        s.map_window(ws, Pose::flat(0.0, 0.0), size, &tree).unwrap();
    });
    let (mut stage, _grants, ()) = match started {
        Ok(stage) => stage,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    assert!(stage.settle(Duration::from_millis(100), TIMEOUT));
    for serial in 1..=4 {
        let changed = serial % 2 == 0;
        stage.send(StageCtl::Surface(SurfaceCtl::Commit {
            surface: 1,
            commit: Commit {
                serial,
                attach: Attach::Buffer(if changed { 2 } else { 1 }),
                damage: vec![[84, 48, 32, 24]],
                wants_feedback: true,
                ..Default::default()
            },
        }));
        assert!(stage.wait_until(TIMEOUT, |s| {
            s.surface_events.lock().unwrap().iter().any(|e| {
                matches!(
                    e, SurfaceEvent::Presented { surface: 1, through, .. } if *through == serial
                )
            })
        }));
        let image = stage.snapshot(0).unwrap();
        for y in H / 2 - 30..=H / 2 + 30 {
            for x in W / 2 - 70..=W / 2 + 70 {
                let (dx, dy) = (x.abs_diff(W / 2), y.abs_diff(H / 2));
                let expected = if !changed || dx > 24 || dy > 16 {
                    BASE
                } else if dx < 8 && dy < 5 {
                    PATCH
                } else {
                    continue;
                };
                let at = (y * W + x) * 4;
                assert_eq!(&image[at..at + 4], &expected, "frame {serial} at ({x},{y})");
            }
        }
    }
    stage.stop().unwrap();
}
