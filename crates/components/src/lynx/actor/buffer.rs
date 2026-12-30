use super::math::{V, ramp};
use super::model::Face;

#[derive(Default, Clone, Copy)]
pub(super) struct Point {
    pub p: V,
    pub color: V,
}

#[derive(Default)]
pub(super) struct Buffer {
    pub side: usize,
    pub pixels: Vec<[u8; 4]>,
    pub depth: Vec<f32>,
}

impl Buffer {
    pub fn begin(&mut self, side: usize) {
        self.side = side;
        self.pixels.resize(side * side, [0; 4]);
        self.depth.resize(side * side, f32::MIN);
        self.pixels.fill([0; 4]);
        self.depth.fill(f32::MIN);
    }

    pub fn triangles(&mut self, vertices: &[Point], faces: &[Face]) {
        let stride = self.side;
        for &[a, b, c] in faces {
            let Point { p, color } = vertices[a as usize];
            let b = vertices[b as usize];
            let c = vertices[c as usize];
            let left = (p.0.min(b.p.0).min(c.p.0) + 0.99999).max(0.) as usize;
            let right = ((p.0.max(b.p.0).max(c.p.0) + 1.) as usize).min(stride);
            if left >= right {
                continue;
            }
            let low = (p.1.min(b.p.1).min(c.p.1) + 0.99999).max(0.) as usize;
            let high = ((p.1.max(b.p.1).max(c.p.1) + 1.) as usize).min(stride);
            if low >= high {
                continue;
            }
            let u = b.p - p;
            let v = c.p - p;
            let det = u.0 * v.1 - u.1 * v.0;
            if det.abs() < 1e-7 {
                continue;
            }
            let inv = 1. / det;
            let dx = left as f32 - p.0;
            let du = v.1 * inv;
            let dv = -u.1 * inv;
            let db = b.color - color;
            let dc = c.color - color;
            for y in low..high {
                let dy = y as f32 - p.1;
                let mut s = (v.1 * dx - v.0 * dy) * inv;
                let mut t = (u.0 * dy - u.1 * dx) * inv;
                let row = y * stride;
                for i in (row + left)..(row + right) {
                    if s >= -1e-5 && t >= -1e-5 && s + t <= 1.00001 {
                        let z = p.2 + u.2 * s + v.2 * t;
                        if z > self.depth[i] {
                            self.depth[i] = z;
                            self.pixels[i] = (color + db * s + dc * t).bytes();
                        }
                    }
                    s += du;
                    t += dv;
                }
            }
        }
    }

    #[inline]
    fn ink(&mut self, i: usize, z: f32, color: V, opacity: f32) {
        if opacity < 0.013 || self.depth[i] > z + 0.00031 {
            return;
        }
        let bg = self.pixels[i];
        let alpha = opacity.min(1.);
        let inv = 1. - alpha;
        let rgb = color * alpha + V::rgb(&bg) * inv;
        self.pixels[i] = [
            rgb.0 as u8,
            rgb.1 as u8,
            rgb.2 as u8,
            (255. * alpha + f32::from(bg[3]) * inv + 0.5) as u8,
        ];
        if alpha > 0.41 {
            self.depth[i] = z
        }
    }

    pub fn thread(&mut self, a: Point, b: Point, start: f32, end: f32) {
        let delta = b.p - a.p;
        let mag = delta.0.abs().max(delta.1.abs());
        let w = self.side;
        if mag < 0.043 || mag > 3. * w as f32 {
            return;
        }
        let steps = mag.ceil() as usize;
        let tick = 1. / steps as f32;
        let dp = delta * tick;
        let dc = (b.color - a.color) * tick;
        let coverage = (mag * tick).min(1.);
        let dr = (end - start) * tick * coverage;
        let mut radius = start * coverage + dr * 0.5;
        let mut p = a.p + dp * 0.5;
        let mut rgb = a.color + dc * 0.5;
        let hi = (w - 1) as f32;
        let vertical = delta.1.abs() > delta.0.abs();
        let step = if vertical { 1 } else { w };
        for _ in 0..steps {
            if p.0 >= 0. && p.1 >= 0. && p.0 + 0.5 < hi && p.1 + 0.5 < hi {
                let (i, frac) = if vertical {
                    ((p.1 + 0.5) as usize * w + p.0 as usize, p.0.fract())
                } else {
                    (p.1 as usize * w + (p.0 + 0.5) as usize, p.1.fract())
                };
                self.ink(i, p.2, rgb, radius * (1. - frac));
                self.ink(i + step, p.2, rgb, radius * frac);
            }
            p = p + dp;
            rgb = rgb + dc;
            radius += dr;
        }
    }

    pub fn shade(&mut self, center: V, width: f32, height: f32, strength: f32) {
        if strength < 0.01 {
            return;
        }
        let (extent, depth) = (width.max(0.4), height.max(0.4));
        let first = (center.0 - extent).max(0.) as usize;
        let last = ((center.0 + extent + 1.) as usize).min(self.side);
        let bottom = (center.1 - depth).max(0.) as usize;
        let top = ((center.1 + depth + 1.) as usize).min(self.side);
        for y in bottom..top {
            let v = (y as f32 - center.1) / depth;
            for x in first..last {
                let u = (x as f32 - center.0) / extent;
                let value = ramp(1. - u * u - v * v, 0., 1.);
                let i = y * self.side + x;
                let amount = strength * value * value * value;
                self.pixels[i][3] = self.pixels[i][3].max((255. * amount) as u8);
            }
        }
    }

    pub fn copy(&self, edge: usize, output: &mut [u8]) {
        assert!(output.len() >= 4 * edge * edge);
        if self.side == edge {
            output[..edge * edge * 4].copy_from_slice(self.pixels.as_flattened());
            return;
        }
        assert_eq!(edge * 2, self.side);
        for (dst, rows) in output
            .chunks_exact_mut(edge * 4)
            .zip(self.pixels.chunks_exact(self.side * 2))
        {
            let (a, b) = rows.split_at(self.side);
            for ((p, u), v) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(a.as_chunks::<2>().0)
                .zip(b.as_chunks::<2>().0)
            {
                for k in 0..4 {
                    p[k] = ((u16::from(u[0][k])
                        + u16::from(u[1][k])
                        + u16::from(v[0][k])
                        + u16::from(v[1][k])
                        + 2)
                        >> 2) as u8;
                }
            }
        }
    }
}
