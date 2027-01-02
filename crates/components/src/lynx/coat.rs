use super::model::{Model, Point};
use std::sync::{Arc, OnceLock};
#[derive(Clone)]
pub struct Coat {
    pub pixels: Arc<[u8]>,
    pub side: usize,
    pub eyes: [u8; 3],
    pub previous: Option<(Arc<[u8]>, u8)>,
}

impl Coat {
    pub(super) fn valid(&self) -> bool {
        (1..=4096).contains(&self.side)
            && self.pixels.len() == self.side * self.side * 4
            && self
                .previous
                .as_ref()
                .is_none_or(|(p, _)| p.len() == self.pixels.len())
    }
    pub(super) fn color(&self, sample: u32) -> [u8; 4] {
        if sample == u32::MAX {
            return [self.eyes[0], self.eyes[1], self.eyes[2], 255];
        }
        let shade = sample >> 24;
        let p = (sample & 0xffffff) as usize * 4;
        let mix = |n: usize| {
            let now = u32::from(self.pixels[p + n]);
            let channel = if let Some((ref old, t)) = self.previous {
                let f = u32::from(t);
                (u32::from(old[p + n]) * (256 - f) + now * f + 128) >> 8
            } else {
                now
            };
            ((channel * (shade + 36) + shade * 6) >> 8).min(255) as u8
        };
        [mix(0), mix(1), mix(2), 255]
    }
}

fn flatten([x, y, z]: Point) -> [f32; 2] {
    [y + 0.18 * x, -z + 0.30 * x.abs()]
}
pub(super) fn coordinates(level: usize) -> &'static [[f32; 2]] {
    static UV: OnceLock<Vec<Vec<[f32; 2]>>> = OnceLock::new();
    &UV.get_or_init(|| {
        let model = Model::get();
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for vertex in &model.meshes[0].vertices {
            let uv = flatten(vertex.point);
            for i in 0..2 {
                lo[i] = lo[i].min(uv[i]);
                hi[i] = hi[i].max(uv[i]);
            }
        }
        let span = (hi[0] - lo[0]).max(hi[1] - lo[1]);
        model
            .meshes
            .iter()
            .map(|m| {
                m.vertices
                    .iter()
                    .map(|v| {
                        let uv = flatten(v.point);
                        std::array::from_fn(|k| 0.5 + (uv[k] - (lo[k] + hi[k]) * 0.5) * 0.97 / span)
                    })
                    .collect()
            })
            .collect()
    })[level]
}

pub fn coat_mask(side: usize) -> Vec<usize> {
    if !(1..=4096).contains(&side) {
        return Vec::new();
    }
    let mut mask = vec![false; side * side];
    let mesh = &Model::get().meshes[0];
    let uv = coordinates(0);
    for tri in &mesh.triangles[..mesh.body] {
        let p = tri.map(|i| uv[i as usize].map(|v| v * side as f32));
        let mut sorted = p;
        sorted.sort_unstable_by(|a, b| a[1].total_cmp(&b[1]));
        let [a, b, c] = sorted;
        let at = |p: [f32; 2], q: [f32; 2], y: f32| {
            p[0] + (q[0] - p[0]) * ((y - p[1]) / (q[1] - p[1]).max(0.00001)).clamp(0., 1.)
        };
        for y in a[1] as usize..=(c[1] as usize).min(side - 1) {
            let t = y as f32 + 0.5;
            let x = at(a, c, t);
            let other = if t < b[1] { at(a, b, t) } else { at(b, c, t) };
            let start = (x.min(other) as usize).saturating_sub(2);
            let end = (x.max(other) as usize + 3).min(side);
            for j in y.saturating_sub(2)..(y + 3).min(side) {
                mask[j * side + start..j * side + end].fill(true)
            }
        }
    }
    mask.iter()
        .enumerate()
        .filter_map(|(i, &yes)| yes.then_some(i))
        .collect()
}

pub(super) fn projection(
    screen: [Point; 3],
    coords: [[f32; 2]; 3],
    side: usize,
    shade: u8,
) -> impl Fn(f32, f32) -> u32 {
    let [a, b, c] = screen;
    let [u, v, w] = coords;
    let bx = b[0] - a[0];
    let by = b[1] - a[1];
    let cx = c[0] - a[0];
    let cy = c[1] - a[1];
    let inv = (bx * cy - by * cx).recip();
    let gradients: [_; 2] = std::array::from_fn(|i| {
        let m = (v[i] - u[i]) * inv * side as f32;
        let n = (w[i] - u[i]) * inv * side as f32;
        (m * cy - n * by, n * bx - m * cx, u[i] * side as f32)
    });
    move |x, y| {
        let [s, t] = gradients
            .map(|(dx, dy, c)| ((c + dx * (x - a[0]) + dy * (y - a[1])) as usize).min(side - 1));
        (u32::from(shade.max(1)) << 24) | (s + t * side) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_eye_material_and_projection_on_recolor() {
        let side = 256;
        let mask = coat_mask(side);
        assert!(!mask.is_empty() && mask.len() < side * side / 2);
        let paint = |color: [u8; 4]| {
            let mut bytes = vec![0; 4 * side * side];
            for &i in &mask {
                bytes[4 * i..4 * i + 4].copy_from_slice(&color)
            }
            Coat {
                side,
                previous: None,
                pixels: bytes.into(),
                eyes: [255, 22, 247],
            }
        };
        let red = paint([255, 15, 15, 255]);
        let blue = paint([2, 25, 238, 255]);
        let mut painter = super::super::Painter::default();
        for lie in [true, false] {
            let mut seen = 0;
            for yaw in [0., -0.4, 0.7, 1.8] {
                let mut a = vec![0; side * side * 4];
                let mut b = a.clone();
                painter.coat = Some(red.clone());
                painter.preview(lie, yaw, side, &mut a);
                painter.coat = Some(blue.clone());
                painter.preview(lie, yaw, side, &mut b);
                let mut changed = 0;
                for (x, y) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
                    assert_eq!(x[3], y[3]);
                    if x[..3] == red.eyes {
                        assert_eq!(x, y);
                        seen += 1
                    }
                    if x != y {
                        changed += 1
                    }
                }
                assert!(changed > 500, "no coat change at {yaw}");
                let mut fresh = super::super::Painter::default();
                fresh.coat = Some(blue.clone());
                let mut full = vec![0; side * side * 4];
                fresh.preview(lie, yaw, side, &mut full);
                assert!(b == full, "cached recolor differs from full draw");
            }
            assert!(seen > 0, "eyes missing, lie={lie}");
        }
    }
}
