//! An inexpensive deterministic detector for calibrated, overlapping frames.
//! A small-baseline image pair can also be two frames of a permitted video.
//! Lens correction, cropping and a surveyed length are supplied by the owner.
//! Large changes in perspective, ambiguous texture or insufficient parallax
//! require reviewed landmarks or another source, never an invented scale.
use super::{Region, Review, Source};
use lince_world::{photo_geometry::P, registration::Point};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Luma {
    pub size: [usize; 2],
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Photos {
    pub pair: [Luma; 2],
    pub baseline_m: f64,
    pub focal_px: f64,
    pub principal_px: [f64; 2],
    pub voxel_m: f64,
    pub sigma_m: f64,
    /// Surveyed position and right, forward, up axes of the first camera.
    pub centre_m: [f64; 3],
    pub axes: [[f64; 3]; 3],
}

struct Landmark {
    pixel: P,
    patch: [f32; 81],
}

impl Luma {
    fn detect(&self, stop: &dyn Fn() -> bool) -> Result<Vec<Landmark>, String> {
        let [w, h] = self.size;
        if w < 16
            || h < 16
            || w.checked_mul(h) != Some(self.pixels.len())
            || self.pixels.len() > 1_048_576
        {
            return Err("supply calibrated frames up to one megapixel".into());
        }
        // Minimum eigenvalue of the gradient structure tensor. Both image
        // directions must have support. Each tile offers at most one peak.
        let n = w.div_ceil(10);
        let mut peaks = vec![(0f32, 0usize); n * h.div_ceil(10)];
        let pixel = |i: usize| f32::from(self.pixels[i]);
        for y in 4..h - 4 {
            if stop() {
                return Err("photo capture cancelled".into());
            }
            for x in 4..w - 4 {
                let mut xx = 0f32;
                let mut xy = 0f32;
                let mut yy = 0f32;
                for row in y - 1..=y + 1 {
                    for col in x - 1..=x + 1 {
                        let i = row * w + col;
                        let gx = pixel(i + 1) - pixel(i - 1);
                        let gy = pixel(i + w) - pixel(i - w);
                        xx += gx * gx;
                        xy += gx * gy;
                        yy += gy * gy;
                    }
                }
                let score = (xx + yy - (xx - yy).hypot(2. * xy)) * 0.5;
                let entry = &mut peaks[y / 10 * n + x / 10];
                if score > entry.0 && score >= 900. {
                    *entry = (score, y * w + x);
                }
            }
        }
        peaks.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut points = Vec::new();
        let mut covered = vec![false; w * h];
        for (score, i) in peaks {
            if score <= 0. || points.len() >= 768 {
                break;
            }
            if covered[i] {
                continue;
            }
            let x = i % w;
            let y = i / w;
            let mut patch = [0.; 81];
            for (k, value) in patch.iter_mut().enumerate() {
                let origin = (y + k / 9 - 4) * w + x + k % 9 - 4;
                covered[origin] = true;
                *value = pixel(origin);
            }
            let mean = patch.iter().sum::<f32>() / 81.;
            let mut sum = 0f32;
            for v in &mut patch {
                *v -= mean;
                sum += *v * *v;
            }
            if sum < 1e-6 {
                continue;
            }
            let inv = 1. / sum.sqrt();
            for v in &mut patch {
                *v *= inv;
            }
            points.push(Landmark {
                pixel: [x as f64, y as f64],
                patch,
            });
        }
        Ok(points)
    }
}

#[derive(Clone, Copy)]
struct Nearest {
    best: f32,
    second: f32,
    index: usize,
}
impl Nearest {
    fn offer(&mut self, i: usize, d: f32) {
        if d < self.best {
            self.second = self.best;
            self.best = d;
            self.index = i;
        } else if d < self.second {
            self.second = d;
        }
    }
    fn get(&self) -> Option<usize> {
        (self.best < 0.55 && self.best < 0.64 * self.second).then_some(self.index)
    }
}

impl Photos {
    /// Mutual ratio test on zero-mean, contrast-normalized patch distances.
    /// Candidate matching has a fixed memory bound independent of resolution.
    pub fn matches(&self, stop: &dyn Fn() -> bool) -> Result<Vec<(P, P)>, String> {
        let [a, b] = &self.pair;
        if a.size != b.size {
            return Err("photo calibrations differ".into());
        }
        let left = a.detect(stop)?;
        let right = b.detect(stop)?;
        let empty = Nearest {
            best: f32::INFINITY,
            second: f32::INFINITY,
            index: 0,
        };
        let mut fwd = vec![empty; left.len()];
        let mut rev = vec![empty; right.len()];
        for (i, p) in left.iter().enumerate() {
            if stop() {
                return Err("photo matching cancelled".into());
            }
            for (j, q) in right.iter().enumerate() {
                let mut d = 0.;
                for (&x, &y) in p.patch.iter().zip(&q.patch) {
                    d += (x - y) * (x - y);
                    if d > fwd[i].second && d > rev[j].second {
                        break;
                    }
                }
                fwd[i].offer(j, d);
                rev[j].offer(i, d);
            }
        }
        let mut pairs = Vec::new();
        for (i, m) in fwd.iter().enumerate() {
            if let Some(j) = m.get()
                && rev[j].get() == Some(i)
            {
                pairs.push((left[i].pixel, right[j].pixel));
            }
        }
        if pairs.len() < 12 {
            return Err("insufficient distinct photo landmarks".into());
        }
        Ok(pairs)
    }

    pub(super) fn extract(
        self,
        review: &mut Review,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<Region>, String> {
        let [x, y, z] = self.axes.map(Point::from);
        if !self.centre_m.iter().all(|v| (-1e8..=1e8).contains(v))
            || ![x.norm(), y.norm(), z.norm(), x.cross(&y).dot(&z)]
                .iter()
                .all(|n| (n - 1.).abs() < 1e-6)
        {
            return Err("invalid photo frame".into());
        }
        let matches = self.matches(stop)?;
        let ids: Vec<u64> = matches
            .iter()
            .map(|([x, y], _)| (*y as usize * self.pair[0].size[0] + *x as usize) as u64 + 1)
            .collect();
        let mut regions = Source::Stereo {
            matches,
            baseline_m: self.baseline_m,
            focal_px: self.focal_px,
            principal_px: self.principal_px,
            voxel_m: self.voxel_m,
            sigma_m: self.sigma_m,
        }
        // These points are still in the camera frame. Coverage is checked
        // after applying the registered transform below.
        .extract(review, stop, None)?;
        for r in &mut regions {
            r.primitives = r.primitives.iter().map(|&n| ids[n as usize - 1]).collect();
            let at = r.at_m;
            let extent = r.extent_m;
            r.at_m = [0, 1, 2]
                .map(|i| self.centre_m[i] + (0..3).map(|k| self.axes[k][i] * at[k]).sum::<f64>());
            r.extent_m = [0, 1, 2].map(|i| (0..3).map(|k| self.axes[k][i].abs() * extent[k]).sum());
        }
        Ok(regions)
    }
}
