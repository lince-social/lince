use crate::place_mesh_file::{Surface, encode};
use crate::reconstruction_task as task;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
const KIND: &str = "photo_reconstruction";
pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: KIND,
    name: "Reconstruct supplied photographs",
    description: "Review calibrated stereo geometry, camera poses, holes and residuals.",
    size: [780., 620.],
    group: lince_workspace::model::StoreGroup::Castles,
};
pub(crate) const COMPONENTS: crate::store::ComponentKinds = crate::store::ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    seeded: "seeded.photo_reconstruction",
    starting: |_| vec![],
    seed_ops: |_, _| vec![],
    forget: task::forget,
    declare: |w, item, kind, title, settings, pid, _| {
        if kind != KIND {
            return false;
        }
        task::open(w, item, pid, title, settings, &OP);
        true
    },
};
const OP: task::Operation = task::Operation {
    method: KIND,
    pack,
    action: "Run geometry worker",
    check_current: None,
};
pub(crate) const METHOD: lince_worker::Method = lince_worker::Method {
    name: KIND,
    run: geometry,
};
use image::{RgbImage, imageops};
use lince_world::field::{BrickKey, KeyMap};
use lince_world::photo_geometry::{Camera, P, estimate};
use std::collections::BTreeMap;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    photos: [String; 2],
    focal_pixels: f64,
    principal_point: P,
    baseline_metres: Option<f64>,
    #[serde(default)]
    withheld: Vec<[f64; 3]>,
}
fn pack(path: &Path, _: &lince_worker::Cancel) -> Result<Vec<u8>, String> {
    let r: Recipe =
        serde_json::from_slice(&task::read(path, 128 << 10)?).map_err(|e| e.to_string())?;
    let [a, b] = &r.photos;
    let images = [
        STANDARD.encode(task::sibling(path, a, 10 << 20)?),
        STANDARD.encode(task::sibling(path, b, 10 << 20)?),
    ];
    serde_json::to_vec(&(r, images)).map_err(|e| e.to_string())
}
fn decode(encoded: &str) -> Result<RgbImage, String> {
    let bytes = STANDARD.decode(encoded).map_err(|e| e.to_string())?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    reader
        .decode()
        .map(|i| i.to_rgb8())
        .map_err(|e| e.to_string())
}
struct Frame {
    rgb: RgbImage,
    luma: Vec<f64>,
    w: usize,
    h: usize,
}
impl Frame {
    fn new(rgb: RgbImage) -> Self {
        let (w, h) = rgb.dimensions();
        let luma = rgb
            .pixels()
            .map(|p| {
                let [r, g, b] = p.0;
                0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)
            })
            .collect();
        Self {
            rgb,
            luma,
            w: w as usize,
            h: h as usize,
        }
    }
    fn at(&self, x: usize, y: usize) -> f64 {
        self.luma[y * self.w + x]
    }
    fn sample(&self, [x, y]: P) -> Option<f64> {
        if x < 0. || y < 0. || x >= self.w as f64 - 1. || y >= self.h as f64 - 1. {
            return None;
        }
        let (ix, iy) = (x as usize, y as usize);
        let (a, b) = (x - ix as f64, y - iy as f64);
        Some(
            (1. - b) * ((1. - a) * self.at(ix, iy) + a * self.at(ix + 1, iy))
                + b * ((1. - a) * self.at(ix, iy + 1) + a * self.at(ix + 1, iy + 1)),
        )
    }
    fn features(&self) -> Vec<(P, [f64; 49])> {
        let mut scores = vec![];
        for y in 4..self.h - 4 {
            for x in 4..self.w - 4 {
                let (mut xx, mut xy, mut yy) = (0., 0., 0.);
                for j in y - 1..=y + 1 {
                    for i in x - 1..=x + 1 {
                        let u = self.at(i + 1, j) - self.at(i - 1, j);
                        let v = self.at(i, j + 1) - self.at(i, j - 1);
                        xx += u * u;
                        xy += u * v;
                        yy += v * v;
                    }
                }
                let score = (xx + yy - (xx - yy).hypot(2. * xy)) * 0.5;
                if score > 450. {
                    scores.push((score, x, y))
                }
            }
        }
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut mask = vec![false; self.w * self.h];
        let mut out = vec![];
        for (_, x, y) in scores {
            if mask[y * self.w + x] {
                continue;
            }
            let mut d = std::array::from_fn(|k| self.at(x + k % 7 - 3, y + k / 7 - 3));
            let avg = d.iter().sum::<f64>() / 49.;
            let norm = d.iter().map(|v| (v - avg).powi(2)).sum::<f64>().sqrt();
            if norm < 1. {
                continue;
            }
            for v in &mut d {
                *v = (*v - avg) / norm
            }
            out.push(([x as f64, y as f64], d));
            for row in y - 4..=(y + 4).min(self.h - 1) {
                mask[row * self.w + x - 4..=row * self.w + (x + 4).min(self.w - 1)].fill(true)
            }
            if out.len() == 400 {
                break;
            }
        }
        out
    }
}
type Feature = (P, [f64; 49]);
fn nearest(a: &[Feature], b: &[Feature]) -> Vec<Option<usize>> {
    a.iter()
        .map(|(_, patch)| {
            let (mut first, mut second, mut found) = (f64::INFINITY, f64::INFINITY, 0);
            for (i, (_, q)) in b.iter().enumerate() {
                let d = patch.iter().zip(q).map(|(a, b)| (a - b).powi(2)).sum();
                if d < first {
                    second = first;
                    first = d;
                    found = i
                } else if d < second {
                    second = d
                }
            }
            (first < 0.5 && first < 0.68 * second).then_some(found)
        })
        .collect()
}
fn geometry(input: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
    let (recipe, photos): (Recipe, [String; 2]) =
        serde_json::from_slice(input).map_err(|e| e.to_string())?;
    let [left, right] = photos;
    let a = decode(&left)?;
    let b = decode(&right)?;
    let (ow, oh) = a.dimensions();
    if a.dimensions() != b.dimensions() || ow.min(oh) < 32 || recipe.withheld.len() > 128 {
        return Err("Use two same-size calibrated views, at least 32 pixels per side, and at most 128 controls".into());
    }
    let scale = (256. / f64::from(ow.max(oh))).min(1.);
    let (w, h) = (
        (f64::from(ow) * scale).round() as u32,
        (f64::from(oh) * scale).round() as u32,
    );
    if w.min(h) < 32 {
        return Err("Input aspect ratio leaves insufficient working resolution".into());
    }
    let a = Frame::new(imageops::resize(&a, w, h, imageops::FilterType::Triangle));
    let b = Frame::new(imageops::resize(&b, w, h, imageops::FilterType::Triangle));
    let cam = Camera {
        focal: recipe.focal_pixels * scale,
        centre: recipe.principal_point.map(|v| (v + 0.5) * scale - 0.5),
    };
    let baseline = recipe.baseline_metres.unwrap_or(1.);
    if !cam.focal.is_finite()
        || cam.focal <= 1.
        || !baseline.is_finite()
        || baseline <= 0.
        || !cam.centre.iter().all(|v| v.is_finite())
    {
        return Err("Invalid intrinsics or measured baseline".into());
    }
    let f = a.features();
    let g = b.features();
    let ab = nearest(&f, &g);
    let ba = nearest(&g, &f);
    let matches: Vec<_> = ab
        .iter()
        .enumerate()
        .filter_map(|(i, &j)| {
            let j = j?;
            (ba[j] == Some(i)).then_some((f[i].0, g[j].0))
        })
        .collect();
    let pose = estimate(cam, &matches, baseline).map_err(|e| {
        format!(
            "{e}; sources {:?}, {} and {} features",
            recipe.photos,
            f.len(),
            g.len()
        )
    })?;
    let n = pose.depths.len();
    let near = pose.depths[n / 20] * 0.8;
    let far = pose.depths[n * 19 / 20] * 1.25;
    let voxel = pose.depths[n / 2] * 1.8 / cam.focal;
    let stride = 4;
    let cols = (a.w - 6) / stride;
    let rows = (a.h - 6) / stride;
    let mut mesh = Surface::default();
    let mut grid = vec![None; rows * cols];
    let mut depths = vec![0.; rows * cols];
    let mut bricks: KeyMap<BTreeMap<usize, (u32, [f64; 3], u32)>> = KeyMap::default();
    for row in 0..rows {
        for col in 0..cols {
            let x = 3 + col * stride;
            let y = 3 + row * stride;
            let xy = [x as f64, y as f64];
            let ray = cam.ray(xy);
            let patch: [f64; 9] = std::array::from_fn(|k| a.at(x + k % 3 - 1, y + k / 3 - 1));
            let mean = patch.iter().sum::<f64>() / 9.;
            if patch.iter().map(|v| (v - mean).abs()).sum::<f64>() < 35. {
                continue;
            }
            let inv = |i: f64| 1. / far + (1. / near - 1. / far) * i / 39.;
            let mut cost = [f64::INFINITY; 40];
            for (i, d) in cost.iter_mut().enumerate() {
                let z = 1. / inv(i as f64);
                let mut ssd = 0.;
                for (k, l) in patch.iter().enumerate() {
                    let p = cam.ray([xy[0] + (k % 3) as f64 - 1., xy[1] + (k / 3) as f64 - 1.]) * z;
                    let Some(value) = cam
                        .pixel(pose.rotation * p + pose.translation)
                        .and_then(|v| b.sample(v))
                    else {
                        ssd = f64::INFINITY;
                        break;
                    };
                    ssd += (value - l).powi(2);
                }
                *d = ssd / 9.;
            }
            let i = (0..40)
                .min_by(|&i, &j| cost[i].total_cmp(&cost[j]))
                .unwrap();
            if i == 0 || i == 39 || cost[i] > 250. {
                continue;
            }
            let alternative = (0..40usize)
                .filter(|&j| i.abs_diff(j) > 2)
                .map(|j| cost[j])
                .fold(f64::INFINITY, f64::min);
            if cost[i] + 3. >= alternative * 0.88 {
                continue;
            }
            // Subsample the maximum of a Gaussian depth likelihood. Log likelihood is quadratic.
            let curvature = cost[i + 1] + cost[i - 1] - 2. * cost[i];
            let delta = if curvature > 1e-9 && curvature.is_finite() {
                ((cost[i - 1] - cost[i + 1]) / (2. * curvature)).clamp(-0.5, 0.5)
            } else {
                0.
            };
            let z = 1. / inv(i as f64 + delta);
            let p = ray * z;
            let world = [p.x, p.z, -p.y];
            let (key, at) = BrickKey::of_sample(world.map(|v| (v / voxel).floor() as i32));
            let cell = bricks.entry(key).or_default().entry(at).or_insert_with(|| {
                let idx = mesh.vertices.len() as u32;
                mesh.vertices.push([0.; 3]);
                mesh.colours.push(a.rgb.get_pixel(x as u32, y as u32).0);
                (idx, [0.; 3], 0)
            });
            for k in 0..3 {
                cell.1[k] += world[k]
            }
            cell.2 += 1;
            grid[row * cols + col] = Some(cell.0);
            depths[row * cols + col] = z;
        }
    }
    for brick in bricks.values() {
        for &(i, sum, count) in brick.values() {
            mesh.vertices[i as usize] = sum.map(|v| (v / f64::from(count)) as f32)
        }
    }
    for y in 0..rows - 1 {
        for x in 0..cols - 1 {
            let k = y * cols + x;
            for [i, j, l] in [[k, k + cols, k + 1], [k + 1, k + cols, k + cols + 1]] {
                if let (Some(u), Some(v), Some(w)) = (grid[i], grid[j], grid[l]) {
                    let ds = [depths[i], depths[j], depths[l]];
                    if u != v
                        && v != w
                        && u != w
                        && ds.into_iter().fold(0., f64::max)
                            < ds.into_iter().fold(f64::INFINITY, f64::min) * 1.16
                    {
                        mesh.faces.push([u, v, w])
                    }
                }
            }
        }
    }
    if mesh.faces.is_empty() {
        return Err(format!(
            "Inadequate dense overlap: {} pose inliers and {} fused samples, no continuous faces",
            n,
            mesh.vertices.len()
        ));
    }
    let errors: Vec<_> = recipe
        .withheld
        .iter()
        .map(|&[x, y, z]| {
            let u = ((x * scale - 3.) / stride as f64).round();
            let v = ((y * scale - 3.) / stride as f64).round();
            if u < 0. || v < 0. || u >= cols as f64 || v >= rows as f64 {
                return None;
            }
            let d = depths[v as usize * cols + u as usize];
            (d > 0.).then_some(d - z)
        })
        .collect();
    let rotation: [[f64; 3]; 3] =
        std::array::from_fn(|r| std::array::from_fn(|c| pose.rotation[(r, c)]));
    let holes = grid.iter().filter(|v| v.is_none()).count();
    encode(
        &mesh,
        json!({"method":"calibrated two-view SfM and Gaussian-refined plane sweep","report":{"faces":mesh.faces.len(),"inliers":n,"reprojectionRmsPixels":pose.rms_pixels/scale,"holes":holes,"bricks":bricks.len(),"scale":if recipe.baseline_metres.is_some(){"metres"}else{"unit baseline"},"withheldDepthErrors":errors},"photos":recipe.photos,"sourceBlake3":[blake3::hash(&STANDARD.decode(&left).map_err(|e|e.to_string())?).to_hex().to_string(),blake3::hash(&STANDARD.decode(&right).map_err(|e|e.to_string())?).to_hex().to_string()],"poses":{"reference":"identity","worldToSecondRotation":rotation,"worldToSecondTranslation":pose.translation.as_slice()},"sampling":{"columns":cols,"rows":rows,"stride":stride,"missing":grid.iter().map(|v|u8::from(v.is_none())).collect::<Vec<_>>()}}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supplied_pair_recovers_scale_and_keeps_holes_visible() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/photo_fixture/views.json");
        let started = std::time::Instant::now();
        let bytes = geometry(
            &pack(&path, &lince_worker::Cancel::new().unwrap()).unwrap(),
            &[],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let report = &v["extras"]["report"];
        eprintln!("CPU reconstruction in {:?}, {report}", started.elapsed());
        // This high-water mark belongs to the process. Run this test alone for a baseline.
        if let Ok(status) = std::fs::read_to_string("/proc/self/status")
            && let Some(peak) = status.lines().find(|line| line.starts_with("VmHWM:"))
        {
            eprintln!("reconstruction test process {peak}");
        }
        assert_eq!(report["scale"], "metres");
        assert_eq!(report["faces"], 1722);
        assert!(report["holes"].as_u64().unwrap() > 0);
        let errors = report["withheldDepthErrors"].as_array().unwrap();
        assert_eq!(errors.len(), 3);
        for (i, error) in errors.iter().enumerate() {
            assert!(
                error.as_f64().is_some_and(|metres| metres.abs() <= 0.07),
                "missing or inaccurate withheld control {i}: {error} m"
            );
        }
    }
}
