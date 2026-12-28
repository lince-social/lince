use super::{Run, SnapshotImage, StageCtl, Told};
use crate::desktop::Action;
use crate::{commands, screenshot};
use lince_stage::shell::placements::Pose;
use lince_stage::shell::workspaces::WorkspacesCtl;
use lince_stage::stage::capture::ScreenshotKeys;
use lince_stage::stage::proto::SurfaceCtl;
use lince_stage::surfaces::{Attach, Commit, ShmDesc, SurfaceEvent, TreeSurface, drm_format};
use lince_world::camera::Camera;
use lince_world::math::{DVec3, srgb_to_linear};
use serde_json::json;
use std::sync::{Arc, atomic::Ordering, mpsc};

const SURFACE: u64 = 1;
const CENTRE: f64 = 4096.0;
const WIDTH: usize = 960;
const HEIGHT: usize = 540;
const TITLE: [u8; 4] = [195, 210, 240, 255];
const COLOURS: [[u8; 4]; 2] = [[66, 184, 245, 255], [219, 93, 45, 255]];

fn pixel(image: &SnapshotImage, x: usize, y: usize) -> &[u8] {
    let at = (y * image.width as usize + x) * 4;
    &image.bgra[at..at + 3]
}

fn overhead(image: &SnapshotImage) -> Result<usize, String> {
    let red = |x, y| pixel(image, x, y)[2];
    let xs = 64..WIDTH - 64;
    let ys = 64..HEIGHT - 64;
    let cols: Vec<_> = xs
        .clone()
        .map(|x| ys.clone().map(|y| red(x, y)).min().unwrap())
        .collect();
    let mut uneven = 0;
    let mut lines = 0;
    for y in ys.clone() {
        let row = xs.clone().map(|x| red(x, y)).min().unwrap();
        lines += usize::from(row > 22);
        for (x, &col) in xs.clone().zip(&cols) {
            if row.min(col) <= 20 && red(x, y).abs_diff(row.max(col)) > 3 {
                uneven += 1;
            }
        }
    }
    if lines < 10
        || cols.iter().filter(|&&c| c > 22).count() < 20
        || uneven > xs.len() * ys.len() / 100
    {
        return Err(format!(
            "Overhead grid has {lines} lit rows and {uneven} uneven pixels"
        ));
    }
    Ok(uneven)
}

fn line_width(image: &SnapshotImage, rows: std::ops::Range<usize>) -> Result<f32, String> {
    let linear = |r: u8| srgb_to_linear(f32::from(r) / 255.);
    let (bg, line) = (linear(18), linear(44));
    let mid = WIDTH / 2;
    let mut weights = Vec::new();
    for y in rows {
        if pixel(image, mid - 10, y)[2] > 19 || pixel(image, mid + 10, y)[2] > 19 {
            continue;
        }
        weights.push(
            (mid - 5..mid + 5)
                .map(|x| (linear(pixel(image, x, y)[2]) - bg) / (line - bg))
                .sum::<f32>(),
        );
    }
    let width = weights.iter().sum::<f32>() / weights.len().max(1) as f32;
    if weights.len() < 20 || !(0.65..1.35).contains(&width) {
        return Err(format!(
            "The perspective grid line covers {width:.2} px across {} rows",
            weights.len()
        ));
    }
    Ok(width)
}

fn buffer(body: [u8; 4]) -> ShmDesc {
    ShmDesc {
        width: 200,
        height: 120,
        stride: 800,
        bytes_per_pixel: 4,
        fourcc: drm_format::XRGB8888,
        copy: Arc::new(move |[_, y, w, h], dst, stride| {
            for row in 0..h as usize {
                let colour = if row + (y as usize) < 30 { TITLE } else { body };
                for p in dst[row * stride..][..w as usize * 4].chunks_exact_mut(4) {
                    p.copy_from_slice(&colour);
                }
            }
            true
        }),
    }
}

