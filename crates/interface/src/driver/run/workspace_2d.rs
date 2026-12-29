use super::{PointerCtl, Run, SnapshotImage, StageCtl, Told};
use lince_wire::button::LEFT;
use serde_json::json;
use std::f64::consts::TAU;
use std::sync::atomic::Ordering;

const CENTRE: f64 = 3840.0;
const MARGIN: usize = 48;
const GRID: f64 = 32.0;

fn lines(size: usize, shift: f64, pitch: f64) -> Vec<bool> {
    let mut marks = vec![false; size];
    let mut at = (size as f64 * 0.5 + shift).rem_euclid(pitch);
    while at < (size - 1) as f64 {
        marks[(at + 1e-7).floor() as usize] = true;
        at += pitch;
    }
    marks
}

fn check_grid(image: &SnapshotImage, shift: [f64; 2], pitch: f64) -> Result<(), String> {
    let (w, h) = (image.width as usize, image.height as usize);
    let cols = lines(w, shift[0], pitch);
    let rows = lines(h, shift[1], pitch);
    for y in MARGIN..h - MARGIN {
        for x in MARGIN..w - MARGIN {
            let red = image.bgra[4 * (y * w + x) + 2];
            let expected = if cols[x] || rows[y] { 44 } else { 18 };
            if red.abs_diff(expected) > 1 {
                return Err(format!(
                    "Grid at {pitch:.3} px pitch after moving {shift:?} px has red {red} at ({x}, {y}), expected {expected}"
                ));
            }
        }
    }
    Ok(())
}

impl Run<'_> {
    pub(super) fn check_2d(&mut self) -> Told {
        if !self.r.picture || self.r.output != ([960, 541], 1.0) {
            return Err("2D checks need --host headless and a 960x541 output at scale 1".into());
        }
        let point = |[x, y]: [f64; 2]| [480.0 + x, 270.5 + y];
        let mut frames = 0;
        let mut pixels = 0;
        let zooms = [1.0, 19.5 / GRID, 1.2, 1.0 / 1.2];
        for zoom in zooms {
            self.send(StageCtl::Camera {
                view: 0,
                centre: [CENTRE; 2],
                zoom,
            });
            let mut sample = |run: &mut Self, shift: [f64; 2], moving: bool| {
                let before = run.frames();
                if moving {
                    run.pointer(point(shift), PointerCtl::Motion);
                } else {
                    run.rest()?;
                }
                let view = run.stage_caught_up()?;
                let moved = view.centre.map(|c| (CENTRE - c) * zoom);
                if view.zoom != zoom || (0..2).any(|k| (shift[k] - moved[k]).abs() > 1e-5) {
                    return Err(format!(
                        "Expected a {shift:?} px pan at zoom {zoom}, got {moved:?} at {}",
                        view.zoom
                    ));
                }
                if moving {
                    run.until(|r| {
                        (r.frames() > before && r.r.status.idle[0].load(Ordering::Relaxed))
                            .then_some(())
                            .ok_or_else(|| format!("The grid did not present the pan to {shift:?}"))
                    })?;
                }
                let image = run.picture()?;
                check_grid(&image, shift, GRID * zoom)?;
                frames += 1;
                pixels +=
                    (image.width as usize - 2 * MARGIN) * (image.height as usize - 2 * MARGIN);
                Ok(())
            };
            let mut shift = [0.; 2];
            sample(self, shift, false)?;
            self.pointer(point(shift), PointerCtl::Motion);
            let paths = if zoom == 1.0 || zoom == 19.5 / GRID {
                let slow = (1..=16).map(|n| [0.1484375 * n as f64, 0.28125 * n as f64]);
                let circle = (1..=32).map(|n| {
                    let a = TAU * n as f64 / 32.;
                    [53. * (a.cos() - 1.), 53. * a.sin()]
                });
                vec![vec![[0.5; 2]], vec![[0.; 2]], slow.chain(circle).collect()]
            } else {
                vec![vec![[1.; 2], [0.; 2]]]
            };
            for path in paths {
                self.pointer(point(shift), PointerCtl::Press { button: LEFT });
                for next in path {
                    shift = next;
                    sample(self, shift, true)?;
                }
                self.pointer(point(shift), PointerCtl::Release { button: LEFT });
                sample(self, shift, false)?;
            }
        }
        Ok(Some(
            json!({"grid_frames": frames, "pixels_checked": pixels, "zooms": zooms}),
        ))
    }
}
