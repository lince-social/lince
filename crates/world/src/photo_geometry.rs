//! Calibrated two-view structure from motion. Pixel coordinates refer to input pixel centres.
use nalgebra::{Matrix3, SMatrix, SVector, Vector3};
pub type P = [f64; 2];
type V = Vector3<f64>;
type M = Matrix3<f64>;
#[derive(Clone, Copy)]
pub struct Camera {
    pub focal: f64,
    pub centre: P,
}
impl Camera {
    pub fn ray(self, [x, y]: P) -> V {
        V::new(
            (x - self.centre[0]) / self.focal,
            (y - self.centre[1]) / self.focal,
            1.,
        )
    }
    pub fn pixel(self, v: V) -> Option<P> {
        (v.z > 1e-6).then(|| {
            [
                self.focal * v.x / v.z + self.centre[0],
                self.focal * v.y / v.z + self.centre[1],
            ]
        })
    }
}
pub struct Pose {
    pub rotation: M,
    pub translation: V,
    pub depths: Vec<f64>,
    pub rms_pixels: f64,
}
fn fit(pairs: &[(V, V)], indices: &[usize]) -> M {
    let mut normal = SMatrix::<f64, 9, 9>::zeros();
    for &i in indices {
        let (a, b) = pairs[i];
        let row = SVector::<f64, 9>::from_fn(|j, _| b[j / 3] * a[j % 3]);
        normal += row * row.transpose();
    }
    let eig = normal.symmetric_eigen();
    let i = (0..9)
        .min_by(|&a, &b| eig.eigenvalues[a].total_cmp(&eig.eigenvalues[b]))
        .unwrap();
    M::from_fn(|r, c| eig.eigenvectors[(3 * r + c, i)])
}
fn error(e: &M, a: V, b: V) -> f64 {
    let l = e * a;
    let r = e.transpose() * b;
    b.dot(&l).powi(2) / (l.x * l.x + l.y * l.y + r.x * r.x + r.y * r.y).max(1e-18)
}
fn triangulate(a: V, b: V, r: &M, t: V) -> Option<V> {
    let d = a.normalize();
    let q = r.transpose() * b.normalize();
    let c = -r.transpose() * t;
    let k = d.dot(&q);
    let denom = 1. - k * k;
    if denom < 1e-5 {
        return None;
    }
    let depth = (d.dot(&c) - k * q.dot(&c)) / denom;
    let point = d * depth;
    (depth > 0. && (r * point + t).z > 0.).then_some(point)
}
pub fn estimate(camera: Camera, matches: &[(P, P)], baseline: f64) -> Result<Pose, String> {
    if matches.len() < 12 {
        return Err(format!(
            "Inadequate overlap: {} mutual matches, need 12",
            matches.len()
        ));
    }
    let pairs: Vec<_> = matches
        .iter()
        .map(|&(a, b)| (camera.ray(a), camera.ray(b)))
        .collect();
    let threshold = (1.4 / camera.focal).powi(2);
    let mut best = Vec::new();
    let mut seed = 59147_u64;
    for _ in 0..220 {
        let mut sample = Vec::with_capacity(8);
        while sample.len() < 8 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let i = (seed % pairs.len() as u64) as usize;
            if !sample.contains(&i) {
                sample.push(i)
            }
        }
        let e = fit(&pairs, &sample);
        let good: Vec<_> = pairs
            .iter()
            .enumerate()
            .filter(|(_, pair)| error(&e, pair.0, pair.1) < threshold)
            .map(|(i, _)| i)
            .collect();
        if good.len() > best.len() {
            best = good
        }
    }
    if best.len() < 12 || best.len() * 3 < matches.len() {
        return Err(format!(
            "Inadequate overlap: {} geometric inliers among {} matches",
            best.len(),
            matches.len()
        ));
    }
    let e = fit(&pairs, &best);
    let svd = e.svd(true, true);
    let mut u = svd.u.unwrap();
    let mut vt = svd.v_t.unwrap();
    if u.determinant() < 0. {
        u.column_mut(2).neg_mut()
    }
    if vt.determinant() < 0. {
        vt.row_mut(2).neg_mut()
    }
    let w = M::new(0., -1., 0., 1., 0., 0., 0., 0., 1.);
    let mut winner = None;
    let mut score = 0;
    for r in [u * w * vt, u * w.transpose() * vt] {
        for sign in [-1., 1.] {
            let t = u.column(2).into_owned() * (sign * baseline);
            let mut depths = vec![];
            let mut sum = 0.;
            for &i in &best {
                let (a, b) = pairs[i];
                if let Some(v) = triangulate(a, b, &r, t) {
                    if let Some([x, y]) = camera.pixel(r * v + t) {
                        let p = camera.pixel(b).unwrap();
                        let err = (x - p[0]).hypot(y - p[1]);
                        if err <= 3. {
                            depths.push(v.z);
                            sum += err * err
                        }
                    }
                }
            }
            if depths.len() > score {
                score = depths.len();
                depths.sort_by(f64::total_cmp);
                winner = Some(Pose {
                    rotation: r,
                    translation: t,
                    depths,
                    rms_pixels: (sum / score as f64).sqrt(),
                })
            }
        }
    }
    if score < 10 || score * 2 < best.len() {
        return Err("Camera pose has inadequate parallax or fails cheirality".into());
    }
    Ok(winner.unwrap())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_camera_translation() {
        let c = Camera {
            focal: 200.,
            centre: [120., 80.],
        };
        let mut points = vec![];
        for i in 0..80 {
            let v = V::new(
                ((i * 17) % 31) as f64 / 13. - 1.,
                ((i * 7) % 23) as f64 / 13. - 0.8,
                2. + ((i * 3) % 7) as f64 / 5.,
            );
            points.push((
                c.pixel(v).unwrap(),
                c.pixel(v + V::new(-0.25, 0., 0.)).unwrap(),
            ))
        }
        let p = estimate(c, &points, 0.25).unwrap();
        assert!(p.translation.x < -0.24 && p.rms_pixels < 0.01);
    }
}