impl Run<'_> {
    pub(super) fn check_3d(&mut self) -> Told {
        if !self.r.picture || self.r.output != ([WIDTH as u32, HEIGHT as u32], 1.0) {
            return Err("3D checks need --host headless and a 960x540 output at scale 1".into());
        }
        let workspace = self.until(|r| {
            let (reply, rx) = mpsc::channel();
            r.send(StageCtl::Workspaces(WorkspacesCtl::Probe { reply }));
            let state = rx.recv_timeout(r.timeout).map_err(|e| e.to_string())?;
            state
                .views
                .first()
                .and_then(|(ws, _, world)| world.map(|_| *ws))
                .ok_or_else(|| "The workspace did not enter 3D".to_string())
        })?;
        let uneven = overhead(&self.picture()?)?;
        let camera = Camera::from_yaw_pitch(
            DVec3::new(CENTRE, 120.0 * 3_f64.sqrt(), 120.0),
            0.0,
            -std::f32::consts::FRAC_PI_6,
            std::f32::consts::FRAC_PI_3,
            0.5,
            WIDTH as f32 / HEIGHT as f32,
        );
        self.send(StageCtl::Workspaces(WorkspacesCtl::SpatialCamera {
            view: 0,
            camera,
        }));
        self.rest()?;
        let tilted = self.picture()?;
        let far = line_width(&tilted, 210..252)?;
        let near = line_width(&tilted, 290..340)?;

        let (reply, rx) = mpsc::channel();
        let size = [200., 120.];
        self.send(StageCtl::Surface(SurfaceCtl::MapWindow {
            workspace,
            pose: Pose::flat(CENTRE, 0.0),
            size,
            tree: vec![TreeSurface {
                surface: SURFACE,
                offset: [0.; 2],
                size,
            }],
            reply,
        }));
        rx.recv_timeout(self.timeout)
            .map_err(|e| e.to_string())?
            .ok_or("Could not map the 3D window")?;
        for (id, color) in COLOURS.into_iter().enumerate() {
            self.send(StageCtl::Surface(SurfaceCtl::ImportShm {
                buffer: id as u64 + 1,
                desc: buffer(color),
                reply: None,
            }));
        }
        let updates = 8;
        for i in 0..updates {
            let buffer = (i % 2) as u64 + 1;
            let serial = i as u64 + 1;
            self.send(StageCtl::Surface(SurfaceCtl::Commit {
                surface: SURFACE,
                commit: Commit {
                    serial,
                    attach: Attach::Buffer(buffer),
                    damage: vec![[0, 30, 200, 90]],
                    wants_feedback: true,
                    ..Default::default()
                },
            }));
            self.until(|r| {
                let events = r.r.status.surface_events.lock().map_err(|e| e.to_string())?;
                events.iter().any(|e| matches!(e,
                    SurfaceEvent::Presented { surface: SURFACE, through, .. } if *through == serial
                )).then_some(()).ok_or_else(|| format!("The 3D window did not present frame {serial}"))
            })?;
            let frame = self.picture()?;
            for (rows, colour) in [(228..240, TITLE), (260..300, COLOURS[i % 2])] {
                for y in rows {
                    for x in 350..610 {
                        let p = pixel(&frame, x, y);
                        if p.iter().zip(colour).any(|(&v, c)| v.abs_diff(c) > 3) {
                            return Err(format!(
                                "Window frame {i} at ({x}, {y}) has BGR {p:?}, expected {colour:?}"
                            ));
                        }
                    }
                }
            }
        }
        self.check_screenshots()?;
        Ok(Some(
            json!({"uneven_pixels": uneven, "near_px": near, "far_px": far,
            "window_frames": updates, "screenshots": ["Print", "Ctrl+Print"]}),
        ))
    }

    fn check_screenshots(&mut self) -> Result<(), String> {
        let command = |action| screenshot::builtin(&Default::default(), action).map(|x| x.0);
        let screen = command(Action::ScreenshotScreen);
        let region = command(Action::ScreenshotRegion);
        let chords = commands::stage_bindings(&commands::table(), &Default::default(), true);
        self.r.adder.bind(
            chords
                .into_iter()
                .filter(|c| [screen, region].contains(&Some(c.2)))
                .map(|(m, k, id)| (m, k, Some(id)))
                .collect(),
        );
        let (tx, rx) = mpsc::channel();
        self.r.adder.screenshot_keys(ScreenshotKeys {
            screen,
            region,
            start: Box::new(move |select, frames, cancel| {
                let _ = tx.send((select, frames, cancel));
            }),
        });
        self.rest()?;
        let displayed = self.picture()?;
        let full = [0, 0, WIDTH as i32, HEIGHT as i32];
        for (key, rect) in [("Print", full), ("Ctrl+Print", [171, 137, 602, 249])] {
            self.key(key)?;
            let (select, frames, cancel) = rx
                .recv_timeout(self.timeout)
                .map_err(|e| format!("No frame from {key} ({e})"))?;
            if select != (rect != full) || frames.len() != 1 {
                return Err(format!(
                    "{key} targeted the wrong screenshot mode or output"
                ));
            }
            let image = screenshot::capture(
                frames,
                select,
                false,
                || cancel.load(Ordering::Acquire),
                |frames| {
                    frames[0].logical = full;
                    Ok(Some(rect))
                },
            )?
            .ok_or_else(|| format!("{key} produced an empty screenshot"))?;
            let [ox, oy, w, h] = rect.map(|v| v as u32);
            if image.dimensions() != (w, h) {
                return Err(format!("{key} produced the wrong dimensions"));
            }
            for (x, y, p) in image.enumerate_pixels() {
                let shown = pixel(&displayed, (x + ox) as usize, (y + oy) as usize);
                if shown.iter().rev().zip(p.0).any(|(&a, b)| a.abs_diff(b) > 3) {
                    return Err(format!("{key} differs from the display at ({x}, {y})"));
                }
            }
        }
        Ok(())
    }
}
